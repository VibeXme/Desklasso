use crate::audio::{
    AudioCaptureHandle, AudioPlaybackHandle, start_client_audio_playback, start_host_audio_capture,
};
use crate::bitrate::FramePacing;
use crate::capture::{
    HardwareTelemetryPayload, latest_decode_latency_ms, parse_resolution_ceiling,
    record_decode_latency_us, record_encode_latency_us, record_network_rtt_us, sample_cpu_load_pct,
    set_constant_fps,
};
use crate::connections::{
    SavedConnections, normalize_endpoint, read_json, write_json,
};
use crate::encoder::EncoderModePreference;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use crate::input::HeldRemoteInputs;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use crate::input::gamepad::HostGamepad;
use crate::input::gamepad_client::ClientGamepad;
use crate::input::touch_gamepad::{TouchGamepad, TouchGamepadInput};
use crate::input::{FrontendInputPayload, build_input_packet};

#[cfg(any(target_os = "windows", target_os = "linux"))]
use crate::native_client;

use crate::network::{
    ConnectionPhase, CongestionSensitivity, NetworkConfig, NetworkEvent, NetworkTelemetry,
    OutboundVideoFrame, SessionHandle, SessionRole, SessionTx, TransportProtocol,
    start_client_session as net_start_client, start_host_session as net_start_host,
};
use crate::protocol::{AudioCodec, AudioPacket, AudioPacketHeader, ControlMessage, InputEvent, InputPacket,
    VideoCodec, audio_flags};
use crate::signaling::{DiscoveredHost, LocalSignalingServer, RoomSummary};
use crate::stun::discover_primary_lan_ip;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::Manager;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;
use url::Url;

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::HWND;

#[cfg(target_os = "android")]
mod host_android;
#[cfg(target_os = "linux")]
mod host_linux;
#[cfg(target_os = "linux")]
mod pw_capture;
#[cfg(target_os = "linux")]
mod linux_setup;

#[cfg(target_os = "linux")]
pub(crate) use host_linux::report_lines as linux_report_lines;
#[cfg(target_os = "linux")]
pub(crate) use host_linux::{BenchmarkPlayer, benchmark_film};

/// `vmax --self-test`: prints what this Linux build can capture, encode and decode; 0 when it works.
#[cfg(target_os = "linux")]
pub fn linux_self_test() -> i32 {
    match host_linux::self_test() {
        Ok(report) => {
            println!("{report}");
            0
        }
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

fn default_protocol() -> String {
    "auto".to_string()
}

/// Smallest fraction of the configured pixel count the smoothness guard may
/// use. Half resolution is the floor: below that the picture stops reading as
/// "native" for any resolution worth streaming.
const MIN_ENCODE_FPS_SCALE: f32 = 0.5;
/// Coarse step per adjustment, so the guard converges in a few steps instead
/// of oscillating around the budget.
const ENCODE_FPS_SCALE_STEP: f32 = 0.15;

/// Falls back to 30 FPS while the connection carries too little for a clean 60: every picture
/// then gets twice the bits, and a steady 30 looks better than a broken 60.
#[derive(Default)]
struct LinkFpsLimit {
    slow: bool,
    since: Option<Instant>,
}

impl LinkFpsLimit {
    /// What 1080p60 in H.265 needs before motion falls apart; larger pictures lose size first.
    const NEEDED_BPS: u32 = 4_000_000;

    /// `limit` is the bitrate the host allows: one set low on purpose is no weak connection, and
    /// the rate has to be able to climb back past the turning point.
    fn fps(&mut self, now: Instant, bps: u32, limit: u32, (width, height): (u32, u32), fps: u16) -> u16 {
        let pixels = u64::from(width) * u64::from(height);
        let needed = (pixels.saturating_mul(u64::from(Self::NEEDED_BPS)) / (1920 * 1080)).min(u64::from(Self::NEEDED_BPS)) as u32;
        let needed = needed.min(limit / 4 * 3);
        // A gap between the two limits, so the rate does not flip back and forth.
        let turn = if self.slow { bps >= needed + needed / 5 } else { bps < needed };
        if !turn {
            self.since = None;
        } else if now.saturating_duration_since(*self.since.get_or_insert(now))
            >= Duration::from_secs(if self.slow { 6 } else { 2 })
        {
            self.slow = !self.slow;
            self.since = None;
        }
        if self.slow { fps.min(30) } else { fps }
    }
}

#[cfg(test)]
#[test]
fn a_weak_connection_gets_a_steady_thirty_fps() {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let size = (1920, 1080);
    let mut limit = LinkFpsLimit::default();
    assert_eq!(limit.fps(at(0), 3_000_000, 20_000_000, size, 60), 60);
    // A short dip keeps 60.
    assert_eq!(limit.fps(at(1), 8_000_000, 20_000_000, size, 60), 60);
    assert_eq!(limit.fps(at(2), 3_000_000, 20_000_000, size, 60), 60);
    assert_eq!(limit.fps(at(4), 3_000_000, 20_000_000, size, 60), 30);
    // Just above the limit is not enough, nor is a moment of speed.
    assert_eq!(limit.fps(at(20), 4_200_000, 20_000_000, size, 60), 30);
    assert_eq!(limit.fps(at(21), 6_000_000, 20_000_000, size, 60), 30);
    assert_eq!(limit.fps(at(27), 6_000_000, 20_000_000, size, 60), 60);
    // Native size is unlimited: 4K is judged like 1080p, 720p needs less.
    assert_eq!(LinkFpsLimit::default().fps(at(0), 5_000_000, 20_000_000, (u32::MAX, u32::MAX), 60), 60);
    let mut small = LinkFpsLimit::default();
    small.fps(at(0), 2_500_000, 20_000_000, (1280, 720), 60);
    assert_eq!(small.fps(at(9), 2_500_000, 20_000_000, (1280, 720), 60), 60);
    // A host that allows 3 Mbps wants that at 60, and gets it back after a dip.
    let mut low = LinkFpsLimit::default();
    for (second, bps, fps) in [(0, 3_000_000, 60), (9, 3_000_000, 60), (10, 2_000_000, 60), (12, 2_000_000, 30), (13, 3_000_000, 30), (19, 3_000_000, 60)] {
        assert_eq!(low.fps(at(second), bps, 3_000_000, size, 60), fps, "second {second}");
    }
}

/// Falls back to 60 and then 30 FPS while the encoder cannot finish a frame inside the
/// frame time. Late frames stutter more than a steady lower rate does.
#[derive(Default)]
struct EncodeFpsLimit {
    limit: Option<u16>,
    slow_since: Option<Instant>,
    fast_since: Option<Instant>,
}

impl EncodeFpsLimit {
    fn fps(&mut self, now: Instant, encode_ms: f32, fps: u16) -> u16 {
        let budget_ms = |fps: u16| 1000.0 / f32::from(fps.max(1));
        let current = fps.min(self.limit.unwrap_or(fps));
        let faster = if current < 60 && fps > 60 { 60 } else { fps };
        // Only continuous slowness (or fastness) counts; an in-budget sample resets it.
        if current > 30 && encode_ms > budget_ms(current) * 1.05 {
            self.fast_since = None;
            let since = *self.slow_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= Duration::from_secs(2) {
                self.limit = Some(if current > 60 && encode_ms < 15.0 { 60 } else { 30 });
                self.slow_since = None;
            }
        } else if current < fps && encode_ms > 0.0 && encode_ms < budget_ms(faster) * 0.8 {
            self.slow_since = None;
            let since = *self.fast_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= Duration::from_secs(10) {
                self.limit = (faster < fps).then_some(faster);
                self.fast_since = None;
            }
        } else {
            self.slow_since = None;
            self.fast_since = None;
        }
        fps.min(self.limit.unwrap_or(fps))
    }
}

/// Trades pixels for encode time while the encoder cannot finish a frame inside the frame time,
/// as on a low-end CPU encoding in software. Shrinks after 2 s over budget, grows back after 8 s
/// well under it, and scales the picture really being encoded: scaling a ceiling above the
/// screen's own size would change nothing.
struct EncodeSizeGuard {
    scale: f32,
    over_since: Option<Instant>,
    under_since: Option<Instant>,
    last_change: Instant,
}

impl EncodeSizeGuard {
    fn new(now: Instant) -> Self {
        Self { scale: 1.0, over_since: None, under_since: None, last_change: now }
    }

    /// Feeds one loop pass; returns the old and new scale when it changed. `locked` is the
    /// "lock resolution" setting, on by default: it keeps the configured size through a slow
    /// encoder, but not through one that cannot reach half the frame rate, as a weak CPU
    /// encoding in software. A smaller picture beats a slideshow.
    fn update(&mut self, now: Instant, encode_ms: f32, frame_budget_ms: f32, locked: bool) -> Option<(f32, f32)> {
        let over_budget = if locked { frame_budget_ms * 2.0 } else { frame_budget_ms };
        if encode_ms > over_budget {
            self.over_since.get_or_insert(now);
            self.under_since = None;
        } else if encode_ms > 0.0 && encode_ms < frame_budget_ms * 0.55 {
            self.over_since = None;
            self.under_since.get_or_insert(now);
        } else {
            self.over_since = None;
            self.under_since = None;
        }
        let since_change = now.saturating_duration_since(self.last_change);
        let lasted = |since: Option<Instant>, secs| since.is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(secs));
        let shrink = lasted(self.over_since, 2) && since_change >= Duration::from_secs(4) && self.scale > MIN_ENCODE_FPS_SCALE;
        let grow = lasted(self.under_since, 8) && since_change >= Duration::from_secs(6) && self.scale < 1.0;
        if !(shrink || grow) {
            return None;
        }
        let previous = self.scale;
        self.scale = if shrink {
            (self.scale - ENCODE_FPS_SCALE_STEP).max(MIN_ENCODE_FPS_SCALE)
        } else {
            (self.scale + ENCODE_FPS_SCALE_STEP).min(1.0)
        };
        self.last_change = now;
        self.over_since = None;
        self.under_since = None;
        Some((previous, self.scale))
    }

    /// The size ceiling to encode at: `ceiling` as is at full scale, otherwise the picture the
    /// screen of `native` size would get under `ceiling`, scaled down.
    fn ceiling(&self, native: (u32, u32), ceiling: (u32, u32)) -> (u32, u32) {
        if self.scale >= 0.999 {
            return ceiling;
        }
        let (w, h) = crate::capture::fit_resolution(native.0, native.1, ceiling.0, ceiling.1);
        (((w as f32 * self.scale) as u32 & !1).max(640), ((h as f32 * self.scale) as u32 & !1).max(360))
    }
}

#[test]
fn a_slow_encoder_gets_fewer_pixels_and_then_its_size_back() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut guard = EncodeSizeGuard::new(start);
    // 40 ms per picture against a 33 ms frame time, as x264 on a dual-core laptop at 1080p.
    for ms in (0..4000).step_by(100) {
        assert_eq!(guard.update(at(ms), 40.0, 33.3, false), None);
    }
    assert_eq!(guard.update(at(4000), 40.0, 33.3, false), Some((1.0, 0.85)));
    assert_eq!(guard.ceiling((1920, 1080), (1920, 1080)), (1632, 918));
    // Another step only after 4 s, and never under half size.
    assert_eq!(guard.update(at(6100), 40.0, 33.3, false), None);
    let mut t = 8000;
    while guard.scale > MIN_ENCODE_FPS_SCALE {
        guard.update(at(t), 40.0, 33.3, false);
        t += 500;
        assert!(t < 60_000);
    }
    assert_eq!(guard.ceiling((1920, 1080), (1920, 1080)), (960, 540));
    // Well under budget for 8 s gives pixels back.
    let calm = t + 1000;
    assert_eq!(guard.update(at(calm), 10.0, 33.3, false), None);
    assert_eq!(guard.update(at(calm + 8000), 10.0, 33.3, false), Some((0.5, 0.65)));
}

#[test]
fn the_size_guard_scales_the_real_picture_not_a_larger_ceiling() {
    let start = Instant::now();
    let mut guard = EncodeSizeGuard::new(start);
    guard.scale = 0.85;
    // A 4K setting on a 1080p laptop: scaling 3840x2160 would leave 1080p untouched.
    assert_eq!(guard.ceiling((1920, 1080), (3840, 2160)), (1632, 918));
    assert_eq!(guard.ceiling((1366, 768), (1920, 1080)), (1160, 652));
    guard.scale = 0.5;
    assert_eq!(guard.ceiling((1280, 720), (1920, 1080)), (640, 360));
}

#[test]
fn a_locked_resolution_holds_through_a_slow_encoder_but_not_a_slideshow() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut guard = EncodeSizeGuard::new(start);
    // 50 ms a picture at 30 FPS: slow, but the setting keeps the size.
    for ms in (0..10_000).step_by(100) {
        assert_eq!(guard.update(at(ms), 50.0, 33.3, true), None);
    }
    // 119 ms a picture, as Microsoft's software encoder on an old dual-core at 1360x768.
    for ms in (10_000..12_000).step_by(100) {
        assert_eq!(guard.update(at(ms), 119.0, 33.3, true), None);
    }
    assert_eq!(guard.update(at(12_000), 119.0, 33.3, true), Some((1.0, 0.85)));
    assert_eq!(guard.ceiling((1360, 768), (1920, 1080)), (1156, 652));
    // Well under the frame time again gives the size back.
    assert_eq!(guard.update(at(20_000), 12.0, 33.3, true), None);
    assert_eq!(guard.update(at(28_000), 12.0, 33.3, true), Some((0.85, 1.0)));
}

#[test]
fn slow_encoder_falls_back_to_thirty_fps_and_recovers() {
    let start = Instant::now();
    let mut limit = EncodeFpsLimit::default();
    assert_eq!(limit.fps(start, 18.0, 60), 60);
    assert_eq!(limit.fps(start + Duration::from_secs(2), 18.0, 60), 30);
    assert_eq!(limit.fps(start + Duration::from_secs(3), 15.0, 60), 30);
    assert_eq!(limit.fps(start + Duration::from_secs(4), 10.0, 60), 30);
    assert_eq!(limit.fps(start + Duration::from_secs(14), 10.0, 60), 60);
    assert_eq!(limit.fps(start + Duration::from_secs(20), 40.0, 30), 30);
}

#[test]
fn a_high_frame_rate_steps_through_sixty_fps() {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let mut limit = EncodeFpsLimit::default();
    assert_eq!(limit.fps(at(0), 9.0, 120), 120);
    assert_eq!(limit.fps(at(2), 9.0, 120), 60);
    assert_eq!(limit.fps(at(3), 18.0, 120), 60);
    assert_eq!(limit.fps(at(5), 18.0, 120), 30);
    assert_eq!(limit.fps(at(6), 6.0, 120), 30);
    assert_eq!(limit.fps(at(16), 6.0, 120), 60);
    assert_eq!(limit.fps(at(17), 6.0, 120), 60);
    assert_eq!(limit.fps(at(27), 6.0, 120), 120);
}

#[test]
fn brief_encode_spikes_do_not_latch_thirty_fps() {
    let start = Instant::now();
    let mut limit = EncodeFpsLimit::default();
    assert_eq!(limit.fps(start, 18.0, 60), 60);
    assert_eq!(limit.fps(start + Duration::from_secs(1), 15.0, 60), 60);
    assert_eq!(limit.fps(start + Duration::from_millis(2100), 18.0, 60), 60);
}

#[test]
fn video_delivery_keeps_deltas_until_a_keyframe_or_the_cap() {
    let mut delivery = VideoDelivery {
        channel: Channel::new(|_| Ok(())),
        in_flight: false,
        pending: std::collections::VecDeque::new(),
        superseded: 0,
    };
    let frame = |key| build_video_ipc_frame(0, 0, 0, key, &[], 0);
    delivery.offer(frame(true));
    delivery.offer(frame(false));
    delivery.offer(frame(false));
    assert_eq!((delivery.pending.len(), delivery.superseded), (2, 0));
    delivery.offer(frame(true));
    assert_eq!((delivery.pending.len(), delivery.superseded), (1, 2));
    for _ in 0..VideoDelivery::MAX_PENDING {
        delivery.offer(frame(false));
    }
    assert_eq!((delivery.pending.len(), delivery.superseded), (1, 10));
}

/// How long an IDR occupies the path: one RTT, its serialization at the target
/// rate and some jitter. A full-IDR request inside this window predates its
/// arrival. Capped so a really lost IDR is re-sent on the client's next retry.
fn idr_arrival_window(rtt_ms: f32, idr_bytes: usize, bitrate_bps: u32) -> Duration {
    let send_ms = idr_bytes as f32 * 8000.0 / bitrate_bps.max(1) as f32;
    Duration::from_secs_f32(((rtt_ms + send_ms + 50.0) / 1000.0).clamp(0.0, 0.5))
}

#[test]
fn idr_arrival_window_covers_rtt_and_send_time() {
    // 5G: 70 ms RTT, 200 KB IDR at 12 Mbps -> ~253 ms, so the 200 ms retry is absorbed.
    let window = idr_arrival_window(70.0, 200_000, 12_000_000);
    assert!(window > Duration::from_millis(250) && window < Duration::from_millis(260));
    assert_eq!(idr_arrival_window(400.0, 1_000_000, 0), Duration::from_millis(500));
}

fn default_upload_mbps() -> u32 { 30 }

fn default_resolution() -> String {
    "1440p".into()
}

fn default_framerate() -> u16 {
    60
}

fn default_encoder() -> String {
    "nvenc".to_string()
}

fn default_true() -> bool {
    true
}

fn default_audio_bitrate() -> u16 {
    192
}

fn default_frame_pacing() -> FramePacing {
    // The shipped preset paces for motion; the enum's own Default is the old
    // balanced value, which would silently undo that for payloads that omit it.
    FramePacing::Motion
}

fn default_fec_pct() -> u8 {
    // Match the frontend default: ~12% parity heals 1-3% long-distance loss
    // without waiting a round trip for a resend.
    12
}

fn default_sharpness() -> u8 {
    30
}

fn default_jitter_window() -> u64 {
    NetworkConfig::default().jitter_window_ms
}

fn default_congestion_sensitivity() -> CongestionSensitivity {
    // The shipped preset trades bitrate before latency rather than sitting in
    // the balanced middle; keep serde defaults in step with the UI.
    CongestionSensitivity::LowLatency
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartSessionParams {
    pub stream_computer_audio: Option<bool>,
    pub audio_output_id: Option<String>,
    pub audio_process_id: Option<u32>,
    #[serde(default)]
    pub exclude_discord_audio: bool,
    /// More programs whose sound guests do not hear, by name.
    #[serde(default)]
    pub exclude_apps: Vec<String>,
    pub capture_display: Option<String>,
    #[serde(default)]
    pub match_viewer_display: bool,
    /// Hosting started by itself, so a question on the screen may have nobody to answer it.
    #[serde(default)]
    pub unattended: bool,
    /// Streams a virtual screen in the first viewer's size (Windows, with the driver installed).
    #[serde(default)]
    pub virtual_display: bool,
    #[serde(default)]
    pub host_only_input: bool,
    #[serde(default)]
    pub guest_controller_only: bool,
    /// New guests only watch until the host lets them do more.
    #[serde(default)]
    pub guests_watch_first: bool,
    #[serde(default = "default_true")]
    pub exclusive_input: bool,
    pub signaling_url: String,
    pub enable_stun: bool,
    #[serde(default)]
    pub turn_server: String,
    #[serde(default)]
    pub turn_username: String,
    #[serde(default)]
    pub turn_password: String,
    #[serde(default)]
    pub relay_only: bool,
    /// Never fall back to a relay; a viewer that can't connect directly gets an error.
    #[serde(default)]
    pub direct_only: bool,
    /// Self-hosted `desklasso-relay udp` address (`host:port`); its secret stays in the secret store.
    #[serde(default)]
    pub custom_relay_url: String,
    /// Stop using the host's Cloudflare TURN key at 900 GB this month.
    #[serde(default = "default_true")]
    pub pause_cloudflare_at_limit: bool,
    pub max_bitrate_mbps: u32,
    #[serde(default = "default_upload_mbps")]
    pub host_upload_mbps: u32,
    #[serde(default)]
    pub strict_quality: bool,
    #[serde(default = "default_protocol")]
    pub protocol: String,
    #[serde(default = "default_resolution")]
    pub resolution: String,
    #[serde(default = "default_framerate")]
    pub framerate: u16,
    #[serde(default = "default_frame_pacing")]
    pub frame_pacing: FramePacing,
    #[serde(default = "default_jitter_window")]
    pub jitter_window_ms: u64,
    #[serde(default = "default_encoder")]
    pub encoder: String,
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub chroma: String,
    #[serde(default = "default_true")]
    pub ai_noise_suppression: bool,
    #[serde(default = "default_audio_bitrate")]
    pub audio_bitrate_kbps: u16,
    #[serde(default = "default_fec_pct")]
    pub fec_redundancy_pct: u8,
    #[serde(default = "default_true")]
    pub hardware_cursor: bool,
    #[serde(default = "default_sharpness")]
    pub sharpness: u8,
    #[serde(default)]
    pub upscaling: String,
    /// Stream at the host's configured resolution regardless of bandwidth.
    #[serde(default = "default_true")]
    pub lock_resolution: bool,
    /// Keep emitting frames when the desktop is static.
    #[serde(default)]
    pub constant_fps: bool,
    /// Ignore congestion-driven bitrate reductions and use the whole link.
    ///
    /// Missing/legacy settings must remain adaptive. Treating an omitted field
    /// as unlimited silently disabled congestion control and let weak WAN/relay
    /// paths build queueing delay.
    #[serde(default)]
    pub unlimited_bitrate: bool,
    #[serde(default = "default_congestion_sensitivity")]
    pub congestion_sensitivity: CongestionSensitivity,
    #[serde(default)]
    pub nvenc: crate::nvenc::NvencSettings,
    /// Graphics card to encode on, by name; empty picks one automatically.
    #[serde(default)]
    pub encoder_gpu: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalRelayStatus {
    pub running: bool,
    pub ws_url: Option<String>,
    pub lan_ws_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PacketLogEntry {
    pub ts_ms: u64,
    pub channel: String,
    pub direction: String,
    pub summary: String,
}

/// What each of `count` pictures took, from two readings of a running total.
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "android"))]
fn average_ms(now_us: u64, before_us: u64, count: u64) -> f32 {
    now_us.saturating_sub(before_us) as f32 / 1000.0 / count.max(1) as f32
}

/// How often the interface hears new numbers. Each time it draws itself again.
const STATS_EVERY: Duration = Duration::from_millis(300);

