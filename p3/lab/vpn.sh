#!/bin/sh
# Run only in a fresh disposable Linux VM. Root namespace is the upstream ISP.
set -eu
test "${P3_DISPOSABLE_VM:-}" = yes || { echo 'requires P3_DISPOSABLE_VM=yes'; exit 1; }
work=$(mktemp -d)
cd "$work"
c() { ip netns exec p3c "$@"; }
g() { ip netns exec p3g "$@"; }
cleanup() {
  set +e
  for pid in ${client:-} ${server:-} ${web:-} ${udp:-} ${stream:-}; do kill "$pid" 2>/dev/null; done
  wait
  cat ./*.log
  ip netns del p3c
  ip netns del p3g
  rm -f /etc/netns/p3c/resolv.conf
  rmdir /etc/netns/p3c
  rm -rf "$work"
}
test ! -e /etc/netns/p3c
ip netns add p3c
ip netns add p3g
trap cleanup EXIT
mkdir -p /etc/netns/p3c
echo 'nameserver 192.0.2.2' >/etc/netns/p3c/resolv.conf
c ip link set lo up
g ip link set lo up
g sysctl -w net.ipv4.ip_forward=0
ip link add edge type veth peer name wan netns p3g
ip link set edge up
ip addr add 203.0.113.1/24 dev edge
ip -6 addr add 2001:db8:2::1/64 dev edge nodad
g ip link set wan up
g ip addr add 203.0.113.2/24 dev wan
g ip -6 addr add 2001:db8:2::2/64 dev wan nodad
g ip route add default via 203.0.113.1
g ip -6 route add default via 2001:db8:2::1
c ip link add home type veth peer name lan netns p3g
c ip addr add 192.0.2.1/24 dev home
c ip link set home up
c ip route add default via 192.0.2.2
g ip addr add 192.0.2.2/24 dev lan
g ip link set lan up
# A working, more specific direct route makes a failed kill switch observable.
ip link add direct type veth peer name bypass netns p3c
ip addr add 192.0.2.9/30 dev direct
ip link set direct up
c ip addr add 192.0.2.10/30 dev bypass
c ip link set bypass up
c ip route add 203.0.113.1/32 via 192.0.2.9
c ping -c 1 -W 2 203.0.113.1
mkdir www
echo internet-ok >www/index.html
python3 -m http.server 8080 --directory www --bind 203.0.113.1 &
web=$!
for n in $(seq 1 80); do
    if busybox wget -qO- http://203.0.113.1:8080/ 2>/dev/null | grep -q internet-ok; then break; fi
    sleep .25
done
busybox wget -T 5 -qO- http://203.0.113.1:8080/
for mode in full split; do
  set --
  if [ "$mode" = split ]; then set -- --route 203.0.113.0/24 --route 2001:db8:2::/64; fi
  aerop3 init-vpn "$mode" 192.0.2.2:42000 --dns 1.1.1.1 "$@"
  ip netns exec p3g aerop3 run "$mode/server/p3.toml" >"$mode-s.log" 2>&1 &
  server=$!
  ip netns exec p3c aerop3 run "$mode/client/p3.toml" >"$mode-c.log" 2>&1 &
  client=$!
  for i in $(seq 1 60); do grep -q 'userspace ready' "$mode-c.log" && break; sleep .25; done
  c ip route get 203.0.113.1
  c ip route get 203.0.113.1 | grep 'dev ap30'
  c ip route get 192.0.2.2 | grep 'dev home'
  c ip route get 1.1.1.1 | grep 'dev ap30'
  c grep 'nameserver 1.1.1.1' /etc/resolv.conf
  if [ "$mode" = full ]; then via=ap30; else via=home; fi
  c ip route get 8.8.4.4 | grep "dev $via"
  c ping -c 2 -W 2 203.0.113.1
  c ping -6 -c 2 -W 2 2001:db8:2::1
  c busybox wget -T 5 -qO- http://203.0.113.1:8080/ | grep internet-ok
  if [ "$mode" = full ] && [ "${P3_PUBLIC:-}" = yes ]; then
    c busybox nslookup example.com
    c python3 -c 'import urllib.request; r=urllib.request.urlopen("https://example.com/",timeout=10); assert r.status==200 and b"Example Domain" in r.read(); print("PUBLIC_HTTPS_OK")'
  fi
  if [ "$mode" = full ] && command -v iperf3 >/dev/null; then
    iperf3 -s -B 203.0.113.1 -1 >udp.log 2>&1 &
    udp=$!
    sleep 1
    c iperf3 -c 203.0.113.1 -u -b 64K -l 128 -t 3
    wait "$udp"
    udp=
    iperf3 -s -B 203.0.113.1 -1 >stream.log 2>&1 &
    stream=$!
    sleep 1
    c iperf3 -c 203.0.113.1 -R -b 4M -t 4
    wait "$stream"
    stream=
  fi
  g nft list ruleset
  kill -TERM "$server"
  wait "$server" || true
  server=
  sleep 1
  c nft list ruleset | grep 'ap30'
  if c ping -c 1 -W 1 203.0.113.1; then echo 'leak during outage'; exit 1; fi
  ip netns exec p3g aerop3 run "$mode/server/p3.toml" >>"$mode-s.log" 2>&1 &
  server=$!
  for i in $(seq 1 60); do [ "$(grep -c 'userspace ready' "$mode-c.log")" -ge 2 ] && break; sleep .25; done
  c ping -c 1 -W 2 203.0.113.1
  kill -TERM "$client"
  wait "$client" || true
  client=
  kill -TERM "$server"
  wait "$server" || true
  server=
  c grep 'nameserver 192.0.2.2' /etc/resolv.conf
  test "$(g cat /proc/sys/net/ipv4/ip_forward)" = 0
  test -z "$(g nft list ruleset)"
  test -z "$(c nft list ruleset)"
  c ping -c 1 -W 2 203.0.113.1
  echo "PASS $mode"
done
