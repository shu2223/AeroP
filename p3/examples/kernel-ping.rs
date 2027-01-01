#![forbid(unsafe_code)]
//! Exercise a remote P3 tunnel's IP stack from an unprivileged client.
use aerop3::{Config, with_channel};
use anyhow::{Result, ensure};
use std::time::Duration;

fn checksum(data: &[u8], initial: u32) -> u16 {
    let mut sum = initial;
    for pair in data.chunks(2) {
        sum += u16::from_be_bytes([pair[0], pair.get(1).copied().unwrap_or(0)]) as u32;
    }
    while sum > 0xffff {
        sum = (sum >> 16) + (sum & 0xffff);
    }
    !(sum as u16)
}

fn icmp_check(ip: &[u8], h: usize) -> u16 {
    let seed = if h == 40 {
        (!checksum(&ip[8..40], 58 + (ip.len() - 40) as u32)) as u32
    } else {
        0
    };
    checksum(&ip[h..], seed)
}

fn request(c: &Config, id: u16, n: usize, v6: bool) -> Vec<u8> {
    let mut packet = vec![0u8; n];
    let h = if v6 { 40 } else { 20 };
    if v6 {
        packet[0] = 0x60;
        packet[4..6].copy_from_slice(&((n - 40) as u16).to_be_bytes());
        packet[6..8].copy_from_slice(&[58, 64]);
        packet[8..24].copy_from_slice(&c.local6.octets());
        packet[24..40].copy_from_slice(&c.peer6.octets());
        packet[h] = 128;
    } else {
        packet[0] = 0x45;
        packet[2..4].copy_from_slice(&(n as u16).to_be_bytes());
        packet[6] = 0x40;
        packet[8..10].copy_from_slice(&[64, 1]);
        packet[12..16].copy_from_slice(&c.local4.octets());
        packet[16..20].copy_from_slice(&c.peer4.octets());
        let check = checksum(&packet[..h], 0);
        packet[10..12].copy_from_slice(&check.to_be_bytes());
        packet[h] = 8;
    }
    packet[h + 4..h + 6].copy_from_slice(&[0x41, 0x50]);
    packet[h + 6..h + 8].copy_from_slice(&id.to_be_bytes());
    for (i, b) in packet[h + 8..].iter_mut().enumerate() {
        *b = (i as u8).wrapping_add(id as u8);
    }
    let check = icmp_check(&packet, h);
    packet[h + 2..h + 4].copy_from_slice(&check.to_be_bytes());
    packet
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("usage: kernel-ping client/p3.toml"))?;
    let c = Config::read(path.as_ref())?;
    ensure!(!c.server && !c.kernel, "use an SDK client configuration");
    tokio::time::timeout(
        Duration::from_secs(60),
        with_channel(&c, async |ch| {
            let mut buf = [0; 9100];
            for id in 0..64 {
                let v6 = id % 2 == 1;
                let h = if v6 { 40 } else { 20 };
                let n = [84, 129, 1280, ch.mtu() as usize][id as usize / 2 % 4];
                let packet = request(&c, id, n, v6);
                ch.send(&packet).await?;
                let reply = ch.recv(&mut buf).await?;
                ensure!(
                    reply.len() == n && reply[0] >> 4 == if v6 { 6 } else { 4 },
                    "size or version"
                );
                if v6 {
                    ensure!(reply[6] == 58 && reply[40] == 129, "ICMPv6 reply");
                } else {
                    ensure!(
                        reply[0] == 0x45
                            && reply[9] == 1
                            && reply[20] == 0
                            && checksum(&reply[..20], 0) == 0,
                        "ICMPv4 reply"
                    );
                }
                ensure!(
                    reply[h + 1] == 0
                        && icmp_check(reply, h) == 0
                        && reply[h + 4..] == packet[h + 4..],
                    "ICMP integrity"
                );
            }
            println!(
                "{:?} mtu={} IPv4 32/32 IPv6 32/32 verified",
                c.cipher,
                ch.mtu()
            );
            Ok(())
        }),
    )
    .await?
}

#[test]
fn odd_length_and_mtu() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test");
    aerop3::init(
        &path,
        "127.0.0.1:22001".parse()?,
        "127.0.0.1:22002".parse()?,
        aerop3::Cipher::Aes,
    )?;
    let c = Config::read(&path.join("client/p3.toml"))?;
    for (v6, h) in [(false, 20), (true, 40)] {
        for size in [84, 129, 1280, 1400] {
            let mut pkt = request(&c, 17, size, v6);
            assert_eq!(icmp_check(&pkt, h), 0);
            pkt[size - 1] ^= 1;
            assert_ne!(icmp_check(&pkt, h), 0);
        }
    }
    Ok(())
}
