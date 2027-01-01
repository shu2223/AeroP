#!/bin/sh
# Run only inside a disposable Linux VM, with the P3 module already loaded.
set -eu
umask 077
bin=$(command -v aerop3)
base=$(mktemp -d)
left=p3l$$
right=p3r$$
c= s= iperf= loadpid=
l() { ip netns exec "$left" "$@"; }
r() { ip netns exec "$right" "$@"; }
stop() {
    for p in "$loadpid" "$iperf" "$c" "$s"; do
        if [ -n "$p" ]; then kill "$p" 2>/dev/null || true; wait "$p" 2>/dev/null || true; fi
    done
    c= s= iperf= loadpid=
}
clean() {
    stop
    [ "$have_left" = 1 ] && ip netns del "$left" 2>/dev/null || true
    [ "$have_right" = 1 ] && ip netns del "$right" 2>/dev/null || true
    rm -rf -- "$base"
}
have_left=0 have_right=0
trap clean EXIT
trap 'exit 1' INT TERM
ip netns add "$left"
have_left=1
ip netns add "$right"
have_right=1
ip link add "al$$" netns "$left" type veth peer name "ar$$" netns "$right"
l ip link set lo up
r ip link set lo up
l ip addr add 192.0.2.1/30 dev "al$$"
r ip addr add 192.0.2.2/30 dev "ar$$"
l ip link set "al$$" up
r ip link set "ar$$" up
ready() {
    for i in $(seq 1 50); do
        if grep -q ready "$base/server.log" && grep -q ready "$base/client.log"; then return; fi
        if ! kill -0 "$c" || ! kill -0 "$s"; then break; fi
        sleep .25
    done
    cat "$base/server.log" "$base/client.log"
    return 1
}
pair() {
    echo "PAIR $1 $2 $3"
    folder="$base/${round:-0}-$1-$2-$3"
    "$bin" init "$folder" 192.0.2.1:42000 192.0.2.2:42000 --cipher "$3"
    sed -i "s/kernel = false/kernel = $1/;s/renew_seconds = 600/renew_seconds = $renew/" "$folder/client/p3.toml"
    sed -i "s/kernel = false/kernel = $2/;s/renew_seconds = 600/renew_seconds = $renew/" "$folder/server/p3.toml"
    if [ -n "${P3_TEST_MBPS:-}" ]; then
        printf '\nbandwidth_mbps = %s\n' "$P3_TEST_MBPS" >>"$folder/client/p3.toml"
        printf '\nbandwidth_mbps = %s\n' "$P3_TEST_MBPS" >>"$folder/server/p3.toml"
    fi
    ip netns exec "$right" "$bin" run "$folder/server/p3.toml" >"$base/server.log" 2>&1 &
    s=$!
    sleep 1
    ip netns exec "$left" "$bin" run "$folder/client/p3.toml" >"$base/client.log" 2>&1 &
    c=$!
    ready
}
verify() {
    l ping -c 3 -i .2 -W 2 -s 1372 10.83.0.1
    r ping -6 -c 3 -i .2 -W 2 -s 1352 fd83::0
    l ping -c 31 -i .2 -W 2 10.83.0.1 >"$base/rotate"
    tail -3 "$base/rotate"
    grep -q '31 packets transmitted, 31 received' "$base/rotate"
    cat "$base/server.log" "$base/client.log"
    grep -q 'epoch 2' "$base/server.log"
    grep -q 'epoch 2' "$base/client.log"
    r ping -c 2 -i .2 -W 2 10.83.0.0
    l ping -6 -c 2 -i .2 -W 2 fd83::1
    stop
    sleep .3
    if l ip link show ap30 2>/dev/null || r ip link show ap31 2>/dev/null; then exit 1; fi
    echo PASS
}
renew=5
if [ "$#" = 5 ] && [ "$1" = bench ]; then
    . "$(dirname "$0")/benchmark.sh"
