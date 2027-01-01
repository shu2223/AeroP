use crate::Link;
use anyhow::{Result, anyhow, ensure};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

/// Pool of independently authenticated paths to the same service.
/// Only new flows are scheduled. Existing reliable streams are never replayed.
pub struct Paths {
    links: Vec<Arc<Link>>,
    cursor: AtomicUsize,
}
impl Paths {
    pub fn new(links: Vec<Arc<Link>>) -> Result<Self> {
        ensure!((1..=8).contains(&links.len()), "expected 1..8 paths");
        Ok(Self {
            links,
            cursor: AtomicUsize::new(0),
        })
    }
    pub fn select(&self, required: u16) -> Result<Arc<Link>> {
        let start = self.cursor.fetch_add(1, Ordering::Relaxed) % self.links.len();
        self.links
            .iter()
            .cycle()
            .skip(start)
            .take(self.links.len())
            .filter(|l| l.conn.close_reason().is_none() && l.caps & required == required)
            .min_by_key(|l| {
                let s = l.stats();
                let loss = s.lost_packets.saturating_mul(1_000_000) / s.packets.max(1);
                let delay = s.queued_bytes as u64 * s.rtt_us / s.cwnd.max(1);
                // Millisecond buckets prevent path flapping on sub-millisecond jitter.
                (s.rtt_us + delay + loss / 10) / 1000
            })
            .cloned()
            .ok_or_else(|| anyhow!("no compatible live path"))
    }
}
