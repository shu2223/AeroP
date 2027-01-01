use anyhow::{Result, ensure};
pub const TCP: u16 = 1;
pub const UDP: u16 = 2;
pub const IP: u16 = 4;
pub const ALL: u16 = 7;
pub const MTU: usize = 1280;
pub fn offer(caps: u16, required: u16) -> [u8; 8] {
    let [a, b] = caps.to_be_bytes();
    let [c, d] = required.to_be_bytes();
    [65, 80, 1, 0, a, b, c, d]
}
pub fn negotiate(h: &[u8], local: u16) -> Result<u16> {
    ensure!(
        h.len() == 8 && &h[..4] == b"AP\x01\0",
        "invalid version or header"
    );
    let both = u16::from_be_bytes([h[4], h[5]]) & local & ALL;
    let need = u16::from_be_bytes([h[6], h[7]]);
    ensure!(both != 0 && both & need == need, "missing capability");
    Ok(both)
}
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
pub fn target(a: SocketAddr) -> Vec<u8> {
    let mut v = match a.ip() {
        IpAddr::V4(ip) => {
            let mut v = vec![4];
            v.extend(ip.octets());
            v
        }
        IpAddr::V6(ip) => {
            let mut v = vec![6];
            v.extend(ip.octets());
            v
        }
    };
    v.extend(a.port().to_be_bytes());
    v
}
pub fn address(b: &[u8]) -> Result<SocketAddr> {
    let ip = match b {
        [4, a, b, c, d, _, _] => IpAddr::from([*a, *b, *c, *d]),
        [6, rest @ .., _, _] if rest.len() == 16 => {
            IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(rest)?))
        }
        _ => anyhow::bail!("bad address"),
    };
    let port = u16::from_be_bytes(b[b.len() - 2..].try_into()?);
    ensure!(port != 0, "zero port");
    Ok(SocketAddr::new(ip, port))
}
pub fn packet(b: &[u8]) -> Result<(IpAddr, IpAddr)> {
    ensure!((20..=MTU).contains(&b.len()), "invalid IP size");
    let len = |i: usize| u16::from_be_bytes([b[i], b[i + 1]]) as usize;
    match b[0] >> 4 {
        4 if (5..=15).contains(&(b[0] & 15))
            && (b[0] & 15) as usize * 4 <= b.len()
            && len(2) == b.len() =>
        {
            let v = |i| IpAddr::from(<[u8; 4]>::try_from(&b[i..i + 4]).unwrap());
            Ok((v(12), v(16)))
        }
        6 if b.len() >= 40 && 40 + len(4) == b.len() => {
            let v = |i| IpAddr::from(<[u8; 16]>::try_from(&b[i..i + 16]).unwrap());
            Ok((v(8), v(24)))
        }
        _ => anyhow::bail!("invalid IP header"),
    }
}
