"""Score paired measurements only. Host provenance and release checks are separate."""
from math import comb
from pathlib import Path
from statistics import median
import json
import sys

from report import parse

TARGETS = {
    "idle_p95_ms": -0.20,
    "mixed_excess_p95_ms": -0.30,
    "up_mbps": 0.20,
    "down_mbps": 0.20,
    "simultaneous_up_mbps": 0.20,
    "simultaneous_down_mbps": 0.20,
    "host_cpu_ns_per_byte": -0.15,
}


def evaluate(data):
    rows = list(data["raw"].values())
    complete = (data["backend"] == "kernel" and not data["profile"] and not data["observed_replies_only"]
                and len(rows) == data["rounds"] >= 30 and data["samples"] >= 100)
    scores = {}
    for metric, target in TARGETS.items():
        gains = []
        for pair in rows:
            a, b = pair["p3"].get(metric), pair["wg"].get(metric)
            if a is None or b is None or b <= 0:
                continue
            # A negative extra RTT can occur when a sleeping CPU wakes up.
            # Do not claim more than a 100% reduction in queuing delay.
            gains.append(1 - max(0, a)/b if target < 0 else a/b - 1)
        wins = sum(x > abs(target) + 1e-12 for x in gains)
        losses = sum(x < abs(target) - 1e-12 for x in gains)
        n = wins + losses
        tail = sum(comb(n, k) for k in range(min(wins, losses) + 1))
        p = min(1., 2 * tail / (2 ** n))
        a = data["medians"]["p3"].get(metric)
        b = data["medians"]["wg"].get(metric)
        gain = None
        if a is not None and b is not None and b > 0:
            gain = 1 - max(0, a)/b if target < 0 else a/b - 1
        scores[metric] = dict(target_gain=abs(target), median_gain=gain,
                              median_paired_gain=median(gains) if gains else None,
                              target_pairs=wins, non_tied_pairs=n, sign_p=p,
                              passed=complete and len(gains) == len(rows) and wins > losses and p < .05 / 14
                              and gain is not None and gain + 1e-12 >= abs(target))
    return dict(statistical_targets_met=all(m["passed"] for m in scores.values()),
                scope="statistics only; verify kernel build and host separately",
                complete_kernel_batch=complete, paired=scores)


if __name__ == "__main__":
    result = parse(Path(sys.argv[1]).read_text(encoding="utf-8"))
    print(json.dumps(evaluate(result), indent=2))
