//! Bounded local forwarders for SDK clients and the headless executable.
use crate::{Link, bridge, wire};
use anyhow::Result;
use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, UdpSocket},
    sync::mpsc,
    task::JoinSet,
};

pub async fn tcp(link: Arc<Link>, listener: &TcpListener, target: SocketAddr) -> Result<()> {
    let mut jobs = JoinSet::new();
    loop {
        tokio::select! {
            incoming=listener.accept(),if jobs.len()<2048=>{
                let (s,_)=incoming?;
                let active=link.clone();
                jobs.spawn(async move{
                    let mut prefix=[0u8;4096];
                let n=match s.try_read(&mut prefix){
                    Ok(n)=>n,
                    Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>0,
                    Err(e)=>return Err(e.into()),
                };
                let (tx,rx)=active.tcp_with_prefix(target,&prefix[..n]).await?;
                    bridge(s,tx,rx).await
                });
            },
            Some(_)=jobs.join_next()=>{},
            _=link.closed()=>return Ok(()),
        }
    }
}

async fn association(
    link: Arc<Link>,
    sock: Arc<UdpSocket>,
    source: SocketAddr,
    target: SocketAddr,
    mut input: mpsc::Receiver<Vec<u8>>,
    idle: Duration,
) -> Result<()> {
    let mut d = link.udp(target).await?;
    loop {
        tokio::select! {
            incoming=input.recv()=>match incoming{
                Some(b)=>{let _=d.send(&b);},
                None=>return Ok(()),
            },
            response=d.recv()=>{sock.send_to(&response?,source).await?;},
            _=tokio::time::sleep(idle)=>return Ok(()),
        }
    }
}

pub async fn udp(
    link: Arc<Link>,
    sock: Arc<UdpSocket>,
    target: SocketAddr,
    idle: Duration,
) -> Result<()> {
    let mut buf = [0; wire::MTU + 1];
    let mut routes: HashMap<SocketAddr, mpsc::Sender<Vec<u8>>> = HashMap::new();
    let mut jobs = JoinSet::new();
    loop {
        let (n, source) = tokio::select! {
            msg=sock.recv_from(&mut buf)=>msg?,
            Some(_)=jobs.join_next()=>continue,
            _=link.closed()=>return Ok(()),
        };
        if n > wire::MTU {
            continue;
        }
        let payload = buf[..n].to_vec();
        let first = if let Some(sender) = routes.get(&source) {
            match sender.try_send(payload) {
                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => continue,
                Err(mpsc::error::TrySendError::Closed(data)) => data,
            }
        } else {
            payload
        };
        routes.retain(|_, v| !v.is_closed());
        if routes.len() >= 256 {
            continue;
        }
        let (tx, rx) = mpsc::channel(32);
        tx.try_send(first)?;
        routes.insert(source, tx);
        jobs.spawn(association(
            link.clone(),
            sock.clone(),
            source,
            target,
            rx,
            idle,
        ));
    }
}
