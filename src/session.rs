use crate::{identity::Identity, wire::*};
use anyhow::{Result, ensure};
use quinn::{Connection, Endpoint, TransportConfig};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};
use tokio::{
    sync::{Semaphore, broadcast},
    time::timeout,
};

pub(crate) const WAIT: Duration = Duration::from_secs(8);
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    #[default]
    Auto,
    Cubic,
    Bbr,
}
pub fn transport(profile: Profile) -> Arc<TransportConfig> {
    let mut t = TransportConfig::default();
    t.max_concurrent_bidi_streams(2048u32.into())
        .max_concurrent_uni_streams(0u32.into())
        .max_idle_timeout(Some(Duration::from_secs(25).try_into().unwrap()))
        .keep_alive_interval(Some(Duration::from_secs(7)))
        .stream_receive_window((16u32 << 20).into())
        .receive_window((64u32 << 20).into())
        .send_window(64 << 20)
        .datagram_receive_buffer_size(Some(2 << 20))
        .datagram_send_buffer_size(256 << 10);
    if profile == Profile::Auto {
        t.congestion_controller_factory(Arc::new(crate::adaptive::Factory));
        let mut ack = quinn::AckFrequencyConfig::default();
        ack.max_ack_delay(Some(Duration::from_millis(4)))
            .ack_eliciting_threshold(2u32.into());
        t.ack_frequency_config(Some(ack));
    }
    if profile == Profile::Bbr {
        t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    }
    Arc::new(t)
}
#[derive(Clone, Debug)]
pub enum State {
    Connecting,
    Negotiating,
    Ready(usize),
    Closed(usize),
    Failed,
}
#[derive(Clone, Serialize, Debug)]
pub struct Stats {
    pub id: usize,
    pub rtt_us: u64,
    pub min_rtt_us: u64,
    pub sent: u64,
    pub received: u64,
    pub lost_packets: u64,
    pub packets: u64,
    pub cwnd: u64,
    pub mtu: u16,
    pub queued_bytes: usize,
}
pub fn stats(c: &Connection) -> Stats {
    let s = c.stats();
    let p = s.path;
    Stats {
        id: c.stable_id(),
        rtt_us: p.rtt.as_micros() as _,
        min_rtt_us: p.min_rtt.as_micros() as _,
        sent: s.udp_tx.bytes,
        received: s.udp_rx.bytes,
        lost_packets: p.lost_packets,
        packets: p.sent_packets,
        cwnd: p.cwnd,
        mtu: p.current_mtu,
        queued_bytes: (256usize << 10).saturating_sub(c.datagram_send_buffer_space()),
    }
}
fn tune(c: Connection, profile: Profile) {
    if profile != Profile::Auto {
        return;
    }
    tokio::spawn(async move {
        let mut prev = c.stats();
        let mut peak = 0u64;
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {_=c.closed()=>break,_=tick.tick()=>{
            let now=c.stats();let path=now.path;
            let rate=now.udp_rx.bytes.saturating_sub(prev.udp_rx.bytes).max(now.udp_tx.bytes.saturating_sub(prev.udp_tx.bytes))*4;
            peak=rate.max(peak*7/8);
            let bdp=(peak as f64*path.min_rtt.as_secs_f64()) as u64;
            let pressure=path.rtt>path.min_rtt+Duration::from_millis(20)||path.lost_packets.saturating_sub(prev.path.lost_packets)*50>path.sent_packets.saturating_sub(prev.path.sent_packets);
            let win=(bdp.saturating_mul(if pressure{2}else{4})).clamp(4<<20,64<<20);
            c.set_send_window(win);c.set_receive_window((win as u32).into());
            prev=now;
            }}
        }
    });
}
#[derive(Clone)]
pub struct Client {
    ep: Endpoint,
    profile: Profile,
    events: broadcast::Sender<State>,
}
pub struct Link {
    pub(crate) conn: Connection,
    pub caps: u16,
    pub(crate) routes: crate::relay::Routes,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.close()
    }
}
impl Link {
    pub fn stats(&self) -> Stats {
        stats(&self.conn)
    }
    pub fn close(&self) {
        self.conn.close(0u32.into(), b"closed")
    }
    pub async fn closed(&self) {
        self.conn.closed().await;
    }
}
impl Client {
    pub fn new(id: Identity, ipv6: bool, profile: Profile) -> Result<Self> {
        Self::bind(
            id,
            if ipv6 { "[::]:0" } else { "0.0.0.0:0" }.parse()?,
            profile,
        )
    }
    pub fn bind(id: Identity, bind: SocketAddr, profile: Profile) -> Result<Self> {
        let mut cfg = id.client()?;
        cfg.transport_config(transport(profile));
        let mut ep = Endpoint::client(bind)?;
        ep.set_default_client_config(cfg);
        Ok(Self {
            ep,
            profile,
            events: broadcast::channel(64).0,
        })
    }
    pub fn subscribe(&self) -> broadcast::Receiver<State> {
        self.events.subscribe()
    }
    pub async fn connect(&self, addr: SocketAddr, name: &str, need: u16) -> Result<Link> {
        let _ = self.events.send(State::Connecting);
        let r = timeout(WAIT, async {
            ensure!(need & !ALL == 0, "invalid capabilities");
            let conn = self.ep.connect(addr, name)?.await?;
            let _ = self.events.send(State::Negotiating);
            let (mut tx, mut rx) = conn.open_bi().await?;
            tx.write_all(&offer(ALL, need)).await?;
            tx.finish()?;
            let h = rx.read_to_end(8).await?;
            let caps = negotiate(&h, ALL)?;
            ensure!(caps & need == need, "required capability refused");
            let id = conn.stable_id();
            let _ = self.events.send(State::Ready(id));
            let watch = conn.clone();
            let ev = self.events.clone();
            tokio::spawn(async move {
                watch.closed().await;
                let _ = ev.send(State::Closed(id));
            });
            tune(conn.clone(), self.profile);
            let routes = crate::relay::router(&conn);
            Ok(Link { conn, caps, routes })
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|v| v);
        if r.is_err() {
            let _ = self.events.send(State::Failed);
        }
        r
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    pub targets: Vec<SocketAddr>,
    pub tunnel: bool,
    pub profile: Profile,
}
impl Policy {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.targets.len() <= 4096
                && self
                    .targets
                    .iter()
                    .all(|a| a.port() != 0 && !a.ip().is_unspecified() && !a.ip().is_multicast()),
            "invalid allowlist"
        );
        Ok(())
    }
}
pub type Authorizer = Arc<dyn Fn(&[u8]) -> bool + Send + Sync>;
type Registry = Arc<Mutex<HashMap<usize, Connection>>>;
pub struct Server {
    errors: Arc<std::sync::atomic::AtomicU64>,
    tunnels: tokio::sync::Mutex<tokio::sync::mpsc::Receiver<crate::Tunnel>>,
    ep: Endpoint,
    pub addr: SocketAddr,
    registry: Registry,
    policy: Arc<RwLock<Policy>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}
