use aerop::{wire::*, *};
use std::{sync::Arc, time::Duration};
use tokio::{
    net::UdpSocket,
    time::{sleep, timeout},
};
#[tokio::test]
async fn same_source_recovers_after_idle() -> anyhow::Result<()> {
    let dst = UdpSocket::bind("127.0.0.1:0").await?;
    let target = dst.local_addr()?;
    let (s, c) = identity::pair("localhost")?;
    let srv = Server::bind(
        "127.0.0.1:0".parse()?,
        s,
        Policy {
            targets: vec![target],
            ..Default::default()
        },
    )?;
    let client = Client::new(c, false, Profile::Auto)?;
    let link = Arc::new(client.connect(srv.addr, "localhost", UDP).await?);
    let listener = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
    let origin = UdpSocket::bind("127.0.0.1:0").await?;
    origin.connect(listener.local_addr()?).await?;
    let idle = Duration::from_millis(90);
    let fwd = tokio::spawn(forward::udp(link.clone(), listener, target, idle));
    for n in 1..=3 {
        origin.send(&[n]).await?;
        let mut buf = [0; 64];
        let (len, remote) = timeout(Duration::from_secs(2), dst.recv_from(&mut buf)).await??;
        assert_eq!(&buf[..len], &[n]);
        dst.send_to(&[n + 1], remote).await?;
        let len = timeout(Duration::from_secs(2), origin.recv(&mut buf)).await??;
        assert_eq!(&buf[..len], &[n + 1]);
        sleep(idle * 2).await;
    }
    link.close();
    timeout(Duration::from_secs(1), fwd).await???;
    Ok(())
}
#[tokio::test]
async fn revoked_client_cannot_open_session() -> anyhow::Result<()> {
    let (s, c) = identity::pair("localhost")?;
    let srv = Server::authorized(
        "127.0.0.1:0".parse()?,
        s,
        Policy::default(),
        Arc::new(|_| false),
    )?;
    let client = Client::new(c, false, Profile::Auto)?;
    assert!(client.connect(srv.addr, "localhost", TCP).await.is_err());
    assert!(srv.sessions().is_empty());
    Ok(())
}
#[tokio::test]
async fn old_stream_does_not_survive_disconnect() -> anyhow::Result<()> {
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = tcp.local_addr()?;
    let (s, c) = identity::pair("localhost")?;
    let srv = Server::bind(
        "127.0.0.1:0".parse()?,
        s,
        Policy {
            targets: vec![addr],
            ..Default::default()
        },
    )?;
    let client = Client::new(c, false, Profile::Auto)?;
    let link = client.connect(srv.addr, "localhost", TCP).await?;
    let (_tx, mut rx) = link.tcp(addr).await?;
    let (_held, _) = tcp.accept().await?;
    let id = srv.sessions()[0].id;
    assert!(srv.close(id));
    timeout(Duration::from_secs(2), link.closed()).await?;
    assert!(rx.read_to_end(8).await.is_err());
    let new = client.connect(srv.addr, "localhost", TCP).await?;
    assert!(new.tcp(addr).await.is_ok());
    Ok(())
}
