# Sourced inside pair.sh's private namespaces.
expect_link() {
    for i in $(seq 1 50); do
        if l ip link show dev ap30 2>/dev/null | grep -q "mtu $1 " &&
           r ip link show dev ap31 2>/dev/null | grep -q "mtu $1 " &&
           l ping -c1 -W1 -M do -s "$(($1 - 28))" 10.83.0.1 >/dev/null; then
            echo "online mtu=$1"
            return
        fi
        sleep .3
    done
    cat "$base/server.log" "$base/client.log"
    exit 1
}
renew=20
pair "$2" "$3" aes
expect_link 1400
l ip link set "al$$" mtu 1340
expect_link 1280
l ip link set "al$$" mtu 1500
expect_link 1400
kill -KILL "$s"
wait "$s" 2>/dev/null || true
s=
sleep 1
ip netns exec "$right" "$bin" run "$folder/server/p3.toml" >>"$base/server.log" 2>&1 &
s=$!
expect_link 1400
r ping -6 -c 2 -i .2 -W 2 fd83:: >/dev/null
cat "$base/server.log" "$base/client.log"
echo PASS
