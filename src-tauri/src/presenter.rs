//! When the native viewers show each decoded frame, and which late ones they drop.
//!
//! [`Playout`] holds frames to the host's rhythm plus a buffer sized to the link's jitter.
//! [`Cadence`] decides what happens to frames that are late anyway: a stall, a repaired
//! loss or a decoder hiccup releases several at once.
//!
//! Up to 7.0.6 the viewers dropped every frame whose successor was already due, so a burst
//! of four became one jump of four frames, and Android lost one of any two frames that
//! reached the screen within one refresh (counted as "this device is slow"). [`Cadence`]
//! shows late frames on consecutive refreshes instead, keeps up to two frames of lag, and
//! works more off by dropping at most one frame in [`Cadence::SPREAD`]; on a 120 Hz panel
//! showing 60 FPS the spare refreshes catch up with no drop at all. Only a delay past
//! [`Cadence::MAX_LAG_US`] is cut at once. `tools/VmaxLowLatencyDecoder.kt` follows the
//! same rule; `screen_sim` replays the old and new rules over simulated links.
// Windows and Linux (native_client*.rs) and the simulations use this; other targets build it for the tests.
#![cfg_attr(not(any(windows, test)), allow(dead_code))]

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// The viewer's "Smoothest" choice: hide even a single long stall, for more delay.
pub(crate) static SMOOTHEST: AtomicBool = AtomicBool::new(false);

/// Adaptive playout buffer: maps the host's frame timestamps onto local time and
/// holds each frame until `host time + fastest transit + jitter buffer`.
pub(crate) struct Playout {
    pub(crate) origin: Instant,
    /// Lowest recent `arrival - sent` offset (µs), i.e. the fastest transit seen.
    pub(crate) base_us: Option<i64>,
    /// How late recent frames were relative to `base_us` (µs).
    lateness: [u32; Self::WINDOW],
    next: usize,
    filled: usize,
    /// Worst lateness in each of the last `LONG_SECONDS` seconds of host time, and which second it is.
    peaks: [u32; Self::LONG_SECONDS],
    peak_second: [u64; Self::LONG_SECONDS],
    /// Delay in use; follows `delay_us` gradually.
    applied_us: u32,
    /// Frames until the start of a stream is over.
    starting: u32,
    /// [`SMOOTHEST`], read again with every frame.
    pub(crate) smoothest: bool,
}

impl Playout {
    /// Links this steady play with no added delay, for the lowest latency.
    const CLEAN_US: u32 = 2_000;
    /// Most delay added on a bad link; beyond this the latency costs more than a hitch.
    /// A lost packet's resend lands 65 to 90 ms late on crowded 2.4 GHz Wi-Fi (`freezes_on_wifi`).
    pub(crate) const MAX_DELAY_US: u32 = 100_000;
    /// The same with [`SMOOTHEST`]: long enough for a second resend on a 100 ms link.
    const SMOOTHEST_US: u32 = 250_000;
    /// Frames remembered for the percentile: ~8 s at 60 FPS.
    const WINDOW: usize = 512;
    /// Stalls are counted per second of host time, so 120 FPS sees the same ones as 60.
    const SECONDS: usize = 8;
    /// [`SMOOTHEST`] remembers them longer.
    const LONG_SECONDS: usize = 30;
    /// Consecutive late frames that mean the path itself got slower.
    const MOVED: usize = 64;
    /// Occasional lateness under half a 60 Hz frame is not visible, so it earns no delay.
    const VISIBLE_US: u32 = 8_000;
    /// The next stall is often a little longer than the last ones.
    const MARGIN_US: u32 = 8_000;
    /// A stream's first frames (2 s at 60 FPS) take every stall seriously and build the buffer
    /// quickly: waiting for a second one cost 10 hitches at every start on crowded 2.4 GHz, now 4.
    const START: u32 = 120;