/// Parsec-exact top bar telemetry payload emitted on `vmax://parsec-telemetry`
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsecTelemetryPayload {
    /// These three are 0 when not measured.
    pub capture_ms: f32,
    pub smoothing_ms: f32,
    pub render_ms: f32,
    pub decode_ms: f32,
    pub encode_ms: f32,
    pub network_ms: f32,
    pub bitrate_mbps: f32,
    pub pipeline_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoSettingsPayload {
    pub resolution: String,
    pub framerate: u16,
    pub bitrate_mbps: u32,
    #[serde(default = "default_upload_mbps")]
    pub host_upload_mbps: u32,
    #[serde(default)]
    pub strict_quality: bool,
    pub encoder: String,
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub chroma: String,
    #[serde(default)]
    pub sharpness: u8,
    #[serde(default)]
    pub upscaling: String,
    #[serde(default)]
    pub renderer: String,
    #[serde(default = "default_frame_pacing")]
    pub frame_pacing: FramePacing,
    /// Never shrink the encoded resolution below what the host configured.
    #[serde(default = "default_true")]
    pub lock_resolution: bool,
    /// Constant FPS: keep sending frames even when the desktop is static.
    #[serde(default)]
    pub constant_fps: bool,
    /// Use the full configured bitrate and ignore congestion back-off.
    ///
    /// Keep legacy configs adaptive when this newer field is absent.
    #[serde(default)]
    pub unlimited_bitrate: bool,
    #[serde(default)]
    pub nvenc: crate::nvenc::NvencSettings,
    /// Graphics card to encode on, by name; empty picks one automatically.
    #[serde(default)]
    pub encoder_gpu: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSettingsPayload {
    pub ai_noise_suppression: bool,
    pub bitrate_kbps: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSettingsPayload {
    pub protocol: String,
    pub fec_redundancy_pct: u8,
    pub hardware_cursor: bool,
    #[serde(default = "default_jitter_window")]
    pub packet_window_ms: u64,
    #[serde(default = "default_congestion_sensitivity")]
    pub congestion_sensitivity: CongestionSensitivity,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomizationSettingsPayload {
    pub stats_overlay: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmaXSettingsPayload {
    pub video: VideoSettingsPayload,
    pub audio: AudioSettingsPayload,
    pub network: NetworkSettingsPayload,
    pub customization: CustomizationSettingsPayload,
}

impl Default for VmaXSettingsPayload {
    fn default() -> Self {
        Self {
            video: VideoSettingsPayload {
                resolution: "1440p".into(),
                framerate: 60,
                bitrate_mbps: 24,
                host_upload_mbps: default_upload_mbps(),
                strict_quality: false,
                encoder: "hardware".into(),
                codec: "hevc".into(),
                chroma: "420".to_string(),
                sharpness: default_sharpness(),
                upscaling: "off".to_string(),
                renderer: "auto".to_string(),
                frame_pacing: FramePacing::Motion,
                lock_resolution: true,
                constant_fps: true,
                // Adaptive by default: the ceiling is still the user's value,
                // but congestion feedback may lower it so a weak link stutters
                // less instead of drowning in retransmission-free datagram loss.
                unlimited_bitrate: false,
                nvenc: Default::default(),
                encoder_gpu: String::new(),
            },
            audio: AudioSettingsPayload {
                ai_noise_suppression: true,
                bitrate_kbps: default_audio_bitrate(),
            },
            network: NetworkSettingsPayload {
                protocol: "auto".to_string(),
                // Same path the UI ships: parity for the relayed case, about
                // two frames of reassembly slack for internet jitter, and congestion control
                // that trades bitrate before it trades latency.
                fec_redundancy_pct: 5,
                packet_window_ms: 30,
                hardware_cursor: true,
                congestion_sensitivity: CongestionSensitivity::LowLatency,
            },
            customization: CustomizationSettingsPayload {
                stats_overlay: true,
            },
        }
    }
}

#[derive(Clone, Default)]
struct HostRuntimeControls {
    /// What a new guest may not use, and what that was when hosting started.
    default_blocked: Arc<AtomicU8>,
    start_blocked: u8,
    /// What a guest may still not use after the host gave it control.
    never_allowed: u8,
    /// Input the host took away from one guest (per player slot; a single viewer is slot 0).
    slot_input_blocked: Arc<[AtomicU8; crate::net::host::MAX_PLAYERS]>,
    host_only_input: Arc<AtomicBool>,
    /// One person at a time uses the keyboard and mouse (see [`crate::input::turn`]).
    exclusive_input: Arc<AtomicBool>,
    /// A viewer that joined by code gets no video or input until the host allows it.
    viewer_allowed: Arc<AtomicBool>,
    /// Saved or invited viewers were already approved, so they skip the prompt.
    viewer_trusted: bool,
    viewer_live: Arc<AtomicBool>,
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    desktop_bounds: Arc<StdMutex<Option<crate::input::DesktopBounds>>>,
    connected: Arc<AtomicBool>,
    force_idr: Arc<AtomicBool>,
    force_intra_refresh: Arc<AtomicU32>,
    /// Sentinel `u32::MAX` means no pending reference invalidation.
    invalidate_after_frame_id: Arc<AtomicU32>,
    target_bitrate_bps: Arc<AtomicU32>,
    /// The most the host's settings allow.
    bitrate_limit_bps: Arc<AtomicU32>,
    /// Video waiting in the pacer and the QUIC send buffer. When it reaches its
    /// ceiling, encoding another frame only adds to it, and a dropped encoded
    /// frame costs the viewer a reference chain.
    send_backlog: crate::network::VideoBacklog,
    desired_max_w: Arc<AtomicU32>,
    desired_max_h: Arc<AtomicU32>,
    desired_fps: Arc<AtomicU16>,
    desired_encoder_mode: Arc<AtomicU8>,
    desired_encoder_gpu: Arc<StdMutex<String>>,
    sharpness: Arc<AtomicU8>,
    /// Composite the host pointer into captured frames. When off, the client
    /// paints its own pointer from local input instead.
    hardware_cursor: Arc<AtomicBool>,
    upscaling: Arc<AtomicU8>,
    pending_reconfigure: Arc<AtomicBool>,
    pending_codecs: Arc<StdMutex<Option<Vec<VideoCodec>>>>,
    client_display: Arc<StdMutex<Option<crate::handshake::ClientDisplay>>>,
    /// The host's screens and the one being shown, for viewers' screen menus.
    screens: Arc<StdMutex<HostScreens>>,
    /// A viewer's choice of screen, waiting for the capture loop. `Some(None)` is Automatic.
    switch_display: Arc<StdMutex<Option<Option<String>>>>,
    /// The viewer is signed in to the host's own account, so it changes screens without asking.
    owner_viewer: bool,
    /// Whether each other guest may change screens: [`SCREENS_ASK`], `_ALLOWED` or `_REFUSED`.
    screen_rights: Arc<[AtomicU8; crate::net::host::MAX_PLAYERS]>,
    /// The screen each guest asked for while the host decides.
    screen_requests: Arc<StdMutex<std::collections::HashMap<usize, Option<String>>>>,
}

/// Asked for instead of one screen's name: all of them in one picture.
pub(crate) const ALL_SCREENS: &str = "*all*";

const SCREENS_ASK: u8 = 0;
const SCREENS_ALLOWED: u8 = 1;
const SCREENS_REFUSED: u8 = 2;

/// The host's screens as viewers pick them.
#[derive(Default)]
struct HostScreens {
    list: Vec<crate::protocol::HostDisplay>,
    /// `None` is Automatic: the main screen, or the one picked before hosting.
    current: Option<String>,
    /// Bumped on every change, so viewers are told once.
    version: u32,
}

impl HostRuntimeControls {
    /// Records the screens and the one shown. Viewers hear about it on the next tick.
    fn publish_screens(&self, list: Option<Vec<crate::protocol::HostDisplay>>, current: Option<Option<String>>) {
        if let Ok(mut screens) = self.screens.lock() {
            let mut changed = false;
            if let Some(list) = list.filter(|list| *list != screens.list) {
                screens.list = list;
                changed = true;
            }
            if let Some(current) = current.filter(|current| *current != screens.current) {
                screens.current = current;
                changed = true;
            }
            if changed {
                screens.version = screens.version.wrapping_add(1);
            }
        }
    }

    fn screen_right(&self, slot: usize) -> u8 {
        if !self.viewer_allowed.load(Ordering::Acquire) {
            return SCREENS_REFUSED;
        }
        // An approved request from the host's own account has the session to itself.
        if self.owner_viewer && slot == 0 {
            return SCREENS_ALLOWED;
        }
        self.screen_rights.get(slot).map_or(SCREENS_REFUSED, |right| right.load(Ordering::Acquire))
    }

    /// Changes whenever any viewer's menu does.
    fn screens_key(&self) -> (u32, [u8; crate::net::host::MAX_PLAYERS]) {
        let version = self.screens.lock().unwrap_or_else(|e| e.into_inner()).version;
        (version, std::array::from_fn(|slot| self.screen_right(slot)))
    }

    /// The screen menu as the viewer in `slot` sees it.
    fn screens_message(&self, slot: usize) -> ControlMessage {
        let right = self.screen_right(slot);
        let screens = self.screens.lock().unwrap_or_else(|e| e.into_inner());
        let choice = screens.list.len() > 1;
        ControlMessage::HostDisplays {
            displays: screens.list.clone(),
            current: screens.current.clone(),
            can_switch: choice && right == SCREENS_ALLOWED,
            can_ask: choice && right == SCREENS_ASK,
            can_combine: choice && cfg!(target_os = "windows"),
        }
    }

    /// A viewer picked a screen. True when the host's owner has to be asked first.
    fn viewer_picked_display(&self, slot: usize, id: Option<String>) -> bool {
        match self.screen_right(slot) {
            SCREENS_ALLOWED => {
                self.request_display(id);
                false
            }
            // Clicking again only changes what is asked for; one question is enough.
            SCREENS_ASK => self.screen_requests.lock().is_ok_and(|mut waiting| waiting.insert(slot, id).is_none()),
            _ => false,
        }
    }

    /// The host lets a guest change screens, or not. Yes also shows what the guest asked for.
    fn answer_screens(&self, slot: usize, allowed: bool) {
        let Some(right) = self.screen_rights.get(slot) else { return };
        right.store(if allowed { SCREENS_ALLOWED } else { SCREENS_REFUSED }, Ordering::Release);
        let wanted = self.screen_requests.lock().ok().and_then(|mut waiting| waiting.remove(&slot));
        if let Some(id) = wanted.filter(|_| allowed) {
            self.request_display(id);
        }
    }

    /// Whoever takes the seat next has to ask again.
    fn forget_screens(&self, slot: usize) {
        if let Some(right) = self.screen_rights.get(slot) {
            right.store(SCREENS_ASK, Ordering::Release);
        }
        if let Ok(mut waiting) = self.screen_requests.lock() {
            waiting.remove(&slot);
        }
    }

    /// Queues a screen to show. Refuses screens the host does not have.
    fn request_display(&self, id: Option<String>) -> bool {
        let known = self.screens.lock().is_ok_and(|screens| {
            id.as_ref().is_none_or(|id| {
                screens.list.iter().any(|screen| &screen.id == id)
                    || cfg!(target_os = "windows") && id == ALL_SCREENS && screens.list.len() > 1
            })
        });
        if known && let Ok(mut pending) = self.switch_display.lock() {
            *pending = Some(id);
        }
        known
    }

    fn take_display_switch(&self) -> Option<Option<String>> {
        self.switch_display.lock().ok().and_then(|mut pending| pending.take())
    }
}

const GUEST_KEYBOARD: u8 = 1;
const GUEST_MOUSE: u8 = 2;
const GUEST_CONTROLLER: u8 = 4;
const GUEST_ALL: u8 = GUEST_KEYBOARD | GUEST_MOUSE | GUEST_CONTROLLER;

fn guest_input_category(event: &InputEvent) -> u8 {
    match event {
        InputEvent::Key { .. } | InputEvent::Unicode { .. } => GUEST_KEYBOARD,
        InputEvent::GamepadState { .. } => GUEST_CONTROLLER,
        InputEvent::Pen { .. }
        | InputEvent::MouseMoveRel { .. }
        | InputEvent::MouseMoveAbs { .. }
        | InputEvent::MouseButton { .. }
        | InputEvent::MouseWheel { .. }
        | InputEvent::TouchPointer { .. } => GUEST_MOUSE,
    }
}

impl HostRuntimeControls {
    /// What one guest may use. A single viewer has no slot number and counts as the first.
    fn slot_guest_input(&self, slot: Option<usize>) -> u8 {
        if self.host_only_input.load(Ordering::Acquire)
            || !self.viewer_allowed.load(Ordering::Acquire)
        {
            return 0;
        }
        self.slot_input_blocked
            .get(slot.unwrap_or(0))
            .map_or(0, |blocked| GUEST_ALL & !blocked.load(Ordering::Acquire))
    }

    /// Gives one guest control, or lets it only watch. Nobody else gains anything: when only the
    /// host had control, the others and whoever comes later watch from now on.
    fn set_control(&self, slot: usize, allow: bool) {
        let Some(blocked) = self.slot_input_blocked.get(slot) else { return };
        if allow && self.host_only_input.load(Ordering::Acquire) {
            self.default_blocked.store(GUEST_ALL, Ordering::Release);
            self.slot_input_blocked.iter().for_each(|blocked| blocked.store(GUEST_ALL, Ordering::Release));
        }
        blocked.store(if allow { self.never_allowed } else { GUEST_ALL }, Ordering::Release);
        if allow {
            self.host_only_input.store(false, Ordering::Release);
        }
    }

    /// What a new guest may not use.
    fn first_blocked(&self, slot: usize, limits: Option<crate::net::host::Limits>) -> u8 {
        match limits {
            Some(may) => slot_block_mask(may.keyboard, may.mouse, may.controller),
            // The host's own other device.
            None if self.owner_viewer && slot == 0 => self.never_allowed,
            None => self.default_blocked.load(Ordering::Acquire),
        }
    }
}

/// How a guest hears what it may use.
fn control_message(slot: usize, allowed: u8) -> bytes::Bytes {
    let may = |device: u8| allowed & device != 0;
    crate::social::message(slot as u8, &crate::social::SocialMessage::Control {
        keyboard: may(GUEST_KEYBOARD),
        mouse: may(GUEST_MOUSE),
        controller: may(GUEST_CONTROLLER),
    })
}

fn encoder_mode_to_u8(mode: EncoderModePreference) -> u8 {
    match mode {
        EncoderModePreference::Hardware => 0,
        EncoderModePreference::Software => 1,
    }
}

fn encoder_mode_from_u8(val: u8) -> EncoderModePreference {
    match val {
        1 => EncoderModePreference::Software,
        _ => EncoderModePreference::Hardware,
    }
}

fn protocol_label(protocol: TransportProtocol) -> &'static str {
    match protocol {
        TransportProtocol::Auto => "AUTO",
        TransportProtocol::Quic => "QUIC",
        TransportProtocol::RawUdp => "Raw UDP",
    }
}

#[inline]
fn round_2dp(val: f32) -> f32 {
    (val * 100.0).round() / 100.0
}

struct ActivePipelineHandles {
    stop_flag: Arc<AtomicBool>,
    capture_thread: Option<std::thread::JoinHandle<()>>,
    audio_capture: Option<AudioCaptureHandle>,
    audio_playback: Arc<StdMutex<Option<AudioPlaybackHandle>>>,
    host_controls: Option<HostRuntimeControls>,
}

impl ActivePipelineHandles {
    fn shutdown(mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.capture_thread.take() {
            let _ = handle.join();
        }
        if let Some(audio) = self.audio_capture.take() {
            audio.stop();
        }
        if let Ok(mut guard) = self.audio_playback.lock()
            && let Some(playback) = guard.take()
        {
            playback.stop();
        }
    }
}

#[derive(Clone)]
struct LastHostConfig {
    params: StartSessionParams,
    room_code: String,
}

struct VideoDelivery {
    channel: Channel<InvokeResponseBody>,
    in_flight: bool,
    pending: std::collections::VecDeque<Vec<u8>>,
    superseded: u64,
}

impl VideoDelivery {
    /// Frames queued behind an unacknowledged one (about 130 ms at 60 fps).
    const MAX_PENDING: usize = 8;

    fn offer(&mut self, frame: Vec<u8>) {
        // Deltas are inter-coded, so only a keyframe (byte 13) may drop older frames;
        // the cap bounds memory while the WebView stalls, and JS turns that gap into one IDR.
        if frame.get(13) == Some(&1) || self.pending.len() >= Self::MAX_PENDING {
            self.superseded = self.superseded.saturating_add(self.pending.len() as u64);
            self.pending.clear();
        }
        self.pending.push_back(frame);
        self.flush();
    }

    fn flush(&mut self) {
        if !self.in_flight && let Some(frame) = self.pending.pop_front() {
            self.in_flight = self.channel.send(InvokeResponseBody::Raw(frame)).is_ok();
        }
    }
}

pub struct AppState {
    haptics: Arc<crate::haptics::HapticsConfig>,
    #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
    internet: Mutex<Option<crate::internet::InternetTunnel>>,
    /// The page for browser guests, while one was invited.
    #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
    browser_door: crate::internet::SharedDoor,
    /// One link is made at a time, so two quick clicks share the door.
    #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
    opening_door: Mutex<()>,
    pub active_tx: Arc<Mutex<Option<SessionTx>>>,
    pub telemetry: Arc<Mutex<Option<Arc<Mutex<NetworkTelemetry>>>>>,
    pub local_relay: Arc<Mutex<Option<LocalSignalingServer>>>,
    pub seq_counter: Arc<AtomicU64>,
    stream_input_paused: Arc<AtomicBool>,
    touch_gamepad: Arc<TouchGamepad>,
    pub(crate) session_lifecycle: Mutex<()>,
    active_forwarder: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    video_channel: Arc<StdMutex<Option<VideoDelivery>>>,
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    native_viewer: StdMutex<Option<native_client::Viewer>>,
    client_codecs: Arc<StdMutex<Vec<VideoCodec>>>,
    client_display: Arc<StdMutex<Option<crate::handshake::ClientDisplay>>>,
    audio_denoise_flag: Arc<AtomicBool>,
    runtime_settings: Arc<StdMutex<VmaXSettingsPayload>>,
    active_pipeline: Arc<StdMutex<Option<ActivePipelineHandles>>>,
    host_auto_rehost: Arc<AtomicBool>,
    last_host_config: Arc<StdMutex<Option<LastHostConfig>>>,
    pub(crate) social: Arc<crate::social::Social>,
    pub(crate) voice: Arc<StdMutex<Option<crate::voice::Voice>>>,
    pub(crate) room: crate::voice_room::Current,
}

impl AppState {
    /// The screen guests see, while hosting.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub(crate) fn shared_bounds(&self) -> Option<crate::input::DesktopBounds> {
        let pipeline = self.active_pipeline.lock().ok()?;
        *pipeline.as_ref()?.host_controls.as_ref()?.desktop_bounds.lock().ok()?
    }

    pub fn stop_internet_on_exit(&self) {
        self.host_auto_rehost.store(false, Ordering::Release);
        self.room.leave_on_exit();
        #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
        if let Ok(mut tunnel) = self.internet.try_lock() {
            *tunnel = None;
        }
        #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
        if let Ok(mut door) = self.browser_door.lock() {
            *door = None;
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
            internet: Mutex::new(None),
            #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
            browser_door: Default::default(),
            #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
            opening_door: Mutex::new(()),
            haptics: Arc::new(crate::haptics::HapticsConfig::default()),
            active_tx: Arc::new(Mutex::new(None)),
            telemetry: Arc::new(Mutex::new(None)),
            local_relay: Arc::new(Mutex::new(None)),
            seq_counter: Arc::new(AtomicU64::new(1)),
            stream_input_paused: Arc::new(AtomicBool::new(false)),
            touch_gamepad: Arc::new(TouchGamepad::default()),
            session_lifecycle: Mutex::new(()),
            active_forwarder: Mutex::new(None),
            video_channel: Arc::new(StdMutex::new(None)),
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            native_viewer: StdMutex::new(None),
            client_codecs: Arc::new(StdMutex::new(vec![VideoCodec::H264])),
            client_display: Arc::default(),
            audio_denoise_flag: Arc::new(AtomicBool::new(true)),
            runtime_settings: Arc::new(StdMutex::new(VmaXSettingsPayload::default())),
            active_pipeline: Arc::new(StdMutex::new(None)),
            host_auto_rehost: Arc::new(AtomicBool::new(false)),
            last_host_config: Arc::new(StdMutex::new(None)),
            social: Arc::default(),
            voice: Arc::default(),
            room: Default::default(),
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

const CPU_FALLBACK: &str = "The graphics card could not encode, so Desklasso uses the processor and keeps trying the card.";

/// When to try the graphics card again while the processor encodes in its place. A card that
/// never can is tried five times, as each try may hold the picture up for a moment.
#[derive(Default)]
struct HardwareRetry {
    since: Option<Instant>,
    tries: u32,
    told: bool,
}

impl HardwareRetry {
    /// `fallback` while the card is wanted and the processor encodes.
    fn due(&mut self, fallback: bool, now: Instant) -> bool {
        if !fallback {
            *self = Self::default();
            return false;
        }
        let since = *self.since.get_or_insert(now);
        if self.tries == 5 || now.saturating_duration_since(since) < Duration::from_secs(5 << (2 * self.tries).min(6)) {
            return false;
        }
        self.since = Some(now);
        self.tries += 1;
        true
    }

    /// True once, when the first new try is behind us and the processor still encodes.
    fn just_fell_back(&mut self) -> bool {
        self.tries > 0 && !std::mem::replace(&mut self.told, true)
    }
}

#[cfg(test)]
#[test]
fn the_graphics_card_is_tried_again_less_and_less_often() {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let mut retry = HardwareRetry::default();
    let tries: Vec<u64> = (0..3600).filter(|&second| retry.due(true, at(second))).collect();
    assert_eq!(tries, [5, 25, 105, 425, 745]);
    assert!(retry.just_fell_back() && !retry.just_fell_back(), "said once");
    // The card came back, so the next failure starts over.
    assert!(!retry.due(false, at(4000)) && !retry.due(true, at(4001)) && !retry.just_fell_back());
    assert!(retry.due(true, at(4006)));
}

fn emit_packet_log(app: &AppHandle, channel: &str, direction: &str, summary: String) {
    let _ = app.emit(
        "vmax://packet-log",
        PacketLogEntry {
            ts_ms: now_ms(),
            channel: channel.to_string(),
            direction: direction.to_string(),
            summary,
        },
    );
}

fn parse_transport_protocol(raw: &str) -> TransportProtocol {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => TransportProtocol::Auto,
        "raw_udp" | "raw-udp" | "udp" => TransportProtocol::RawUdp,
        _ => TransportProtocol::Quic,
    }
}

fn parse_encoder_mode(raw: &str) -> EncoderModePreference {
    match raw.trim().to_ascii_lowercase().as_str() {
        "software" | "cpu" => EncoderModePreference::Software,
        _ => EncoderModePreference::Hardware,
    }
}

fn map_fec_group_size(redundancy_pct: u8) -> u8 {
    if redundancy_pct == 0 {
        0
    } else {
        (100u16 / u16::from(redundancy_pct.max(1))).clamp(4, 24) as u8
    }
}

fn session_video_budget(target_mbps: u32, upload_mbps: u32, role: SessionRole) -> u32 {
    let target = target_mbps.clamp(1, 200) * 1_000_000;
    match role {
        SessionRole::Host => target.min(crate::bitrate::upload_share(upload_mbps.max(1), 1)),
        SessionRole::Client => target,
    }
}

fn build_network_config(effective_signaling: String, params: &StartSessionParams, role: SessionRole) -> NetworkConfig {
    let max_bps = session_video_budget(params.max_bitrate_mbps, params.host_upload_mbps, role);
    NetworkConfig {
        signaling_url: effective_signaling,
        enable_stun: params.enable_stun,
        protocol: parse_transport_protocol(&params.protocol),
        target_fps: params.framerate.clamp(30, 144),
        jitter_window_ms: params.jitter_window_ms.clamp(8, 80),
        max_bitrate_bps: max_bps,
        initial_bitrate_bps: max_bps,
        fixed_bitrate: params.unlimited_bitrate,
        strict_upload_bps: (role == SessionRole::Host && params.strict_quality)
            .then(|| crate::bitrate::upload_share(params.host_upload_mbps, 1)),
        upload_budget_bps: (role == SessionRole::Host)
            .then(|| crate::bitrate::upload_share(params.host_upload_mbps.max(1), 1)),
        fec_group_size: map_fec_group_size(params.fec_redundancy_pct),
        congestion_sensitivity: params.congestion_sensitivity,
        custom_turn: (!params.turn_server.trim().is_empty()).then(|| {
            (params.turn_server.clone(), params.turn_username.clone(), params.turn_password.clone())
        }),
        relay_plan: if role == SessionRole::Host { host_relay_plan(params) } else { Default::default() },
        direct_only: params.direct_only && !params.relay_only,
        ..Default::default()
    }
}

/// The host's own relays. Keys come from the local secret store, never from the webview.
fn host_relay_plan(params: &StartSessionParams) -> crate::turn_relay::RelayPlan {
    use crate::secret_store as store;
    let url = params.custom_relay_url.trim();
    crate::turn_relay::RelayPlan {
        cloudflare: store::get(store::CLOUDFLARE_KEY_ID).zip(store::get(store::CLOUDFLARE_API_TOKEN)),
        turnix: store::get(store::TURNIX_API_TOKEN),
        metered: store::get(store::METERED_APP).zip(store::get(store::METERED_API_KEY)),
        custom_relay: (!url.is_empty())
            .then(|| store::get(store::CUSTOM_RELAY_SECRET).map(|secret| (url.to_owned(), secret)))
            .flatten(),
        prefer_custom: params.relay_only,
        pause_cloudflare_at_limit: params.pause_cloudflare_at_limit,
    }
}

#[derive(Debug, Serialize)]
pub struct RelaySecretsStatus {
    cloudflare_key_id: bool,
    cloudflare_api_token: bool,
    custom_relay_secret: bool,
    turnix_api_token: bool,
    metered_api_key: bool,
    usage: crate::relay_usage::UsageStatus,
}

fn firebase_config(app: &AppHandle) -> Option<crate::cloud_sync::FirebaseConfig> {
    crate::cloud_sync::FirebaseConfig::load(app.path().app_local_data_dir().ok().as_deref())
}

fn sync_config(app: &AppHandle) -> Result<crate::cloud_sync::FirebaseConfig, String> {
    firebase_config(app).ok_or_else(|| "Account sync is off: add firebase.config.json (see firebase.config.example.json).".into())
}

/// Optional account sync status. Desklasso works fully without it.
#[tauri::command]
pub fn sync_status(app: AppHandle) -> crate::cloud_sync::SyncStatus {
    crate::cloud_sync::status(firebase_config(&app).as_ref())
}

#[tauri::command]
pub async fn sync_email_sign_in(app: AppHandle, email: String, password: String, create: bool) -> Result<crate::cloud_sync::SyncStatus, String> {
    crate::cloud_sync::email_auth(&sync_config(&app)?, &email, &password, create).await
}

#[tauri::command]
pub async fn sync_password_reset(app: AppHandle, email: String) -> Result<(), String> {
    crate::cloud_sync::password_reset(&sync_config(&app)?, &email).await
}

#[tauri::command]
pub async fn sync_google_sign_in(app: AppHandle) -> Result<crate::cloud_sync::SyncStatus, String> {
    use tauri_plugin_opener::OpenerExt;
    let config = sync_config(&app)?;
    crate::cloud_sync::google_auth(&config, |url| app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub fn sync_sign_out() -> Result<(), String> {
    crate::cloud_sync::sign_out()
}

/// Encrypts the relay keys with the Sync PIN and uploads only the ciphertext.
#[tauri::command]
pub async fn sync_upload(
    app: AppHandle,
    pin: String,
    custom_relay_url: Option<String>,
    turn_server: Option<String>,
    turn_username: Option<String>,
    turn_password: Option<String>,
) -> Result<(), String> {
    crate::cloud_sync::upload(&sync_config(&app)?, &pin, custom_relay_url, [turn_server, turn_username, turn_password]).await
}

/// Downloads and decrypts the relay keys into the local secret store. Returns only
/// what the webview edits itself: the relay URL and the TURN login.
#[tauri::command]
pub async fn sync_restore(app: AppHandle, pin: String) -> Result<crate::cloud_sync::SyncedSettings, String> {
    crate::cloud_sync::restore(&sync_config(&app)?, &pin).await
}

/// Shows this device in the account's device list, with its live invite while hosting.
#[tauri::command]
pub async fn account_publish_device(app: AppHandle, device_id: String, invite: Option<String>) -> Result<(), String> {
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| if cfg!(target_os = "android") { "Phone".into() } else { "Computer".into() });
    let device = crate::cloud_sync::AccountDevice {
        id: device_id,
        name,
        platform: std::env::consts::OS.into(),
        invite: invite.filter(|invite| invite.starts_with("vmax://")),
        updated: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
    };
    crate::cloud_sync::publish_device(&sync_config(&app)?, &device).await
}

/// Saves the app settings (the webview strips secrets first) to the account.
#[tauri::command]
pub async fn account_save_settings(app: AppHandle, settings: String, updated: i64) -> Result<(), String> {
    crate::cloud_sync::save_settings(&sync_config(&app)?, &crate::cloud_sync::AccountSettings { settings, updated }).await
}

/// The account's saved app settings, if any.
#[tauri::command]
pub async fn account_load_settings(app: AppHandle) -> Result<Option<crate::cloud_sync::AccountSettings>, String> {
    crate::cloud_sync::load_settings(&sync_config(&app)?).await
}

/// Devices signed in to the same account.
#[tauri::command]
pub async fn account_devices(app: AppHandle) -> Result<Vec<crate::cloud_sync::AccountDevice>, String> {
    crate::cloud_sync::list_devices(&sync_config(&app)?).await
}

/// One friends read or write in the user's Firebase project, as the signed-in user.
#[tauri::command]
pub async fn account_friends(app: AppHandle, call: crate::cloud_sync::FriendsCall) -> Result<crate::cloud_sync::FriendsReply, String> {
    crate::cloud_sync::friends_request(&sync_config(&app)?, &call).await
}

/// Which relay keys are saved (never their values) and this month's Cloudflare usage.
#[tauri::command]
pub fn relay_secrets_status() -> RelaySecretsStatus {
    use crate::secret_store as store;
    RelaySecretsStatus {
        cloudflare_key_id: store::has(store::CLOUDFLARE_KEY_ID),
        cloudflare_api_token: store::has(store::CLOUDFLARE_API_TOKEN),
        custom_relay_secret: store::has(store::CUSTOM_RELAY_SECRET),
        turnix_api_token: store::has(store::TURNIX_API_TOKEN),
        metered_api_key: store::has(store::METERED_APP) && store::has(store::METERED_API_KEY),
        usage: crate::relay_usage::status(),
    }
}

/// Saves relay keys. `None` leaves a key unchanged; an empty string deletes it.
#[tauri::command]
pub fn save_relay_secrets(
    cloudflare_key_id: Option<String>,
    cloudflare_api_token: Option<String>,
    custom_relay_secret: Option<String>,
    turnix_api_token: Option<String>,
    metered_app: Option<String>,
    metered_api_key: Option<String>,
) -> Result<RelaySecretsStatus, String> {
    use crate::secret_store as store;
    if let Some(secret) = custom_relay_secret.as_deref()
        && !secret.is_empty()
        && secret.len() < crate::vmax_relay_wire::MIN_SECRET_LEN
    {
        return Err(format!("The relay secret needs at least {} characters.", crate::vmax_relay_wire::MIN_SECRET_LEN));
    }
    let mut entries = Vec::new();
    for (name, value) in [
        (store::CLOUDFLARE_KEY_ID, &cloudflare_key_id),
        (store::CLOUDFLARE_API_TOKEN, &cloudflare_api_token),
        (store::CUSTOM_RELAY_SECRET, &custom_relay_secret),
        (store::TURNIX_API_TOKEN, &turnix_api_token),
        (store::METERED_APP, &metered_app),
        (store::METERED_API_KEY, &metered_api_key),
    ] {
        if let Some(value) = value {
            entries.push((name, value.trim()));
        }
    }
    store::set_many(&entries)?;
    Ok(relay_secrets_status())
}

/// Serializes a reassembled video frame with a fixed 16-byte header for zero-overhead
/// binary IPC delivery into WebCodecs (`[u32 frame_id BE][u64 ts_us BE][u8 codec][u8 keyframe][u16 host_encode_us_div10 BE]`).
pub(crate) fn build_video_ipc_frame(
    frame_id: u32,
    timestamp_us: u64,
    codec: u8,
    is_keyframe: bool,
    payload: &[u8],
    host_encode_us: u32,
) -> Vec<u8> {
    let encode_us_div10 = (host_encode_us / 10).min(u32::from(u16::MAX)) as u16;
    let mut buf = Vec::with_capacity(16 + payload.len());
    buf.extend_from_slice(&frame_id.to_be_bytes());
    buf.extend_from_slice(&timestamp_us.to_be_bytes());
    buf.push(codec);
    buf.push(u8::from(is_keyframe));
    buf.extend_from_slice(&encode_us_div10.to_be_bytes());
    buf.extend_from_slice(payload);
    buf
}

/// Called by the WebCodecs / PC client renderer after each frame is decoded to record
/// the exact Parsec-style `Decode 5.50ms` stopwatch measurement.
#[tauri::command]
pub fn report_client_decode_latency(decode_us: u32) -> f32 {
    round_2dp(record_decode_latency_us(decode_us))
}

/// Toggles Parsec-style `Constant FPS` mode (when false, static desktops drop to `0.06Mbps`).
#[tauri::command]
pub fn set_constant_fps_mode(enabled: bool) {
    set_constant_fps(enabled);
}

#[cfg(target_os = "windows")]
struct HostPriorityGuard(windows::Win32::System::Threading::PROCESS_CREATION_FLAGS);

#[cfg(target_os = "windows")]
impl HostPriorityGuard {
    fn raise() -> Option<Self> {
        use windows::Win32::System::Threading::{
            ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess,
            GetPriorityClass, HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
            PROCESS_CREATION_FLAGS, SetPriorityClass,
        };
        let process = unsafe { GetCurrentProcess() };
        let previous = PROCESS_CREATION_FLAGS(unsafe { GetPriorityClass(process) });
        if !matches!(
            previous,
            NORMAL_PRIORITY_CLASS
                | ABOVE_NORMAL_PRIORITY_CLASS
                | BELOW_NORMAL_PRIORITY_CLASS
                | IDLE_PRIORITY_CLASS
        ) {
            return None;
        }
        unsafe { SetPriorityClass(process, HIGH_PRIORITY_CLASS) }.ok()?;
        Some(Self(previous))
    }
}

#[cfg(target_os = "windows")]
impl Drop for HostPriorityGuard {
    fn drop(&mut self) {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, GetPriorityClass, HIGH_PRIORITY_CLASS, SetPriorityClass,
        };
        let process = unsafe { GetCurrentProcess() };
        if unsafe { GetPriorityClass(process) } == HIGH_PRIORITY_CLASS.0 {
            let _ = unsafe { SetPriorityClass(process, self.0) };
        }
    }
}

#[cfg(target_os = "windows")]
async fn spawn_host_capture_thread(
    app: AppHandle,
    params: StartSessionParams,
    video_tx: crate::network::VideoSender,
    controls: HostRuntimeControls,
    stop_flag: Arc<AtomicBool>,
    wake_display: bool,
) -> Result<std::thread::JoinHandle<()>, String> {
    use crate::bitrate::CaptureCadence;
    use crate::capture::win::CaptureWorker;
    use crate::encoder::win::{create_encoder, create_hardware_encoder};
    use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_NOSOCKET, MFStartup};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    let (init_tx, init_rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
    let max_bps = controls.target_bitrate_bps.load(Ordering::Relaxed);
    let mut encoder_mode =
        encoder_mode_from_u8(controls.desired_encoder_mode.load(Ordering::Relaxed));
    let active_max_w = controls.desired_max_w.load(Ordering::Relaxed);
    let active_max_h = controls.desired_max_h.load(Ordering::Relaxed);
    let mut target_fps = controls.desired_fps.load(Ordering::Relaxed).clamp(30, 144);
    let frame_pacing = params.frame_pacing;
    let mut encoder_gpu = params.encoder_gpu.clone();
    let nvenc = params.nvenc;
    let preferred_codec = match params.codec.as_str() {
        "h264" => Some(VideoCodec::H264),
        "hevc" => Some(VideoCodec::Hevc),
        "hevc_main10" => Some(VideoCodec::HevcMain10),
        "av1" => Some(VideoCodec::Av1),
        _ => None,
    };
    let full_chroma = params.chroma == "444";
    let prioritize_codec = move |codecs: &mut Vec<VideoCodec>| {
        if !full_chroma {
            codecs.retain(|codec| *codec != VideoCodec::Hevc444);
        } else if let Some(index) = codecs
            .iter()
            .position(|codec| *codec == VideoCodec::Hevc444)
        {
            codecs[..=index].rotate_right(1);
            return;
        }
        if let Some(index) = codecs
            .iter()
            .position(|&codec| Some(codec) == preferred_codec)
        {
            codecs[..=index].rotate_right(1);
        }
    };

    let app_thread = app.clone();
    let thread = std::thread::Builder::new()
        .name("vmax-host-encoder".to_string())
        .spawn(move || {
            crate::transport::raise_thread_priority();
            struct ComMfGuard {
                com: bool,
                mf: bool,
            }
            impl Drop for ComMfGuard {
                fn drop(&mut self) {
                    if self.mf {
                        let _ = unsafe { windows::Win32::Media::MediaFoundation::MFShutdown() };
                    }
                    if self.com {
                        unsafe { CoUninitialize() };
                    }
                }
            }

            let mut init_tx = Some(init_tx);
            let _timer_guard = crate::capture::WindowsTimerPeriod::new();
            let _priority_guard = HostPriorityGuard::raise();
            let _com_mf_guard = ComMfGuard {
                com: unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() },
                mf: unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok() },
            };

            // A sleeping display cannot be captured, so wake it first.
            use windows::Win32::System::Power::{
                ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
            };
            if wake_display {
                use windows::Win32::UI::Input::KeyboardAndMouse::{
                    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput,
                };
                let wake = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dwFlags: MOUSEEVENTF_MOVE,
                            ..Default::default()
                        },
                    },
                };
                unsafe {
                    SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
                    SendInput(&[wake], std::mem::size_of::<INPUT>() as i32);
                }
            }
            // A viewer can move the picture to another screen; Automatic returns to this one.
            let mut selected_display = params.capture_display.clone();
            let open_capture = || CaptureWorker::new(active_max_w, active_max_h, selected_display.as_deref(), controls.desired_fps.clone(), controls.connected.clone(), controls.hardware_cursor.clone());
            let mut first_capture = open_capture();
            let wake_started = Instant::now();
            while wake_display && first_capture.is_err() && wake_started.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(250));
                first_capture = open_capture();
            }
            let mut capturer = Some(
                match first_capture {
                    Ok(c) => c,
                    Err(err) => {
                        if let Some(tx) = init_tx.take() {
                            let _ = tx.send(Err(err));
                        }
                        return;
                    }
                },
            );
            if let (Some(cap), Ok(mut bounds)) = (capturer.as_ref(), controls.desktop_bounds.lock())
            {
                *bounds = Some(cap.desktop_bounds);
            }
            let list_screens = || {
                crate::capture::win::list_displays()
                    .map(|displays| displays.iter().map(crate::capture::win::CaptureDisplay::host_display).collect())
                    .ok()
            };
            controls.publish_screens(list_screens(), Some(None));
            let mut screens_listed = Instant::now();
            // When a viewer's choice of screen was applied, until its picture arrives.
            let mut switched_at: Option<Instant> = None;

            let mut preferred_codecs = vec![VideoCodec::Hevc, VideoCodec::H264];
            prioritize_codec(&mut preferred_codecs);
            let mut current_bitrate = max_bps;
            let mut next_bitrate_retry = Instant::now();
            // Frame rate the encoder's rate control was last configured for.
            let mut applied_fps: u16 = target_fps;
            let mut forced_refresh_frames = 0;
            let mut recent_encoded: std::collections::VecDeque<(u32, u64)> =
                std::collections::VecDeque::with_capacity(16);
            let mut encoder = {
                let cap_ref = match capturer.as_ref() {
                    Some(c) => c,
                    None => return,
                };
                Some(
                    match create_encoder(
                        cap_ref,
                        encoder_mode,
                        &encoder_gpu,
                        &preferred_codecs,
                        target_fps,
                        current_bitrate,
                        frame_pacing,
                        nvenc,
                    ) {
                        Ok(enc) => enc,
                        Err(err) => {
                            if let Some(tx) = init_tx.take() {
                                let _ = tx.send(Err(err));
                            }
                            return;
                        }
                    },
                )
            };

            if let Some(enc_ref) = encoder.as_ref() {
                let label = enc_ref.pipeline_label().to_string();
                if let Some(tx) = init_tx.take() {
                    let _ = tx.send(Ok(label));
                }
            }

            let start_time = Instant::now();
            let mut frame_id: u32 = 1;
            let mut cpu_sample = None;
            let mut encoded_frames: u32 = 0;
            let mut watchdog_encoded = 0u32;
            let mut encode_total_ms = 0.0f32;
            let mut color_submit_total_ms = 0.0f32;
            let mut color_samples = 0u32;
            let mut last_sent_packets = controls.send_backlog.sent_packets();
            let mut capture_sample_at = Instant::now();
            let mut ema_encode_ms: f32 = 0.0;
            let mut last_telemetry = Instant::now();
            let mut sent_bits = crate::telemetry::BitrateCounter::new(Duration::from_secs(1));
            let mut pacing = crate::pacing::FrameCadence::new(Instant::now(), target_fps);
            let mut cadence = CaptureCadence::default();
            let mut adaptive_resolution = crate::bitrate::CaptureResolution::default();
            let mut active_ceiling = (active_max_w, active_max_h);
            let mut applied_sharpness = None;
            // Smoothness guard state: encode-throughput scaling with hysteresis.
            let mut size_guard = EncodeSizeGuard::new(Instant::now());
            let mut encode_fps_limit = EncodeFpsLimit::default();
            let mut link_fps_limit = LinkFpsLimit::default();
            let mut last_idr: Option<(Instant, Duration)> = None;
            let mut hardware_retry = HardwareRetry::default();

            let mut backlog_skips = 0u32;
            let mut told_skips = 0u32;
            let mut slot_started = Instant::now();
            // When the next picture may be encoded; a running schedule, so the average rate is exact.
            let mut next_due = Instant::now();
            let mut capture_errors = 0;
            let mut capture_waiting_since: Option<Instant> = None;
            let mut encode_errors = 0;
            let mut encoder_waiting_since: Option<Instant> = None;
            let mut retry_capture = false;
            let mut retry_delay = Duration::from_millis(15);
            let mut next_retry = Instant::now();
            // Before the mode, so it is dropped after it.
            let mut virtual_screen: Option<crate::virtual_display::Screen> = None;
            let mut virtual_tried = false;
            let mut matched_mode = None;
            let mut attempted_mode = None;
            let mut awake = false;

            while !stop_flag.load(Ordering::Relaxed) {
                // Windows does not count controller play or watching as use, so it would sleep.
                let live = controls.connected.load(Ordering::Relaxed);
                if let Some(choice) = controls.take_display_switch() {
                    let next = choice.clone().or_else(|| params.capture_display.clone());
                    if next != selected_display {
                        emit_packet_log(&app_thread, "CAPTURE", "SCREEN", format!("Showing {}", match next.as_deref() { None => "the main screen", Some(ALL_SCREENS) => "all screens", Some(id) => id }));
                        selected_display = next;
                        drop(encoder.take());
                        drop(capturer.take());
                        // The old screen gets its own mode back; the new one is matched afresh.
                        drop(matched_mode.take());
                        attempted_mode = None;
                        retry_capture = true;
                        retry_delay = Duration::from_millis(15);
                        next_retry = Instant::now();
                        switched_at = Some(Instant::now());
                    }
                    controls.publish_screens(None, Some(choice));
                }
                // Screens come and go while hosting; the menu follows.
                if screens_listed.elapsed() >= Duration::from_secs(5) {
                    screens_listed = Instant::now();
                    controls.publish_screens(list_screens(), None);
                }
                if live != awake {
                    awake = live;
                    unsafe {
                        SetThreadExecutionState(if live {
                            ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                        } else {
                            ES_CONTINUOUS
                        });
                    }
                }
                let viewer = (params.virtual_display && live)
                    .then(|| controls.client_display.lock().ok().and_then(|display| *display))
                    .flatten();
                let next_screen = match viewer {
                    Some(display) if !virtual_tried => {
                        virtual_tried = true;
                        let most = (controls.desired_max_w.load(Ordering::Relaxed), controls.desired_max_h.load(Ordering::Relaxed));
                        let (_, _, hz) = display.constrain(most.0, most.1, controls.desired_fps.load(Ordering::Relaxed));
                        let size = (u32::from(display.screen_width), u32::from(display.screen_height));
                        match crate::virtual_display::Screen::start(size, most, u32::from(hz)) {
                            Ok(screen) => {
                                let name = screen.name().to_owned();
                                virtual_screen = Some(screen);
                                Some(Some(name))
                            }
                            Err(error) => {
                                emit_packet_log(&app_thread, "CAPTURE", "WARN", error);
                                None
                            }
                        }
                    }
                    None if !live && virtual_tried => {
                        virtual_tried = false;
                        virtual_screen.is_some().then(|| params.capture_display.clone())
                    }
                    _ => None,
                };
                if let Some(next) = next_screen {
                    drop(encoder.take());
                    drop(capturer.take());
                    drop(matched_mode.take());
                    if !live {
                        drop(virtual_screen.take());
                    }
                    selected_display = next;
                    attempted_mode = None;
                    retry_capture = true;
                    retry_delay = Duration::from_millis(15);
                    next_retry = Instant::now();
                    switched_at = Some(Instant::now());
                    controls.publish_screens(list_screens(), Some(None));
                }
                // The virtual screen already has the viewer's size.
                if let Some(monitor) = selected_display.as_deref().filter(|id| params.match_viewer_display && virtual_screen.is_none() && *id != ALL_SCREENS) {
                    let requested = controls.connected.load(Ordering::Relaxed).then(|| {
                        controls.client_display.lock().ok().and_then(|display| *display)
                    }).flatten()
                        .filter(|display| display.max_refresh_hz >= 30)
                        .map(|display| {
                            let width = controls.desired_max_w.load(Ordering::Relaxed);
                            let height = controls.desired_max_h.load(Ordering::Relaxed);
                            let fps = controls.desired_fps.load(Ordering::Relaxed);
                            let (_, _, hz) = display.constrain(width, height, fps);
                            let viewer = (u32::from(display.screen_width), u32::from(display.screen_height));
                            ((width, height, u32::from(hz)), viewer)
                        });
                    if requested != attempted_mode {
                        attempted_mode = requested;
                        if matched_mode.is_some() || requested.is_some() {
                            drop(encoder.take());
                            drop(capturer.take());
                            drop(matched_mode.take());
                            if let Some(((width, height, hz), viewer)) = requested {
                                // A tablet or phone that is not 16:9 gets the monitor mode
                                // closest to its own screen shape, so the picture fills it.
                                let modes = crate::capture::win::DisplayMode::modes(monitor);
                                let target = crate::handshake::pick_display_mode(&modes, viewer, (width, height), hz)
                                    .unwrap_or((width, height, hz));
                                match crate::capture::win::DisplayMode::apply(monitor, target) {
                                    Ok(guard) => matched_mode = guard,
                                    Err(error) => emit_packet_log(&app_thread, "CAPTURE", "WARN", error),
                                }
                            }
                            retry_capture = true;
                            next_retry = Instant::now();
                        }
                    }
                }
                let elapsed = capture_sample_at.elapsed();
                if elapsed >= Duration::from_secs(1) {
                    let (captured_frames, capture_time) = capturer
                        .as_ref()
                        .map_or((0, Duration::ZERO), CaptureWorker::take_capture_sample);
                    let capture_fps = (captured_frames as f64 / elapsed.as_secs_f64()).round() as u32;
                    capture_sample_at = Instant::now();
                    let sent_packets = controls.send_backlog.sent_packets();
                    tracing::info!(
                        sent_pkts = sent_packets.saturating_sub(last_sent_packets),
                        cap_fps = capture_fps,
                        capture_ms = capture_time.as_secs_f64() * 1000.0 / f64::from(captured_frames.max(1)),
                        color_submit_ms = ?(color_samples != 0).then(|| color_submit_total_ms / color_samples as f32),
                        encode_ms = encode_total_ms / watchdog_encoded.max(1) as f32,
                        enc_fps = (f64::from(watchdog_encoded) / elapsed.as_secs_f64()).round() as u32,
                        bitrate = current_bitrate,
                        target_ms = pacing.interval().as_secs_f64() * 1000.0,
                        backlog_skips = std::mem::take(&mut backlog_skips),
                        late_total = pacing.late_slots(),
                        "HOST"
                    );
                    last_sent_packets = sent_packets;
                    watchdog_encoded = 0;
                    encode_total_ms = 0.0;
                    color_submit_total_ms = 0.0;
                    color_samples = 0;
                    if controls.connected.load(Ordering::Relaxed) {
                        let app = app_thread.clone();
                        let micros = if retry_capture { 0 } else { (ema_encode_ms * 1000.0) as u32 };
                        tauri::async_runtime::spawn(async move {
                            let state = app.state::<AppState>();
                            if let Some(tx) = state.active_tx.lock().await.as_ref() {
                                let _ = tx.control_tx.try_send(ControlMessage::EncoderLatency {
                                    micros,
                                    capture_fps: Some(capture_fps),
                                });
                            }
                        });
                    }
                }
                if retry_capture && Instant::now() < next_retry {
                    std::thread::sleep(
                        next_retry
                            .saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(15)),
                    );
                    continue;
                }
                let desired_bps = controls.target_bitrate_bps.load(Ordering::Relaxed);
                let max_w = controls.desired_max_w.load(Ordering::Relaxed);
                let max_h = controls.desired_max_h.load(Ordering::Relaxed);
                let max_fps = controls.desired_fps.load(Ordering::Relaxed).clamp(30, 144);
                let constant_fps = crate::capture::is_constant_fps();
                let lock_resolution = crate::capture::is_lock_resolution();
                // More pictures than the viewer's screen can show are dropped there unevenly.
                let next_fps = controls
                    .client_display
                    .lock()
                    .ok()
                    .and_then(|display| *display)
                    .map_or(max_fps, |display| display.constrain(max_w, max_h, max_fps).2);
                let now = Instant::now();
                let pace_fps = if constant_fps {
                    // Constant FPS holds the configured rate until the link is too weak for it.
                    link_fps_limit.fps(now, desired_bps, controls.bitrate_limit_bps.load(Ordering::Relaxed), (max_w, max_h), next_fps)
                } else {
                    cadence.fps(now, desired_bps, next_fps, frame_pacing)
                };
                let pace_fps = encode_fps_limit.fps(now, ema_encode_ms, pace_fps);
                let (next_max_w, next_max_h) = if lock_resolution {
                    // Resolution is fixed by settings: never downscale for
                    // bandwidth, keep encoding the host's configured size.
                    (max_w, max_h)
                } else {
                    adaptive_resolution.ceiling(now, desired_bps, pace_fps, max_w, max_h, frame_pacing)
                };
                // Only adaptive resolution can trade pixels for encode time.
                let frame_budget_ms = 1000.0 / f32::from(pace_fps.max(1));
                if let Some((previous, scale)) = size_guard.update(now, ema_encode_ms, frame_budget_ms, lock_resolution) {
                    emit_packet_log(
                        &app_thread,
                        "VIDEO",
                        "PACING",
                        format!(
                            "Encoder budget guard {:.0}% -> {:.0}% pixels ({:.1} ms encode / {:.1} ms frame)",
                            previous * 100.0,
                            scale * 100.0,
                            ema_encode_ms,
                            frame_budget_ms
                        ),
                    );
                }
                let native = capturer.as_ref().map_or((next_max_w, next_max_h), |cap| (cap.native_width, cap.native_height));
                let (next_max_w, next_max_h) = size_guard.ceiling(native, (next_max_w, next_max_h));
                let upscaling = crate::quality::UpscalingMode::from_u8(
                    controls.upscaling.load(Ordering::Relaxed),
                );
                // The host encodes exactly the resolution selected in settings
                // (never scaled down by an upscaler). Any reconstruction for a
                // smaller or larger client panel happens on the client.
                let sharpness = crate::quality::effective_sharpness(
                    controls.sharpness.load(Ordering::Relaxed),
                    upscaling,
                );
                if Some(sharpness) != applied_sharpness {
                    if let Some(cap) = capturer.as_mut() {
                        cap.set_sharpness(sharpness);
                    }
                    applied_sharpness = Some(sharpness);
                }
                let next_ceiling = (next_max_w, next_max_h);
                let reconfigure_requested = controls
                    .pending_reconfigure
                    .swap(false, Ordering::AcqRel)
                    || active_ceiling != next_ceiling
                    || target_fps != next_fps;
                active_ceiling = next_ceiling;
                if retry_capture || reconfigure_requested {
                    let next_mode = encoder_mode_from_u8(
                        controls.desired_encoder_mode.load(Ordering::Relaxed),
                    );
                    let next_gpu = controls.desired_encoder_gpu.lock().map_or_else(|_| encoder_gpu.clone(), |gpu| gpu.clone());

                    let dims_changed = if retry_capture {
                        true
                    } else if let Some(cap_ref) = capturer.as_ref() {
                        let (new_w, new_h) = cap_ref.fitted(next_max_w, next_max_h);
                        new_w != cap_ref.encode_width || new_h != cap_ref.encode_height
                    } else {
                        false
                    };
                    let fps_or_mode_changed = next_fps != target_fps || next_mode != encoder_mode || next_gpu != encoder_gpu;

                    if dims_changed {
                        drop(encoder.take());
                        drop(capturer.take());
                        match CaptureWorker::new(next_max_w, next_max_h, selected_display.as_deref(), controls.desired_fps.clone(), controls.connected.clone(), controls.hardware_cursor.clone()) {
                            Ok(new_cap) => {
                                switched_at = None;
                                if let Ok(mut bounds) = controls.desktop_bounds.lock() {
                                    *bounds = Some(new_cap.desktop_bounds);
                                }
                                new_cap.set_sharpness(sharpness);
                                capturer = Some(new_cap);
                            }
                            Err(err) => {
                                emit_packet_log(
                                    &app_thread,
                                    "CAPTURE",
                                    "ERR",
                                    format!("Capture resize failed: {err}"),
                                );
                                // A screen a viewer picked that will not open (unplugged, asleep)
                                // gives way to the one hosting started with.
                                if switched_at.is_some_and(|at| at.elapsed() >= Duration::from_secs(3)) {
                                    switched_at = None;
                                    selected_display = params.capture_display.clone();
                                    drop(matched_mode.take());
                                    attempted_mode = None;
                                    controls.publish_screens(list_screens(), Some(None));
                                    emit_packet_log(&app_thread, "CAPTURE", "SCREEN", "That screen could not be shown; back to the main one".into());
                                }
                                retry_capture = true;
                                next_retry = Instant::now() + retry_delay;
                                // Short, so the picture returns soon after a UAC prompt or lock screen.
                                retry_delay = (retry_delay * 2).min(Duration::from_millis(500));
                                continue;
                            }
                        }
                    }

                    if dims_changed || fps_or_mode_changed || encoder.is_none() {
                        target_fps = next_fps;
                        encoder_mode = next_mode;
                        encoder_gpu = next_gpu;
                        encode_fps_limit = EncodeFpsLimit::default();
                        drop(encoder.take());
                        if let Some(cap_ref) = capturer.as_ref() {
                            match create_encoder(
                                cap_ref,
                                encoder_mode,
                                &encoder_gpu,
                                &preferred_codecs,
                                target_fps,
                                current_bitrate,
                                frame_pacing,
                                nvenc,
                            ) {
                                Ok(mut new_enc) => {
                                    new_enc.force_keyframe();
                                    let recovered = retry_capture;
                                    retry_capture = false;
                                    capture_errors = 0;
                                    capture_waiting_since = None;
                                    encode_errors = 0;
                                    encoder_waiting_since = None;
                                    retry_delay = Duration::from_millis(15);
                                    applied_fps = target_fps;
                                    pacing.resync(Instant::now());
                                    emit_packet_log(
                                        &app_thread,
                                        if recovered { "CAPTURE" } else { "VIDEO" },
                                        if recovered { "RECOVER" } else { "RECONF" },
                                        format!(
                                            "{} ({}x{} @ {} FPS)",
                                            new_enc.pipeline_label(),
                                            cap_ref.encode_width,
                                            cap_ref.encode_height,
                                            target_fps
                                        ),
                                    );
                                    encoder = Some(new_enc);
                                }
                                Err(err) => {
                                    emit_packet_log(
                                        &app_thread,
                                        "VIDEO",
                                        "ERR",
                                        format!("Encoder reconfigure failed: {err}"),
                                    );
                                    retry_capture = true;
                                    next_retry = Instant::now() + retry_delay;
                                    retry_delay = (retry_delay * 2).min(Duration::from_secs(2));
                                    continue;
                                }
                            }
                        }
                    }
                }

                let Some(cap) = capturer.as_mut() else {
                    break;
                };
                let Some(enc) = encoder.as_mut() else {
                    break;
                };

                if let Ok(mut pending) = controls.pending_codecs.lock()
                    && let Some(mut new_prefs) = pending.take()
                    && !new_prefs.is_empty()
                {
                    prioritize_codec(&mut new_prefs);
                    let preference_changed = preferred_codecs != new_prefs;
                    preferred_codecs = new_prefs;
                    if preference_changed && preferred_codecs.first() != Some(&enc.codec()) {
                        // Graphics cards allow few encoders at once, so the old one goes first.
                        drop(encoder.take());
                        controls.pending_reconfigure.store(true, Ordering::Release);
                        continue;
                    }
                }

                // The card may only have been busy, or waking up, when it turned the encoder down.
                if hardware_retry.due(encoder_mode == EncoderModePreference::Hardware && !enc.hardware_load_hint(), now)
                    && let Some(mut hardware) = create_hardware_encoder(cap, &encoder_gpu, &preferred_codecs, target_fps, current_bitrate, frame_pacing, nvenc)
                {
                    hardware.force_keyframe();
                    applied_fps = target_fps;
                    ema_encode_ms = 0.0;
                    emit_packet_log(&app_thread, "VIDEO", "ENC", format!("Back on the graphics card: {}", hardware.pipeline_label()));
                    encoder = Some(hardware);
                    continue;
                }
                if hardware_retry.just_fell_back() {
                    emit_packet_log(&app_thread, "VIDEO", "FALLBACK", CPU_FALLBACK.into());
                }

                // NVENC sizes frames and VBV from its frame rate, so a lower pace_fps must reach it too.
                if (desired_bps != current_bitrate || pace_fps != applied_fps)
                    && now >= next_bitrate_retry
                {
                    match enc.reconfigure_bitrate(desired_bps, u32::from(pace_fps)) {
                        Ok(()) => {
                            current_bitrate = desired_bps;
                            applied_fps = pace_fps;
                        }
                        Err(error) => {
                            next_bitrate_retry = now + Duration::from_secs(1);
                            tracing::warn!(%error, desired_bps, "Encoder bitrate change rejected");
                        }
                    }
                }

                if !controls.connected.load(Ordering::Relaxed) {
                    // A new viewer never saw the last IDR, so its request must not coalesce.
                    last_idr = None;
                    capture_waiting_since = None;
                    encoder_waiting_since = None;
                    std::thread::sleep(Duration::from_millis(50));
                    if last_telemetry.elapsed() >= STATS_EVERY {
                        let cpu = sample_cpu_load_pct(&mut cpu_sample);
                        let _ = app_thread.emit(
                            "vmax://hardware-telemetry",
                            HardwareTelemetryPayload {
                                skipped_fps: 0,
                                nvenc_load_pct: 0.0,
                                vram_used_gb: 0.4,
                                vram_total_gb: cap.vram_total_gb,
                                cpu_load_pct: cpu,
                                encode_latency_ms: 0.0,
                                decode_latency_ms: 0.0,
                                fps: 0,
                                pipeline_label: enc.pipeline_label().to_string(),
                            },
                        );
                        last_telemetry = Instant::now();
                    }
                    pacing.resync(Instant::now());
                    continue;
                }

                // Backpressure: when the network worker cannot accept another
                // frame right now, skip this capture slot instead of encoding a
                // frame that can only be dropped. Skipping a slot preserves
                // the encoder's reference chain and avoids another IDR.
                if controls.send_backlog.saturated() {
                    backlog_skips += 1;
                    told_skips += 1;
                    (capture_waiting_since, encoder_waiting_since) = (None, None);
                    pacing.set_fps(pace_fps);
                    pacing.wait_next_frame();
                    continue;
                }

                // Pointer policy is a live setting: the host draws the cursor
                // into the frame unless the viewer paints its own.
                cap.set_pointer_overlay(controls.hardware_cursor.load(Ordering::Relaxed));
                let force_frame = controls.force_idr.load(Ordering::Acquire)
                    || controls.force_intra_refresh.load(Ordering::Acquire) > 0
                    || forced_refresh_frames > 0;
                let valid_frame = match cap.latest_frame(force_frame || constant_fps) {
                    Ok(true) => {
                        capture_errors = 0;
                        capture_waiting_since = None;
                        true
                    }
                    Ok(false) if cap.has_valid_frame() => false,
                    Ok(false) => {
                        let waiting = capture_waiting_since.get_or_insert_with(Instant::now);
                        if waiting.elapsed() >= Duration::from_secs(2) {
                            drop(encoder.take());
                            drop(capturer.take());
                            retry_capture = true;
                            next_retry = Instant::now() + retry_delay;
                            continue;
                        }
                        false
                    }
                    Err(err) => {
                        capture_errors += 1;
                        if capture_errors == 1 {
                            emit_packet_log(&app_thread, "CAPTURE", "WARN", err);
                        }
                        if cap.needs_recovery() || capture_errors >= 3 {
                            drop(encoder.take());
                            drop(capturer.take());
                            retry_capture = true;
                            next_retry = Instant::now() + retry_delay;
                            let _ = app_thread.emit(
                                "vmax://hardware-telemetry",
                                HardwareTelemetryPayload {
                                    pipeline_label: "Waiting for Windows display".into(),
                                    ..Default::default()
                                },
                            );
                            continue;
                        }
                        false
                    }
                };
                let discontinuity = cap.take_capture_discontinuity();
                if discontinuity && !valid_frame {
                    controls.force_idr.store(true, Ordering::Release);
                    last_idr = None;
                }
                if valid_frame {
                    // An IDR still on its way answers repeat requests; another one only adds a burst.
                    // A request inside the window is kept pending, not dropped, so it is served when the window ends.
                    let idr_requested = !last_idr.is_some_and(|(at, window)| at.elapsed() < window)
                        && controls.force_idr.swap(false, Ordering::AcqRel);
                    if idr_requested || discontinuity {
                        controls.force_intra_refresh.store(0, Ordering::Release);
                        controls
                            .invalidate_after_frame_id
                            .store(u32::MAX, Ordering::Release);
                        forced_refresh_frames = 0;
                        recent_encoded.clear();
                        enc.force_keyframe();
                    } else {
                        let good_id = controls
                            .invalidate_after_frame_id
                            .swap(u32::MAX, Ordering::AcqRel);
                        let refresh_frames = controls.force_intra_refresh.swap(0, Ordering::AcqRel);
                        let mut rpi_handled = false;
                        if good_id != u32::MAX
                            && recent_encoded.iter().any(|&(fid, _)| fid == good_id)
                        {
                            let lost_ts: Vec<u64> = recent_encoded
                                .iter()
                                .filter_map(|&(fid, ts)| {
                                    let diff = fid.wrapping_sub(good_id);
                                    if diff > 0 && diff <= 16 {
                                        Some(ts)
                                    } else {
                                        None
                                    }
                                })
                                .collect();
                            if !lost_ts.is_empty()
                                && lost_ts.len() <= 3
                                && enc.invalidate_ref_frames(&lost_ts)
                            {
                                recent_encoded.retain(|&(fid, _)| {
                                    let diff = fid.wrapping_sub(good_id);
                                    diff == 0 || diff > 16
                                });
                                rpi_handled = true;
                            }
                        }
                        if !rpi_handled && refresh_frames > 0 {
                            forced_refresh_frames = refresh_frames;
                            enc.request_intra_refresh(refresh_frames);
                        }
                    }
                    let enc_started = Instant::now();
                    let captured = cap.take_captured();
                    let ts_us = start_time.elapsed().as_micros() as u64;
                    match enc.encode(cap, ts_us) {
                        Ok(Some(au)) => {
                            encode_errors = 0;
                            encoder_waiting_since = None;
                            forced_refresh_frames = forced_refresh_frames.saturating_sub(1);
                            ema_encode_ms = enc.last_encode_latency_ms();
                            let color_ms = enc.last_color_submit_ms();
                            if let Some(ms) = color_ms {
                                color_submit_total_ms += ms;
                                color_samples += 1;
                            }
                            encode_total_ms += (enc_started.elapsed().as_secs_f32() * 1000.0
                                - color_ms.unwrap_or(0.0)).max(0.0);
                            encoded_frames += 1;
                            watchdog_encoded += 1;

                            let meta = {
                                let mut meta =
                                    crate::telemetry::FrameTelemetry::full_range_hardware(
                                        crate::nvenc::CodecId::for_codec(au.codec).wire_id(),
                                        cap.encode_width as u16,
                                        cap.encode_height as u16,
                                    );
                                if !enc.hardware_load_hint() {
                                    meta.chroma_and_range &= !crate::telemetry::FLAG_HARDWARE;
                                }
                                if au.codec == VideoCodec::Hevc444 {
                                    meta.chroma_and_range |= crate::telemetry::FLAG_444;
                                }
                                meta.host_encode_us = au.host_encode_us;
                                // A repeated picture has no capture time of its own.
                                meta.capture_to_send_us =
                                    captured.map_or(au.host_encode_us, |at| at.elapsed().as_micros() as u32);
                                meta
                            };
                            sent_bits.add(au.payload.len(), Instant::now());
                            if au.is_keyframe {
                                recent_encoded.clear();
                                last_idr = Some((Instant::now(), idr_arrival_window(
                                    crate::capture::latest_network_latency_ms() * 2.0,
                                    au.payload.len(),
                                    controls.target_bitrate_bps.load(Ordering::Relaxed),
                                )));
                            }
                            if recent_encoded.len() >= 16 {
                                recent_encoded.pop_front();
                            }
                            recent_encoded.push_back((frame_id, ts_us));
                            let out = OutboundVideoFrame {
                                meta,
                                frame_id,
                                timestamp_us: ts_us,
                                // Queue age starts after encode: the 30 ms send deadline at 30 fps is
                                // shorter than a Media Foundation encode, which made every delta "stale".
                                captured_at: Instant::now(),
                                fps: pace_fps,
                                codec: au.codec,
                                is_keyframe: au.is_keyframe,
                                payload: Bytes::from(au.payload),
                            };
                            frame_id = frame_id.wrapping_add(1);
                            if video_tx.publish(out).is_err() {
                                controls.force_intra_refresh.store(5, Ordering::Release);
                            }
                        }
                        Ok(None) => {
                            let waiting = encoder_waiting_since.get_or_insert(enc_started);
                            if waiting.elapsed() >= Duration::from_secs(1) {
                                emit_packet_log(
                                    &app_thread,
                                    "VIDEO",
                                    "WARN",
                                    "Encoder stopped producing frames. Restarting capture.".into(),
                                );
                                encode_errors = 3;
                            }
                        }
                        Err(err) => {
                            encode_errors += 1;
                            if encode_errors == 1 {
                                emit_packet_log(
                                    &app_thread,
                                    "VIDEO",
                                    "WARN",
                                    format!("Encode drop: {err}"),
                                );
                            }
                            enc.force_keyframe();
                        }
                    }
                    // Feed the measured capture+encode cost back into the
                    // cadence so the next capture starts early enough to land
                    // on the deadline on this specific host.
                    pacing.note_encode(enc_started.elapsed());
                    if encode_errors >= 3 {
                        drop(encoder.take());
                        drop(capturer.take());
                        retry_capture = true;
                        next_retry = Instant::now() + retry_delay;
                        retry_delay = (retry_delay * 2).min(Duration::from_secs(2));
                        continue;
                    }
                }

                if last_telemetry.elapsed() >= STATS_EVERY {
                    let elapsed_s = last_telemetry.elapsed().as_secs_f32().max(0.001);
                    let fps_now = (encoded_frames as f32 / elapsed_s).round() as u32;
                    encoded_frames = 0;
                    let cpu = sample_cpu_load_pct(&mut cpu_sample);
                    let hw_hint = enc.hardware_load_hint();
                    let gpu_pct = if hw_hint {
                        ((ema_encode_ms / (1000.0 / f32::from(target_fps))) * 48.0).clamp(4.0, 95.0)
                    } else {
                        0.0
                    };
                    let label = enc.pipeline_label().to_string();
                    let _ = app_thread.emit(
                        "vmax://hardware-telemetry",
                        HardwareTelemetryPayload {
                            skipped_fps: (std::mem::take(&mut told_skips) as f32 / elapsed_s).round() as u32,
                            nvenc_load_pct: (gpu_pct * 10.0).round() / 10.0,
                            vram_used_gb: if hw_hint { 1.1 } else { 0.4 },
                            vram_total_gb: cap.vram_total_gb,
                            cpu_load_pct: cpu,
                            encode_latency_ms: round_2dp(ema_encode_ms),
                            decode_latency_ms: round_2dp(latest_decode_latency_ms()),
                            fps: fps_now,
                            pipeline_label: label.clone(),
                        },
                    );
                    sent_bits.add(0, Instant::now());
                    let _ = app_thread.emit(
                        "vmax://parsec-telemetry",
                        ParsecTelemetryPayload {
                            capture_ms: 0.0,
                            smoothing_ms: 0.0,
                            render_ms: 0.0,
                            decode_ms: round_2dp(latest_decode_latency_ms()),
                            encode_ms: round_2dp(ema_encode_ms),
                            network_ms: round_2dp(crate::capture::latest_network_latency_ms()),
                            bitrate_mbps: round_2dp(sent_bits.mbps()),
                            pipeline_label: label,
                        },
                    );
                    last_telemetry = Instant::now();
                }

                pacing.set_fps(pace_fps);
                // Encode when the desktop presents instead of on a grid that beats against it.
                // `next_due` keeps a faster desktop from raising the fps; a picture may come 1/8 slot early.
                let interval = pacing.interval();
                if valid_frame {
                    next_due = next_frame_due(next_due, slot_started, interval);
                }
                crate::transport::spin_sleep_until(next_due.checked_sub(interval / 8).unwrap_or(next_due));
                // A present that is slightly late must beat the repeat constant FPS would send.
                let slack = if constant_fps { interval / 8 } else { Duration::ZERO };
                let grid = (pacing.next_deadline() + slack).min(Instant::now() + Duration::from_millis(32));
                if cap.wait_frame(grid) {
                    pacing.resync(Instant::now());
                } else {
                    // Static desktop: repeat or skip on the grid as before.
                    pacing.wait_next_frame();
                }
                slot_started = Instant::now();
            }
            drop(encoder.take());
            drop(capturer.take());
        })
        .map_err(|e| format!("failed to spawn host capture thread: {e}"))?;

    match init_rx.await {
        Ok(Ok(label)) => {
            emit_packet_log(&app, "CAPTURE", "INIT", format!("Initialized {label}"));
            Ok(thread)
        }
        Ok(Err(err)) => {
            let _ = thread.join();
            Err(err)
        }
        Err(_) => {
            let _ = thread.join();
            Err("host capture thread exited before reporting initialization status".to_string())
        }
    }
}

