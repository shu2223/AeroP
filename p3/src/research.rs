//! User-space gateway only. No listener, no transfer of host statistics.
use crate::{Channel, Config, Mode, Observation};
use std::{
    io::Write,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::*},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
static ACTIVE: AtomicBool = AtomicBool::new(false);
static COUNTS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
static BATCH: AtomicU64 = AtomicU64::new(0);
pub(crate) fn echo_port(c: &Config) -> Option<u16> {
    if c.mode != Mode::Gateway {
        return None;
    }
    std::env::var("AEROP_ECHO_PORT")
        .ok()?
        .parse()
        .ok()
        .filter(|p| *p >= 1024)
}
pub(crate) fn request(b: &[u8], c: &Config, port: u16) -> bool {
    let valid = (64..=1200).contains(&b.len())
        && b[0] == 69
        && b[9] == 17
        && b[6..8] == [0, 0]
        && b[12..16] == c.peer4.octets()
        && b[16..20] == c.local4.octets()
        && b[20..22] == [0xfb, 0x31]
        && b[22..24] == port.to_be_bytes()
        && b[24..26] == ((b.len() - 20) as u16).to_be_bytes()
        && b[28..36] == *b"AEROTLM1";
    if valid && ACTIVE.load(Relaxed) {
        BATCH.store(u64::from_be_bytes(b[36..44].try_into().unwrap()), Relaxed);
    }
    valid
}
pub(crate) enum EchoResult {
    Submitted,
    Limited,
    Failed,
}
struct Echo {
    batch: u64,
    seq: u64,
    result: EchoResult,
}
static ECHOES: std::sync::Mutex<Vec<Echo>> = std::sync::Mutex::new(Vec::new());
static SKIPPED: AtomicU64 = AtomicU64::new(0);
// Only called on validated research packets. Never wait on the log writer.
pub(crate) fn echo_result(packet: &[u8], result: EchoResult) {
    if !ACTIVE.load(Acquire) {
        return;
    }
    if let Ok(mut q) = ECHOES.try_lock()
        && q.len() < 32
    {
        q.push(Echo {
            batch: u64::from_be_bytes(packet[36..44].try_into().unwrap()),
            seq: u64::from_be_bytes(packet[44..52].try_into().unwrap()),
            result,
        });
    } else {
        SKIPPED.fetch_add(1, Relaxed);
    }
}
fn drain_echoes() -> String {
    let events = std::mem::take(&mut *ECHOES.lock().unwrap());
    let skipped = SKIPPED.swap(0, Relaxed);
    let body = events
        .into_iter()
        .map(|e| {
            let status = match e.result {
                EchoResult::Limited => "limited",
                EchoResult::Submitted => "submitted",
                EchoResult::Failed => "send_failed",
            };
            format!(
                r#"{{"measurement_id":"{:016x}","probe_sequence":{},"result":"{}"}}"#,
                e.batch, e.seq, status
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(r#","echoes":[{body}],"echo_skipped":{skipped}"#)
}
fn observe(o: Observation) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let (i, n) = match o {
        Observation::UdpSent(n) => (0, n),
        Observation::UdpReceived(n) => (1, n),
        Observation::Reordered => (6, 0),
        Observation::Rotated => (4, 0),
        Observation::SendQueueDrop => (5, 0),
    };
    COUNTS[i].fetch_add(1, Relaxed);
    if i < 2 {
        COUNTS[2 + i].fetch_add(n as u64, Relaxed);
    }
}
pub(crate) struct Guard {
    stop: std::sync::mpsc::Sender<()>,
    job: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Guard {
    fn drop(&mut self) {
        ACTIVE.store(false, Release);
        let _ = self.stop.send(());
        if let Some(h) = self.job.take() {
            let _ = h.join();
        }
    }
}
#[derive(Default)]
struct Resources {
    previous: std::collections::BTreeMap<String, (u64, u64)>,
    last: Option<Instant>,
}
impl Resources {
    fn cpu(&mut self, text: &str) -> (Option<f64>, Option<f64>) {
        let mut total = None;
        let mut peak: Option<f64> = None;
        for row in text.lines().take_while(|s| s.starts_with("cpu")) {
            let mut it = row.split_whitespace();
            let Some(key) = it.next() else { continue };
            let Ok(ticks) = it
                .take(8)
                .map(str::parse::<u64>)
                .collect::<Result<Vec<_>, _>>()
            else {
                continue;
            };
            if ticks.len() < 4 {
                continue;
            }
            let all = ticks.iter().sum::<u64>();
            let idle = ticks[3] + ticks.get(4).copied().unwrap_or(0);
            let Some((old, old_idle)) = self.previous.insert(key.to_owned(), (all, idle)) else {
                continue;
            };
            if all <= old || idle < old_idle || idle - old_idle > all - old {
                continue;
            }
            let usage = 100. * (1. - (idle - old_idle) as f64 / (all - old) as f64);
            if key == "cpu" {
                total = Some(usage)
            } else {
                peak = Some(peak.unwrap_or(0.).max(usage))
            }
        }
        (total, peak)
    }
    fn snapshot(&mut self) -> String {
        fn number<T: ToString>(n: Option<T>) -> String {
            n.map_or_else(|| "null".into(), |v| v.to_string())
        }
        let field = |file: &str, name: &str| {
            std::fs::read_to_string(file).ok().and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with(name))?
                    .split_whitespace()
                    .nth(1)?
                    .parse::<u64>()
                    .ok()
            })
        };
        let rss = number(field("/proc/self/status", "VmRSS:"));
        let available = number(field("/proc/meminfo", "MemAvailable:"));
        let (cpu, peak) = self.cpu(&std::fs::read_to_string("/proc/stat").unwrap_or_default());
        let dt = number(
            self.last
                .replace(Instant::now())
                .map(|t| t.elapsed().as_millis()),
        );
        let mut out = format!(
            r#","resource_interval_ms":{dt},"process_rss_kib":{rss},"machine_available_kib":{available},"system_cpu_percent":{},"max_core_cpu_percent":{}"#,
            number(cpu),
            number(peak)
        );
        if let Ok(name) = std::env::var("AEROP_TELEMETRY_INTERFACE")
            && !name.is_empty()
            && name.len() <= 15
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            for key in ["rx_bytes", "tx_bytes", "rx_dropped", "tx_dropped"] {
                let n = std::fs::read_to_string(format!("/sys/class/net/{name}/statistics/{key}"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok());
                out.push_str(&format!(r#","machine_{key}":{}"#, number(n)));
            }
        }
        out
    }
}
// Only regular files with this writer's random-name pattern are eligible.
fn rotate(root: &std::path::Path, current: &str) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut records = Vec::new();
    let mut size = 0u64;
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(token) = name
            .strip_prefix("gateway-")
            .and_then(|v| v.strip_suffix(".jsonl"))
        else {
            continue;
        };
        let (sid, part) = token.split_once('-').unwrap_or((token, "0"));
        if sid.len() != 32
            || !sid.bytes().all(|b| b.is_ascii_hexdigit())
            || part.parse::<u64>().is_err()
        {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file() {
            continue;
        }
        size += m.len();
        if sid == current {
            continue;
        }
        if let Ok(t) = m.modified() {
            records.push((t, m.len(), e.path()));
        }
    }
    records.sort_unstable();
    for (t, len, path) in records {
        if (size > 1_900_000_000 || t.elapsed().is_ok_and(|x| x.as_secs() > 14 * 86400))
            && std::fs::remove_file(path).is_ok()
        {
            size = size.saturating_sub(len);
        }
    }
}
pub(crate) fn start(c: &Config, ch: &Channel) -> Option<Guard> {
    use ring::rand::{SecureRandom, SystemRandom};
    if c.mode != Mode::Gateway || !cfg!(target_os = "linux") {
        return None;
    }
    let root = std::path::PathBuf::from(std::env::var_os("AEROP_TELEMETRY_DIR")?);
    if !root.is_absolute() || !root.is_dir() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if root.metadata().ok()?.permissions().mode() & 0o077 != 0 {
            return None;
        }
    }
    let mut random = [0u8; 16];
    SystemRandom::new().fill(&mut random).ok()?;
    let sid = format!("{:032x}", u128::from_ne_bytes(random));
    let path = root.join(format!("gateway-{sid}.jsonl"));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = std::io::BufWriter::new(opts.open(path).ok()?);
    if ACTIVE
        .compare_exchange(false, true, AcqRel, Relaxed)
        .is_err()
    {
        return None;
    }
    for n in &COUNTS {
        n.store(0, Relaxed)
    }
    BATCH.store(0, Relaxed);
    ECHOES.lock().unwrap().clear();
    SKIPPED.store(0, Relaxed);
    ch.observe(observe);
    let (stop, rx) = std::sync::mpsc::channel();
    let start = Instant::now();
    let budget = c
        .bandwidth_mbps
        .map_or_else(|| "null".into(), |n| n.to_string());
    let job=std::thread::Builder::new().name("gateway-stats".into()).spawn(move||{
 struct Reset;impl Drop for Reset{fn drop(&mut self){ACTIVE.store(false,Release);}}
 let _reset=Reset;rotate(&root,&sid);
 let mut resources=Resources::default();let mut last=0;for seq in 0u64..{
 if seq>0&&seq.is_multiple_of(86400){rotate(&root,&sid);
 let next=root.join(format!("gateway-{sid}-{seq}.jsonl"));
 let Ok(file)=opts.open(next)else{break};f=std::io::BufWriter::new(file);
 if seq>=14*86400{
 let old=seq-14*86400;
 let archive=if old==0{format!("gateway-{sid}.jsonl")}else{format!("gateway-{sid}-{old}.jsonl")};
 let _=std::fs::remove_file(root.join(archive));
 }
 }
 let done=seq!=0&&rx.recv_timeout(Duration::from_secs(1)).is_ok();
 let ts=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
 let now=start.elapsed().as_millis();let dt=now-last;last=now;
 let [tx,rx,up,down,rot,drop,reordered]=COUNTS.each_ref().map(|x|x.load(Relaxed));
 let id=BATCH.load(Relaxed);let link=if id==0{"null".into()}else{format!(r#""{id:016x}""#)};
 let echoes=drain_echoes();
 let extra=if seq%5==0{resources.snapshot()}else{String::new()};
 if writeln!(f,r#"{{"schema_version":1,"record_type":"gateway","timestamp_utc":{ts},"monotonic_time_ms":{now},"sample_sequence":{seq},"sample_interval_ms":{dt},"session_id":"{sid}","measurement_id":{link},"protocol_name":"AeroP","protocol_version":"3.1.0","data_source":"gateway","measurement_layer":"udp_payload","quality_flags":["measured"],"time_sync_error_ms":null,"unavailable_reasons":{{"time_sync_error_ms":"not_synchronized","node_id":"not_exported"}},"run_id":"{sid}","path_id":"{sid}","node_id":null,"packets_sent_total":{tx},"packets_received_total":{rx},"transport_tx_bytes":{up},"transport_rx_bytes":{down},"key_rotations":{rot},"out_of_order_packets":{reordered},"local_drop_packets":{drop},"bandwidth_limit_mbps":{budget},"closed":{done}{echoes}{extra}}}"#).is_err()||((seq%5==0||done)&&f.flush().is_err())||done{break}
 }
 }).ok();
    if job.is_none() {
        ACTIVE.store(false, Release);
    }
    Some(Guard { stop, job })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn echo_evidence_preserves_wire_sequence_without_payload() {
        let mut packet = [0u8; 64];
        packet[43] = 8;
        packet[51] = 33;
        packet[52..].fill(99);
        ACTIVE.store(true, Release);
        echo_result(&packet, EchoResult::Limited);
        ACTIVE.store(false, Release);
        let log = drain_echoes();
        assert!(log.contains(
            r#""measurement_id":"0000000000000008","probe_sequence":33,"result":"limited""#
        ));
        assert!(!log.contains("99"));
        assert_eq!(drain_echoes(), r#","echoes":[],"echo_skipped":0"#);
    }
    #[test]
    fn system_and_peak_require_valid_deltas() {
        let mut r = Resources::default();
        assert_eq!(
            r.cpu("cpu 10 0 0 10\ncpu0 8 0 0 2\ncpu1 2 0 0 8"),
            (None, None)
        );
        assert_eq!(
            r.cpu("cpu 20 0 0 20\ncpu0 18 0 0 2\ncpu1 2 0 0 18"),
            (Some(50.), Some(100.))
        );
        assert_eq!(r.cpu("cpu 1 0 0 0"), (None, None));
    }
}
