use aerop::*;
#[tokio::test]
async fn ip_duplex() -> anyhow::Result<()> {
    let (s, c) = identity::pair("localhost")?;
    let srv = Server::bind(
        "127.0.0.1:0".parse()?,
        s,
        Policy {
            tunnel: true,
            ..Default::default()
        },
    )?;
    let cl = Client::new(c, false, Profile::Auto)?;
    let l = cl.connect(srv.addr, "localhost", 4).await?;
    let mut a = l.tunnel().await?;
    let mut b = srv.accept_tunnel().await?;
    assert!(l.tunnel().await.is_err(), "exclusive point-to-point tunnel");
    for n in [20usize, 1280] {
        let mut v = vec![0; n];
        if n == 20 {
            v[0] = 0x45;
            v[3] = 20;
        } else {
            v[0] = 0x60;
            v[4..6].copy_from_slice(&1240u16.to_be_bytes());
        }
        a.send(&v).await?;
        assert_eq!(b.recv().await?, v);
        b.send(&v).await?;
        assert_eq!(a.recv().await?, v);
    }
    assert!(a.send(&[0; 30]).await.is_err());
    Ok(())
}
