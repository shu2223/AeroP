"""Summarize paired diagnostics. Deliberately does not certify a performance win."""
import json
import math
import re
import statistics
import sys
from pathlib import Path


def require(ok, message):
    if not ok:
        raise ValueError(message)


def p95(values):
    return sorted(values)[math.ceil(.95 * len(values)) - 1]


def host_cpu(both, hz):
    # Includes iperf and background work. Do not attribute these ticks to a process.
    ticks = [list(map(int, line.split())) for line in re.findall(r"^cpu +([0-9 ]+)$", both, re.M)]
    require(hz > 0 and len(ticks) == 2 and min(map(len, ticks)) >= 7, "invalid CPU counters")
    busy = sum(ticks[1][i] - ticks[0][i] for i in (0, 1, 2, 5, 6))
    intervals = re.findall(r"([\d.]+)\s*-\s*([\d.]+)\s+sec.*? ([\d.]+) Mbits/sec\s+receiver", both)
    require(len(intervals) == 2 and busy > 0, "missing CPU interval")
    delivered = sum((float(b) - float(a)) * float(rate) * 125000 for a, b, rate in intervals)
    require(delivered > 0, "invalid receiver interval")
    return busy * 1e9 / hz / delivered


def parse(log, *, observe_loss=False):
    hz = re.findall(r"^CLK_TCK (\d+)$", log, re.M)
    require(len(hz) <= 1, "duplicate CLK_TCK")
    info = re.findall(r"^BENCH rounds=(\d+) seconds=(\d+) samples=(\d+) cipher=(\S+)", log, re.M)
    require(len(info) == 1, "expected one batch")
    rounds, seconds, samples = map(int, info[0][:3])
    require(rounds > 0 and samples >= 10 and seconds >= 2, "invalid settings")
    require(not re.search(r"FAILED|overran|BUG:|WARNING:|Oops:|panic", log), "failed run")
    rows = {}
    evidence = {"p3": [], "wg": []}
    lost = {p: {"idle": 0, "mixed": 0} for p in evidence}
    pairs = re.findall(r"^BEGIN (\d+) (p3|wg)\n(.*?)^END \1 \2$", log, re.M | re.S)
    require(len(pairs) == len(re.findall("^BEGIN ", log, re.M)) == 2*rounds, "incomplete run")
    for number, protocol, body in pairs:
        i = int(number)
        row = rows.setdefault(i, {})
        if "BACKEND " in body:
            found = re.findall(r"^BACKEND (kernel|userspace|wireguard) mtu=1400$", body, re.M)
            require(len(found) == body.count("BACKEND ") == 1, "invalid backend evidence")
            evidence[protocol].extend(found)
        require(1 <= i <= rounds and protocol not in row, "duplicate or invalid round")
        require(re.findall(r"^LOAD (\w+)", body, re.M) == ["up", "down", "both"], "load phases")
        probes = re.findall(r"(\d+) packets transmitted, (\d+) received", body)
        require(len(probes) == 2 and all(int(t) == samples and 0 < int(r) <= samples
                                        for t, r in probes), "inconsistent probe counts")
        for (_, received), phase in zip(probes, ("idle", "mixed")):
            missing = samples - int(received)
            require(observe_loss or not missing, "incomplete probes, retain raw log")
            lost[protocol][phase] += missing
        idle, up, down, both = re.split("^LOAD .*?$", body, flags=re.M)
        def times(section, index):
            data = list(map(float, re.findall(r"time=([\d.]+) ms", section)))
            require(len(data) == int(probes[index][1]), "missing RTTs")
            return data
        def rates(section):
            return list(map(float, re.findall(r"([\d.]+) Mbits/sec\s+receiver", section)))
        idle = times(idle, 0)
        upload, download = rates(up), rates(down)
        require(len(upload) == len(download) == 1 and len(rates(both)) == 2, "missing receivers")
        def duplex(label):
            return rates(next(line for line in both.splitlines() if label in line and "receiver" in line))[0]
        loaded = times(both, 1)
        values = dict(idle_p95_ms=p95(idle), mixed_excess_p95_ms=p95(loaded)-statistics.median(idle),
                      idle_p50_ms=statistics.median(idle), mixed_p50_ms=statistics.median(loaded),
                      idle_p99_ms=sorted(idle)[math.ceil(.99*len(idle))-1],
                      mixed_p99_ms=sorted(loaded)[math.ceil(.99*len(loaded))-1],
                      mixed_p95_ms=p95(loaded),
                      idle_received=len(idle), mixed_received=len(loaded),
                      up_mbps=upload[0], down_mbps=download[0],
                      simultaneous_up_mbps=duplex("TX-C"), simultaneous_down_mbps=duplex("RX-C"))
        require(all(v > 0 for k,v in values.items() if k.endswith("mbps")), "zero throughput")
        if hz:
            values["host_cpu_ns_per_byte"] = host_cpu(both, int(hz[0]))
        row[protocol] = values
    backend = "unknown"
    if any(evidence.values()):
        require(evidence["wg"] == ["wireguard"] * rounds and
                evidence["p3"] in (["kernel"] * rounds, ["userspace"] * rounds),
                "missing or inconsistent backend evidence")
        backend = evidence["p3"][0]
    medians = {p:{k:statistics.median(row[p][k] for row in rows.values()) for k in rows[1][p]} for p in ("p3","wg")}
    deltas = {str(i): {k: v - row["wg"][k] for k, v in row["p3"].items()} for i, row in rows.items()}
    return dict(diagnostic_only=True, observed_replies_only=observe_loss, lost=lost,
                backend=backend, rounds=rounds, seconds=seconds, samples=samples,
                paired_p3_minus_wg=deltas, profile=re.findall(r"^PROFILE (.*)$", log, re.M),
                cipher=info[0][3], medians=medians, raw=rows)


if __name__ == "__main__":
    import argparse
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("log", type=Path)
    cli.add_argument("--observe-loss", action="store_true",
                     help="Show RTTs of received probes and loss counts, never qualify this run")
    args = cli.parse_args()
    print(json.dumps(parse(args.log.read_text(encoding="utf8"), observe_loss=args.observe_loss), indent=2))
