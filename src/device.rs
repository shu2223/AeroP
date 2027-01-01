use anyhow::{Result, ensure};
use serde::Deserialize;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub name: String,
    pub local4: Ipv4Addr,
    pub local6: Ipv6Addr,
    pub peer4: Ipv4Addr,
    pub peer6: Ipv6Addr,
    pub wintun: Option<String>,
}
impl Device {
    pub fn covers(&self, addr: IpAddr) -> bool {
        match addr {
            IpAddr::V4(v) => v.octets()[..3] == self.local4.octets()[..3],
            IpAddr::V6(v) => v.octets()[..8] == self.local6.octets()[..8],
        }
    }
    pub fn peers(&self) -> [IpAddr; 2] {
        [self.peer4.into(), self.peer6.into()]
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.local4 != self.peer4
                && self.local6 != self.peer6
                && self.local4.octets()[..3] == self.peer4.octets()[..3]
                && self.local6.octets()[..8] == self.peer6.octets()[..8],
            "invalid tunnel subnet"
        );
        ensure!(
            !self.name.is_empty()
                && self.name.len() <= 15
                && self
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "invalid interface name"
        );
        #[cfg(windows)]
        ensure!(
            self.wintun
                .as_ref()
                .is_some_and(|dll| std::path::Path::new(dll).is_absolute()
                    && std::path::Path::new(dll).is_file()),
            "absolute Wintun DLL path required"
        );
        Ok(())
    }
    pub fn open(&self) -> Result<tun_rs::AsyncDevice> {
        self.validate()?;
        #[cfg(target_os = "linux")]
        ensure!(
            !std::path::Path::new("/sys/class/net")
                .join(&self.name)
                .exists(),
            "interface exists"
        );
        let builder = tun_rs::DeviceBuilder::new()
            .name(&self.name)
            .mtu(1280)
            .ipv4(self.local4, 24, None)
            .ipv6(self.local6, 64);
        #[cfg(windows)]
        let builder = {
            let dll = self
                .wintun
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("absolute Wintun path required"))?;
            ensure!(
                std::path::Path::new(dll).is_absolute(),
                "invalid Wintun path"
            );
            builder.wintun_file(dll.to_owned())
        };
        Ok(builder.build_async()?)
    }
}
pub(crate) fn bounded(p: impl AsRef<std::path::Path>, max: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    let file = std::fs::File::open(p)?;
    ensure!(file.metadata()?.is_file(), "expected regular file");
    file.take(max + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= max, "input too large");
    Ok(data)
}
pub fn read<T: serde::de::DeserializeOwned>(p: impl AsRef<std::path::Path>) -> Result<T> {
    let v = String::from_utf8(bounded(p, 65535)?).map_err(|_| anyhow::anyhow!("invalid UTF-8"))?;
    toml::from_str(&v).map_err(|e| anyhow::anyhow!("invalid TOML at {:?}", e.span()))
}
pub fn key(p: impl AsRef<std::path::Path>) -> Result<[u8; 32]> {
    bounded(p, 32)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("expected 32-byte file"))
}

/// An interchangeable full-duplex packet transport. Cancelling receive must leave it usable.
#[allow(async_fn_in_trait)]
pub trait IpChannel {
    async fn send_packet(&mut self, data: &[u8]) -> Result<()>;
    async fn recv_packet(&mut self) -> Result<bytes::Bytes>;
    async fn pump(&mut self, dev: &tun_rs::AsyncDevice, peer: [IpAddr; 2]) -> Result<()> {
        use crate::wire::{MTU, packet};
        let mut buf = [0u8; MTU + 1];
        loop {
            tokio::select! {
                n=dev.recv(&mut buf)=>{
                    let n=n?;
                    if packet(&buf[..n]).is_ok(){self.send_packet(&buf[..n]).await?;}
                },
                incoming=self.recv_packet()=>{
                    let data=incoming?;
                    if peer.contains(&packet(&data)?.0){dev.send(&data).await?;}
                }
            }
        }
    }
}
