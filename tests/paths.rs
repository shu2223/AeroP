use aerop::*;
use std::sync::Arc;
#[tokio::test]
async fn failover_preserves_other_sessions() -> anyhow::Result<()> {
    let (s, c) = identity::pair("localhost")?;
    let server = Server::bind("127.0.0.1:0".parse()?, s, Policy::default())?;
    let mut links = vec![];
    for _ in 0..2 {
        let client = Client::new(c.clone(), false, Profile::Auto)?;
        links.push(Arc::new(
            client.connect(server.addr, "localhost", wire::UDP).await?,
        ));
    }
    let pool = Paths::new(links)?;
    let first = pool.select(wire::UDP)?;
    first.close();
    let second = pool.select(wire::UDP)?;
    assert_ne!(first.stats().id, second.stats().id);
    assert!(pool.select(wire::IP).is_err());
    second.close();
    assert!(pool.select(wire::UDP).is_err());
    Ok(())
}