#[cfg(target_os = "linux")]
async fn spawn_host_capture_thread(
    app: AppHandle,
    params: StartSessionParams,
    video_tx: crate::network::VideoSender,
    controls: HostRuntimeControls,
    stop_flag: Arc<AtomicBool>,
    _wake_display: bool,
) -> Result<std::thread::JoinHandle<()>, String> {
    host_linux::spawn(app, params, video_tx, controls, stop_flag).await
}

#[cfg(target_os = "android")]
async fn spawn_host_capture_thread(
    app: AppHandle,
    params: StartSessionParams,
    video_tx: crate::network::VideoSender,
    controls: HostRuntimeControls,
    stop_flag: Arc<AtomicBool>,
    _wake_display: bool,
) -> Result<std::thread::JoinHandle<()>, String> {
    host_android::spawn(app, params, video_tx, controls, stop_flag).await
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
async fn spawn_host_capture_thread(
    _app: AppHandle,
    _params: StartSessionParams,
    _video_tx: crate::network::VideoSender,
    _controls: HostRuntimeControls,
    _stop_flag: Arc<AtomicBool>,
    _wake_display: bool,
) -> Result<std::thread::JoinHandle<()>, String> {
    Err("Hosting needs a Windows or Linux PC".to_string())
}

struct EventForwarderContext {
    app: AppHandle,
    role: SessionRole,
    protocol: TransportProtocol,
    video_channel: Arc<StdMutex<Option<VideoDelivery>>>,
    host_controls: Option<HostRuntimeControls>,
    playback_sink: Option<Arc<StdMutex<Option<AudioPlaybackHandle>>>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
pub struct NativeVideoState {
    pub active: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[tauri::command]
pub fn native_video_state(_state: State<'_, AppState>) -> NativeVideoState {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        native_route_state(native_playback(&_state))
    }
    #[cfg(target_os = "android")]
    {
        let (width, height) = match crate::android_jni::video_size() {
            Some((width, height)) => (Some(width), Some(height)),
            None => (None, None),
        };
        NativeVideoState {
            active: crate::android_jni::native_route(),
            width,
            height,
        }
    }
    #[cfg(not(any(target_os = "android", target_os = "windows", target_os = "linux")))]
    {
        NativeVideoState {
            active: false,
            width: None,
            height: None,
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn native_playback(state: &AppState) -> native_client::Playback {
    state.native_viewer.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        .map(native_client::Viewer::playback).unwrap_or_default()
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn native_route_state(playback: native_client::Playback) -> NativeVideoState {
    let size = playback.size.filter(|_| !playback.failed);
    NativeVideoState {
        active: size.is_some(),
        width: size.map(|(width, _)| width),
        height: size.map(|(_, height)| height),
    }
}

/// Why the graphics card isn't playing the stream directly, while it isn't.
#[cfg(target_os = "windows")]
#[tauri::command]
pub fn native_video_problem(state: State<'_, AppState>) -> Option<String> {
    if !crate::graphics::native_d3d11_allowed() {
        return Some("Viewer graphics isn't set to Direct3D 11, or it doesn't work on this PC".into());
    }
    state.native_viewer.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(native_client::Viewer::problem)
}

#[cfg(target_os = "windows")]
#[tauri::command]
pub fn native_d3d11_backend_state(state: State<'_, AppState>) -> crate::native_d3d11::NativeD3D11BackendState {
    crate::native_d3d11::state(native_route_state(native_playback(&state)).active)
}

fn register_session<'a>(
    mut handle: SessionHandle,
    state: &'a AppState,
    ctx: EventForwarderContext,
) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
    Box::pin(async move {
        let session_tx = handle.tx.clone();
        *state.active_tx.lock().await = Some(session_tx.clone());
        *state.telemetry.lock().await = Some(Arc::clone(&handle.telemetry));

        let social = state.social.clone();
        let voice = state.voice.clone();
        let haptics = state.haptics.clone();
        #[cfg(target_os = "android")]
        let touch = state.touch_gamepad.clone();
        let forwarder = tauri::async_runtime::spawn(async move {
            let _recording = (ctx.role == SessionRole::Client).then_some(crate::recording::EndWithStream);
            #[cfg(target_os = "windows")]
            let _privacy = (ctx.role == SessionRole::Host).then_some(crate::privacy::ShowWhenDone);
            let mut guest_connected = false;
            let mut video_rx_count: u64 = 0;
            let mut audio_rx_count: u64 = 0;
            let mut input_rx_count: u64 = 0;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut gamepad: Option<HostGamepad> = None;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut player_pads: [Option<HostGamepad>; crate::net::host::MAX_PLAYERS] = Default::default();
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut player_ports = [None; crate::net::host::MAX_PLAYERS];
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut player_rumble = [crate::haptics::Rumble::default(); crate::net::host::MAX_PLAYERS];
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut reported_port = None;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut last_pad_reconnect: Option<Instant> = None;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut held_inputs: [HeldRemoteInputs; crate::net::host::MAX_PLAYERS] = Default::default();
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut turn = crate::input::turn::InputTurn::default();
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut shown_turn: Option<usize> = None;
            #[cfg(target_os = "windows")]
            let _host_activity = (ctx.role == SessionRole::Host).then(crate::input::host_activity::Watch::start);
            // Viewers that show a menu of the host's screens, and the menu they last got.
            let mut screen_viewers = [false; crate::net::host::MAX_PLAYERS];
            let mut legacy_screen_viewer = false;
            let mut screens_sent = None;
            // What each guest may use as last applied here, and as last told to it.
            let mut control_applied = [GUEST_ALL; crate::net::host::MAX_PLAYERS];
            let mut control_told = [None; crate::net::host::MAX_PLAYERS];
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut last_input_rejection: Option<Instant> = None;
            #[cfg(target_os = "windows")]
            let mut elevation_check: Option<(Instant, bool)> = None;
            // Told to the viewer so it can lock its mouse while a game hides the cursor.
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut cursor_was_hidden = false;
            #[cfg(target_os = "windows")]
            let remote_taps = (ctx.role == SessionRole::Host).then(|| {
                crate::input::text_focus::watch_remote_taps(session_tx.control_tx.clone())
            });
            #[cfg(target_os = "linux")]
            let remote_taps = (ctx.role == SessionRole::Host).then(|| {
                crate::input::text_focus_linux::watch_remote_taps(session_tx.control_tx.clone())
            });
            let mut client_gamepad: Option<ClientGamepad> = None;
            let mut client_fps_frames: u32 = 0;
            let mut last_client_telemetry = Instant::now();
            // The last snapshot the interface got.
            let mut told = (Instant::now(), ConnectionPhase::Idle);
            let mut client_cpu_sample = None;
            let mut client_metrics = crate::telemetry::TelemetryCore::new();
            if ctx.role == SessionRole::Client {
                crate::capture::reset_client_decode_latency();
            }
            let mut client_has_video = false;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut last_native_playback = native_client::Playback::default();
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut native_sample = (Instant::now(), 0u64, last_native_playback, 0u64);
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut last_shown = last_native_playback;
            #[cfg(target_os = "android")]
            let mut native_video_route: Option<bool> = None;
            #[cfg(target_os = "android")]
            let mut last_native_render_count = crate::android_jni::rendered_frames();
            #[cfg(target_os = "android")]
            let mut last_timing = crate::android_jni::playback_timing();
            // Seconds in a row the hardware decoder got frames but showed none. One such
            // second is normal while it waits for a keyframe after a lost frame.
            #[cfg(target_os = "android")]
            let mut native_stalled_seconds = 0u8;
            #[cfg(target_os = "android")]
            let mut native_progress = (
                Instant::now(), 0u64, last_native_render_count, 0u64, crate::android_jni::playback_timing(),
            );
            #[cfg(target_os = "android")]
            let mut native_video_size: Option<(u32, u32)> = None;

            use crate::haptics::{self, Rumble};
            let mut rumble_tick = tokio::time::interval(haptics::REFRESH);
            rumble_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut rumble_at: Option<Instant> = None;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let mut last_host_rumble = Rumble::default();

            loop {
                let ev = tokio::select! {
                    event = handle.event_rx.recv() => match event {
                        Some(event) => event,
                        None => break,
                    },
                    _ = rumble_tick.tick() => {
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if let Some(host) = ctx.host_controls.as_ref() {
                            let exclusive = host.exclusive_input.load(Ordering::Relaxed);
                            let host_used = last_host_input();
                            let now = Instant::now();
                            // The host took over: whatever the guest held down goes up at once.
                            if exclusive && crate::input::turn::host_active(now, host_used) {
                                held_inputs.iter_mut().for_each(HeldRemoteInputs::release_all);
                            }
                            let holding = turn.last().is_some_and(|slot| held_inputs[slot].holding());
                            let holder = turn.holder(now, holding, host_used).filter(|_| exclusive);
                            if holder != shown_turn {
                                shown_turn = holder;
                                let _ = ctx.app.emit("vmax://input-turn", holder);
                            }
                        }
                        if let Some(host) = ctx.host_controls.as_ref() {
                            for slot in 0..control_told.len() {
                                let allowed = host.slot_guest_input(Some(slot));
                                let lost = control_applied[slot] & !allowed;
                                control_applied[slot] = allowed;
                                // Whatever it held down goes up at once.
                                #[cfg(any(target_os = "windows", target_os = "linux"))]
                                {
                                    if lost & GUEST_KEYBOARD != 0 {
                                        held_inputs[slot].release_keyboard();
                                    }
                                    if lost & GUEST_MOUSE != 0 {
                                        held_inputs[slot].release_mouse();
                                    }
                                    if lost & GUEST_CONTROLLER != 0
                                        && let Some(pad) = player_pads[slot].as_mut()
                                    {
                                        let _ = pad.neutralize();
                                    }
                                }
                                #[cfg(not(any(target_os = "windows", target_os = "linux")))]
                                let _ = lost;
                                // A guest that can't be told yet is told once it can.
                                if control_told[slot] != Some(allowed)
                                    && session_tx.hybrid.as_ref().is_some_and(|group| group.send_social(&control_message(slot, allowed)))
                                {
                                    control_told[slot] = Some(allowed);
                                }
                            }
                        }
                        if let Some(host) = ctx.host_controls.as_ref()
                            && (legacy_screen_viewer || screen_viewers.contains(&true))
                        {
                            let key = host.screens_key();
                            if screens_sent != Some(key) {
                                screens_sent = Some(key);
                                if let Some(group) = session_tx.hybrid.as_ref() {
                                    for slot in (0..screen_viewers.len()).filter(|slot| screen_viewers[*slot]) {
                                        group.control(slot, host.screens_message(slot));
                                    }
                                } else if legacy_screen_viewer {
                                    let _ = session_tx.control_tx.try_send(host.screens_message(0));
                                }
                            }
                        }
                        let settings = haptics.get();
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if let Some(host) = ctx.host_controls.as_ref() {
                            if let Some(group) = session_tx.hybrid.as_ref() {
                                for (slot, pad) in player_pads.iter().enumerate() {
                                    let motors = if settings.enabled && host.slot_guest_input(Some(slot)) & GUEST_CONTROLLER != 0 {
                                        pad.as_ref().map_or(Rumble::default(), HostGamepad::rumble).scaled(settings.intensity)
                                    } else { Rumble::default() };
                                    if motors != Rumble::default() || player_rumble[slot] != motors {
                                        group.rumble(slot, motors);
                                        player_rumble[slot] = motors;
                                    }
                                }
                            }
                            let motors = if settings.enabled && host.slot_guest_input(None) & GUEST_CONTROLLER != 0 {
                                gamepad.as_ref().map_or(Rumble::default(), HostGamepad::rumble).scaled(settings.intensity)
                            } else { Rumble::default() };
                            if motors != Rumble::default() || last_host_rumble != motors {
                                session_tx.haptics_tx.send_replace(motors);
                                last_host_rumble = motors;
                            }
                        }
                        if rumble_at.is_some_and(|at| at.elapsed() >= haptics::LEASE || !settings.enabled || settings.intensity == 0) {
                            #[cfg(any(target_os = "windows", target_os = "linux"))]
                            if let Some(pad) = client_gamepad.as_mut() { pad.rumble(Rumble::default()); }
                            #[cfg(target_os = "android")]
                            haptics::deliver_android(Rumble::default(), false);
                            rumble_at = None;
                        }
                        continue;
                    }
                };
                match ev {
                    NetworkEvent::RumbleReceived(packet) if client_gamepad.is_some() => {
                        let settings = haptics.get();
                        let packet = if settings.enabled {
                            packet.scaled(settings.intensity)
                        } else {
                            Rumble::default()
                        };
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if let Some(pad) = client_gamepad.as_mut() {
                            pad.rumble(packet);
                        }
                        #[cfg(target_os = "android")]
                        haptics::deliver_android(packet, touch.reading().is_some());
                        rumble_at = (packet != Rumble::default()).then(Instant::now);
                    }
                    NetworkEvent::RumbleReceived(_) => {}
                    NetworkEvent::TelemetryUpdated(snapshot) => {
                        crate::qos::observe_stream(&snapshot);
                        // Record one-way Network latency (RTT / 2) in microseconds for Parsec overlay
                        record_network_rtt_us((snapshot.rtt_ms.max(0.0) * 1000.0) as u32);

                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if let Some(host) = ctx.host_controls.as_ref() {
                            // Each guest's own limits decide whether its held keys and buttons go up.
                            for (slot, held) in held_inputs.iter_mut().enumerate() {
                                let allowed = host.slot_guest_input(Some(slot));
                                if allowed & GUEST_KEYBOARD == 0 {
                                    held.release_keyboard();
                                }
                                if allowed & GUEST_MOUSE == 0 {
                                    held.release_mouse();
                                }
                            }
                            let allowed = host.slot_guest_input(None);
                            if let Some(group) = session_tx.hybrid.as_ref() {
                                for (slot, pad) in player_pads.iter_mut().enumerate() {
                                    let port = if host.slot_guest_input(Some(slot)) & GUEST_CONTROLLER != 0 {
                                        pad.as_mut().and_then(HostGamepad::windows_port)
                                    } else {
                                        if let Some(pad) = pad.as_mut() { let _ = pad.neutralize(); }
                                        None
                                    };
                                    if port != player_ports[slot] {
                                        group.control(slot, ControlMessage::GamepadPort { port });
                                        player_ports[slot] = port;
                                    }
                                    if let Some(pad) = pad.as_mut() { let _ = pad.expire(); }
                                }
                            }
                            let port = if allowed & GUEST_CONTROLLER != 0 {
                                gamepad.as_mut().and_then(HostGamepad::windows_port)
                            } else {
                                None
                            };
                            if port != reported_port
                                && session_tx
                                    .control_tx
                                    .try_send(ControlMessage::GamepadPort { port })
                                    .is_ok()
                            {
                                reported_port = port;
                            }
                            if allowed & GUEST_CONTROLLER == 0
                                && let Some(pad) = gamepad.as_mut()
                            {
                                let _ = pad.neutralize();
                            }
                        }
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if let Some(gamepad) = gamepad.as_mut()
                            && let Err(err) = gamepad.expire()
                        {
                            emit_packet_log(&ctx.app, "INPUT", "ERROR", err);
                        }
                        if ctx.role == SessionRole::Client && client_has_video {
                            client_metrics.on_rtt(snapshot.rtt_ms as f32);
                            let due = last_client_telemetry.elapsed() >= STATS_EVERY;
                            let mut tick = client_metrics.tick();
                            tick.decode_ms = latest_decode_latency_ms();
                            tick.bitrate_mbps = snapshot.media_bitrate_mbps;
                            if snapshot.audio_packets_rx == 0 {
                                tick.audio = "No audio received".into();
                            }
                            let device = if tick.hardware {
                                "Hardware"
                            } else {
                                "Software"
                            };
                            let label = format!(
                                "{device} {} {}x{} {} {} ({})",
                                tick.codec,
                                tick.width,
                                tick.height,
                                tick.chroma,
                                tick.range,
                                tick.audio,
                            );
                            let bridge_drops = ctx.video_channel.lock().ok()
                                .and_then(|delivery| delivery.as_ref().map(|delivery| delivery.superseded))
                                .unwrap_or(0);
                            #[cfg(target_os = "android")]
                            let decoder_drops = bridge_drops.saturating_add(crate::android_jni::backlog_drops());
                            #[cfg(any(target_os = "windows", target_os = "linux"))]
                            let decoder_drops = bridge_drops.saturating_add(native_playback(&ctx.app.state::<AppState>()).dropped);
                            #[cfg(not(any(target_os = "android", target_os = "windows", target_os = "linux")))]
                            let decoder_drops = bridge_drops;
                            if due {
                                let _ = ctx.app.emit("vmax://decoder-queue-drops", decoder_drops);
                            }
                            let elapsed = last_client_telemetry.elapsed().as_secs_f32().max(0.001);
                            #[allow(unused_mut)]
                            let mut displayed_frames = client_fps_frames;
                            #[allow(unused_mut)]
                            let (mut render_ms, mut smoothing_ms) = (0.0, 0.0);
                            #[cfg(any(target_os = "windows", target_os = "linux"))]
                            {
                                let playback = native_playback(&ctx.app.state::<AppState>());
                                let native = native_route_state(playback);
                                if native != native_route_state(last_native_playback) {
                                    let _ = ctx.app.emit("vmax://native-video", native);
                                }
                                if playback.failed && !last_native_playback.failed {
                                    let _ = session_tx.control_tx.try_send(ControlMessage::RequestKeyframe {
                                        last_good_frame_id: None,
                                        reason: "Native decoder switched to WebCodecs".into(),
                                    });
                                    // H.265 that failed here is off the list now.
                                    #[cfg(target_os = "linux")]
                                    send_viewer_codecs(&ctx.app.state::<AppState>(), &session_tx);
                                }
                                if native.active {
                                    displayed_frames = playback.presented.saturating_sub(last_shown.presented) as u32;
                                    let seconds = native_sample.0.elapsed().as_secs_f64();
                                    if seconds >= 1.0 {
                                        let decoded = playback.decoded.saturating_sub(native_sample.2.decoded);
                                        let attempts = playback.render_attempts.saturating_sub(native_sample.2.render_attempts);
                                        tracing::info!(
                                            recv_pkts = snapshot.video_packets_rx.saturating_sub(native_sample.1),
                                            recv_fps = (snapshot.video_frames_rx.saturating_sub(native_sample.3) as f64 / seconds).round() as u32,
                                            dec_fps = (decoded as f64 / seconds).round() as u32,
                                            decode_ms = playback.decode_us.saturating_sub(native_sample.2.decode_us) as f64 / (1000.0 * decoded.max(1) as f64),
                                            render_submit_ms = playback.render_submit_us.saturating_sub(native_sample.2.render_submit_us) as f64 / (1000.0 * attempts.max(1) as f64),
                                            render_fps = (playback.presented.saturating_sub(native_sample.2.presented) as f64 / seconds).round() as u32,
                                            net_rtt_ms = snapshot.rtt_ms, path = ?snapshot.connection_path, "CLIENT");
                                        native_sample = (Instant::now(), snapshot.video_packets_rx, playback, snapshot.video_frames_rx);
                                    }
                                } else {
                                    native_sample = (Instant::now(), snapshot.video_packets_rx, playback, snapshot.video_frames_rx);
                                }
                                last_native_playback = playback;
                                if due {
                                    let pictures = playback.render_attempts.saturating_sub(last_shown.render_attempts);
                                    render_ms = average_ms(playback.render_submit_us, last_shown.render_submit_us, pictures);
                                    smoothing_ms = average_ms(playback.wait_us, last_shown.wait_us, pictures);
                                    last_shown = playback;
                                }
                            }
                            #[cfg(target_os = "android")]
                            {
                                let count = crate::android_jni::rendered_frames();
                                let timing = crate::android_jni::playback_timing();
                                if native_video_route != Some(true) {
                                    native_progress = (Instant::now(), snapshot.video_packets_rx, count, snapshot.video_frames_rx, timing);
                                } else if native_progress.0.elapsed() >= Duration::from_secs(1) {
                                    let packets = snapshot.video_packets_rx.saturating_sub(native_progress.1);
                                    let seconds = native_progress.0.elapsed().as_secs_f64();
                                    let fps = (count.saturating_sub(native_progress.2) as f64 / seconds).round() as u32;
                                    let previous = native_progress.4;
                                    let received = snapshot.video_frames_rx.saturating_sub(native_progress.3);
                                    let decoded = timing.decoded.saturating_sub(previous.decoded);
                                    tracing::info!(
                                        dropped_total = snapshot.video_frames_dropped,
                                        fec_total = snapshot.fec_recovered_shards,
                                        udp_missing_total = snapshot.udp_missing_data_packets,
                                        recv_pkts = packets,
                                        recv_fps = (snapshot.video_frames_rx.saturating_sub(native_progress.3) as f64 / seconds).round() as u32,
                                        dec_fps = (timing.decoded.saturating_sub(previous.decoded) as f64 / seconds).round() as u32,
                                        decode_ms = timing.decode_us.saturating_sub(previous.decode_us) as f64
                                            / (1000.0 * timing.decode_samples.saturating_sub(previous.decode_samples).max(1) as f64),
                                        render_ms = timing.render_us.saturating_sub(previous.render_us) as f64
                                            / (1000.0 * timing.render_samples.saturating_sub(previous.render_samples).max(1) as f64),
                                        render_fps = fps, net_rtt_ms = snapshot.rtt_ms,
                                        path = ?snapshot.connection_path, "CLIENT"
                                    );
                                    // Only blame MediaCodec when whole frames reached it and none decoded;
                                    // the frame-rendered callback alone is unreliable on vendor decoders.
                                    // Before a keyframe reaches it no decoder can output; that wait must not burn the restart budget.
                                    let stalled = crate::android_jni::keyframe_fed()
                                        && packets > 0 && received > 0 && fps == 0 && decoded == 0;
                                    native_stalled_seconds = if stalled { native_stalled_seconds.saturating_add(1) } else { 0 };
                                    if native_stalled_seconds >= 3 {
                                        native_stalled_seconds = 0;
                                        if crate::android_jni::recover_stalled_decoder() {
                                            native_video_route = Some(false);
                                            let _ = ctx.app.emit("vmax://native-video", NativeVideoState {
                                                active: false, width: None, height: None,
                                            });
                                        }
                                        let _ = session_tx.control_tx.try_send(ControlMessage::RequestKeyframe {
                                            last_good_frame_id: None,
                                            reason: "MediaCodec output stalled".into(),
                                        });
                                    }
                                    native_progress = (Instant::now(), snapshot.video_packets_rx, count, snapshot.video_frames_rx, timing);
                                }
                                if native_video_route == Some(true) {
                                    displayed_frames = count
                                        .saturating_sub(last_native_render_count)
                                        .min(u64::from(u32::MAX))
                                        as u32;
                                }
                                if due {
                                    last_native_render_count = count;
                                    render_ms = average_ms(timing.render_us, last_timing.render_us, timing.render_samples.saturating_sub(last_timing.render_samples));
                                    last_timing = timing;
                                }
                            }
                            if due {
                                let _ = ctx.app.emit(
                                    "vmax://parsec-telemetry",
                                    ParsecTelemetryPayload {
                                        capture_ms: round_2dp(tick.capture_ms),
                                        smoothing_ms: round_2dp(smoothing_ms),
                                        render_ms: round_2dp(render_ms),
                                        decode_ms: tick.decode_ms,
                                        encode_ms: tick.encode_ms,
                                        network_ms: tick.network_ms,
                                        bitrate_mbps: tick.bitrate_mbps,
                                        pipeline_label: label.clone(),
                                    },
                                );
                                let _ = ctx.app.emit(
                                    "vmax://hardware-telemetry",
                                    HardwareTelemetryPayload {
                                        cpu_load_pct: sample_cpu_load_pct(&mut client_cpu_sample),
                                        fps: (displayed_frames as f32 / elapsed).round() as u32,
                                        decode_latency_ms: tick.decode_ms,
                                        encode_latency_ms: tick.encode_ms,
                                        pipeline_label: label,
                                        ..Default::default()
                                    },
                                );
                                client_fps_frames = 0;
                                last_client_telemetry = Instant::now();
                            }
                        }
                        if snapshot.phase != told.1 || snapshot.phase != ConnectionPhase::Connected || told.0.elapsed() >= STATS_EVERY {
                            told = (Instant::now(), snapshot.phase);
                            let _ = ctx.app.emit("vmax://telemetry", *snapshot);
                        }
                    }
                    NetworkEvent::InviteReady { .. } => {
                        emit_packet_log(&ctx.app, "SIGNAL", "LOCAL", "Invite ready".into());
                    }
                    NetworkEvent::Social(bytes) => {
                        if bytes.first() == Some(&(crate::protocol::ChannelId::Voice as u8)) {
                            if let Some(voice) = voice.lock().ok().as_deref().and_then(Option::as_ref) {
                                voice.receive(&bytes);
                            }
                        } else if let Some(reply) = social.receive(&ctx.app, &bytes) {
                            session_tx.send_social(reply);
                        }
                    }
                    NetworkEvent::JoinRequest { pin } => {
                        let _ = ctx.app.emit("vmax://join-request", pin);
                    }
                    NetworkEvent::PairingPin(pin) => {
                        let _ = ctx.app.emit("vmax://pairing-pin", pin);
                    }
                    NetworkEvent::PlayerPresence(presence) => {
                        let _ = ctx.app.emit(crate::net::host::PLAYER_PRESENCE_EVENT, presence);
                        #[cfg(target_os = "windows")]
                        crate::privacy::guest(presence.slot, presence.joined);
                        // Whoever takes the seat next starts without the last guest's limits.
                        if let Some(host) = ctx.host_controls.as_ref() {
                            let blocked = host.first_blocked(presence.slot, presence.limits);
                            control_told[presence.slot] = None;
                            host.slot_input_blocked[presence.slot].store(blocked, Ordering::Release);
                            host.forget_screens(presence.slot);
                        }
                        if !presence.joined {
                            screen_viewers[presence.slot] = false;
                        }
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if !presence.joined {
                            player_pads[presence.slot] = None;
                            player_ports[presence.slot] = None;
                            player_rumble[presence.slot] = Rumble::default();
                        }
                        // A new guest starts with nothing held and its own packet numbers.
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        {
                            held_inputs[presence.slot] = HeldRemoteInputs::default();
                            turn.leave(presence.slot);
                            cursor_was_hidden = false;
                        }
                    }
                    NetworkEvent::DisplaysWanted { slot } => {
                        if let (Some(host), Some(group)) = (ctx.host_controls.as_ref(), session_tx.hybrid.as_ref())
                            && let Some(wanted) = screen_viewers.get_mut(slot)
                        {
                            *wanted = true;
                            group.control(slot, host.screens_message(slot));
                        }
                    }
                    NetworkEvent::PlayerControl { slot, message: ControlMessage::SwitchDisplay { id } } => {
                        if let Some(host) = ctx.host_controls.as_ref()
                            && host.viewer_picked_display(slot, id)
                        {
                            let _ = ctx.app.emit("vmax://screen-request", slot);
                        }
                    }
                    NetworkEvent::PlayerControl { slot, message } => {
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if matches!(message, ControlMessage::ReconnectGamepad)
                            && let Some(pad) = player_pads.get_mut(slot).and_then(Option::as_mut)
                        {
                            pad.reconnect();
                            player_ports[slot] = None;
                        }
                        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
                        let _ = (slot, message);
                    }
                    NetworkEvent::PhaseChanged(phase) => {
                        emit_packet_log(
                            &ctx.app,
                            protocol_label(ctx.protocol),
                            "STATE",
                            format!("Phase -> {phase:?}"),
                        );
                        let is_live = phase == ConnectionPhase::Connected;
                        if ctx.role == SessionRole::Host && session_tx.hybrid.is_none() && guest_connected != is_live {
                            guest_connected = is_live;
                            #[cfg(target_os = "windows")]
                            crate::privacy::guest(0, is_live);
                            let _ = ctx.app.emit(
                                "vmax://player-presence",
                                serde_json::json!({ "slot": 0, "joined": is_live }),
                            );
                        }
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if ctx.role == SessionRole::Host && session_tx.hybrid.is_none() {
                            gamepad = is_live.then(HostGamepad::default);
                            reported_port = None;
                            last_pad_reconnect = None;
                            if !is_live {
                                held_inputs = Default::default();
                                if let Some(ref taps) = remote_taps {
                                    taps.send_replace(None);
                                }
                            }
                        }
                        if ctx.role == SessionRole::Client {
                            if !is_live {
                                #[cfg(target_os = "android")]
                                haptics::deliver_android(Rumble::default(), false);
                                rumble_at = None;
                                client_gamepad = None;
                            } else if client_gamepad.is_none() {
                                #[cfg(target_os = "windows")]
                                let window_handle = ctx
                                    .app
                                    .get_webview_window("main")
                                    .and_then(|window| window.hwnd().ok())
                                    .map(|hwnd| hwnd.0 as isize);
                                #[cfg(not(target_os = "windows"))]
                                let window_handle = None;
                                let state = ctx.app.state::<AppState>();
                                client_gamepad = Some(ClientGamepad::start(
                                    window_handle,
                                    Arc::clone(&state.stream_input_paused),
                                    Arc::clone(&state.touch_gamepad),
                                    Arc::clone(&state.seq_counter),
                                    session_tx.input_tx.clone(),
                                ));
                            }
                        }
                        if let Some(ref host_ctrl) = ctx.host_controls {
                            host_ctrl.viewer_live.store(is_live, Ordering::Release);
                            if !is_live && !host_ctrl.viewer_trusted {
                                // Every new viewer needs a fresh yes.
                                host_ctrl.viewer_allowed.store(false, Ordering::Release);
                            }
                            let allowed = host_ctrl.viewer_allowed.load(Ordering::Acquire);
                            host_ctrl.connected.store(is_live && allowed, Ordering::Relaxed);
                            if is_live && allowed {
                                host_ctrl.force_idr.store(true, Ordering::Release);
                            }
                            if is_live && !allowed {
                                let _ = ctx.app.emit("vmax://join-request", ());
                            }
                        } else if is_live {
                            send_viewer_codecs(&ctx.app.state::<AppState>(), &session_tx);
                            let _ =
                                session_tx
                                    .control_tx
                                    .try_send(ControlMessage::RequestKeyframe {
                                        last_good_frame_id: None,
                                        reason: "client stream joined".to_string(),
                                    });
                        }
                    }
                    NetworkEvent::VideoFrameReceived(frame) => {
                        video_rx_count += 1;
                        client_fps_frames += 1;
                        if !client_has_video {
                            last_client_telemetry = Instant::now();
                            client_has_video = true;
                        }
                        let mut metadata = frame.meta;
                        if let Some(codec) = VideoCodec::from_u8(frame.codec) {
                            metadata.codec_id = crate::nvenc::CodecId::for_codec(codec).wire_id();
                        }
                        client_metrics.on_frame_meta(metadata);
                        if ctx.role == SessionRole::Client && crate::recording::picture(&frame) {
                            let _ = session_tx.control_tx.try_send(ControlMessage::RequestKeyframe {
                                last_good_frame_id: None,
                                reason: "recording".into(),
                            });
                        }

                        #[cfg(target_os = "android")]
                        if ctx.role == SessionRole::Client
                            && crate::android_jni::take_keyframe_request()
                        {
                            let _ =
                                session_tx
                                    .control_tx
                                    .try_send(ControlMessage::RequestKeyframe {
                                        last_good_frame_id: None,
                                        reason: "android decoder attached".to_string(),
                                    });
                        }

                        let native_video = {
                            #[cfg(any(target_os = "windows", target_os = "linux"))]
                            {
                                let state = ctx.app.state::<AppState>();
                                let viewer = state.native_viewer.lock().unwrap_or_else(|e| e.into_inner());
                                ctx.role == SessionRole::Client && viewer.as_ref().is_some_and(|viewer| {
                                    let accepted = viewer.offer(&frame);
                                    if accepted && viewer.take_keyframe_request() {
                                        let _ = session_tx.control_tx.try_send(ControlMessage::RequestKeyframe {
                                            last_good_frame_id: None,
                                            reason: "Native decoder lost a reference frame".into(),
                                        });
                                    }
                                    accepted
                                })
                            }
                            #[cfg(target_os = "android")]
                            {
                                if ctx.role == SessionRole::Client {
                                    let route = crate::android_jni::submit_video_frame(&frame);
                                    match route {
                                        crate::android_jni::FrameRoute::WebView => false,
                                        crate::android_jni::FrameRoute::Native => true,
                                        crate::android_jni::FrameRoute::NativeBacklog => {
                                            // The access unit was not queued, so the decoder's
                                            // reference chain is now discontinuous. Naming the
                                            // dropped frame as "last good" incorrectly asks the
                                            // host for intra-refresh and can leave MediaCodec
                                            // decoding stale references. Request a full IDR.
                                            let _ = session_tx.control_tx.try_send(
                                                ControlMessage::RequestKeyframe {
                                                    last_good_frame_id: None,
                                                    reason: "android decoder backlog dropped a reference frame".to_string(),
                                                },
                                            );
                                            true
                                        }
                                    }
                                } else {
                                    false
                                }
                            }
                            #[cfg(not(any(target_os = "android", target_os = "windows", target_os = "linux")))]
                            {
                                false
                            }
                        };

                        #[cfg(target_os = "android")]
                        {
                            crate::android_jni::set_native_route(native_video);
                            let size = crate::android_jni::video_size();
                            if native_video_route != Some(native_video) || native_video_size != size
                            {
                                if native_video_route != Some(native_video) {
                                    // Start the native watchdog when delivery to the Surface begins.
                                    native_progress = (
                                        Instant::now(), native_progress.1, crate::android_jni::rendered_frames(),
                                        native_progress.3, crate::android_jni::playback_timing(),
                                    );
                                }
                                native_video_route = Some(native_video);
                                native_video_size = size;
                                let (width, height) = match size {
                                    Some((width, height)) => (Some(width), Some(height)),
                                    None => (None, None),
                                };
                                let _ = ctx.app.emit(
                                    "vmax://native-video",
                                    NativeVideoState {
                                        active: native_video,
                                        width,
                                        height,
                                    },
                                );
                            }
                        }

                        if !native_video
                            && let Ok(mut guard) = ctx.video_channel.lock()
                            && let Some(delivery) = guard.as_mut()
                        {
                            let raw = build_video_ipc_frame(
                                frame.frame_id,
                                frame.timestamp_us,
                                frame.codec,
                                frame.is_keyframe,
                                &frame.payload,
                                frame.meta.host_encode_us,
                            );
                            delivery.offer(raw);
                        }

                        if frame.is_keyframe || video_rx_count % 60 == 1 {
                            emit_packet_log(
                                &ctx.app,
                                "VIDEO",
                                "RX",
                                format!(
                                    "Frame #{} ({} B, key={}, fec_recovered={})",
                                    frame.frame_id,
                                    frame.payload.len(),
                                    frame.is_keyframe,
                                    frame.fec_recovered_shards
                                ),
                            );
                        }
                    }
                    NetworkEvent::AudioPacketReceived(pkt) => {
                        audio_rx_count += 1;
                        crate::recording::sound(&pkt);
                        if let Some(ref sink) = ctx.playback_sink
                            && let Ok(guard) = sink.lock()
                            && let Some(ref playback) = *guard
                        {
                            playback.push_packet(&pkt);
                            if playback.needs_restart() {
                                let sink = Arc::clone(sink);
                                // Opening a device blocks, so keep it off the event loop.
                                std::thread::spawn(move || match start_client_audio_playback() {
                                    Ok(fresh) => {
                                        // Dropping the old handle joins its thread; do that unlocked.
                                        let old = sink.lock().ok().and_then(|mut guard| {
                                            // The session may have ended meanwhile.
                                            guard.is_some().then(|| guard.replace(fresh)).flatten()
                                        });
                                        drop(old);
                                    }
                                    Err(_) => {
                                        std::thread::sleep(Duration::from_secs(1));
                                        if let Ok(guard) = sink.lock()
                                            && let Some(playback) = guard.as_ref()
                                        {
                                            playback.retry_restart();
                                        }
                                    }
                                });
                            }
                        }
                        if audio_rx_count % 200 == 1 {
                            let denoised = (pkt.header.flags & audio_flags::DENOISED) != 0;
                            emit_packet_log(
                                &ctx.app,
                                "AUDIO",
                                "RX",
                                format!(
                                    "Audio seq #{} ({} B, denoised={denoised})",
                                    pkt.header.seq,
                                    pkt.payload.len()
                                ),
                            );
                        }
                    }
                    input @ (NetworkEvent::InputEventReceived(_) | NetworkEvent::PlayerInput { .. }) => {
                        let (slot, pkt) = match input {
                            NetworkEvent::PlayerInput { slot, packet } => (Some(slot), packet),
                            NetworkEvent::InputEventReceived(packet) => (None, packet),
                            _ => unreachable!(),
                        };
                        if ctx.host_controls.as_ref().is_some_and(|host| {
                            host.slot_guest_input(slot) & guest_input_category(&pkt.event) == 0
                        }) {
                            continue;
                        }
                        // A desktop has one keyboard and pointer, so guests take turns on them.
                        // Controllers are per guest.
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        let seat = slot.unwrap_or(0).min(crate::net::host::MAX_PLAYERS - 1);
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if !matches!(pkt.event, InputEvent::GamepadState { .. })
                            && ctx.host_controls.as_ref().is_some_and(|host| host.exclusive_input.load(Ordering::Relaxed))
                        {
                            let holding = turn.last().is_some_and(|slot| held_inputs[slot].holding());
                            if !turn.admit(seat, Instant::now(), holding, last_host_input()) {
                                continue;
                            }
                        }
                        input_rx_count += 1;
                        if ctx.role == SessionRole::Host {
                            #[cfg(target_os = "windows")]
                            {
                                let bounds = ctx.host_controls.as_ref().and_then(|host| {
                                    host.desktop_bounds.lock().ok().and_then(|bounds| *bounds)
                                });
                                let accepted = if slot.is_some() && matches!(pkt.event, InputEvent::MouseMoveRel { .. }) {
                                    held_inputs[seat].inject_ordered_relative_motion(&pkt.event, bounds)
                                } else {
                                    held_inputs[seat].inject(&pkt, bounds)
                                };
                                let hidden = crate::input::cursor_hidden();
                                if hidden != cursor_was_hidden
                                    && session_tx
                                        .control_tx
                                        .try_send(ControlMessage::CursorPosition {
                                            x_norm: 0.0,
                                            y_norm: 0.0,
                                            visible: !hidden,
                                        })
                                        .is_ok()
                                {
                                    cursor_was_hidden = hidden;
                                }
                                // Windows drops input to an administrator window silently, so
                                // `accepted` stays true: check the window in front once a second.
                                if elevation_check.is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(1)) {
                                    elevation_check = Some((
                                        Instant::now(),
                                        !crate::service_client::is_secure_desktop_active()
                                            && crate::input::foreground_blocks_input(),
                                    ));
                                }
                                let elevated = elevation_check.is_some_and(|(_, blocked)| blocked);
                                if (!accepted || elevated)
                                    && last_input_rejection
                                        .is_none_or(|at| at.elapsed() >= Duration::from_secs(5))
                                {
                                    last_input_rejection = Some(Instant::now());
                                    let message = if elevated {
                                        "The window in front runs as administrator, so Windows blocks remote keyboard and mouse. Restart Desklasso as administrator on this PC."
                                    } else {
                                        "Windows rejected remote keyboard or mouse input."
                                    };
                                    tracing::warn!("{message}");
                                    emit_packet_log(&ctx.app, "INPUT", "WARN", message.into());
                                }
                                if let (
                                    Some(taps),
                                    InputEvent::TouchPointer {
                                        x_norm,
                                        y_norm,
                                        tap_id,
                                        action: crate::protocol::TouchAction::Tap,
                                    },
                                ) = (&remote_taps, pkt.event)
                                    && accepted
                                {
                                    let point = crate::input::desktop_point(x_norm, y_norm, bounds);
                                    taps.send_replace(Some((tap_id, point)));
                                }
                            }
                            #[cfg(target_os = "linux")]
                            {
                                let bounds = ctx.host_controls.as_ref().and_then(|host| {
                                    host.desktop_bounds.lock().ok().and_then(|bounds| *bounds)
                                });
                                let accepted = if slot.is_some() && matches!(pkt.event, InputEvent::MouseMoveRel { .. }) {
                                    held_inputs[seat].inject_ordered_relative_motion(&pkt.event, bounds)
                                } else {
                                    held_inputs[seat].inject(&pkt, bounds)
                                };
                                let hidden = crate::input::cursor_hidden();
                                if hidden != cursor_was_hidden
                                    && session_tx
                                        .control_tx
                                        .try_send(ControlMessage::CursorPosition {
                                            x_norm: 0.0,
                                            y_norm: 0.0,
                                            visible: !hidden,
                                        })
                                        .is_ok()
                                {
                                    cursor_was_hidden = hidden;
                                }
                                if !accepted
                                    && last_input_rejection
                                        .is_none_or(|at| at.elapsed() >= Duration::from_secs(5))
                                {
                                    last_input_rejection = Some(Instant::now());
                                    emit_packet_log(&ctx.app, "INPUT", "WARN", crate::input::host_linux::PERMISSION_HELP.into());
                                }
                                if let (
                                    Some(taps),
                                    InputEvent::TouchPointer {
                                        x_norm,
                                        y_norm,
                                        tap_id,
                                        action: crate::protocol::TouchAction::Tap,
                                    },
                                ) = (&remote_taps, pkt.event)
                                    && accepted
                                {
                                    let point = crate::input::tapped_pixel(x_norm, y_norm, bounds);
                                    taps.send_replace(Some((tap_id, point)));
                                }
                            }
                            #[cfg(any(target_os = "windows", target_os = "linux"))]
                            if matches!(pkt.event, InputEvent::GamepadState { .. }) {
                                let pad = if let Some(slot) = slot {
                                    player_pads[slot].get_or_insert_with(HostGamepad::default)
                                } else {
                                    gamepad.get_or_insert_with(HostGamepad::default)
                                };
                                if let Err(err) = pad.receive(&pkt).await {
                                    emit_packet_log(&ctx.app, "INPUT", "ERROR", err);
                                }
                            }
                        }
                        if input_rx_count % 60 == 1
                            && !matches!(pkt.event, InputEvent::Unicode { .. })
                        {
                            emit_packet_log(
                                &ctx.app,
                                "INPUT",
                                "RX",
                                format!("Received {input_rx_count} input events"),
                            );
                        }
                    }
                    NetworkEvent::BitrateUpdated(decision) => {
                        if let Some(ref host_ctrl) = ctx.host_controls {
                            host_ctrl
                                .target_bitrate_bps
                                .store(decision.target_bitrate_bps, Ordering::Relaxed);
                        }
                        let mbps = decision.target_bitrate_bps as f64 / 1_000_000.0;
                        emit_packet_log(
                            &ctx.app,
                            "RATE",
                            "CTRL",
                            format!("Target bitrate -> {mbps:.1} Mbps ({})", decision.reason),
                        );
                    }
                    NetworkEvent::KeyframeRequested {
                        last_good_frame_id,
                        reason,
                    } => {
                        if let Some(ref host_ctrl) = ctx.host_controls {
                            if let Some(good_id) = last_good_frame_id {
                                host_ctrl
                                    .invalidate_after_frame_id
                                    .store(good_id, Ordering::Release);
                                host_ctrl.force_intra_refresh.store(5, Ordering::Release);
                            } else {
                                host_ctrl.force_idr.store(true, Ordering::Release);
                            }
                        }
                        emit_packet_log(
                            &ctx.app,
                            "VIDEO",
                            "PLI",
                            format!("Keyframe requested: {reason}"),
                        );
                    }
                    NetworkEvent::IntraRefreshRequested {
                        frames,
                        last_intact_frame_id,
                        reason,
                    } => {
                        if let Some(ref host_ctrl) = ctx.host_controls {
                            if let Some(good_id) = last_intact_frame_id {
                                host_ctrl
                                    .invalidate_after_frame_id
                                    .store(good_id, Ordering::Release);
                            }
                            host_ctrl
                                .force_intra_refresh
                                .store(frames.max(1), Ordering::Release);
                        }
                        emit_packet_log(
                            &ctx.app,
                            "VIDEO",
                            "IR",
                            format!("Loss recovery ({frames} frames): {reason}"),
                        );
                    }
                    NetworkEvent::CongestionFeedback(_) | NetworkEvent::VideoFramePending(_) => {}
                    NetworkEvent::ControlReceived(msg) => {
                        // A single viewer on the older connection.
                        if let Some(host) = ctx.host_controls.as_ref()
                            && session_tx.hybrid.is_none()
                        {
                            match &msg {
                                ControlMessage::ClientCapabilities { display_switch: true, .. } => {
                                    legacy_screen_viewer = true;
                                    screens_sent = None;
                                }
                                ControlMessage::SwitchDisplay { id } if legacy_screen_viewer => {
                                    if host.viewer_picked_display(0, id.clone()) {
                                        let _ = ctx.app.emit("vmax://screen-request", 0);
                                    }
                                }
                                _ => {}
                            }
                        }
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if matches!(&msg, ControlMessage::ReconnectGamepad)
                            && let Some(host) = ctx.host_controls.as_ref()
                            && host.slot_guest_input(None) & GUEST_CONTROLLER != 0
                            && gamepad.is_some()
                            && last_pad_reconnect
                                .is_none_or(|last| last.elapsed() >= Duration::from_secs(3))
                        {
                            last_pad_reconnect = Some(Instant::now());
                            if let Some(pad) = gamepad.as_mut() {
                                pad.reconnect();
                            }
                            reported_port = None;
                            let _ = session_tx
                                .control_tx
                                .try_send(ControlMessage::GamepadPort { port: None });
                        }
                        if let ControlMessage::GamepadPort { port } = &msg
                            && ctx.role == SessionRole::Client
                        {
                            let _ = ctx.app.emit(
                                "vmax://gamepad-port",
                                port.filter(|port| (1..=4).contains(port)),
                            );
                        }
                        if let ControlMessage::EncoderLatency { micros, capture_fps } = &msg
                            && ctx.role == SessionRole::Client
                            && *micros <= 1_000_000
                        {
                            if let Some(fps) = capture_fps {
                                let _ = ctx.app.emit("vmax://host-capture-fps", *fps);
                            }
                            let smooth_ms = record_encode_latency_us(*micros);
                            let _ = ctx
                                .app
                                .emit("vmax://host-encode-ms", f64::from(round_2dp(smooth_ms)));
                        }
                        if ctx.role == SessionRole::Client
                            && let ControlMessage::HostDisplays { displays, current, can_switch, can_ask, can_combine } = &msg
                        {
                            let _ = ctx.app.emit(
                                "vmax://host-displays",
                                serde_json::json!({ "displays": displays, "current": current, "can_switch": can_switch, "can_ask": can_ask, "can_combine": can_combine }),
                            );
                        }
                        if let ControlMessage::ClientBitrateLimit { mbps } = &msg
                            && ctx.role == SessionRole::Host
                        {
                            session_tx.set_client_bitrate_limit((*mbps).clamp(1, 200) * 1_000_000);
                        }
                        if ctx.role == SessionRole::Client
                            && let ControlMessage::CursorPosition { visible, .. } = &msg
                        {
                            let _ = ctx.app.emit("vmax://remote-cursor", *visible);
                        }
                        if ctx.role == SessionRole::Client
                            && let ControlMessage::TextFocus { tap_id, editable } = &msg
                        {
                            let _ = ctx.app.emit(
                                "vmax://text-focus",
                                TextFocusPayload {
                                    tap_id: *tap_id,
                                    editable: *editable,
                                },
                            );
                        }
                        if let ControlMessage::ClientCapabilities {
                            mut preferred_codecs,
                            display,
                            ..
                        } = msg
                            && let Some(ref host_ctrl) = ctx.host_controls
                        {
                            preferred_codecs.retain(|codec| {
                                !matches!(codec, VideoCodec::HevcMain10 | VideoCodec::Hevc444)
                            });
                            if display.is_some_and(|display| display.hevc_444) {
                                preferred_codecs.push(VideoCodec::Hevc444);
                            }
                            if display.is_some_and(|display| display.hevc_main10)
                                && let Some(hevc) = preferred_codecs.iter().position(|codec| *codec == VideoCodec::Hevc)
                            {
                                preferred_codecs.insert(hevc, VideoCodec::HevcMain10);
                            }
                            if let Ok(mut previous) = host_ctrl.client_display.lock() {
                                *previous = display;
                            }
                            host_ctrl.pending_reconfigure.store(true, Ordering::Release);
                            if let Ok(mut guard) = host_ctrl.pending_codecs.lock() {
                                *guard = Some(preferred_codecs.clone());
                            }
                            emit_packet_log(
                                &ctx.app,
                                "VIDEO",
                                "CAPS",
                                format!("Client codecs -> {preferred_codecs:?}"),
                            );
                        }
                    }
                }
            }

            #[cfg(target_os = "android")]
            if ctx.role == SessionRole::Client {
                haptics::deliver_android(Rumble::default(), false);
            }
            crate::social::end(&social, &voice);
            if ctx.role == SessionRole::Host && session_tx.hybrid.is_none() {
                if guest_connected {
                    #[cfg(target_os = "windows")]
                    crate::privacy::guest(0, false);
                    let _ = ctx.app.emit(
                        "vmax://player-presence",
                        serde_json::json!({ "slot": 0, "joined": false }),
                    );
                }
                let app_rehost = ctx.app.clone();
                let ended_control_tx = session_tx.control_tx.clone();
                tauri::async_runtime::spawn(async move {
                    let state = app_rehost.state::<AppState>();
                    if !state.host_auto_rehost.load(Ordering::Acquire) {
                        // One-shot host: release capture, NVENC, audio and HIGH priority now
                        // (here, not in the forwarder, which stop_active_internal aborts).
                        let _lifecycle = state.session_lifecycle.lock().await;
                        let still_ours = state.active_tx.lock().await.as_ref()
                            .is_some_and(|tx| tx.control_tx.same_channel(&ended_control_tx));
                        if still_ours && !state.host_auto_rehost.load(Ordering::Acquire) {
                            stop_active_internal(&state).await;
                            let _ = app_rehost.emit(
                                "vmax://hardware-telemetry",
                                HardwareTelemetryPayload::default(),
                            );
                        }
                    } else {
                        let saved_cfg = state.last_host_config.lock().ok().and_then(|g| g.clone());
                        if let Some(cfg) = saved_cfg {
                            emit_packet_log(
                                &app_rehost,
                                "HOST",
                                "RESET",
                                "Client disconnected - readying host for next session...".into(),
                            );
                            tokio::time::sleep(Duration::from_millis(300)).await;
                            if state.host_auto_rehost.load(Ordering::Acquire) {
                                match start_host_session_internal(
                                    app_rehost.clone(),
                                    &state,
                                    cfg.params.clone(),
                                    Some(cfg.room_code.clone()),
                                    None,
                                    false,
                                )
                                .await
                                {
                                    Ok(tel) => {
                                        let _ = app_rehost.emit("vmax://telemetry", tel);
                                    }
                                    Err(err) => {
                                        emit_packet_log(
                                            &app_rehost,
                                            "HOST",
                                            "ERR",
                                            format!("Auto-rehost failed: {err}"),
                                        );
                                    }
                                }
                            }
                        }
                    }
                });
            }
        });
        *state.active_forwarder.lock().await = Some(forwarder);
    })
}

#[tauri::command]
pub fn list_host_displays(app: AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "linux")]
    return serde_json::to_value(host_linux::list_displays(&app)?).map_err(|e| e.to_string());
    #[cfg(target_os = "windows")]
    {
        let _ = app;
        serde_json::to_value(crate::capture::win::list_displays()?).map_err(|e| e.to_string())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = app;
        Ok(serde_json::json!([]))
    }
}

/// The graphics cards this PC can be asked to encode with.
#[tauri::command]
pub async fn list_encoder_gpus() -> serde_json::Value {
    #[cfg(target_os = "windows")]
    return serde_json::json!(crate::capture::win::list_gpus());
    #[cfg(target_os = "linux")]
    return serde_json::json!(host_linux::list_gpus());
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    serde_json::json!([])
}

#[tauri::command]
pub async fn prepare_internet(
    app: AppHandle,
    state: State<'_, AppState>,
    preferred_relay: Option<String>,
    additional_relays: Option<Vec<String>>,
) -> Result<String, String> {
    #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _lifecycle = state.session_lifecycle.lock().await;
        if let Some(endpoint) = crate::internet::preferred_public_relay(
            preferred_relay.as_deref(),
            additional_relays.as_deref().unwrap_or_default(),
        )
        .await
        {
            return Ok(endpoint);
        }
        let mut tunnel = state.internet.lock().await;
        if let Some(existing) = tunnel.as_mut() {
            if existing.alive() && existing.reachable().await {
                return Ok(existing.url.clone());
            }
        }
        *tunnel = None;
        let directory = app
            .path()
            .app_local_data_dir()
            .map_err(|e| e.to_string())?
            .join("internet");
        let started = crate::internet::InternetTunnel::start(&directory).await?;
        let url = started.url.clone();
        *tunnel = Some(started);
        Ok(url)
    }
    // Other Linux processors: no Cloudflare helper is built for them, so a relay must answer.
    #[cfg(all(target_os = "linux", not(target_arch = "x86_64")))]
    {
        let _ = (app, state);
        crate::internet::preferred_public_relay(
            preferred_relay.as_deref(),
            additional_relays.as_deref().unwrap_or_default(),
        )
        .await
        .ok_or_else(|| "No internet relay answered. Add a wss:// relay in Settings → Relay, or host on your own network.".into())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (app, state, preferred_relay, additional_relays);
        Err("Set up internet hosting on the host PC, then use its full invite.".into())
    }
}

