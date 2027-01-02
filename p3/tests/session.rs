use aerop3::{Cipher, Config, init, with_channel};
use anyhow::{Result, ensure};
use std::{
    net::{Ipv4Addr, SocketAddrV4, TcpListener, UdpSocket},
    path::PathBuf,
    time::Duration,
};
use tokio::time::{sleep, timeout};
struct Pair(PathBuf);
#[test]
fn invalid_init_does_not_leave_credentials() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let path = parent.path().join("unused");
    assert!(
        init(
            &path,
            "10.83.0.0:1".parse()?,
            "192.0.2.1:1".parse()?,
            Cipher::Aes
        )
        .is_err()
    );
    assert!(!path.exists());
    Ok(())
}

#[tokio::test]
async fn sdk_paces_configured_bandwidth() -> Result<()> {
    let (_tmp, mut c, s) = pair(Cipher::Aes)?;
    c.bandwidth_mbps = Some(1);
    let server = with_channel(&s, async |_| std::future::pending::<Result<()>>().await);
    let client = async {
        sleep(Duration::from_millis(80)).await;
        with_channel(&c, async |ch| {
            let start = std::time::Instant::now();
            for _ in 0..10 {
                ch.send(&packet(&c, 1400)).await?;
            }
            ensure!(
                start.elapsed() >= Duration::from_millis(100),
                "SDK budget ignored"
            );
            Ok(())
        })
        .await
    };
    tokio::select! { r=server=>r, r=client=>r, _=sleep(Duration::from_secs(5))=>panic!("timeout") }
}
impl Drop for Pair {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn pair(cipher: Cipher) -> Result<(Pair, Config, Config)> {
    // TCP port zero does not reserve that UDP port. Concurrent tests may
    // already be using it for an ephemeral client.
    let mut retries = 0;
    let (_tcp, _udp, addr) = loop {
        let tcp = TcpListener::bind("127.0.0.1:0")?;
        let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, tcp.local_addr()?.port());
        match UdpSocket::bind(addr) {
            Ok(udp) => break (tcp, udp, addr),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && retries < 32 => {
                retries += 1;
            }
            Err(e) => return Err(e.into()),
        }
    };
    let port = addr.port();
    let client = UdpSocket::bind("127.0.0.1:0")?;
    let dir = std::env::temp_dir().join(format!("ap3-{}-{port}", std::process::id()));
    init(
        &dir,
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, client.local_addr()?.port()),
        addr,
        cipher,
    )?;
    let pair = Pair(dir);
    let mut c = Config::read(&pair.0.join("client/p3.toml"))?;
    let mut s = Config::read(&pair.0.join("server/p3.toml"))?;
    c.renew_seconds = 5;
    s.renew_seconds = 5;
    Ok((pair, c, s))
}
fn packet(c: &Config, n: usize) -> Vec<u8> {
    let mut f = vec![0; n];
    f[0] = 0x45;
    f[2..4].copy_from_slice(&(n as u16).to_be_bytes());
    f[12..16].copy_from_slice(&c.local4.octets());
    f[16..20].copy_from_slice(&c.peer4.octets());
    f
}
async fn exchange(cipher: Cipher) -> Result<()> {
    let (_tmp, c, s) = pair(cipher)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let server = with_channel(&s, async |ch| {
        let mut data = [0; 9100];
        for n in [20, 1400, 123] {
            ensure!(ch.recv(&mut data).await? == packet(&c, n));
            ch.send(&packet(&s, n)).await?;
        }
        rx.await?;
        Ok(())
    });
    let client = async {
        sleep(Duration::from_millis(80)).await;
        with_channel(&c, async |ch| {
            let mut data = [0; 9100];
            assert!(ch.send(&packet(&s, 23)).await.is_err());
            assert!(ch.send(&packet(&c, 1401)).await.is_err());
            for n in [20, 1400, 123] {
                if n == 123 {
                    while ch.epoch() == 1 {
                        sleep(Duration::from_millis(50)).await
                    }
                    assert_eq!(ch.epoch(), 2);
                }
                ch.send(&packet(&c, n)).await?;
                ensure!(ch.recv(&mut data).await? == packet(&s, n));
            }
            tx.send(()).unwrap();
            sleep(Duration::from_millis(100)).await;
            Ok(())
        })
        .await
    };
    let (r, _) = timeout(Duration::from_secs(12), async {
        tokio::join!(server, client)
    })
    .await?;
    r
}
#[tokio::test]
async fn aes_live_rotation() -> Result<()> {
    exchange(Cipher::Aes).await
}
#[tokio::test]
async fn chacha_live_rotation() -> Result<()> {
    exchange(Cipher::ChaCha).await
}
#[tokio::test]
async fn parameter_mismatch_never_opens_channel() -> Result<()> {
    let (_tmp, c, mut s) = pair(Cipher::Aes)?;
    s.mtu -= 1;
    let a = with_channel(&s, async |_| -> Result<()> { panic!("unverified server") });
    let b = async {
        sleep(Duration::from_millis(80)).await;
        with_channel(&c, async |_| -> Result<()> { panic!("unverified client") }).await
    };
    let (a, b) = timeout(Duration::from_secs(4), async { tokio::join!(a, b) }).await?;
    assert!(a.is_err() && b.is_err());
    Ok(())
}
#[tokio::test]
async fn unknown_server() -> Result<()> {
    wrong_identity(true).await
}
#[tokio::test]
async fn unknown_client() -> Result<()> {
    wrong_identity(false).await
}
async fn wrong_identity(server: bool) -> Result<()> {
    let (_tmp, mut c, s) = pair(Cipher::Aes)?;
    let (_tmp2, foreign, _) = pair(Cipher::Aes)?;
    if server {
        c.identity = foreign.identity;
    } else {
        for f in ["cert.der", "secret.key"] {
            std::fs::copy(foreign.identity.join(f), c.identity.join(f))?;
        }
    }
    let a = with_channel(&s, async |_| -> Result<()> { panic!("unknown client") });
    let b = async {
        sleep(Duration::from_millis(80)).await;
        with_channel(&c, async |_| -> Result<()> { panic!("unknown server") }).await
    };
    tokio::select! {r=a=>panic!("unexpected server exit {r:?}"),r=b=>assert!(r.is_err()),_=sleep(Duration::from_secs(4))=>panic!("timeout")};
    Ok(())
}
#[test]
fn invalid_rate_and_oversize_configuration_are_rejected() -> Result<()> {
    let (root, _, _) = pair(Cipher::Aes)?;
    let path = root.0.join("client/p3.toml");
    let original = std::fs::read_to_string(&path)?;
    for rate in [0, 100001] {
        std::fs::write(&path, format!("{original}\nbandwidth_mbps = {rate}\n"))?;
        assert!(Config::read(&path).is_err());
    }
    std::fs::write(&path, format!("{original}\nbandwidth_mbps = 500\n"))?;
    Config::read(&path)?;
    std::fs::write(&path, format!("{original}{}", " ".repeat(16385)))?;
    assert!(Config::read(&path).is_err());
    Ok(())
}

