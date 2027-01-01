use aerop::{device::*, *};
use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use std::{net::SocketAddr, path::PathBuf, sync::Arc};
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
    Init {
        dir: PathBuf,
        #[arg(default_value = "localhost")]
        name: String,
    },
    Serve {
        config: PathBuf,
    },
    Check {
        config: PathBuf,
    },
    Control {
        path: String,
        key_file: PathBuf,
        command: String,
    },
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    listen: SocketAddr,
    identity: PathBuf,
    policy: Policy,
    device: Option<Device>,
    control: Option<String>,
    control_key: Option<PathBuf>,
    client_sha256: Option<String>,
}
fn checked(p: PathBuf) -> Result<(Config, identity::Identity)> {
    let cfg: Config = read(p)?;
    cfg.policy.validate()?;
    if let Some(d) = &cfg.device {
        d.validate()?;
    }
    ensure!(
        cfg.device.is_some() == cfg.policy.tunnel,
        "device/tunnel mismatch"
    );
    ensure!(
        cfg.control.is_some() == cfg.control_key.is_some(),
        "incomplete control config"
    );
    if let Some(k) = &cfg.control_key {
        key(k)?;
    }
    if let Some(pin) = &cfg.client_sha256 {
        ensure!(hex::decode(pin)?.len() == 32, "invalid client fingerprint")
    }
    let id = identity::Identity::load(&cfg.identity)?;
    id.clone().server()?;
    Ok((cfg, id))
}
async fn run(p: PathBuf) -> Result<()> {
    let (cfg, id) = checked(p)?;
    let pin = cfg.client_sha256;
    let server = Arc::new(Server::authorized(
        cfg.listen,
        id,
        cfg.policy,
        Arc::new(move |der| {
            pin.as_ref().is_none_or(|p| {
                p.eq_ignore_ascii_case(&hex::encode(ring::digest::digest(
                    &ring::digest::SHA256,
                    der,
                )))
            })
        }),
    )?);
    let device = cfg
        .device
        .map(|d| Ok::<_, anyhow::Error>((d.open()?, d.peers())))
        .transpose()?;
    eprintln!("AeroP/1 listening on {}", server.addr);
    let srv = server.clone();
    let tun = async move {
        if let Some((dev, peer)) = device {
            loop {
                let mut t = srv.accept_tunnel().await?;
                let _ = t.pump(&dev, peer).await;
            }
        }
        std::future::pending::<Result<()>>().await
    };
    let api = async {
        if let (Some(path), Some(file)) = (&cfg.control, &cfg.control_key) {
            control::listen(path, server.clone(), key(file)?).await
        } else {
            std::future::pending().await
        }
    };
    tokio::select! {r=tun=>r,r=api=>r,_=tokio::signal::ctrl_c()=>{server.shutdown();Ok(())}}
}
#[tokio::main(worker_threads = 4)]
async fn main() -> Result<()> {
    match Args::parse().cmd {
        #[cfg(target_os = "linux")]
        Cmd::Kernel { config } => kernel::run(read(config)?, true).await,
        Cmd::Init { dir, name } => {
            let (s, c) = identity::pair(&name)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
            }
            #[cfg(windows)]
            std::fs::create_dir(&dir)?;
            s.save(dir.join("server"))?;
            c.save(dir.join("client"))?;
            std::fs::write(dir.join("control.key"), control::random()?)?;
            for who in ["left", "right"] {
                let (k, p) = v2::keys()?;
                std::fs::write(dir.join(format!("{who}.key")), k)?;
                std::fs::write(dir.join(format!("{who}.pub")), p)?;
            }
            Ok(())
        }
        Cmd::Serve { config } => run(config).await,
        Cmd::Check { config } => {
            checked(config)?;
            println!("valid");
            Ok(())
        }
        Cmd::Control {
            path,
            key_file,
            command,
        } => {
            println!("{}", control::call(&path, &key(key_file)?, &command).await?);
            Ok(())
        }
    }
}
