//! End-to-end SDK example. No local services or stored credentials required.
use aerop::{Client, Policy, Profile, Server, identity, wire};
use anyhow::{Result, ensure};
use tokio::net::TcpListener;
#[tokio::main]
async fn main() -> Result<()> {
    let echo = TcpListener::bind("127.0.0.1:0").await?;
    let target = echo.local_addr()?;
    let worker = tokio::spawn(async move {
        let (mut socket, _) = echo.accept().await?;
        let (mut r, mut w) = socket.split();
        tokio::io::copy(&mut r, &mut w).await
    });
    let (server_id, client_id) = identity::pair("localhost")?;
    let policy = Policy {
        targets: vec![target],
        ..Default::default()
    };
    let server = Server::bind("127.0.0.1:0".parse()?, server_id, policy)?;
    let client = Client::new(client_id, false, Profile::Auto)?;
    let link = client.connect(server.addr, "localhost", wire::TCP).await?;
    let (mut send, mut recv) = link.tcp(target).await?;
    send.write_all(b"hello").await?;
    send.finish()?;
    ensure!(recv.read_to_end(64).await? == b"hello", "bad response");
    println!("AeroP/1 echo OK, RTT {} us", link.stats().rtt_us);
    link.close();
    server.shutdown();
    worker.await??;
    Ok(())
}
