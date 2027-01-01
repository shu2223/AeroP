use crate::{Link, Policy, session::WAIT, wire::*};
use anyhow::{Result, bail, ensure};
use bytes::{Buf, BufMut, Bytes, BytesMut};
use quinn::{Connection, RecvStream, SendStream};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};
use tokio::{
    net::{TcpStream, UdpSocket},
    sync::{Semaphore, mpsc},
    time::timeout,
};

pub(crate) type Routes = Arc<Mutex<HashMap<u32, mpsc::Sender<Bytes>>>>;
pub(crate) fn router(c: &Connection) -> Routes {
    let routes: Routes = Default::default();
    let out = routes.clone();
    let c = c.clone();
    tokio::spawn(async move {
        while let Ok(mut data) = c.read_datagram().await {
            if data.len() < 4 || data.len() > MTU + 4 {
                continue;
            }
            let id = data.get_u32();
            if let Some(rx) = routes.lock().unwrap().get(&id) {
                let _ = rx.try_send(data);
            }
        }
        routes.lock().unwrap().clear();
    });
    out
}
struct Route {
    routes: Routes,
    id: u32,
    rx: mpsc::Receiver<Bytes>,
}
impl Drop for Route {
    fn drop(&mut self) {
        self.routes.lock().unwrap().remove(&self.id);
    }
}
fn register(routes: &Routes, id: u32) -> Route {
    let (tx, rx) = mpsc::channel(64);
    routes.lock().unwrap().insert(id, tx);
    Route {
        routes: routes.clone(),
        id,
        rx,
    }
}
pub struct Datagrams {
    route: Route,
    conn: Connection,
    _tx: SendStream,
    rx: RecvStream,
}
impl Datagrams {
    pub fn send(&self, b: &[u8]) -> Result<()> {
        send(&self.conn, self.route.id, b)
    }
    pub async fn recv(&mut self) -> Result<Bytes> {
        tokio::select! {d=self.route.rx.recv()=>d.ok_or_else(||anyhow::anyhow!("session closed")),_=self.rx.read_chunk(1,true)=>bail!("association closed")}
    }
    pub fn max_payload(&self) -> usize {
        self.conn
            .max_datagram_size()
            .unwrap_or(0)
            .saturating_sub(4)
            .min(MTU)
    }
}
fn send(c: &Connection, id: u32, b: &[u8]) -> Result<()> {
    ensure!(b.len() <= MTU, "oversize datagram");
    let mut v = BytesMut::with_capacity(b.len() + 4);
    v.put_u32(id);
    v.extend_from_slice(b);
    c.send_datagram(v.freeze())?;
    Ok(())
}
pub async fn bridge(s: TcpStream, mut tx: SendStream, mut rx: RecvStream) -> Result<()> {
    s.set_nodelay(true)?;
    let (mut r, mut w) = s.into_split();
    let up = async {
        tokio::io::copy_buf(
            &mut tokio::io::BufReader::with_capacity(32768, &mut r),
            &mut tx,
        )
        .await?;
        tx.finish()?;
        Ok::<_, anyhow::Error>(())
    };
    let down = async {
        use std::io::IoSlice;
        use tokio::io::AsyncWriteExt;
        // Drain only immediately available segments. Never wait for a batch to fill.
        let mut chunks: [Bytes; 16] = Default::default();
        while let Some(n) = rx.read_chunks(&mut chunks).await? {
            if n == 1 {
                w.write_all(&chunks[0]).await?;
            } else {
                let mut slices: [IoSlice<'_>; 16] =
                    std::array::from_fn(|i| IoSlice::new(&chunks[i]));
                let mut pending = &mut slices[..n];
                while !pending.is_empty() {
                    let written = w.write_vectored(pending).await?;
                    ensure!(written != 0, "socket write stalled");
                    IoSlice::advance_slices(&mut pending, written);
                }
            }
            chunks[..n].fill(Bytes::new());
        }
        tokio::io::AsyncWriteExt::shutdown(&mut w).await?;
        Ok::<_, anyhow::Error>(())
    };
    tokio::try_join!(up, down)?;
    Ok(())
}
impl Link {
    async fn open(
        &self,
        kind: u16,
        addr: Option<SocketAddr>,
        prefix: &[u8],
    ) -> Result<(SendStream, RecvStream)> {
        ensure!(self.caps & kind != 0, "feature unavailable");
        timeout(WAIT, async {
            let (mut tx, mut rx) = self.conn.open_bi().await?;
            let mut header = vec![kind as u8];
            if let Some(a) = addr {
                header.extend(target(a));
            }
            ensure!(prefix.len() <= 16384, "initial data too long");
            header.extend_from_slice(prefix);
            tx.write_all(&header).await?;
            let mut status = [0];
            rx.read_exact(&mut status).await?;
            ensure!(status == [0], "open failed: {}", status[0]);
            Ok((tx, rx))
        })
        .await?
    }
    pub async fn tcp(&self, addr: SocketAddr) -> Result<(SendStream, RecvStream)> {
        self.tcp_with_prefix(addr, &[]).await
    }
    /// Pipeline up to 16 KiB of initial bytes on an already authenticated connection.
    /// An error after a write does not guarantee the target received zero bytes.
    pub async fn tcp_with_prefix(
        &self,
        addr: SocketAddr,
        prefix: &[u8],
    ) -> Result<(SendStream, RecvStream)> {
        self.open(TCP, Some(addr), prefix).await
    }
    pub async fn udp(&self, addr: SocketAddr) -> Result<Datagrams> {
        self.associate(UDP, Some(addr)).await
    }
    pub(crate) async fn associate(&self, kind: u16, addr: Option<SocketAddr>) -> Result<Datagrams> {
        let (tx, rx) = self.open(kind, addr, &[]).await?;
        let route = register(&self.routes, u32::try_from(tx.id().index())?);
        Ok(Datagrams {
            route,
            conn: self.conn.clone(),
            _tx: tx,
            rx,
        })
    }
}
async fn header(
    rx: &mut RecvStream,
    caps: u16,
    p: &RwLock<Policy>,
) -> Result<(u16, Option<SocketAddr>)> {
    let mut kind = [0];
    rx.read_exact(&mut kind).await?;
    let k = kind[0] as u16;
    ensure!(caps & k != 0, "missing capability");
    if k == IP {
        return Ok((k, None));
    }
    ensure!(matches!(k, TCP | UDP), "invalid type");
    let mut b = [0; 19];
    rx.read_exact(&mut b[..1]).await?;
    let size = match b[0] {
        4 => 7,
        6 => 19,
        _ => bail!("address family"),
    };
    rx.read_exact(&mut b[1..size]).await?;
    let a = address(&b[..size])?;
    ensure!(p.read().unwrap().targets.contains(&a), "forbidden target");
    Ok((k, Some(a)))
}
#[derive(Clone)]
pub(crate) struct Gate {
    pub sender: mpsc::Sender<Tunnel>,
    pub slot: Arc<Semaphore>,
}
#[allow(clippy::too_many_arguments)]
async fn handle(
    c: Connection,
    mut tx: SendStream,
    mut rx: RecvStream,
    caps: u16,
    policy: Arc<RwLock<Policy>>,
    routes: Routes,
    tun: Gate,
    lease: tokio::sync::OwnedSemaphorePermit,
) -> Result<()> {
    let Ok((k, addr)) = timeout(WAIT, header(&mut rx, caps, &policy)).await? else {
        tx.write_all(&[1]).await?;
        tx.finish()?;
        return Ok(());
    };
    if k == IP {
        let Ok(exclusive) = tun.slot.try_acquire_owned() else {
            tx.write_all(&[3]).await?;
            tx.finish()?;
            return Ok(());
        };
        let slot = tun
            .sender
            .try_reserve()
            .map_err(|_| anyhow::anyhow!("tunnel limit"))?;
        let route = register(&routes, u32::try_from(tx.id().index())?);
        tx.write_all(&[0]).await?;
        let mut tunnel = Tunnel::new(Datagrams {
            route,
            conn: c,
            _tx: tx,
            rx,
        });
        tunnel.permits = Some((lease, exclusive));
        slot.send(tunnel);
        return Ok(());
    }
    let a = addr.ok_or_else(|| anyhow::anyhow!("missing address"))?;
    if k == TCP {
        let Ok(Ok(s)) = timeout(Duration::from_secs(5), TcpStream::connect(a)).await else {
            tx.write_all(&[2]).await?;
            tx.finish()?;
            return Ok(());
        };
        tx.write_all(&[0]).await?;
        bridge(s, tx, rx).await
    } else {
        let udp = UdpSocket::bind(if a.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).await?;
        udp.connect(a).await?;
        let mut route = register(&routes, u32::try_from(tx.id().index())?);
        tx.write_all(&[0]).await?;
        let mut buf = [0u8; MTU + 1];
        loop {
            tokio::select! {
            _=rx.read_chunk(1,true)=>break,
            data=route.rx.recv()=>if let Some(d)=data{udp.send(&d).await?;}else{break},
            n=udp.recv(&mut buf)=>{let n=n?;if n<=MTU{let _=send(&c,route.id,&buf[..n]);}},
            _=tokio::time::sleep(Duration::from_secs(120))=>break
            }
        }
        Ok(())
    }
}
pub(crate) async fn serve(
    c: Connection,
    caps: u16,
    policy: Arc<RwLock<Policy>>,
    flows: Arc<Semaphore>,
    tun: Gate,
) {
    let routes = router(&c);
    let mut jobs = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
        b=c.accept_bi()=>{
        let Ok((tx,rx))=b else{break};
        let Ok(lease)=flows.clone().try_acquire_owned() else{continue};
        let task=handle(c.clone(),tx,rx,caps,policy.clone(),routes.clone(),tun.clone(),lease);
        jobs.spawn(async move{let _=task.await;});
        },
        Some(_)=jobs.join_next()=>{}
        }
    }
}
/// IP packets normally use DATAGRAM. A path below the IPv6 minimum MTU
/// carries oversized packets in a length-delimited lane on the same stream.
pub struct Tunnel {
    permits: Option<(
        tokio::sync::OwnedSemaphorePermit,
        tokio::sync::OwnedSemaphorePermit,
    )>,
    route: Route,
    conn: Connection,
    tx: SendStream,
    large: mpsc::Receiver<Bytes>,
    worker: tokio::task::JoinHandle<()>,
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.worker.abort()
    }
}
impl Link {
    pub async fn tunnel(&self) -> Result<Tunnel> {
        Ok(Tunnel::new(self.associate(IP, None).await?))
    }
}
impl Tunnel {
    fn new(d: Datagrams) -> Self {
        let Datagrams {
            route,
            conn,
            _tx: tx,
            mut rx,
        } = d;
        let (sink, large) = mpsc::channel(16);
        let worker = tokio::spawn(async move {
            let mut len = [0; 2];
            while rx.read_exact(&mut len).await.is_ok() {
                let n = u16::from_be_bytes(len) as usize;
                if !(20..=MTU).contains(&n) {
                    break;
                }
                let mut buf = vec![0; n];
                if rx.read_exact(&mut buf).await.is_err() || sink.send(buf.into()).await.is_err() {
                    break;
                }
            }
        });
        Self {
            route,
            conn,
            tx,
            large,
            permits: None,
            worker,
        }
    }
    pub async fn send(&mut self, b: &[u8]) -> Result<()> {
        packet(b)?;
        if self
            .conn
            .max_datagram_size()
            .is_some_and(|n| b.len() + 4 <= n)
        {
            return send(&self.conn, self.route.id, b);
        }
        self.tx.write_all(&(b.len() as u16).to_be_bytes()).await?;
        self.tx.write_all(b).await?;
        Ok(())
    }
    pub async fn recv(&mut self) -> Result<Bytes> {
        let b = tokio::select! {d=self.route.rx.recv()=>d,d=self.large.recv()=>d}
            .ok_or_else(|| anyhow::anyhow!("tunnel closed"))?;
        packet(&b)?;
        Ok(b)
    }
}

impl crate::device::IpChannel for Tunnel {
    async fn send_packet(&mut self, data: &[u8]) -> Result<()> {
        self.send(data).await
    }
    async fn recv_packet(&mut self) -> Result<Bytes> {
        self.recv().await
    }
}
