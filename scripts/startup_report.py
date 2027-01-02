"""Offline correlation. Never prints request URLs, headers, cookies, or node identifiers."""
import argparse
import collections
import datetime
import json
import math
import zipfile

Counter = collections.Counter


def key(row):
    return row.get("measurement_id"), row.get("probe_sequence")


def correlate(probes, gateway):
    """A missing gateway row cannot distinguish uplink loss from incomplete logging."""
    results = Counter()
    events = collections.defaultdict(list)
    seen = Counter(map(key, probes))
    for row in gateway:
        if row.get("record_type") == "gateway":
            for event in row.get("echoes", []):
                events[key(event)].append(event.get("result"))
    for probe in probes:
        status = probe.get("probe_status")
        if status != "timeout":
            results[status if status in ("reply", "interrupted", "send_failed") else "unknown"] += 1
            continue
        k = key(probe)
        if None in k or not events[k]:
            results["unknown"] += 1
        elif seen[k] != 1 or len(events[k]) != 1:
            results["ambiguous"] += 1
        else:
            results[{"submitted": "timeout_after_submission", "limited": "limited",
                     "send_failed": "gateway_send_failed"}.get(events[k][0], "unknown")] += 1
    return dict(results)


def web_stats(entries, start, end):
    counts, phases = Counter(), Counter()
    images = slow = 0
    for item in entries:
        try:
            stamp = datetime.datetime.fromisoformat(item["startedDateTime"].replace("Z", "+00:00"))
            if stamp.tzinfo is None or not start <= stamp.timestamp()*1000 < end:
                continue
        except (ValueError, KeyError, TypeError, OverflowError):
            continue
        response = item.get("response") or {}
        mime = (response.get("content") or {}).get("mimeType", "")
        if item.get("_resourceType") != "image" and not str(mime).lower().startswith("image/"):
            continue
        images += 1
        status = response.get("status") or 0
        error = str(response.get("_error") or item.get("_error") or "").upper()
        if isinstance(status, int) and 400 <= status < 600:
            label = f"http_{status//100}xx"
        elif error or not status:
            label = next((name for word, name in [
                ("NAME_NOT_RESOLVED","dns"), ("DNS","dns"), ("TIMED_OUT","timeout"),
                ("RESET","reset"), ("QUIC","quic"), ("SSL","tls"), ("CERT","tls"),
                ("BLOCKED","blocked"), ("ABORT","aborted")] if word in error), "unclassified")
        else:
            label = "http_response"
        counts[label] += 1
        if (item.get("time") or 0) >= 1000:
            slow += 1
        for phase in ("blocked","dns","connect","ssl","wait","receive"):
            if ((item.get("timings") or {}).get(phase) or 0) >= 1000:
                phases[phase] += 1
    return dict(images=images, over_1s=slow, outcomes=dict(counts), slow_phases=dict(phases))


def rows(archive, name):
    with archive.open(name+".jsonl") as f:
        for line in f:
            yield json.loads(line)


def scope(row):
    return tuple(row.get(k) for k in ("run_id","session_id","path_id"))


def describe_cpu(samples):
    roles = Counter()
    low = Counter()
    for sample in samples:
        cpu = sample.get("process_cpu_percent") or 0
        if cpu < 90:
            continue
        role = sample.get("busiest_thread_role")
        covered = sum(sample.get(k+"_cpu_percent") or 0
                      for k in ("ui","runtime","collector","other"))
        if role not in ("ui","runtime","collector","other") or not 0.8*cpu <= covered <= 1.2*cpu:
            role = "unknown"
        elif (sample.get("busiest_thread_cpu_percent") or 0) < cpu/2:
            role = "distributed"
        roles[role] += 1
        if sample.get("low_traffic"):
            low[role] += 1
    return dict(high_samples=sum(roles.values()), busiest_roles=dict(roles),
                high_below_1mbps=dict(low))