impl Server {
    pub fn bind(addr: SocketAddr, id: Identity, policy: Policy) -> Result<Self> {
        Self::authorized(addr, id, policy, Arc::new(|_| true))
    }
    pub fn authorized(
        addr: SocketAddr,
        id: Identity,
        policy: Policy,
        auth: Authorizer,
    ) -> Result<Self> {
        policy.validate()?;
        let mut cfg = id.server()?;
        cfg.transport_config(transport(policy.profile));
        let ep = Endpoint::server(cfg, addr)?;
        let addr = ep.local_addr()?;
        let registry: Registry = Default::default();
        let policy = Arc::new(RwLock::new(policy));
        let (sender, tun_rx) = tokio::sync::mpsc::channel(1);
        let tun_tx = crate::relay::Gate {
            sender,
            slot: Arc::new(Semaphore::new(1)),
        };
        let errors = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let server = Self {
            errors: errors.clone(),
            tunnels: tokio::sync::Mutex::new(tun_rx),
            ep: ep.clone(),
            addr,
            registry: registry.clone(),
            policy: policy.clone(),
        };
        let sessions = Arc::new(Semaphore::new(1024));
        let flows = Arc::new(Semaphore::new(10240));
        tokio::spawn(async move {
            while let Some(inc) = ep.accept().await {
                let Ok(lease) = sessions.clone().try_acquire_owned() else {
                    inc.refuse();
                    continue;
                };
                let errors = errors.clone();
                let tun_tx = tun_tx.clone();
                let (reg, policy, auth, flows) = (
                    registry.clone(),
                    policy.clone(),
                    auth.clone(),
                    flows.clone(),
                );
                tokio::spawn(async move {
                    let _lease = lease;
                    let r = timeout(WAIT, async {
                        let c = inc.await?;
                        let peer = c
                            .peer_identity()
                            .and_then(|v| {
                                v.downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
                                    .ok()
                            })
                            .ok_or_else(|| anyhow::anyhow!("missing identity"))?;
                        ensure!(
                            peer.first().is_some_and(|cert| auth(cert.as_ref())),
                            "access denied"
                        );
                        let (mut tx, mut rx) = c.accept_bi().await?;
                        let h = rx.read_to_end(8).await?;
                        let p = policy.read().unwrap().clone();
                        let caps = negotiate(&h, if p.tunnel { ALL } else { TCP | UDP })?;
                        tx.write_all(&offer(caps, 0)).await?;
                        tx.finish()?;
                        Ok::<_, anyhow::Error>((c, caps, p.profile))
                    })
                    .await;
                    if let Ok(Ok((c, caps, profile))) = r {
                        let id = c.stable_id();
                        reg.lock().unwrap().insert(id, c.clone());
                        tune(c.clone(), profile);
                        crate::relay::serve(c, caps, policy, flows, tun_tx).await;
                        reg.lock().unwrap().remove(&id);
                    } else {
                        errors.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                });
            }
        });
        Ok(server)
    }
    pub async fn accept_tunnel(&self) -> Result<crate::Tunnel> {
        self.tunnels
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| anyhow::anyhow!("server closed"))
    }
    pub fn errors(&self) -> u64 {
        self.errors.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn sessions(&self) -> Vec<Stats> {
        self.registry.lock().unwrap().values().map(stats).collect()
    }
    pub fn close(&self, id: usize) -> bool {
        if let Some(c) = self.registry.lock().unwrap().get(&id) {
            c.close(0u32.into(), b"admin");
            true
        } else {
            false
        }
    }
    pub fn reload(&self, p: Policy) -> Result<()> {
        p.validate()?;
        let mut old = self.policy.write().unwrap();
        ensure!(
            old.profile == p.profile && old.tunnel == p.tunnel,
            "restart required"
        );
        *old = p;
        Ok(())
    }
    pub fn shutdown(&self) {
        self.ep.close(0u32.into(), b"shutdown");
    }
}