    pub(crate) fn new() -> Self {
        Self {
            origin: Instant::now(),
            base_us: None,
            lateness: [0; Self::WINDOW],
            next: 0,
            filled: 0,
            peaks: [0; Self::LONG_SECONDS],
            peak_second: [u64::MAX; Self::LONG_SECONDS],
            applied_us: 0,
            starting: Self::START,
            smoothest: SMOOTHEST.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn now_us(&self, at: Instant) -> i64 {
        at.saturating_duration_since(self.origin).as_micros() as i64
    }

    pub(crate) fn observe(&mut self, arrival: Instant, sent_us: u64) {
        let offset = self.now_us(arrival) - sent_us as i64;
        let base = match self.base_us {
            // A new stream or a clock jump of over a second starts over.
            Some(base) if offset >= base && offset - base < 1_000_000 => {
                // Creep up so sender clock drift cannot leave every frame "late".
                base + ((offset - base) / 512).max(1)
            }
            _ => offset,
        };
        self.base_us = Some(base);
        let late = (offset - base).clamp(0, i64::from(u32::MAX)) as u32;
        self.lateness[self.next] = late;
        self.next = (self.next + 1) % self.lateness.len();
        self.filled = (self.filled + 1).min(self.lateness.len());
        self.starting = self.starting.saturating_sub(1);
        let second = sent_us / 1_000_000;
        let slot = (second % Self::LONG_SECONDS as u64) as usize;
        if self.peak_second[slot] != second {
            self.peak_second[slot] = second;
            self.peaks[slot] = 0;
        }
        self.peaks[slot] = self.peaks[slot].max(late);

        // A handover or relay switch makes every frame late by the same amount. That is the
        // new normal, not jitter; creeping up to it would leave seconds without smoothing.
        if self.next % Self::MOVED == 0 && self.filled >= Self::MOVED {
            let start = (self.next + Self::WINDOW - Self::MOVED) % Self::WINDOW;
            let moved = self.lateness[start..start + Self::MOVED].iter().copied().min().unwrap_or(0);
            if moved > 4_000 {
                self.base_us = Some(base + i64::from(moved));
                for late in self.lateness.iter_mut().chain(&mut self.peaks) {
                    *late = late.saturating_sub(moved);
                }
                self.applied_us = self.applied_us.saturating_sub(moved);
            }
        }
    }

    /// `delay_us`, approached a little per frame: a jump of a whole frame would itself hold
    /// or skip a picture. Call once per frame.
    pub(crate) fn next_delay(&mut self) -> u32 {
        let target = self.delay_us();
        let step = if self.starting > 0 || self.smoothest { 4_000 } else { 1_000 };
        self.applied_us = if target > self.applied_us {
            (self.applied_us + step).min(target)
        } else {
            self.applied_us.saturating_sub(50).max(target)
        };
        self.applied_us
    }

    /// Buffer to add: the 95th-percentile lateness, zero on a clean link. Wi-Fi stalls
    /// hit too few frames to move a percentile but each is a visible hitch, so the buffer
    /// also covers stalls seen in two of the last ~8 seconds. Against half of them, that and the
    /// 100 ms limit left 16 hitches a minute instead of 34 on simulated 5G and 29 instead of 50
    /// on crowded 2.4 GHz, for 13 to 20 ms more delay there and none on a clean link.
    /// A single stall still costs nothing.
    pub(crate) fn delay_us(&self) -> u32 {
        if self.smoothest {
            let worst = self.worst_two(Self::LONG_SECONDS)[0];
            return if worst > Self::VISIBLE_US { (worst + Self::MARGIN_US).min(Self::SMOOTHEST_US) } else { 0 };
        }
        if self.starting > 0 && self.filled >= 4 {
            let worst = self.lateness[..self.filled].iter().copied().max().unwrap_or(0);
            if worst > Self::VISIBLE_US {
                return worst.min(Self::MAX_DELAY_US);
            }
        }
        if self.filled < 16 {
            return 0;
        }
        let mut sorted = self.lateness;
        let recent = &mut sorted[..self.filled];
        recent.sort_unstable();
        let p95 = recent[(self.filled * 95).div_ceil(100) - 1];
        let recurring = self.worst_two(Self::SECONDS)[1];
        if recurring > Self::VISIBLE_US {
            return (recurring + Self::MARGIN_US).min(Self::MAX_DELAY_US);
        }
        if p95 <= Self::CLEAN_US { 0 } else { p95.min(Self::MAX_DELAY_US) }
    }

    /// The two worst peaks of the last `seconds` seconds, worst first.
    fn worst_two(&self, seconds: usize) -> [u32; 2] {
        let known = || self.peak_second.iter().zip(&self.peaks).filter(|(second, _)| **second != u64::MAX);
        let newest = known().map(|(second, _)| *second).max().unwrap_or(0);
        known().filter(|(second, _)| **second + seconds as u64 > newest).fold([0, 0], |[first, next], (_, &peak)| {
            if peak > first { [peak, first] } else { [first, next.max(peak)] }
        })
    }

    /// How long until a frame sent at `sent_us` is due, or `None` if it is due now.
    pub(crate) fn wait(&self, sent_us: u64, delay_us: u32) -> Option<Duration> {
        let left = self.due_us(sent_us, delay_us)? - self.now_us(Instant::now());
        (left > 0).then(|| Duration::from_micros(left.min(i64::from(Self::SMOOTHEST_US)) as u64))
    }

    /// When a frame sent at `sent_us` is due, in µs since `origin`.
    pub(crate) fn due_us(&self, sent_us: u64, delay_us: u32) -> Option<i64> {
        Some(sent_us as i64 + self.base_us? + i64::from(delay_us))
    }

    /// How far past its due time a frame sent at `sent_us` is now (0 if not due yet).
    pub(crate) fn lag_us(&self, sent_us: u64, delay_us: u32) -> i64 {
        self.due_us(sent_us, delay_us).map_or(0, |due| (self.now_us(Instant::now()) - due).max(0))
    }
}

/// Replays decoder hand-offs `(arrival, host µs)` through `Playout` the way `play`
/// does. Returns visible hitches (over 1.5 frame intervals) and the mean added delay.
#[cfg(test)]
pub(crate) fn replay_playout(frames: &[(Instant, u64)], interval: Duration) -> (u32, Duration) {
    let mut playout = Playout { origin: frames[0].0, ..Playout::new() };
    let (mut shown, mut hitches, mut total) = (None, 0, 0);
    for (index, &(arrival, sent_us)) in frames.iter().enumerate() {
        let delay = playout.next_delay();
        let due = |playout: &Playout, sent: u64| {
            playout.base_us.map_or(0, |base| sent as i64 + base + i64::from(delay))
        };
        let at = playout.now_us(arrival).max(due(&playout, sent_us)).max(shown.unwrap_or(0));
        total += at - playout.now_us(arrival);
        // `behind` in `play`: the next frame is here and due, so this one is never shown.
        let skipped = frames
            .get(index + 1)
            .is_some_and(|&(next, sent)| playout.now_us(next) <= at && due(&playout, sent) <= at);
        playout.observe(arrival, sent_us);
        if skipped {
            continue;
        }
        if shown.is_some_and(|last| at - last > interval.as_micros() as i64 * 3 / 2) {
            hitches += 1;
        }
        shown = Some(at);
    }
    (hitches, Duration::from_micros(total as u64 / frames.len() as u64))
}


/// Decides whether a late frame is dropped so the picture catches up.
#[derive(Debug)]
pub(crate) struct Cadence {
    /// Frames shown since the last drop.
    since_drop: u32,
}

impl Default for Cadence {
    fn default() -> Self {
        Self { since_drop: Self::SPREAD }
    }
}

impl Cadence {
    /// While behind, at most one frame in this many is dropped: single steps of one frame
    /// spread out are less visible than one jump of several.
    pub(crate) const SPREAD: u32 = 4;
    /// Beyond this the delay costs more than a jump, so every late frame with a newer one
    /// waiting is dropped.
    pub(crate) const MAX_LAG_US: i64 = 100_000;

    /// `lag_us`: how long after its due time this frame would reach the screen.
    /// `interval_us`: the stream's frame interval. `newer_ready`: a newer frame is decoded
    /// or queued, so dropping this one never leaves an old picture up.
    ///
    /// Up to two frames of lag are kept rather than dropped: decode times that straddle a
    /// refresh otherwise cost a skip every time they do (see `screen_sim`). A faster panel
    /// works that lag off by itself, showing frames on its spare refreshes.
    pub(crate) fn drop_late(&mut self, lag_us: i64, interval_us: i64, newer_ready: bool) -> bool {
        let drop = newer_ready
            && (lag_us > Self::MAX_LAG_US || (lag_us > 2 * interval_us && self.since_drop + 1 >= Self::SPREAD));
        self.since_drop = if drop { 0 } else { self.since_drop.saturating_add(1) };
        drop
    }
}

/// Shortest recent gap between host timestamps; a lost frame only makes one gap longer.
pub(crate) fn frame_interval(current_us: i64, previous: Option<u64>, sent_us: u64) -> i64 {
    match previous.map(|previous| sent_us.wrapping_sub(previous) as i64) {
        Some(gap @ 1..=200_000) => gap.min(current_us + current_us / 64),
        _ => current_us,
    }
}

/// [`Playout`] and [`Cadence`] for a viewer whose sink draws whatever it was handed last
/// (GTK on Linux): nothing there waits for a refresh, so late frames are spaced out here.
pub(crate) struct Pace {
    pub(crate) playout: Playout,
    cadence: Cadence,
    interval_us: i64,
    previous_sent: Option<u64>,
    /// When the last frame meant to be seen was released, in µs since `playout.origin`.
    released_us: i64,
}

impl Pace {
    pub(crate) fn new() -> Self {
        Self { playout: Playout::new(), cadence: Cadence::default(), interval_us: 16_667, previous_sent: None, released_us: 0 }
    }

    /// How long to hold a frame that arrived at `arrival` before decoding it.
    /// `next_sent` is the host time of the frame waiting behind it.
    pub(crate) fn hold(&mut self, now: Instant, arrival: Instant, sent_us: u64, next_sent: Option<u64>) -> Duration {
        self.playout.observe(arrival, sent_us);
        self.playout.smoothest = SMOOTHEST.load(Ordering::Relaxed);
        let delay = self.playout.next_delay();
        self.interval_us = frame_interval(self.interval_us, self.previous_sent.replace(sent_us), sent_us);
        let now = self.playout.now_us(now);
        let due = self.playout.due_us(sent_us, delay).unwrap_or(now);
        let ready = due.max(now);
        // Three quarters of a frame apart: late frames stay separate pictures and still catch up.
        let slot = ready.max(self.released_us + self.interval_us * 3 / 4);
        let newer_due = next_sent
            .and_then(|next| self.playout.due_us(next, delay))
            .is_some_and(|next| next <= slot);
        // A dropped frame is decoded for its references and replaced before it is drawn.
        let release = if self.cadence.drop_late(slot - due, self.interval_us, newer_due) {
            ready
        } else {
            self.released_us = slot;
            slot
        };
        let longest = i64::from(Playout::SMOOTHEST_US) + self.interval_us;
        Duration::from_micros((release - now).clamp(0, longest) as u64)
    }
}

#[cfg(test)]
mod playout_tests {
    use super::*;

    #[test]
    fn clean_link_adds_no_delay_and_jittery_link_is_buffered() {
        let mut clean = Playout::new();
        let start = clean.origin;
        for i in 0..64u64 {
            clean.observe(start + Duration::from_micros(i * 16_667 + 500), i * 16_667);
        }
        assert_eq!(clean.delay_us(), 0);

        // Start in the past so the simulated second of frames has already happened.
        let mut bad = Playout { origin: Instant::now() - Duration::from_secs(2), ..Playout::new() };
        let start = bad.origin;
        for i in 0..64u64 {
            let late = if i % 4 == 0 { 25_000 } else { 0 };
            bad.observe(start + Duration::from_micros(i * 16_667 + late), i * 16_667);
        }
        let delay = bad.delay_us();
        assert!((20_000..=Playout::MAX_DELAY_US).contains(&delay), "{delay}");

        // A frame far in the past is due now; one sent "now" waits about the buffer.
        assert!(bad.wait(0, delay).is_none());
        let sent_now = (bad.now_us(Instant::now()) - bad.base_us.unwrap()) as u64;
        assert!(bad.wait(sent_now, delay).is_some_and(|wait| wait.as_micros() as u32 <= delay));
    }

    #[test]
    fn recurring_stalls_are_hidden_and_a_single_one_costs_no_latency() {
        let interval = Duration::from_micros(16_667);
        let start = Instant::now();
        // Every `period` frames the radio holds packets for 25 ms.
        let replay = |period: u64| {
            let frames: Vec<_> = (0..1_800u64)
                .map(|i| {
                    let stalled = 25_000u64.saturating_sub(i % period * 16_667);
                    let late = if i >= period { stalled } else { 0 };
                    (start + Duration::from_micros(i * 16_667 + late), i * 16_667)
                })
                .collect();
            replay_playout(&frames, interval)
        };
        let (hitches, _) = replay(60);
        assert!(hitches <= 8, "{hitches} hitches: only the first stalls may show");
        let (_, delay) = replay(1_000);
        assert!(delay < Duration::from_millis(1), "{delay:?}");
    }

    #[test]
    fn a_stream_that_starts_on_bad_wifi_is_smooth_within_moments() {
        let start = Instant::now();
        // From the tenth frame on, the radio holds packets for 45 ms three times a second.
        let frames: Vec<_> = (0..120u64)
            .map(|i| {
                let late = if i < 10 { 0 } else { 45_000u64.saturating_sub((i - 10) % 20 * 16_667) };
                (start + Duration::from_micros(i * 16_667 + late), i * 16_667)
            })
            .collect();
        let (hitches, _) = replay_playout(&frames, Duration::from_micros(16_667));
        assert!(hitches <= 1, "{hitches} hitches: only the first stall may show");
    }

    #[test]
    fn smoothest_covers_a_single_long_stall_and_a_clean_link_stays_fast() {
        let start = Instant::now();
        let delay = |smoothest, stall: u64| {
            let mut playout = Playout { origin: start, smoothest, ..Playout::new() };
            // 20 s with one stall after 5 s.
            for i in 0..1_200u64 {
                let late = if i == 300 { stall } else { 0 };
                playout.observe(start + Duration::from_micros(i * 16_667 + late), i * 16_667);
                playout.next_delay();
            }
            playout.next_delay()
        };
        assert!((150_000..=250_000).contains(&delay(true, 150_000)));
        assert!(delay(false, 150_000) < 20_000);
        assert_eq!(delay(true, 0), 0);
    }

    #[test]
    fn stalls_are_hidden_at_120_fps_too() {
        let interval = Duration::from_micros(8_333);
        let start = Instant::now();
        let frames: Vec<_> = (0..7_200u64)
            .map(|i| {
                let sent = i * 8_333;
                // A 30 ms stall in four of every five seconds.
                let into_second = sent % 1_000_000;
                let late = if sent / 1_000_000 % 5 != 0 { 30_000u64.saturating_sub(into_second) } else { 0 };
                (start + Duration::from_micros(sent + late), sent)
            })
            .collect();
        let (hitches, _) = replay_playout(&frames, interval);
        assert!(hitches <= 12, "{hitches} hitches in 60 s");
    }

    #[test]
    fn a_slower_path_after_a_handover_is_smoothed_again_within_seconds() {
        let interval = Duration::from_micros(16_667);
        let start = Instant::now();
        let mut noise = 7u64;
        let frames: Vec<_> = (0..1_800u64)
            .map(|i| {
                noise = noise.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let jitter = (noise >> 33) % 10_000;
                // Mobile handover at 5 s: 80 ms more one-way delay, and it stays.
                let path = if i >= 300 { 80_000 } else { 0 };
                (start + Duration::from_micros(i * 16_667 + path + jitter), i * 16_667)
            })
            .collect();
        let (settled, _) = replay_playout(&frames[..300], interval);
        let (total, _) = replay_playout(&frames, interval);
        assert!(total <= settled + 12, "{total} hitches, {settled} before the handover");
    }

    #[test]
    fn huge_clock_jump_resets_the_base() {
        let mut playout = Playout::new();
        let start = playout.origin;
        playout.observe(start + Duration::from_millis(10), 0);
        playout.observe(start + Duration::from_secs(5), 16_667);
        assert!(playout.lateness[1] == 0);
    }
}


#[cfg(test)]
mod cadence_tests {
    use super::*;

    #[test]
    fn on_time_frames_and_the_newest_frame_are_never_dropped() {
        let mut cadence = Cadence::default();
        assert!(!cadence.drop_late(0, 16_667, true));
        assert!(!cadence.drop_late(33_000, 16_667, true));
        // Nothing newer: dropping would leave an old picture on screen.
        assert!(!cadence.drop_late(500_000, 16_667, false));
    }

    #[test]
    fn a_late_run_drops_one_frame_in_four() {
        let mut cadence = Cadence::default();
        let drops: Vec<bool> = (0..12).map(|_| cadence.drop_late(40_000, 16_667, true)).collect();
        assert_eq!(drops.iter().filter(|drop| **drop).count(), 3, "{drops:?}");
        assert!(drops.windows(2).all(|pair| !(pair[0] && pair[1])), "{drops:?}");
    }

    #[test]
    fn a_long_delay_is_cut_at_once() {
        let mut cadence = Cadence::default();
        assert!((0..4).all(|_| cadence.drop_late(Cadence::MAX_LAG_US + 1, 16_667, true)));
    }
}

/// Replays frames through a modelled link, decoder and display, so the presentation rules
/// can be compared. Run with `cargo test --lib screen_sim -- --ignored --nocapture`.
#[cfg(test)]
pub(crate) mod screen_sim {
    use super::*;

    pub(crate) struct Rng(pub(crate) u64);

    impl Rng {
        pub(crate) fn unit(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }

        pub(crate) fn exp(&mut self, mean: f64) -> f64 {
            -mean * (1.0 - self.unit()).ln()
        }
    }

    /// One direction of a path, all times in µs.
    #[derive(Clone, Default)]
    pub(crate) struct Link {
        pub(crate) name: &'static str,
        pub(crate) one_way: f64,
        /// Mean of the random extra delay on each packet.
        pub(crate) jitter: f64,
        /// Size of the slow swings in delay a mobile link has.
        pub(crate) swing: f64,
        /// Mean time between radio stalls that hold packets and release them together.
        pub(crate) stall_every: f64,
        pub(crate) stall_len: (f64, f64),
        /// Packet loss, lost in runs of `burst` packets on average.
        pub(crate) loss: f64,
        pub(crate) burst: f64,
        /// Stretches of heavy loss (a 5G cell edge): mean gap, length, loss inside.
        pub(crate) outage_every: f64,
        pub(crate) outage_len: f64,
        pub(crate) outage_loss: f64,
    }

    pub(crate) fn links() -> Vec<Link> {
        let base = Link {
            name: "",
            one_way: 3_000.0,
            jitter: 500.0,
            swing: 0.0,
            stall_every: 0.0,
            stall_len: (0.0, 0.0),
            loss: 0.0,
            burst: 1.0,
            outage_every: 0.0,
            outage_len: 0.0,
            outage_loss: 0.0,
        };
        vec![
            Link { name: "clean 5 GHz Wi-Fi", loss: 0.001, ..base.clone() },
            // The phone's report: 34 ms ping, frames arriving in bursts, short heavy loss.
            Link {
                name: "bad Wi-Fi, 34 ms",
                one_way: 17_000.0,
                jitter: 4_000.0,
                stall_every: 1_500_000.0,
                stall_len: (20_000.0, 50_000.0),
                loss: 0.01,
                burst: 3.0,
                outage_every: 15_000_000.0,
                outage_len: 3_000_000.0,
                outage_loss: 0.07,
                ..base.clone()
            },
            Link {
                name: "crowded 2.4 GHz",
                one_way: 5_000.0,
                jitter: 8_000.0,
                stall_every: 700_000.0,
                stall_len: (30_000.0, 50_000.0),
                loss: 0.05,
                burst: 4.0,
                ..base.clone()
            },
            Link {
                name: "5G, 34 ms",
                one_way: 17_000.0,
                jitter: 3_000.0,
                swing: 30_000.0,
                stall_every: 4_000_000.0,
                stall_len: (40_000.0, 80_000.0),
                loss: 0.005,
                burst: 2.0,
                outage_every: 20_000_000.0,
                outage_len: 3_000_000.0,
                outage_loss: 0.07,
                ..base
            },
        ]
    }

    pub(crate) struct Channel {
        stall: (f64, f64),
        outage: (f64, f64),
        bad: bool,
        swing_at: f64,
        swing: (f64, f64),
    }

    impl Channel {
        pub(crate) fn new() -> Self {
            Self { stall: (0.0, 0.0), outage: (0.0, 0.0), bad: false, swing_at: 0.0, swing: (0.0, 0.0) }
        }

        /// Arrival of a packet that leaves at `at`, or `None` when it is lost.
        /// Packets must be offered in departure order.
        pub(crate) fn carry(&mut self, link: &Link, at: f64, rng: &mut Rng) -> Option<f64> {
            if link.outage_every > 0.0 {
                while at >= self.outage.1 {
                    let start = self.outage.1 + rng.exp(link.outage_every);
                    self.outage = (start, start + link.outage_len);
                }
            }
            let loss = if at >= self.outage.0 { link.outage_loss.max(link.loss) } else { link.loss };
            // Two-state loss: runs of `burst` packets on average, `loss` of them overall.
            let leave_bad = 1.0 / link.burst.max(1.0);
            let enter_bad = (loss * leave_bad / (1.0 - loss).max(1e-9)).min(1.0);
            self.bad = if self.bad { rng.unit() >= leave_bad } else { rng.unit() < enter_bad };
            if self.bad {
                return None;
            }
            let mut depart = at;
            if link.stall_every > 0.0 {
                while at >= self.stall.1 {
                    let start = self.stall.1 + rng.exp(link.stall_every);
                    let length = link.stall_len.0 + (link.stall_len.1 - link.stall_len.0) * rng.unit();
                    self.stall = (start, start + length);
                }
                if at >= self.stall.0 {
                    depart = self.stall.1;
                }
            }
            // Slow swings: a new level every second or so, reached gradually.
            if link.swing > 0.0 && at >= self.swing_at {
                self.swing = (self.current_swing(at), link.swing * rng.unit());
                self.swing_at = at + 1_000_000.0 * (0.5 + rng.unit());
            }
            let swing = if link.swing > 0.0 { self.current_swing(at) } else { 0.0 };
            Some(depart + link.one_way + swing + rng.exp(link.jitter))
        }

        fn current_swing(&self, at: f64) -> f64 {
            let left = ((self.swing_at - at) / 1_000_000.0).clamp(0.0, 1.0);
            self.swing.1 + (self.swing.0 - self.swing.1) * left
        }
    }

    /// A frame handed to the decoder: its host timestamp and when it arrived whole and in order.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Arrival {
        pub(crate) sent: u64,
        pub(crate) at: i64,
    }

    #[derive(Debug, Default)]
    pub(crate) struct Net {
        pub(crate) sent: u32,
        pub(crate) delivered: u32,
        pub(crate) resent_frames: u32,
        pub(crate) keyframes: u32,
        /// Time spent waiting for a keyframe after a frame could not be repaired.
        pub(crate) recovering_us: f64,
        pub(crate) recoveries: u32,
    }

    /// Frames over `link`: Reed-Solomon groups of 16 with 4 repair packets, resends while they
    /// can arrive in time and a keyframe otherwise, like `net/hybrid/raw.rs`.
    pub(crate) fn network(link: &Link, seconds: u32, fps: u32, mbps: f64, max_lost_frames: u32, seed: u64) -> (Vec<Arrival>, Net) {
        const GROUP: usize = 16;
        const PARITY: usize = 4;
        const BODY: f64 = 1_124.0;
        let mut rng = Rng(seed);
        let mut down = Channel::new();
        let mut up = Channel::new();
        let interval = 1e6 / f64::from(fps);
        let rtt = 2.0 * link.one_way;
        let retry = rtt * 1.25 + 10_000.0;
        let hold = (rtt * 2.5 + 40_000.0).clamp(60_000.0, 300_000.0);
        let mut net = Net::default();
        let mut out = Vec::new();
        let mut released = f64::MIN;
        // After giving up: (keyframe request reaching the host, last good picture).
        let mut recovering: Option<(f64, f64)> = None;
        let mut keyframe_at = Some(0u32);
        let mut missing_run = 0u32;
        let total = seconds * fps;
        for id in 0..total {
            let sent = f64::from(id) * interval;
            let keyframe = keyframe_at.is_some_and(|at| at <= id);
            if keyframe {
                keyframe_at = None;
            }
            net.keyframes += u32::from(keyframe);
            net.sent += 1;
            let bytes = mbps * 1e6 / 8.0 / f64::from(fps) * if keyframe { 4.0 } else { 0.8 };
            let data = ((bytes / BODY).ceil() as usize).max(1);
            let groups = data.div_ceil(GROUP);
            let packets = data + groups * PARITY;
            // Arrivals per group; the pacer spreads a frame over about half an interval.
            let mut arrived: Vec<Vec<f64>> = vec![vec![]; groups];
            let mut count = 0;
            for packet in 0..packets {
                let depart = sent + interval / 2.0 * packet as f64 / packets as f64;
                if let Some(at) = down.carry(link, depart, &mut rng) {
                    arrived[packet % groups].push(at);
                    count += 1;
                }
            }
            let last_departure = sent + interval / 2.0;
            let mut complete = 0.0f64;
            let mut lossy = false;
            for (group, times) in arrived.iter_mut().enumerate() {
                let need = (data - group * GROUP).min(GROUP);
                times.sort_by(f64::total_cmp);
                if times.len() >= need {
                    complete = complete.max(times[need - 1]);
                } else {
                    lossy = true;
                }
            }
            missing_run = if count == 0 { missing_run + 1 } else { 0 };
            let mut ok = !lossy;
            if lossy {
                // Noticed when later packets overtake, then resent until it is too late.
                net.resent_frames += 1;
                let noticed = last_departure + link.one_way + 4_000.0;
                let mut ask = noticed;
                while ask - noticed <= hold && missing_run <= max_lost_frames {
                    let reply = up.carry(link, ask, &mut rng).and_then(|at| {
                        // The missing packets come back paced; all of them must make it.
                        let mut last = at;
                        for _ in 0..(packets / 4).max(1) {
                            last = last.max(down.carry(link, at, &mut rng)?);
                        }
                        Some(last)
                    });
                    if let Some(at) = reply.filter(|at| at - noticed <= hold) {
                        complete = complete.max(at);
                        ok = true;
                        break;
                    }
                    ask += retry;
                }
            }
            if !ok || recovering.is_some_and(|(asked, _)| !(keyframe && sent >= asked)) {
                if !ok && (recovering.is_none() || keyframe) {
                    // Give up (or the keyframe itself was lost): ask the host for a keyframe.
                    let gave_up = last_departure + link.one_way + if missing_run > max_lost_frames { 4_000.0 } else { hold };
                    let asked = up.carry(link, gave_up, &mut rng).unwrap_or(gave_up + rtt * 1.5);
                    let next = (((asked + 8_000.0) / interval).ceil() as u32).max(id + 1);
                    keyframe_at = Some(keyframe_at.map_or(next, |at| at.min(next)));
                    if recovering.is_none() {
                        net.recoveries += 1;
                    }
                    let frozen = recovering.map_or(released, |(_, frozen)| frozen);
                    recovering = Some((asked, frozen));
                }
                continue;
            }
            released = released.max(complete);
            if let Some((_, frozen)) = recovering.take() {
                net.recovering_us += released - frozen;
            }
            out.push(Arrival { sent: sent as u64, at: released as i64 });
            net.delivered += 1;
        }
        (out, net)
    }

    /// A hardware decoder: `latency` from input to output, at most one output per `gap`.
    pub(crate) fn decode(frames: &[Arrival], latency: f64, spread: f64, gap: f64, seed: u64) -> Vec<Arrival> {
        let mut rng = Rng(seed);
        let mut last = f64::MIN;
        frames
            .iter()
            .map(|frame| {
                last = (frame.at as f64 + latency + rng.exp(spread)).max(last + gap);
                Arrival { sent: frame.sent, at: last as i64 }
            })
            .collect()
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) enum Rule {
        /// 7.0.6 on Windows: drop a frame whenever the next one is already due.
        SkipToNewest,
        /// 7.0.6 on Android: release on time or at once; SurfaceFlinger keeps only the
        /// newest buffer for each refresh.
        AndroidRelease,
        /// [`Cadence`]: late frames on consecutive refreshes, one drop in four to catch up.
        Cadence,
        /// The same with [`SMOOTHEST`].
        Smoothest,
        /// The same with the 50 ms Android had up to 8.1.
        Cadence50,
        /// 7.4.0 on Linux: every frame at once; the sink draws the newest at each refresh.
        LinuxNow,
        /// [`Pace`] in front of the same sink.
        LinuxPace,
    }

    #[derive(Debug, Default)]
    pub(crate) struct Screen {
        pub(crate) decoded: usize,
        pub(crate) shown: usize,
        /// Times a picture stayed up for more than 1.5 frame intervals.
        pub(crate) freezes: usize,
        /// Times the picture skipped ahead by more than 1.5 frame intervals.
        pub(crate) jumps: usize,
        /// Visible stutters: a freeze or a jump, counted once per refresh.
        pub(crate) stutters: usize,
        /// Standard deviation of (screen interval - host interval), µs.
        pub(crate) pacing: f64,
        /// Mean time from decoded to on screen, µs.
        pub(crate) wait: f64,
        /// Mean time from sent to on screen, µs.
        pub(crate) latency: f64,
        pub(crate) longest_freeze: i64,
    }

    /// Shows decoded frames on a display refreshing every `refresh` µs under `rule`.
    pub(crate) fn screen(frames: &[Arrival], interval: i64, refresh: i64, rule: Rule) -> Screen {
        // A buffer must reach the compositor this long before the refresh that shows it.
        const LATCH: i64 = 2_000;
        let origin = Instant::now();
        let at = |us: i64| origin + Duration::from_micros(us.max(0) as u64);
        let vsync_after = |t: i64| (t + refresh - 1).div_euclid(refresh) * refresh;
        let mut playout = Playout { origin, smoothest: rule == Rule::Smoothest, ..Playout::new() };
        let mut cadence = Cadence::default();
        let mut pace = Pace { playout: Playout { origin, ..Playout::new() }, ..Pace::new() };
        let mut free_at = 0i64;
        // (on screen, host time, decoded)
        let mut shown: Vec<(i64, u64, i64)> = Vec::new();
        // Android: buffers handed to SurfaceFlinger, (wanted time, handed at, host time, decoded).
        let mut queued: Vec<(i64, i64, u64, i64)> = Vec::new();
        let offset = 10 * refresh;
        let frames: Vec<Arrival> = frames.iter().map(|f| Arrival { sent: f.sent, at: f.at + offset }).collect();
        let mut last_vsync = i64::MIN;
        let mut flushed_to = 0i64;
        // SurfaceFlinger: at each refresh show the newest due buffer, drop older due ones.
        let mut flush = |until: i64, queued: &mut Vec<(i64, i64, u64, i64)>, shown: &mut Vec<(i64, u64, i64)>, flushed_to: &mut i64| {
            let mut vsync = vsync_after(*flushed_to + 1);
            while vsync <= until {
                let due: Vec<usize> = (0..queued.len())
                    .filter(|&i| queued[i].1 + LATCH <= vsync && queued[i].0 <= vsync + refresh / 2)
                    .collect();
                if let Some(&newest) = due.iter().max_by_key(|&&i| queued[i].2) {
                    shown.push((vsync, queued[newest].2, queued[newest].3));
                }
                for &i in due.iter().rev() {
                    queued.remove(i);
                }
                *flushed_to = vsync;
                vsync += refresh;
            }
        };
        for (index, frame) in frames.iter().enumerate() {
            let now = frame.at;
            playout.observe(at(now), frame.sent);
            let delay = playout.next_delay();
            // Android schedules at most three frames ahead.
            let delay = if rule == Rule::AndroidRelease { delay.min((3 * interval) as u32) } else if rule == Rule::Cadence50 { delay.min((3 * interval).min(50_000) as u32) } else { delay };
            let due = playout.due_us(frame.sent, delay).unwrap_or(now);
            match rule {
                Rule::AndroidRelease => {
                    flush(now, &mut queued, &mut shown, &mut flushed_to);
                    let scheduled = queued.iter().filter(|q| q.0 > q.1).count();
                    if due - now > 1_500 && due - now <= i64::from(Playout::MAX_DELAY_US) + 1_500 && scheduled < 3 {
                        queued.push((due, now, frame.sent, frame.at));
                    } else {
                        // Released by the render handler right away with the current time.
                        queued.push((now + 300, now + 300, frame.sent, frame.at));
                    }
                }
                Rule::LinuxNow => {
                    flush(now, &mut queued, &mut shown, &mut flushed_to);
                    queued.push((now, now, frame.sent, frame.at));
                }
                Rule::LinuxPace => {
                    flush(now, &mut queued, &mut shown, &mut flushed_to);
                    // One thread holds and decodes, so a frame waits for the one before it.
                    let start = now.max(free_at);
                    let next = frames.get(index + 1).filter(|next| next.at <= start).map(|next| next.sent);
                    let release = start + pace.hold(at(start), at(now), frame.sent, next).as_micros() as i64;
                    free_at = release;
                    queued.push((release, release, frame.sent, frame.at));
                }
                Rule::SkipToNewest | Rule::Cadence | Rule::Smoothest | Rule::Cadence50 => {
                    let vsync = vsync_after(due.max(now + LATCH)).max(last_vsync + refresh);
                    let next = frames.get(index + 1);
                    let newer_ready = next.is_some_and(|next| next.at + LATCH <= vsync);
                    let drop = match rule {
                        Rule::SkipToNewest => next.is_some_and(|next| {
                            newer_ready && playout.due_us(next.sent, delay).is_some_and(|due| due <= vsync)
                        }),
                        _ => cadence.drop_late(vsync - due, interval, newer_ready),
                    };
                    if !drop {
                        shown.push((vsync, frame.sent, frame.at));
                        last_vsync = vsync;
                    }
                }
            }
        }
        let end = frames.last().map_or(0, |f| f.at) + 1_000_000;
        flush(end, &mut queued, &mut shown, &mut flushed_to);
        measure(&shown, frames.len(), interval)
    }

    fn measure(shown: &[(i64, u64, i64)], decoded: usize, interval: i64) -> Screen {
        let mut screen = Screen { decoded, shown: shown.len(), ..Screen::default() };
        let limit = interval * 3 / 2;
        let mut errors = Vec::new();
        for pair in shown.windows(2) {
            let held = pair[1].0 - pair[0].0;
            let moved = pair[1].1 as i64 - pair[0].1 as i64;
            let (freeze, jump) = (held > limit, moved > limit);
            screen.freezes += usize::from(freeze);
            screen.jumps += usize::from(jump);
            screen.stutters += usize::from(freeze || jump);
            screen.longest_freeze = screen.longest_freeze.max(held);
            errors.push((held - moved) as f64);
        }
        let n = errors.len().max(1) as f64;
        let mean = errors.iter().sum::<f64>() / n;
        screen.pacing = (errors.iter().map(|e| (e - mean).powi(2)).sum::<f64>() / n).sqrt();
        let count = shown.len().max(1) as f64;
        screen.wait = shown.iter().map(|s| (s.0 - s.2) as f64).sum::<f64>() / count;
        screen.latency = shown.iter().map(|s| (s.0 - s.1 as i64) as f64).sum::<f64>() / count;
        screen
    }

    fn line(name: &str, rule: Rule, seconds: u32, screen: &Screen) -> String {
        let per_minute = |count: usize| count as f64 * 60.0 / f64::from(seconds);
        format!(
            "{name:<20} {:<14} {:>5.1}% shown  {:>5.1} stutters/min ({:>4.1} freezes, {:>4.1} jumps)  pacing ±{:>4.1} ms  longest freeze {:>3.0} ms  +{:>4.1} ms on screen",
            format!("{rule:?}"),
            100.0 * screen.shown as f64 / screen.decoded.max(1) as f64,
            per_minute(screen.stutters),
            per_minute(screen.freezes),
            per_minute(screen.jumps),
            screen.pacing / 1000.0,
            screen.longest_freeze as f64 / 1000.0,
            screen.wait / 1000.0,
        )
    }

    #[test]
    fn the_linux_viewer_smooths_wifi_and_adds_nothing_on_a_clean_link() {
        for link in links() {
            let (arrivals, _) = network(&link, 60, 60, 20.0, 3, 0x9E37_79B9_7F4A_7C15);
            let decoded = decode(&arrivals, 5_000.0, 500.0, 2_000.0, 7);
            let now = screen(&decoded, 16_666, 8_333, Rule::LinuxNow);
            let paced = screen(&decoded, 16_666, 8_333, Rule::LinuxPace);
            if link.name.starts_with("clean") {
                assert!(paced.stutters <= now.stutters, "{paced:?} against {now:?}");
                assert!(paced.wait - now.wait < 5_000.0, "{paced:?} against {now:?}");
            } else if link.name.contains("Wi-Fi") || link.name.contains("2.4") {
                assert!(paced.stutters * 3 < now.stutters, "{}: {paced:?} against {now:?}", link.name);
            }
        }
    }

    /// Prints each rule on each link: `cargo test --lib screen_sim -- --ignored --nocapture`.
    /// `SIM_HZ` sets the display (default 120 and 60), `SIM_FPS` the stream (60).
    #[test]
    #[ignore = "prints a report"]
    fn report() {
        let seconds = std::env::var("SIM_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
        let fps: u32 = std::env::var("SIM_FPS").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
        let displays: Vec<i64> = std::env::var("SIM_HZ").map_or(vec![120, 60], |v| v.split(',').filter_map(|v| v.parse().ok()).collect());
        let interval = 1_000_000 / i64::from(fps);
        for link in links() {
            let (arrivals, net) = network(&link, seconds, fps, 20.0, 3, 0x9E37_79B9_7F4A_7C15);
            // The phone's report: about 12.9 ms to decode 1080p HEVC 10-bit.
            let decoded = decode(&arrivals, 11_500.0, 1_500.0, 4_000.0, 7);
            println!(
                "{}: {}/{} frames whole, {} needed resends, {} keyframe recoveries ({:.0} ms frozen)",
                link.name, net.delivered, net.sent, net.resent_frames, net.recoveries, net.recovering_us / 1000.0
            );
            for &hz in &displays {
                for rule in [Rule::AndroidRelease, Rule::SkipToNewest, Rule::Cadence50, Rule::Cadence, Rule::Smoothest, Rule::LinuxNow, Rule::LinuxPace] {
                    let shown = screen(&decoded, interval, 1_000_000 / hz, rule);
                    println!("  {:>3} Hz {}", hz, line(link.name, rule, seconds, &shown));
                }
            }
        }
    }
}