#[tauri::command]
pub async fn controller_driver_status() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        tokio::task::spawn_blocking(|| {
            vigem_client::Client::connect()
                .map(|_| "Xbox controller driver is available. Connect a controller on the client or enable touch gaming.".to_string())
                .map_err(|e| format!("Install or repair the host Xbox controller driver (ViGEmBus): {e}"))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(target_os = "linux")]
    {
        crate::input::gamepad::driver_ready()
            .map(|()| "Viewers can control this PC with a keyboard, mouse or controller.".into())
            .map_err(|error| format!("{} ({error})", crate::input::host_linux::PERMISSION_HELP))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Ok("The controller driver is needed only on the host PC.".into())
    }
}

#[tauri::command]
pub async fn restart_as_administrator(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Shell::IsUserAnAdmin;
        let _lifecycle = state.session_lifecycle.lock().await;
        if state.active_tx.lock().await.is_some() {
            return Err("End the current session before restarting Desklasso.".into());
        }
        if unsafe { IsUserAnAdmin() }.as_bool() {
            return Err("Desklasso is already running as administrator.".into());
        }
        let started = tokio::task::spawn_blocking(|| crate::admin::relaunch(&[]))
            .await
            .map_err(|error| error.to_string())?;
        if !started {
            return Err(
                "Windows could not start Desklasso as administrator, or approval was declined.".into(),
            );
        }
        app.exit(0);
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, state);
        Err("Administrator hosting is available on Windows.".into())
    }
}

