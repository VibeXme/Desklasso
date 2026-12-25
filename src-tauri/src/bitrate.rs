use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub const MIN_VIDEO_BITRATE_BPS: u32 = 1_000_000;
pub const MAX_VIDEO_BITRATE_BPS: u32 = 200_000_000;
pub const DEFAULT_INITIAL_BITRATE_BPS: u32 = 20_000_000; // 20 Mbps

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FramePacing {
    #[default]
    Balanced,
    Motion,
    Detail,
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
#[derive(Default)]
pub struct CaptureCadence {
    tier: usize,
    pending: Option<(usize, Instant)>,
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
#[derive(Default)]
pub struct CaptureResolution {
    limited: bool,
    pending: Option<Instant>,
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
impl CaptureResolution {
    /// The capture resolution is fixed by the host's configured stream size.
    ///
    /// Bitrate pressure is absorbed by rate control, frame pacing and QP — it
    /// never shrinks the encoded frame. Downscaling on a thin uplink used to
    /// cost a full capture/encoder rebuild (plus an IDR) and left the client on
    /// a permanently softer image; keeping the host resolution means the client
    /// gets the sharpest picture the link can carry at any moment.
    pub fn ceiling(
        &mut self,
        _now: Instant,
        _bitrate: u32,
        _fps: u16,
        width: u32,
        height: u32,
        _mode: FramePacing,
    ) -> (u32, u32) {
        self.limited = false;
        self.pending = None;
        (width, height)
    }
}

#[cfg(test)]
#[test]
fn capture_resolution_keeps_the_host_size_under_any_bitrate() {
    let mut adaptive = CaptureResolution::default();
    let now = Instant::now();
    let mut size = |secs, bps| {
        adaptive.ceiling(
            now + Duration::from_secs(secs),
            bps,
            60,
            1920,
            1080,
            FramePacing::Balanced,
        )
    };
    // Even a two-second squeeze at 3 Mbps leaves the host resolution alone.
    assert_eq!(size(0, 3_000_000), (1920, 1080));
    assert_eq!(size(2, 3_000_000), (1920, 1080));
    assert_eq!(size(11, 8_000_000), (1920, 1080));
    // 4K stays 4K regardless of pacing mode.
    let (w, h) = adaptive.ceiling(now, 1_000_000, 60, 3840, 2160, FramePacing::Motion);
    assert_eq!((w, h), (3840, 2160));
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
impl CaptureCadence {
    pub fn fps(&mut self, now: Instant, bitrate: u32, target: u16, mode: FramePacing) -> u16 {
        let thresholds = match mode {
            FramePacing::Motion => [1_200_000, 1_800_000, 2_800_000],
            FramePacing::Balanced => [1_250_000, 1_750_000, 3_000_000],
            FramePacing::Detail => [2_000_000, 4_000_000, 7_000_000],
        };
        let wanted = thresholds
            .iter()
            .rev()
            .enumerate()
            .take_while(|&(index, &threshold)| {
                let threshold = if self.tier > index {
                    threshold * 115 / 100
                } else {
                    threshold
                };
                bitrate <= threshold
            })
            .count();

        // When target > 60 (e.g. 120Hz Moto G64 / 144Hz monitor), keep uncapped target
        // on clean paths and floor at 60 FPS so it never dips to 45/30 FPS.
        // Balanced holds frame rate like Motion: quality drops before FPS does.
        let caps = if matches!(mode, FramePacing::Motion | FramePacing::Balanced) {
            [target, target, target, 30]
        } else if target > 60 {
            [target, (target * 3 / 4).max(60), 60, 60]
        } else {
            [target, 45, 30, 20]
        };

        if wanted == self.tier {
            self.pending = None;
        } else {
            let (previous, since) = *self.pending.get_or_insert((wanted, now));
            if wanted != previous {
                self.pending = Some((wanted, now));
            } else {
                let hold = if wanted > self.tier { 600 } else { 2_500 };
                if now.saturating_duration_since(since) >= Duration::from_millis(hold) {
                    self.tier = wanted;
                    self.pending = None;
                }
            }
        }
        target.min(caps[self.tier])
    }
}

#[cfg(test)]
#[test]
fn capture_cadence_waits_for_sustained_changes_and_recovery_headroom() {
    let mut cadence = CaptureCadence::default();
    let start = Instant::now();
    let mut fps = |ms, bitrate| {
        cadence.fps(
            start + Duration::from_millis(ms),
            bitrate,
            60,
            FramePacing::Detail,
        )
    };
    assert_eq!(fps(0, 5_000_000), 60);
    assert_eq!(fps(400, 9_000_000), 60);
    assert_eq!(fps(1_500, 9_000_000), 60);
    assert_eq!(fps(2_000, 5_000_000), 60);
    assert_eq!(fps(2_599, 5_000_000), 60);
    assert_eq!(fps(2_600, 5_000_000), 45);
    assert_eq!(fps(3_000, 7_500_000), 45);
    assert_eq!(fps(4_000, 9_000_000), 45);
    assert_eq!(fps(6_499, 9_000_000), 45);
    assert_eq!(fps(6_500, 9_000_000), 60);
}

#[cfg(test)]
#[test]
fn balanced_pacing_holds_frame_rate_until_the_floor() {
    let mut cadence = CaptureCadence::default();
    let start = Instant::now();
    let mut fps = |ms, bitrate| {
        cadence.fps(start + Duration::from_millis(ms), bitrate, 60, FramePacing::Balanced)
    };
    assert_eq!(fps(0, 2_500_000), 60);
    assert_eq!(fps(3_000, 2_500_000), 60);
    assert_eq!(fps(3_100, 1_000_000), 60);
    assert_eq!(fps(6_000, 1_000_000), 30);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CongestionState {
    Stable,
    RampingUp,
    MildCongestion,
    SevereCongestion,
    Cooldown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BitrateDecision {
    pub target_bitrate_bps: u32,
    pub state: CongestionState,
    pub rtt_ms: f64,
    pub min_rtt_ms: f64,
    pub loss_pct: f64,
    pub reason: String,
    /// The controller's own verdict that this target is worth an encoder round
    /// trip. `RateLatch` narrows it further before the value reaches NVENC, so
    /// a caller that has a latch only needs this as a hint.
    pub encoder_reconfigure_recommended: bool,
}

/// Minimum spacing between two encoder rate changes.
///
/// `nvEncReconfigureEncoder` is accepted on any frame, but every call rebuilds
/// the rate-control state and re-seeds the VBV, so a controller that nudges the
/// target on each 100 ms tick keeps the encoder in a permanent transient. About
/// seven changes per second is still instantaneous to a viewer.
pub const RATE_LATCH_MIN_INTERVAL: Duration = Duration::from_millis(150);

/// A drop this large is urgent: the pacer has already reduced the wire rate, so
/// the encoder must follow at once or the queue in front of the network grows.
/// It bypasses the minimum interval.
pub const RATE_LATCH_URGENT_DROP_PERCENT: u32 = 10;

/// A smaller drop still waits for the interval, but is never ignored.
pub const RATE_LATCH_DROP_PERCENT: u32 = 2;

/// A rise is invisible to a viewer below this, so it is not worth a round trip
/// on its own. Recovery from a cut moves far more than this per tick.
pub const RATE_LATCH_RISE_PERCENT: u32 = 5;

/// A change still pending after this long is applied regardless of the rules
/// above, so a deferred rise can never be lost.
pub const RATE_LATCH_CATCH_UP: Duration = Duration::from_secs(1);

/// Decides when a congestion-control target is worth pushing into the encoder.
///
/// The asymmetry is deliberate: delaying a decrease grows the transport queue,
/// while delaying an increase costs nothing. Cut detection therefore stays
/// instantaneous and every other change is coalesced.
#[derive(Debug, Clone)]
pub struct RateLatch {
    applied_bps: u32,
    applied_at: Option<Instant>,
}

impl Default for RateLatch {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLatch {
    pub fn new() -> Self {
        Self {
            applied_bps: 0,
            applied_at: None,
        }
    }

    pub fn applied_bps(&self) -> u32 {
        self.applied_bps
    }

    /// Records that the encoder accepted `bps`. Call only after the encoder
    /// confirms; a rejected change must be retried.
    pub fn note_applied(&mut self, bps: u32, now: Instant) {
        self.applied_bps = bps;
        self.applied_at = Some(now);
    }

    /// True when `target_bps` should be handed to the encoder now.
    pub fn should_apply(&self, target_bps: u32, recommended: bool, now: Instant) -> bool {
        if target_bps == 0 {
            return false;
        }
        let Some(applied_at) = self.applied_at else {
            return true;
        };
        if target_bps == self.applied_bps {
            return false;
        }
        let base = u64::from(self.applied_bps.max(1));
        let change_percent =
            ((u64::from(target_bps).abs_diff(u64::from(self.applied_bps)) * 100) / base) as u32;
        let dropping = target_bps < self.applied_bps;
        let waited = now.saturating_duration_since(applied_at);
        if dropping {
            if change_percent >= RATE_LATCH_URGENT_DROP_PERCENT {
                return true;
            }
            if change_percent >= RATE_LATCH_DROP_PERCENT {
                return waited >= RATE_LATCH_MIN_INTERVAL;
            }
        } else if recommended
            && change_percent >= RATE_LATCH_RISE_PERCENT
            && waited >= RATE_LATCH_MIN_INTERVAL
        {
            return true;
        }
        waited >= RATE_LATCH_CATCH_UP && change_percent >= 1
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PathTelemetrySample {
    pub rtt: Duration,
    pub min_rtt: Duration,
    pub sent_packets: u64,
    pub lost_packets: u64,
    pub congestion_events: u64,
    pub peer_frames_dropped: u64,
    pub video_queue_delay: Duration,
}

pub struct BitrateController {
    min_bps: u32,
    max_bps: u32,
    current_bps: u32,
    last_notified_bps: u32,
    baseline_rtt_ms: Option<f64>,
    delay_samples: u8,
    prev_sent_packets: u64,
    prev_lost_packets: u64,
    prev_congestion_events: u64,
    prev_peer_frames_dropped: u64,
    cooldown_until: Option<Instant>,
    last_update: Instant,
    /// Fast-attack / slow-decay loss estimate. A single lost packet in one
    /// 200 ms window must not move the media bitrate; a path that keeps losing
    /// packets must.
    loss_ewma: f64,
    loss_ewma_primed: bool,
    /// Consecutive feedback samples that asked for a mild backoff. One blip is
    /// ignored so quality does not sawtooth around isolated events.
    mild_samples: u8,
}

impl BitrateController {
    pub fn new(initial_bps: u32, max_bps: u32) -> Self {
        let clamped_max = max_bps.clamp(MIN_VIDEO_BITRATE_BPS, MAX_VIDEO_BITRATE_BPS);
        let clamped_init = initial_bps.clamp(MIN_VIDEO_BITRATE_BPS, clamped_max);
        let now = Instant::now();
        Self {
            min_bps: MIN_VIDEO_BITRATE_BPS,
            max_bps: clamped_max,
            current_bps: clamped_init,
            last_notified_bps: clamped_init,
            baseline_rtt_ms: None,
            delay_samples: 0,
            prev_sent_packets: 0,
            prev_lost_packets: 0,
            prev_congestion_events: 0,
            prev_peer_frames_dropped: 0,
            cooldown_until: None,
            last_update: now,
            loss_ewma: 0.0,
            loss_ewma_primed: false,
            mild_samples: 0,
        }
    }

    pub fn current_bitrate_bps(&self) -> u32 {
        self.current_bps
    }

    pub fn set_max_bitrate_bps(&mut self, max_bps: u32) {
        self.max_bps = max_bps.clamp(self.min_bps, MAX_VIDEO_BITRATE_BPS);
        self.current_bps = self.current_bps.min(self.max_bps);
    }

    pub fn update_at(&mut self, sample: PathTelemetrySample, now: Instant) -> BitrateDecision {
        let rtt_ms = sample.rtt.as_secs_f64() * 1000.0;
        let reported_min_ms = sample.min_rtt.as_secs_f64() * 1000.0;

        let baseline = match self.baseline_rtt_ms {
            Some(prev) => {
                let candidate = if reported_min_ms > 0.0 {
                    reported_min_ms.min(rtt_ms)
                } else {
                    rtt_ms
                };
                if candidate > 0.0 {
                    prev.min(candidate) * 0.98 + candidate * 0.02
                } else {
                    prev
                }
            }
            None if rtt_ms > 0.0 => {
                if reported_min_ms > 0.0 {
                    reported_min_ms
                } else {
                    rtt_ms
                }
            }
            None => 0.0,
        };
        if baseline > 0.0 {
            self.baseline_rtt_ms = Some(baseline);
        }

        let network_queue_ms = if baseline > 0.0 && rtt_ms > baseline {
            rtt_ms - baseline
        } else {
            0.0
        };
        let video_queue_ms = sample.video_queue_delay.as_secs_f64() * 1000.0;
        let queuing_delay_ms = network_queue_ms.max(video_queue_ms);
        let delay_budget_ms = 8.0 + (baseline * 0.35).min(12.0);
        if network_queue_ms > delay_budget_ms {
            self.delay_samples = self.delay_samples.saturating_add(1);
        } else {
            self.delay_samples = 0;
        }

        let delta_sent = sample.sent_packets.saturating_sub(self.prev_sent_packets);
        let delta_lost = sample.lost_packets.saturating_sub(self.prev_lost_packets);
        let delta_cong = sample
            .congestion_events
            .saturating_sub(self.prev_congestion_events);
        let delta_drops = sample
            .peer_frames_dropped
            .saturating_sub(self.prev_peer_frames_dropped);

        self.prev_sent_packets = sample.sent_packets;
        self.prev_lost_packets = sample.lost_packets;
        self.prev_congestion_events = sample.congestion_events;
        self.prev_peer_frames_dropped = sample.peer_frames_dropped;

        let loss_pct = if delta_sent >= 10 {
            (delta_lost as f64 / delta_sent as f64) * 100.0
        } else {
            0.0
        };

        let in_cooldown = self.cooldown_until.is_some_and(|until| now < until);
        let elapsed_secs = now
            .saturating_duration_since(self.last_update)
            .as_secs_f64()
            .clamp(0.05, 2.0);
        self.last_update = now;

        // Fast attack, slow release: congestion is believed immediately, a
        // recovered path is only credited gradually.
        self.loss_ewma = if self.loss_ewma_primed {
            if loss_pct > self.loss_ewma {
                self.loss_ewma + (loss_pct - self.loss_ewma) * 0.5
            } else {
                self.loss_ewma + (loss_pct - self.loss_ewma) * 0.2
            }
        } else {
            self.loss_ewma_primed = true;
            loss_pct
        };

        let severe_signal = self.loss_ewma > 3.0
            || loss_pct > 8.0
            || queuing_delay_ms > 90.0
            || (self.delay_samples >= 2 && network_queue_ms > delay_budget_ms + 10.0)
            || delta_drops >= 3;
        // Mild signals use the instantaneous sample, not the smoothed one:
        // otherwise a single blip keeps asking for a cut for several windows
        // while the estimate decays, which is exactly the quality sawtooth.
        let mild_signal = loss_pct >= 2.0
            || self.delay_samples >= 3
            || video_queue_ms > 35.0
            // A burst of QUIC congestion events already cost the transport
            // throughput; only slow the media rate when loss confirms it.
            || (delta_cong > 0 && self.loss_ewma >= 1.0)
            || delta_drops >= 2;
        self.mild_samples = if mild_signal && !severe_signal {
            self.mild_samples.saturating_add(1)
        } else {
            0
        };

        let (next_bps, state, reason) = if severe_signal {
            let reduced = ((self.current_bps as f64) * 0.75) as u32;
            self.cooldown_until = Some(now + Duration::from_millis(600));
            (
                reduced,
                CongestionState::SevereCongestion,
                format!(
                    "severe backoff: loss={loss_pct:.2}%, qdelay={queuing_delay_ms:.1}ms, drops={delta_drops}"
                ),
            )
        } else if self.mild_samples >= 2 {
            // Two consecutive windows of real trouble: trim 5% and require two
            // more windows before trimming again, so quality settles instead
            // of oscillating between full and reduced bitrate.
            let reduced = ((self.current_bps as f64) * 0.95) as u32;
            self.mild_samples = 0;
            self.cooldown_until = Some(now + Duration::from_millis(400));
            (
                reduced,
                CongestionState::MildCongestion,
                format!(
                    "mild backoff: loss={loss_pct:.2}% (avg {:.2}%), qdelay={queuing_delay_ms:.1}ms, cong={delta_cong}",
                    self.loss_ewma
                ),
            )
        } else if in_cooldown {
            (
                self.current_bps,
                CongestionState::Cooldown,
                "holding bitrate during post-congestion drain".to_string(),
            )
        } else if loss_pct < 0.5
            && self.mild_samples == 0
            && network_queue_ms <= delay_budget_ms
            && video_queue_ms < 12.0
        {
            let ramp_per_sec = if self.current_bps < 5_000_000 {
                f64::from(self.current_bps) * 0.35
            } else if self.current_bps < 15_000_000 {
                6_000_000.0
            } else {
                4_500_000.0
            };
            let step = (ramp_per_sec * elapsed_secs) as u32;
            let increased = self.current_bps.saturating_add(step);
            let state = if self.current_bps >= self.max_bps {
                CongestionState::Stable
            } else {
                CongestionState::RampingUp
            };
            (
                increased,
                state,
                format!("clean path ramp: rtt={rtt_ms:.1}ms, loss={loss_pct:.2}%"),
            )
        } else {
            (
                self.current_bps,
                CongestionState::Stable,
                format!("steady state: rtt={rtt_ms:.1}ms, loss={loss_pct:.2}%"),
            )
        };

        self.current_bps = next_bps.clamp(self.min_bps, self.max_bps);

        let diff = self.current_bps.abs_diff(self.last_notified_bps);
        let threshold = (self.last_notified_bps / 20).max(100_000);
        let encoder_reconfigure_recommended = diff >= threshold
            || (self.current_bps == self.min_bps && self.last_notified_bps != self.min_bps)
            || (self.current_bps == self.max_bps && self.last_notified_bps != self.max_bps);

        if encoder_reconfigure_recommended {
            self.last_notified_bps = self.current_bps;
        }

        BitrateDecision {
            target_bitrate_bps: self.current_bps,
            state,
            rtt_ms,
            min_rtt_ms: baseline,
            loss_pct,
            reason,
            encoder_reconfigure_recommended,
        }
    }

    pub fn update(&mut self, sample: PathTelemetrySample) -> BitrateDecision {
        self.update_at(sample, Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cellular_rtt_variation_allows_recovery_but_sustained_delay_backs_off() {
        let mut ctrl = BitrateController::new(1_000_000, 10_000_000);
        let mut now = Instant::now();
        let mut sample = |rtt| {
            now += Duration::from_millis(200);
            ctrl.update_at(
                PathTelemetrySample {
                    rtt: Duration::from_millis(rtt),
                    min_rtt: Duration::from_millis(18),
                    ..Default::default()
                },
                now,
            )
        };
        let mut recovered_bps = 0;
        for rtt in [27, 31, 28, 36, 29, 30, 28] {
            let decision = sample(rtt);
            assert!(decision.target_bitrate_bps >= recovered_bps);
            recovered_bps = decision.target_bitrate_bps;
        }
        assert!(recovered_bps > 1_300_000);
        assert_eq!(sample(48).target_bitrate_bps, recovered_bps);
        let congested = sample(48);
        assert_eq!(congested.state, CongestionState::SevereCongestion);
        assert!(congested.target_bitrate_bps < recovered_bps);
    }

    #[test]
    fn backs_off_on_loss_and_recovers_on_clean_path() {
        let mut ctrl = BitrateController::new(30_000_000, MAX_VIDEO_BITRATE_BPS);
        let t0 = Instant::now();

        let d0 = ctrl.update_at(
            PathTelemetrySample {
                rtt: Duration::from_millis(8),
                min_rtt: Duration::from_millis(8),
                sent_packets: 1000,
                lost_packets: 0,
                congestion_events: 0,
                peer_frames_dropped: 0,
                video_queue_delay: Duration::ZERO,
            },
            t0 + Duration::from_millis(200),
        );
        assert!(d0.target_bitrate_bps >= 30_000_000);

        // A single lossy window is held, not acted on: one burst is not a trend.
        let d1 = ctrl.update_at(
            PathTelemetrySample {
                rtt: Duration::from_millis(35),
                min_rtt: Duration::from_millis(8),
                sent_packets: 2000,
                lost_packets: 50,
                congestion_events: 2,
                peer_frames_dropped: 1,
                video_queue_delay: Duration::ZERO,
            },
            t0 + Duration::from_millis(400),
        );
        assert_ne!(d1.state, CongestionState::SevereCongestion);
        assert!(d1.target_bitrate_bps <= d0.target_bitrate_bps);
        assert!(d1.target_bitrate_bps >= MIN_VIDEO_BITRATE_BPS);

        // A second lossy window confirms it and drops the media rate.
        let d1b = ctrl.update_at(
            PathTelemetrySample {
                rtt: Duration::from_millis(35),
                min_rtt: Duration::from_millis(8),
                sent_packets: 3000,
                lost_packets: 100,
                congestion_events: 2,
                peer_frames_dropped: 1,
                video_queue_delay: Duration::ZERO,
            },
            t0 + Duration::from_millis(600),
        );
        assert!(d1b.target_bitrate_bps < d1.target_bitrate_bps);

        // A clean path climbs back.
        let mut last = d1b.target_bitrate_bps;
        let mut now = t0 + Duration::from_millis(600);
        for step in 1..=8u64 {
            now += Duration::from_millis(200);
            let d = ctrl.update_at(
                PathTelemetrySample {
                    rtt: Duration::from_millis(8),
                    min_rtt: Duration::from_millis(8),
                    sent_packets: 3000 + step * 1000,
                    lost_packets: 100,
                    congestion_events: 2,
                    peer_frames_dropped: 1,
                    video_queue_delay: Duration::ZERO,
                },
                now,
            );
            last = d.target_bitrate_bps;
            assert!(last <= MAX_VIDEO_BITRATE_BPS);
        }
        assert!(last > d1b.target_bitrate_bps);
    }

    #[test]
    fn a_single_bad_report_does_not_move_the_quality_ladder() {
        let mut ctrl = BitrateController::new(25_000_000, MAX_VIDEO_BITRATE_BPS);
        let t0 = Instant::now();
        let sample = |sent: u64, lost: u64, drops: u64| PathTelemetrySample {
            rtt: Duration::from_millis(9),
            min_rtt: Duration::from_millis(9),
            sent_packets: sent,
            lost_packets: lost,
            congestion_events: 0,
            peer_frames_dropped: drops,
            video_queue_delay: Duration::ZERO,
        };
        // One window with 1.5% loss and one dropped frame: hold, do not cut.
        let first = ctrl.update_at(sample(1000, 15, 1), t0 + Duration::from_millis(200));
        assert_eq!(first.target_bitrate_bps, 25_000_000);
        assert_ne!(first.state, CongestionState::MildCongestion);
        // The next windows are clean, so quality keeps climbing instead of
        // sawtoothing down because of the earlier blip.
        let second = ctrl.update_at(sample(2000, 15, 1), t0 + Duration::from_millis(400));
        assert!(second.target_bitrate_bps >= 25_000_000);
        let third = ctrl.update_at(sample(3000, 15, 1), t0 + Duration::from_millis(600));
        assert!(third.target_bitrate_bps >= second.target_bitrate_bps);
    }

    #[test]
    fn sustained_loss_still_backs_off() {
        let mut ctrl = BitrateController::new(25_000_000, MAX_VIDEO_BITRATE_BPS);
        let mut now = Instant::now();
        let mut bps = 25_000_000;
        for i in 1..=6u64 {
            now += Duration::from_millis(200);
            let d = ctrl.update_at(
                PathTelemetrySample {
                    rtt: Duration::from_millis(9),
                    min_rtt: Duration::from_millis(9),
                    sent_packets: i * 1000,
                    lost_packets: i * 20,
                    congestion_events: 0,
                    peer_frames_dropped: 0,
                    video_queue_delay: Duration::ZERO,
                },
                now,
            );
            bps = d.target_bitrate_bps;
            assert!(bps >= MIN_VIDEO_BITRATE_BPS);
        }
        assert!(bps < 25_000_000);
    }

    #[test]
    fn backs_off_below_5mbps_and_respects_1mbps_floor() {
        let mut ctrl = BitrateController::new(6_000_000, MAX_VIDEO_BITRATE_BPS);
        let mut t = Instant::now();
        for i in 1..=10 {
            t += Duration::from_millis(200);
            let d = ctrl.update_at(
                PathTelemetrySample {
                    rtt: Duration::from_millis(60),
                    min_rtt: Duration::from_millis(10),
                    sent_packets: i * 500,
                    lost_packets: i * 50,
                    congestion_events: i,
                    peer_frames_dropped: i * 3,
                    video_queue_delay: Duration::ZERO,
                },
                t,
            );
            assert!(d.target_bitrate_bps >= MIN_VIDEO_BITRATE_BPS);
        }
        assert_eq!(ctrl.current_bitrate_bps(), MIN_VIDEO_BITRATE_BPS);
    }

    /// 20 Mbps applied, then `target` evaluated `after_ms` later.
    fn latch_case(target: u32, recommended: bool, after_ms: u64) -> bool {
        let origin = Instant::now();
        let mut latch = RateLatch::new();
        latch.note_applied(20_000_000, origin);
        latch.should_apply(
            target,
            recommended,
            origin + Duration::from_millis(after_ms),
        )
    }

    #[test]
    fn the_first_target_is_always_applied() {
        let latch = RateLatch::new();
        assert!(latch.should_apply(20_000_000, false, Instant::now()));
        assert!(!latch.should_apply(0, true, Instant::now()));
    }

    #[test]
    fn an_unchanged_target_is_never_resent() {
        assert!(!latch_case(20_000_000, true, 10_000));
    }

    #[test]
    fn a_cut_is_applied_without_waiting_for_the_interval() {
        // 15 % down, one millisecond after the last change: the wire rate has
        // already dropped, so waiting would only build a pacer queue.
        assert!(latch_case(17_000_000, true, 1));
        // A 10 % cut is the urgent boundary.
        assert!(latch_case(18_000_000, false, 0));
    }

    #[test]
    fn a_small_trim_still_waits_for_the_interval() {
        assert!(!latch_case(19_000_000, true, 50));
        assert!(latch_case(19_000_000, true, 200));
    }

    #[test]
    fn rises_are_coalesced_to_one_per_interval() {
        // 10 % up and endorsed, but inside the minimum interval.
        assert!(!latch_case(22_000_000, true, 100));
        assert!(latch_case(22_000_000, true, 200));
    }

    #[test]
    fn a_rise_the_controller_did_not_endorse_waits_for_the_catch_up() {
        // The controller applied its own 2.5 % deadband and said this move is
        // not worth a round trip; the latch defers it rather than drops it.
        assert!(!latch_case(22_000_000, false, 500));
        assert!(latch_case(22_000_000, false, 1_100));
    }

    #[test]
    fn a_tiny_rise_is_not_worth_a_reconfigure() {
        // 4.5 % up: invisible to a viewer, so it waits for the catch-up window
        // instead of costing an encoder round trip on its own.
        assert!(!latch_case(20_900_000, true, 500));
        assert!(latch_case(20_900_000, true, 1_100));
    }

    #[test]
    fn a_deferred_change_cannot_be_lost() {
        // 3 % pending for a second: applied even with no endorsement.
        assert!(!latch_case(20_600_000, false, 900));
        assert!(latch_case(20_600_000, false, 1_050));
    }

    #[test]
    fn a_rejected_change_is_retried() {
        let origin = Instant::now();
        let mut latch = RateLatch::new();
        latch.note_applied(20_000_000, origin);
        // Nothing was noted after the refusal, so the same target is offered
        // again on the next tick instead of being silently forgotten.
        assert!(latch.should_apply(24_000_000, true, origin + Duration::from_millis(200)));
        assert!(latch.should_apply(24_000_000, true, origin + Duration::from_millis(400)));
        latch.note_applied(24_000_000, origin + Duration::from_millis(400));
        assert!(!latch.should_apply(24_000_000, true, origin + Duration::from_millis(500)));
    }
}

/// Leave capacity for audio, transport overhead and competing traffic.
pub fn upload_share(upload_mbps: u32, active_players: u32) -> u32 {
    ((u64::from(upload_mbps) * 800_000) / u64::from(active_players.max(1))).min(u64::from(u32::MAX))
        as u32
}

pub fn codec_floor(codec: crate::protocol::VideoCodec) -> u32 {
    if codec == crate::protocol::VideoCodec::H264 {
        12_000_000
    } else {
        10_000_000
    }
}

/// A clean link climbs to this without waiting for the picture to use the rate, so the
/// first seconds of motion after a still screen are already sharp at the 20 Mbps default.
const CLEAN_LINK_RATE: u32 = 20_000_000;

#[derive(Default)]
pub struct StreamRate {
    /// Congestion verdicts of the last second.
    recent: std::collections::VecDeque<(Instant, bool)>,
    /// Video bits sent per update over the last second.
    sent: std::collections::VecDeque<(Instant, u64)>,
    last_step: Option<Instant>,
    last_congested: Option<Instant>,
    /// Updates in a row whose link report showed a growing queue.
    overuse_streak: u8,
    /// Reports in a row where almost nothing arrived: the radio stalled.
    stall_streak: u8,
    /// The highest rate the link carried with a clean queue for a while. A rate cut by a
    /// short dip returns straight here instead of climbing back in small steps.
    good: Option<u32>,
    /// The rate being proven, and since when it has run with no congestion.
    proving: Option<(Instant, u32)>,
    /// When the rate last jumped back to `good`.
    restored_at: Option<Instant>,
    /// A `good` that did not hold, tried again from the given time: a drop that lasts a few
    /// seconds then still ends at full quality, while a link that lost its speed for good is
    /// only tried ever more rarely.
    retry: Option<(Instant, u32)>,
    /// How long the next failed jump back waits before its retry.
    backoff: Option<Duration>,
    /// When a brake last found the link carrying less than `SOFT_FLOOR` while more was sent.
    under_floor: Option<Instant>,
    /// The rates recent brakes dropped to.
    brakes: std::collections::VecDeque<(Instant, u32)>,
    /// What the encoder made and what went out for it, repair packets and all, averaged.
    video_bps: f64,
    wire_bps: f64,
}

/// A session starts here and doubles in under two seconds on a link that carries it. Starting
/// at the ceiling filled slow Wi-Fi in the first second, which froze the picture and set the
/// rate far too low for the next minutes.
pub const START_BITRATE_BPS: u32 = 6_000_000;

/// This many brakes within the window mean the link's speed keeps falling under the rate. The
/// rate then stays below the middle one that worked: a stable frame rate beats a sharper
/// picture that stutters at every climb. Fewer are the odd dip of a good 5G link.
const UNSTEADY_BRAKES: usize = 3;
/// Cuts this close together answer one bad moment, so they count as one brake.
const SAME_BRAKE: Duration = Duration::from_secs(3);
const UNSTEADY_WINDOW: Duration = Duration::from_secs(90);
const UNSTEADY_PERCENT: u64 = 90;

/// The rate stays at or above this unless the link has shown, twice within
/// `UNDER_FLOOR_WINDOW`, that it can't carry it. Jitter, a stall or a calm screen never
/// take it lower: below 5 Mbps text and motion fall apart.
const SOFT_FLOOR: u32 = 5_000_000;
const UNDER_FLOOR_WINDOW: Duration = Duration::from_secs(10);
/// A link that delivered at least this share of what was sent kept up with it.
const KEPT_UP_PERCENT: u64 = 90;
/// An encoder sending less than this share of its target is limited by the picture, not the link.
const UNDER_USED_PERCENT: u64 = 60;
/// How long a measured slow link lets the stepper go below `SOFT_FLOOR`.
const SLOW_LINK_MEMORY: Duration = Duration::from_secs(30);

/// A rate that ran this long without congestion is one the link carries.
const PROVEN_CLEAN: Duration = Duration::from_secs(3);
/// A dip is over once the link has been clean this long.
const DIP_OVER: Duration = Duration::from_secs(1);
/// A brake this soon after jumping back to `good` means the link no longer carries it.
const RESTORE_FAILED: Duration = Duration::from_secs(5);
/// The first wait before a jump back that failed is tried again; it doubles each time.
const RETRY_AFTER: Duration = Duration::from_secs(4);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(32);
/// Reports in a row a radio stall may last before it counts as the link's new speed.
const STALL_REPORTS: u8 = 3;
/// Below this share of what was sent arriving, the radio stalled rather than slowed: a
/// link that really carries less still delivers something every report.
const STALL_PERCENT: u64 = 2;

/// Queueing delay that means the stream sends more than the link carries.
const OVERUSE_QUEUE: Duration = Duration::from_millis(60);
/// Video wire bits per encoder bit: packet headers plus the usual repair packets.
const WIRE_PER_VIDEO_PERMILLE: u64 = 1_150;
/// After a queue builds, send this share of what actually arrived (GCC's beta).
const BRAKE_PERCENT: u64 = 85;
/// Below this share of what was sent arriving, the rest is queued or lost on the way.
const SHORT_DELIVERY_PERCENT: u64 = 70;

/// What one viewer's link said in the last update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkReport {
    /// The latest round trip, measured from the host's own timestamp.
    pub rtt: Duration,
    /// The lowest round trip seen lately: the link with nothing queued.
    pub base_rtt: Duration,
    /// Video wire bits per second that reached the viewer. `None` for viewers before 7.0.
    pub received_bps: Option<u32>,
    /// Video wire bits per second sent to this viewer over the same stretch.
    pub sent_bps: Option<u32>,
}

impl LinkReport {
    /// Time packets spend waiting in a buffer somewhere on the way.
    pub fn queue(&self) -> Duration {
        self.rtt.saturating_sub(self.base_rtt)
    }

    /// Much less arrives than leaves. The viewer's report comes back over the quiet
    /// direction, so this shows a queue filling one queue's time before a round trip can.
    pub fn short_delivery(&self) -> bool {
        match (self.received_bps, self.sent_bps) {
            (Some(received), Some(sent)) if sent >= MIN_VIDEO_BITRATE_BPS => {
                u64::from(received) * 100 < u64::from(sent) * SHORT_DELIVERY_PERCENT
            }
            _ => false,
        }
    }

    /// A queue is building, for the stepper: the probes show one, or what arrived has
    /// fallen short for more than one report (`estimate`, from [`QueueEstimate`]). A single
    /// short report is often a keyframe the viewer has not counted yet, so it does not
    /// count here; it held every climb back for two seconds after each keyframe.
    ///
    /// A long round trip counts only while at least half of it is video still missing on the
    /// way. On a phone or busy Wi-Fi the delay swings by 100 ms while everything sent arrives;
    /// each swing that lasted two reports cut the rate, from 20 to 5 Mbps in half a minute.
    /// A long base RTT (mobile, far away) jitters more, so the bar rises with it.
    pub fn congested(&self, estimate: Option<Duration>) -> bool {
        let bar = OVERUSE_QUEUE.max(self.base_rtt);
        let ours = estimate.is_none_or(|queue| queue * 2 >= self.queue());
        self.queue() >= bar && ours || estimate.is_some_and(|queue| queue >= bar)
    }

    /// The same report without the delay other traffic causes; a queue on top of it still shows.
    pub fn without_foreign_delay(self, foreign: Duration) -> Self {
        Self { rtt: self.rtt.saturating_sub(foreign).max(self.base_rtt), ..self }
    }

    /// The viewer's longest queue and smallest received rate decide for a room.
    pub fn worst(reports: impl IntoIterator<Item = LinkReport>) -> Option<LinkReport> {
        reports.into_iter().reduce(|a, b| LinkReport {
            rtt: if a.queue() >= b.queue() { a.rtt } else { b.rtt },
            base_rtt: if a.queue() >= b.queue() { a.base_rtt } else { b.base_rtt },
            received_bps: match (a.received_bps, b.received_bps) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
            // Every viewer gets the same stream, so the largest send is the reference.
            sent_bps: a.sent_bps.max(b.sent_bps),
        })
    }
}

impl StreamRate {
    pub fn update(
        &mut self,
        now: Instant,
        current: u32,
        ceiling: u32,
        sent_bits: u64,
        congested: bool,
    ) -> u32 {
        // codec_floor is an admission budget; as a rate floor it kept the encoder above what a weak uplink carries.
        // Only a measured queue (`brake`) goes below the usual floor, and the steps here keep that.
        // Stepping below 5 Mbps needs the same proof as braking below it: a recent brake that
        // measured the link carrying less. Then the old 2 Mbps floor holds, so a slow link still
        // sheds its queue.
        let slow_link = self.under_floor.is_some_and(|at| now.saturating_duration_since(at) <= SLOW_LINK_MEMORY);
        let base = if slow_link { crate::congestion::DEFAULT_MIN_BITRATE_BPS } else { SOFT_FLOOR };
        let floor = base.min(ceiling).min(current.max(MIN_VIDEO_BITRATE_BPS));
        let current = current.clamp(MIN_VIDEO_BITRATE_BPS.min(ceiling), ceiling);
        let ceiling = ceiling.min(self.steady_limit(now).max(current));
        let last_step = *self.last_step.get_or_insert(now);
        self.recent
            .retain(|(at, _)| now.saturating_duration_since(*at) < Duration::from_secs(1));
        self.recent.push_back((now, congested));
        if self.restored_at.is_some_and(|at| now.saturating_duration_since(at) >= RESTORE_FAILED) {
            self.restored_at = None;
            self.backoff = None;
        }
        if congested {
            self.restore_failed(now);
            self.last_congested = Some(now);
            self.proving = None;
        } else {
            let (since, rate) = *self.proving.get_or_insert((now, current));
            if rate != current {
                self.proving = Some((now, current));
            } else if now.saturating_duration_since(since) >= PROVEN_CLEAN {
                self.good = Some(self.good.unwrap_or(0).max(current));
            }
        }
        // After a short dip (a handover, a radio stall, a burst of traffic) the link carries
        // what it did before, so go straight back rather than spending half a minute climbing.
        if self.good.is_none()
            && let Some((at, good)) = self.retry
            && now >= at
        {
            self.retry = None;
            self.good = Some(good);
        }
        // At most double per step: a link that collapsed for good (30 Mbps to 3) is then
        // only overfilled by a little, while a 5G dip is back to full within two seconds.
        if let Some(good) = self.good.map(|good| good.min(ceiling).min(current.saturating_mul(2)))
            && current < good
            && !congested
            && self.last_congested.is_none_or(|at| now.saturating_duration_since(at) >= DIP_OVER)
            && now.saturating_duration_since(last_step) >= DIP_OVER
        {
            self.last_step = Some(now);
            self.restored_at = Some(now);
            return good;
        }
        self.sent
            .retain(|(at, _)| now.saturating_duration_since(*at) < Duration::from_secs(1));
        self.sent.push_back((now, sent_bits));
        // A still screen sends almost nothing, so a clean link proves nothing about a higher
        // rate. Climbing anyway floods the upload as soon as input makes the picture move.
        let used = self.sent.iter().map(|(_, bits)| bits).sum::<u64>() >= u64::from(current) / 2;
        // Below this a link that has been clean for a while climbs even on a still screen,
        // and faster: text at 1 Mbps is a blur. A link that was congested lately is slow
        // for real, and climbing fast would only fill it again.
        let low = current < CLEAN_LINK_RATE.min(ceiling)
            && self.last_congested.is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(10));
        // Majority over the last second: a flickering signal still steps down, one jitter spike does not.
        let bad = self.recent.iter().filter(|(_, c)| *c).count();
        let step_down = congested
            && bad >= 3
            && bad * 2 > self.recent.len()
            && now.saturating_duration_since(last_step) >= Duration::from_millis(500);
        let step_up = !congested
            && (used || low)
            && self
                .last_congested
                .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(2))
            && now.saturating_duration_since(last_step) >= Duration::from_secs(if low { 1 } else { 2 });
        if !step_down && !step_up {
            return current;
        }
        self.last_step = Some(now);
        // Far below the ceiling after a dip, climb faster so a brief loss does not leave a blurry picture for a minute.
        // A full second of nothing but congestion means the rate is far too high, not slightly. Only
        // above a quarter of the ceiling, so a lasting RTT rise does not race to the floor.
        let percent = if step_down && bad >= 5 && bad == self.recent.len() && current > ceiling / 4 {
            65
        } else if step_down { 85 } else if low { 150 } else if current < ceiling / 2 { 125 } else { 110 };
        (u64::from(current) * percent / 100).clamp(u64::from(floor), u64::from(ceiling)) as u32
    }

    /// The delay turned out to be other traffic's: the brakes for it said nothing about what
    /// this link carries, so they must not hold the next climb down.
    pub fn forget_brakes(&mut self) {
        self.brakes.clear();
    }

    /// Called every 200 ms with the video made since the last call, so a brake knows how much
    /// of what arrives is video: small pictures carry far more repair packets than big ones.
    pub fn note_sent(&mut self, video_bits: u64, report: Option<LinkReport>) {
        if let Some(wire) = report.and_then(|report| report.sent_bps)
            && wire >= MIN_VIDEO_BITRATE_BPS / 4
            && video_bits > 0
        {
            self.video_bps += (video_bits as f64 * 5.0 - self.video_bps) * 0.2;
            self.wire_bps += (f64::from(wire) - self.wire_bps) * 0.2;
        }
    }

    fn wire_per_video_permille(&self) -> u64 {
        if self.video_bps <= 0.0 {
            return WIRE_PER_VIDEO_PERMILLE;
        }
        ((self.wire_bps * 1000.0 / self.video_bps) as u64).clamp(WIRE_PER_VIDEO_PERMILLE, 3_000)
    }

    /// The highest rate to climb to while the link is unsteady.
    fn steady_limit(&mut self, now: Instant) -> u32 {
        self.brakes.retain(|(at, _)| now.saturating_duration_since(*at) < UNSTEADY_WINDOW);
        if self.brakes.len() < UNSTEADY_BRAKES {
            return u32::MAX;
        }
        // The middle one: a single very low brake was a bad moment, not the link's speed.
        let mut rates: Vec<u32> = self.brakes.iter().map(|(_, rate)| *rate).collect();
        rates.sort_unstable();
        (u64::from(rates[(rates.len() - 1) / 2]) * UNSTEADY_PERCENT / 100) as u32
    }

    /// Congestion soon after jumping back to `good`: the link no longer carries it. Climb in
    /// the usual steps, and try `good` again later.
    fn restore_failed(&mut self, now: Instant) {
        if self.restored_at.take().is_some_and(|at| now.saturating_duration_since(at) < RESTORE_FAILED)
            && let Some(good) = self.good.take()
        {
            let wait = self.backoff.unwrap_or(RETRY_AFTER);
            self.retry = Some((now + wait, good));
            self.backoff = Some((wait * 2).min(MAX_RETRY_AFTER));
        }
    }

    /// The fast answer to a queue that builds up: drop to just under what the viewer
    /// actually received, at once, as WebRTC's congestion control does. The stepped
    /// `update` needs seconds to come down from a high rate, and every one of those
    /// seconds adds a second of video to the queue, which is what freezes a stream.
    ///
    /// Returns the new rate, or `None` when `update` should decide as usual.
    /// `queue` is the [`QueueEstimate`] for the same report.
    pub fn brake(
        &mut self,
        now: Instant,
        current: u32,
        ceiling: u32,
        report: Option<LinkReport>,
        queue: Option<Duration>,
    ) -> Option<u32> {
        // A radio that stalls for a moment (a 5G handover) delivers next to nothing, then
        // everything at once. What arrived during the stall says nothing about the link's
        // speed, so it must not set the rate; the drain gate keeps the delay down meanwhile.
        // The report after a stall holds part of it, so it is skipped too.
        // A paused stream sends nothing, so the rate it runs at is the reference too.
        if let Some(report) = report
            && let (Some(received), Some(sent)) = (report.received_bps, report.sent_bps)
            && let reference = sent.max(current)
            && reference >= MIN_VIDEO_BITRATE_BPS
        {
            if u64::from(received) * 100 < u64::from(reference) * STALL_PERCENT {
                self.stall_streak = self.stall_streak.saturating_add(1);
                if self.stall_streak <= STALL_REPORTS {
                    self.overuse_streak = 0;
                    return None;
                }
            } else if std::mem::take(&mut self.stall_streak) > 0 {
                self.overuse_streak = 0;
                return None;
            }
        }
        let long_queue = queue.is_some_and(|queue| queue >= DRAIN_QUEUE);
        let Some(report) = report.filter(|report| {
            long_queue || report.short_delivery() || report.congested(queue)
        }) else {
            self.overuse_streak = 0;
            return None;
        };
        // Two reports in a row, as one late reply on Wi-Fi is not a queue. A queue of a
        // quarter second worked out from what went missing needs no second opinion.
        self.overuse_streak = self.overuse_streak.saturating_add(1);
        let received = report.received_bps?;
        // The encoder sent well under the target: a calm screen, not the link, set how much
        // went out, so what arrived is no measure of what the link carries.
        let underused = report.sent_bps.is_some_and(|sent| {
            // A stream paused to drain sends nothing, which proves nothing.
            sent >= MIN_VIDEO_BITRATE_BPS / 4
                && u64::from(sent) * 1000 / self.wire_per_video_permille() * 100 < u64::from(current) * UNDER_USED_PERCENT
        });
        // Underused and everything it sent arrived: the delay came from the network moving
        // (5G, busy Wi-Fi), not from this stream filling the link. Cutting to what a calm
        // screen used left the next movement starved at 1 to 2 Mbps. A stream using its whole
        // target that creeps past the link still brakes.
        let kept_up = report.sent_bps.is_some_and(|sent| u64::from(received) * 100 >= u64::from(sent) * KEPT_UP_PERCENT);
        if !long_queue && underused && kept_up {
            self.overuse_streak = 0;
            return None;
        }
        if self.overuse_streak < 2 && !long_queue {
            return None;
        }
        let carried = u64::from(received) * 1000 / self.wire_per_video_permille();
        let target = (carried * BRAKE_PERCENT / 100).min(u64::from(u32::MAX)) as u32;
        // Below 5 Mbps only with proof the link can't carry it: a measured queue of a quarter
        // second or more, or less than that arriving twice within 10 s. Jitter alone proves neither.
        // Nor does a calm screen that lost packets on Wi-Fi: it sent under 1 Mbps, so under
        // 1 Mbps arrived, and that set the stream to 2 Mbps for half a minute on a 43 ms link.
        // Nor does a stream already at 5 Mbps of which nearly everything arrived.
        let under = carried < u64::from(SOFT_FLOOR) && !underused && (long_queue || !kept_up);
        let proven_slow = under
            && (long_queue || self.under_floor.is_some_and(|at| now.saturating_duration_since(at) <= UNDER_FLOOR_WINDOW));
        if under {
            self.under_floor = Some(now);
        }
        let floor = if proven_slow { MIN_VIDEO_BITRATE_BPS } else { SOFT_FLOOR.max(MIN_VIDEO_BITRATE_BPS) }.min(ceiling);
        let next = target.clamp(floor, ceiling.max(floor));
        // Already below what the link carries: the queue is draining, so leave the rate alone.
        if next >= current {
            return None;
        }
        // Jumping back to `good` filled the link again: it no longer carries that rate.
        self.restore_failed(now);
        self.last_step = Some(now);
        self.last_congested = Some(now);
        self.proving = None;
        self.recent.clear();
        match self.brakes.back_mut() {
            Some(last) if now.saturating_duration_since(last.0) < SAME_BRAKE => *last = (now, next),
            _ => self.brakes.push_back((now, next)),
        }
        Some(next)
    }
}

/// Tells loss the stream causes from loss it only suffers.
///
/// A capped upload or a router with a small buffer drops what does not fit without adding any
/// delay, so no queue ever shows and the rate stayed too high: calm screens were fine and
/// every fast scene in a game lost packets. Radio loss looks the same from here, and a lower
/// rate does not help that. So try: send less for a moment, and keep it only if loss goes away.
#[derive(Debug, Default)]
pub struct LossProbe {
    loss: f64,
    sent_bps: f64,
    high_since: Option<Instant>,
    /// When the trial started, and the loss before it.
    trial: Option<(Instant, f64)>,
    cap: Option<u32>,
    raised: Option<Instant>,
    /// How far the next raise goes, in percent.
    raise: u64,
    /// The loss did not come from the rate; leave it alone until then.
    quiet_until: Option<Instant>,
}

/// Loss worth acting on. Repair packets hide less than this.
const HIGH_LOSS_PCT: f64 = 2.0;
const HIGH_LOSS_FOR: Duration = Duration::from_secs(2);
const LOSS_TRIAL: Duration = Duration::from_millis(2_500);
const LOSS_TRIAL_PERCENT: u64 = 80;
/// No trial goes below this: the picture has little left to give.
const TRIAL_FLOOR: u32 = 1_500_000;
const RADIO_LOSS_QUIET: Duration = Duration::from_secs(60);
const RAISE_EVERY: Duration = Duration::from_secs(10);
const FIRST_RAISE_PERCENT: u64 = 5;
/// One report counts for no more than this, or a single one of a full buffer, where nearly
/// everything is lost, passes for seconds of loss.
const LOSS_REPORT_PCT: f64 = 20.0;

/// A pause shows a full link: for this long after one, loss counts as the stream's own again.
pub const FULL_LINK_FOR: Duration = Duration::from_secs(30);

/// Averages the loss reports, which come every 200 ms, over about four seconds: a single
/// report only covers a few frames.
pub fn steady_loss(average: f64, report: f64) -> f64 {
    average + (report - average) * 0.05
}

/// What would have arrived without the loss, so it is not read as a link that carries less.
pub fn without_loss(received_bps: u32, loss_pct: f64) -> u32 {
    (f64::from(received_bps) / (1.0 - loss_pct.min(50.0) / 100.0)) as u32
}

impl LossProbe {
    /// Whether the last trial showed that the loss does not come from the rate.
    pub fn radio_loss(&self, now: Instant) -> bool {
        self.quiet_until.is_some_and(|until| now < until)
    }

    /// Called every 200 ms with the worst viewer's loss. Returns the highest rate to use now.
    pub fn cap(&mut self, now: Instant, loss_pct: f64, rate: u32, sent_bits: u64) -> Option<u32> {
        self.loss += (loss_pct.min(LOSS_REPORT_PCT) - self.loss) * 0.2;
        self.sent_bps += (sent_bits as f64 * 5.0 - self.sent_bps) * 0.2;
        if let Some((since, before)) = self.trial {
            if now.saturating_duration_since(since) < LOSS_TRIAL {
                return self.cap;
            }
            self.trial = None;
            self.raised = Some(now);
            if self.loss > before / 2.0 {
                self.cap = None;
                self.quiet_until = Some(now + RADIO_LOSS_QUIET);
            }
        }
        // On a calm screen the rate is not what fills the link, so a trial would prove nothing.
        let used = self.sent_bps >= f64::from(rate) / 2.0;
        let quiet = self.radio_loss(now);
        if self.loss < HIGH_LOSS_PCT || !used || quiet || rate <= TRIAL_FLOOR {
            self.high_since = None;
        } else if now.saturating_duration_since(*self.high_since.get_or_insert(now)) >= HIGH_LOSS_FOR {
            self.high_since = None;
            self.trial = Some((now, self.loss));
            self.raise = FIRST_RAISE_PERCENT;
            self.cap = Some(((u64::from(rate) * LOSS_TRIAL_PERCENT / 100) as u32).max(TRIAL_FLOOR));
        } else {
            return self.cap;
        }
        // The link may have room again: feel for it, in bigger steps the longer nothing is lost.
        if self.trial.is_none()
            && let Some(cap) = self.cap
            && self.loss < HIGH_LOSS_PCT / 2.0
            && self.raised.is_none_or(|at| now.saturating_duration_since(at) >= RAISE_EVERY)
        {
            self.raised = Some(now);
            let raised = u64::from(cap) * (100 + self.raise) / 100;
            self.raise = (self.raise * 2).min(100);
            self.cap = u32::try_from(raised).ok().filter(|&cap| cap < MAX_VIDEO_BITRATE_BPS);
        }
        self.cap
    }
}

#[cfg(test)]
mod loss_probe_tests {
    use super::*;

    /// Runs a stream that wants 20 Mbps for a minute; returns the rate and loss of every tick.
    fn run(loss_at: impl Fn(u32) -> f64, used: bool) -> Vec<(u32, f64)> {
        let (start, mut probe, mut rate) = (Instant::now(), LossProbe::default(), 20_000_000_u32);
        (0..300).map(|tick| {
            let loss = loss_at(rate);
            let sent = if used { u64::from(rate) / 5 } else { 100_000 };
            let cap = probe.cap(start + Duration::from_millis(tick * 200), loss, rate, sent);
            let at = (rate, loss);
            rate = cap.unwrap_or(20_000_000).min(20_000_000);
            at
        }).collect()
    }

    #[test]
    fn a_link_that_drops_the_excess_gets_a_rate_it_carries() {
        // Carries 15 Mbps and throws the rest away at once, with no queue.
        let ticks = run(|rate| (1.0 - 15_000_000.0 / f64::from(rate)).max(0.0) * 100.0, true);
        let settled = &ticks[50..];
        let loss = settled.iter().map(|(_, loss)| loss).sum::<f64>() / settled.len() as f64;
        assert!(loss < 1.0, "still losing {loss:.1}%");
        assert!(settled.iter().all(|(rate, _)| *rate >= 12_000_000), "rate fell too far");
    }

    #[test]
    fn radio_loss_keeps_the_rate() {
        let ticks = run(|_| 5.0, true);
        let lowered = ticks.iter().filter(|(rate, _)| *rate < 20_000_000).count();
        assert!(lowered <= 15, "{lowered} of 300 ticks ran below the rate");
    }

    #[test]
    fn a_picture_already_cut_low_still_finds_out_that_the_loss_is_the_radios() {
        let (start, mut probe) = (Instant::now(), LossProbe::default());
        for tick in 0..40 {
            let cap = probe.cap(start + Duration::from_millis(tick * 200), 5.0, 2_000_000, 400_000);
            assert!(cap.is_none_or(|cap| cap >= TRIAL_FLOOR));
        }
        assert!(probe.radio_loss(start + Duration::from_secs(8)));
    }

    #[test]
    fn a_calm_screen_is_left_alone() {
        assert!(run(|_| 5.0, false).iter().all(|(rate, _)| *rate == 20_000_000));
    }
}

/// The video waiting in the link right now, worked out from the viewer's reports.
///
/// Whatever was sent and has not arrived is in a buffer on the way (or lost). The viewer's
/// report returns over the quiet direction, so this sees a queue grow at once, while a
/// round-trip probe only shows it one queue's time later.
#[derive(Debug, Default)]
pub struct QueueEstimate {
    bits: f64,
    /// Reports in a row where much less arrived than left.
    short: u8,
    /// What arrived in the last report before the radio stalled.
    carried: Option<u32>,
    /// Reports in a row where almost nothing arrived.
    stalled: u8,
    /// How long each recent report covered and the bits it added, newest first.
    added: std::collections::VecDeque<(Duration, f64)>,
}

/// A probe this close to the base RTT shows an empty queue.
const EMPTY_QUEUE: Duration = Duration::from_millis(30);

impl QueueEstimate {
    /// Adds one report covering `elapsed`. Returns how long the queue takes to drain at the
    /// rate that arrives, or `None` without both rates.
    pub fn update(&mut self, elapsed: Duration, report: &LinkReport) -> Option<Duration> {
        let (received, sent) = (report.received_bps?, report.sent_bps?);
        // A radio that stalls for a moment delivers next to nothing, then the waiting video
        // at the link's usual speed. Draining at the stalled rate read a 300 ms stall as a
        // 30 s queue and paused the stream; for a few reports, assume the usual speed.
        // A paused stream sends nothing, so what usually arrives is the reference too.
        let reference = sent.max(self.carried.unwrap_or(0));
        let stalled = reference >= MIN_VIDEO_BITRATE_BPS && u64::from(received) * 100 < u64::from(reference) * STALL_PERCENT;
        self.stalled = if stalled { self.stalled.saturating_add(1) } else { 0 };
        let before = self.carried;
        if !stalled && sent >= MIN_VIDEO_BITRATE_BPS {
            self.carried = Some(received);
        }
        // What waits in the radio during a short stall arrives in a burst once it is over, at
        // the link's usual speed, so it is not a queue to pause for: pausing then only added a
        // wait for a keyframe to the stall. A stall that lasts counts in full from then on.
        let passing = stalled && self.stalled <= STALL_REPORTS && before.is_some();
        self.short = if report.short_delivery() && !passing { self.short.saturating_add(1) } else { 0 };
        // A gap that covers most of one report, but not all of it, lets a little through. Read as
        // the link's speed, that little made 200 ms of video a queue of many seconds, which paused
        // a fast line and took it to 1 Mbps. A line that really slowed is short again next time.
        let usual = match before {
            Some(carried) if passing || self.short == 1 => carried.max(received),
            _ => received,
        };
        let added = if passing { 0.0 } else { (f64::from(sent) - f64::from(received)) * elapsed.as_secs_f64() };
        self.bits = (self.bits + added).max(0.0);
        // A probe waits behind the queue it finds, so no more waits than that and what came
        // since it left. Without this, packets lost on the way counted as waiting: a few
        // percent of loss with an unsteady delay read as a full link, which paused the stream
        // up to 19 times a minute and took it to 1 Mbps on a link with room to spare.
        let drain_rate = f64::from(usual.max(MIN_VIDEO_BITRATE_BPS / 4));
        self.added.push_front((elapsed, added.max(0.0)));
        self.added.truncate(SentHistory::KEEP);
        let mut covered = Duration::ZERO;
        let since: f64 = self.added.iter().take_while(|(length, _)| {
            let after_probe = covered < report.rtt + elapsed;
            covered += *length;
            after_probe
        }).map(|(_, bits)| bits).sum();
        self.bits = self.bits.min(report.queue().as_secs_f64() * drain_rate + since);
        // The two rates cover 200 ms windows that do not line up: a keyframe that left in
        // one window arrives in the viewer's next one, so a single short report is timing.
        // A probe that came back at the base RTT went through an empty queue, so with no
        // lasting gap nothing is waiting (what went missing was radio loss).
        let clean = report.queue() < EMPTY_QUEUE;
        if clean && self.short == 0 {
            self.bits = 0.0;
        }
        // One short report with no queue in the probes is the windows not lining up, also
        // when Wi-Fi keeps the probes from coming back at exactly the base: a calm screen that
        // starts moving sends ten times more in the host's window than the viewer has counted
        // yet. Divided by the calm screen's rate, that read as a second of queue, which paused
        // the stream, asked for a keyframe and cut the rate to 1 Mbps on a link with room to spare.
        let probe_queue = report.queue() >= OVERUSE_QUEUE.max(report.base_rtt);
        if self.short < 2 && (clean || !probe_queue) {
            return Some(Duration::ZERO);
        }
        Some(Duration::from_secs_f64((self.bits / drain_rate).min(30.0)))
    }
}

/// What the host sent, tick by tick, to set beside the viewer's reports.
///
/// A viewer's report counts what arrived in its last window, and that video left the host
/// about one base round trip before the host reads the report: half a trip on the way out,
/// half for the report to come back. Set beside what the host sent in its own latest tick,
/// a far viewer (180 ms) always looked short whenever the rate rose, so after every restart
/// the queue estimate saw ~400 ms of video that was not there, paused the stream and asked
/// for a keyframe, over and over: a third of the frames were never shown.
#[derive(Debug, Default)]
pub struct SentHistory {
    /// When each tick ended, how long it was and the bits it sent.
    ticks: std::collections::VecDeque<(Instant, Duration, u64)>,
}

impl SentHistory {
    const KEEP: usize = 64;

    pub fn push(&mut self, end: Instant, length: Duration, bits: u64) {
        if self.ticks.len() == Self::KEEP {
            self.ticks.pop_front();
        }
        self.ticks.push_back((end, length, bits));
    }

    /// Bits per second sent over `window` ending `lag` before `now`, spread evenly over each
    /// tick. Time before the first tick counts as nothing sent: the stream had not started.
    pub fn rate(&self, now: Instant, window: Duration, lag: Duration) -> u32 {
        let (Some(end), false) = (now.checked_sub(lag), window.is_zero()) else { return 0 };
        let Some(start) = end.checked_sub(window) else { return 0 };
        let bits: f64 = self
            .ticks
            .iter()
            .filter(|(_, length, _)| !length.is_zero())
            .map(|&(tick_end, length, bits)| {
                let tick_start = tick_end.checked_sub(length).unwrap_or(tick_end);
                let overlap = tick_end.min(end).saturating_duration_since(tick_start.max(start));
                bits as f64 * overlap.as_secs_f64() / length.as_secs_f64()
            })
            .sum();
        (bits / window.as_secs_f64()).min(f64::from(u32::MAX)) as u32
    }
}

/// Holding back video while the link's queue empties.
///
/// Once seconds of video wait in a router, every new frame arrives seconds late, and a
/// lower rate drains the queue only slowly. Pausing empties it in one queue's time; the
/// stream then restarts from a keyframe at the new rate.
#[derive(Debug, Default)]
pub struct DrainGate {
    since: Option<Instant>,
    high: u8,
    /// When a pause ended with round trips still long. Until one is short again the delay may
    /// be other traffic's, which no pause of ours empties.
    unproven: Option<Instant>,
    /// The shortest delay above the base since then, rising slowly to follow a change.
    steady: Duration,
}

/// A queue this long already makes new frames late.
pub const DRAIN_QUEUE: Duration = Duration::from_millis(250);
/// The queue is gone.
pub const DRAIN_CLEAR: Duration = Duration::from_millis(80);
/// Longest pause with no word on the queue: a link this bad may answer nothing at all.
pub const MAX_BLIND_DRAIN: Duration = Duration::from_secs(2);
/// Longest pause while reports show the queue still emptying.
pub const MAX_DRAIN: Duration = Duration::from_secs(6);
/// Shortest time between pauses while the last one did not shorten the round trip.
const UNPROVEN_WAIT: Duration = Duration::from_secs(10);
/// A queue of our own is gone well before this.
const FOREIGN_AFTER: Duration = Duration::from_secs(4);
/// Per probe (five a second), far slower than a queue of our own grows.
const STEADY_RISE: Duration = Duration::from_millis(5);

impl DrainGate {
    /// `estimate` is the queue from [`QueueEstimate`]; `probe` is a new round-trip sample
    /// and when its probe left. Returns whether video should stay paused.
    pub fn update(&mut self, now: Instant, estimate: Option<Duration>, probe: Option<(Duration, Instant)>) -> bool {
        let short_probe = probe.is_some_and(|(queue, _)| queue <= DRAIN_CLEAR);
        if short_probe {
            self.unproven = None;
        } else if let (Some(_), Some((queue, _))) = (self.unproven, probe) {
            self.steady = queue.min(self.steady + STEADY_RISE);
        }
        if let Some(since) = self.since {
            let paused = now.saturating_duration_since(since);
            // A probe sent after the pause started waited behind all of our video, so once it is
            // back that video is gone, however long the trip took. Waiting for a short trip kept
            // the picture frozen for `MAX_DRAIN` on links whose delay is never steady.
            let cleared = estimate.is_some_and(|queue| queue <= DRAIN_CLEAR)
                || probe.is_some_and(|(_, at)| at >= since);
            let limit = if estimate.is_some() { MAX_DRAIN } else { MAX_BLIND_DRAIN };
            if cleared || paused >= limit {
                self.since = None;
                self.high = 0;
                self.unproven = (!short_probe).then_some(now);
                self.steady = Duration::MAX / 2;
                return false;
            }
            return true;
        }
        let long_probe = probe.map(|(queue, _)| queue >= DRAIN_QUEUE);
        if let Some(long) = long_probe {
            self.high = if long { self.high.saturating_add(1) } else { 0 };
        }
        let pause = match self.unproven {
            // Only video counted as missing on the way, not the round trip, and not too often.
            Some(ended) => estimate.is_some_and(|queue| queue >= DRAIN_QUEUE)
                && now.saturating_duration_since(ended) >= UNPROVEN_WAIT,
            None => estimate.is_some_and(|queue| queue >= DRAIN_QUEUE) || self.high >= 2,
        };
        if pause {
            self.since = Some(now);
            return true;
        }
        false
    }

    pub fn draining(&self) -> bool {
        self.since.is_some()
    }

    /// The delay that stayed well after a pause, or zero. Other traffic causes it, so a lower
    /// rate here would only cost picture quality.
    pub fn foreign_delay(&self, now: Instant) -> Duration {
        let lasting = self.unproven.is_some_and(|ended| now.saturating_duration_since(ended) >= FOREIGN_AFTER);
        if lasting && self.since.is_none() && self.steady < Duration::MAX / 2 { self.steady } else { Duration::ZERO }
    }
}

#[cfg(test)]
mod brake_tests {
    use super::*;

    /// A viewer's report: 1200 ms round trips at 1 Mbps, "No data, 1 s" over and over. The
    /// delay came from other traffic, so each pause emptied nothing and led to the next one.
    #[test]
    fn a_delay_that_is_not_our_video_does_not_pause_the_stream_again_and_again() {
        let start = Instant::now();
        let tick = Duration::from_millis(200);
        let (mut estimate, mut gate) = (QueueEstimate::default(), DrainGate::default());
        let (mut paused, mut pauses) = (false, 0);
        for n in 0..300u32 {
            let now = start + tick * n;
            let rate = if paused { 0 } else { 1_000_000 };
            let report = LinkReport {
                rtt: Duration::from_millis(1200),
                base_rtt: Duration::from_millis(60),
                received_bps: Some(rate),
                sent_bps: Some(rate),
            };
            let queue = estimate.update(tick, &report);
            let probe = (Duration::from_millis(1140), now.checked_sub(Duration::from_millis(1200)).unwrap_or(now));
            let pause = gate.update(now, queue, Some(probe));
            pauses += u32::from(pause && !paused);
            paused = pause;
        }
        assert!(pauses <= 1, "paused {pauses} times in a minute");
        // Once the delay is gone, a new queue pauses as before.
        let later = start + tick * 301;
        assert!(!gate.update(later, Some(Duration::ZERO), Some((Duration::ZERO, later))));
        assert!(!gate.update(later, Some(Duration::ZERO), Some((DRAIN_QUEUE, later))));
        assert!(gate.update(later, Some(Duration::ZERO), Some((DRAIN_QUEUE, later))));
    }

    #[test]
    fn one_report_across_a_radio_gap_does_not_take_a_fast_line_to_the_floor() {
        // 10 Mbps of video on a line with room to spare, then most of one report without signal
        // while the round trip swings. 7.14.0 paused and went to 1 Mbps, which would fit the
        // 2026-12-23 report: 10 Mbps arriving at a target of 1.
        let (start, tick) = (Instant::now(), Duration::from_millis(200));
        for arrived in [300_000, 500_000, 2_000_000] {
            let (mut rate, mut abr, mut estimate, mut gate) = (StreamRate::default(), 10_000_000, QueueEstimate::default(), DrainGate::default());
            for n in 0..20u32 {
                let now = start + tick * n;
                let gap = n == 10;
                let report = LinkReport {
                    rtt: Duration::from_millis(if gap { 160 } else { 50 }),
                    base_rtt: Duration::from_millis(45),
                    received_bps: Some(if gap { arrived } else if n == 11 { 21_000_000 } else { 11_000_000 }),
                    sent_bps: Some(11_000_000),
                };
                let queue = estimate.update(tick, &report);
                assert!(!gate.update(now, queue, None), "{arrived}: paused on report {n}");
                abr = rate.brake(now, abr, 30_000_000, Some(report), queue).unwrap_or(abr);
            }
            assert!(abr >= SOFT_FLOOR, "{arrived}: cut to {abr}");
        }
    }

    #[test]
    fn a_wobbling_ping_alone_does_not_lower_the_rate() {
        // Everything sent arrives while the round trip is long for two reports out of four.
        let (start, tick) = (Instant::now(), Duration::from_millis(200));
        let (mut rate, mut abr, mut estimate) = (StreamRate::default(), 20_000_000, QueueEstimate::default());
        for n in 0..150u32 {
            let now = start + tick * n;
            let report = LinkReport {
                rtt: Duration::from_millis(if n % 4 < 2 { 130 } else { 25 }),
                base_rtt: Duration::from_millis(12),
                received_bps: Some(23_000_000),
                sent_bps: Some(23_000_000),
            };
            let queue = estimate.update(tick, &report);
            abr = rate
                .brake(now, abr, 20_000_000, Some(report), queue)
                .unwrap_or_else(|| rate.update(now, abr, 20_000_000, 4_000_000, report.congested(queue)));
        }
        assert_eq!(abr, 20_000_000);
    }

    #[test]
    fn sent_history_lines_up_with_the_window_a_report_covers() {
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let tick = Duration::from_millis(200);
        let mut history = SentHistory::default();
        // Paused for one tick, then 12 Mbit/s.
        history.push(ms(200), tick, 0);
        history.push(ms(400), tick, 2_400_000);
        history.push(ms(600), tick, 2_400_000);
        // Without a lag it is the latest tick.
        assert_eq!(history.rate(ms(600), tick, Duration::ZERO), 12_000_000);
        // A report 180 ms away covers mostly the paused tick.
        assert_eq!(history.rate(ms(400), tick, Duration::from_millis(180)), 1_200_000);
        assert_eq!(history.rate(ms(600), tick, Duration::from_millis(180)), 12_000_000);
        // Before the first tick nothing was sent.
        assert_eq!(history.rate(ms(100), tick, Duration::from_millis(180)), 0);
    }

    #[test]
    fn a_far_viewer_restarting_after_a_pause_is_not_a_queue() {
        // 180 ms base RTT, 12 Mbit/s, no queue at all: what arrives is what left a round
        // trip earlier. Set beside the latest tick, the short reports after the restart read
        // as a queue of hundreds of ms and paused the stream again.
        let paused = |lag: Duration| {
            let start = Instant::now();
            let ms = |n| start + Duration::from_millis(n);
            let tick = Duration::from_millis(200);
            let base = Duration::from_millis(180);
            let (mut history, mut estimate, mut gate) = (SentHistory::default(), QueueEstimate::default(), DrainGate::default());
            history.push(ms(200), tick, 0);
            (1..20u64).any(|n| {
                let now = ms(200 * (n + 1));
                history.push(now, tick, 2_400_000);
                let report = LinkReport {
                    rtt: base + Duration::from_millis(1),
                    base_rtt: base,
                    // The report arrived 100 ms before this tick.
                    received_bps: Some(history.rate(now, tick, base + Duration::from_millis(100))),
                    sent_bps: Some(history.rate(now, tick, lag)),
                };
                let queue = estimate.update(tick, &report);
                gate.update(now, queue, Some((Duration::from_millis(1), now)))
            })
        };
        assert!(paused(Duration::ZERO), "the old comparison no longer shows the false queue");
        assert!(!paused(Duration::from_millis(280)));
    }

    #[test]
    fn a_far_viewer_behind_a_slower_link_still_pauses_for_the_queue() {
        // 12 Mbit/s into an 8 Mbit/s link 180 ms away: a real queue grows by a third of a
        // second each second. Lining the windows up may only cost the report's own delay.
        let pause_after = |lag: Duration| {
            let start = Instant::now();
            let ms = |n| start + Duration::from_millis(n);
            let tick = Duration::from_millis(200);
            let base = Duration::from_millis(180);
            let (mut history, mut estimate, mut gate) = (SentHistory::default(), QueueEstimate::default(), DrainGate::default());
            history.push(ms(200), tick, 2_400_000);
            (1..50u64).find(|&n| {
                let now = ms(200 * (n + 1));
                history.push(now, tick, 2_400_000);
                let queued = Duration::from_millis(n * 200 / 3);
                let report = LinkReport {
                    // Probes see the queue a round trip late.
                    rtt: base + queued.saturating_sub(base),
                    base_rtt: base,
                    received_bps: Some(history.rate(now, tick, base).min(8_000_000)),
                    sent_bps: Some(history.rate(now, tick, lag)),
                };
                let queue = estimate.update(tick, &report);
                gate.update(now, queue, None)
            })
        };
        let (before, after) = (pause_after(Duration::ZERO).unwrap(), pause_after(Duration::from_millis(180)).unwrap());
        assert!(after <= before + 2, "paused after {after} ticks, {before} before");
    }

    fn report(rtt_ms: u64, base_ms: u64, received: Option<u32>) -> Option<LinkReport> {
        Some(LinkReport {
            rtt: Duration::from_millis(rtt_ms),
            base_rtt: Duration::from_millis(base_ms),
            received_bps: received,
            sent_bps: None,
        })
    }

    fn report_sent(rtt_ms: u64, base_ms: u64, received: u32, sent: u32) -> Option<LinkReport> {
        Some(LinkReport {
            rtt: Duration::from_millis(rtt_ms),
            base_rtt: Duration::from_millis(base_ms),
            received_bps: Some(received),
            sent_bps: Some(sent),
        })
    }

    #[test]
    fn a_queue_drops_the_rate_to_what_arrived_after_two_reports() {
        let start = Instant::now();
        let mut rate = StreamRate::default();
        let ms = |n| start + Duration::from_millis(n);
        // One late reply is Wi-Fi noise.
        assert_eq!(rate.brake(ms(0), 30_000_000, 50_000_000, report(400, 10, Some(4_600_000)), None), None);
        // The second one is a queue. The link carried 4 Mbps, but once is not proof that it
        // can't carry 5, so the cut stops there.
        assert_eq!(rate.brake(ms(200), 30_000_000, 50_000_000, report(600, 10, Some(4_600_000)), None), Some(SOFT_FLOOR));
        // Still a queue at 5 Mbps: now proven, 85% of the 4 Mbps of video that arrived.
        rate.brake(ms(400), SOFT_FLOOR, 50_000_000, report(600, 10, Some(4_600_000)), None);
        assert_eq!(rate.brake(ms(600), SOFT_FLOOR, 50_000_000, report(600, 10, Some(4_600_000)), None), Some(3_400_000));
        // Already below the link: the queue drains, no further cut.
        assert_eq!(rate.brake(ms(800), 3_400_000, 50_000_000, report(500, 10, Some(4_600_000)), None), None);
        // The stepper does not climb straight back.
        assert_eq!(rate.update(ms(1000), 3_400_000, 50_000_000, 3_400_000, false), 3_400_000);
    }

    #[test]
    fn a_long_queue_goes_below_5_mbps_at_once() {
        let start = Instant::now();
        let mut rate = StreamRate::default();
        let cut = rate.brake(start, 30_000_000, 50_000_000, report(900, 20, Some(3_000_000)), Some(Duration::from_secs(2)));
        assert_eq!(cut, Some(2_217_390));
    }

    #[test]
    fn the_brake_can_go_below_the_usual_floor_and_the_stepper_keeps_it() {
        let start = Instant::now();
        let mut rate = StreamRate::default();
        let ms = |n| start + Duration::from_millis(n);
        rate.brake(ms(0), 8_000_000, 50_000_000, report(900, 20, Some(1_000_000)), None);
        assert_eq!(rate.brake(ms(200), 8_000_000, 50_000_000, report(900, 20, Some(1_000_000)), None), Some(SOFT_FLOOR));
        rate.brake(ms(400), SOFT_FLOOR, 50_000_000, report(900, 20, Some(1_000_000)), None);
        let cut = rate.brake(ms(600), SOFT_FLOOR, 50_000_000, report(900, 20, Some(1_000_000)), None);
        assert_eq!(cut, Some(MIN_VIDEO_BITRATE_BPS));
        // A congested step from there stays at the measured rate instead of jumping to 2 Mbps.
        let mut current = MIN_VIDEO_BITRATE_BPS;
        for tick in 4..12u64 {
            current = rate.update(ms(tick * 200), current, 50_000_000, u64::from(current) / 5, true);
        }
        assert_eq!(current, MIN_VIDEO_BITRATE_BPS);
    }

    #[test]
    fn jitter_on_a_calm_screen_does_not_cut_the_rate() {
        // What the phone showed: 20 Mbps target, a still screen sending 1.5 Mbps, 5G delay
        // spikes on every report, and everything sent arriving.
        let start = Instant::now();
        let mut rate = StreamRate::default();
        for tick in 0..50u64 {
            let cut = rate.brake(start + Duration::from_millis(tick * 200), 20_000_000, 50_000_000, report_sent(300, 40, 1_700_000, 1_725_000), None);
            assert_eq!(cut, None, "tick {tick}");
        }
    }

    #[test]
    fn a_calm_screen_losing_packets_is_not_proof_of_a_slow_link() {
        // What the PC showed on a 43 ms direct path: a calm screen sending about 0.6 Mbps,
        // Wi-Fi delay swings, and a second where 7% to 30% of packets went missing. What
        // arrived was small because little was sent, and it held the stream at 2 Mbps.
        let start = Instant::now();
        let mut rate = StreamRate::default();
        let mut current = 20_000_000;
        for tick in 0..50u64 {
            let now = start + Duration::from_millis(tick * 200);
            if let Some(cut) = rate.brake(now, current, 50_000_000, report_sent(160, 40, 480_000, 690_000), None) {
                current = cut;
            }
            assert!(current >= SOFT_FLOOR, "tick {tick}: {current}");
        }
        // The stepper is not left believing the link is slow either.
        assert!(rate.under_floor.is_none());
    }

    #[test]
    fn jitter_alone_never_takes_the_rate_under_5_mbps() {
        // A busy screen on a link that drops a little in delay spikes: one cut is allowed,
        // but no lower than 5 Mbps unless a second slow reading comes within 10 s.
        let start = Instant::now();
        let mut rate = StreamRate::default();
        let mut current = 20_000_000u32;
        for tick in 0..300u64 {
            let now = start + Duration::from_secs(tick * 12);
            // Calm reports in between.
            rate.brake(now - Duration::from_millis(200), current, 50_000_000, report_sent(40, 40, 5_000_000, 5_000_000), None);
            rate.brake(now, current, 50_000_000, report_sent(300, 40, 4_000_000, 5_000_000), None);
            if let Some(next) = rate.brake(now + Duration::from_millis(200), current, 50_000_000, report_sent(300, 40, 4_000_000, 5_000_000), None) {
                current = next;
            }
            assert!(current >= SOFT_FLOOR, "tick {tick}: {current}");
        }
    }

    #[test]
    fn the_stepper_holds_5_mbps_without_a_measured_slow_link() {
        let start = Instant::now();
        let mut rate = StreamRate::default();
        let mut current = 8_000_000;
        for tick in 0..100u64 {
            current = rate.update(start + Duration::from_millis(tick * 200), current, 50_000_000, u64::from(current) / 5, true);
        }
        assert_eq!(current, SOFT_FLOOR);
    }

    #[test]
    fn a_clean_link_climbs_back_from_1_mbps_quickly_even_on_a_still_screen() {
        let start = Instant::now();
        let mut rate = StreamRate::default();
        let mut current = MIN_VIDEO_BITRATE_BPS;
        let mut seconds = 0;
        for tick in 1..=100u64 {
            // A still desktop: the encoder sends a tenth of the rate.
            current = rate.update(start + Duration::from_millis(tick * 200), current, 50_000_000, u64::from(current) / 50, false);
            if current >= CLEAN_LINK_RATE {
                seconds = tick / 5;
                break;
            }
        }
        assert!(current >= CLEAN_LINK_RATE && seconds <= 8, "{current} after {seconds} s");
        // Above it, a still screen proves nothing, so the rate holds.
        let reached = current;
        for tick in 101..150u64 {
            current = rate.update(start + Duration::from_millis(tick * 200), current, 50_000_000, u64::from(current) / 50, false);
        }
        assert_eq!(current, reached);
    }

    #[test]
    fn a_long_base_rtt_needs_a_longer_queue() {
        // 120 ms mobile link: 80 ms of jitter is not overuse, 130 ms of queue is.
        assert!(!report(200, 120, None).unwrap().congested(None));
        assert!(report(250, 120, None).unwrap().congested(None));
        // A 5 ms LAN: 60 ms of queue is.
        assert!(report(66, 5, None).unwrap().congested(None));
        assert!(!report(40, 5, None).unwrap().congested(None));
    }

    #[test]
    fn old_viewers_without_a_received_rate_fall_back_to_the_stepper() {
        let start = Instant::now();
        let mut rate = StreamRate::default();
        for tick in 0..5u64 {
            assert_eq!(rate.brake(start + Duration::from_millis(tick * 200), 30_000_000, 50_000_000, report(900, 10, None), None), None);
        }
    }

    #[test]
    fn a_filling_queue_shows_in_the_received_rate_before_the_round_trip() {
        let mut fresh = report(25, 20, Some(3_000_000)).unwrap();
        assert!(!fresh.short_delivery());
        fresh.sent_bps = Some(34_000_000);
        assert!(fresh.short_delivery());
        // Repair packets and jitter: 80% arriving is not a queue.
        fresh.received_bps = Some(27_200_000);
        assert!(!fresh.short_delivery());
    }

    #[test]
    fn worst_link_wins_in_a_room() {
        let a = report(30, 10, Some(20_000_000)).unwrap();
        let b = report(300, 20, Some(40_000_000)).unwrap();
        let worst = LinkReport::worst([a, b]).unwrap();
        assert_eq!(worst.queue(), Duration::from_millis(280));
        assert_eq!(worst.received_bps, Some(20_000_000));
    }

    #[test]
    fn drain_pauses_until_a_fresh_probe_is_back() {
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let q = Duration::from_millis;
        let mut gate = DrainGate::default();
        assert!(!gate.update(ms(0), None, Some((q(400), ms(0)))));
        assert!(gate.update(ms(200), None, Some((q(900), ms(100)))));
        // A reply to a probe sent before the pause says nothing about the queue now.
        assert!(gate.update(ms(400), None, Some((q(10), ms(150)))));
        assert!(gate.update(ms(600), None, None));
        // One sent during the pause came after all of our video, even when its own trip was long.
        assert!(!gate.update(ms(800), None, Some((q(280), ms(500)))));
        // Never longer than MAX_BLIND_DRAIN with no word at all.
        let mut gate = DrainGate::default();
        gate.update(ms(0), None, Some((Duration::from_secs(3), ms(0))));
        assert!(gate.update(ms(200), None, Some((Duration::from_secs(3), ms(200)))));
        assert!(gate.update(ms(2100), None, None));
        assert!(!gate.update(ms(2200), None, None));
    }

    #[test]
    fn a_delay_that_stays_does_not_hold_the_picture_for_seconds() {
        // Round trips of 300 ms on a 50 ms link, whether or not video is sent.
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let mut gate = DrainGate::default();
        let held = (5..100u64).filter(|n| {
            let probe = (Duration::from_millis(250), ms(n * 200 - 300));
            gate.update(ms(n * 200), Some(Duration::from_millis(200)), Some(probe))
        }).count();
        assert!((1..=2).contains(&held), "paused for {held} reports of 200 ms");
    }

    #[test]
    fn the_estimate_starts_and_ends_a_drain_without_waiting_for_a_round_trip() {
        let start = Instant::now();
        let tick = Duration::from_millis(200);
        let mut queue = QueueEstimate::default();
        let mut gate = DrainGate::default();
        // 34 Mbps sent, 3 Mbps arrives; the probe still shows the queue from before.
        let mut link = LinkReport { rtt: Duration::from_millis(25), base_rtt: Duration::from_millis(20), received_bps: Some(3_000_000), sent_bps: Some(34_000_000) };
        // One short report may be a keyframe the viewer has not counted yet.
        assert_eq!(queue.update(tick, &link), Some(Duration::ZERO));
        let estimate = queue.update(tick, &link);
        assert!(estimate.unwrap() > Duration::from_secs(4));
        assert!(gate.update(start, estimate, None));
        // Paused: nothing leaves and 3 Mbps keeps arriving until the queue is empty.
        link.sent_bps = Some(0);
        link.rtt = Duration::from_secs(2);
        let mut at = start;
        while gate.draining() {
            at += tick;
            let estimate = queue.update(tick, &link);
            gate.update(at, estimate, None);
        }
        let paused = at - start;
        assert!(paused >= Duration::from_secs(4) && paused <= Duration::from_secs(6), "{paused:?}");
    }

    /// A link that suddenly carries far less than the stream: the screenshot's case.
    /// A fast link with no queue: each keyframe leaves in one tick and the viewer's report
    /// of it comes a tick later. The rates disagree, but the probes come back at once.
    #[test]
    fn keyframes_on_a_clean_link_neither_pause_nor_brake() {
        let start = Instant::now();
        let mut rate = StreamRate::default();
        let mut gate = DrainGate::default();
        let mut estimate = QueueEstimate::default();
        let tick = Duration::from_millis(200);
        let mut current = 12_000_000;
        let mut previous = 0u32;
        for n in 0..50u64 {
            let now = start + tick * n as u32;
            // A keyframe every 5th tick triples what leaves in it.
            let sent = if n % 5 == 0 { 36_000_000 } else { 9_000_000 };
            let report = LinkReport {
                rtt: Duration::from_micros(400),
                base_rtt: Duration::from_micros(200),
                received_bps: Some(previous.max(1)),
                sent_bps: Some(sent),
            };
            previous = sent;
            let queue = estimate.update(tick, &report);
            assert!(!gate.update(now, queue, Some((Duration::ZERO, now))), "paused at tick {n}: {queue:?}");
            assert_eq!(rate.brake(now, current, 50_000_000, Some(report), queue), None, "braked at tick {n}");
            current = rate.update(now, current, 50_000_000, u64::from(sent) / 5, false);
        }
    }

    /// Prints how long the picture is late with the old stepper and with the brake.
    #[test]
    fn bufferbloat_sim() {
        #[derive(Debug)]
        struct Outcome { worst_queue_ms: u64, late_seconds: f64, recovered_after_s: f64, lost_pct: f64 }
        fn run(brake: bool, drain: bool, before: f64, after: f64, buffer_bytes: f64) -> Outcome {
            const TICK: f64 = 0.2;
            let base = 0.02;
            let start = Instant::now();
            let mut rate = StreamRate::default();
            let mut gate = DrainGate::default();
            let mut estimate = QueueEstimate::default();
            let mut current = 30_000_000u32;
            let mut queue_bits = 0.0f64;
            let mut history: Vec<f64> = vec![]; // queue delay at each tick
            let mut probes: Vec<(f64, f64)> = vec![]; // (sent, back) in seconds
            let (mut worst, mut late, mut recovered, mut sent, mut lost) = (0.0f64, 0.0, None, 0.0, 0.0);
            let mut min_rtt: Option<Duration> = None;
            let drop_at = 25; // 5 s
            for tick in 0..300usize {
                let now = start + Duration::from_secs_f64(tick as f64 * TICK);
                let capacity = if tick < drop_at { before } else { after };
                let paused = drain && gate.draining();
                let wire = if paused { 0.0 } else { f64::from(current) * 1.15 };
                let offered = wire * TICK;
                sent += offered;
                let drained = capacity * TICK;
                let kept = (queue_bits + offered - drained).max(0.0);
                let overflow = (kept - buffer_bytes * 8.0).max(0.0);
                lost += overflow;
                let delivered = (queue_bits + offered).min(drained);
                queue_bits = kept - overflow;
                let delay = queue_bits / capacity;
                history.push(delay);
                worst = worst.max(delay);
                if delay > 0.1 { late += TICK; }
                if tick > drop_at && recovered.is_none() && delay < 0.06 && history[history.len().saturating_sub(5)..].iter().all(|d| *d < 0.06) {
                    recovered = Some((tick - drop_at) as f64 * TICK);
                }
                // A probe leaves every tick and comes back after the queue it found.
                probes.push((tick as f64 * TICK, tick as f64 * TICK + base + delay));
                let back = probes.iter().filter(|(_, at)| *at <= tick as f64 * TICK).last().copied();
                let Some((left, arrived)) = back else { continue };
                let seen = arrived - left - base;
                let seen_rtt = Duration::from_secs_f64(base + seen);
                min_rtt = Some(min_rtt.map_or(seen_rtt, |min| min.min(seen_rtt)));
                // The viewer's received-rate report returns over the quiet direction, without the queue.
                let report = LinkReport {
                    rtt: seen_rtt,
                    base_rtt: min_rtt.unwrap(),
                    received_bps: Some((delivered / TICK) as u32),
                    sent_bps: Some(wire as u32),
                };
                let congested = report.queue() > Duration::from_millis(25) || overflow > 0.0;
                let queue = if brake { estimate.update(Duration::from_secs_f64(TICK), &report) } else { None };
                if drain {
                    // The pause takes effect from the next tick.
                    gate.update(now, queue, Some((report.queue(), start + Duration::from_secs_f64(left))));
                }
                current = if brake { rate.brake(now, current, 50_000_000, Some(report), queue) } else { None }
                    .unwrap_or_else(|| rate.update(now, current, 50_000_000, (wire * TICK) as u64, congested));
            }
            Outcome {
                worst_queue_ms: (worst * 1000.0) as u64,
                late_seconds: late,
                recovered_after_s: recovered.unwrap_or(f64::INFINITY),
                lost_pct: 100.0 * lost / sent,
            }
        }
        let mut lines = vec![];
        for (name, before, after, buffer) in [
            ("30 -> 3 Mbps, 2 MB buffer", 40e6, 3e6, 2_000_000.0),
            ("30 -> 8 Mbps, 1 MB buffer", 40e6, 8e6, 1_000_000.0),
            ("30 -> 1.5 Mbps, 512 KB buffer", 40e6, 1.5e6, 512_000.0),
        ] {
            let old = run(false, false, before, after, buffer);
            let new = run(true, true, before, after, buffer);
            println!("{name}\n  before: {old:?}\n  after:  {new:?}");
            lines.push((old, new));
        }
        for (old, new) in lines {
            assert!(new.late_seconds < old.late_seconds / 2.0, "{old:?} vs {new:?}");
            assert!(new.recovered_after_s < old.recovered_after_s, "{old:?} vs {new:?}");
        }
    }

    #[test]
    fn a_short_radio_stall_neither_brakes_nor_pauses() {
        let start = Instant::now();
        let tick = Duration::from_millis(200);
        let (mut rate, mut estimate, mut gate) = (StreamRate::default(), QueueEstimate::default(), DrainGate::default());
        let link = |rtt_ms, received| LinkReport {
            rtt: Duration::from_millis(rtt_ms),
            base_rtt: Duration::from_millis(30),
            received_bps: Some(received),
            sent_bps: Some(23_000_000),
        };
        // Clean, then 400 ms with nothing arriving, then the waiting video in a burst.
        for (n, report) in [link(35, 23_000_000), link(35, 23_000_000), link(250, 0), link(430, 0), link(150, 46_000_000), link(35, 23_000_000)]
            .into_iter()
            .enumerate()
        {
            let now = start + tick * n as u32;
            let queue = estimate.update(tick, &report);
            assert!(!gate.update(now, queue, None), "paused at report {n}: {queue:?}");
            assert_eq!(rate.brake(now, 20_000_000, 20_000_000, Some(report), queue), None, "braked at report {n}");
        }
        // One that lasts is the link's speed: it brakes as before.
        let mut braked = None;
        for n in 6..12u32 {
            let report = link(900, 0);
            let queue = estimate.update(tick, &report);
            braked = braked.or(rate.brake(start + tick * n, 20_000_000, 20_000_000, Some(report), queue));
        }
        assert_eq!(braked, Some(MIN_VIDEO_BITRATE_BPS));
    }

    #[test]
    fn after_a_short_dip_the_rate_returns_to_what_the_link_carried() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut rate = StreamRate::default();
        let ceiling = 20_000_000;
        let mut current = ceiling;
        for ms in (0..4000).step_by(200) {
            current = rate.update(at(ms), current, ceiling, u64::from(current) / 5, false);
        }
        assert_eq!(current, ceiling);
        // A dip: the brake drops to what arrived.
        current = rate.brake(at(4000), current, ceiling, report(500, 30, Some(10_000_000)), Some(Duration::from_millis(300))).unwrap();
        assert!(current < ceiling / 2);
        // Clean again: within two seconds the rate is back to 20 Mbps, not half a minute.
        for ms in (4200..6400).step_by(200) {
            current = rate.update(at(ms), current, ceiling, u64::from(current) / 5, false);
        }
        assert_eq!(current, ceiling);
        // The jump back fills the link again: a later retry, and steps meanwhile.
        current = rate.brake(at(6400), current, ceiling, report(500, 30, Some(10_000_000)), Some(Duration::from_millis(300))).unwrap();
        let low = current;
        for ms in (6600..8000).step_by(200) {
            current = rate.update(at(ms), current, ceiling, u64::from(current) / 5, false);
        }
        assert!(current < ceiling && current >= low, "{current}");
        for ms in (8000..12000).step_by(200) {
            current = rate.update(at(ms), current, ceiling, u64::from(current) / 5, false);
        }
        assert_eq!(current, ceiling);
    }

    /// A phone on 5G: the radio's speed swings every few seconds, it stalls for a few hundred
    /// milliseconds at handovers, probes jitter by up to 30 ms, and twice the link really
    /// carries less than the stream. Prints how often the picture lost quality and how long
    /// video waited in the network.
    #[derive(Debug)]
    pub(crate) struct FiveG {
        pub mean_mbps: f64,
        /// Seconds below three quarters of the target, outside the two real drops.
        pub soft_seconds: f64,
        /// Seconds below three quarters of the target in all.
        pub low_seconds: f64,
        pub lowest_mbps: f64,
        /// Seconds where video waited more than 40 ms in the network, stalls included.
        pub late_seconds: f64,
        pub pauses: u32,
    }

    #[derive(Clone, Copy, PartialEq)]
    pub(crate) enum Rules {
        /// The current stepper, brake and pause, with the 25 ms rule on each probe (as in 7.0).
        ProbeJitter,
        /// The current rules.
        Adaptive,
        /// Hold quality: the rate stays at the target; only the pause answers a queue.
        Hold,
    }

    pub(crate) fn five_g(rules: Rules) -> FiveG {
        const STEP: f64 = 0.01;
        const TICK: usize = 20; // steps per 200 ms report
        let ceiling = 20_000_000u32;
        let base = 0.03;
        let mut seed = 0x5eed_u64;
        let mut random = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        let stalls = [(6.0, 0.15), (13.0, 0.3), (21.0, 0.12), (29.0, 0.4), (37.0, 0.25), (52.0, 0.2), (61.0, 0.35), (70.0, 0.15), (79.0, 0.3)];
        let drops = [(45.0, 48.0, 12e6), (65.0, 66.5, 8e6)];
        let mut swing = 80e6;
        let start = Instant::now();
        let (mut rate, mut gate, mut estimate) = (StreamRate::default(), DrainGate::default(), QueueEstimate::default());
        let mut current = ceiling;
        let (mut queue_bits, mut min_rtt) = (0.0f64, None::<Duration>);
        let mut out = FiveG { mean_mbps: 0.0, soft_seconds: 0.0, low_seconds: 0.0, lowest_mbps: f64::MAX, late_seconds: 0.0, pauses: 0 };
        let (mut tick_sent, mut tick_delivered, mut was_draining) = (0.0, 0.0, false);
        let total = 9000usize;
        for step in 0..total {
            let t = step as f64 * STEP;
            if step % 200 == 0 {
                swing = 40e6 + random() * 100e6;
            }
            let stall = stalls.iter().find(|(at, long)| t >= *at && t < at + long).map(|(at, long)| at + long - t);
            let drop = drops.iter().find(|(from, to, _)| t >= *from && t < *to).map(|(_, _, cap)| *cap);
            let capacity = if stall.is_some() { 0.0 } else { drop.unwrap_or(swing) };
            let wire = if gate.draining() { 0.0 } else { f64::from(current) * 1.15 };
            queue_bits += wire * STEP;
            let delivered = queue_bits.min(capacity * STEP);
            queue_bits -= delivered;
            queue_bits = queue_bits.min(3_000_000.0 * 8.0);
            let flow = drop.unwrap_or(swing);
            let wait = queue_bits / flow + stall.unwrap_or(0.0);
            if wait > 0.04 { out.late_seconds += STEP; }
            tick_sent += wire * STEP;
            tick_delivered += delivered;
            let real_drop = drop.is_some() || drops.iter().any(|(from, to, _)| t >= *to && t < to + 2.0 && *from > 0.0);
            if f64::from(current) < f64::from(ceiling) * 0.75 {
                out.low_seconds += STEP;
                if !real_drop { out.soft_seconds += STEP; }
            }
            out.mean_mbps += f64::from(current) / 1e6 / total as f64;
            out.lowest_mbps = out.lowest_mbps.min(f64::from(current) / 1e6);
            if step % TICK != TICK - 1 {
                continue;
            }
            let now = start + Duration::from_secs_f64(t);
            let rtt = Duration::from_secs_f64(base + random() * 0.03 + wait);
            min_rtt = Some(min_rtt.map_or(rtt, |min| min.min(rtt)));
            let report = LinkReport {
                rtt,
                base_rtt: min_rtt.unwrap(),
                received_bps: Some((tick_delivered / 0.2) as u32),
                sent_bps: Some((tick_sent / 0.2) as u32),
            };
            let sent_bits = (tick_sent / 1.15) as u64;
            tick_sent = 0.0;
            tick_delivered = 0.0;
            let queue = estimate.update(Duration::from_secs_f64(0.2), &report);
            gate.update(now, queue, Some((report.queue(), now - rtt)));
            if gate.draining() && !was_draining { out.pauses += 1; }
            was_draining = gate.draining();
            let min = min_rtt.unwrap();
            let congested = match rules {
                Rules::ProbeJitter => rtt > min + Duration::from_millis(25) || report.congested(queue),
                Rules::Adaptive | Rules::Hold => report.congested(queue),
            };
            current = match rules {
                Rules::Hold => ceiling,
                Rules::ProbeJitter | Rules::Adaptive => rate
                    .brake(now, current, ceiling, Some(report), queue)
                    .unwrap_or_else(|| rate.update(now, current, ceiling, sent_bits, congested)),
            };
        }
        out
    }

    #[test]
    fn five_g_sim() {
        let jitter = five_g(Rules::ProbeJitter);
        let adaptive = five_g(Rules::Adaptive);
        let hold = five_g(Rules::Hold);
        println!("probe jitter: {jitter:?}\n    adaptive: {adaptive:?}\n        hold: {hold:?}");
        // Outside the two real drops the picture stays at full quality, and only those
        // drops pause the stream (one at each, and one failed jump back in the first).
        assert!(adaptive.soft_seconds < 2.0, "{adaptive:?}");
        assert!(adaptive.mean_mbps > 18.5, "{adaptive:?}");
        assert!(adaptive.pauses <= 3, "{adaptive:?}");
        assert!(adaptive.mean_mbps > jitter.mean_mbps + 3.0, "{jitter:?} vs {adaptive:?}");
        // Holding quality never lowers the rate; a real drop shows as pauses instead.
        assert_eq!(hold.low_seconds, 0.0);
        assert!(hold.pauses > adaptive.pauses);
    }
}

#[cfg(test)]
mod moving_screen_tests {
    use super::*;

    /// A small xorshift, so each run sees the same wobble.
    struct Wobble(u64);
    impl Wobble {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % 1_000_000) as f64 / 1_000_000.0
        }
    }

    /// Five minutes of host ticks. `capacity` is what the link carries; above it a router
    /// queue fills and the probes see it. Returns the lowest rate, the rate at the end, the
    /// longest queue and how often the stream paused.
    fn stream(capacity: f64, loss: f64, jitter_ms: f64, calm_bps: f64) -> (u32, u32, f64, u32) {
        let start = Instant::now();
        let mut wobble = Wobble(0x9e37_79b9_7f4a_7c15);
        let (mut abr, mut estimate, mut gate) = (StreamRate::default(), QueueEstimate::default(), DrainGate::default());
        let (mut rate, ceiling) = (20_000_000u32, 30_000_000u32);
        let (mut queued, mut last_sent, mut lowest, mut longest) = (0f64, 0f64, u32::MAX, 0f64);
        let (mut paused, mut pauses) = (false, 0);
        for tick in 0..1500u32 {
            let now = start + Duration::from_millis(200 * u64::from(tick));
            // A calm desktop, moving for a second every five (Alt+Tab, a scroll, a game menu).
            let video = if tick % 25 < 5 { f64::from(rate) } else { calm_bps.min(f64::from(rate)) };
            let sent = video * 1.15;
            let arriving = queued / 0.2 + sent;
            let carried = arriving.min(capacity);
            queued = (arriving - carried) * 0.2;
            longest = longest.max(queued / capacity);
            // The viewer's window doesn't line up with the host's: part of one tick is
            // counted in the next.
            let split = wobble.next();
            let received = (split * last_sent.min(capacity) + (1.0 - split) * carried) * (1.0 - loss * (0.5 + wobble.next()));
            last_sent = sent;
            let rtt = Duration::from_secs_f64(0.028 + queued / capacity + jitter_ms / 1000.0 * wobble.next());
            let report = LinkReport {
                rtt,
                base_rtt: Duration::from_millis(28),
                received_bps: Some(received.max(1.0) as u32),
                sent_bps: Some(sent as u32),
            };
            let queue = estimate.update(Duration::from_millis(200), &report);
            let pause = gate.update(now, queue, Some((report.queue(), now - rtt)));
            if pause {
                queued = 0.0;
            }
            pauses += u32::from(pause && !paused);
            paused = pause;
            rate = match abr.brake(now, rate, ceiling, Some(report), queue) {
                Some(rate) => rate,
                None => abr.update(now, rate, ceiling, (video * 0.2) as u64, report.congested(queue)),
            };
            lowest = lowest.min(rate);
        }
        (lowest, rate, longest, pauses)
    }

    #[test]
    fn packets_lost_on_an_unsteady_link_are_not_a_queue() {
        // The 2026-12-23 report: moving pictures, 3 to 12% loss, round trips swinging by 100 ms
        // and more, held at 1 Mbps with pauses on top.
        for loss in [0.03, 0.06, 0.12] {
            let (lowest, _, _, pauses) = stream(100e6, loss, 200.0, f64::MAX);
            println!("{loss} loss: {pauses} pauses in five minutes, lowest {lowest}");
            assert!(pauses <= 5, "{loss} loss: {pauses} pauses in five minutes");
        }
        assert!(stream(100e6, 0.03, 200.0, f64::MAX).0 >= SOFT_FLOOR);
    }

    #[test]
    fn a_calm_screen_that_starts_moving_keeps_its_rate_on_a_wobbly_link() {
        // The 7.2.0 screenshots: a direct link at 35 to 39 ms with 3% loss and a mostly calm
        // screen. One report at each start of motion read as a second of queue and cut the
        // stream to 1 Mbps, which drew 1080p in blocks.
        for (loss, jitter) in [(0.0, 60.0), (0.03, 40.0), (0.08, 40.0)] {
            let (lowest, ..) = stream(100e6, loss, jitter, 300_000.0);
            assert!(lowest >= SOFT_FLOOR, "{loss} loss, {jitter} ms jitter: fell to {lowest}");
        }
    }

    #[test]
    fn a_link_that_really_is_slow_still_brings_the_rate_down() {
        for capacity in [8e6, 3e6] {
            let (_, end, longest, _) = stream(capacity, 0.0, 10.0, 300_000.0);
            // It starts at the 30 Mbps ceiling, so ending under the link proves it came down.
            assert!(f64::from(end) <= capacity, "{capacity}: still sending {end}");
            assert!(longest < 1.5, "{capacity}: a {longest} s queue");
        }
    }
}

/// The real rate rules and viewer smoothing over Wi-Fi that carries less than the stream wants.
#[cfg(test)]
mod slow_wifi_tests {
    use super::*;
    use crate::{net::hybrid::raw::{DEEP_LOSS_PCT, Repair}, presenter::screen_sim::Rng};

    #[derive(Debug, Default)]
    struct Seen {
        hitches_per_min: f64,
        frozen_ms_per_min: f64,
        smoothing_ms: f64,
        /// Mean time a picture spends in the network.
        late_ms: f64,
        pauses_per_min: f64,
        mean_mbps: f64,
    }

    /// `speeds` is the range the link's speed moves in, `every` how long each speed lasts.
    fn watch(speeds: (f64, f64), every: f64, buffer_bytes: f64, seed: u64) -> Seen {
        watch_over(speeds, every, buffer_bytes, seed, 0.0, 0.0, 0.0)
    }

    /// `foreign` seconds of delay by other traffic start after 5 s and never end. The radio
    /// loses `loss` of all packets, three in a row on average. After 10 s the link carries
    /// only 3 Mbps for `dip` seconds.
    fn watch_over(speeds: (f64, f64), every: f64, buffer_bytes: f64, seed: u64, foreign: f64, loss: f64, dip: f64) -> Seen {
        const SECONDS: f64 = 60.0;
        const PACKET: f64 = 1188.0 * 8.0;
        const BASE: f64 = 0.012;
        const CEILING: u32 = 20_000_000;
        /// How often the viewer asks for the missing packets of a frame.
        const RESENDS: usize = 2;
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let steps: Vec<f64> = (0..(SECONDS / every) as usize + 400)
            .map(|_| speeds.0 * (speeds.1 / speeds.0).powf(rng.unit()))
            .collect();
        let speed = |t: f64| if t >= 10.0 && t < 10.0 + dip { 3e6 } else { steps[((t / every) as usize).min(steps.len() - 1)] };
        let start = Instant::now();
        let at = |t: f64| start + Duration::from_secs_f64(t);
        let (mut abr, mut estimate, mut gate, mut history, mut probe_loss) = (
            StreamRate::default(), QueueEstimate::default(), DrainGate::default(), SentHistory::default(), LossProbe::default(),
        );
        let (mut rate, mut free_at, mut paced_at) = (START_BITRATE_BPS, 0.0f64, 0.0f64);
        let (mut arrived, mut shown): (Vec<(f64, f64)>, Vec<(Instant, u64)>) = (vec![], vec![]);
        let (mut tick_video, mut lost, mut offered) = (0.0, 0.0f64, 0.0f64);
        let mut left: Vec<f64> = vec![];
        let (mut lossy_until, mut average_loss) = (0.0f64, 0.0f64);
        let (mut bad, mut radio) = (false, false);
        let mut paused_at = f64::MIN;
        let (mut draining, mut keyframe_from, mut pauses, mut last_whole) = (false, Some(0.0f64), 0u32, 0.0f64);
        let mut probes: Vec<(f64, f64)> = vec![];
        let (mut min_rtt, mut late, mut mean) = (f64::MAX, 0.0, 0.0);
        let mut was_foreign = false;
        let total = (SECONDS * 60.0) as usize;
        for n in 0..total {
            let t = n as f64 / 60.0;
            mean += f64::from(rate) / 1e6 / total as f64;
            let keyframe = keyframe_from.is_some_and(|from| t >= from);
            // The sender holds 12 frames; one more is refused and the stream needs a keyframe.
            if !draining && keyframe_from.is_none() && paced_at - t > 0.2 {
                keyframe_from = Some(t + 0.03);
            } else if !draining && (keyframe_from.is_none() || keyframe) {
                if keyframe {
                    paced_at = t;
                }
                keyframe_from = None;
                let bits = f64::from(rate) / 60.0 * if keyframe { 2.0 } else { 0.8 + 0.4 * rng.unit() };
                let data = (bits / (1124.0 * 8.0)).ceil();
                let repair = if t >= lossy_until { Repair::Light } else if radio && average_loss >= DEEP_LOSS_PCT { Repair::Deep } else { Repair::Lossy };
                let (count, spacing) = crate::net::hybrid::raw::plan(data as usize, repair, rate, (!keyframe).then_some(60));
                let (packets, spacing) = (count as f64, spacing.as_secs_f64());
                let mut missing = 0.0;
                let mut whole = t;
                for _ in 0..packets as usize {
                    paced_at = paced_at.max(t) + spacing;
                    offered += 1.0;
                    left.push(paced_at);
                    // Full buffer: the router drops it.
                    if (free_at - paced_at) * speed(paced_at) > buffer_bytes * 8.0 {
                        missing += 1.0;
                        lost += 1.0;
                        continue;
                    }
                    let begin = free_at.max(paced_at);
                    free_at = begin + PACKET / speed(begin);
                    bad = if bad { rng.unit() >= 1.0 / 3.0 } else { rng.unit() < loss / (1.0 - loss) / 3.0 };
                    if bad {
                        missing += 1.0;
                        lost += 1.0;
                        continue;
                    }
                    arrived.push((free_at + BASE / 2.0, PACKET));
                    whole = free_at;
                }
                tick_video += bits;
                // Too many gone for the repair packets: they are asked for and sent again.
                if missing > 0.0 {
                    lossy_until = t + 10.0;
                }
                // They wait in the same buffer, and may not fit either.
                let mut ask_at = whole + BASE;
                for _ in 0..RESENDS {
                    if missing <= packets - data {
                        break;
                    }
                    let mut again = 0.0;
                    for _ in 0..missing as usize {
                        left.push(ask_at);
                        if (free_at - ask_at) * speed(ask_at) > buffer_bytes * 8.0 {
                            again += 1.0;
                            continue;
                        }
                        let begin = free_at.max(ask_at);
                        free_at = begin + PACKET / speed(begin);
                        arrived.push((free_at + BASE / 2.0, PACKET));
                        whole = free_at;
                    }
                    (missing, ask_at) = (again, ask_at.max(whole) + BASE + 0.01);
                }
                if missing > packets - data {
                    // Given up: nothing can be drawn until the next keyframe.
                    keyframe_from = Some(ask_at);
                } else {
                    last_whole = last_whole.max(whole + BASE / 2.0);
                    late += last_whole - t;
                    shown.push((at(last_whole), (t * 1e6) as u64));
                }
            }
            if n % 12 != 11 {
                continue;
            }
            let tick = Duration::from_millis(200);
            let extra = if t >= 5.0 { foreign } else { 0.0 };
            probes.push((t, t + BASE + extra + (free_at - t).max(0.0)));
            let back = probes.iter().rev().find(|(_, back)| *back <= t).copied();
            let waiting = probes.iter().find(|(_, back)| *back > t).map_or(0.0, |(left, _)| t - left);
            let rtt = back.map_or(BASE, |(left, back)| back - left).max(waiting);
            min_rtt = min_rtt.min(rtt);
            history.push(at(t), tick, (left.iter().filter(|sent| **sent <= t).count() as f64 * PACKET) as u64);
            left.retain(|sent| *sent > t);
            let received: f64 = arrived.iter().filter(|(a, _)| *a > t - 0.2 && *a <= t).map(|(_, bits)| bits).sum();
            radio = probe_loss.radio_loss(at(t)) && t > paused_at + FULL_LINK_FOR.as_secs_f64();
            arrived.retain(|(a, _)| *a > t - 0.2);
            let report = LinkReport {
                rtt: Duration::from_secs_f64(rtt),
                base_rtt: Duration::from_secs_f64(min_rtt),
                received_bps: Some((received / 0.2) as u32).map(|bps| if radio { without_loss(bps, average_loss) } else { bps }),
                sent_bps: Some(history.rate(at(t), tick, Duration::from_secs_f64(min_rtt))),
            }.without_foreign_delay(gate.foreign_delay(at(t)));
            let is_foreign = !gate.foreign_delay(at(t)).is_zero();
            if is_foreign && !was_foreign {
                abr.forget_brakes();
            }
            was_foreign = is_foreign;
            let queue = estimate.update(tick, &report);
            let pause = gate.update(at(t), queue, back.map(|(left, back)| (Duration::from_secs_f64(back - left - min_rtt), at(left))));
            if pause && !draining {
                pauses += 1;
                paused_at = t;
                paced_at = t;
                left.clear();
            }
            if draining && !pause {
                keyframe_from = Some(t + 0.03);
            }
            draining = pause;
            let loss_pct = 100.0 * lost / offered.max(1.0);
            average_loss = steady_loss(average_loss, loss_pct);
            abr.note_sent(tick_video as u64, Some(report));
            let own_loss = if report.congested(queue) { 0.0 } else { loss_pct };
            let ceiling = probe_loss.cap(at(t), own_loss, rate, tick_video as u64).map_or(CEILING, |cap| cap.min(CEILING));
            let congested = loss_pct > 8.0 && !radio || report.congested(queue);
            rate = abr
                .brake(at(t), rate, ceiling, Some(report), queue)
                .unwrap_or_else(|| abr.update(at(t), rate, ceiling, tick_video as u64, congested));
            (tick_video, lost, offered) = (0.0, 0.0, 0.0);
        }
        let (hitches, delay) = crate::presenter::replay_playout(&shown, Duration::from_secs_f64(1.0 / 60.0));
        let minutes = SECONDS / 60.0;
        let frozen: f64 = shown.windows(2).map(|w| (w[1].0 - w[0].0).as_secs_f64() * 1000.0).filter(|gap| *gap > 42.0).sum();
        Seen {
            hitches_per_min: f64::from(hitches) / minutes,
            frozen_ms_per_min: frozen / minutes,
            smoothing_ms: delay.as_secs_f64() * 1000.0,
            late_ms: late * 1000.0 / shown.len() as f64,
            pauses_per_min: f64::from(pauses) / minutes,
            mean_mbps: mean,
        }
    }

    #[test]
    fn a_delay_by_other_traffic_does_not_cost_the_picture() {
        let seen = watch_over((40e6, 40e6), 1.5, 1_000_000.0, 1, 1.1, 0.0, 0.0);
        println!("1.1 s of foreign delay: {seen:?}");
        assert!(seen.mean_mbps > 12.0 && seen.pauses_per_min <= 2.0, "{seen:?}");
        // The same delay on a link that is really slow must not overfill it.
        // One minute alone swings between 130 and 450 ms late, so this is the mean of six.
        let slow: Vec<_> = (1..=6).map(|seed| watch_over((4e6, 4e6), 1.5, 1_000_000.0, seed, 1.1, 0.0, 0.0)).collect();
        println!("on a 4 Mbps link: {slow:?}");
        let mean = |f: fn(&Seen) -> f64| slow.iter().map(f).sum::<f64>() / slow.len() as f64;
        assert!(mean(|s| s.mean_mbps) < 5.5 && mean(|s| s.late_ms) < 400.0, "{slow:?}");
    }

    #[test]
    fn a_fast_line_keeps_its_picture_when_the_radio_loses_packets() {
        // The 2026-12-23 report. Reading 12% loss as a slow link gave 5.5 Mbps here.
        let seen = watch_over((60e6, 100e6), 1.5, 1_000_000.0, 1, 0.0, 0.12, 0.0);
        println!("12% radio loss: {seen:?}");
        assert!(seen.mean_mbps > 12.0 && seen.pauses_per_min == 0.0, "{seen:?}");
    }

    #[test]
    fn one_bad_second_does_not_cost_minutes_of_quality() {
        // Until 7.14.1 a 40 Mbps link stayed at 4 Mbps for the rest of the minute.
        for (dip, buffer) in [(1.0, 100_000.0), (2.0, 300_000.0)] {
            let seen = watch_over((40e6, 40e6), 1.5, buffer, 1, 0.0, 0.0, dip);
            println!("{dip} s at 3 Mbps: {seen:?}");
            assert!(seen.mean_mbps > 16.0, "{dip} s: {seen:?}");
        }
    }

    /// Run with --nocapture to see the numbers. Before 7.8 the small buffer gave 560 to 850
    /// stutters a minute at 1 Mbps: the repair packets of small frames outgrew the sender's pace.
    #[test]
    fn slow_wifi_keeps_a_stable_frame_rate() {
        let fast = watch((60e6, 60e6), 1.5, 100_000.0, 1);
        println!("60 Mbps: {fast:?}");
        assert!(fast.hitches_per_min == 0.0 && fast.pauses_per_min == 0.0 && fast.mean_mbps > 19.0, "{fast:?}");
        for (speeds, buffer, most) in [
            ((10e6, 10e6), 100_000.0, 120.0),
            ((5e6, 20e6), 1_000_000.0, 90.0),
            ((3e6, 10e6), 100_000.0, 100.0),
        ] {
            let seen = watch(speeds, 1.5, buffer, 1);
            println!("{speeds:?} {buffer}: {seen:?}");
            assert!(seen.hitches_per_min < most, "{speeds:?}, {buffer} byte buffer: {seen:?}");
            assert!(seen.mean_mbps > 1.5, "{speeds:?}, {buffer} byte buffer: {seen:?}");
        }
    }
}
