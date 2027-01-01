//! Delegate loss recovery and bandwidth probing to Quinn. A delay ceiling
//! is applied only to long paths with a measured standing queue.
use quinn::congestion::{BbrConfig, Controller, ControllerFactory, CubicConfig};
use quinn_proto::RttEstimator;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[derive(Debug)]
pub(crate) struct Factory;
impl ControllerFactory for Factory {
    fn build(self: Arc<Self>, now: Instant, mtu: u16) -> Box<dyn Controller> {
        Box::new(Adaptive {
            controller: Arc::new(CubicConfig::default()).build(now, mtu),
            candidate: Some(Arc::new(BbrConfig::default()).build(now, mtu)),
            delay: Delay::new(now),
        })
    }
}
#[derive(Clone)]
struct Delay {
    epoch: Instant,
    delivered: u64,
    ceiling: u64,
    active: bool,
    previous_flight: u64,
    queued_last: bool,
}
impl Delay {
    fn new(now: Instant) -> Self {
        Self {
            epoch: now,
            delivered: 0,
            ceiling: u64::MAX,
            active: false,
            previous_flight: 0,
            queued_last: false,
        }
    }
    fn observe(&mut self, now: Instant, bytes: u64, min: Duration, smooth: Duration) {
        self.delivered += bytes;
        if min < Duration::from_millis(8) {
            self.delivered = 0;
            self.epoch = now;
            self.ceiling = u64::MAX;
            self.active = false;
            self.previous_flight = 0;
            self.queued_last = false;
            return;
        }
        let elapsed = now.saturating_duration_since(self.epoch);
        if elapsed < min.max(Duration::from_millis(40)) {
            return;
        }
        let queued = smooth.saturating_sub(min);
        let rate = self.delivered as f64 / elapsed.as_secs_f64();
        // ACK batches may straddle an observation boundary. Keep just one
        // previous estimate to avoid collapsing the window on a short sample.
        let flight = (rate * (min.as_secs_f64() + 0.001)) as u64;
        let recent = if elapsed <= min.max(Duration::from_millis(40)) * 2 {
            flight.max(self.previous_flight)
        } else {
            flight
        };
        self.previous_flight = flight;
        let floor = 24000;
        // A startup ACK burst is not a standing queue. Require consecutive
        // busy epochs and discard stale history after an idle period.
        let busy = queued > Duration::from_micros(3500)
            && self.delivered > floor
            && elapsed <= min.max(Duration::from_millis(40)) * 2;
        if busy && self.queued_last {
            // A delivery-rate estimate rather than the amount already in the bottleneck.
            self.ceiling = recent.clamp(floor, 64 << 20);
            self.active = true;
        } else if self.active {
            if self.delivered < floor && elapsed > min * 3 {
                self.ceiling = u64::MAX;
                self.active = false;
            } else if queued < Duration::from_millis(3) {
                let divisor = if queued < Duration::from_millis(1) {
                    12
                } else {
                    32
                };
                self.ceiling = (self.ceiling + self.ceiling / divisor + 1200).min(64 << 20);
            }
        }
        self.queued_last = busy;
        self.delivered = 0;
        self.epoch = now;
    }
}
struct Adaptive {
    controller: Box<dyn Controller>,
    candidate: Option<Box<dyn Controller>>,
    delay: Delay,
}
impl Controller for Adaptive {
    fn on_sent(&mut self, now: Instant, n: u64, pn: u64) {
        self.controller.on_sent(now, n, pn);
        if let Some(b) = &mut self.candidate {
            b.on_sent(now, n, pn)
        }
    }
    fn on_ack(&mut self, now: Instant, sent: Instant, n: u64, limited: bool, rtt: &RttEstimator) {
        if let Some(b) = self.candidate.take()
            && rtt.min() >= Duration::from_millis(75)
        {
            self.controller = b;
        }
        self.controller.on_ack(now, sent, n, limited, rtt);
        self.delay.observe(now, n, rtt.min(), rtt.get());
    }
    fn on_end_acks(&mut self, now: Instant, flight: u64, limited: bool, pn: Option<u64>) {
        self.controller.on_end_acks(now, flight, limited, pn)
    }
    fn on_congestion_event(&mut self, now: Instant, sent: Instant, persistent: bool, bytes: u64) {
        self.controller
            .on_congestion_event(now, sent, persistent, bytes);
        if let Some(b) = &mut self.candidate {
            b.on_congestion_event(now, sent, persistent, bytes)
        }
    }
    fn on_mtu_update(&mut self, mtu: u16) {
        self.controller.on_mtu_update(mtu);
        if let Some(b) = &mut self.candidate {
            b.on_mtu_update(mtu)
        }
    }
    fn window(&self) -> u64 {
        self.controller.window().min(self.delay.ceiling)
    }
    fn initial_window(&self) -> u64 {
        self.controller.initial_window()
    }
    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(Self {
            controller: self.controller.clone_box(),
            candidate: self.candidate.as_ref().map(|b| b.clone_box()),
            delay: self.delay.clone(),
        })
    }
    fn into_any(self: Box<Self>) -> Box<dyn std::any::Any> {
        self
    }
}
