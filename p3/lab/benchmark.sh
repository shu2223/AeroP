# Sourced by pair.sh, sharing its namespace lifecycle. No external peers.
wireguard() {
    wg genkey >"$base/a.key"
    wg genkey >"$base/b.key"
    a=$(wg pubkey <"$base/a.key")
    b=$(wg pubkey <"$base/b.key")
    l ip link add ap30 type wireguard
    r ip link add ap31 type wireguard
    l wg set ap30 private-key "$base/a.key" listen-port 42000 peer "$b" endpoint 192.0.2.2:42000 allowed-ips 10.83.0.1/32,fd83::1/128
    r wg set ap31 private-key "$base/b.key" listen-port 42000 peer "$a" endpoint 192.0.2.1:42000 allowed-ips 10.83.0.0/32,fd83::/128
    l ip addr add 10.83.0.0/31 dev ap30
    r ip addr add 10.83.0.1/31 dev ap31
    l ip link set dev ap30 mtu 1400 up
    r ip link set dev ap31 mtu 1400 up
}
measure() {
    echo "BEGIN $round $1"
    if [ "$1" = wg ]; then wireguard; else pair "${P3_TEST_KERNEL:-true}" "${P3_TEST_KERNEL:-true}" "$suite"; fi
    l ip -o link show dev ap30 | grep -q ' mtu 1400 '
    r ip -o link show dev ap31 | grep -q ' mtu 1400 '
    if [ "$1" = wg ]; then
        [ "$(l wg show interfaces)" = ap30 ] && [ "$(r wg show interfaces)" = ap31 ] || exit 2
        backend=wireguard
    else
        backend=kernel
        if [ "${P3_TEST_KERNEL:-true}" = false ]; then backend=userspace; fi
        grep -q "^P3 $backend ready ap30 mtu 1400" "$base/client.log"
        grep -q "^P3 $backend ready ap31 mtu 1400" "$base/server.log"
    fi
    echo "BACKEND $backend mtu=1400"
    if command -v ethtool >/dev/null; then
        l ethtool -k ap30 | grep -E '^tcp-segmentation-offload:|^generic-receive-offload:'
        r ethtool -k ap31 | grep -E '^tcp-segmentation-offload:|^generic-receive-offload:'
    fi
    l ping -c 3 -W 2 -i .1 10.83.0.1 >/dev/null
    ip netns exec "$right" iperf3 -s -B 10.83.0.1 >/dev/null &
    iperf=$!
    sleep .4
    echo IDLE
    l ping -n -c "$samples" -i "$interval" -W 2 10.83.0.1
    for phase in up down both; do
        echo "LOAD $phase"
        opts=
        case "$phase" in down) opts=-R ;; both) opts=--bidir ;; esac
        if [ -n "${P3_OFFER_MBPS:-}" ]; then opts="$opts -b ${P3_OFFER_MBPS}M"; fi
        head -1 /proc/stat
        ip netns exec "$left" iperf3 -c 10.83.0.1 -t "$secs" -i 0 -f m $opts >"$base/load.log" 2>&1 &
        loadpid=$!
        sleep .3
        if [ "$phase" = both ]; then
            # Confirm that the probes fall inside real payload transfer.
            before=$(l cat /sys/class/net/ap30/statistics/tx_bytes)
            reverse=$(r cat /sys/class/net/ap31/statistics/tx_bytes)
            l ping -n -c "$samples" -i "$interval" -W 2 10.83.0.1
            kill -0 "$loadpid" || { echo 'probe overran load'; exit 1; }
            after=$(l cat /sys/class/net/ap30/statistics/tx_bytes)
            other=$(r cat /sys/class/net/ap31/statistics/tx_bytes)
            echo "WINDOW tx_bytes=$((after-before)) reverse_bytes=$((other-reverse))"
            [ "$((after-before))" -gt "$((samples*256))" ] && [ "$((other-reverse))" -gt "$((samples*256))" ] || exit 1
        fi
        wait "$loadpid" || { loadpid=; cat "$base/load.log"; exit 1; }
        loadpid=
        head -1 /proc/stat
        cat "$base/load.log"
        sleep .2
    done
    stop
    if [ "$1" = wg ]; then
        l ip link del ap30
        r ip link del ap31
    fi
    sleep .4
    echo "END $round $1"
}
renew=600
rounds=$2
secs=$3
samples=$4
suite=$5
interval=${P3_INTERVAL:-.02}
case "$interval" in .02|.01|.005) ;; *) exit 2 ;; esac
[ "$secs" -ge 2 ] && [ "$samples" -ge 10 ] && [ "$rounds" -ge 1 ] || exit 2
[ -z "${P3_TEST_MBPS:-}" ] || { echo 'refusing asymmetric shaping'; exit 2; }
if [ -n "${P3_OFFER_MBPS:-}" ]; then
    case "$P3_OFFER_MBPS" in *[!0-9]*) exit 2 ;; esac
    [ "$P3_OFFER_MBPS" -gt 0 ] || exit 2
    echo "PROFILE iperf3 per-direction target ${P3_OFFER_MBPS}M"
fi
if [ "${P3_TEST_IMPAIRED:-0}" = 1 ]; then
    l tc qdisc add dev "al$$" root netem delay 15ms 2ms rate 100mbit limit 300
    r tc qdisc add dev "ar$$" root netem delay 15ms 2ms rate 100mbit limit 300
    echo "PROFILE netem delay=15ms jitter=2ms rate=100mbit limit=300"
fi
if hz=$(getconf CLK_TCK 2>/dev/null); then echo "CLK_TCK $hz"; fi
echo "INTERVAL $interval"
for setting in batch parallel_rx adaptive_rx fast_rx udp_batch rx_depth; do
    path=/sys/module/aerop3/parameters/$setting
    if [ -r "$path" ]; then echo "PARAM $setting $(cat "$path")"; fi
done
echo "BENCH rounds=$rounds seconds=$secs samples=$samples cipher=$suite"
for round in $(seq 1 "$rounds"); do
    order=$(od -An -tu1 -N1 /dev/urandom)
    if [ $((order % 2)) -eq 0 ]; then measure wg; measure p3; else measure p3; measure wg; fi
done
