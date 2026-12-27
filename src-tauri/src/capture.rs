use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Global lock-free Parsec-style telemetry accumulators (microseconds & sliding 1-sec bitrate)
static SMOOTH_ENCODE_US: AtomicU32 = AtomicU32::new(0);
static SMOOTH_DECODE_US: AtomicU32 = AtomicU32::new(0);
static SMOOTH_NETWORK_US: AtomicU32 = AtomicU32::new(0);
static CONSTANT_FPS_ENABLED: AtomicBool = AtomicBool::new(false);

/// Updates smoothed host encode latency (`Encode 2.45ms`) using a 15% EMA filter.
pub fn record_encode_latency_us(encode_us: u32) -> f32 {
    let prev = SMOOTH_ENCODE_US.load(Ordering::Relaxed);
    let next = if prev == 0 {
        encode_us
    } else {
        ((prev as u64 * 85 + encode_us as u64 * 15) / 100) as u32
    };
    SMOOTH_ENCODE_US.store(next, Ordering::Relaxed);
    next as f32 / 1000.0
}

/// Updates smoothed client hardware decode latency (`Decode 5.50ms`) using a 15% EMA filter.
pub fn record_decode_latency_us(decode_us: u32) -> f32 {
    let prev = SMOOTH_DECODE_US.load(Ordering::Relaxed);
    let next = if prev == 0 {
        decode_us
    } else {
        ((prev as u64 * 85 + decode_us as u64 * 15) / 100) as u32
    };
    SMOOTH_DECODE_US.store(next, Ordering::Relaxed);
    next as f32 / 1000.0
}

/// Updates smoothed one-way network latency (`Network = RTT / 2`) from QUIC ping/pong RTT in microseconds.
pub fn record_network_rtt_us(rtt_us: u32) -> f32 {
    let one_way_us = rtt_us / 2;
    let prev = SMOOTH_NETWORK_US.load(Ordering::Relaxed);
    let next = if prev == 0 {
        one_way_us
    } else {
        ((prev as u64 * 85 + one_way_us as u64 * 15) / 100) as u32
    };
    SMOOTH_NETWORK_US.store(next, Ordering::Relaxed);
    next as f32 / 1000.0
}

pub fn reset_client_decode_latency() {
    SMOOTH_DECODE_US.store(0, Ordering::Relaxed);
}

pub fn latest_encode_latency_ms() -> f32 {
    SMOOTH_ENCODE_US.load(Ordering::Relaxed) as f32 / 1000.0
}

pub fn latest_decode_latency_ms() -> f32 {
    SMOOTH_DECODE_US.load(Ordering::Relaxed) as f32 / 1000.0
}

pub fn latest_network_latency_ms() -> f32 {
    SMOOTH_NETWORK_US.load(Ordering::Relaxed) as f32 / 1000.0
}

/// When set, the encoded frame is always the host's configured size. Bitrate
/// pressure is absorbed by rate control and QP instead of by downscaling.
static LOCK_RESOLUTION: AtomicBool = AtomicBool::new(true);

pub fn set_lock_resolution(enabled: bool) {
    LOCK_RESOLUTION.store(enabled, Ordering::Relaxed);
}

pub fn is_lock_resolution() -> bool {
    LOCK_RESOLUTION.load(Ordering::Relaxed)
}

pub fn set_constant_fps(enabled: bool) {
    CONSTANT_FPS_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn is_constant_fps() -> bool {
    CONSTANT_FPS_ENABLED.load(Ordering::Relaxed)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareTelemetryPayload {
    /// Pictures the host left out each second because the network was full.
    pub skipped_fps: u32,
    pub nvenc_load_pct: f32,
    pub vram_used_gb: f32,
    pub vram_total_gb: f32,
    pub cpu_load_pct: f32,
    pub encode_latency_ms: f32,
    pub decode_latency_ms: f32,
    pub fps: u32,
    pub pipeline_label: String,
}

impl Default for HardwareTelemetryPayload {
    fn default() -> Self {
        Self {
            skipped_fps: 0,
            nvenc_load_pct: 0.0,
            vram_used_gb: 0.0,
            vram_total_gb: 0.0,
            cpu_load_pct: 0.0,
            encode_latency_ms: latest_encode_latency_ms(),
            decode_latency_ms: latest_decode_latency_ms(),
            fps: 0,
            pipeline_label: "Standby".to_string(),
        }
    }
}

/// Sub-millisecond frame pacer for uncapped 60 / 120 / 144 FPS streaming.
/// Avoids Windows' default 15.6 ms sleep granularity by yielding only for the final ~1.5 ms.
pub struct HighResFramePacer {
    next_tick: Instant,
}

impl Default for HighResFramePacer {
    fn default() -> Self {
        Self {
            next_tick: Instant::now(),
        }
    }
}

impl HighResFramePacer {
    pub fn wait_next_frame(&mut self, target_fps: u16) {
        let interval = Duration::from_secs_f64(1.0 / f64::from(target_fps.max(1)));
        self.next_tick += interval;
        let now = Instant::now();
        if self.next_tick <= now {
            if now.duration_since(self.next_tick) > interval * 2 {
                self.next_tick = now;
            }
            return;
        }
        let remaining = self.next_tick.duration_since(now);
        if remaining > Duration::from_millis(2) {
            std::thread::sleep(remaining - Duration::from_millis(2));
        }
        while Instant::now() < self.next_tick {
            std::hint::spin_loop();
        }
    }
}

pub fn parse_resolution_ceiling(label: &str) -> (u32, u32) {
    match label.trim().to_ascii_lowercase().as_str() {
        // "native" is not a size: it means "whatever the captured display is".
        // `fit_resolution` never upscales, so a ceiling far above any panel
        // leaves the host's own resolution untouched.
        "native" | "max" => (7680, 4320),
        "720p" => (1280, 720),
        "1080p" => (1920, 1080),
        "1440p" => (2560, 1440),
        "4k" | "2160p" => (3840, 2160),
        _ => (1920, 1080),
    }
}

/// Scales `(native_w, native_h)` to a resolution class such as 1080p while preserving aspect
/// ratio, never upscaling beyond native resolution, and aligning dimensions to even pixels (`>= 64`).
///
/// The class bounds the long side, and the short side up to 4:3 of it, so a 16:10 or 3:2
/// laptop panel keeps its full width: a 1920x1200 screen at "1080p" stays 1920x1200 instead
/// of 1728x1080, which the viewer then stretched back to its own 1920 pixels and blurred.
pub fn fit_resolution(native_w: u32, native_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let nw = native_w.max(64);
    let nh = native_h.max(64);
    let long = max_w.max(max_h).max(64);
    let short = (u64::from(max_w.min(max_h).max(64)) * 4 / 3).min(u64::from(long)) as u32;
    let (mw, mh) = if nw >= nh { (long, short) } else { (short, long) };

    if nw <= mw && nh <= mh {
        return ((nw & !1).max(64), (nh & !1).max(64));
    }

    let scale_w = mw as f64 / nw as f64;
    let scale_h = mh as f64 / nh as f64;
    let scale = scale_w.min(scale_h).min(1.0);

    let out_w = ((nw as f64 * scale).floor() as u32 & !1).max(64);
    let out_h = ((nh as f64 * scale).floor() as u32 & !1).max(64);
    (out_w, out_h)
}

#[derive(Debug, Clone, Copy)]
pub struct CpuTimeSample {
    idle: u64,
    kernel: u64,
    user: u64,
}

/// Computes OS-wide CPU utilization percentage across cores since `prev`.
pub fn sample_cpu_load_pct(prev: &mut Option<CpuTimeSample>) -> f32 {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::GetSystemTimes;

        fn ft_to_u64(ft: FILETIME) -> u64 {
            ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
        }

        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok =
            unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_ok();
        if !ok {
            return 0.0;
        }
        let cur = CpuTimeSample {
            idle: ft_to_u64(idle),
            kernel: ft_to_u64(kernel),
            user: ft_to_u64(user),
        };
        let load = if let Some(p) = *prev {
            let d_idle = cur.idle.saturating_sub(p.idle);
            let d_kernel = cur.kernel.saturating_sub(p.kernel);
            let d_user = cur.user.saturating_sub(p.user);
            let total = d_kernel.saturating_add(d_user);
            if total > 0 {
                let busy = total.saturating_sub(d_idle);
                ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
            } else {
                0.0
            }
        } else {
            0.0
        };
        *prev = Some(cur);
        load
    }
    // Android hides /proc/stat from apps, so it reads 0% there.
    #[cfg(not(target_os = "windows"))]
    {
        let Some(cur) = std::fs::read_to_string("/proc/stat").ok().and_then(|stat| parse_proc_stat(&stat)) else {
            return 0.0;
        };
        prev.replace(cur).map_or(0.0, |old| {
            let idle = cur.idle.saturating_sub(old.idle);
            let busy = (cur.kernel + cur.user).saturating_sub(old.kernel + old.user);
            (busy as f64 / (busy + idle).max(1) as f64 * 100.0) as f32
        })
    }
}

/// The first line of `/proc/stat`: user, nice, system, idle, iowait, irq, softirq and steal
/// ticks. Unlike Windows, `kernel` does not include `idle`.
#[cfg(any(not(target_os = "windows"), test))]
fn parse_proc_stat(stat: &str) -> Option<CpuTimeSample> {
    let ticks: Vec<u64> = stat.lines().next()?.strip_prefix("cpu ")?.split_whitespace().map_while(|n| n.parse().ok()).collect();
    let &[user, nice, system, idle, ref rest @ ..] = ticks.as_slice() else { return None };
    Some(CpuTimeSample {
        idle: idle + rest.first().unwrap_or(&0),
        kernel: system + rest.iter().skip(1).take(3).sum::<u64>(),
        user: user + nice,
    })
}

#[cfg(test)]
#[test]
fn proc_stat_splits_busy_from_idle() {
    let sample = parse_proc_stat("cpu  100 5 50 800 20 3 2 1 9 0\ncpu0 1 1 1 1\n").unwrap();
    assert_eq!((sample.idle, sample.kernel, sample.user), (820, 56, 105));
    assert!(parse_proc_stat("").is_none() && parse_proc_stat("cpu  1 2").is_none());
}

#[cfg(target_os = "windows")]
pub(crate) struct WindowsTimerPeriod(bool);

#[cfg(target_os = "windows")]
impl WindowsTimerPeriod {
    pub(crate) fn new() -> Self {
        Self(unsafe { windows::Win32::Media::timeBeginPeriod(1) } == 0)
    }
}

#[cfg(target_os = "windows")]
impl Drop for WindowsTimerPeriod {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::Media::timeEndPeriod(1) };
        }
    }
}

