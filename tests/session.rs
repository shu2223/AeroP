use aerop::*;
use anyhow::Result;
#[tokio::test]
async fn authenticated_session() -> Result<()> {
    let (server, client) = identity::pair("localhost")?;
    let s = Server::bind("127.0.0.1:0".parse()?, server, Policy::default())?;
    let ca = client.ca.clone();
    let c = Client::new(client, false, Profile::Auto)?;
    assert!(c.connect(s.addr, "wrong.local", 1).await.is_err());
    let (_, mut bad) = identity::pair("localhost")?;
    bad.ca = ca;
    assert!(
        Client::new(bad, false, Profile::Auto)?
            .connect(s.addr, "localhost", 1)
            .await
            .is_err()
    );
    let link = c.connect(s.addr, "localhost", 3).await?;
    assert_eq!(link.caps, 3);
    assert!(c.connect(s.addr, "localhost", 4).await.is_err());
    assert_eq!(s.sessions().len(), 1);
    s.close(link_id(&s));
    tokio::time::timeout(std::time::Duration::from_secs(3), link.closed()).await?;
    Ok(())
}
fn link_id(s: &Server) -> usize {
    s.sessions()[0].id
}
#[tokio::test]
async fn expired_server_rejected() -> Result<()> {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
    let mut root = CertificateParams::new(vec![])?;
    root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let k = KeyPair::generate()?;
    let ca = root.self_signed(&k)?.der().to_vec();
    let issuer = Issuer::new(root, k);
    let mut expired = CertificateParams::new(vec!["localhost".into()])?;
    expired.not_before = rcgen::date_time_ymd(2001, 1, 1);
    expired.not_after = rcgen::date_time_ymd(2002, 1, 1);
    let sk = KeyPair::generate()?;
    let server = identity::Identity {
        ca: ca.clone(),
        cert: expired.signed_by(&sk, &issuer)?.der().to_vec(),
        key: sk.serialize_der(),
    };
    let ck = KeyPair::generate()?;
    let client = identity::Identity {
        ca,
        cert: CertificateParams::new(vec!["client.local".into()])?
            .signed_by(&ck, &issuer)?
            .der()
            .to_vec(),
        key: ck.serialize_der(),
    };
    let s = Server::bind("127.0.0.1:0".parse()?, server, Policy::default())?;
    let c = Client::new(client, false, Profile::Auto)?;
    let err = c
        .connect(s.addr, "localhost", 1)
        .await
        .err()
        .expect("expired identity accepted");
    assert!(err.to_string().to_lowercase().contains("expired"), "{err}");
    assert!(s.sessions().is_empty());
    Ok(())
}