elif [ "$#" = 1 ] && [ "$1" = recovery ]; then
    pair true true aes
    l tc qdisc add dev "al$$" root netem delay 15ms loss 1%
    r tc qdisc add dev "ar$$" root netem delay 15ms loss 1%
    l ping -c 60 -i .05 -W 2 10.83.0.1 >"$base/impaired"
    tail -3 "$base/impaired"
    l tc qdisc replace dev "al$$" root netem loss 100%
    if l ping -c 1 -W 1 10.83.0.1; then echo "loss not applied"; exit 1; fi
    sleep 1
    l tc qdisc del dev "al$$" root
    r tc qdisc del dev "ar$$" root
    sleep 3
    cat "$base/server.log" "$base/client.log"
    grep -q 'epoch 2' "$base/server.log"
    grep -q 'epoch 2' "$base/client.log"
    l ping -c 5 -i .2 -W 2 10.83.0.1 >"$base/recovered"
    tail -3 "$base/recovered"
    grep -q '5 packets transmitted, 5 received' "$base/recovered"
    echo PASS
elif [ "$#" = 2 ] && [ "$1" = soak ]; then
    case "$2" in *[!0-9]*|'') exit 2;; esac
    [ "$2" -ge 1 ] && [ "$2" -le 259200 ] || exit 2
    renew=600
    pair true true aes
    left_seconds=$2
    while [ "$left_seconds" -gt 0 ]; do
        count=$left_seconds
        if [ "$count" -gt 60 ]; then count=60; fi
        l ping -c "$count" -i 1 -W 2 10.83.0.1 >"$base/soak"
        sleep 1
        tail -3 "$base/soak"
        grep -q "^$count packets transmitted, $count received" "$base/soak"
        for pid in "$c" "$s"; do grep -E '^(VmRSS|Threads):' "/proc/$pid/status"; done
        left_seconds=$((left_seconds - count))
    done
    echo PASS
elif [ "$#" = 1 ] && [ "$1" = narrow ]; then
    l ip link set "al$$" mtu 1340
    pair false true aes
    cat "$base/server.log" "$base/client.log"
    grep -q "mtu 1280" "$base/server.log"
    grep -q "mtu 1280" "$base/client.log"
    l ping -M do -c 3 -W 2 -s 1252 10.83.0.1
    r ping -6 -M do -c 3 -W 2 -s 1232 fd83::
    echo PASS
elif [ "$#" = 3 ] && [ "$1" = resilience ]; then
    . "$(dirname "$0")/resilience.sh"
elif [ "$#" = 1 ] && [ "$1" = dualstack ]; then
    pair true true aes
    ip netns exec "$right" iperf3 -s -6 -B fd83::1 >"$base/listener" 2>&1 &
    iperf=$!
    sleep .5
    l iperf3 -6 -c fd83::1 --bidir -t 7 -i 0 -f m >"$base/v6" || { cat "$base/v6"; exit 1; }
    cat "$base/v6"
    [ "$(grep -c 'receiver' "$base/v6")" -eq 2 ]
    grep -q 'epoch 2' "$base/server.log"
    grep -q 'epoch 2' "$base/client.log"
    l ping -M do -c 2 -W 2 -s 1372 10.83.0.1
    ip netns exec "$left" iperf3 -6 -c fd83::1 -t 5 >"$base/active" 2>&1 &
    loadpid=$!
    sleep 1
    kill -0 "$loadpid"
    kill -KILL "$s"
    wait "$s" 2>/dev/null || true
    s=
    sleep .5
    stop
    if l ip link show ap30 2>/dev/null || r ip link show ap31 2>/dev/null; then exit 1; fi
    echo PASS
elif [ "$#" = 3 ]; then
    pair "$@"
    verify
elif [ "$#" = 0 ]; then
    for suite in aes cha-cha; do
        for mode in 'false false' 'false true' 'true false' 'true true'; do
            pair $mode "$suite"
            verify
        done
    done
else
    echo 'use narrow, recovery, dualstack, resilience client_kernel server_kernel, soak seconds, bench rounds seconds samples cipher, or client_kernel server_kernel cipher' >&2
    exit 2
fi
