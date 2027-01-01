"""Exercise the parser without privileged access."""
import unittest
from report import parse


def sample():
    ping = "".join(f"64 bytes time={i} ms\n" for i in range(1, 11))
    ping += "10 packets transmitted, 10 received, 0% packet loss\n"
    body = (
        f"IDLE\n{ping}LOAD up\n[5] 75 Mbits/sec receiver\n"
        "LOAD down\n[5] 63 Mbits/sec receiver\n"
        f"LOAD both\n{ping}[5][TX-C] 45 Mbits/sec receiver\n"
        "[7][RX-C] 38 Mbits/sec receiver\n"
    )
    return "BENCH rounds=1 seconds=3 samples=10 cipher=aes\n" + "".join(
        f"BEGIN 1 {p}\n{body}END 1 {p}\n" for p in ("wg","p3"))


class ReportTests(unittest.TestCase):
    def test_loss_is_visible_and_not_eligible(self):
        from qualify import evaluate
        data = sample().replace("64 bytes time=10 ms\n", "", 1).replace("10 received", "9 received", 1)
        with self.assertRaises(ValueError):
            parse(data)
        diagnostics = parse(data, observe_loss=True)
        self.assertEqual(diagnostics["lost"]["wg"], {"idle": 1, "mixed": 0})
        self.assertEqual(diagnostics["lost"]["p3"], {"idle": 0, "mixed": 0})
        self.assertEqual(diagnostics["raw"][1]["wg"]["idle_p95_ms"], 9)
        self.assertFalse(evaluate(diagnostics)["statistical_targets_met"])
        with self.assertRaises(ValueError):
            parse(data.replace("9 received", "8 received", 1), observe_loss=True)

    def test_gate_requires_all_directions_and_repeated_pairs(self):
        from qualify import evaluate
        data = parse(sample())
        self.assertFalse(evaluate(data)["statistical_targets_met"])
        row = data["raw"][1]
        for protocol, rate in (("wg", 100), ("p3", 125)):
            values = row[protocol]
            for key in values:
                values[key] = rate if key.endswith("mbps") else (10 if protocol == "wg" else 5)
            values["host_cpu_ns_per_byte"] = 100 if protocol == "wg" else 80
        data.update(backend="kernel", rounds=30, samples=100, medians=row, raw={i: row for i in range(1,31)})
        self.assertTrue(evaluate(data)["statistical_targets_met"])
        row["p3"]["simultaneous_down_mbps"] = 119
        self.assertFalse(evaluate(data)["statistical_targets_met"])
        row["p3"]["simultaneous_down_mbps"] = 125
        row["p3"]["simultaneous_down_mbps"] = 120
        self.assertFalse(evaluate(data)["statistical_targets_met"])
        row["p3"]["simultaneous_down_mbps"] = 125
        data["profile"] = ["iperf3 per-direction target 500M"]
        self.assertFalse(evaluate(data)["statistical_targets_met"])

    def test_backend_evidence(self):
        data = sample().replace("BEGIN 1 p3", "BEGIN 1 p3\nBACKEND kernel mtu=1400")
        data = data.replace("BEGIN 1 wg", "BEGIN 1 wg\nBACKEND wireguard mtu=1400")
        self.assertEqual(parse(data)["backend"], "kernel")
        self.assertEqual(parse(data)["medians"]["p3"]["idle_p99_ms"], 10)
        self.assertEqual(parse(data)["medians"]["p3"]["mixed_p50_ms"], 5.5)
        self.assertEqual(parse(sample())["backend"], "unknown")
        with self.assertRaises(ValueError):
            parse(data.replace("mtu=1400", "mtu=1380", 1))
        with self.assertRaises(ValueError):
            parse(data.replace("BACKEND kernel mtu=1400", ""))

    def test_host_cpu_normalization(self):
        interval = "cpu  10 0 90 10 0 0 0 0\ncpu  25 0 100 13 1 0 0 0\n"
        data = "CLK_TCK 100\n" + sample().replace("LOAD both\n", "LOAD both\n"+interval)
        data = data.replace("45 Mbits", "0.00-2.00   sec 10 MBytes 45 Mbits")
        data = data.replace("38 Mbits", "0.00-2.00 sec 9 MBytes 38 Mbits")
        result = parse(data)
        self.assertAlmostEqual(result["medians"]["p3"]["host_cpu_ns_per_byte"], 250e6 / 20.75e6)
        self.assertEqual(result["paired_p3_minus_wg"]["1"]["up_mbps"], 0)
        with self.assertRaises(ValueError):
            parse(data.replace("CLK_TCK 100", "CLK_TCK 0"))

    def test_keeps_directions(self):
        r = parse(sample())
        self.assertTrue(r["diagnostic_only"])
        m = r["medians"]["p3"]
        self.assertEqual(m["simultaneous_up_mbps"],45)
        self.assertEqual(m["simultaneous_down_mbps"],38)
        self.assertEqual(m["mixed_excess_p95_ms"],4.5)

    def test_incomplete_runs_rejected(self):
        for a,b in [("10 received","9 received"),("END 1 wg",""),
                    ("45 Mbits/sec","invalid"),("rounds=1","rounds=2"),
                    ("LOAD both","overran"),("BEGIN 1 p3","FAILED")]:
            with self.subTest(a=a), self.assertRaises(ValueError):
                parse(sample().replace(a,b,1))


if __name__ == "__main__":
    unittest.main()