#[tauri::command]
pub async fn uac_service_status() -> Result<crate::service_client::UacServiceStatus, String> {
    tokio::task::spawn_blocking(crate::service_client::query_status)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn control_uac_service(
    action: String,
) -> Result<crate::service_client::UacServiceStatus, String> {
    tokio::task::spawn_blocking(move || crate::service_client::run_action(&action))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn install_controller_driver(app: AppHandle) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        let directory = app
            .path()
            .app_local_data_dir()
            .map_err(|e| e.to_string())?
            .join("drivers");
        tokio::fs::create_dir_all(&directory)
            .await
            .map_err(|e| e.to_string())?;
        let installer = directory.join("ViGEmBus-1.22.0.exe");
        if !installer.exists() {
            let dl = tokio::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command",
                    "Invoke-WebRequest -UseBasicParsing -Uri 'https://github.com/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe' -OutFile $env:VMAX_DRIVER_INSTALLER"])
                .env("VMAX_DRIVER_INSTALLER", &installer)
                .creation_flags(0x08000000).output().await
                .map_err(|e| format!("Could not download ViGEmBus installer: {e}"))?;
            if !dl.status.success() {
                return Err("Could not download ViGEmBus v1.22.0 from GitHub. Check your internet connection or install ViGEmBus manually.".into());
            }
        }
        let result = tokio::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command",
                "$ErrorActionPreference='Stop'; $installerProcess = Start-Process -FilePath $env:VMAX_DRIVER_INSTALLER -Verb RunAs -Wait -PassThru; exit $installerProcess.ExitCode"])
            .env("VMAX_DRIVER_INSTALLER", &installer)
            .creation_flags(0x08000000).output().await
            .map_err(|e| format!("Could not open the controller driver installer: {e}"))?;
        if result.status.code() == Some(3010) {
            return Ok("Controller driver installed. Restart Windows to finish setup.".into());
        }
        if !result.status.success() {
            return Err("Driver setup did not finish. Approve the Windows installer, or install/repair ViGEmBus from its official GitHub release, then check again.".into());
        }
        controller_driver_status().await
    }
    // The packages install this rule too; this repairs a missing one after the system's password prompt.
    #[cfg(target_os = "linux")]
    {
        let _ = app;
        let script = format!(
            "cat > /etc/udev/rules.d/60-vmax-uinput.rules <<'RULE'\n{}RULE\n{}",
            include_str!("../linux/60-vmax-uinput.rules"),
            include_str!("../linux/postinstall.sh"),
        );
        let status = tokio::process::Command::new("pkexec")
            .args(["/bin/sh", "-c", &script])
            .status()
            .await
            .map_err(|e| format!("Could not ask for permission (pkexec): {e}"))?;
        if !status.success() {
            return Err("Setup did not finish. Approve the system's password prompt and try again.".into());
        }
        // udev applies the rule in the background.
        tokio::time::sleep(Duration::from_secs(1)).await;
        controller_driver_status().await
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = app;
        Err("Install the driver on the host PC.".into())
    }
}

