use aerop::*;
use anyhow::{Result, ensure};
use std::{sync::Arc, time::Instant};
use tokio::{net::TcpListener, task::JoinSet};
async fn lab() -> Result<(Server, Client, std::net::SocketAddr)> {
    let tcp = TcpListener::bind("127.0.0.1:0").await?;
    let a = tcp.local_addr()?;
    tokio::spawn(async move {
        while let Ok((mut s, _)) = tcp.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                tokio::io::copy(&mut r, &mut w).await
            });
        }
    });
    let (s, c) = identity::pair("localhost")?;
    let srv = Server::bind(
        "127.0.0.1:0".parse()?,
        s,
        Policy {
            targets: vec![a],
            ..Default::default()
        },
    )?;
    Ok((srv, Client::new(c, false, Profile::Auto)?, a))
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn integrity() -> Result<()> {
    let (srv, client, a) = lab().await?;
    let l = client.connect(srv.addr, "localhost", 1).await?;
    let (mut tx, mut rx) = l.tcp(a).await?;
    let t = Instant::now();
    let send = tokio::spawn(async move {
        let mut b = vec![0; 65536];
        let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
        for i in 0..163840u64 {
            b[..8].copy_from_slice(&i.to_be_bytes());
            ctx.update(&b);
            tx.write_all(&b).await?;
        }
        tx.finish()?;
        Ok::<_, anyhow::Error>(ctx.finish())
    });
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut n = 0u64;
    while let Some(c) = rx.read_chunk(65536, true).await? {
        ctx.update(&c.bytes);
        n += c.bytes.len() as u64;
    }
    let digest = ctx.finish();
    ensure!(
        digest.as_ref() == send.await??.as_ref() && n == 10 << 30,
        "corruption"
    );
    println!(
        "bytes_each_way={n} sha256={} elapsed={:?}",
        hex::encode(digest),
        t.elapsed()
    );
    Ok(())
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn concurrent() -> Result<()> {
    let (srv, client, a) = lab().await?;
    let l = Arc::new(client.connect(srv.addr, "localhost", 1).await?);
    let mut jobs = JoinSet::new();
    for _ in 0..1000 {
        let c = l.clone();
        jobs.spawn(async move { c.tcp(a).await });
    }
    let mut handles = vec![];
    while let Some(job) = jobs.join_next().await {
        handles.push(job??);
    }
    assert_eq!(handles.len(), 1000);
    for (tx, _) in &mut handles {
        tx.write_all(b"hi").await?;
        tx.finish()?;
    }
    for (_, mut rx) in handles {
        assert_eq!(rx.read_to_end(2).await?, b"hi");
    }
    println!("logical_connections=1000 status=ok");
    Ok(())
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn churn() -> Result<()> {
    let (srv, client, a) = lab().await?;
    for i in 0..10000 {
        // Stay below the Windows ephemeral port pool while TIME_WAIT sockets expire.
        #[cfg(windows)]
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        let l = client.connect(srv.addr, "localhost", 1).await?;
        for _ in 0..10 {
            let (mut tx, mut rx) = l.tcp(a).await?;
            tx.write_all(b"ap").await?;
            tx.finish()?;
            assert_eq!(rx.read_to_end(2).await?, b"ap");
        }
        l.close();
        if i % 1000 == 999 {
            println!(
                "sessions={} streams={} process={}",
                i + 1,
                10 * (i + 1),
                control::resources()?
            );
        }
    }
    Ok(())
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn soak() -> Result<()> {
    let (srv, client, a) = lab().await?;
    let l = client.connect(srv.addr, "localhost", 1).await?;
    let (mut tx, mut rx) = l.tcp(a).await?;
    let start = Instant::now();
    let mut i = 0u64;
    while start.elapsed().as_secs() < 72 * 3600 {
        let mut v = [0; 8];
        tx.write_all(&i.to_be_bytes()).await?;
        tokio::time::timeout(std::time::Duration::from_secs(5), rx.read_exact(&mut v)).await??;
        assert_eq!(u64::from_be_bytes(v), i);
        if i.is_multiple_of(300) {
            println!(
                "elapsed={:?} received={i} process={}",
                start.elapsed(),
                control::resources()?
            );
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        i += 1;
    }
    Ok(())
}
