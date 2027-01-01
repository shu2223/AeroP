//! Diagnostic client only. Mirrors the TCP workload, without changing aerop-bench.
//! Uses a single disposable endpoint in an isolated Linux test namespace.
#![forbid(unsafe_code)]
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    runtime::Builder,
};

const BYTES: u64 = 32 << 20;
const N: usize = 1000;
fn snapshot() -> Result<[u64; 7]> {
    let mut a = [0u64; 7];
    for dir in fs::read_dir("/proc/self/task")? {
        let task = dir?.path();
        let line = fs::read_to_string(task.join("schedstat"))?;
        let idx = if task.file_name().and_then(|n| n.to_str())
            == Some(std::process::id().to_string().as_str())
        {
            0
        } else {
            3
        };
        for (j, item) in line.split_whitespace().take(3).enumerate() {
            a[idx + j] += item.parse::<u64>()?
        }
    }
    let data = fs::read_to_string("/proc/net/snmp")?;
    let mut tcp = data.lines().filter(|l| l.starts_with("Tcp:"));
    let names = tcp.next().context("missing Tcp counters")?;
    let values = tcp.next().context("missing Tcp values")?;
    a[6] = names
        .split_whitespace()
        .zip(values.split_whitespace())
        .find(|(k, _)| *k == "RetransSegs")
        .context("missing retrans")?
        .1
        .parse()?;
    Ok(a)
}
async fn receive(s: &mut tokio::net::tcp::OwnedReadHalf) -> Result<()> {
    let mut buf = [0; 65536];
    let mut left = BYTES as usize;
    while left != 0 {
        let n = s.read(&mut buf[..left.min(65536)]).await?;
        ensure!(n > 0, "short read");
        left -= n;
    }
    Ok(())
}
async fn send(s: &mut tokio::net::tcp::OwnedWriteHalf) -> Result<()> {
    let b = [0x51; 65536];
    for _ in 0..BYTES / 65536 {
        s.write_all(&b).await?;
    }
    Ok(())
}
async fn sample() -> Result<()> {
    let k = aerop::device::key(Path::new("probe.key"))?;
    let s = TcpStream::connect("10.89.0.1:34340").await?;
    s.set_nodelay(true)?;
    let (mut r, mut w) = s.into_split();
    w.write_all(&k).await?;
    let mut trace = Vec::new();
    for _ in 0..2 {
        for op in 0..4u8 {
            let mut rtts = Vec::new();
            let before = snapshot()?;
            let start = Instant::now();
            if op == 0 {
                for j in 0..N {
                    let t = Instant::now();
                    let mut h = [0u8; 9];
                    h[1..].copy_from_slice(&(j as u64).to_be_bytes());
                    w.write_all(&h).await?;
                    ensure!(r.read_u64().await? == j as u64, "bad sequence");
                    rtts.push(t.elapsed().as_nanos() as u64);
                }
            } else {
                let mut h = [op; 9];
                h[1..].copy_from_slice(&BYTES.to_be_bytes());
                w.write_all(&h).await?;
                match op {
                    1 => send(&mut w).await?,
                    2 => receive(&mut r).await?,
                    _ => {
                        tokio::try_join!(send(&mut w), receive(&mut r))?;
                    }
                }
                if op != 2 {
                    ensure!(r.read_u64().await? == BYTES, "receipt");
                }
            }
            let elapsed = start.elapsed().as_nanos() as u64;
            let after = snapshot()?;
            let mut row = vec![elapsed];
            for (a, b) in after.into_iter().zip(before) {
                row.push(a.checked_sub(b).context("counter regressed")?);
            }
            trace.push(row);
            if op == 0 {
                trace.push(rtts);
            }
        }
    }
    println!("{}", json!({"trace":trace}));
    Ok(())
}
fn main() -> Result<()> {
    ensure!(
        fs::read_link("/proc/self/ns/net")? != fs::read_link("/proc/1/ns/net")?,
        "isolated namespace required"
    );
    let mode = std::env::args().nth(1);
    let mut runtime = match mode.as_deref() {
        Some("workers" | "task") => {
            let mut b = Builder::new_multi_thread();
            b.worker_threads(2);
            b
        }
        Some("local") => Builder::new_current_thread(),
        _ => anyhow::bail!("use workers, task or local"),
    };
    runtime.enable_all().build()?.block_on(async {
        let probe = tokio::time::timeout(Duration::from_secs(25), sample());
        // Keep the same two-worker runtime and workload. Only the
        // connection's placement differs from the root future.
        if mode.as_deref() == Some("task") {
            tokio::spawn(probe).await??
        } else {
            probe.await?
        }
    })
}