async fn ensure_local_relay_if_local(
    app: &AppHandle,
    state: &AppState,
    signaling_url: &str,
) -> Result<String, String> {
    let Ok(parsed) = Url::parse(signaling_url) else {
        return Ok(signaling_url.to_string());
    };
    if parsed.scheme() != "ws" {
        return Ok(signaling_url.to_string());
    }
    let host = parsed.host_str().unwrap_or_default();
    let lan_ip = discover_primary_lan_ip().map(|ip| ip.to_string());
    let is_local_target =
        host == "127.0.0.1" || host == "localhost" || lan_ip.as_deref() == Some(host);
    if !is_local_target {
        return Ok(signaling_url.to_string());
    }

    let port = parsed.port().unwrap_or(80);
    let mut guard = state.local_relay.lock().await;
    if guard.is_none() {
        let srv = match LocalSignalingServer::start(&format!("0.0.0.0:{port}")).await {
            Ok(s) => s,
            Err(_) => LocalSignalingServer::start("0.0.0.0:0")
                .await
                .map_err(|e| e.to_string())?,
        };
        let bound_port = srv.local_addr.port();
        let status = LocalRelayStatus {
            running: true,
            ws_url: Some(format!("ws://127.0.0.1:{bound_port}")),
            lan_ws_url: discover_primary_lan_ip().map(|ip| format!("ws://{ip}:{bound_port}")),
        };
        *guard = Some(srv);
        let _ = app.emit("vmax://relay-status", &status);
        let effective_host = if host == "localhost" {
            "127.0.0.1"
        } else {
            host
        };
        return Ok(format!("ws://{effective_host}:{bound_port}"));
    }

    if let Some(existing) = guard.as_ref() {
        let bound_port = existing.local_addr.port();
        let effective_host = if host == "localhost" {
            "127.0.0.1"
        } else {
            host
        };
        return Ok(format!("ws://{effective_host}:{bound_port}"));
    }
    Ok(signaling_url.to_string())
}

async fn start_host_session_internal(
    app: AppHandle,
    state: &AppState,
    #[cfg_attr(not(target_os = "android"), allow(unused_mut))] mut params: StartSessionParams,
    rehost_room: Option<String>,
    invited_client: Option<String>,
    owner_viewer: bool,
) -> Result<NetworkTelemetry, String> {
    if !cfg!(any(target_os = "windows", target_os = "linux", target_os = "android")) {
        return Err("Hosting requires a Windows or Linux PC, or a Chromebook.".to_string());
    }
    #[cfg(target_os = "android")]
    {
        // Every viewer plays H.264. ChromeOS lets no app click, type or hear outside its own windows.
        params.codec = "h264".into();
        params.host_only_input = true;
        params.stream_computer_audio = Some(false);
    }
    let _lifecycle = state.session_lifecycle.lock().await;
    if invited_client.is_some()
        && let Some(telemetry) = state.telemetry.lock().await.as_ref()
        && !matches!(
            telemetry.lock().await.phase,
            ConnectionPhase::Idle | ConnectionPhase::Failed | ConnectionPhase::Disconnected
        )
    {
        return Err("Finish the current session before accepting a connection".into());
    }
    if let Some(expected_room) = &rehost_room
        && (!state.host_auto_rehost.load(Ordering::Acquire)
            || !state
                .last_host_config
                .lock()
                .ok()
                .and_then(|cfg| cfg.as_ref().map(|cfg| cfg.room_code == *expected_room))
                .unwrap_or(false))
    {
        return Err("Hosting was stopped or replaced".into());
    }
    let codec = if params.codec == "h264" { VideoCodec::H264 } else { VideoCodec::Hevc };
    if params.strict_quality && crate::bitrate::upload_share(params.host_upload_mbps, 1) < crate::bitrate::codec_floor(codec) {
        return Err(crate::network::BANDWIDTH_FULL.into());
    }
    let profile_endpoint = normalize_endpoint(&params.signaling_url)?;
    let auto = parse_transport_protocol(&params.protocol) == TransportProtocol::Auto
        && invited_client.is_none();
    if params.relay_only && !auto && !profile_endpoint.starts_with("wss://") {
        return Err("Relay-only hosting requires a wss:// Desklasso relay endpoint.".into());
    }
    let identity_file = app_data_file(&app, "device-identity.json")?;
    stop_active_internal(state).await;

    // Session quality policy from Settings → Video.  All three default to on:
    // full host resolution, constant FPS, and the whole configured bitrate.
    crate::capture::set_lock_resolution(params.lock_resolution);
    crate::capture::set_constant_fps(params.constant_fps);

    #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
    let tunnel_origin = state
        .internet
        .lock()
        .await
        .as_ref()
        .filter(|tunnel| normalize_endpoint(&tunnel.url).ok().as_ref() == Some(&profile_endpoint))
        .and_then(|tunnel| tunnel.origin_url().map(str::to_owned));
    #[cfg(not(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64"))))]
    let tunnel_origin: Option<String> = None;
    let managed_tunnel = tunnel_origin.is_some();
    let effective_signaling = match tunnel_origin {
        _ if auto => params.signaling_url.clone(),
        Some(origin) => origin,
        None => ensure_local_relay_if_local(&app, state, &params.signaling_url).await?,
    };

    let mut cfg = build_network_config(effective_signaling, &params, SessionRole::Host);
    cfg.host_codec = Some(codec);
    cfg.relay_only = params.relay_only;
    cfg.identity_file = Some(identity_file);
    cfg.invited_client = invited_client.clone();
    let room_code = rehost_room.unwrap_or_else(crate::signaling::generate_room_code);
    cfg.host_room_code = Some(room_code.clone());
    if !auto && (managed_tunnel
        || cfg.invited_client.is_some()
        || cfg.relay_only)
    {
        cfg.protocol = TransportProtocol::Quic;
    }
    if managed_tunnel {
        cfg.advertised_signaling_url = Some(params.signaling_url.clone());
    } else if let Ok(mut advertised) = Url::parse(&cfg.signaling_url)
        && advertised.scheme() == "ws"
        && matches!(advertised.host_str(), Some("localhost" | "127.0.0.1"))
        && let Some(lan_ip) = discover_primary_lan_ip().filter(|ip| !ip.is_loopback())
        && advertised.set_host(Some(&lan_ip.to_string())).is_ok()
    {
        cfg.advertised_signaling_url = Some(advertised.to_string());
    }
    let protocol = cfg.protocol;
    let initial_bps = cfg.initial_bitrate_bps;
    let limit_bps = cfg.max_bitrate_bps;
    // Owner's choice: viewers join without a prompt. Auto (hybrid) hosting still asks per viewer
    // when someone joins with the bare room code instead of the full link, which carries a key.
    let viewer_trusted = true;

    let handle = net_start_host(cfg).await.map_err(|e| e.to_string())?;
    let initial = handle.telemetry.lock().await.clone();

    let stop_flag = Arc::new(AtomicBool::new(false));
    let (max_w, max_h) = parse_resolution_ceiling(&params.resolution);
    let never_allowed = if params.guest_controller_only { GUEST_KEYBOARD | GUEST_MOUSE } else { 0 };
    // Nobody is there to allow anything when hosting started by itself, and only guests of
    // Auto hosting can be allowed one by one.
    let watch_first = params.guests_watch_first && !params.unattended && handle.tx.hybrid.is_some();
    let default_blocked = if watch_first { GUEST_ALL } else { never_allowed };
    let controls = HostRuntimeControls {
        default_blocked: Arc::new(AtomicU8::new(default_blocked)),
        start_blocked: default_blocked,
        never_allowed,
        slot_input_blocked: Arc::new(std::array::from_fn(|_| AtomicU8::new(default_blocked))),
        exclusive_input: Arc::new(AtomicBool::new(params.exclusive_input)),
        host_only_input: Arc::new(AtomicBool::new(params.host_only_input)),
        viewer_allowed: Arc::new(AtomicBool::new(viewer_trusted)),
        viewer_trusted,
        viewer_live: Arc::default(),
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        desktop_bounds: Arc::default(),
        connected: Arc::new(AtomicBool::new(false)),
        force_idr: Arc::new(AtomicBool::new(true)),
        force_intra_refresh: Arc::new(AtomicU32::new(0)),
        invalidate_after_frame_id: Arc::new(AtomicU32::new(u32::MAX)),
        target_bitrate_bps: Arc::new(AtomicU32::new(initial_bps)),
        bitrate_limit_bps: Arc::new(AtomicU32::new(limit_bps)),
        send_backlog: handle.tx.video_backlog(),
        desired_max_w: Arc::new(AtomicU32::new(max_w)),
        desired_max_h: Arc::new(AtomicU32::new(max_h)),
        desired_fps: Arc::new(AtomicU16::new(params.framerate.clamp(30, 144))),
        desired_encoder_mode: Arc::new(AtomicU8::new(encoder_mode_to_u8(parse_encoder_mode(
            &params.encoder,
        )))),
        desired_encoder_gpu: Arc::new(StdMutex::new(params.encoder_gpu.clone())),
        sharpness: Arc::new(AtomicU8::new(params.sharpness.min(100))),
        hardware_cursor: Arc::new(AtomicBool::new(params.hardware_cursor)),
        upscaling: Arc::new(AtomicU8::new(
            crate::quality::UpscalingMode::parse(&params.upscaling).to_u8(),
        )),
        pending_reconfigure: Arc::new(AtomicBool::new(false)),
        pending_codecs: Arc::new(StdMutex::new(None)),
        client_display: Arc::default(),
        screens: Arc::default(),
        switch_display: Arc::default(),
        // Only an approved request from the host's own account carries this.
        owner_viewer: owner_viewer && invited_client.is_some(),
        screen_rights: Arc::default(),
        screen_requests: Arc::default(),
    };

    let capture_thread = match spawn_host_capture_thread(
        app.clone(),
        params.clone(),
        handle.tx.video_tx.clone(),
        controls.clone(),
        Arc::clone(&stop_flag),
        invited_client.is_some(),
    )
    .await
    {
        Ok(t) => Some(t),
        Err(err) => {
            handle.tx.close();
            return Err(err);
        }
    };

    state
        .audio_denoise_flag
        .store(params.ai_noise_suppression, Ordering::Relaxed);
    let audio_capture = if params.stream_computer_audio.unwrap_or(true) {
        match start_host_audio_capture(
            handle.tx.audio_tx.clone(),
            params.audio_bitrate_kbps,
            params.ai_noise_suppression,
            params.audio_output_id.clone(),
            params.audio_process_id,
            params.exclude_discord_audio,
            params.exclude_apps.clone(),
        ) {
            Ok(ac) => {
                ac.set_rnnoise_enabled(params.ai_noise_suppression);
                Some(ac)
            }
            Err(err) => {
                emit_packet_log(&app, "AUDIO", "WARN", format!("Capture unavailable: {err}"));
                None
            }
        }
    } else {
        None
    };

    if let Ok(mut guard) = state.active_pipeline.lock() {
        *guard = Some(ActivePipelineHandles {
            stop_flag,
            capture_thread,
            audio_capture,
            audio_playback: Arc::new(StdMutex::new(None)),
            host_controls: Some(controls.clone()),
        });
    }

    if let Ok(mut last_cfg) = state.last_host_config.lock() {
        *last_cfg = Some(LastHostConfig {
            params,
            room_code,
        });
    }
    state
        .host_auto_rehost
        // Android asks before every share, so nobody can be hosted again unattended.
        .store(invited_client.is_none() && !auto && !cfg!(target_os = "android"), Ordering::Release);

    if let Some(room) = handle.tx.hybrid.as_ref() {
        room.set_host_person(|me| me.name = viewer_name());
        state.social.receive(&app, &room.host_roster());
    }
    register_session(
        handle,
        state,
        EventForwarderContext {
            app,
            role: SessionRole::Host,
            protocol,
            video_channel: Arc::clone(&state.video_channel),
            host_controls: Some(controls),
            playback_sink: None,
        },
    )
    .await;
    Ok(initial)
}

#[tauri::command]
pub async fn start_host_session(
    app: AppHandle,
    state: State<'_, AppState>,
    params: StartSessionParams,
) -> Result<NetworkTelemetry, String> {
    start_host_session_internal(app, &state, params, None, None, false).await
}

#[tauri::command]
pub fn list_host_audio_outputs() -> Result<Vec<crate::audio::AudioOutput>, String> {
    crate::audio::list_audio_outputs()
}

#[tauri::command]
pub async fn join_session(
    app: AppHandle,
    state: State<'_, AppState>,
    invite_input: String,
    params: StartSessionParams,
) -> Result<NetworkTelemetry, String> {
    state.host_auto_rehost.store(false, Ordering::Release);
    let _lifecycle = state.session_lifecycle.lock().await;
    let identity_file = app_data_file(&app, "device-identity.json")?;
    stop_active_internal(&state).await;

    let mut cfg = build_network_config(params.signaling_url.clone(), &params, SessionRole::Client);
    cfg.viewer_codecs = state.client_codecs.lock().ok().map(|codecs| codecs.clone()).unwrap_or_default();
    cfg.identity_file = Some(identity_file);
    let protocol = cfg.protocol;

    let handle = net_start_client(cfg, invite_input)
        .await
        .map_err(|e| e.to_string())?;
    let initial = handle.telemetry.lock().await.clone();

    let playback = match start_client_audio_playback() {
        Ok(pb) => Some(pb),
        Err(err) => {
            emit_packet_log(
                &app,
                "AUDIO",
                "WARN",
                format!("Playback unavailable: {err}"),
            );
            None
        }
    };

    let playback_sink = Arc::new(StdMutex::new(playback));
    if let Ok(mut guard) = state.active_pipeline.lock() {
        *guard = Some(ActivePipelineHandles {
            stop_flag: Arc::new(AtomicBool::new(false)),
            capture_thread: None,
            audio_capture: None,
            audio_playback: Arc::clone(&playback_sink),
            host_controls: None,
        });
    }

    register_session(
        handle,
        &state,
        EventForwarderContext {
            app,
            role: SessionRole::Client,
            protocol,
            video_channel: Arc::clone(&state.video_channel),
            host_controls: None,
            playback_sink: Some(playback_sink),
        },
    )
    .await;
    Ok(initial)
}

