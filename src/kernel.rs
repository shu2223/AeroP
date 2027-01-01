//! Linux experimental data path. QUIC authenticates and provisions short-lived
//! XFRM states. Only run inside a dedicated, disposable network namespace.
use crate::{Profile, device::Device, identity::Identity, transport};
use anyhow::{Context, Result, bail, ensure};
use quinn::{Connection, Endpoint};
use ring::digest::{SHA256, digest};
use std::{
    io::Write,
    net::SocketAddrV4,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::time::timeout;
use zeroize::Zeroizing;

mod budget;
use budget::{BASE_MTU, Budget};

const ALPN: &[u8] = b"aerop/2-xfrm/1";
const TTL: u64 = 1800;
const IP: &str = "/usr/sbin/ip";

// Bound each local operation even if a netlink reply never arrives. No shell.
fn bounded_tool(path: &str) -> Command {
    let mut command = Command::new("/usr/bin/timeout");
    command.args(["--kill-after=1", "2", path]);
    command
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    local: SocketAddrV4,
    remote: SocketAddrV4,
    identity: PathBuf,
    peer_sha256: String,
    name: String,
    device: Device,
    #[serde(default)]
    bbr: bool,
    bandwidth_mbps: Option<u32>,
    // Bound the batch submitted to the shaped XFRM interface, in bytes.
    // Independent of the wire MTU and CAKE's rate/overhead accounting.
    burst_bytes: Option<u32>,
    #[serde(default)]
    paced_batches: bool,
    #[serde(default)]
    adaptive_mtu: bool,
    // Defaults to cached policies unless shaping requires the interface queue.
    cached: Option<bool>,
    renew_seconds: Option<u64>,
    paced_start: Option<bool>,
    #[serde(default)]
    quick_ack: bool,
}
impl Config {
    fn budget(&self, mtu: u16) -> Option<Budget> {
        self.bandwidth_mbps.map(|rate| Budget::new(rate, mtu))
    }
    fn batch(&self, mtu: u16) -> Option<u32> {
        if self.paced_batches {
            self.budget(mtu)?.batch_bytes()
        } else {
            self.burst_bytes
        }
    }
    fn validate(&self) -> Result<()> {
        self.device.validate()?;
        ensure!(
            !self.paced_batches || (self.bandwidth_mbps.is_some() && self.burst_bytes.is_none()),
            "paced_batches needs a bandwidth budget and conflicts with burst_bytes"
        );
        ensure!(
            self.paced_start != Some(true) || (self.bbr && self.bandwidth_mbps.is_some()),
            "paced_start requires BBR and a bandwidth budget"
        );
        if let Some(seconds) = self.renew_seconds {
            ensure!(
                (8..=TTL - 60).contains(&seconds),
                "invalid renewal interval"
            );
        }
        ensure!(
            self.cached != Some(true) || self.bandwidth_mbps.is_none(),
            "cached path bypasses the interface queue, remove cached=true when shaping"
        );
        if let Some(rate) = self.bandwidth_mbps {
            ensure!((1..=10000).contains(&rate), "invalid egress budget");
        }
        if let Some(bytes) = self.burst_bytes {
            ensure!(
                self.bandwidth_mbps.is_some() && (4096..=65536).contains(&bytes),
                "burst_bytes requires shaping and 4096..=65536 bytes"
            );
        }
        ensure!(
            self.local.ip() != self.remote.ip() && !self.name.is_empty(),
            "invalid endpoint"
        );
        for a in [self.local, self.remote] {
            ensure!(
                !a.ip().is_unspecified()
                    && !a.ip().is_multicast()
                    && !a.ip().is_broadcast()
                    && !a.ip().is_loopback()
                    && a.port() != 0
                    && !self.device.covers((*a.ip()).into()),
                "invalid underlay"
            );
        }
        for ip in [self.device.local4, self.device.peer4] {
            ensure!(ip.is_private(), "use private IPv4 tunnel addresses");
        }
        for ip in [self.device.local6, self.device.peer6] {
            ensure!(ip.is_unique_local(), "use ULA tunnel addresses");
        }
        ensure!(
            self.peer_sha256.len() == 64 && hex::decode(&self.peer_sha256).is_ok(),
            "invalid pin"
        );
        ensure!(
            std::fs::read_link("/proc/self/ns/net")? != std::fs::read_link("/proc/1/ns/net")?,
            "isolated network namespace required"
        );
        for flag in ["-4", "-6"] {
            let out = bounded_tool(IP)
                .args([flag, "route", "show", "default"])
                .output()?;
            ensure!(
                out.status.success() && out.stdout.is_empty(),
                "namespace must not have default routes"
            );
        }
        Ok(())
    }
    fn hello(&self, server: bool) -> Vec<u8> {
        let d = &self.device;
        let mut msg = b"AP\x02X\x01".to_vec();
        // The fixed length lets a legacy peer reject a different setup version
        // before either peer creates any routes or security associations.
        if self.adaptive_mtu {
            msg[4] = 2;
        }
        let mut ends = [
            (self.local, d.local4, d.local6),
            (self.remote, d.peer4, d.peer6),
        ];
        if server {
            ends.reverse()
        }
        for (outer, v4, v6) in ends {
            msg.extend(outer.ip().octets());
            msg.extend(outer.port().to_be_bytes());
            msg.extend(v4.octets());
            msg.extend(v6.octets());
        }
        msg
    }
}

// Never send traffic keys through argv, files, error messages or stdout.
fn ip(line: &str) -> Result<()> {
    let mut child = bounded_tool(IP)
        .args(["-batch", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().context("missing stdin")?;
    let r = input
        .write_all(line.as_bytes())
        .and_then(|_| input.write_all(b"\n"));
    drop(input);
    let exit = child.wait()?;
    r?;
    ensure!(exit.success(), "iproute2 rejected operation");
    Ok(())
}
#[derive(Default)]
struct Active(Vec<String>);
impl Drop for Active {
    fn drop(&mut self) {
        for line in self.0.iter().rev() {
            if ip(line).is_err() {
                eprintln!("AeroP cleanup incomplete, discard network namespace")
            }
        }
    }
}
impl Active {
    fn add(&mut self, command: &str, undo: String) -> Result<()> {
        ip(command)?;
        self.0.push(undo);
        Ok(())
    }
    fn install(
        c: &Config,
        server: bool,
        conn: &Connection,
        hello: &[u8],
        mtu: u16,
    ) -> Result<Self> {
        let mut active = Self::default();
        let mut material = Zeroizing::new([0u8; 84]);
        conn.export_keying_material(&mut material[..], b"EXPORTER-AeroP-2-XFRM-v1", hello)
            .map_err(|_| anyhow::anyhow!("TLS exporter unavailable"))?;
        let word = |i: usize| u32::from_be_bytes(material[i..i + 4].try_into().unwrap()) | 0x10000;
        let id = word(80);
        let d = &c.device;
        let dev = &d.name;
        let tag = format!(" if_id {id}");
        let kind = format!("xfrm{tag}");
        // Keep the interface as a fail-closed route target. A missing global policy
        // cannot transmit through it without a matching interface-bound policy.
        let tag = if c.cached.unwrap_or(c.bandwidth_mbps.is_none()) {
            String::new()
        } else {
            tag
        };
        active
            .add(
                &format!("link add {dev} type {kind}"),
                format!("link del {dev}"),
            )
            .context("XFRM interface")?;
        let left = c.local.ip();
        let right = c.remote.ip();
        for inbound in [false, true] {
            let from_client = server == inbound;
            let offset = if from_client { 0 } else { 36 };
            let spi = word(if from_client { 72 } else { 76 });
            let (src, dst, dir) = if inbound {
                (right, left, "in")
            } else {
                (left, right, "out")
            };
            let selector = format!("src {src} dst {dst} proto esp spi {spi}");
            let key = Zeroizing::new(hex::encode(&material[offset..offset + 36]));
            let cmd = Zeroizing::new(format!(
                "xfrm state add {selector} mode tunnel reqid {id} aead rfc4106(gcm(aes)) 0x{} 128 replay-window 256 flag af-unspec{tag} limit time-hard {TTL} limit packet-hard 2147483647",
                key.as_str()
            ));
            active
                .add(&cmd, format!("xfrm state delete {selector}"))
                .context("ESP state")?;
            for (a, b) in [
                (d.local4.to_string(), d.peer4.to_string()),
                (d.local6.to_string(), d.peer6.to_string()),
            ] {
                let (s, t) = if inbound { (b, a) } else { (a, b) };
                let rule = format!("src {s} dst {t} dir {dir}{tag}");
                let template = format!("tmpl {selector} mode tunnel reqid {id} level required");
                active
                    .add(
                        &format!("xfrm policy add {rule} {template}"),
                        format!("xfrm policy delete {rule}"),
                    )
                    .context("ESP policy")?;
            }
        }
        ip(&format!("addr add {}/32 dev {dev}", d.local4))?;
        ip(&format!("addr add {}/128 dev {dev} nodad", d.local6))?;
        ip(&format!("link set {dev} mtu {mtu} up"))?;
        if let Some(budget) = c.budget(mtu) {
            let limit = format!("{}kbit", budget.kbit());
            let ok = bounded_tool("/usr/sbin/tc")
                .args([
                    "qdisc",
                    "replace",
                    "dev",
                    dev,
                    "root",
                    "cake",
                    "bandwidth",
                    &limit,
                    "besteffort",
                    "flows",
                    "overhead",
                    &budget::OVERHEAD.to_string(),
                    "no-ack-filter",
                ])
                .status()?;
            ensure!(ok.success(), "CAKE unavailable");
        }
        active.routes(c, mtu, true)?;
        Ok(active)
    }
    fn set_batch(c: &Config, mtu: u16) -> Result<()> {
        if let Some(bytes) = c.batch(mtu) {
            let dev = &c.device.name;
            ip(&format!(
                "link set dev {dev} gso_max_size {bytes} gso_ipv4_max_size {bytes}"
            ))
            .context("XFRM transmit batch size")?;
        }
        Ok(())
    }
    fn routes(&mut self, c: &Config, mtu: u16, install: bool) -> Result<()> {
        let d = &c.device;
        let dev = &d.name;
        let ack = if c.quick_ack { " quickack 1" } else { "" };
        let cc = if c.bbr { " congctl bbr" } else { "" };
        let start = c
            .budget(mtu)
            .filter(|_| c.bbr && c.paced_start.unwrap_or(true))
            .and_then(|budget| budget.initial_window())
            .map(|n| format!(" initcwnd {n}"))
            .unwrap_or_default();
        for (dst, src) in [
            (format!("{}/32", d.peer4), d.local4.to_string()),
            (format!("{}/128", d.peer6), d.local6.to_string()),
        ] {
            let route = format!("{dst} dev {dev} src {src} mtu {mtu}{cc}{start}{ack}");
            if install {
                self.add(
                    &format!("route add {route}"),
                    format!("route del {dst} dev {dev} src {src}"),
                )?;
            } else {
                ip(&format!("route change {route}"))?;
            }
        }
        Ok(())
    }
}
/// PLPMTUD on the authenticated control path is an upper bound. ESP may
/// follow a different path. Verify both inner families before announcing ready.
async fn fits(c: &Config, mtu: u16) -> bool {
    async fn probe(family: &str, src: String, dst: String, size: u16) -> bool {
        let result = tokio::process::Command::new("/usr/bin/ping")
            .args([
                family,
                "-n",
                "-c",
                "1",
                "-W",
                "1",
                "-I",
                &src,
                "-M",
                "do",
                "-s",
                &size.to_string(),
                &dst,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status()
            .await;
        result.is_ok_and(|status| status.success())
    }
    let d = &c.device;
    let check = async {
        let (a, b) = tokio::join!(
            probe("-4", d.local4.to_string(), d.peer4.to_string(), mtu - 28),
            probe("-6", d.local6.to_string(), d.peer6.to_string(), mtu - 48)
        );
        a && b
    };
    timeout(Duration::from_millis(1400), check)
        .await
        .unwrap_or(false)
}

async fn setup(c: &Config, server: bool, conn: &Connection) -> Result<(Active, u16)> {
    ensure!(conn.remote_address() == c.remote.into(), "address mismatch");
    let peer = conn
        .peer_identity()
        .context("missing identity")?
        .downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
        .map_err(|_| anyhow::anyhow!("unexpected identity"))?;
    let cert = peer.first().context("empty certificate chain")?;
    ensure!(
        c.peer_sha256
            .eq_ignore_ascii_case(&hex::encode(digest(&SHA256, cert.as_ref()))),
        "pin mismatch"
    );
    let mut hello = c.hello(server);
    let (mut tx, mut rx) = if server {
        conn.accept_bi().await?
    } else {
        conn.open_bi().await?
    };
    tx.write_all(&hello).await?;
    let mut other = vec![0; hello.len()];
    rx.read_exact(&mut other).await?;
    ensure!(other == hello, "tunnel parameters disagree");
    let mut mtu = BASE_MTU;
    if c.adaptive_mtu {
        // Wait at most two RTTs for the ongoing discovery. A missing probe
        // result never raises the MTU.
        let wait = (conn.rtt() * 2).clamp(Duration::from_millis(5), Duration::from_millis(300));
        tokio::time::sleep(wait).await;
        let local = budget::offer(conn.stats().path.current_mtu);
        tx.write_all(&local.to_be_bytes()).await?;
        let mut peer = [0; 2];
        rx.read_exact(&mut peer).await?;
        mtu = budget::common(local, u16::from_be_bytes(peer)).context("invalid peer MTU")?;
        hello.extend_from_slice(&mtu.to_be_bytes());
    }
    let mut active = Active::install(c, server, conn, &hello, mtu)?;
    if mtu > BASE_MTU {
        tx.write_all(b"UP").await?;
        let mut up = [0; 2];
        rx.read_exact(&mut up).await?;
        ensure!(up == *b"UP", "peer path not installed");
        let local = fits(c, mtu).await;
        tx.write_all(&[u8::from(local)]).await?;
        let mut remote = [0; 1];
        rx.read_exact(&mut remote).await?;
        ensure!(remote[0] <= 1, "invalid probe response");
        if !local || remote[0] == 0 {
            mtu = BASE_MTU;
            ip(&format!("link set dev {} mtu {mtu}", c.device.name))?;
            active.routes(c, mtu, false)?;
        }
    }
    // Only program GSO once. A rejected MTU can require a cap while the
    // final MTU needs the kernel default, or vice versa.
    Active::set_batch(c, mtu)?;
    tx.write_all(b"OK").await?;
    tx.finish()?;
    ensure!(rx.read_to_end(2).await? == b"OK", "peer setup failed");
    Ok((active, mtu))
}
// Keep the UDP socket bound while old QUIC connections drain. A new connection
// still performs its own certificate checks and TLS exporter derivation.
fn endpoint(c: &Config, server: bool) -> Result<Endpoint> {
    if server {
        let identity = Identity::load(&c.identity)?;
        let mut cfg = identity.server_alpn(ALPN)?;
        cfg.transport_config(transport(Profile::Cubic));
        cfg.migration(false);
        Ok(Endpoint::server(cfg, c.local.into())?)
    } else {
        Ok(Endpoint::client(c.local.into())?)
    }
}
async fn session(c: &Config, server: bool, ep: &Endpoint) -> Result<()> {
    let conn = if server {
        loop {
            let incoming = ep.accept().await.context("listener stopped")?;
            if incoming.remote_address() != c.remote.into() {
                incoming.refuse();
                continue;
            }
            break timeout(Duration::from_secs(8), incoming.into_future()).await??;
        }
    } else {
        // A fresh TLS configuration intentionally carries no resumption tickets.
        let mut cfg = Identity::load(&c.identity)?.client_alpn(ALPN)?;
        cfg.transport_config(transport(Profile::Cubic));
        timeout(
            Duration::from_secs(8),
            ep.connect_with(cfg, c.remote.into(), &c.name)?,
        )
        .await??
    };
    let (_active, mtu) = timeout(Duration::from_secs(10), setup(c, server, &conn)).await??;
    // Existing dev.5 consumers validate every line in the readiness log.
    if c.adaptive_mtu || c.paced_batches {
        eprintln!("AeroP path mtu={mtu}");
        if let Some(budget) = c.budget(mtu) {
            eprintln!(
                "AeroP shaped kbit={} ideal_tcp4_kbit={} batch_bytes={:?}",
                budget.kbit(),
                budget.payload_ceiling_kbit(),
                c.batch(mtu)
            );
        }
    }
    eprintln!("AeroP kernel ready");
    tokio::select! {
        cause=conn.closed()=>match cause {
            quinn::ConnectionError::ApplicationClosed(close) if close.error_code == 0u32.into() && close.reason.as_ref() == b"renew" => Ok(()),
            _ => bail!("control lost")
        },
        _=tokio::time::sleep(Duration::from_secs(c.renew_seconds.unwrap_or(TTL-60)))=>{conn.close(0u32.into(),b"renew");Ok(())}
    }
}
pub async fn run(c: Config, server: bool) -> Result<()> {
    c.validate()?;
    let ep = endpoint(&c, server)?;
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let work = async {
        loop {
            if let Err(err) = session(&c, server, &ep).await {
                eprintln!("kernel session stopped: {err:#}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    };
    tokio::select! {_=work=>Ok(()),_=tokio::signal::ctrl_c()=>Ok(()),_=term.recv()=>Ok(())}
}
