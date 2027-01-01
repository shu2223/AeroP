#![forbid(unsafe_code)]
use aerop3::{Cipher, Config, init, run, supervise};
use clap::{Parser, Subcommand};
use std::{net::SocketAddrV4, path::PathBuf};
#[derive(Parser)]
#[command(version, about = "AeroP/3 point-to-point IP tunnel")]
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
    /// Validate a configuration without touching network devices.
    Check { config: PathBuf },
    /// Maintain the link across transport failures. Ctrl+C stops it.
    Run {
        config: PathBuf,
        #[arg(long)]
        once: bool,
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
        Cmd::Check { config } => {
            Config::read(&config)?;
            println!("valid P3 configuration");
            Ok(())
        }
        Cmd::Run { config, once } => {
            let c = Config::read(&config)?;
            let task = async {
                if once {
                    run(&c).await
                } else {
                    supervise(&c).await
                }
            };
            tokio::select! {r=task=>r,s=tokio::signal::ctrl_c()=>Ok(s?)}
        }
    }
}
