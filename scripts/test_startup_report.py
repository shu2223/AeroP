import unittest
import io
import zipfile
import json
from startup_report import correlate, web_stats, describe_cpu, report

class TestCoverage(unittest.TestCase):
    def test_gateway_evidence(self):
        probes = [dict(measurement_id='x', probe_sequence=i, probe_status='timeout')
                  for i in range(5)]
        echoes = [dict(measurement_id='x', probe_sequence=i, result=r)
                  for i,r in enumerate(['submitted','limited','send_failed','submitted'])]
        rows = [dict(session_id='a', record_type='gateway', echoes=echoes+[echoes[-1]])]
        self.assertEqual(correlate(probes, rows),dict(
            timeout_after_submission=1, limited=1, gateway_send_failed=1, ambiguous=1, unknown=1))
        self.assertEqual(correlate([{'probe_status':'timeout'}], []), {'unknown':1})
        self.assertEqual(correlate([], []), {})

    def test_missing_cpu_is_not_attributed_to_ui(self):
        sample=dict(process_cpu_percent=99,busiest_thread_role="ui",ui_cpu_percent=1,
                    busiest_thread_cpu_percent=1,low_traffic=True)
        self.assertEqual(describe_cpu([sample])["high_below_1mbps"],{"unknown":1})

    def test_late_cpu_and_rtt_do_not_explain_startup(self):
        buffer=io.BytesIO()
        data={
            "connection_events":[dict(event="tunnel_ready",timestamp_utc=10,monotonic_time_ms=5)],
            "performance_samples":[dict(monotonic_time_ms=180005)],
            "traffic_distributions":[],
            "active_measurements":[dict(monotonic_time_ms=m,probe_status="reply",rtt_current_ms=r)
                                   for m,r in [(1000,20),(180000,500)]],
            "resource_usage":[dict(monotonic_time_ms=180000,process_cpu_percent=100)]
        }
        with zipfile.ZipFile(buffer,"w") as z:
            for table,rows in data.items():
                lines=[json.dumps(dict(r,run_id="r",session_id="s",path_id="p")) for r in rows]
                z.writestr(table+".jsonl",chr(10).join(lines))
        row=report(buffer,[],None)["sessions"][0]
        self.assertEqual(row["cpu_startup"]["high_samples"],0)
        self.assertEqual(row["cpu_full_path"]["high_samples"],1)
        self.assertEqual(row["startup_rtt_p95_ms"],20)
        self.assertEqual(row["rtt_p95_quality"],"low")

    def test_web_privacy_and_timing(self):
        entry = dict(startedDateTime="1970-01-01T00:00:04Z", _resourceType="image",
                     request=dict(url="https://private.invalid/a?token=xyz"),
                     response=dict(status=0, _error="net::ERR_TIMED_OUT",httpVersion="h3"),
                     time=3100, timings=dict(dns=-1,connect=1120,wait=5))
        report = web_stats([entry], 3500, 5000)
        self.assertEqual(report["images"],1)
        self.assertEqual(report["outcomes"], {"timeout":1})
        self.assertEqual(report["slow_phases"], {"connect":1})
        self.assertNotIn('private',json.dumps(report))
        self.assertEqual(web_stats([entry],4100,8800)["images"],0)

if __name__ == '__main__':
    unittest.main()
