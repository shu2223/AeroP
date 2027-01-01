//! Local control v1. A fresh nonce binds the HMAC to one connection and command.
use crate::{Policy, Server};
use anyhow::{Result, anyhow, bail, ensure};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
pub fn random() -> Result<[u8; 32]> {
    let mut v = [0; 32];
    SystemRandom::new()
        .fill(&mut v)
        .map_err(|_| anyhow!("no system rng"))?;
    Ok(v)
}
pub fn resources() -> Result<serde_json::Value> {
    use sysinfo::*;
    let mut sys = System::new()?;
    let pid = get_current_pid().map_err(|_| anyhow!("missing PID"))?;
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory().with_cpu(),
    );
    let p = sys
        .process(pid)
        .ok_or_else(|| anyhow!("process metrics unavailable"))?;
    Ok(json!({"rss":p.memory(),"cpu_ms":p.accumulated_cpu_time()}))
}
fn dispatch(s: &Server, cmd: &str) -> Result<String> {
    let (op, data) = cmd.trim().split_once(' ').unwrap_or((cmd.trim(), ""));
    Ok(match op {
        "status" | "sessions" => {
            json!({"sessions":s.sessions(),"process":resources().ok(),"errors":s.errors()})
        }
        "health" => json!({"ok":true}),
        "version" => json!({"api":1,"protocol":"AeroP/1","software":env!("CARGO_PKG_VERSION")}),
        "close" => json!({"closed":s.close(data.parse()?)}),
        "validate" | "reload" => {
            let p: Policy = serde_json::from_str(data)?;
            p.validate()?;
            if op == "reload" {
                s.reload(p)?;
            }
            json!({"ok":true})
        }
        _ => bail!("unknown command"),
    }
    .to_string())
}
fn mac(token: &[u8; 32], nonce: &[u8; 32], cmd: &[u8]) -> (hmac::Key, Vec<u8>) {
    (
        hmac::Key::new(hmac::HMAC_SHA256, token),
        [b"aerop-control/1" as &[u8], nonce, cmd].concat(),
    )
}
async fn process(
    mut io: impl AsyncRead + AsyncWrite + Unpin,
    s: &Server,
    token: &[u8; 32],
) -> Result<()> {
    let nonce = random()?;
    io.write_all(&nonce).await?;
    let mut tag = [0; 32];
    io.read_exact(&mut tag).await?;
    let mut buf = vec![0; io.read_u16().await? as usize];
    io.read_exact(&mut buf).await?;
    let (key, msg) = mac(token, &nonce, &buf);
    hmac::verify(&key, &msg, &tag).map_err(|_| anyhow!("denied"))?;
    let res = dispatch(s, std::str::from_utf8(&buf)?)
        .unwrap_or_else(|_| json!({"error":"command rejected"}).to_string());
    io.write_u32(res.len() as u32).await?;
    io.write_all(res.as_bytes()).await?;
    io.flush().await?;
    Ok(())
}
#[cfg(unix)]
struct SocketCleanup<'a>(&'a str, u64, u64);
#[cfg(unix)]
impl Drop for SocketCleanup<'_> {
    fn drop(&mut self) {
        use std::os::unix::fs::MetadataExt;
        if std::fs::symlink_metadata(self.0).is_ok_and(|m| m.dev() == self.1 && m.ino() == self.2) {
            let _ = std::fs::remove_file(self.0);
        }
    }
}
pub async fn listen(path: &str, server: Arc<Server>, token: [u8; 32]) -> Result<()> {
    #[cfg(unix)]
    let listener = {
        use std::os::unix::fs::PermissionsExt;
        let l = tokio::net::UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        l
    };
    #[cfg(unix)]
    let _cleanup = {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::symlink_metadata(path)?;
        SocketCleanup(path, m.dev(), m.ino())
    };
    #[cfg(windows)]
    let mut pipe = tokio::net::windows::named_pipe::ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(path)?;
    let permits = Arc::new(tokio::sync::Semaphore::new(16));
    loop {
        let lease = permits.clone().acquire_owned().await?;
        #[cfg(unix)]
        let io = listener.accept().await?.0;
        #[cfg(windows)]
        let io = {
            pipe.connect().await?;
            let next = tokio::net::windows::named_pipe::ServerOptions::new()
                .reject_remote_clients(true)
                .create(path)?;
            std::mem::replace(&mut pipe, next)
        };
        let srv = server.clone();
        tokio::spawn(async move {
            let _lease = lease;
            let _ = tokio::time::timeout(Duration::from_secs(3), process(io, &srv, &token)).await;
        });
    }
}
pub async fn call(path: &str, token: &[u8; 32], cmd: &str) -> Result<String> {
    tokio::time::timeout(Duration::from_secs(4), async {
        #[cfg(unix)]
        let mut io = tokio::net::UnixStream::connect(path).await?;
        #[cfg(windows)]
        let mut io = tokio::net::windows::named_pipe::ClientOptions::new().open(path)?;
        let mut nonce = [0; 32];
        io.read_exact(&mut nonce).await?;
        let (key, msg) = mac(token, &nonce, cmd.as_bytes());
        let tag = hmac::sign(&key, &msg);
        io.write_all(tag.as_ref()).await?;
        io.write_u16(cmd.len().try_into()?).await?;
        io.write_all(cmd.as_bytes()).await?;
        let n = io.read_u32().await? as usize;
        ensure!(n <= 1 << 20, "oversize reply");
        let mut buf = vec![0; n];
        io.read_exact(&mut buf).await?;
        Ok(String::from_utf8(buf)?)
    })
    .await?
}
