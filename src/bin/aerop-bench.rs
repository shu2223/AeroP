//! Receiver-confirmed application goodput. Identical requests over TCP or native Quinn.
use aerop::{Profile, identity::Identity, transport};
use anyhow::{Result, bail, ensure};
use clap::{Parser, Subcommand};
use serde_json::json;
use std::{
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
    Listen {
        bind: SocketAddr,
        #[arg(long)]
        native: Option<PathBuf>,
        #[arg(long)]
        access: Option<PathBuf>,
    },
    Run {
        address: SocketAddr,
        #[arg(long)]
        native: Option<PathBuf>,
        #[arg(long)]
        access: Option<PathBuf>,
        #[arg(long, default_value = "localhost")]
        name: String,
        #[arg(long, default_value_t = 5)]
        rounds: usize,
        #[arg(long, default_value_t = 1000)]
        samples: usize,
        #[arg(long, default_value_t = 8388608)]
        bytes: u64,
    },
}
type Key = Option<[u8; 32]>;
fn token(p: Option<PathBuf>) -> Result<Key> {
    p.map(aerop::device::key).transpose()
}
async fn send(w: &mut (impl AsyncWrite + Unpin), mut n: u64) -> Result<()> {
    let block = [0x51; 65536];
    while n != 0 {
        let k = n.min(65536);
        w.write_all(&block[..k as usize]).await?;
        n -= k;
    }
    Ok(())
}
async fn receive(r: &mut (impl AsyncRead + Unpin), n: u64) -> Result<()> {
    let mut left = n;
    let mut buf = [0; 65536];
    while left > 0 {
        let n = r.read(&mut buf[..left.min(65536) as usize]).await?;
        ensure!(n != 0, "short transfer");
        left -= n as u64;
    }
    Ok(())
}
async fn serve(
    mut r: impl AsyncRead + Unpin,
    mut w: impl AsyncWrite + Unpin,
    key: Key,
) -> Result<()> {
    if let Some(k) = key {
        let mut x = [0; 32];
        r.read_exact(&mut x).await?;
        ensure!(x == k, "bad access tag")
    }
    loop {
        let op = r.read_u8().await?;
        let n = r.read_u64().await?;
        ensure!(n <= 1 << 30, "limit");
        match op {
            0 => w.write_u64(n).await?,
            1 => {
                receive(&mut r, n).await?;
                w.write_u64(n).await?;
            }
            2 => send(&mut w, n).await?,
            3 => {
                tokio::try_join!(send(&mut w, n), receive(&mut r, n))?;
                w.write_u64(n).await?;
            }
            _ => bail!("unsupported"),
        }
    }
}
async fn listen(a: SocketAddr, native: Option<PathBuf>, k: Key) -> Result<()> {
    let limit = std::sync::Arc::new(tokio::sync::Semaphore::new(128));
    if let Some(p) = native {
        let mut cfg = Identity::load(p)?.server()?;
        cfg.transport_config(transport(Profile::Cubic));
        let ep = quinn::Endpoint::server(cfg, a)?;
        while let Some(request) = ep.accept().await {
            let lease = limit.clone().acquire_owned().await?;
            tokio::spawn(async move {
                let _lease = lease;
                if let Ok(Ok(c)) = timeout(Duration::from_secs(8), request).await {
                    while let Ok((w, r)) = c.accept_bi().await {
                        let _ = timeout(Duration::from_secs(600), serve(r, w, k)).await;
                    }
                }
            });
        }
    } else {
        ensure!(
            a.ip().is_loopback() || k.is_some(),
            "non-loopback probe needs disposable --access file"
        );
        let listener = TcpListener::bind(a).await?;
        loop {
            let lease = limit.clone().acquire_owned().await?;
            let (s, _) = listener.accept().await?;
            s.set_nodelay(true)?;
            tokio::spawn(async move {
                let _lease = lease;
                let (r, w) = s.into_split();
                let _ = timeout(Duration::from_secs(600), serve(r, w, k)).await;
            });
        }
    }
    Ok(())
}
async fn run(
    mut r: impl AsyncRead + Unpin,
    mut w: impl AsyncWrite + Unpin,
    k: Key,
    rounds: usize,
    samples: usize,
    bytes: u64,
) -> Result<()> {
    ensure!(
        (1..=100000).contains(&samples)
            && (1..=1000).contains(&rounds)
            && (1..=1 << 30).contains(&bytes),
        "out of bounds"
    );
    if let Some(k) = k {
        w.write_all(&k).await?;
    }
    for i in 0..=rounds {
        let mut latency = vec![];
        for j in 0..samples {
            let start = Instant::now();
            let mut header = [0; 9];
            header[1..].copy_from_slice(&(j as u64).to_be_bytes());
            w.write_all(&header).await?;
            ensure!(r.read_u64().await? == j as u64, "probe mismatch");
            latency.push(start.elapsed().as_nanos() as u64);
        }
        let mut rates = [0.; 3];
        for op in 1..=3 {
            let mut header = [op; 9];
            header[1..].copy_from_slice(&bytes.to_be_bytes());
            let start = Instant::now();
            w.write_all(&header).await?;
            match op {
                1 => send(&mut w, bytes).await?,
                2 => receive(&mut r, bytes).await?,
                _ => {
                    tokio::try_join!(send(&mut w, bytes), receive(&mut r, bytes))?;
                }
            }
            if op != 2 {
                ensure!(r.read_u64().await? == bytes, "receipt mismatch");
            }
            rates[op as usize - 1] = bytes as f64 * 8.0 / 1e6 / start.elapsed().as_secs_f64();
        }
        if i > 0 {
            let mut sorted = latency.clone();
            sorted.sort_unstable();
            println!(
                "{}",
                json!({"round":i,"bytes":bytes,"up_mbps":rates[0],"down_mbps":rates[1],"duplex_each_mbps":rates[2],"median_us":sorted[samples/2]as f64/1000.,"p95_us":sorted[(samples*95).div_ceil(100)-1]as f64/1000.,"rtt_ns":latency})
            );
        }
    }
    Ok(())
}
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    match Args::parse().cmd {
        Cmd::Listen {
            bind,
            native,
            access,
        } => listen(bind, native, token(access)?).await,
        Cmd::Run {
            address,
            native,
            name,
            rounds,
            samples,
            bytes,
            access,
        } => {
            let k = token(access)?;
            timeout(Duration::from_secs(600), async {
                if let Some(path) = native {
                    let mut cfg = Identity::load(path)?.client()?;
                    cfg.transport_config(transport(Profile::Cubic));
                    let ep = quinn::Endpoint::client(
                        if address.is_ipv4() {
                            "0.0.0.0:0"
                        } else {
                            "[::]:0"
                        }
                        .parse()?,
                    )?;
                    let c = ep.connect_with(cfg, address, &name)?.await?;
                    let (w, r) = c.open_bi().await?;
                    run(r, w, k, rounds, samples, bytes).await
                } else {
                    let s = TcpStream::connect(address).await?;
                    s.set_nodelay(true)?;
                    let (r, w) = s.into_split();
                    run(r, w, k, rounds, samples, bytes).await
                }
            })
            .await?
        }
    }
}
