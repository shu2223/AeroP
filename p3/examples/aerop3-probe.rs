#![forbid(unsafe_code)]
//! Unprivileged end-to-end check. This is a local SDK sample, not a TUN benchmark.
use aerop3::{Cipher, Config, init, with_channel};
use anyhow::{Result, ensure};
use std::{
    net::{Ipv4Addr, SocketAddrV4, TcpListener, UdpSocket},
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};

fn packet(cfg: &Config, id: u32) -> [u8; 1280] {
    let mut b = [0u8; 1280];
    b[0] = 0x45;
    b[2..4].copy_from_slice(&1280u16.to_be_bytes());
    b[8] = 64;
    b[9] = 253;
    b[12..16].copy_from_slice(&cfg.local4.octets());
    b[16..20].copy_from_slice(&cfg.peer4.octets());
    let mut sum = b[..20]
        .chunks_exact(2)
        .map(|x| u16::from_be_bytes([x[0], x[1]]) as u32)
        .sum::<u32>();
    while sum > 65535 {
        sum = (sum & 65535) + (sum >> 16);
    }
    b[10..12].copy_from_slice(&(!(sum as u16)).to_be_bytes());
    b[20..24].copy_from_slice(&id.to_be_bytes());
    b[24..].fill(id as u8);
    b
}

async fn check(suite: Cipher) -> Result<()> {
    const COUNT: u32 = 1000;
    let tmp = tempfile::tempdir()?;
    let p = tmp.path().join("pair");
    let ip = Ipv4Addr::LOCALHOST;
    {
        let tcp = TcpListener::bind((ip, 0))?;
        let a = SocketAddrV4::new(ip, tcp.local_addr()?.port());
        let _guard = UdpSocket::bind(a)?;
        let b = UdpSocket::bind((ip, 0))?;
        init(&p, SocketAddrV4::new(ip, b.local_addr()?.port()), a, suite)?;
    }
    let c = Config::read(&p.join("client/p3.toml"))?;
    let s = Config::read(&p.join("server/p3.toml"))?;
    let echo = with_channel(&s, async |ch| {
        let mut buf = [0; 9100];
        for id in 0..COUNT {
            ensure!(ch.recv(&mut buf).await? == packet(&c, id), "server payload");
            ch.send(&packet(&s, id)).await?;
        }
        std::future::pending::<Result<()>>().await
    });
    let probe = async {
        sleep(Duration::from_millis(100)).await;
        with_channel(&c, async |ch| {
            let mut buf = [0; 9100];
            let mut timings = Vec::with_capacity(COUNT as usize);
            for id in 0..COUNT {
                let now = Instant::now();
                ch.send(&packet(&c, id)).await?;
                ensure!(ch.recv(&mut buf).await? == packet(&s, id), "client payload");
                timings.push(now.elapsed().as_nanos() as f64 / 1000.0);
            }
            timings.sort_unstable_by(f64::total_cmp);
            println!(
                "{suite:?}  {COUNT}/{COUNT} verified  1280 B  RTT p50 {:.1} us  p95 {:.1} us",
                timings[499], timings[949]
            );
            Ok(())
        })
        .await
    };
    tokio::select! {r=echo=>r,r=probe=>r}
}

async fn peer(c: Config) -> Result<()> {
    let mut remote = c.clone();
    std::mem::swap(&mut remote.local4, &mut remote.peer4);
    let mut sent_ack = false;
    let result = with_channel(&c, async |ch| {
        let mut buf = [0; 9100];
        for id in 0..64 {
            if !c.server {
                ch.send(&packet(&c, id)).await?;
            }
            ensure!(
                ch.recv(&mut buf).await? == packet(&remote, id),
                "peer payload"
            );
            if c.server {
                ch.send(&packet(&c, id)).await?;
            }
        }
        // Client acknowledges the final response before the server closes TLS.
        if c.server {
            ensure!(ch.recv(&mut buf).await? == packet(&remote, 64), "final ack");
        } else {
            ch.send(&packet(&c, 64)).await?;
            sent_ack = true;
            std::future::pending::<()>().await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await;
    if let Err(err) = result
        && (!sent_ack
            || !err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof))
    {
        return Err(err);
    }
    println!("{:?} 64/64 verified 1280 B", c.cipher);
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    if let Some(path) = std::env::args_os().nth(1) {
        return timeout(Duration::from_secs(45), peer(Config::read(path.as_ref())?)).await?;
    }
    println!("AeroP/3  |  localhost mTLS + UDP  |  no TUN");
    for suite in [Cipher::Aes, Cipher::ChaCha] {
        timeout(Duration::from_secs(30), check(suite)).await??;
    }
    Ok(())
}
