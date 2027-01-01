use aerop::*;
use anyhow::Result;
use std::{sync::Arc, time::Duration};
use tokio::{net::TcpListener, task::JoinSet, time::timeout};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn simultaneous_capacity() -> Result<()> {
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
    let client = Client::new(c, false, Profile::Auto)?;
    let mut links = Vec::new();
    for _ in 0..1000 {
        let link = client.connect(srv.addr, "localhost", wire::TCP).await?;
        links.push(Arc::new(link));
    }
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(srv.sessions().len(), 1000);
    println!("idle=1000 process={}", control::resources()?);
    let mut live = Vec::new();
    for batch in links.chunks(10) {
        let mut jobs = JoinSet::new();
        for l in batch {
            for _ in 0..10 {
                let l = l.clone();
                jobs.spawn(async move { l.tcp(a).await });
            }
        }
        while let Some(job) = jobs.join_next().await {
            live.push(job??);
        }
    }
    assert_eq!(live.len(), 10000);
    assert_eq!(srv.sessions().len(), 1000);
    println!("streams=10000 process={}", control::resources()?);
    for (i, (tx, _)) in live.iter_mut().enumerate() {
        tx.write_all(&i.to_be_bytes()).await?;
        tx.finish()?;
    }
    for (i, (_, mut rx)) in live.into_iter().enumerate() {
        assert_eq!(
            timeout(Duration::from_secs(25), rx.read_to_end(8)).await??,
            i.to_be_bytes()
        );
    }
    println!("verified_echoes=10000");
    for group in links.chunks(20) {
        for l in group {
            l.close();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    println!("after_close={}", srv.sessions().len());
    timeout(Duration::from_secs(30), async {
        while !srv.sessions().is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    println!("remaining=0");
    Ok(())
}
