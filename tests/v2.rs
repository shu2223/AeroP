use aerop::v2::*;
use tokio::net::UdpSocket;
#[tokio::test]
async fn two_paths() -> anyhow::Result<()> {
    let mut x = vec![];
    let mut y = vec![];
    for _ in 0..2 {
        let a = UdpSocket::bind("127.0.0.1:0").await?;
        let b = UdpSocket::bind("127.0.0.1:0").await?;
        a.connect(b.local_addr()?).await?;
        b.connect(a.local_addr()?).await?;
        x.push(a);
        y.push(b);
    }
    let ka = keys()?;
    let kb = keys()?;
    let mut a = Backend::start(x, ka.0, kb.1, false)?;
    let mut b = Backend::start(y, kb.0, ka.1, false)?;
    let mut ip = [0u8; 20];
    ip[0] = 0x45;
    ip[3] = 20;
    for i in 1..=10 {
        ip[5] = i;
        a.send(&ip).await?;
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(5), b.recv()).await??,
            &ip[..]
        );
        b.send(&ip).await?;
        assert_eq!(a.recv().await?, &ip[..]);
    }
    assert!(a.counters().iter().all(|v| *v > 0));
    assert!(a.send(&[0; 30]).await.is_err());
    Ok(())
}
#[tokio::test]
async fn replicated_packet_delivered_once() -> anyhow::Result<()> {
    let (mut left, mut right) = (vec![], vec![]);
    for _ in 0..2 {
        let x = UdpSocket::bind("127.0.0.1:0").await?;
        let y = UdpSocket::bind("127.0.0.1:0").await?;
        x.connect(y.local_addr()?).await?;
        y.connect(x.local_addr()?).await?;
        left.push(x);
        right.push(y);
    }
    let (a, b) = (keys()?, keys()?);
    let tx = Backend::start(left, a.0, b.1, true)?;
    let mut rx = Backend::start(right, b.0, a.1, true)?;
    let mut ip = [0; 40];
    ip[0] = 96;
    tx.send(&ip).await?;
    use tokio::time::{Duration, timeout};
    assert_eq!(timeout(Duration::from_secs(3), rx.recv()).await??, &ip[..]);
    assert!(
        timeout(Duration::from_millis(150), rx.recv())
            .await
            .is_err()
    );
    assert!(tx.counters().iter().all(|n| *n > 0));
    Ok(())
}
#[tokio::test]
async fn mismatched_peer_is_not_delivered() -> anyhow::Result<()> {
    let a = UdpSocket::bind("127.0.0.1:0").await?;
    let b = UdpSocket::bind("127.0.0.1:0").await?;
    a.connect(b.local_addr()?).await?;
    b.connect(a.local_addr()?).await?;
    let (ka, kb) = (keys()?, keys()?);
    let x = Backend::start(vec![a], ka.0, kb.1, false)?;
    let mut y = Backend::start(vec![b], kb.0, keys()?.1, false)?;
    let mut ip = [0; 40];
    ip[0] = 96;
    x.send(&ip).await?;
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), y.recv())
            .await
            .is_err()
    );
    Ok(())
}
