#![forbid(unsafe_code)]
use aerop3::{Cipher, Config, init, run, supervise};
use clap::{Parser, Subcommand};
use std::{net::SocketAddrV4, path::PathBuf};
#[derive(Parser)]
#[command(version, about = "AeroP/3 VPN and point-to-point tunnel")]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
    /// Create private, per-peer folders. The directory must not exist.
    Init {
        directory: PathBuf,
        client: SocketAddrV4,
        server: SocketAddrV4,
        #[arg(long, value_enum, default_value = "aes")]
        cipher: Cipher,
    },
    /// Create a Linux gateway and a NAT-capable full or split VPN client.
    InitVpn {
        directory: PathBuf,
        server: SocketAddrV4,
        #[arg(long, value_enum, default_value = "aes")]
        cipher: Cipher,
        /// Repeat for split tunneling. Omit to tunnel all Internet traffic.
        #[arg(long)]
        route: Vec<ipnet::IpNet>,
        #[arg(long, default_value = "1.1.1.1")]
        dns: Vec<std::net::IpAddr>,
    },
    /// Validate a configuration without touching network devices.
    Check { config: PathBuf },
    /// Maintain the link across transport failures. Ctrl+C stops it.
    Run {
        config: PathBuf,
        #[arg(long)]
        once: bool,
        /// Gracefully stop after this many seconds, including setup time.
        #[arg(long)]
        duration: Option<std::num::NonZeroU32>,
    },
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    match Args::parse().cmd {
        Cmd::Init {
            directory,
            client,
            server,
            cipher,
        } => init(&directory, client, server, cipher),
        Cmd::InitVpn {
            directory,
            server,
            cipher,
            route,
            dns,
        } => aerop3::init_vpn(&directory, server, cipher, route, dns),
        Cmd::Check { config } => {
            Config::read(&config)?;
            println!("valid P3 configuration");
            Ok(())
        }
        Cmd::Run {
            config,
            once,
            duration,
        } => {
            let c = Config::read(&config)?;
            let task = async {
                if once {
                    run(&c).await
                } else {
                    supervise(&c).await
                }
            };
            #[cfg(unix)]
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
            let stop = async {
                #[cfg(unix)]
                tokio::select! {s=tokio::signal::ctrl_c()=>s, _=term.recv()=>Ok(())}
                #[cfg(not(unix))]
                tokio::signal::ctrl_c().await
            };
            let deadline = async {
                if let Some(seconds) = duration {
                    tokio::time::sleep(std::time::Duration::from_secs(seconds.get().into())).await
                } else {
                    std::future::pending().await
                }
            };
            tokio::select! {biased; s=stop=>Ok(s?),_=deadline=>Ok(()),r=task=>r}
        }
    }
}
