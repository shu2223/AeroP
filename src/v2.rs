//! Experimental AeroP/2 point-to-point datagram backend.
use crate::wire::packet;
use anyhow::{Result, anyhow, ensure};
use boringtun::{
    noise::{Tunn, TunnResult},
    x25519::{PublicKey, StaticSecret},
};
use bytes::Bytes;
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{net::UdpSocket, sync::mpsc, task::JoinSet};

pub fn keys() -> Result<([u8; 32], [u8; 32])> {
    let mut b = [0; 32];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| anyhow!("system random unavailable"))?;
    Ok((b, PublicKey::from(&StaticSecret::from(b)).to_bytes()))
}
// Internal IPv6 envelope for BoringTun's IP interface. Never routed by the OS.
fn wrap(b: &[u8]) -> Vec<u8> {
    let mut buf = vec![0; 44 + b.len()];
    buf[0] = 0x60;
    buf[4..6].copy_from_slice(&((b.len() + 4) as u16).to_be_bytes());
    buf[6] = 253;
    buf[7] = 1;
    buf[23] = 1;
    buf[39] = 1;
    buf[40..44].copy_from_slice(b"AP\x02\x04");
    buf[44..].copy_from_slice(b);
    buf
}
pub struct Backend {
    tx: mpsc::Sender<Vec<u8>>,
    rx: mpsc::Receiver<Bytes>,
    tasks: JoinSet<()>,
    sent: Arc<Vec<AtomicU64>>,
}
impl Backend {
    /// Stripe packets round-robin or replicate ciphertext for first-arrival delivery.
    pub fn start(
        paths: Vec<UdpSocket>,
        key: [u8; 32],
        peer: [u8; 32],
        replicate: bool,
    ) -> Result<Self> {
        ensure!(
            (1..=4).contains(&paths.len()),
            "need 1 to 4 connected paths"
        );
        ensure!(key != [0; 32] && peer != [0; 32], "empty key");
        let mut tun = Tunn::new(
            StaticSecret::from(key),
            PublicKey::from(peer),
            None,
            Some(15),
            1,
            None,
        );
        let (tx, mut plain) = mpsc::channel::<Vec<u8>>(128);
        let (sink, rx) = mpsc::channel(128);
        let (input, mut net) = mpsc::channel(256);
        let paths: Vec<_> = paths.into_iter().map(Arc::new).collect();
        let mut tasks = JoinSet::new();
        for (i, p) in paths.iter().cloned().enumerate() {
            let from = p.peer_addr()?.ip();
            let submit = input.clone();
            tasks.spawn(async move {
                let mut buf = [0; 2048];
                loop {
                    match p.recv(&mut buf).await {
                        Ok(n) if n > 0 && n <= 1600 => {
                            if submit
                                .send((i, from, Bytes::copy_from_slice(&buf[..n])))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                    }
                }
            });
        }
        let sent: Arc<Vec<_>> = Arc::new(paths.iter().map(|_| AtomicU64::new(0)).collect());
        let counters = sent.clone();
        tasks.spawn(async move{
 let mut ticks=tokio::time::interval(Duration::from_millis(250));
 let mut seq=0;let mut out=[0;4096];
 loop{
 let mut reply=None;
 let mut result=tokio::select!{
 b=plain.recv()=>match b{Some(v)=>tun.encapsulate(&v,&mut out),None=>break},
 r=net.recv()=>match r{Some((i,from,b))=>{reply=Some(i);tun.decapsulate(Some(from),&b,&mut out)},None=>break},
 _=ticks.tick()=>tun.update_timers(&mut out)
 };
 loop{
 match result{
 TunnResult::WriteToNetwork(b)=>{
 let idx=reply.unwrap_or(seq%paths.len());if reply.is_none(){seq=seq.wrapping_add(1)}
 for j in 0..paths.len(){
 let i=(idx+j)%paths.len();
 if paths[i].send(b).await.is_ok(){counters[i].fetch_add(1,Ordering::Relaxed);if !replicate{break}}
 }
 },
 TunnResult::WriteToTunnelV6(b,_) if b.len()>=44 && b[6]==253 && &b[40..44]==b"AP\x02\x04"=>{
 if packet(&b[44..]).is_ok(){let _=sink.try_send(Bytes::copy_from_slice(&b[44..]));}
 },
 _=>break
 }
 if reply.is_none(){break}
 result=tun.decapsulate(None,&[],&mut out);
 }
 }
 });
        Ok(Self {
            tx,
            rx,
            tasks,
            sent,
        })
    }
    pub fn counters(&self) -> Vec<u64> {
        self.sent
            .iter()
            .map(|v| v.load(Ordering::Relaxed))
            .collect()
    }
    pub async fn send(&self, b: &[u8]) -> Result<()> {
        packet(b)?;
        self.tx
            .send(wrap(b))
            .await
            .map_err(|_| anyhow!("backend closed"))
    }
    pub async fn recv(&mut self) -> Result<Bytes> {
        self.rx
            .recv()
            .await
            .ok_or_else(|| anyhow!("backend closed"))
    }
}
impl Drop for Backend {
    fn drop(&mut self) {
        self.tasks.abort_all()
    }
}

impl crate::device::IpChannel for Backend {
    async fn send_packet(&mut self, data: &[u8]) -> Result<()> {
        self.send(data).await
    }
    async fn recv_packet(&mut self) -> Result<Bytes> {
        self.recv().await
    }
}