#[cfg(target_os = "windows")]
pub mod win {
    mod worker { include!("capture/worker.rs"); }

    /// Capture polls every 2 ms, so sharpening frames are spaced past one 30 FPS frame
    /// or the encoder would never see them.
    fn refinement_due(left: u8, since_picture: Duration) -> bool {
        left > 0 && since_picture >= Duration::from_millis(35)
    }

    #[cfg(test)]
    #[test]
    fn sharpening_frames_wait_for_the_next_frame_slot() {
        assert!(!refinement_due(2, Duration::from_millis(2)));
        assert!(refinement_due(2, Duration::from_millis(35)));
        assert!(!refinement_due(0, Duration::from_secs(1)));
    }
    pub use worker::CaptureWorker;
    mod display_mode { include!("capture/display_mode.rs"); }
    mod hdr { include!("capture/hdr.rs"); }
    mod pointer { include!("capture/pointer.rs"); }
    mod gdi { include!("capture/gdi.rs"); }
    mod combined { include!("capture/combined.rs"); }
    use crate::commands::ALL_SCREENS;
    pub(crate) use display_mode::DisplayMode;
    use super::{fit_resolution, is_constant_fps};

    /// One small picture of a part of the desktop as RGBA, with its width and height. It is taken
    /// beside the stream's own capture and leaves nothing behind.
    pub(crate) fn small_picture(bounds: RECT, max_width: u32, max_height: u32) -> Result<(u32, u32, Vec<u8>), String> {
        let (width, height) = ((bounds.right - bounds.left).max(64) as u32, (bounds.bottom - bounds.top).max(64) as u32);
        let (width, height) = fit_resolution(width, height, max_width, max_height);
        let mut grab = gdi::ScreenGrab::new(bounds, width, height)?;
        grab.grab(false)?;
        let mut pixels = grab.take();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        Ok((width, height, pixels))
    }
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
        D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
        D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
        D3D11_VIDEO_PROCESSOR_FILTER, D3D11_VIDEO_PROCESSOR_FILTER_RANGE,
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
        D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11CreateDevice,
        ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D, ID3D11VideoContext,
        ID3D11VideoContext1, ID3D11VideoDevice, ID3D11VideoProcessor,
        ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
        ID3D11VideoProcessorOutputView,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_MODE_ROTATION,
        DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_ROTATE90,
        DXGI_MODE_ROTATION_ROTATE270, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_INVALID_CALL,
        DXGI_ERROR_NOT_CURRENTLY_AVAILABLE, DXGI_ERROR_SESSION_DISCONNECTED, DXGI_ERROR_UNSUPPORTED,
        DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_POINTER_SHAPE_INFO,
        DXGI_OUTPUT_DESC, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput1,
        IDXGIOutputDuplication, IDXGIResource,
    };
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    use windows_core::{BOOL, Interface};

    pub const NVIDIA_VENDOR_ID: u32 = 0x10DE;

    pub(crate) struct VideoScaler {
        video_device: ID3D11VideoDevice,
        video_context: ID3D11VideoContext,
        enumerator: ID3D11VideoProcessorEnumerator,
        processor: ID3D11VideoProcessor,
        output_view: ID3D11VideoProcessorOutputView,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
    }

    impl VideoScaler {
        pub(crate) fn new(
            device: &ID3D11Device,
            context: &ID3D11DeviceContext,
            work_tex: &ID3D11Texture2D,
            src_w: u32,
            src_h: u32,
            dst_w: u32,
            dst_h: u32,
        ) -> Result<Self, String> {
            let video_device: ID3D11VideoDevice = device
                .cast()
                .map_err(|e| format!("ID3D11VideoDevice unavailable: {e}"))?;
            let video_context: ID3D11VideoContext = context
                .cast()
                .map_err(|e| format!("ID3D11VideoContext unavailable: {e}"))?;

            let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL {
                    Numerator: 144,
                    Denominator: 1,
                },
                InputWidth: src_w,
                InputHeight: src_h,
                OutputFrameRate: DXGI_RATIONAL {
                    Numerator: 144,
                    Denominator: 1,
                },
                OutputWidth: dst_w,
                OutputHeight: dst_h,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };

            let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc) }
                .map_err(|e| format!("CreateVideoProcessorEnumerator failed: {e}"))?;
            let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0) }
                .map_err(|e| format!("CreateVideoProcessor failed: {e}"))?;

            let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: Default::default(),
                },
            };
            let mut output_view: Option<ID3D11VideoProcessorOutputView> = None;
            let work_res: ID3D11Resource = work_tex
                .cast()
                .map_err(|e| format!("work_tex cast failed: {e}"))?;
            unsafe {
                video_device.CreateVideoProcessorOutputView(
                    &work_res,
                    &enumerator,
                    &out_view_desc,
                    Some(&mut output_view),
                )
            }
            .map_err(|e| format!("CreateVideoProcessorOutputView failed: {e}"))?;

            let output_view =
                output_view.ok_or_else(|| "null VideoProcessorOutputView".to_string())?;

            unsafe {
                let src_rect = RECT {
                    left: 0,
                    top: 0,
                    right: src_w as i32,
                    bottom: src_h as i32,
                };
                let dst_rect = RECT {
                    left: 0,
                    top: 0,
                    right: dst_w as i32,
                    bottom: dst_h as i32,
                };
                video_context.VideoProcessorSetStreamSourceRect(
                    &processor,
                    0,
                    true,
                    Some(&src_rect),
                );
                video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&dst_rect));
                video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);

                let mut texture_desc = D3D11_TEXTURE2D_DESC::default();
                work_tex.GetDesc(&mut texture_desc);
                if let Ok(context1) = video_context.cast::<ID3D11VideoContext1>() {
                    context1.VideoProcessorSetStreamColorSpace1(
                        &processor,
                        0,
                        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                    );
                    if matches!(texture_desc.Format, DXGI_FORMAT_NV12 | DXGI_FORMAT_P010) {
                        // Use Full-Range BT.709 YCbCr (0-1023) instead of Studio Limited (64-940)
                        context1.VideoProcessorSetOutputColorSpace1(
                            &processor,
                            DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
                        );
                    } else {
                        context1.VideoProcessorSetOutputColorSpace1(
                            &processor,
                            DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                        );
                    }
                } else if matches!(texture_desc.Format, DXGI_FORMAT_NV12 | DXGI_FORMAT_P010) {
                    return Err("Full-range YUV conversion requires ID3D11VideoContext1".into());
                }
            }

            let mut scaler = Self {
                video_device,
                video_context,
                enumerator,
                processor,
                output_view,
                src_w,
                src_h,
                dst_w,
                dst_h,
            };
            if dst_w != src_w || dst_h != src_h {
                scaler.set_sharpness(35);
            }
            Ok(scaler)
        }

        pub(crate) fn set_sharpness(&mut self, level: u8) {
            // D3D11_VIDEO_PROCESSOR_FILTER_EDGE_ENHANCEMENT. This used to pass
            // filter index 2, which is HUE: the scaler shifted colours instead
            // of sharpening, and the intended edge enhancement never ran.
            let filter = D3D11_VIDEO_PROCESSOR_FILTER(5);
            if level == 0 {
                let _ = unsafe {
                    self.video_context.VideoProcessorSetStreamFilter(
                        &self.processor,
                        0,
                        filter,
                        false,
                        0,
                    )
                };
                return;
            }
            let Ok(range): Result<D3D11_VIDEO_PROCESSOR_FILTER_RANGE, _> =
                (unsafe { self.enumerator.GetVideoProcessorFilterRange(filter) })
            else {
                return;
            };
            let span = range.Maximum - range.Default;
            let target = range.Default + span * i32::from(level.min(100)) / 100;
            let _ = unsafe {
                self.video_context.VideoProcessorSetStreamFilter(
                    &self.processor,
                    0,
                    filter,
                    true,
                    target.clamp(range.Minimum, range.Maximum),
                )
            };
        }

        /// Takes only `from` of the source to `to` of the target, turned clockwise in quarters.
        /// The rest of the target stays as it is.
        pub(crate) fn place(&self, from: RECT, to: RECT, turn: u8) {
            use windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_ROTATION;
            unsafe {
                self.video_context.VideoProcessorSetStreamSourceRect(&self.processor, 0, true, Some(&from));
                self.video_context.VideoProcessorSetStreamDestRect(&self.processor, 0, true, Some(&to));
                self.video_context.VideoProcessorSetOutputTargetRect(&self.processor, true, Some(&to));
                self.video_context.VideoProcessorSetStreamRotation(&self.processor, 0, turn % 4 != 0, D3D11_VIDEO_PROCESSOR_ROTATION(i32::from(turn % 4)));
            }
        }

        pub(crate) fn scale(&self, src_tex: &ID3D11Texture2D) -> Result<(), String> {
            self.scale_slice(src_tex, 0)
        }

        pub(crate) fn set_yuv_input(&self, full_range: bool) -> Result<(), String> {
            use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;
            let context = self.video_context.cast::<ID3D11VideoContext1>()
                .map_err(|error| error.to_string())?;
            unsafe {
                context.VideoProcessorSetStreamColorSpace1(
                    &self.processor, 0,
                    if full_range { DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709 }
                    else { DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709 },
                );
            }
            Ok(())
        }

        pub(crate) fn scale_slice(&self, src_tex: &ID3D11Texture2D, slice: u32) -> Result<(), String> {
            let src_res: ID3D11Resource = src_tex
                .cast()
                .map_err(|e| format!("src_tex cast failed: {e}"))?;
            let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: windows::Win32::Graphics::Direct3D11::D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: slice,
                    },
                },
            };
            let mut in_view: Option<ID3D11VideoProcessorInputView> = None;
            unsafe {
                self.video_device.CreateVideoProcessorInputView(
                    &src_res,
                    &self.enumerator,
                    &in_view_desc,
                    Some(&mut in_view),
                )
            }
            .map_err(|e| format!("CreateVideoProcessorInputView failed: {e}"))?;

            let Some(in_view) = in_view else {
                return Err("null VideoProcessorInputView".to_string());
            };

            let streams = [D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: BOOL(1),
                pInputSurface: core::mem::ManuallyDrop::new(Some(in_view)),
                ..Default::default()
            }];
            let res = unsafe {
                self.video_context.VideoProcessorBlt(
                    &self.processor,
                    &self.output_view,
                    0,
                    &streams,
                )
            };
            let [stream] = streams;
            let _ = core::mem::ManuallyDrop::into_inner(stream.pInputSurface);
            let _ = (self.src_w, self.src_h, self.dst_w, self.dst_h);
            res.map_err(|e| format!("VideoProcessorBlt failed: {e}"))
        }
    }

    struct FrameReleaseGuard(IDXGIOutputDuplication);

    impl Drop for FrameReleaseGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = self.0.ReleaseFrame();
            }
        }
    }

    pub struct DxgiCapturer {
        pub device: ID3D11Device,
        pub context: ID3D11DeviceContext,
        acquired_frame: Option<FrameReleaseGuard>,
        capture_discontinuity: bool,
        duplication: Option<IDXGIOutputDuplication>,
        output1: Option<IDXGIOutput1>,
        rotation: DXGI_MODE_ROTATION,
        work_tex: ID3D11Texture2D,
        staging_tex: Option<ID3D11Texture2D>,
        scaler: Option<VideoScaler>,
        pub native_width: u32,
        pub native_height: u32,
        pub desktop_bounds: windows::Win32::Foundation::RECT,
        pub encode_width: u32,
        pub encode_height: u32,
        pub adapter_vendor_id: u32,
        pub adapter_luid: i64,
        pub vram_total_gb: f32,
        pub adapter_name: String,
        has_valid_frame: bool,
        surface_size: (u32, u32),
        /// The desktop has stopped changing since the last captured frame.
        static_screen: bool,
        /// Remaining repeated frames before switching to an idle cadence.
        refinement_frames_left: u8,
        /// When the last new or sharpening frame was emitted.
        last_picture: Instant,
        /// Mouse pointer bitmap, captured separately by Desktop Duplication.
        pointer_shape: Option<std::sync::Arc<crate::cursor::PointerShape>>,
        /// Pointer position in desktop (native) pixels.
        pointer_position: (i32, i32),
        pointer_visible: bool,
        /// Whether the pointer is drawn into the streamed frame. Off means the
        /// client draws its own pointer from local input, which is lower
        /// latency but cannot follow host-side state.
        pointer_overlay: bool,
        /// CPU-readable copy of the pointer area, grown to the largest pointer seen.
        pointer_staging: Option<(ID3D11Texture2D, u32, u32)>,
        /// Made on the first draw. An error stays: every pointer is then drawn the slow way.
        pointer_pass: Option<Result<pointer::PointerPass, String>>,
        /// The display's GDI name, to read its HDR state.
        gdi_name: [u16; 32],
        /// Desktop Duplication hands back the desktop in its own format
        /// (HDR and 10-bit included) rather than a clipped 8-bit copy.
        full_depth: bool,
        /// How the last frame's pixels were read, for the log and diagnostics.
        picture: hdr::Picture,
        display: hdr::DisplayState,
        display_checked: Option<Instant>,
        /// Turns HDR and 10-bit frames into 8-bit sRGB for the encoders.
        to_sdr: Option<hdr::ToSdr>,
        /// GDI capture, when the graphics driver refuses Desktop Duplication.
        gdi: Option<gdi::ScreenGrab>,
        /// The screen is read through GDI: slower, paced by the capture thread.
        pub compatibility: bool,
        /// Every screen of a combined picture; empty when showing one.
        parts: Vec<combined::Part>,
        /// Their places on the desktop.
        screens: Vec<RECT>,
    }

    unsafe impl Send for DxgiCapturer {}

    fn luid_to_i64(low: u32, high: i32) -> i64 {
        ((high as i64) << 32) | (low as u64 as i64)
    }

    /// DirectX 10 cards (Intel HD 2000/3000 and older laptop chips) duplicate the desktop too.
    /// What they lack, GPU colour conversion and compute, falls back to the video processor or
    /// the CPU, and their encoder is the software one.
    const FEATURE_LEVELS: [D3D_FEATURE_LEVEL; 4] =
        [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];

    #[cfg(test)]
    thread_local! {
        /// Shares the screen through GDI as if the driver had refused Desktop Duplication.
        pub(crate) static TEST_GDI_CAPTURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Windows lets a program capture a screen once at a time; tests that do take turns.
    #[cfg(test)]
    pub(crate) fn test_screen() -> std::sync::MutexGuard<'static, ()> {
        static SCREEN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        SCREEN.lock().unwrap_or_else(|failed| failed.into_inner())
    }

    #[cfg(test)]
    thread_local! {
        /// Lets a test act as an older graphics card.
        pub(crate) static TEST_FEATURE_LEVELS: std::cell::Cell<Option<&'static [D3D_FEATURE_LEVEL]>> =
            const { std::cell::Cell::new(None) };
    }

    fn feature_levels() -> &'static [D3D_FEATURE_LEVEL] {
        #[cfg(test)]
        if let Some(levels) = TEST_FEATURE_LEVELS.with(std::cell::Cell::get) {
            return levels;
        }
        &FEATURE_LEVELS
    }

    fn create_d3d11_for_adapter(
        adapter: &IDXGIAdapter1,
    ) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
        let levels = feature_levels();
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut level = D3D_FEATURE_LEVEL::default();

        // AMD's and Intel's encoders share this device and may need its video half.
        let mut create = |flags| unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                Default::default(),
                flags,
                Some(levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut level),
                Some(&mut context),
            )
        };
        create(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
            .or_else(|_| create(D3D11_CREATE_DEVICE_BGRA_SUPPORT))
            .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;

        let device = device.ok_or_else(|| "D3D11CreateDevice returned null device".to_string())?;
        crate::graphics::apply_d3d11_latency_policy(&device);
        let context =
            context.ok_or_else(|| "D3D11CreateDevice returned null context".to_string())?;

        if let Ok(dxgi_dev) = device.cast::<IDXGIDevice>() {
            unsafe {
                let _ = dxgi_dev.SetGPUThreadPriority(7);
            }
        }

        Ok((device, context))
    }

    /// Windows' software renderer: a device on any PC, even with no working graphics driver.
    fn create_warp_device() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(|e| format!("No software Direct3D device: {e}"))?;
        Ok((
            device.ok_or("D3D11CreateDevice returned no device")?,
            context.ok_or("D3D11CreateDevice returned no context")?,
        ))
    }

    /// Desktop Duplication refusals that a slower GDI capture gets around. The
    /// others (a lock screen, too many capturing apps, a remote session) are
    /// passing or need the person to act.
    fn gdi_can_capture(code: windows_core::HRESULT) -> bool {
        use windows::Win32::Foundation::{E_ACCESSDENIED, E_INVALIDARG};
        code != E_ACCESSDENIED
            && code != E_INVALIDARG
            && code != DXGI_ERROR_NOT_CURRENTLY_AVAILABLE
            && code != DXGI_ERROR_SESSION_DISCONNECTED
    }

    #[cfg(test)]
    pub fn keep_busy_for_test(context: &ID3D11DeviceContext, a: &ID3D11Texture2D, b: &ID3D11Texture2D, small: &ID3D11Texture2D) {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let area = D3D11_BOX { left: 0, top: 0, front: 0, right: 16, bottom: 16, back: 1 };
        unsafe {
            for _ in 0..10 {
                context.CopyResource(b, a);
                context.CopyResource(a, b);
            }
            context.CopySubresourceRegion(small, 0, 0, 0, 0, a, 0, Some(&area));
            context.Map(small, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            context.Unmap(small, 0);
        }
    }

    pub fn create_bgra_texture(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        staging: bool,
    ) -> Result<ID3D11Texture2D, String> {
        create_capture_texture(device, width, height, staging, DXGI_FORMAT_B8G8R8A8_UNORM)
    }

    pub(crate) fn create_capture_texture(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        staging: bool,
        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    ) -> Result<ID3D11Texture2D, String> {
        let bind_flags = if staging {
            0
        } else {
            (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32
        };
        create_texture(device, width, height, format, staging, bind_flags)
    }

    pub(crate) fn create_texture(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
        staging: bool,
        bind_flags: u32,
    ) -> Result<ID3D11Texture2D, String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if staging {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: bind_flags,
            CPUAccessFlags: if staging {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }
            .map_err(|e| format!("CreateTexture2D failed: {e}"))?;
        tex.ok_or_else(|| "CreateTexture2D returned null texture".to_string())
    }

    pub fn open_nvidia_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext, f32), String> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
            .map_err(|e| format!("CreateDXGIFactory1 failed: {e}"))?;
        let mut idx = 0u32;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
            idx += 1;
            let desc =
                unsafe { adapter.GetDesc1() }.map_err(|e| format!("GetDesc1 failed: {e}"))?;
            if desc.VendorId == NVIDIA_VENDOR_ID {
                let (dev, ctx) = create_d3d11_for_adapter(&adapter)?;
                let vram_gb =
                    (desc.DedicatedVideoMemory as f64 / (1024.0 * 1024.0 * 1024.0)) as f32;
                return Ok((dev, ctx, vram_gb));
            }
        }
        Err("no NVIDIA DXGI adapter found".to_string())
    }

    /// A graphics card the host can encode with.
    #[derive(Clone, serde::Serialize)]
    pub struct Gpu {
        pub name: String,
        pub vendor_id: u32,
        #[serde(skip)]
        pub luid: i64,
    }

    pub fn list_gpus() -> Vec<Gpu> {
        const MICROSOFT_SOFTWARE_ADAPTER: u32 = 0x1414;
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
            return Vec::new();
        };
        let mut gpus: Vec<Gpu> = Vec::new();
        for index in 0.. {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else { break };
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else { continue };
            let luid = luid_to_i64(desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart);
            if desc.VendorId != MICROSOFT_SOFTWARE_ADAPTER && gpus.iter().all(|gpu| gpu.luid != luid) {
                let name = String::from_utf16_lossy(&desc.Description);
                gpus.push(Gpu {
                    name: name.trim_end_matches('\0').trim().to_string(),
                    vendor_id: desc.VendorId,
                    luid,
                });
            }
        }
        gpus
    }

    #[derive(serde::Serialize)]
    pub struct CaptureDisplay {
        pub(crate) id: String,
        width: i32,
        height: i32,
        x: i32,
        y: i32,
    }

    impl CaptureDisplay {
        fn area(&self) -> RECT {
            RECT { left: self.x, top: self.y, right: self.x + self.width, bottom: self.y + self.height }
        }

        /// As a viewer's screen menu shows it. Windows puts the main screen at (0, 0).
        pub(crate) fn host_display(&self) -> crate::protocol::HostDisplay {
            crate::protocol::HostDisplay {
                id: self.id.clone(),
                width: self.width.max(0) as u32,
                height: self.height.max(0) as u32,
                main: self.x == 0 && self.y == 0,
                x: self.x,
                y: self.y,
            }
        }
    }

    fn display_id(desc: &DXGI_OUTPUT_DESC) -> String {
        let end = desc
            .DeviceName
            .iter()
            .position(|&ch| ch == 0)
            .unwrap_or(desc.DeviceName.len());
        String::from_utf16_lossy(&desc.DeviceName[..end])
    }

    pub fn list_displays() -> Result<Vec<CaptureDisplay>, String> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(|e| e.to_string())?;
        let mut displays = Vec::new();
        for adapter_index in 0.. {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(adapter_index) }) else {
                break;
            };
            for output_index in 0.. {
                let Ok(output) = (unsafe { adapter.EnumOutputs(output_index) }) else {
                    break;
                };
                let Ok(desc) = (unsafe { output.GetDesc() }) else {
                    continue;
                };
                if desc.AttachedToDesktop.as_bool() {
                    let rect = desc.DesktopCoordinates;
                    displays.push(CaptureDisplay {
                        id: display_id(&desc),
                        width: rect.right - rect.left,
                        height: rect.bottom - rect.top,
                        x: rect.left,
                        y: rect.top,
                    });
                }
            }
        }
        displays.sort_by_key(|display| (display.x != 0 || display.y != 0, display.x, display.y));
        Ok(displays)
    }

    /// What the person at the host can do about a refused screen capture.
    fn duplication_help(code: windows_core::HRESULT) -> &'static str {
        use windows::Win32::Foundation::{E_ACCESSDENIED, E_INVALIDARG};
        match code {
            DXGI_ERROR_UNSUPPORTED => "Windows would not let Desklasso capture this screen. On a laptop with two GPUs, open Windows Settings > System > Display > Graphics, add Desklasso, choose Power saving (or High performance if that is already set), then restart Desklasso. On an older graphics card, update its driver.",
            DXGI_ERROR_NOT_CURRENTLY_AVAILABLE => "Too many programs are capturing the screen. Close other recording or remote desktop programs and try again.",
            DXGI_ERROR_SESSION_DISCONNECTED => "This Windows session is not on the PC's own screen. Close Remote Desktop and sign in at the PC.",
            E_ACCESSDENIED => "The lock screen or a Windows permission prompt is open. Close it and try again.",
            E_INVALIDARG => "Desklasso is already capturing this screen. Restart Desklasso and try again.",
            _ => "Restart Desklasso, then update the graphics driver if it still fails.",
        }
    }

    #[cfg(test)]
    #[test]
    fn a_wrong_gpu_error_points_at_the_graphics_setting() {
        assert!(duplication_help(DXGI_ERROR_UNSUPPORTED).contains("Display > Graphics"));
        assert!(duplication_help(windows_core::HRESULT(-1)).contains("Restart Desklasso"));
    }

    /// The real desktop is duplicated in its own format, so an HDR or 10-bit
    /// screen is not clipped to 8 bits. Skips on a machine with no screen.
    #[cfg(test)]
    #[test]
    fn the_desktop_is_duplicated_in_its_own_format() {
        let _screen = test_screen();
        let Ok(mut capturer) = DxgiCapturer::new(1280, 720, None) else {
            eprintln!("no capturable display; skipping");
            return;
        };
        let mut captured = false;
        for _ in 0..30 {
            captured |= capturer.capture_frame(50, true).unwrap_or(false);
            if captured && capturer.has_valid_frame() {
                break;
            }
        }
        eprintln!(
            "full depth: {}, desktop: {}, frame: {captured}",
            capturer.full_depth,
            capturer.desktop_format()
        );
        assert!(capturer.full_depth, "Windows refused DuplicateOutput1: HDR desktops would be clipped");
    }

    /// A DirectX 10 card shares the screen like a DirectX 11 one: wherever the desktop can be
    /// duplicated at all, it can be at feature level 10.0, and its pictures read back.
    #[cfg(test)]
    #[test]
    fn a_directx_10_graphics_card_can_share_the_screen() {
        const DX10: [D3D_FEATURE_LEVEL; 1] = [D3D_FEATURE_LEVEL_10_0];
        let _screen = test_screen();
        let usual = DxgiCapturer::new(1280, 720, None).is_ok();
        TEST_FEATURE_LEVELS.with(|levels| levels.set(Some(&DX10)));
        let old = DxgiCapturer::new(1280, 720, None);
        TEST_FEATURE_LEVELS.with(|levels| levels.set(None));
        let mut capturer = match old {
            Ok(capturer) => capturer,
            Err(error) => {
                assert!(!usual, "this PC shares its screen, but not at DirectX 10: {error}");
                eprintln!("no capturable display; skipping");
                return;
            }
        };
        assert_eq!(unsafe { capturer.device.GetFeatureLevel() }, D3D_FEATURE_LEVEL_10_0);
        let mut captured = false;
        for _ in 0..30 {
            captured |= capturer.capture_frame(50, true).unwrap_or(false);
            if captured && capturer.has_valid_frame() {
                break;
            }
        }
        let mut bgra = Vec::new();
        capturer.read_bgra_into(&mut bgra).expect("a DirectX 10 picture reads back");
        assert_eq!(bgra.len(), capturer.encode_width as usize * capturer.encode_height as usize * 4);
    }

    #[test]
    fn a_screen_without_desktop_duplication_comes_through_gdi() {
        TEST_GDI_CAPTURE.with(|gdi| gdi.set(true));
        let _screen = test_screen();
        let capturer = DxgiCapturer::new(1280, 720, None);
        TEST_GDI_CAPTURE.with(|gdi| gdi.set(false));
        let Ok(mut capturer) = capturer else {
            eprintln!("no capturable display; skipping");
            return;
        };
        assert!(capturer.compatibility);
        assert!(capturer.reacquire_duplication(Duration::ZERO), "GDI needs no duplication");
        assert!(capturer.capture_frame(0, false).expect("first GDI grab"), "the first picture is new");
        assert!(capturer.has_valid_frame());
        // A still desktop is not a new picture unless the encoder asks for one.
        let _ = capturer.capture_frame(0, false);
        let mut bgra = Vec::new();
        capturer.read_bgra_into(&mut bgra).expect("a GDI picture reads back");
        assert_eq!(bgra.len(), capturer.encode_width as usize * capturer.encode_height as usize * 4);
    }

    impl DxgiCapturer {
        pub fn new(max_width: u32, max_height: u32, display: Option<&str>) -> Result<Self, String> {
            if display == Some(ALL_SCREENS) {
                return Self::all_screens(max_width, max_height);
            }
            Self::open(max_width, max_height, display, None)
        }

        /// `shared` is a graphics device to reuse for a screen on the same card.
        fn open(
            max_width: u32,
            max_height: u32,
            display: Option<&str>,
            shared: Option<(ID3D11Device, ID3D11DeviceContext, i64)>,
        ) -> Result<Self, String> {
            unsafe {
                let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }

            let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
                .map_err(|e| format!("CreateDXGIFactory1 failed: {e}"))?;

            let mut best_vram_bytes: usize = 0;
            let mut refused: Option<String> = None;
            let mut chosen: Option<(
                ID3D11Device,
                ID3D11DeviceContext,
                IDXGIOutput1,
                (IDXGIOutputDuplication, bool),
                DXGI_ADAPTER_DESC1,
                u32,
                u32,
                windows::Win32::Foundation::RECT,
            )> = None;

            // A display whose driver refused Desktop Duplication, for GDI capture.
            let mut fallback: Option<(
                ID3D11Device,
                ID3D11DeviceContext,
                IDXGIOutput1,
                DXGI_ADAPTER_DESC1,
                windows::Win32::Foundation::RECT,
            )> = None;
            // A display blocked by a secure desktop (UAC / lock screen) when the
            // optional Desklasso UAC background service can read it instead.
            let mut service_fallback: Option<(
                ID3D11Device,
                ID3D11DeviceContext,
                IDXGIOutput1,
                DXGI_ADAPTER_DESC1,
                windows::Win32::Foundation::RECT,
            )> = None;

            let mut adapter_idx = 0u32;
            while let Ok(adapter) = unsafe { factory.EnumAdapters1(adapter_idx) } {
                adapter_idx += 1;
                let Ok(adapter_desc) = (unsafe { adapter.GetDesc1() }) else {
                    continue;
                };
                if adapter_desc.DedicatedVideoMemory > best_vram_bytes {
                    best_vram_bytes = adapter_desc.DedicatedVideoMemory;
                }

                if chosen.is_some() {
                    continue;
                }

                let mut out_idx = 0u32;
                while let Ok(output) = unsafe { adapter.EnumOutputs(out_idx) } {
                    out_idx += 1;
                    let Ok(out_desc): Result<DXGI_OUTPUT_DESC, _> = (unsafe { output.GetDesc() })
                    else {
                        continue;
                    };
                    if !out_desc.AttachedToDesktop.as_bool() {
                        continue;
                    }
                    let bounds = out_desc.DesktopCoordinates;
                    let primary = bounds.left == 0 && bounds.top == 0;
                    if !display.map_or(primary, |id| id == display_id(&out_desc)) {
                        continue;
                    }
                    let Ok(output1) = output.cast::<IDXGIOutput1>() else {
                        continue;
                    };
                    let name = String::from_utf16_lossy(&adapter_desc.Description);
                    let name = name.trim_end_matches('\0');
                    let luid = luid_to_i64(adapter_desc.AdapterLuid.LowPart, adapter_desc.AdapterLuid.HighPart);
                    let ready = match &shared {
                        Some((device, context, card)) if *card == luid => Ok((device.clone(), context.clone())),
                        _ => create_d3d11_for_adapter(&adapter),
                    };
                    let (device, context) = match ready {
                        Ok(pair) => pair,
                        Err(error) => {
                            tracing::warn!(gpu = name, %error, "No DirectX 11 device");
                            refused = Some(format!("{name} cannot share the screen: Windows gave Desklasso no graphics device for it. Install the graphics card's driver and try again. ({error})"));
                            if fallback.is_none() && let Ok((device, context)) = create_warp_device() {
                                fallback = Some((device, context, output1, adapter_desc, bounds));
                            }
                            continue;
                        }
                    };
                    match hdr::duplicate(&output1, &device) {
                        Ok((dupl, full_depth)) => {
                            let desc = unsafe { dupl.GetDesc() };
                            let mode = desc.ModeDesc;
                            let rotated = matches!(
                                desc.Rotation,
                                DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270
                            );
                            let w = if !rotated && mode.Width >= 64 {
                                mode.Width
                            } else {
                                (out_desc.DesktopCoordinates.right
                                    - out_desc.DesktopCoordinates.left)
                                    .max(64) as u32
                            };
                            let h = if !rotated && mode.Height >= 64 {
                                mode.Height
                            } else {
                                (out_desc.DesktopCoordinates.bottom
                                    - out_desc.DesktopCoordinates.top)
                                    .max(64) as u32
                            };
                            chosen = Some((
                                device,
                                context,
                                output1,
                                (dupl, full_depth),
                                adapter_desc,
                                w,
                                h,
                                out_desc.DesktopCoordinates,
                            ));
                            break;
                        }
                        Err(error) => {
                            let code = error.code();
                            tracing::warn!(gpu = name, %error, "Desktop Duplication refused");
                            refused = Some(format!("{} ({name}, 0x{:08X})", duplication_help(code), code.0));
                            if fallback.is_none() && gdi_can_capture(code) {
                                fallback = Some((device, context, output1, adapter_desc, bounds));
                            } else if service_fallback.is_none() {
                                service_fallback = Some((device, context, output1, adapter_desc, bounds));
                            }
                        }
                    }
                }
            }

            #[cfg(test)]
            if TEST_GDI_CAPTURE.get() && let Some((device, context, output1, (_, _), desc, _, _, bounds)) = chosen.take() {
                fallback = Some((device, context, output1, desc, bounds));
            }
            if chosen.is_none() && let Some((device, context, output1, adapter_desc, bounds)) = fallback {
                return Self::with_gdi(device, context, output1, adapter_desc, bounds, best_vram_bytes, max_width, max_height);
            }
            if chosen.is_none()
                && let Some((device, context, output1, adapter_desc, bounds)) = service_fallback
                && crate::service_client::probe_status().is_some()
            {
                return Self::with_service_desktop(device, context, output1, adapter_desc, bounds, best_vram_bytes, max_width, max_height);
            }

            let Some((
                device,
                context,
                output1,
                (dupl, full_depth),
                adapter_desc,
                native_w,
                native_h,
                desktop_bounds,
            )) = chosen
            else {
                let reason = refused.unwrap_or_else(|| {
                    "Windows reports no such active display. Check that the monitor is on, then pick it under Monitor to share.".into()
                });
                return Err(match display {
                    Some(id) => format!("Could not capture selected display {id}. {reason}"),
                    None => format!("Could not capture the main display. {reason}"),
                });
            };

            let (encode_w, encode_h) = fit_resolution(native_w, native_h, max_width, max_height);
            let rotation = unsafe { dupl.GetDesc() }.Rotation;
            let work_tex = create_bgra_texture(&device, encode_w, encode_h, false)?;
            let scaler = if encode_w != native_w || encode_h != native_h || rotation.0 > 1 {
                use windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_ROTATION;
                let portrait = matches!(rotation, DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270);
                let (src_w, src_h) = if portrait { (native_h, native_w) } else { (native_w, native_h) };
                let scaler = match VideoScaler::new(&device, &context, &work_tex, src_w, src_h, encode_w, encode_h) {
                    Ok(scaler) => scaler,
                    Err(error) => {
                        // Older drivers have no video processor to scale the screen with.
                        tracing::warn!(%error, "No video scaler; sharing the screen through GDI");
                        drop(dupl);
                        return Self::with_gdi(device, context, output1, adapter_desc, desktop_bounds, best_vram_bytes, max_width, max_height);
                    }
                };
                if rotation.0 > 1 {
                    unsafe { scaler.video_context.VideoProcessorSetStreamRotation(&scaler.processor, 0, true, D3D11_VIDEO_PROCESSOR_ROTATION(rotation.0 - 1)); }
                }
                Some(scaler)
            } else { None };

            let name_len = adapter_desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(adapter_desc.Description.len());
            let adapter_name = String::from_utf16_lossy(&adapter_desc.Description[..name_len]);
            let gdi_name = unsafe { output1.GetDesc() }
                .map(|desc| desc.DeviceName)
                .unwrap_or_default();
            crate::report::set_capture("DXGI");
            let vram_total_gb = (best_vram_bytes.max(adapter_desc.DedicatedVideoMemory) as f64
                / (1024.0 * 1024.0 * 1024.0)) as f32;

            Ok(Self {
                device,
                context,
                acquired_frame: None,
                capture_discontinuity: false,
                duplication: Some(dupl),
                output1: Some(output1),
                rotation,
                work_tex,
                staging_tex: None,
                scaler,
                native_width: native_w,
                native_height: native_h,
                desktop_bounds,
                encode_width: encode_w,
                encode_height: encode_h,
                adapter_vendor_id: adapter_desc.VendorId,
                adapter_luid: luid_to_i64(
                    adapter_desc.AdapterLuid.LowPart,
                    adapter_desc.AdapterLuid.HighPart,
                ),
                vram_total_gb,
                adapter_name,
                has_valid_frame: false,
                surface_size: (0, 0),
                static_screen: false,
                refinement_frames_left: 2,
                last_picture: Instant::now(),
                pointer_shape: None,
                pointer_position: (0, 0),
                pointer_visible: false,
                pointer_overlay: true,
                pointer_staging: None,
                pointer_pass: None,
                gdi_name,
                full_depth,
                picture: hdr::Picture::Bgra,
                display: hdr::DisplayState::default(),
                display_checked: None,
                to_sdr: None,
                gdi: None,
                compatibility: false,
                parts: Vec::new(),
                screens: Vec::new(),
            })
        }

        /// Fallback capturer initialized while a secure desktop (UAC / lock screen) is active.
        #[allow(clippy::too_many_arguments)]
        fn with_service_desktop(
            device: ID3D11Device,
            context: ID3D11DeviceContext,
            output1: IDXGIOutput1,
            adapter_desc: DXGI_ADAPTER_DESC1,
            desktop_bounds: windows::Win32::Foundation::RECT,
            best_vram_bytes: usize,
            max_width: u32,
            max_height: u32,
        ) -> Result<Self, String> {
            let native_w = (desktop_bounds.right - desktop_bounds.left).max(64) as u32;
            let native_h = (desktop_bounds.bottom - desktop_bounds.top).max(64) as u32;
            let (encode_w, encode_h) = fit_resolution(native_w, native_h, max_width, max_height);
            let work_tex = create_bgra_texture(&device, encode_w, encode_h, false)?;
            let scaler = if encode_w != native_w || encode_h != native_h {
                VideoScaler::new(&device, &context, &work_tex, native_w, native_h, encode_w, encode_h).ok()
            } else {
                None
            };
            let name_len = adapter_desc.Description.iter().position(|&c| c == 0).unwrap_or(adapter_desc.Description.len());
            let adapter_name = String::from_utf16_lossy(&adapter_desc.Description[..name_len]);
            let gdi_name = unsafe { output1.GetDesc() }.map(|desc| desc.DeviceName).unwrap_or_default();
            Ok(Self {
                device,
                context,
                acquired_frame: None,
                capture_discontinuity: false,
                duplication: None,
                output1: Some(output1),
                rotation: DXGI_MODE_ROTATION_IDENTITY,
                work_tex,
                staging_tex: None,
                scaler,
                native_width: native_w,
                native_height: native_h,
                desktop_bounds,
                encode_width: encode_w,
                encode_height: encode_h,
                adapter_vendor_id: adapter_desc.VendorId,
                adapter_luid: luid_to_i64(adapter_desc.AdapterLuid.LowPart, adapter_desc.AdapterLuid.HighPart),
                vram_total_gb: (best_vram_bytes.max(adapter_desc.DedicatedVideoMemory) as f64 / (1024.0 * 1024.0 * 1024.0)) as f32,
                adapter_name,
                has_valid_frame: false,
                surface_size: (0, 0),
                static_screen: false,
                refinement_frames_left: 2,
                last_picture: Instant::now(),
                pointer_shape: None,
                pointer_position: (0, 0),
                pointer_visible: false,
                pointer_overlay: true,
                pointer_staging: None,
                pointer_pass: None,
                gdi_name,
                full_depth: false,
                picture: hdr::Picture::Bgra,
                display: hdr::DisplayState::default(),
                display_checked: None,
                to_sdr: None,
                gdi: None,
                compatibility: false,
                parts: Vec::new(),
                screens: Vec::new(),
            })
        }

        /// Shares the screen through GDI when the driver refuses Desktop Duplication.
        #[allow(clippy::too_many_arguments)]
        fn with_gdi(
            device: ID3D11Device,
            context: ID3D11DeviceContext,
            output1: IDXGIOutput1,
            adapter_desc: DXGI_ADAPTER_DESC1,
            desktop_bounds: windows::Win32::Foundation::RECT,
            best_vram_bytes: usize,
            max_width: u32,
            max_height: u32,
        ) -> Result<Self, String> {
            let native_w = (desktop_bounds.right - desktop_bounds.left).max(64) as u32;
            let native_h = (desktop_bounds.bottom - desktop_bounds.top).max(64) as u32;
            let (encode_w, encode_h) = fit_resolution(native_w, native_h, max_width, max_height);
            let grab = gdi::ScreenGrab::new(desktop_bounds, encode_w, encode_h)?;
            crate::report::set_capture("GDI (this screen has no DXGI capture)");
            let work_tex = create_bgra_texture(&device, encode_w, encode_h, false)?;
            let name_len = adapter_desc.Description.iter().position(|&c| c == 0).unwrap_or(adapter_desc.Description.len());
            let adapter_name = String::from_utf16_lossy(&adapter_desc.Description[..name_len]);
            tracing::warn!(gpu = %adapter_name, "Desktop Duplication unavailable; sharing the screen through GDI");
            let gdi_name = unsafe { output1.GetDesc() }.map(|desc| desc.DeviceName).unwrap_or_default();
            Ok(Self {
                device,
                context,
                acquired_frame: None,
                capture_discontinuity: false,
                duplication: None,
                output1: Some(output1),
                rotation: DXGI_MODE_ROTATION_IDENTITY,
                work_tex,
                staging_tex: None,
                scaler: None,
                native_width: native_w,
                native_height: native_h,
                desktop_bounds,
                encode_width: encode_w,
                encode_height: encode_h,
                adapter_vendor_id: adapter_desc.VendorId,
                adapter_luid: luid_to_i64(adapter_desc.AdapterLuid.LowPart, adapter_desc.AdapterLuid.HighPart),
                vram_total_gb: (best_vram_bytes.max(adapter_desc.DedicatedVideoMemory) as f64 / (1024.0 * 1024.0 * 1024.0)) as f32,
                adapter_name,
                has_valid_frame: false,
                surface_size: (0, 0),
                static_screen: false,
                refinement_frames_left: 2,
                last_picture: Instant::now(),
                pointer_shape: None,
                pointer_position: (0, 0),
                pointer_visible: false,
                pointer_overlay: true,
                pointer_staging: None,
                pointer_pass: None,
                gdi_name,
                full_depth: false,
                picture: hdr::Picture::Bgra,
                display: hdr::DisplayState::default(),
                display_checked: None,
                to_sdr: None,
                gdi: Some(grab),
                compatibility: true,
                parts: Vec::new(),
                screens: Vec::new(),
            })
        }

        /// One GDI frame: the pointer is drawn in by GDI, so Desktop
        /// Duplication's pointer fields stay empty.
        fn capture_gdi(&mut self, force_frame: bool) -> Result<bool, String> {
            if let Some(output1) = &self.output1
                && let Ok(desc) = unsafe { output1.GetDesc() }
                && desc.DesktopCoordinates != self.desktop_bounds
            {
                let RECT { left, top, right, bottom } = desc.DesktopCoordinates;
                return Err(format!("Display mode changed to {}x{}", right - left, bottom - top));
            }
            let pointer = self.pointer_overlay;
            let Some(grab) = self.gdi.as_mut() else {
                return Ok(false);
            };
            if !grab.grab(pointer)? && self.has_valid_frame {
                return Ok(self.should_emit_static_frame(force_frame));
            }
            unsafe {
                self.context.UpdateSubresource(&self.work_tex, 0, None, grab.pixels().as_ptr().cast(), grab.pitch(), 0);
            }
            self.static_screen = false;
            self.has_valid_frame = true;
            self.refinement_frames_left = 2;
            self.last_picture = Instant::now();
            Ok(true)
        }

        /// `source` without its hold on the screen: same device and size, another texture.
        fn view_of(source: &Self, work_tex: ID3D11Texture2D) -> Self {
            Self {
                device: source.device.clone(),
                context: source.context.clone(),
                work_tex,
                rotation: source.rotation,
                desktop_bounds: source.desktop_bounds,
                native_width: source.native_width,
                native_height: source.native_height,
                encode_width: source.encode_width,
                encode_height: source.encode_height,
                adapter_vendor_id: source.adapter_vendor_id,
                adapter_luid: source.adapter_luid,
                vram_total_gb: source.vram_total_gb,
                adapter_name: source.adapter_name.clone(),
                acquired_frame: None,
                capture_discontinuity: false,
                duplication: None,
                output1: None,
                staging_tex: None,
                scaler: None,
                has_valid_frame: false,
                surface_size: (0, 0),
                static_screen: false,
                refinement_frames_left: 0,
                last_picture: Instant::now(),
                pointer_shape: None,
                pointer_position: (0, 0),
                pointer_visible: false,
                pointer_overlay: true,
                pointer_staging: None,
                pointer_pass: None,
                gdi_name: source.gdi_name,
                full_depth: source.full_depth,
                picture: source.picture,
                display: source.display,
                display_checked: None,
                to_sdr: None,
                gdi: None,
                compatibility: source.compatibility,
                parts: Vec::new(),
                screens: source.screens.clone(),
            }
        }

        pub fn texture(&self) -> &ID3D11Texture2D {
            &self.work_tex
        }

        /// True while the desktop is static and the host is thinning the stream.
        pub fn is_static_screen(&self) -> bool {
            self.static_screen
        }

        /// True exactly once per motion -> static transition.

        pub fn needs_recovery(&self) -> bool {
            unsafe { self.device.GetDeviceRemovedReason() }.is_err()
        }

        pub fn set_sharpness(&mut self, level: u8) {
            self.each_part(|part| part.set_sharpness(level));
            if let Some(scaler) = self.scaler.as_mut() {
                scaler.set_sharpness(level);
            }
        }

        /// Draw (or stop drawing) the mouse pointer into captured frames.
        ///
        /// Desktop Duplication never includes the pointer in the desktop image,
        /// so without this the stream shows a cursor-less desktop while every
        /// mouse move still pays for a full encode. Turning it off is only
        /// correct when the client paints its own pointer.
        pub fn set_pointer_overlay(&mut self, enabled: bool) {
            self.pointer_overlay = enabled;
            self.each_part(|part| part.set_pointer_overlay(enabled));
        }

        /// True when the current frame needs re-encoding purely because the
        /// pointer moved: the desktop itself did not change.
        pub fn pointer_moved(&self) -> bool {
            self.pointer_overlay && self.pointer_visible
        }

        /// Refresh the pointer bitmap and position from the acquired frame.
        ///
        /// Must run while the frame is still held: `GetFramePointerShape` is
        /// only valid between `AcquireNextFrame` and `ReleaseFrame`.
        fn update_pointer(
            &mut self,
            dupl: &IDXGIOutputDuplication,
            info: &DXGI_OUTDUPL_FRAME_INFO,
        ) {
            if info.LastMouseUpdateTime == 0 && info.PointerShapeBufferSize == 0 {
                return;
            }
            self.pointer_position = (
                info.PointerPosition.Position.x,
                info.PointerPosition.Position.y,
            );
            self.pointer_visible = info.PointerPosition.Visible.as_bool();

            let size = info.PointerShapeBufferSize;
            if size == 0 {
                // Position-only update: the bitmap is unchanged.
                return;
            }
            let mut shape_info = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
            let mut pixels = vec![0u8; size as usize];
            let mut required = size;
            let result = unsafe {
                dupl.GetFramePointerShape(
                    size,
                    pixels.as_mut_ptr().cast(),
                    &mut required,
                    &mut shape_info,
                )
            };
            if result.is_err() {
                // Some drivers report a stale size; ask again for the real one.
                required = 0;
                if unsafe {
                    dupl.GetFramePointerShape(
                        0,
                        core::ptr::null_mut(),
                        &mut required,
                        &mut shape_info,
                    )
                }
                .is_err()
                    || required == 0
                {
                    return;
                }
                pixels = vec![0u8; required as usize];
                if unsafe {
                    dupl.GetFramePointerShape(
                        required,
                        pixels.as_mut_ptr().cast(),
                        &mut required,
                        &mut shape_info,
                    )
                }
                .is_err()
                {
                    return;
                }
            }
            pixels.truncate((required as usize).min(pixels.len()));
            let shape = crate::cursor::PointerShape {
                kind: shape_info.Type,
                width: shape_info.Width,
                height: shape_info.Height,
                pitch: shape_info.Pitch,
                hotspot_x: shape_info.HotSpot.x,
                hotspot_y: shape_info.HotSpot.y,
                pixels,
            };
            self.pointer_shape = shape.is_drawable().then(|| std::sync::Arc::new(shape));
        }

        pub fn has_valid_frame(&self) -> bool {
            self.has_valid_frame
        }

        /// Reuse the last valid GPU texture when the desktop does not change.
        fn should_emit_static_frame(&mut self, force_frame: bool) -> bool {
            if !self.has_valid_frame {
                return false;
            }
            if !self.static_screen {
                self.static_screen = true;
                self.refinement_frames_left = 2;
            }
            if refinement_due(self.refinement_frames_left, self.last_picture.elapsed()) {
                self.refinement_frames_left -= 1;
                self.last_picture = Instant::now();
                return true;
            }
            if is_constant_fps() || force_frame {
                return true;
            }
            false
        }

        pub fn take_capture_discontinuity(&mut self) -> bool {
            std::mem::take(&mut self.capture_discontinuity)
        }

        fn capture_service_desktop(&mut self, force_frame: bool) -> Option<bool> {
            let Ok((secure, changed, pixels)) = crate::service_client::capture_frame(
                self.desktop_bounds,
                self.encode_width,
                self.encode_height,
                self.pointer_overlay,
            ) else {
                crate::service_client::set_secure_desktop_active(false);
                return None;
            };
            // Service draws the cursor directly into the captured secure-desktop frame.
            self.pointer_visible = false;
            if !secure && self.reacquire_duplication(Duration::ZERO) {
                crate::service_client::set_secure_desktop_active(false);
                return Some(self.has_valid_frame);
            }
            if !changed && self.has_valid_frame {
                return Some(self.should_emit_static_frame(force_frame));
            }
            let expected = self.encode_width as usize * self.encode_height as usize * 4;
            if pixels.len() != expected {
                return None;
            }
            unsafe {
                self.context.UpdateSubresource(
                    &self.work_tex,
                    0,
                    None,
                    pixels.as_ptr().cast(),
                    self.encode_width * 4,
                    0,
                );
            }
            self.static_screen = false;
            self.has_valid_frame = true;
            self.refinement_frames_left = 2;
            self.last_picture = Instant::now();
            Some(true)
        }

        pub fn capture_frame(
            &mut self,
            timeout_ms: u32,
            force_frame: bool,
        ) -> Result<bool, String> {
            if self.gdi.is_some() {
                return self.capture_gdi(force_frame);
            }
            if !self.parts.is_empty() {
                return self.capture_parts(force_frame);
            }
            if self.duplication.is_none() && !self.reacquire_duplication(Duration::ZERO) {
                if let Some(captured) = self.capture_service_desktop(force_frame) {
                    return Ok(captured);
                }
                return if self.needs_recovery() {
                    Err("Desktop capture device was removed".into())
                } else {
                    Ok(false)
                };
            }
            let Some(dupl) = self.duplication.clone() else {
                return Err("Desktop duplication is unavailable".into());
            };

            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut desktop_res: Option<IDXGIResource> = None;
            drop(self.acquired_frame.take());
            let res =
                unsafe { dupl.AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_res) };

            match res {
                Ok(()) => {
                    self.acquired_frame = Some(FrameReleaseGuard(dupl.clone()));
                    self.update_pointer(&dupl, &frame_info);
                    // DXGI includes dirty and move rects in the metadata size.
                    // A present timestamp alone does not imply changed pixels.
                    let desktop_changed = frame_info.TotalMetadataBufferSize > 0
                        || !self.has_valid_frame;
                    let Some(res) = desktop_res else {
                        return Ok(self.should_emit_static_frame(force_frame));
                    };
                    if !desktop_changed {
                        // A pointer move only deserves a frame when the pointer
                        // is part of the picture. Without the overlay the new
                        // frame would be byte-identical to the last one, so the
                        // encode — a full 1080p encode per mouse move — is pure
                        // waste on a host that is already the bottleneck.
                        if frame_info.LastMouseUpdateTime != 0 && self.pointer_moved() {
                            // The picture is unchanged: one later repeat shows where the pointer stopped.
                            self.static_screen = true;
                            self.refinement_frames_left = 2;
                            self.last_picture = Instant::now();
                            return Ok(self.has_valid_frame);
                        }
                        return Ok(self.should_emit_static_frame(force_frame));
                    }
                    self.static_screen = false;

                    let src_tex: ID3D11Texture2D = res
                        .cast()
                        .map_err(|e| format!("acquired desktop resource is not Texture2D: {e}"))?;
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    unsafe { src_tex.GetDesc(&mut desc) };
                    let (width, height) = if matches!(
                        self.rotation,
                        DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270
                    ) {
                        (desc.Height, desc.Width)
                    } else {
                        (desc.Width, desc.Height)
                    };
                    if (self.surface_size != (0, 0) && (desc.Width, desc.Height) != self.surface_size)
                        || (width, height) != (self.native_width, self.native_height)
                    {
                        drop(self.acquired_frame.take());
                        self.duplication = None;
                        self.has_valid_frame = false;
                        return Err(format!("Display mode changed to {width}x{height}"));
                    }
                    self.surface_size = (desc.Width, desc.Height);

                    let src_tex = self.to_sdr(src_tex, &desc)?;
                    if self.scaler.is_none()
                        && ((desc.Width, desc.Height) != (self.encode_width, self.encode_height)
                            || self.rotation.0 > 1)
                    {
                        self.scaler = Some(VideoScaler::new(
                            &self.device,
                            &self.context,
                            &self.work_tex,
                            desc.Width,
                            desc.Height,
                            self.encode_width,
                            self.encode_height,
                        )?);
                    }
                    if let Some(scaler) = &self.scaler {
                        scaler.scale(&src_tex)?;
                    } else {
                        unsafe { self.context.CopyResource(&self.work_tex, &src_tex); }
                    }
                    self.has_valid_frame = true;
                    self.refinement_frames_left = 2;
                    self.last_picture = Instant::now();
                    Ok(true)
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    Ok(self.should_emit_static_frame(force_frame))
                }
                Err(ref e) if matches!(e.code(), DXGI_ERROR_ACCESS_LOST | DXGI_ERROR_INVALID_CALL) => {
                    self.capture_discontinuity = true;
                    self.duplication = None;
                    self.has_valid_frame = false;
                    drop(dupl);
                    if self.reacquire_duplication(Duration::ZERO) {
                        crate::service_client::set_secure_desktop_active(false);
                        return Ok(self.has_valid_frame);
                    }
                    if let Some(captured) = self.capture_service_desktop(force_frame) {
                        return Ok(captured);
                    }
                    if self.needs_recovery() {
                        Err(format!("Desktop duplication lost access: {e}"))
                    } else {
                        Ok(false)
                    }
                }
                Err(e) => Err(format!("AcquireNextFrame failed: {e}")),
            }
        }

        /// Desktop frames that are not 8-bit BGRA (an HDR desktop, a 10-bit
        /// fullscreen game) become 8-bit sRGB here, so every encoder path
        /// keeps getting the format it was built for.
        fn to_sdr(
            &mut self,
            src_tex: ID3D11Texture2D,
            desc: &D3D11_TEXTURE2D_DESC,
        ) -> Result<ID3D11Texture2D, String> {
            if desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM {
                if self.picture != hdr::Picture::Bgra {
                    tracing::info!("Desktop is back to 8-bit");
                    self.picture = hdr::Picture::Bgra;
                }
                return Ok(src_tex);
            }
            // The SDR brightness slider changes nothing DXGI would report.
            if self.display_checked.is_none_or(|at| at.elapsed() >= Duration::from_secs(2)) {
                self.display_checked = Some(Instant::now());
                if let Some(state) = hdr::display_state(&self.gdi_name) {
                    self.display = state;
                }
            }
            let picture = hdr::Picture::of(desc.Format, self.display);
            if picture != self.picture {
                tracing::info!(format = desc.Format.0, picture = %picture.label(), "Desktop format");
                self.picture = picture;
            }
            if self.to_sdr.as_ref().is_none_or(|pass| pass.size != (desc.Width, desc.Height)) {
                self.to_sdr = Some(hdr::ToSdr::new(&self.device, desc.Width, desc.Height)?);
            }
            let pass = self.to_sdr.as_mut().ok_or("No HDR pass")?;
            pass.convert(&self.device, &self.context, &src_tex, picture).cloned()
        }

        /// How the desktop is being read: "8-bit", "HDR (...)" and so on.
        pub fn desktop_format(&self) -> String {
            if self.compatibility {
                return "8-bit (compatibility capture: this graphics driver has no Desktop Duplication)".into();
            }
            match self.picture {
                hdr::Picture::Bgra if !self.full_depth => "8-bit (HDR would be clipped: Windows refused full-depth capture)".into(),
                picture => picture.label(),
            }
        }

        pub fn reacquire_duplication(&mut self, budget: Duration) -> bool {
            if self.duplication.is_some() || self.gdi.is_some() {
                return true;
            }
            let Some(output1) = self.output1.clone() else {
                return false;
            };
            let started = Instant::now();
            loop {
                if let Ok((dupl, full_depth)) = hdr::duplicate(&output1, &self.device) {
                    if unsafe { dupl.GetDesc() }.Rotation != self.rotation { return false; }
                    self.duplication = Some(dupl);
                    self.full_depth = full_depth;
                    crate::service_client::set_secure_desktop_active(false);
                    // HDR may have been switched on or off: look again.
                    self.display_checked = None;
                    return true;
                }
                if started.elapsed() >= budget {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        /// The picture with `shape` drawn on the card and on the processor, and whether the card really did.
        #[cfg(test)]
        pub fn pointer_both_ways_for_test(&mut self, shape: crate::cursor::PointerShape, position: (i32, i32)) -> (Vec<u8>, Vec<u8>, bool) {
            let shape = std::sync::Arc::new(shape);
            let (width, height) = (self.encode_width, self.encode_height);
            let desktop: Vec<u8> = (0..width * height).flat_map(|i| [i as u8, (i / 640) as u8, (i / 7) as u8, 255]).collect();
            (self.pointer_visible, self.pointer_overlay, self.pointer_position) = (true, true, position);
            self.pointer_shape = Some(shape.clone());
            let mut card = Vec::new();
            unsafe { self.context.UpdateSubresource(&self.work_tex, 0, None, desktop.as_ptr().cast(), width * 4, 0) };
            assert!(self.draw_pointer().unwrap());
            self.read_bgra_into(&mut card).unwrap();
            let rect = crate::cursor::pointer_rect(width, height, position.0, position.1, self.native_width, self.native_height, &shape).unwrap();
            let Some(Ok(pass)) = &mut self.pointer_pass else { panic!("no pointer pass") };
            let on_card = pass.draw(&self.device, &self.context, &shape, rect, position, (width, height), (self.native_width, self.native_height)).unwrap();
            let mut processor = desktop;
            crate::cursor::composite(&mut processor, width, height, position.0, position.1, self.native_width, self.native_height, &shape);
            (card, processor, on_card)
        }

        #[cfg(test)]
        pub fn pointer_for_test(&mut self) {
            let pixels = (0..32 * 32).flat_map(|i| [255, i as u8, 0, if i % 32 < 16 { 255 } else { 90 }]).collect();
            self.pointer_shape = Some(std::sync::Arc::new(crate::cursor::PointerShape {
                kind: crate::cursor::SHAPE_COLOR, width: 32, height: 32, pitch: 128, hotspot_x: 0, hotspot_y: 0, pixels,
            }));
            (self.pointer_visible, self.pointer_overlay, self.pointer_position) = (true, true, (300, 300));
        }

        /// Draw the pointer into the encode texture, so every encoder streams it.
        ///
        /// Desktop Duplication leaves the pointer out of the desktop image. The
        /// caller must have put a pointer-free frame into the texture first.
        /// Returns whether anything was drawn.
        pub fn draw_pointer(&mut self) -> Result<bool, String> {
            if !self.pointer_overlay || !self.pointer_visible {
                return Ok(false);
            }
            let Some(shape) = self.pointer_shape.clone() else {
                return Ok(false);
            };
            let (x, y) = self.pointer_position;
            let (frame_w, frame_h) = (self.encode_width, self.encode_height);
            let (native_w, native_h) = (self.native_width, self.native_height);
            let Some(rect) =
                crate::cursor::pointer_rect(frame_w, frame_h, x, y, native_w, native_h, &shape)
            else {
                return Ok(false);
            };
            if self.pointer_pass.is_none() {
                let pass = pointer::PointerPass::new(&self.device, &self.work_tex);
                self.pointer_pass = Some(pass.inspect_err(|error| tracing::warn!(%error, "drawing the pointer on the processor")));
            }
            if let Some(Ok(pass)) = &mut self.pointer_pass
                && pass.draw(&self.device, &self.context, &shape, rect, (x, y), (frame_w, frame_h), (native_w, native_h))?
            {
                return Ok(true);
            }
            let (w, h) = (rect.2 - rect.0, rect.3 - rect.1);
            let grow = match &self.pointer_staging {
                Some((_, sw, sh)) => (*sw < w || *sh < h).then(|| ((*sw).max(w), (*sh).max(h))),
                None => Some((w, h)),
            };
            if let Some((sw, sh)) = grow {
                let staging = create_bgra_texture(&self.device, sw, sh, true)?;
                self.pointer_staging = Some((staging, sw, sh));
            }
            let Some((staging, _, _)) = self.pointer_staging.as_ref() else {
                return Ok(false);
            };
            let area = D3D11_BOX {
                left: rect.0,
                top: rect.1,
                front: 0,
                right: rect.2,
                bottom: rect.3,
                back: 1,
            };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                self.context
                    .CopySubresourceRegion(staging, 0, 0, 0, 0, &self.work_tex, 0, Some(&area));
                self.context
                    .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|e| format!("Map pointer staging failed: {e}"))?;
            }
            let row_bytes = w as usize * 4;
            let mut pixels = vec![0u8; row_bytes * h as usize];
            for row in 0..h as usize {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        (mapped.pData as *const u8).add(row * mapped.RowPitch as usize),
                        pixels.as_mut_ptr().add(row * row_bytes),
                        row_bytes,
                    );
                }
            }
            unsafe { self.context.Unmap(staging, 0) };
            crate::cursor::composite_region(
                &mut pixels,
                row_bytes,
                (rect.0, rect.1),
                rect,
                frame_w,
                frame_h,
                x,
                y,
                native_w,
                native_h,
                &shape,
            );
            unsafe {
                self.context.UpdateSubresource(
                    &self.work_tex,
                    0,
                    Some(&area),
                    pixels.as_ptr().cast(),
                    row_bytes as u32,
                    0,
                );
            }
            Ok(true)
        }

        pub fn read_bgra_into(&mut self, dst: &mut Vec<u8>) -> Result<(), String> {
            if self.staging_tex.is_none() {
                self.staging_tex = Some(create_bgra_texture(
                    &self.device,
                    self.encode_width,
                    self.encode_height,
                    true,
                )?);
            }
            let Some(ref staging) = self.staging_tex else {
                return Err("missing staging texture".to_string());
            };
            unsafe {
                self.context.CopyResource(staging, &self.work_tex);
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                self.context
                    .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            }
            .map_err(|e| format!("Map staging failed: {e}"))?;

            let w = self.encode_width as usize;
            let h = self.encode_height as usize;
            let row_bytes = w * 4;
            let pitch = mapped.RowPitch as usize;
            dst.resize(row_bytes * h, 0);
            let src_ptr = mapped.pData as *const u8;

            for y in 0..h {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        src_ptr.add(y * pitch),
                        dst.as_mut_ptr().add(y * row_bytes),
                        row_bytes,
                    );
                }
            }
            unsafe {
                self.context.Unmap(staging, 0);
            }

            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The card draws every kind of pointer exactly as the processor does, scaled and at the edges too.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "needs a display"]
    fn the_graphics_card_draws_the_pointer_like_the_processor() {
        use super::win::*;
        use crate::cursor::*;
        let mut source = DxgiCapturer::new(1280, 720, None).unwrap();
        let mut shape = |kind, width: u32, height: u32, pitch: u32, pixels: Vec<u8>| {
            for position in [(300, 301), (-7, -3), (source.native_width as i32 - 9, source.native_height as i32 - 5)] {
                let shape = PointerShape { kind, width, height, pitch, hotspot_x: 3, hotspot_y: 1, pixels: pixels.clone() };
                let (card, processor, on_card) = source.pointer_both_ways_for_test(shape.clone(), position);
                let worst = card.iter().zip(&processor).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                println!("kind {kind} at {position:?}: worst difference {worst}, on the card: {on_card}");
                assert!(card != vec![0; card.len()] && worst <= 1);
                assert_eq!(on_card, shape.without_inverting().is_some());
            }
        };
        let noise = |i: usize| (i * 7919 >> 3) as u8;
        shape(SHAPE_COLOR, 32, 40, 136, (0..136 * 40).map(noise).collect());
        shape(SHAPE_MASKED_COLOR, 32, 32, 128, (0..32 * 32).flat_map(|i| if i % 3 == 0 { [0, 0, 0, 255] } else { [9, 200, i as u8, 0] }).collect());
        shape(SHAPE_MASKED_COLOR, 32, 32, 128, (0..32 * 32).flat_map(|i| [9, 200, i as u8, if i % 3 == 0 { 255 } else { 0 }]).collect());
        // Nothing inverted: wherever the first mask lets the desktop through, the second is 0.
        shape(SHAPE_MONOCHROME, 32, 64, 4, [vec![0b1010_1010; 128], vec![0b0100_0101; 128]].concat());
        shape(SHAPE_MONOCHROME, 32, 64, 4, [vec![0b1010_1010; 128], vec![0b0110_0101; 128]].concat());
    }

    /// How long the encoder waits for the pointer, on an idle graphics card and a busy one.
    /// Run alone: `cargo test --release --lib pointer_drawing_cost -- --ignored --nocapture`.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "reads the screen and loads the graphics card for a few seconds"]
    fn pointer_drawing_cost() {
        use super::win::*;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};
        let mut source = DxgiCapturer::new(1920, 1080, None).unwrap();
        source.pointer_for_test();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        for busy in [false, true] {
            let load = busy.then(|| {
                let stop = stop.clone();
                let (device, context, _) = open_nvidia_d3d11_device().unwrap();
                std::thread::spawn(move || {
                    let make = |staging| create_bgra_texture(&device, 7680, 4320, staging).unwrap();
                    let (a, b) = (make(false), make(false));
                    let small = create_bgra_texture(&device, 16, 16, true).unwrap();
                    while !stop.load(Ordering::Relaxed) {
                        keep_busy_for_test(&context, &a, &b, &small);
                    }
                })
            });
            std::thread::sleep(Duration::from_millis(500));
            let mut times: Vec<_> = (0..240).map(|_| {
                std::thread::sleep(Duration::from_millis(8));
                let start = Instant::now();
                assert!(source.draw_pointer().unwrap());
                start.elapsed()
            }).collect();
            times.sort();
            println!("busy {busy}: median {:?}, 95% {:?}, slowest {:?}", times[120], times[228], times[239]);
            stop.store(true, Ordering::Relaxed);
            if let Some(load) = load { load.join().unwrap(); }
        }
    }

    #[test]
    fn fit_resolution_preserves_aspect_without_upscaling() {
        assert_eq!(fit_resolution(1920, 1080, 3840, 2160), (1920, 1080));
        assert_eq!(fit_resolution(2560, 1440, 1920, 1080), (1920, 1080));
        // A 16:10 or 3:2 laptop panel keeps its width at its resolution class.
        assert_eq!(fit_resolution(1920, 1200, 1920, 1080), (1920, 1200));
        assert_eq!(fit_resolution(2560, 1600, 1920, 1080), (1920, 1200));
        assert_eq!(fit_resolution(2256, 1504, 1920, 1080), (1920, 1280));
        assert_eq!(fit_resolution(3840, 2160, 1280, 720), (1280, 720));
        // Ultrawide is bounded by its long side; portrait the same way round.
        assert_eq!(fit_resolution(3440, 1440, 1920, 1080), (1920, 802));
        assert_eq!(fit_resolution(1080, 1920, 1920, 1080), (1080, 1920));
        assert_eq!(fit_resolution(1440, 2560, 1920, 1080), (1080, 1920));
    }
}
