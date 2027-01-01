"""Linux-only integration assertions for AeroP kernel setup, with no WAN traffic.

Run as root in a NEW empty network namespace. Pass the directory of the two
trusted Linux binaries. This check never connects to a host or loads SSH keys.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time


def emit(**kw):
    print("METRIC", json.dumps(kw, separators=(",", ":")), flush=True)


jobs = []


def start(cmd, **kwargs):
    p = sp.Popen(
        cmd.split(),
        stdin=sp.DEVNULL,
        stderr=kwargs.pop("stderr", sp.DEVNULL),
        stdout=kwargs.pop("stdout", sp.DEVNULL),
        **kwargs,
    )
    jobs.append(p)
    return p


def stop(p):
    if p.poll() is None:
        p.terminate()
    try:
        p.wait(3)
    except sp.TimeoutExpired:
        p.kill()
        p.wait()


def run(cmd):
    return sp.run(
        cmd.split(), capture_output=True, check=True, timeout=5, text=True
    ).stdout


def lab(sequence_fn, lifetime):
    peer = start(f"unshare -n -- sleep {lifetime}")
    time.sleep(0.12)
    assert os.readlink("/proc/%s/ns/net" % peer.pid) not in (
        os.readlink("/proc/self/ns/net"),
        os.readlink("/proc/1/ns/net"),
    )
    inside = "nsenter -t %s -n -- " % peer.pid
    run("ip link add vp0 type veth peer name vp1")
    run("ip link set vp1 netns %s" % peer.pid)
    for i, pre in enumerate(["", inside]):
        assert not run(pre + "ip route show default")
        run(pre + "ip link set lo up")
        run(pre + "ip addr add 192.0.2.%s/30 dev vp%s" % (i + 1, i))
        run(pre + "ip link set vp%s up" % i)
    run("./aerop-server init lab")
    sequence_fn(inside)


def pair(inside, label, options="", mismatch=False, unblock=None, on_ready=None):
    for name, a, b, other in [("server", 1, 2, "client"), ("client", 2, 1, "server")]:
        settings = "" if mismatch and name == "client" else options
        pin = hashlib.sha256(Path("lab", other, "cert.der").read_bytes()).hexdigest()
        Path(name + ".toml").write_text(
            f'identity="lab/{name}"\nlocal="192.0.2.{a}:34171"\nremote="192.0.2.{b}:34171"\nname="localhost"\npeer_sha256="{pin}"\n{settings}\n[device]\nname="apx"\nlocal4="10.89.0.{a}"\npeer4="10.89.0.{b}"\nlocal6="fd89::{a}"\npeer6="fd89::{b}"\n'
        )
    ctl = [start("./aerop-server kernel server.toml", stderr=sp.PIPE)]
    time.sleep(0.15)
    ctl.append(start(inside + "./aerop-client kernel client.toml", stderr=sp.PIPE))
    logs = [b"", b""]
    for p in ctl:
        os.set_blocking(p.stderr.fileno(), False)
    for _ in range(65):
        time.sleep(0.10)
        for k, p in enumerate(ctl):
            logs[k] += p.stderr.read() or b""
        if (
            (mismatch and any(b"parameters disagree" in e for e in logs))
            or any(p.poll() is not None for p in ctl)
            or all(b"kernel ready" in e for e in logs)
        ):
            break
    ready = all(b"kernel ready" in e for e in logs)
    try:
        emit(case=label, ready=ready)
        if unblock:
            unblock()
        if not ready:
            if mismatch and any(b"parameters disagree" in b for b in logs):
                return

            raise RuntimeError("session setup failed")
        assert not mismatch
        assert "dev apx" in run(inside + "ip route get 10.89.0.1")
        info = [
            json.loads(run(pre + "ip -j -d link show dev apx"))[0]
            for pre in ("", inside)
        ]
        mtu = info[0]["mtu"]
        assert mtu == info[1]["mtu"]
        for log in logs:
            if not {"paced_batches=true", "adaptive_mtu=true"}.intersection(
                options.splitlines()
            ):
                assert log.splitlines() == [b"AeroP kernel ready"]
            else:
                assert f"AeroP path mtu={mtu}".encode() in log.splitlines()
                assert b"AeroP kernel ready" in log.splitlines()
        emit(
            mtu=mtu,
            gso=info[0].get("gso_max_size"),
            ipv4=info[0].get("gso_ipv4_max_size"),
        )
        for family, dest, head in [("-4", "10.89.0.1", 28), ("-6", "fd89::1", 48)]:
            run(inside + f"ping {family} -n -c 1 -W 1 -M do -s {mtu-head} {dest}")
        for link in info:
            if "paced_batches=true" in options:
                rate = next(
                    int(line.split("=")[1])
                    for line in options.splitlines()
                    if line.startswith("bandwidth_mbps=")
                )
                expected = min(65536, max(4096, rate * 970 // (16 * (mtu + 72)) * mtu))
                assert link["gso_max_size"] == link["gso_ipv4_max_size"] == expected
        if on_ready:
            on_ready(inside, mtu)
        return mtu
    finally:
        for p in ctl[::-1]:
            stop(p)
            p.stderr.close()
        time.sleep(0.12)
        assert all(
            not run(pre + "ip xfrm state list nokeys").strip() for pre in ("", inside)
        )
        assert all(
            "10.89." not in run(pre + "ip xfrm policy")
            and "fd89:" not in run(pre + "ip xfrm policy")
            for pre in ("", inside)
        )
        assert all("apx" not in run(pre + "ip link") for pre in ("", inside))
        emit(clean=True)


def sequence(inside):
    adaptive = "adaptive_mtu=true"
    paced = "bandwidth_mbps=100\npaced_batches=true"
    pair(inside, "version mismatch", adaptive, mismatch=True)
    assert pair(inside, "default") == 1280
    full = pair(inside, "adaptive", adaptive)
    assert 1280 < full <= 1444
    assert pair(inside, "paced", paced) == 1280
    for invalid in ("paced_batches=true", paced + "\nburst_bytes=4096"):
        config = Path("server.toml").read_text().replace(paced, invalid)
        Path("invalid.toml").write_text(config)
        result = sp.run(
            ["./aerop-server", "kernel", "invalid.toml"],
            capture_output=True,
            timeout=3,
        )
        assert result.returncode != 0 and b"paced_batches needs" in result.stderr
    emit(rejected_invalid=True)
    run("tc qdisc add dev vp0 clsact")
    run(
        "tc filter add dev vp0 egress protocol ip u32 match ip protocol 50 0xff action drop"
    )

    def unblock():
        run("tc qdisc del dev vp0 clsact")

    assert pair(inside, "blocked ESP", adaptive + "\n" + paced, unblock=unblock) == 1280
    assert pair(inside, "combined", adaptive + "\n" + paced) > 1280
    for i, pre in enumerate(("", inside)):
        run(pre + f"ip link set vp{i} mtu 1400")
    assert 1280 <= pair(inside, "small underlay", adaptive) <= 1344


def isolated(bin_dir, sequence_fn, extra=(), lifetime=65):
    if not __debug__ or os.readlink("/proc/self/ns/net") == os.readlink(
        "/proc/1/ns/net"
    ):
        raise SystemExit("Use unshare -n with normal Python assertions")
    if (
        [d["ifname"] for d in json.loads(run("ip -j link"))] != ["lo"]
        or run("ip route")
        or run("ip -6 route")
    ):
        raise SystemExit("Expected an empty, disposable network namespace")
    root = bin_dir.resolve(strict=True)
    os.umask(0o077)
    old = Path.cwd()
    with tempfile.TemporaryDirectory(prefix="aerop-check-") as wd:
        try:
            os.chdir(wd)
            for role in ("aerop-client", "aerop-server", *extra):
                Path(role).symlink_to((root / role).resolve(strict=True))
            lab(sequence_fn, lifetime)
        finally:
            for p in reversed(jobs):
                stop(p)
            os.chdir(old)
    emit(cleanup=not Path(wd).exists())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path)
    isolated(parser.parse_args().bin_dir, sequence)