async fn stop_active_internal(state: &AppState) {
    state.touch_gamepad.set(None);
    crate::social::end(&state.social, &state.voice);
    if let Some(forwarder) = state.active_forwarder.lock().await.take() {
        forwarder.abort();
        let _ = forwarder.await;
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    state.native_viewer.lock().unwrap_or_else(|e| e.into_inner()).take();
    #[cfg(target_os = "android")]
    {
        crate::android_jni::reset_route();
        crate::haptics::deliver_android(crate::haptics::Rumble::default(), false);
    }
    if let Some(tx) = state.active_tx.lock().await.take() {
        tx.close();
    }
    *state.telemetry.lock().await = None;
    let pending_pipeline = state
        .active_pipeline
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    if let Some(pipeline) = pending_pipeline {
        let _ = tokio::task::spawn_blocking(move || pipeline.shutdown()).await;
    }
}

#[tauri::command]
pub async fn stop_session(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.host_auto_rehost.store(false, Ordering::Release);
    let _lifecycle = state.session_lifecycle.lock().await;
    stop_active_internal(&state).await;
    let _ = app.emit(
        "vmax://hardware-telemetry",
        HardwareTelemetryPayload::default(),
    );
    Ok(())
}

#[tauri::command]
pub async fn get_network_snapshot(state: State<'_, AppState>) -> Result<NetworkTelemetry, String> {
    let tel_opt = state.telemetry.lock().await.clone();
    if let Some(tel) = tel_opt {
        Ok(tel.lock().await.clone())
    } else {
        Ok(NetworkTelemetry::default())
    }
}

/// The invite of the running session, under the same conditions as the Host page shows it.
#[cfg(desktop)]
fn shareable_invite(now: &NetworkTelemetry) -> Option<&str> {
    let invite = now.invite_uri.as_deref().filter(|_| now.role == Some(SessionRole::Host))?;
    let open = now.phase == ConnectionPhase::WaitingForPeer
        || now.phase == ConnectionPhase::Connected && invite.starts_with("vmax://join/auto?");
    open.then_some(invite)
}

#[cfg(desktop)]
pub(crate) async fn live_invite(state: State<'_, AppState>) -> Result<String, String> {
    shareable_invite(&get_network_snapshot(state).await?)
        .map(str::to_owned)
        .ok_or_else(|| "There is no invite to copy right now. Start hosting first.".into())
}

#[cfg(test)]
#[test]
fn only_an_open_host_session_has_an_invite_to_copy() {
    let auto = "vmax://join/auto?x=1";
    let shown = |role, phase, invite: &str| {
        shareable_invite(&NetworkTelemetry { role: Some(role), phase, invite_uri: Some(invite.into()), ..Default::default() }).is_some()
    };
    assert!(shown(SessionRole::Host, ConnectionPhase::WaitingForPeer, "vmax://join/ABCD-EFGH"));
    assert!(shown(SessionRole::Host, ConnectionPhase::Connected, auto));
    assert!(!shown(SessionRole::Host, ConnectionPhase::Connected, "vmax://join/ABCD-EFGH"));
    assert!(!shown(SessionRole::Host, ConnectionPhase::Disconnected, auto));
    assert!(!shown(SessionRole::Client, ConnectionPhase::Connected, auto));
}

pub(crate) fn app_data_file(app: &AppHandle, filename: &str) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map(|dir| dir.join(filename))
        .map_err(|err| err.to_string())
}

