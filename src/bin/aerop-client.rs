use aerop::{device::*, *};
use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::net::{TcpListener, UdpSocket};
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
    #[cfg(target_os = "linux")]
    Kernel {
        config: PathBuf,
    },
    Run {
        config: PathBuf,
    },
    V2 {
        config: PathBuf,
    },
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    server: SocketAddr,
    name: String,
    identity: PathBuf,
    #[serde(default)]
    profile: Profile,
    tcp: Option<Forward>,
    udp: Option<Forward>,
    device: Option<Device>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Forward {
    listen: SocketAddr,
    target: SocketAddr,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Direct {
    paths: Vec<Path>,
    key_file: PathBuf,
    peer_file: PathBuf,
    device: Device,
    #[serde(default)]
    replicate: bool,
}
#[derive(serde::Deserialize)]
struct Path {
    bind: SocketAddr,
    remote: SocketAddr,
}
async fn direct(c: Direct) -> Result<()> {
    let mut sockets = Vec::new();
    ensure!((1..=4).contains(&c.paths.len()), "path count");
    for p in c.paths {
        ensure!(!c.device.covers(p.remote.ip()), "routing loop");
        let s = UdpSocket::bind(p.bind).await?;
        s.connect(p.remote).await?;
        sockets.push(s);
    }
    let mut backend =
        v2::Backend::start(sockets, key(c.key_file)?, key(c.peer_file)?, c.replicate)?;
    backend.pump(&c.device.open()?, c.device.peers()).await
}
async fn run(c: Config) -> Result<()> {
    let mut caps = 0;
    let tcp = if let Some(f) = c.tcp {
        ensure!(f.listen.ip().is_loopback(), "only local forwards");
        caps |= wire::TCP;
        Some((TcpListener::bind(f.listen).await?, f.target))
    } else {
        None
    };
    let udp = if let Some(f) = c.udp {
        ensure!(f.listen.ip().is_loopback(), "only local forwards");
        caps |= wire::UDP;
        Some((Arc::new(UdpSocket::bind(f.listen).await?), f.target))
    } else {
        None
    };
    let dev = if let Some(d) = c.device {
        caps |= wire::IP;
        ensure!(!d.covers(c.server.ip()), "routing loop");
        Some((d.open()?, d.peers()))
    } else {
        None
    };
    ensure!(caps != 0, "no services");
    let client = Client::new(
        identity::Identity::load(c.identity)?,
        c.server.is_ipv6(),
        c.profile,
    )?;
    let mut delay = 100;
    loop {
        match client.connect(c.server, &c.name, caps).await {
            Ok(link) => {
                delay = 100;
                eprintln!("AeroP/1 ready");
                let link = Arc::new(link);
                let stream = async {
                    if let Some((listener, target)) = &tcp {
                        forward::tcp(link.clone(), listener, *target).await
                    } else {
                        std::future::pending().await
                    }
                };
                let packets = async {
                    if let Some((sock, target)) = &udp {
                        forward::udp(link.clone(), sock.clone(), *target, Duration::from_secs(60))
                            .await
                    } else {
                        std::future::pending().await
                    }
                };
                let tunnel = async {
                    if let Some((d, p)) = &dev {
                        loop {
                            if let Ok(mut lane) = link.tunnel().await {
                                let _ = lane.pump(d, *p).await;
                            }
                            tokio::time::sleep(Duration::from_millis(500)).await;
                        }
                    } else {
                        std::future::pending::<()>().await
                    }
                };
                tokio::select! {_=link.closed()=>{},r=stream=>r?,r=packets=>r?,_=tunnel=>{}}
                link.close();
            }
            Err(e) => eprintln!("session unavailable: {e}"),
        }
        tokio::time::sleep(Duration::from_millis(delay)).await;
        delay = (delay * 2).min(3000);
    }
}
#[tokio::main(worker_threads = 4)]
async fn main() -> Result<()> {
    let cmd = Args::parse().cmd;
    #[cfg(target_os = "linux")]
    let cmd = match cmd {
        Cmd::Kernel { config } => return kernel::run(read(config)?, false).await,
        other => other,
    };
    tokio::select! {r=async{match cmd{#[cfg(target_os="linux")] Cmd::Kernel{..}=>unreachable!(),Cmd::Run{config}=>run(read(config)?).await,Cmd::V2{config}=>direct(read(config)?).await}}=>r,_=tokio::signal::ctrl_c()=>Ok(())}
}