def report(path, logs, har):
    starts = {}
    windows = collections.defaultdict(list)
    resources = collections.defaultdict(list)
    intervals = collections.defaultdict(list)
    probes = []
    with zipfile.ZipFile(path) as z:
        for v in rows(z,"connection_events"):
            if v.get("event") in ("tunnel_ready","observation_started"):
                starts[scope(v)] = v
        for v in rows(z,"active_measurements"):
            probes.append({k:v.get(k) for k in ("measurement_id","probe_sequence","probe_status",
                          "run_id","session_id","path_id","monotonic_time_ms","rtt_current_ms")})
        for v in rows(z,"traffic_distributions"):
            if v.get("data_source")=="startup":
                windows[scope(v)].append(v)
        for v in rows(z,"resource_usage"):
            if scope(v) in starts and (v.get("process_cpu_percent") or 0)>=90:
                resources[scope(v)].append(v)
        for v in rows(z,"performance_samples"):
            k = scope(v)
            if k not in starts:
                continue
            up,down = v.get("upload_mbps"), v.get("download_mbps")
            speed = None if up is None or down is None else up+down
            intervals[k].append((v["monotonic_time_ms"],v.get("sample_interval_ms") or 0,speed))
    def gateway():
        for filename in logs:
            with open(filename,encoding="utf-8-sig") as f:
                for line in f:
                    if line.strip():
                        yield json.loads(line)
    entries = None
    if har:
        with open(har,encoding="utf-8-sig") as f:
            entries = json.load(f)["log"]["entries"]
    result = []
    for k,start in starts.items():
        origin = start["timestamp_utc"]
        base = start["monotonic_time_ms"]
        spans = sorted(intervals[k])
        duration = min(120000,max(0,spans[-1][0]-base)) if spans else 0
        def initial(v):
            return 0 <= v["monotonic_time_ms"]-base <= duration
        early = windows[k]
        item = dict(start_utc_ms=origin, observed_start_ms=duration,
                    partial_start=start["event"]!="tunnel_ready", startup_windows=len(early))
        if early:
            item["headers"]={f:sum(v.get(f,0) for v in early) for f in (
                "syn_v4","syn_v6","syn_repeat","syn_ack_matched","syn_no_reply_3s",
                "syn_rejected","syn_reply_late","tcp_reset_up","tcp_reset_down",
                "udp53_up","udp53_down","udp443_up","udp443_down","mtu_rejected",
                "icmp_too_big","startup_skipped")}
            item["syn_response_max_ms"]=max((v["syn_response_max_ms"] for v in early
                                             if v.get("syn_response_max_ms") is not None),default=None)
        if entries is not None:
            item["images"] = web_stats(entries,origin,origin+duration)
        # Match the CPU interval to the overlapping portion of each rate window.
        first=0
        for v in sorted(resources[k],key=lambda x:x["monotonic_time_ms"]):
            b=v["monotonic_time_ms"]
            dt=v.get("sample_interval_ms") or 0
            a=b-dt
            while first<len(spans) and spans[first][0]<=a:
                first+=1
            total=covered=0
            for i in range(first,len(spans)):
                end,length,speed=spans[i]
                if end-length>=b:
                    break
                if speed is not None:
                    overlap=max(0,min(end,b)-max(end-length,a))
                    covered+=overlap
                    total+=speed*overlap
            v["low_traffic"]=covered>0 and covered==dt and total/covered<1
        item["cpu_startup"]=describe_cpu(v for v in resources[k] if initial(v))
        item["cpu_full_path"]=describe_cpu(resources[k])
        times=sorted(p["rtt_current_ms"] for p in probes if scope(p)==k and initial(p)
                     and p["probe_status"]=="reply" and p["rtt_current_ms"] is not None)
        item["startup_rtt_samples"]=len(times)
        item["startup_rtt_p95_ms"]=times[math.ceil(.95*len(times))-1] if times else None
        item["rtt_p95_quality"]="unavailable" if not times else "low" if len(times)<100 else "normal"
        result.append(item)
    return dict(sessions=result,probe_outcomes_all=correlate(probes,gateway()))


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive")
    parser.add_argument("--gateway",action="append",default=[])
    parser.add_argument("--har",help="Optional local browser HAR, never uploaded")
    args=parser.parse_args()
    print(json.dumps(report(args.archive,args.gateway,args.har),indent=2))