fn load_saved_connections(app: &AppHandle) -> Result<SavedConnections, String> {
    let path = app_data_file(app, "saved-connections.json")?;
    read_json(&path)
        .map(|saved| saved.unwrap_or_default())
        .map_err(|err| err.to_string())
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SavedConnectionUpdate {
    SaveNetwork {
        name: String,
        endpoint: String,
    },
    RemoveNetwork {
        endpoint: String,
    },
}

#[tauri::command]
pub async fn get_saved_connections(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SavedConnections, String> {
    let _lifecycle = state.session_lifecycle.lock().await;
    load_saved_connections(&app)
}

#[tauri::command]
pub async fn update_saved_connections(
    app: AppHandle,
    state: State<'_, AppState>,
    update: SavedConnectionUpdate,
) -> Result<SavedConnections, String> {
    let _lifecycle = state.session_lifecycle.lock().await;
    let mut saved = load_saved_connections(&app)?;
    match update {
        SavedConnectionUpdate::SaveNetwork { name, endpoint } => {
            saved.save_network(name, endpoint)?
        }
        SavedConnectionUpdate::RemoveNetwork { endpoint } => {
            saved
                .networks
                .retain(|network| network.endpoint != endpoint);
        }
    }
    write_json(&app_data_file(&app, "saved-connections.json")?, &saved)
        .map_err(|err| err.to_string())?;
    Ok(saved)
}

#[tauri::command]
pub async fn toggle_local_signaling(
    state: State<'_, AppState>,
    enable: bool,
) -> Result<LocalRelayStatus, String> {
    let mut guard = state.local_relay.lock().await;
    if enable {
        if let Some(existing) = guard.as_ref() {
            let port = existing.local_addr.port();
            let lan_ws_url = discover_primary_lan_ip().map(|ip| format!("ws://{ip}:{port}"));
            return Ok(LocalRelayStatus {
                running: true,
                ws_url: Some(format!("ws://127.0.0.1:{port}")),
                lan_ws_url,
            });
        }
        let srv = LocalSignalingServer::start("0.0.0.0:8787")
            .await
            .or_else(|_| futures_executor_fallback());
        let srv = match srv {
            Ok(s) => s,
            Err(_) => LocalSignalingServer::start("0.0.0.0:0")
                .await
                .map_err(|e| e.to_string())?,
        };
        let port = srv.local_addr.port();
        let ws_url = format!("ws://127.0.0.1:{port}");
        let lan_ws_url = discover_primary_lan_ip().map(|ip| format!("ws://{ip}:{port}"));
        *guard = Some(srv);
        Ok(LocalRelayStatus {
            running: true,
            ws_url: Some(ws_url),
            lan_ws_url,
        })
    } else {
        if let Some(mut srv) = guard.take() {
            srv.stop();
        }
        Ok(LocalRelayStatus {
            running: false,
            ws_url: None,
            lan_ws_url: None,
        })
    }
}

fn futures_executor_fallback() -> Result<LocalSignalingServer, std::io::Error> {
    Err(std::io::Error::new(
        std::io::ErrorKind::AddrInUse,
        "port 8787 unavailable",
    ))
}

#[tauri::command]
pub async fn scan_lan_hosts() -> Result<Vec<DiscoveredHost>, String> {
    crate::signaling::discover_lan_hosts(Duration::from_millis(1400))
        .await
        .map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
pub struct RelayTest {
    elapsed_ms: u32,
    media_forwarded: bool,
}

#[tauri::command]
pub async fn test_media_relay(endpoint: String) -> Result<RelayTest, String> {
    if let Some(url) = crate::net::regional::endpoint(&endpoint) {
        let started = Instant::now();
        crate::net::regional::probe(&url)
            .await.map_err(|error| error.to_string())?;
        return Ok(RelayTest {
            elapsed_ms: started.elapsed().as_millis() as u32,
            media_forwarded: false,
        });
    }
    let endpoint = crate::signaling::validate_signaling_url(endpoint.trim())
        .map_err(|error| error.to_string())?;
    crate::relay_probe::check(endpoint.as_str())
        .await
        .map(|elapsed| RelayTest {
            elapsed_ms: elapsed.as_millis() as u32,
            media_forwarded: true,
        })
        .map_err(|error| error.to_string())
}

/// Settings "Test TURN": returns the allocation round trip in milliseconds.
#[tauri::command]
pub async fn test_turn_relay(server: String, username: String, password: String) -> Result<u32, String> {
    crate::turn_relay::check(&server, username, password)
        .await
        .map(|elapsed| elapsed.as_millis() as u32)
}

#[tauri::command]
pub async fn list_relay_rooms(endpoint: String) -> Result<Vec<RoomSummary>, String> {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        return Err("Choose a signaling endpoint before listing rooms.".to_string());
    }
    crate::signaling::list_relay_rooms(trimmed)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn subscribe_stream_frames(
    state: State<'_, AppState>,
    on_frame: Channel<InvokeResponseBody>,
) -> Result<(), String> {
    {
        let mut guard = state
            .video_channel
            .lock()
            .map_err(|_| "failed to register video frame channel".to_string())?;
        *guard = Some(VideoDelivery {
            channel: on_frame,
            in_flight: false,
            pending: std::collections::VecDeque::new(),
            superseded: 0,
        });
    }
    // The connection can deliver its first IDR before the WebView opens this
    // IPC channel. An idle desktop may never send another frame by itself.
    // A viewer that has just opened the channel has decoded nothing yet, so it
    // has no reference to name: this is the one honest case for a full IDR.
    request_keyframe(state, Some("viewer ready".into()), None).await
}

#[tauri::command]
pub fn acknowledge_stream_frame(state: State<'_, AppState>, channel_id: u32) {
    if let Ok(mut guard) = state.video_channel.lock()
        && let Some(delivery) = guard.as_mut()
        && delivery.channel.id() == channel_id
    {
        delivery.in_flight = false;
        delivery.flush();
    }
}

#[tauri::command]
pub fn unsubscribe_stream_frames(state: State<'_, AppState>, channel_id: u32) {
    if let Ok(mut guard) = state.video_channel.lock()
        && guard.as_ref().is_some_and(|delivery| delivery.channel.id() == channel_id)
    {
        *guard = None;
    }
}

#[tauri::command]
pub async fn send_input_event(
    state: State<'_, AppState>,
    input: FrontendInputPayload,
) -> Result<(), String> {
    let tx_opt = state.active_tx.lock().await.clone();
    let Some(tx) = tx_opt else {
        return Ok(());
    };
    let seq = state.seq_counter.fetch_add(1, Ordering::Relaxed);
    let pkt = build_input_packet(seq, input);
    // A position is replaced by the next one, so a full queue may drop it. Relative
    // movement adds up: dropping it would lose part of a turn, so it waits for room.
    if matches!(pkt.event, InputEvent::MouseMoveAbs { .. } | InputEvent::Pen { state: crate::protocol::PEN_IN_RANGE, .. })
        || matches!(
            pkt.event,
            InputEvent::TouchPointer {
                action: crate::protocol::TouchAction::Drag,
                ..
            }
        )
    {
        let _ = tx.input_tx.try_send(pkt);
    } else {
        let _ = tx.input_tx.send(pkt).await;
    }
    Ok(())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TextFocusPayload {
    tap_id: u32,
    editable: bool,
}

#[tauri::command]
pub async fn set_fullscreen_keyboard_capture(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    enabled: bool,
    shortcut_scan: u32,
    shortcut_modifiers: u8,
    capture_id: u32,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use crate::input::keyboard_capture::{CaptureEvent, start, stop};
        let app = window.app_handle().clone();
        if !enabled {
            return window
                .run_on_main_thread(move || stop(capture_id))
                .map_err(|error| error.to_string());
        }
        let telemetry = state
            .telemetry
            .lock()
            .await
            .clone()
            .ok_or("No active stream")?;
        let snapshot = telemetry.lock().await;
        if snapshot.role != Some(SessionRole::Client)
            || snapshot.phase != ConnectionPhase::Connected
        {
            return Err("Join a stream before capturing system shortcuts".into());
        }
        drop(snapshot);
        let tx = state
            .active_tx
            .lock()
            .await
            .clone()
            .ok_or("No active stream")?;
        let hwnd = window.hwnd().map_err(|error| error.to_string())?.0 as usize;
        let (events, mut recv) = tokio::sync::mpsc::unbounded_channel();
        let (ready, result) = tokio::sync::oneshot::channel();
        window
            .run_on_main_thread(move || {
                let hwnd = windows::Win32::Foundation::HWND(hwnd as *mut _);
                let _ = ready.send(start(
                    capture_id,
                    hwnd,
                    (shortcut_scan, shortcut_modifiers),
                    events,
                ));
            })
            .map_err(|error| error.to_string())?;
        result.await.map_err(|error| error.to_string())??;
        let seq_counter = Arc::clone(&state.seq_counter);
        tauri::async_runtime::spawn(async move {
            let mut by_user = false;
            loop {
                tokio::select! {
                    _ = tx.input_tx.closed() => break,
                    event = recv.recv() => match event {
                        Some(CaptureEvent::Key(input)) => {
                            let seq = seq_counter.fetch_add(1, Ordering::Relaxed);
                            if tx.input_tx.send(build_input_packet(seq, input)).await.is_err() { break; }
                        }
                        Some(CaptureEvent::ToggleOverlay) => {
                            let _ = app.emit("vmax://toggle-stream-overlay", ());
                        }
                        Some(CaptureEvent::NextScreen) => {
                            let _ = app.emit("vmax://next-host-screen", ());
                        }
                        Some(CaptureEvent::Released(asked)) => { by_user = asked; break; }
                        None => break,
                    }
                }
            }
            let _ = app.emit("vmax://keyboard-capture-released", serde_json::json!({ "id": capture_id, "byUser": by_user }));
        });
        Ok(())
    }
    // The viewer forwards the keys itself; the window only needs the whole keyboard. Its release
    // shortcut and double Esc are handled there too.
    #[cfg(target_os = "linux")]
    {
        use crate::input::keyboard_grab_linux::{start, stop};
        let _ = (shortcut_scan, shortcut_modifiers);
        if !enabled {
            return window
                .run_on_main_thread(move || stop(capture_id))
                .map_err(|error| error.to_string());
        }
        let telemetry = state
            .telemetry
            .lock()
            .await
            .clone()
            .ok_or("No active stream")?;
        let snapshot = telemetry.lock().await;
        if snapshot.role != Some(SessionRole::Client)
            || snapshot.phase != ConnectionPhase::Connected
        {
            return Err("Join a stream before capturing system shortcuts".into());
        }
        drop(snapshot);
        let app = window.app_handle().clone();
        let (ready, result) = tokio::sync::oneshot::channel();
        let target = window.clone();
        window
            .run_on_main_thread(move || {
                let started = target.gtk_window().map_err(|error| error.to_string()).and_then(|gtk| {
                    start(capture_id, gtk, move |id| {
                        let _ = app.emit("vmax://keyboard-capture-released", serde_json::json!({ "id": id, "byUser": false }));
                    })
                });
                let _ = ready.send(started);
            })
            .map_err(|error| error.to_string())?;
        result.await.map_err(|error| error.to_string())?
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (
            window,
            state,
            enabled,
            shortcut_scan,
            shortcut_modifiers,
            capture_id,
        );
        Err("System shortcut capture is available on Windows and Linux computers".into())
    }
}

#[tauri::command]
pub async fn send_remote_text(state: State<'_, AppState>, text: String) -> Result<(), String> {
    if text.len() > 4096 {
        return Err("Remote keyboard text exceeds 4096 bytes".into());
    }
    let Some(tx) = state.active_tx.lock().await.clone() else {
        return Ok(());
    };
    for character in text.chars() {
        let scan_code = match character {
            '\u{8}' => 0x0e,
            '\t' => 0x0f,
            '\n' => 0x1c,
            _ => 0,
        };
        if scan_code != 0 {
            for pressed in [true, false] {
                let seq = state.seq_counter.fetch_add(1, Ordering::Relaxed);
                let pkt = build_input_packet(
                    seq,
                    FrontendInputPayload::Key {
                        scan_code,
                        pressed,
                        modifiers: 0,
                    },
                );
                tx.input_tx.send(pkt).await.map_err(|e| e.to_string())?;
            }
        } else if !character.is_control() {
            let packet = InputPacket {
                seq: state.seq_counter.fetch_add(1, Ordering::Relaxed),
                client_ts_us: crate::input::now_unix_us(),
                event: InputEvent::Unicode {
                    codepoint: character as u32,
                },
            };
            tx.input_tx.send(packet).await.map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Types this device's clipboard on the host, for places where pasting does not work.
#[tauri::command]
pub async fn type_clipboard(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let Some(text) = crate::clipboard::text(&app).await else {
        return Err("There is no text on this device's clipboard.".into());
    };
    if text.len() > 4096 {
        return Err("The copied text is too long to type. Copy a shorter part.".into());
    }
    send_remote_text(state, text).await
}

/// Limits one guest (player slot) to the listed devices.
#[tauri::command]
pub fn set_guest_slot_permissions(
    state: State<'_, AppState>,
    slot: usize,
    keyboard: bool,
    mouse: bool,
    controller: bool,
) -> Result<(), String> {
    let pipeline = state
        .active_pipeline
        .lock()
        .map_err(|err| err.to_string())?;
    let controls = pipeline
        .as_ref()
        .and_then(|pipeline| pipeline.host_controls.as_ref())
        .ok_or_else(|| "Start hosting before changing guest permissions.".to_string())?;
    let blocked = controls
        .slot_input_blocked
        .get(slot)
        .ok_or_else(|| "That guest left.".to_string())?;
    blocked.store(slot_block_mask(keyboard, mouse, controller), Ordering::Release);
    Ok(())
}

#[derive(Serialize)]
pub struct GuestControl {
    host_only: bool,
    /// What each player slot may use.
    slots: Vec<crate::net::host::Limits>,
}

/// Lets one guest control this PC, or only watch. Says what every guest may use now.
#[tauri::command]
pub async fn set_guest_control(state: State<'_, AppState>, slot: usize, allow: bool) -> Result<GuestControl, String> {
    let answer = {
        let pipeline = state.active_pipeline.lock().map_err(|err| err.to_string())?;
        let host = pipeline
            .as_ref()
            .and_then(|pipeline| pipeline.host_controls.as_ref())
            .ok_or_else(|| "Start hosting before changing guest permissions.".to_string())?;
        host.set_control(slot, allow);
        let slots = host.slot_input_blocked.iter().map(|blocked| {
            let may = |device: u8| blocked.load(Ordering::Acquire) & device == 0;
            crate::net::host::Limits { keyboard: may(GUEST_KEYBOARD), mouse: may(GUEST_MOUSE), controller: may(GUEST_CONTROLLER) }
        });
        GuestControl { host_only: host.host_only_input.load(Ordering::Acquire), slots: slots.collect() }
    };
    // A no to someone who could only watch changes nothing, so it is said here.
    if !allow && let Some(host) = state.active_tx.lock().await.as_ref().and_then(|tx| tx.hybrid.clone()) {
        host.send_social(&control_message(slot, 0));
    }
    Ok(answer)
}

/// Lets one guest change which screen everyone sees, or stops it.
#[tauri::command]
pub fn set_guest_screens(state: State<'_, AppState>, slot: usize, allowed: bool) -> Result<(), String> {
    let pipeline = state.active_pipeline.lock().map_err(|err| err.to_string())?;
    pipeline
        .as_ref()
        .and_then(|pipeline| pipeline.host_controls.as_ref())
        .ok_or_else(|| "Start hosting before changing guest permissions.".to_string())?
        .answer_screens(slot, allowed);
    Ok(())
}

fn slot_block_mask(keyboard: bool, mouse: bool, controller: bool) -> u8 {
    GUEST_ALL & !(u8::from(keyboard) * GUEST_KEYBOARD | u8::from(mouse) * GUEST_MOUSE | u8::from(controller) * GUEST_CONTROLLER)
}

/// A link that lets one person in, for a while, with only these permissions.
#[tauri::command]
pub async fn one_time_invite(
    state: State<'_, AppState>,
    minutes: u32,
    limits: crate::net::host::Limits,
) -> Result<String, String> {
    let invite = get_network_snapshot(state.clone()).await?.invite_uri;
    let host = state.active_tx.lock().await.as_ref().and_then(|tx| tx.hybrid.clone());
    let (Some(invite), Some(host)) = (invite, host) else {
        return Err("One-time links need hosting with the Auto connection.".into());
    };
    let key = host.one_time_key(limits, Duration::from_secs(u64::from(minutes.clamp(1, 24 * 60)) * 60));
    crate::net::hybrid::invite_with_key(&invite, &key).ok_or_else(|| "The invite is not ready yet.".into())
}

/// Makes a one-time link that opens in a web browser, without the app.
#[tauri::command]
pub async fn browser_invite(
    app: AppHandle,
    state: State<'_, AppState>,
    minutes: u32,
    limits: crate::net::host::Limits,
) -> Result<String, String> {
    let host = state.active_tx.lock().await.as_ref().and_then(|tx| tx.hybrid.clone());
    let Some(host) = host else {
        return Err("Browser links need hosting with the Auto connection.".into());
    };
    #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
    {
        use crate::internet::BrowserDoor;
        let _one = state.opening_door.lock().await;
        let guests = host.browser_door();
        let address = match BrowserDoor::address(&state.browser_door, &guests) {
            Some(address) => address,
            None => {
                let directory = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("internet");
                BrowserDoor::open(&state.browser_door, &directory, guests).await?
            }
        };
        let key = host.one_time_key(limits, Duration::from_secs(u64::from(minutes.clamp(1, 24 * 60)) * 60));
        // After the #, which browsers keep to themselves.
        Ok(format!("{address}/#{key}"))
    }
    #[cfg(not(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64"))))]
    {
        let _ = (app, host, minutes, limits);
        Err("Browser links need Windows or 64-bit Linux on the host.".into())
    }
}

/// How this network's router hands out ports, which decides whether two people can connect directly.
#[tauri::command]
pub async fn nat_type() -> String {
    use crate::connectivity::{NatBehavior, classify_nat};
    let Ok(socket) = tokio::net::UdpSocket::bind("0.0.0.0:0").await else { return "unknown".into() };
    let seen = crate::stun::ipv4_mappings(&socket, crate::stun::DEFAULT_STUN_SERVERS, Duration::from_secs(2)).await;
    let [first, second, ..] = seen[..] else {
        return if seen.is_empty() { "UDP blocked or offline" } else { "unknown (one answer)" }.into();
    };
    if first.ip() != second.ip() {
        return "symmetric, several public addresses (direct connections rarely work)".into();
    }
    match classify_nat(Some(first.port()), Some(second.port())) {
        NatBehavior::EndpointIndependent => "open or cone (direct connections work)",
        NatBehavior::AddressDependent => "address-dependent (direct connections often work)",
        NatBehavior::Symmetric => "symmetric (direct connections may need a relay)",
    }
    .into()
}

/// Tells the person at this computer that someone waits for them, unless Desklasso is in front of them.
#[tauri::command]
pub fn notify_if_away(app: AppHandle, title: String, body: String) {
    #[cfg(desktop)]
    {
        use tauri_plugin_notification::NotificationExt;
        if app.webview_windows().values().any(|window| window.is_focused().unwrap_or(false)) {
            return;
        }
        let window = app.get_webview_window("main");
        let _ = app.notification().builder().title(title).body(body).show();
        if let Some(window) = window {
            let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
    }
    #[cfg(not(desktop))]
    let _ = (app, title, body);
}

/// Saves a diagnostics report in Downloads and says where.
#[tauri::command]
pub async fn save_diagnostics(app: AppHandle, report: String) -> Result<String, String> {
    if report.len() > 1 << 20 {
        return Err("The report is too long.".into());
    }
    let folder = app.path().download_dir().map_err(|e| e.to_string())?.join("Desklasso");
    tokio::fs::create_dir_all(&folder).await.map_err(|e| e.to_string())?;
    let name = format!("Desklasso diagnostics {}.txt", chrono::Local::now().format("%Y-%m-%d %H-%M-%S"));
    let file = folder.join(name);
    tokio::fs::write(&file, report).await.map_err(|e| format!("The report could not be saved: {e}"))?;
    Ok(file.display().to_string())
}

/// Ends one guest's stream. Its input stops at once, and coming back needs the host's yes.
#[tauri::command]
pub async fn remove_guest(state: State<'_, AppState>, slot: usize) -> Result<(), String> {
    {
        let pipeline = state
            .active_pipeline
            .lock()
            .map_err(|err| err.to_string())?;
        if let Some(blocked) = pipeline
            .as_ref()
            .and_then(|pipeline| pipeline.host_controls.as_ref())
            .and_then(|controls| controls.slot_input_blocked.get(slot))
        {
            blocked.store(GUEST_ALL, Ordering::Release);
        }
    }
    let group = state
        .active_tx
        .lock()
        .await
        .as_ref()
        .and_then(|tx| tx.hybrid.clone())
        .ok_or_else(|| "Only multi-player hosting can remove one guest. Stop hosting to end the stream.".to_string())?;
    if group.remove(slot) { Ok(()) } else { Err("That guest already left.".into()) }
}

/// The host's answer to "Allow this viewer?". Returns true when it went to a single waiting
/// viewer; otherwise a refusal is handled by the UI stopping the session.
#[tauri::command]
pub async fn answer_join_request(state: State<'_, AppState>, allow: bool) -> Result<bool, String> {
    if let Some(host) = state.active_tx.lock().await.as_ref().and_then(|tx| tx.hybrid.clone()) {
        // The viewer may have given up already; hosting goes on either way.
        host.answer_join(allow);
        return Ok(true);
    }
    let pipeline = state
        .active_pipeline
        .lock()
        .map_err(|err| err.to_string())?;
    let controls = pipeline
        .as_ref()
        .and_then(|pipeline| pipeline.host_controls.as_ref())
        .ok_or_else(|| "No hosting session.".to_string())?;
    controls.viewer_allowed.store(allow, Ordering::Release);
    if allow && controls.viewer_live.load(Ordering::Acquire) {
        controls.connected.store(true, Ordering::Relaxed);
        controls.force_idr.store(true, Ordering::Release);
    }
    Ok(false)
}

#[tauri::command]
pub fn set_host_only_input(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    let pipeline = state
        .active_pipeline
        .lock()
        .map_err(|err| err.to_string())?;
    let controls = pipeline
        .as_ref()
        .and_then(|pipeline| pipeline.host_controls.as_ref())
        .ok_or_else(|| "Start hosting before changing live input permissions.".to_string())?;
    if !enabled {
        controls.default_blocked.store(controls.start_blocked, Ordering::Release);
    }
    controls.host_only_input.store(enabled, Ordering::Release);
    Ok(())
}

/// The host's own key for "Only I control this PC". It never gives control away, so pressing it twice
/// is harmless.
#[tauri::command]
pub fn take_input_back(app: AppHandle) {
    if set_host_only_input(app.state(), true).is_ok() {
        let _ = app.emit("vmax://input-taken-back", ());
    }
}

#[tauri::command]
pub fn set_exclusive_input(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    let pipeline = state
        .active_pipeline
        .lock()
        .map_err(|err| err.to_string())?;
    let controls = pipeline
        .as_ref()
        .and_then(|pipeline| pipeline.host_controls.as_ref())
        .ok_or_else(|| "Start hosting before changing live input permissions.".to_string())?;
    controls.exclusive_input.store(enabled, Ordering::Release);
    Ok(())
}

#[tauri::command]
pub fn set_stream_input_paused(state: State<'_, AppState>, paused: bool) {
    state.stream_input_paused.store(paused, Ordering::Release);
    if paused {
        state.touch_gamepad.set(None);
    }
}

#[tauri::command]
pub fn set_touch_gamepad(state: State<'_, AppState>, input: Option<TouchGamepadInput>) {
    if !state.stream_input_paused.load(Ordering::Acquire) {
        state.touch_gamepad.set(input);
    }
}

/// Whether this is the Android app on a Chromebook, which can share its screen.
#[tauri::command]
pub async fn is_chromebook(window: tauri::WebviewWindow) -> bool {
    #[cfg(target_os = "android")]
    {
        let Ok(host) = crate::android_jni::app_class(&window, "com.vmax.app.VmaxHost").await else {
            return false;
        };
        host.call(|env, class| {
            let activity = jni::objects::JValue::Object(host.activity.as_obj());
            env.call_static_method(class, "isChromebook", "(Landroid/app/Activity;)Z", &[activity])?.z()
        })
        .unwrap_or(false)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = window;
        false
    }
}

/// Asks the Android activity for the panel's fastest refresh mode; 0 if unknown.
#[cfg(target_os = "android")]
async fn android_panel_refresh_hz(window: &tauri::WebviewWindow) -> u16 {
    let (reply, result) = tokio::sync::oneshot::channel();
    let queued = window.with_webview(move |webview| {
        webview.jni_handle().exec(move |env, activity, _webview| {
            let _ = reply.send(crate::android_jni::max_refresh_hz(env, activity));
        });
    });
    if queued.is_err() {
        return 0;
    }
    match tokio::time::timeout(std::time::Duration::from_secs(1), result).await {
        Ok(Ok(Ok(hz))) => hz,
        _ => 0,
    }
}

/// Refresh rate of the screen this window is on; 0 when only the WebView can measure it.
#[tauri::command]
pub fn viewer_refresh_hz(window: tauri::WebviewWindow) -> u32 {
    #[cfg(target_os = "windows")]
    {
        let monitor = window.current_monitor().ok().flatten();
        monitor
            .and_then(|monitor| crate::capture::win::DisplayMode::current_hz(monitor.name()?))
            .unwrap_or(0)
    }
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::*;
        let screen = window.gtk_window().ok().and_then(|window| {
            let inner = window.window()?;
            inner.display().monitor_at_window(&inner)
        });
        // In thousandths of a hertz.
        screen.map_or(0, |screen| ((screen.refresh_rate().max(0) + 500) / 1000) as u32)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = window;
        0
    }
}

#[tauri::command]
pub async fn report_client_capabilities(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    codecs: Vec<VideoCodec>,
    display: Option<crate::handshake::ClientDisplay>,
    native_decoder: Option<bool>,
    fps_limit: Option<u16>,
) -> Result<(), String> {
    let mut normalized = codecs;
    // The WebView's measured rate is often 60 on a 120 Hz phone, which capped streams at 60 FPS.
    #[cfg(target_os = "android")]
    let panel_hz = android_panel_refresh_hz(&window).await;
    #[cfg(not(target_os = "android"))]
    let _ = window;
    #[cfg(target_os = "android")]
    let display = display.map(|mut display| {
        let refresh_hz = crate::haptics::android_refresh_hz().max(panel_hz);
        if refresh_hz != 0 {
            display.max_refresh_hz = refresh_hz;
        }
        if native_decoder.unwrap_or(true) {
            if crate::android_jni::supports(VideoCodec::Hevc) && !normalized.contains(&VideoCodec::Hevc) {
                normalized.insert(0, VideoCodec::Hevc);
            }
            display.hevc_main10 |= crate::android_jni::supports(VideoCodec::HevcMain10);
        }
        display
    });
    #[cfg(not(target_os = "android"))]
    let _ = native_decoder;
    // Hosts pace the stream by the viewer's screen, so a slower screen is a frame rate limit.
    let display = display.map(|mut display| {
        if let Some(limit) = fps_limit.filter(|limit| *limit >= 30) {
            display.max_refresh_hz = if display.max_refresh_hz == 0 { limit } else { display.max_refresh_hz.min(limit) };
        }
        display
    });
    if !normalized.contains(&VideoCodec::H264) {
        normalized.push(VideoCodec::H264);
    }
    // The page can decode AV1 where the faster built-in player can't: then H.265 stays first.
    // Phones keep H.265 first as well: their AV1 player has never been tried on a real one.
    if let Some(index) = normalized.iter().position(|codec| *codec == VideoCodec::Av1) {
        #[cfg(target_os = "windows")]
        let first = tokio::task::spawn_blocking(native_client::plays_av1).await.unwrap_or(false);
        #[cfg(not(target_os = "windows"))]
        let first = false;
        let av1 = normalized.remove(index);
        normalized.insert(if first { 0 } else { normalized.len() }, av1);
    }
    if let Ok(mut guard) = state.client_codecs.lock() {
        *guard = normalized;
    }
    if let Ok(mut guard) = state.client_display.lock() {
        *guard = display;
    }
    if let Some(tx) = state.active_tx.lock().await.clone() {
        send_viewer_codecs(&state, &tx);
    }
    Ok(())
}

/// The latency self-test in Settings. A session needs the same encoder, so not beside one.
#[tauri::command]
pub async fn run_benchmark(state: State<'_, AppState>) -> Result<String, String> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                RUNNING.store(false, Ordering::Release);
            }
        }
        if get_network_snapshot(state).await?.role.is_some() {
            return Err("Stop hosting or leave the stream first.".into());
        }
        if RUNNING.swap(true, Ordering::AcqRel) {
            return Err("The test is already running.".into());
        }
        let _done = Done;
        crate::net::hybrid::benchmark::run().await
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = state;
        Err("The test needs a computer that can host.".into())
    }
}

/// `--benchmark`: the same test in a terminal.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) fn print_benchmark() -> i32 {
    println!("Filming this screen for 11 seconds…");
    // On a worker, like a real session: the main thread's stack on Windows is too small for a stream.
    let result = tauri::async_runtime::block_on(tauri::async_runtime::spawn(crate::net::hybrid::benchmark::run()));
    match result.unwrap_or_else(|error| Err(error.to_string())) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(error) => {
            println!("{error}");
            1
        }
    }
}

/// What this viewer can decode now, best first.
fn viewer_codecs(state: &AppState) -> Vec<VideoCodec> {
    #[allow(unused_mut)]
    let mut codecs = state.client_codecs.lock().map(|codecs| codecs.clone()).unwrap_or_else(|_| vec![VideoCodec::H264]);
    #[cfg(target_os = "linux")]
    if state.native_viewer.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(native_client::Viewer::takes_hevc) {
        codecs.insert(0, VideoCodec::Hevc);
    }
    codecs
}

fn send_viewer_codecs(state: &AppState, tx: &SessionTx) {
    let _ = tx.control_tx.try_send(ControlMessage::ClientCapabilities {
        preferred_codecs: viewer_codecs(state),
        display: state.client_display.lock().ok().and_then(|display| *display),
        display_switch: true,
        name: viewer_name(),
        sound: crate::net::hybrid::sound::OPUS_COPIES,
    });
}

/// Shows another of the host's screens, or with no id the one the host chose.
#[tauri::command]
pub async fn switch_host_display(state: State<'_, AppState>, id: Option<String>) -> Result<(), String> {
    let snapshot = get_network_snapshot(state.clone()).await?;
    if snapshot.role != Some(SessionRole::Client) || snapshot.phase != ConnectionPhase::Connected {
        return Err("Connect to a stream first".into());
    }
    let tx = state.active_tx.lock().await.clone().ok_or("Connect to a stream first")?;
    tx.control_tx
        .try_send(ControlMessage::SwitchDisplay { id })
        .map_err(|_| "The host is busy; try again".to_string())
}

#[tauri::command]
pub async fn set_stream_bitrate_limit(state: State<'_, AppState>, mbps: u32) -> Result<(), String> {
    let snapshot = get_network_snapshot(state.clone()).await?;
    if snapshot.role != Some(SessionRole::Client) || snapshot.phase != ConnectionPhase::Connected {
        return Err("Connect to a stream first".into());
    }
    let tx = state
        .active_tx
        .lock()
        .await
        .clone()
        .ok_or("Session ended")?;
    tx.control_tx
        .try_send(ControlMessage::ClientBitrateLimit {
            mbps: mbps.clamp(1, 200),
        })
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn reconnect_stream_gamepad(state: State<'_, AppState>) -> Result<(), String> {
    let snapshot = get_network_snapshot(state.clone()).await?;
    if snapshot.role != Some(SessionRole::Client) || snapshot.phase != ConnectionPhase::Connected {
        return Err("Connect to a stream first".into());
    }
    let tx = state
        .active_tx
        .lock()
        .await
        .clone()
        .ok_or("Session ended")?;
    tx.control_tx
        .try_send(ControlMessage::ReconnectGamepad)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn request_keyframe(
    state: State<'_, AppState>,
    reason: Option<String>,
    last_good_frame_id: Option<u32>,
) -> Result<(), String> {
    if let Some(tx) = state.active_tx.lock().await.clone() {
        let _ = tx.control_tx.try_send(ControlMessage::RequestKeyframe {
            // The host answers a request that names a decodable frame with an
            // intra-refresh wave, which is cheap and keeps the stream's bitrate
            // flat. Only a viewer with no usable reference at all (a decoder
            // reset, the first frame, a codec change) needs a full IDR, and
            // that costs a keyframe-sized burst.
            last_good_frame_id,
            reason: reason.unwrap_or_else(|| "decoder sync".to_string()),
        });
    }
    Ok(())
}

#[tauri::command]
pub async fn update_runtime_audio_denoise(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    state.audio_denoise_flag.store(enabled, Ordering::Relaxed);
    if let Ok(mut s) = state.runtime_settings.lock() {
        s.audio.ai_noise_suppression = enabled;
    }
    if let Ok(guard) = state.active_pipeline.lock()
        && let Some(ref pipeline) = *guard
        && let Some(ref ac) = pipeline.audio_capture
    {
        ac.set_rnnoise_enabled(enabled);
    }
    Ok(())
}

/// Smoothest playback on this device: a longer buffer, for more delay.
#[tauri::command]
pub fn set_smoothest(enabled: bool) {
    crate::presenter::SMOOTHEST.store(enabled, Ordering::Relaxed);
}

#[tauri::command]
pub async fn set_haptics_enabled(
    state: State<'_, AppState>,
    enabled: bool,
    intensity: u8,
) -> Result<(), String> {
    state.haptics.set(enabled, intensity);
    if (!enabled || intensity == 0)
        && let Some(tx) = state.active_tx.lock().await.as_ref()
    {
        tx.haptics_tx
            .send_replace(crate::haptics::Rumble::default());
    }
    #[cfg(target_os = "android")]
    if !enabled || intensity == 0 {
        crate::haptics::deliver_android(crate::haptics::Rumble::default(), false);
    }
    Ok(())
}

#[tauri::command]
pub fn get_haptics_settings(state: State<'_, AppState>) -> crate::haptics::HapticsSettings {
    state.haptics.get()
}

#[tauri::command]
pub fn graphics_backends() -> crate::graphics::BackendCaps {
    crate::graphics::probe()
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: VmaXSettingsPayload,
) -> Result<(), String> {
    crate::capture::set_lock_resolution(settings.video.lock_resolution);
    crate::capture::set_constant_fps(settings.video.constant_fps);
    let clamped_fps = settings.video.framerate.clamp(30, 144);
    let (max_w, max_h) = parse_resolution_ceiling(&settings.video.resolution);
    let enc_mode = encoder_mode_to_u8(parse_encoder_mode(&settings.video.encoder));
    let fec_group = map_fec_group_size(settings.network.fec_redundancy_pct);

    if let Ok(mut guard) = state.runtime_settings.lock() {
        *guard = settings.clone();
    }
    // The viewer's drawing path is picked when Desklasso starts.
    #[cfg(target_os = "windows")]
    if let Ok(dir) = app.path().app_local_data_dir() {
        let requested = crate::graphics::Backend::parse(&settings.video.renderer);
        if let Err(error) = crate::graphics::save_choice(&dir, requested) {
            tracing::warn!(%error, "could not save the graphics choice");
        }
    }

    state
        .audio_denoise_flag
        .store(settings.audio.ai_noise_suppression, Ordering::Relaxed);

    if let Some(tx) = state.active_tx.lock().await.clone() {
        tx.set_fec_group_size(fec_group);
        let budget = session_video_budget(settings.video.bitrate_mbps, settings.video.host_upload_mbps, tx.role);
        tx.set_bitrate_policy(budget, settings.video.unlimited_bitrate);
        if let Some(host) = tx.hybrid.as_ref() {
            host.update_budget(
                budget,
                crate::bitrate::upload_share(settings.video.host_upload_mbps.max(1), 1),
                settings.video.unlimited_bitrate,
                settings.video.strict_quality,
            );
        }
    }

    let mut applied_live = false;
    if let Ok(guard) = state.active_pipeline.lock()
        && let Some(ref pipeline) = *guard
    {
        if let Some(ref ac) = pipeline.audio_capture {
            ac.set_rnnoise_enabled(settings.audio.ai_noise_suppression);
        }
        if let Some(ref ctrl) = pipeline.host_controls {
            ctrl.desired_max_w.store(max_w, Ordering::Relaxed);
            ctrl.desired_max_h.store(max_h, Ordering::Relaxed);
            ctrl.desired_fps.store(clamped_fps, Ordering::Relaxed);
            ctrl.bitrate_limit_bps.store(
                session_video_budget(settings.video.bitrate_mbps, settings.video.host_upload_mbps, SessionRole::Host),
                Ordering::Relaxed,
            );
            ctrl.desired_encoder_mode.store(enc_mode, Ordering::Relaxed);
            if let Ok(mut gpu) = ctrl.desired_encoder_gpu.lock() {
                gpu.clone_from(&settings.video.encoder_gpu);
            }
            ctrl.sharpness
                .store(settings.video.sharpness.min(100), Ordering::Relaxed);
            ctrl.hardware_cursor
                .store(settings.network.hardware_cursor, Ordering::Relaxed);
            ctrl.upscaling.store(
                crate::quality::UpscalingMode::parse(&settings.video.upscaling).to_u8(),
                Ordering::Relaxed,
            );
            ctrl.pending_reconfigure.store(true, Ordering::Release);
            applied_live = true;
        }
    }

    if let Ok(mut last_cfg) = state.last_host_config.lock()
        && let Some(ref mut cfg) = *last_cfg
    {
        cfg.params.resolution = settings.video.resolution.clone();
        cfg.params.framerate = clamped_fps;
        cfg.params.host_upload_mbps = settings.video.host_upload_mbps;
        cfg.params.strict_quality = settings.video.strict_quality;
        cfg.params.max_bitrate_mbps = settings.video.bitrate_mbps.clamp(1, 200);
        cfg.params.encoder = settings.video.encoder.clone();
        cfg.params.codec = settings.video.codec.clone();
        cfg.params.chroma = settings.video.chroma.clone();
        cfg.params.lock_resolution = settings.video.lock_resolution;
        cfg.params.constant_fps = settings.video.constant_fps;
        cfg.params.unlimited_bitrate = settings.video.unlimited_bitrate;
        cfg.params.nvenc = settings.video.nvenc;
        cfg.params.encoder_gpu = settings.video.encoder_gpu.clone();
        cfg.params.sharpness = settings.video.sharpness;
        cfg.params.upscaling = settings.video.upscaling.clone();
        cfg.params.frame_pacing = settings.video.frame_pacing;
        cfg.params.jitter_window_ms = settings.network.packet_window_ms;
        cfg.params.ai_noise_suppression = settings.audio.ai_noise_suppression;
        cfg.params.audio_bitrate_kbps = settings.audio.bitrate_kbps;
        cfg.params.protocol = settings.network.protocol.clone();
        cfg.params.fec_redundancy_pct = settings.network.fec_redundancy_pct;
        cfg.params.hardware_cursor = settings.network.hardware_cursor;
    }

    if applied_live {
        emit_packet_log(
            &app,
            "SETTINGS",
            "SYNC",
            format!(
                "{} @ {} FPS · {} Mbps · FEC {}% · RNNoise {}",
                settings.video.resolution,
                clamped_fps,
                settings.video.bitrate_mbps.clamp(1, 200),
                settings.network.fec_redundancy_pct,
                if settings.audio.ai_noise_suppression {
                    "on"
                } else {
                    "off"
                }
            ),
        );
    }
    Ok(())
}

#[tauri::command]
pub async fn send_probe_packet(
    app: AppHandle,
    state: State<'_, AppState>,
    channel: String,
) -> Result<(), String> {
    let tx = state
        .active_tx
        .lock()
        .await
        .clone()
        .ok_or_else(|| "no active P2P session".to_string())?;
    let seq = state.seq_counter.fetch_add(1, Ordering::Relaxed);
    let ts_us = now_ms() * 1000;

    match channel.as_str() {
        "video" => {
            tx.video_tx
                .publish(OutboundVideoFrame {
                    meta: crate::telemetry::FrameTelemetry::full_range_hardware(1, 1920, 1080),
                    frame_id: seq as u32,
                    timestamp_us: ts_us,
                    captured_at: Instant::now(),
                    fps: 60,
                    codec: VideoCodec::Hevc,
                    is_keyframe: seq % 30 == 1,
                    payload: Bytes::from(vec![0x5A; 16_384]),
                })
                .map_err(|e| e.to_string())?;
            emit_packet_log(
                &app,
                "VIDEO",
                "TX",
                format!("Test HEVC frame #{seq} (16,384 B)"),
            );
        }
        "audio" => {
            tx.audio_tx
                .send(AudioPacket {
                    header: AudioPacketHeader {
                        codec: AudioCodec::Opus as u8,
                        flags: audio_flags::DENOISED | audio_flags::VOICE_TRACK,
                        channels: 2,
                        seq: seq as u32,
                        timestamp_us: ts_us,
                    },
                    payload: Bytes::from_static(b"vmax-rnnoise-opus-10ms-frame"),
                })
                .await
                .map_err(|e| e.to_string())?;
            emit_packet_log(
                &app,
                "AUDIO",
                "TX",
                format!("Test Opus+RNNoise packet #{seq}"),
            );
        }
        "input" => {
            tx.input_tx
                .send(build_input_packet(
                    seq,
                    FrontendInputPayload::MouseMoveRel { dx: 14, dy: -6 },
                ))
                .await
                .map_err(|e| e.to_string())?;
            emit_packet_log(
                &app,
                "INPUT",
                "TX",
                format!("Test MouseMoveRel(14, -6) seq #{seq}"),
            );
        }
        other => return Err(format!("unknown channel '{other}'")),
    }
    Ok(())
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
#[tauri::command]
pub async fn layout_native_video(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    layout: crate::native_d3d11::SurfaceLayout,
) -> Result<(), String> {
    let _session = state.session_lifecycle.lock().await;
    let Some(tx) = state.active_tx.lock().await.clone().filter(|tx| tx.role == SessionRole::Client) else {
        return Ok(());
    };
    let app = window.app_handle().clone();
    let main = window.clone();
    let (reply, result) = tokio::sync::oneshot::channel();
    window.run_on_main_thread(move || {
        let result: Result<bool, String> = (|| {
            let state = app.state::<AppState>();
            let mut slot = state.native_viewer.lock().unwrap_or_else(|e| e.into_inner());
            let mut created = false;
            if layout.visible && slot.is_none() && crate::graphics::native_d3d11_allowed() {
                #[cfg(target_os = "windows")]
                let parent = HWND(main.hwnd().map_err(|e| e.to_string())?.0);
                #[cfg(target_os = "linux")]
                let parent = main.default_vbox().map_err(|e| e.to_string())?;
                *slot = Some(native_client::Viewer::new(parent)?);
                created = true;
            }
            if let Some(viewer) = slot.as_ref() {
                if let Err(error) = viewer.layout(layout) {
                    slot.take();
                    return Err(error);
                }
            }
            Ok(created)
        })();
        let _ = reply.send(result);
    }).map_err(|e| e.to_string())?;
    if result.await.map_err(|e| e.to_string())?? {
        let _ = tx.control_tx.try_send(ControlMessage::RequestKeyframe {
            last_good_frame_id: None,
            reason: "Native viewer attached".into(),
        });
        // Only the native picture shows H.265 on Linux, so it is offered from now on.
        #[cfg(target_os = "linux")]
        send_viewer_codecs(&state, &tx);
    }
    Ok(())
}

#[cfg(target_os = "android")]
#[tauri::command]
pub fn layout_native_video(
    window: tauri::WebviewWindow,
    layout: crate::native_d3d11::SurfaceLayout,
) -> Result<(), String> {
    window.with_webview(move |webview| {
        webview.jni_handle().exec(move |env, activity, webview| {
            if let Err(error) = crate::android_jni::layout_surface(env, activity, webview, layout) {
                tracing::warn!(%error, "Android native video surface unavailable");
            }
        });
    }).map_err(|error| error.to_string())
}

/// Crash log directory: %TEMP%\Desklasso
fn crash_log_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("Desklasso")
}

fn crash_log_path() -> std::path::PathBuf {
    crash_log_dir().join("crash.log")
}

fn startup_log_path() -> std::path::PathBuf {
    crash_log_dir().join("startup.log")
}

/// Read the crash log file if it exists
#[tauri::command]
pub async fn get_crash_log() -> Result<Option<String>, String> {
    let path = crash_log_path();
    if path.exists() {
        let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        Ok(Some(content))
    } else {
        Ok(None)
    }
}

/// Read the startup log file if it exists
#[tauri::command]
pub async fn get_startup_log() -> Result<Option<String>, String> {
    let path = startup_log_path();
    if path.exists() {
        let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        Ok(Some(content))
    } else {
        Ok(None)
    }
}

/// Clear the crash log file
#[tauri::command]
pub async fn clear_crash_log() -> Result<(), String> {
    let path = crash_log_path();
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn a_guest_asks_before_changing_screens_and_the_hosts_own_account_does_not() {
    let mut host = HostRuntimeControls::default();
    assert!(!host.viewer_picked_display(0, None), "not even let in yet");
    host.viewer_allowed.store(true, Ordering::Release);
    host.publish_screens(Some(vec![
        crate::protocol::HostDisplay { id: "a".into(), width: 1920, height: 1080, main: true, x: 0, y: 0 },
        crate::protocol::HostDisplay { id: "b".into(), width: 1920, height: 1080, main: false, x: 1920, y: 0 },
    ]), None);
    let menu = |host: &HostRuntimeControls, slot| match host.screens_message(slot) {
        ControlMessage::HostDisplays { can_switch, can_ask, .. } => (can_switch, can_ask),
        _ => unreachable!(),
    };
    assert_eq!(menu(&host, 1), (false, true));
    assert!(host.viewer_picked_display(1, Some("a".into())), "the owner is asked");
    assert!(!host.viewer_picked_display(1, Some("b".into())), "only once");
    assert!(host.take_display_switch().is_none());
    let before = host.screens_key();
    host.answer_screens(1, true);
    assert_ne!(host.screens_key(), before, "the guest hears about it");
    assert_eq!(host.take_display_switch(), Some(Some("b".into())), "yes shows the last pick");
    assert_eq!(menu(&host, 1), (true, false));
    assert!(!host.viewer_picked_display(1, Some("a".into())));
    assert_eq!(host.take_display_switch(), Some(Some("a".into())));
    assert_eq!(menu(&host, 2), (false, true), "the others still ask");
    host.answer_screens(1, false);
    assert_eq!(menu(&host, 1), (false, false));
    assert!(!host.viewer_picked_display(1, Some("b".into())));
    assert!(host.take_display_switch().is_none());
    host.forget_screens(1);
    assert_eq!(menu(&host, 1), (false, true), "the next guest in the seat asks again");
    host.owner_viewer = true;
    assert_eq!(menu(&host, 0), (true, false));
    assert!(!host.viewer_picked_display(0, Some("gone".into())));
    assert!(host.take_display_switch().is_none(), "a screen the host does not have");
    assert!(!host.viewer_picked_display(0, Some("b".into())));
    assert_eq!(host.take_display_switch(), Some(Some("b".into())));
}

#[cfg(test)]
#[test]
fn one_guest_can_lose_input_without_the_others() {
    let host = HostRuntimeControls::default();
    host.viewer_allowed.store(true, Ordering::Release);
    host.slot_input_blocked[1].store(slot_block_mask(false, false, true), Ordering::Release);
    assert_eq!(host.slot_guest_input(Some(0)), GUEST_ALL);
    assert_eq!(host.slot_guest_input(Some(1)), GUEST_CONTROLLER);
    assert_eq!(host.slot_guest_input(None), GUEST_ALL);
    assert_eq!(host.slot_guest_input(Some(99)), 0);
    host.host_only_input.store(true, Ordering::Release);
    assert_eq!(host.slot_guest_input(Some(0)), 0);
}

#[cfg(test)]
#[test]
fn control_goes_to_one_guest_at_a_time() {
    let host = HostRuntimeControls::default();
    host.viewer_allowed.store(true, Ordering::Release);
    assert_eq!(host.first_blocked(0, None), 0);
    let invited = crate::net::host::Limits { keyboard: true, mouse: false, controller: false };
    assert_eq!(host.first_blocked(0, Some(invited)), GUEST_MOUSE | GUEST_CONTROLLER);
    // Allowing one guest while only the host had control must not let the others back in.
    host.host_only_input.store(true, Ordering::Release);
    host.set_control(1, true);
    assert_eq!([0, 1, 2, 3].map(|slot| host.slot_guest_input(Some(slot))), [0, GUEST_ALL, 0, 0]);
    assert_eq!(host.first_blocked(3, None), GUEST_ALL, "nor may someone who comes later");
    host.set_control(2, true);
    assert_eq!([0, 1, 2, 3].map(|slot| host.slot_guest_input(Some(slot))), [0, GUEST_ALL, GUEST_ALL, 0]);
    host.set_control(1, false);
    assert_eq!(host.slot_guest_input(Some(1)), 0);
    host.set_control(99, true);
    let host = HostRuntimeControls { never_allowed: GUEST_KEYBOARD | GUEST_MOUSE, owner_viewer: true, ..host };
    host.set_control(0, true);
    assert_eq!(host.slot_guest_input(Some(0)), GUEST_CONTROLLER, "controllers only stays that way");
    assert_eq!(host.first_blocked(0, None), GUEST_KEYBOARD | GUEST_MOUSE, "the host's own device");
}

#[cfg(test)]
#[test]
fn unapproved_viewer_gets_no_input() {
    let host = HostRuntimeControls::default();
    assert_eq!(host.slot_guest_input(None), 0);
    host.viewer_allowed.store(true, Ordering::Release);
    assert_eq!(host.slot_guest_input(None), GUEST_ALL);
}

/// Earliest time for the picture after the one encoded at `started`. The 0.2% slack
/// keeps a 60.02 Hz desktop from slowly beating against a 60 FPS limit.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn next_frame_due(due: Instant, started: Instant, interval: Duration) -> Instant {
    due.max(started) + interval.mul_f64(0.998)
}

/// The name this viewer chose to show hosts (its Desklasso friend name), if any.
static VIEWER_LABEL: StdMutex<Option<String>> = StdMutex::new(None);

/// Sets the name hosts see in their guest list; None goes back to the computer name.
#[tauri::command]
pub fn set_viewer_label(label: Option<String>) {
    let label = label.and_then(|name| crate::protocol::guest_name(name.trim()));
    if let Ok(mut current) = VIEWER_LABEL.lock() {
        *current = label;
    }
}

/// How this viewer appears in the host's guest list.
fn viewer_name() -> Option<String> {
    if let Some(label) = VIEWER_LABEL.lock().ok().and_then(|label| label.clone()) {
        return Some(label);
    }
    #[cfg(target_os = "android")]
    return Some("Android".into());
    #[cfg(not(target_os = "android"))]
    crate::signaling::computer_display_name()
        .filter(|name| !name.eq_ignore_ascii_case("localhost"))
        .and_then(|name| crate::protocol::guest_name(&name))
}

/// When this PC's own keyboard or mouse was last used.
/// shortcut: Windows only; on Linux guests still take turns, but the host does not come first.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn last_host_input() -> Option<Instant> {
    #[cfg(target_os = "windows")]
    return crate::input::host_activity::last();
    #[cfg(target_os = "linux")]
    None
}

#[cfg(test)]
mod pacing_tests {
    use super::*;

    #[test]
    fn a_fast_desktop_is_encoded_at_the_stream_rate() {
        let interval = Duration::from_secs_f64(1.0 / 60.0);
        for hz in [60.0, 75.0, 144.0, 240.0] {
            let start = Instant::now();
            let present = Duration::from_secs_f64(1.0 / hz);
            let (mut due, mut now, mut encoded) = (start, start, 0);
            while now < start + Duration::from_secs(10) {
                encoded += 1;
                due = next_frame_due(due, now, interval);
                let earliest = (due - interval / 8).max(now + Duration::from_micros(1));
                // A picture presented since the last encode waits in the mailbox until `earliest`.
                let next = ((now - start).as_secs_f64() / present.as_secs_f64() + 1e-6).floor() + 1.0;
                now = earliest.max(start + present.mul_f64(next));
            }
            assert!((590..=603).contains(&encoded), "{hz} Hz desktop: {encoded} frames in 10 s");
        }
    }
}
