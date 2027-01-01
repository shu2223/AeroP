//! Use the same units for the initial TCP window, GSO batches and CAKE.
//! This module also runs in the portable integration tests.
pub const BASE_MTU: u16 = 1280;
pub const OVERHEAD: u32 = 72;
const MAX_MTU: u16 = 1444;

/// A QUIC probe measures UDP payload. Add back IPv4 + UDP, then reserve
/// IPv4, ESP header, explicit IV, aligned trailer, and the unchanged tag.
/// An unconfirmed path retains the existing 1280-byte contract.
pub fn offer(udp_payload: u16) -> u16 {
    let candidate = udp_payload.saturating_sub(56 - 28) & !3;
    candidate.clamp(BASE_MTU, MAX_MTU)
}

pub fn common(local: u16, remote: u16) -> Option<u16> {
    [local, remote]
        .into_iter()
        .all(|n| (BASE_MTU..=MAX_MTU).contains(&n) && n.is_multiple_of(4))
        .then_some(local.min(remote))
}

pub struct Budget {
    kbit: u32,
    mtu: u32,
}

impl Budget {
    pub fn new(mbps: u32, mtu: u16) -> Self {
        Self {
            kbit: mbps * 970,
            mtu: u32::from(mtu),
        }
    }

    pub fn kbit(&self) -> u32 {
        self.kbit
    }

    fn packet_bytes(&self) -> u32 {
        self.mtu + OVERHEAD
    }

    pub fn initial_window(&self) -> Option<u32> {
        let packets = (self.kbit / (8 * self.packet_bytes())).min(32);
        (packets > 10).then_some(packets)
    }

    /// Bound a single aggregate to half a millisecond of the shaped link.
    /// Never ask the kernel to extend its usual 64 KiB aggregation limit.
    pub fn batch_bytes(&self) -> Option<u32> {
        let segments = self.kbit / (16 * self.packet_bytes());
        let bytes = (segments * self.mtu).max(4096);
        (bytes < 65536).then_some(bytes)
    }

    /// Ideal IPv4/TCP payload before options, retransmissions and competing traffic.
    pub fn payload_ceiling_kbit(&self) -> u32 {
        (u64::from(self.kbit) * u64::from(self.mtu - 40) / u64::from(self.packet_bytes())) as u32
    }
}