#[tokio::test]
async fn retry_only_transient_failures() -> Result<()> {
    let (root, c, _) = pair(Cipher::Aes)?;
    assert!(
        timeout(Duration::from_millis(950), aerop3::supervise(&c))
            .await
            .is_err()
    );
    std::fs::write(root.0.join("client/secret.key"), b"invalid")?;
    assert!(
        timeout(Duration::from_secs(1), aerop3::supervise(&c))
            .await?
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn gateway_through_nat_authenticates_both_directions() -> Result<()> {
    let (_tmp, mut c, mut s) = pair(Cipher::Aes)?;
    c.mode = aerop3::Mode::Full;
    c.dns = vec!["1.1.1.1".parse()?];
    s.mode = aerop3::Mode::Gateway;
    // No preconfigured client public address or UDP port.
    s.peer = "0.0.0.0:0".parse()?;
    c.local = "0.0.0.0:0".parse()?;
    let mut request = packet(&c, 60);
    request[16..20].copy_from_slice(&[8, 8, 8, 8]);
    let mut reply = packet(&s, 60);
    reply[12..16].copy_from_slice(&[8, 8, 8, 8]);
    let server = with_channel(&s, async |ch| {
        let mut data = [0; 9100];
        assert_eq!(ch.recv(&mut data).await?, request);
        ch.send(&reply).await?;
        std::future::pending::<Result<()>>().await
    });
    let client = async {
        sleep(Duration::from_millis(80)).await;
        with_channel(&c, async |ch| {
            let mut data = [0; 9100];
            let mut forged = request.clone();
            forged[12..16].copy_from_slice(&[8, 8, 4, 4]);
            assert!(ch.send(&forged).await.is_err());
            forged[12..16].copy_from_slice(&c.local4.octets());
            forged[16..20].copy_from_slice(&[169, 254, 169, 254]);
            assert!(ch.send(&forged).await.is_err());
            ch.send(&request).await?;
            assert_eq!(ch.recv(&mut data).await?, reply);
            Ok(())
        })
        .await
    };
    tokio::select! {r=server=>r,r=client=>r,_=sleep(Duration::from_secs(6))=>panic!("timeout")}
}

#[tokio::test]
async fn split_tunnels_only_selected_ipv6_and_dns_and_counts_payloads() -> Result<()> {
    let (_tmp, mut c, mut s) = pair(Cipher::ChaCha)?;
    c.mode = aerop3::Mode::Split;
    c.routes = vec!["2606:4700::/32".parse()?];
    c.dns = vec!["9.9.9.9".parse()?];
    s.mode = aerop3::Mode::Gateway;
    s.peer = "0.0.0.0:0".parse()?;
    let mut ipv6 = vec![0u8; 80];
    ipv6[0] = 0x60;
    ipv6[5] = 40;
    ipv6[8..24].copy_from_slice(&c.local6.octets());
    ipv6[24..40].copy_from_slice(
        &"2606:4700:4700::1111"
            .parse::<std::net::Ipv6Addr>()?
            .octets(),
    );
    let mut dns = packet(&c, 56);
    dns[16..20].copy_from_slice(&[9; 4]);
    let server = with_channel(&s, async |ch| {
        let mut b = [0; 9100];
        assert_eq!(ch.recv(&mut b).await?, ipv6);
        assert_eq!(ch.recv(&mut b).await?, dns);
        assert_eq!(ch.traffic().1, 136);
        Ok(())
    });
    let client = async {
        sleep(Duration::from_millis(80)).await;
        with_channel(&c, async |ch| {
            let mut miss = packet(&c, 60);
            miss[16..20].copy_from_slice(&[8; 4]);
            assert!(ch.send(&miss).await.is_err());
            ch.send(&ipv6).await?;
            ch.send(&dns).await?;
            assert_eq!(ch.traffic().0, 136);
            std::future::pending::<Result<()>>().await
        })
        .await
    };
    tokio::select! {r=server=>r,r=client=>r,_=sleep(Duration::from_secs(5))=>panic!("timeout")}
}
