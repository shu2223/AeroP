use aerop::*;
use anyhow::Result;
use tokio::net::{TcpListener, UdpSocket};
#[tokio::test]
async fn echo() -> Result<()> {
    let tcp = TcpListener::bind("127.0.0.1:0").await?;
    let a = tcp.local_addr()?;
    let udp = UdpSocket::bind("[::1]:0").await?;
    let b = udp.local_addr()?;
    tokio::spawn(async move {
        while let Ok((mut s, _)) = tcp.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                tokio::io::copy(&mut r, &mut w).await
            });
        }
    });
    tokio::spawn(async move {
        let mut v = [0; 1400];
        while let Ok((n, a)) = udp.recv_from(&mut v).await {
            udp.send_to(&v[..n], a).await.unwrap();
        }
    });
    let (s, c) = identity::pair("localhost")?;
    let srv = Server::bind(
        "127.0.0.1:0".parse()?,
        s,
        Policy {
            targets: vec![a, b],
            ..Default::default()
        },
    )?;
    let client = Client::new(c, false, Profile::Auto)?;
    let link = client.connect(srv.addr, "localhost", 3).await?;
    assert!(link.tcp("127.0.0.1:1".parse()?).await.is_err());
    let (mut tx, mut rx) = link.tcp(a).await?;
    tx.write_all(b"AeroP").await?;
    tx.finish()?;
    assert_eq!(rx.read_to_end(5).await?, b"AeroP");
    let mut u = link.udp(b).await?;
    for msg in [&b"hello"[..], b"x", b""] {
        u.send(msg)?;
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(2), u.recv()).await??,
            msg
        );
    }
    assert!(u.send(&[1; 2048]).is_err());
    Ok(())
}
#[tokio::test]
async fn stream_prefix_is_delivered_exactly_once() -> Result<()> {
    let tcp = TcpListener::bind("127.0.0.1:0").await?;
    let target = tcp.local_addr()?;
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
    let link = client.connect(srv.addr, "localhost", wire::TCP).await?;
    let (mut tx, _) = link.tcp_with_prefix(target, b"header").await?;
    tx.write_all(b"body").await?;
    tx.finish()?;
    let (mut r, _) = tcp.accept().await?;
    let mut v = vec![];
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        tokio::io::AsyncReadExt::read_to_end(&mut r, &mut v),
    )
    .await??;
    assert_eq!(v, b"headerbody");
    Ok(())
}
