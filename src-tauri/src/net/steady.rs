//! QUIC's congestion control, with a floor. Every lost packet makes QUIC send less, down to two
//! packets a round trip. That empties a link that someone's files fill, but a voice always sends
//! the same small amount: when a stream filled the link, it only came late and with gaps.

use iroh::endpoint::{Controller, ControllerFactory, ControllerMetrics, RttEstimator};
use noq_proto::congestion::CubicConfig;
use std::{any::Any, sync::Arc, time::{Duration, Instant}};

/// What may always be on its way: voice or a computer's sound for a good quarter of a second.
const FLOOR: u64 = 16 * 1024;

pub(crate) struct Steady;

impl ControllerFactory for Steady {
    fn build(self: Arc<Self>, now: Instant, mtu: u16) -> Box<dyn Controller> {
        Box::new(Floored(Arc::new(CubicConfig::default()).build(now, mtu)))
    }
}

#[derive(Debug)]
struct Floored(Box<dyn Controller>);

impl Controller for Floored {
    fn on_sent(&mut self, now: Instant, bytes: u64, largest_pn: u64) {
        self.0.on_sent(now, bytes, largest_pn);
    }
    fn on_packet_sent(&mut self, now: Instant, bytes: u16, pn: u64) {
        self.0.on_packet_sent(now, bytes, pn);
    }
    fn on_cwnd_limited(&mut self) {
        self.0.on_cwnd_limited();
    }
    fn on_ack(&mut self, now: Instant, sent: Instant, bytes: u64, pn: u64, app_limited: bool, rtt: &RttEstimator) {
        self.0.on_ack(now, sent, bytes, pn, app_limited, rtt);
    }
    fn on_end_acks(&mut self, now: Instant, in_flight: u64, app_limited: bool, largest_acked: Option<u64>) {
        self.0.on_end_acks(now, in_flight, app_limited, largest_acked);
    }
    fn on_congestion_event(&mut self, now: Instant, sent: Instant, persistent: bool, ecn: bool, lost_bytes: u64, largest_lost_pn: u64) {
        self.0.on_congestion_event(now, sent, persistent, ecn, lost_bytes, largest_lost_pn);
    }
    fn on_packet_lost(&mut self, lost_bytes: u16, pn: u64, now: Instant) {
        self.0.on_packet_lost(lost_bytes, pn, now);
    }
    fn on_spurious_congestion_event(&mut self) {
        self.0.on_spurious_congestion_event();
    }
    fn on_mtu_update(&mut self, mtu: u16) {
        self.0.on_mtu_update(mtu);
    }
    fn on_ack_frequency_update(&mut self, threshold: u64, max_ack_delay: Duration) {
        self.0.on_ack_frequency_update(threshold, max_ack_delay);
    }
    fn window(&self) -> u64 {
        self.0.window().max(FLOOR)
    }
    /// The pacing goes by this window too.
    fn metrics(&self) -> ControllerMetrics {
        let mut metrics = self.0.metrics();
        metrics.congestion_window = self.window();
        metrics
    }
    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(Self(self.0.clone_box()))
    }
    fn initial_window(&self) -> u64 {
        self.0.initial_window().max(FLOOR)
    }
    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}
