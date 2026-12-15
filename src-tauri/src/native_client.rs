//! Windows viewer: Media Foundation decodes onto D3D11 surfaces, which the
//! video processor renders into an HWND swap chain on the same device.

use crate::{
    capture::win::VideoScaler,
    protocol::{ReassembledFrame, VideoCodec},
};
use std::{
    collections::VecDeque,
    mem::ManuallyDrop,
    sync::{Arc, Condvar, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{
        CloseHandle, DXGI_STATUS_OCCLUDED, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0,
        WPARAM,
    },
    Graphics::{
        Direct3D::D3D_DRIVER_TYPE_HARDWARE,
        Direct3D11::*,
        Dxgi::{Common::*, *},
        Gdi::{CombineRgn, CreateRectRgn, DeleteObject, RGN_DIFF, SetWindowRgn},
    },
    Media::MediaFoundation::*,
    System::{
        Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        LibraryLoader::GetModuleHandleW,
        Threading::WaitForSingleObject,
    },
    UI::WindowsAndMessaging::*,
};
use windows_core::{Interface, w};

#[path = "native_client/cas.rs"]
mod cas;

use crate::native_d3d11::SurfaceLayout;

#[derive(Clone, Copy, Debug, Default)]
pub struct Playback {
    pub size: Option<(u32, u32)>,
    pub decoded: u64,
    pub presented: u64,
    pub dropped: u64,
    pub decode_us: u64,
    pub render_submit_us: u64,
    pub render_attempts: u64,
    pub failed: bool,
    pub needs_keyframe: bool,
}

#[derive(Default)]
struct Pending {
    frames: VecDeque<(ReassembledFrame, Instant)>,
    stopped: bool,
    visible: bool,
    sharpness: u8,
    playback: Playback,
}

pub struct Viewer {
    hwnd: usize,
    pending: Arc<(Mutex<Pending>, Condvar)>,
    /// Last clip applied: picture size, then each hole. Unchanged clips are not
    /// reapplied, because each reapply repaints the whole video window (the flicker).
    clip: Mutex<Vec<i32>>,
}

impl Viewer {
    // Must be called on the window's UI thread.
    pub fn new(parent: HWND) -> Result<Self, String> {
        let hwnd = create_child(parent).map_err(|e| e.to_string())?;
        let raw = hwnd.0 as usize;
        let pending = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let input = pending.clone();
        if let Err(error) = thread::Builder::new()
            .name("vmax-d3d11-viewer".into())
            .spawn(move || {
                let hwnd = HWND(raw as *mut _);
                if let Err(error) = play(hwnd, &input) {
                    tracing::warn!(%error, "Windows native playback switched to WebCodecs");
                    input.0.lock().unwrap().playback.failed = true;
                    let _ = unsafe { PostMessageW(Some(hwnd), WM_APP + 1, WPARAM(0), LPARAM(0)) };
                }
            })
        {
            let _ = unsafe { DestroyWindow(hwnd) };
            return Err(error.to_string());
        }
        Ok(Self { hwnd: raw, pending, clip: Mutex::new(Vec::new()) })
    }

    pub fn layout(&self, layout: SurfaceLayout) -> Result<(), String> {
        let hwnd = HWND(self.hwnd as *mut _);
        let picture = layout.picture;
        unsafe {
            let visible = layout.visible && picture.width > 0 && picture.height > 0;
            {
                let mut pending = self.pending.0.lock().unwrap();
                pending.visible = visible;
                pending.sharpness = layout.sharpness.min(100);
            }
            if !visible || self.playback().failed {
                let _ = ShowWindow(hwnd, SW_HIDE);
                return Ok(());
            }
            // Holes for interactive WebView controls. Compare before touching the
            // region: SetWindowRgn repaints the window, so an unchanged clip costs a
            // full-window flash on every layout tick.
            let mut key = vec![picture.width as i32, picture.height as i32];
            for rect in layout.controls.iter().take(32) {
                let left = rect.x.saturating_sub(picture.x);
                let top = rect.y.saturating_sub(picture.y);
                key.extend([left, top, left.saturating_add(rect.width), top.saturating_add(rect.height)]);
            }
            let mut applied = self.clip.lock().unwrap_or_else(|error| error.into_inner());
            if *applied != key {
                let region = CreateRectRgn(0, 0, picture.width, picture.height);
                if region.is_invalid() {
                    return Err("Could not clip the native video window".into());
                }
                for hole in key[2..].chunks_exact(4) {
                    let exclusion = CreateRectRgn(hole[0], hole[1], hole[2], hole[3]);
                    if !exclusion.is_invalid() {
                        CombineRgn(Some(region), Some(region), Some(exclusion), RGN_DIFF);
                        let _ = DeleteObject(exclusion.into());
                    }
                }
                // No redraw: the video repaints every frame, and the WebView is not under the video.
                if SetWindowRgn(hwnd, Some(region), false) == 0 {
                    let _ = DeleteObject(region.into());
                    return Err("Could not apply the native video clip".into());
                }
                *applied = key;
            }
            drop(applied);
            let flags = SWP_NOACTIVATE
                | if self.playback().size.is_some() {
                    SWP_SHOWWINDOW
                } else {
                    SWP_HIDEWINDOW
                };
            SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                picture.x,
                picture.y,
                picture.width,
                picture.height,
                flags,
            )
            .map_err(|e| e.to_string())
        }
    }

    pub fn offer(&self, frame: &ReassembledFrame) -> bool {
        // As long as one repaired loss can release at once. Late frames are decoded without
        // being shown, so this adds no latency; a wedged decoder is caught in `play`.
        const MAX_BACKLOG: usize = 40;
        let Ok(mut input) = self.pending.0.lock() else {
            return false;
        };
        if input.playback.failed || input.stopped {
            return false;
        }
        let now = Instant::now();
        if frame.is_keyframe {
            let cleared = input.frames.len() as u64;
            if cleared > 0 {
                input.frames.clear();
                input.playback.dropped += cleared;
            }
        } else if input.frames.len() >= MAX_BACKLOG {
            // Every queued frame is a reference for the next one, so a short burst is
            // decoded and only its newest picture shown. A backlog this long means the
            // decoder stopped: start over from a keyframe.
            input.playback.dropped += input.frames.len() as u64;
            input.frames.clear();
            input.playback.needs_keyframe = true;
            return true;
        }
        input.frames.push_back((frame.clone(), now));
        self.pending.1.notify_one();
        true
    }

    pub fn playback(&self) -> Playback {
        self.pending.0.lock().unwrap().playback
    }

    pub fn take_keyframe_request(&self) -> bool {
        std::mem::take(&mut self.pending.0.lock().unwrap().playback.needs_keyframe)
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let mut pending = self.pending.0.lock().unwrap();
        pending.stopped = true;
        pending.frames.clear();
        self.pending.1.notify_one();
        let _ = unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

unsafe extern "system" fn child_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        msg if msg == WM_APP + 1 => {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn create_child(parent: HWND) -> windows_core::Result<HWND> {
    const CLASS: windows_core::PCWSTR = w!("VmaXNativeVideo");
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        if !REGISTERED.get_or_init(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(child_proc),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            }) != 0
        }) {
            return Err(windows_core::Error::from_thread());
        }
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            CLASS,
            w!(""),
            WS_CHILD | WS_CLIPSIBLINGS | WS_DISABLED,
            0,
            0,
            1,
            1,
            Some(parent),
            None,
            Some(instance),
            None,
        )
    }
}

struct MediaFoundation;
impl MediaFoundation {
    fn start() -> windows_core::Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                CoUninitialize();
                return Err(error);
            }
        }
        Ok(Self)
    }
}
impl Drop for MediaFoundation {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

/// Adaptive playout buffer: maps the host's frame timestamps onto local time and
/// holds each frame until `host time + fastest transit + jitter buffer`.
struct Playout {
    origin: Instant,
    /// Lowest recent `arrival - sent` offset (µs), i.e. the fastest transit seen.
    base_us: Option<i64>,
    /// How late recent frames were relative to `base_us` (µs).
    lateness: [u32; Self::WINDOW],
    next: usize,
    filled: usize,
    /// Worst lateness in each of the last `SECONDS` seconds of host time, and which second it is.
    peaks: [u32; Self::SECONDS],
    peak_second: [u64; Self::SECONDS],
    /// Delay in use; follows `delay_us` gradually.
    applied_us: u32,
}

impl Playout {
    /// Links this steady play with no added delay, for the lowest latency.
    const CLEAN_US: u32 = 2_000;
    /// Most delay added on a bad link; beyond this the latency costs more than a hitch.
    const MAX_DELAY_US: u32 = 50_000;
    /// Frames remembered for the percentile: ~8 s at 60 FPS.
    const WINDOW: usize = 512;
    /// Stalls are counted per second of host time, so 120 FPS sees the same ones as 60.
    const SECONDS: usize = 8;
    /// Consecutive late frames that mean the path itself got slower.
    const MOVED: usize = 64;
    /// Occasional lateness under half a 60 Hz frame is not visible, so it earns no delay.
    const VISIBLE_US: u32 = 8_000;

    fn new() -> Self {
        Self {
            origin: Instant::now(),
            base_us: None,
            lateness: [0; Self::WINDOW],
            next: 0,
            filled: 0,
            peaks: [0; Self::SECONDS],
            peak_second: [u64::MAX; Self::SECONDS],
            applied_us: 0,
        }
    }

    fn now_us(&self, at: Instant) -> i64 {
        at.saturating_duration_since(self.origin).as_micros() as i64
    }

    fn observe(&mut self, arrival: Instant, sent_us: u64) {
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
        let second = sent_us / 1_000_000;
        let slot = (second % Self::SECONDS as u64) as usize;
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
    fn next_delay(&mut self) -> u32 {
        let target = self.delay_us();
        self.applied_us = if target > self.applied_us {
            (self.applied_us + 1_000).min(target)
        } else {
            self.applied_us.saturating_sub(50).max(target)
        };
        self.applied_us
    }

    /// Buffer to add: the 95th-percentile lateness, zero on a clean link. Wi-Fi stalls
    /// hit too few frames to move a percentile but each is a visible hitch, so the buffer
    /// also covers stalls seen in at least half of the last ~8 seconds. Rarer ones would
    /// cost constant latency to hide a single hitch (see `repair_sim`).
    fn delay_us(&self) -> u32 {
        if self.filled < 16 {
            return 0;
        }
        let mut sorted = self.lateness;
        let recent = &mut sorted[..self.filled];
        recent.sort_unstable();
        let p95 = recent[(self.filled * 95).div_ceil(100) - 1];
        let mut peaks = self.peaks;
        peaks.sort_unstable_by(|a, b| b.cmp(a));
        let recurring = peaks[peaks.len() / 2 - 1];
        if recurring > Self::VISIBLE_US {
            return recurring.min(Self::MAX_DELAY_US);
        }
        if p95 <= Self::CLEAN_US { 0 } else { p95.min(Self::MAX_DELAY_US) }
    }

    /// How long until a frame sent at `sent_us` is due, or `None` if it is due now.
    fn wait(&self, sent_us: u64, delay_us: u32) -> Option<Duration> {
        let due = sent_us as i64 + self.base_us? + i64::from(delay_us);
        let left = due - self.now_us(Instant::now());
        (left > 0).then(|| Duration::from_micros(left.min(i64::from(Self::MAX_DELAY_US)) as u64))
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

#[cfg(test)]
mod decoder_tests {
    use super::*;

    fn read_nv12(device: &ID3D11Device, sample: &IMFSample, w: usize, h: usize) -> Vec<u8> {
        unsafe {
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0).unwrap().cast().unwrap();
            let mut raw = std::ptr::null_mut();
            buffer.GetResource(&ID3D11Texture2D::IID, &mut raw).unwrap();
            let texture = ID3D11Texture2D::from_raw(raw);
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            let staging =
                crate::capture::win::create_capture_texture(device, desc.Width, desc.Height, true, desc.Format).unwrap();
            let context = device.GetImmediateContext().unwrap();
            context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &texture, buffer.GetSubresourceIndex().unwrap(), None);
            let mut mapped = Default::default();
            context.Map(&staging, 0, windows::Win32::Graphics::Direct3D11::D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let (data, pitch) = (mapped.pData as *const u8, mapped.RowPitch as usize);
            let row = |at: usize| std::slice::from_raw_parts(data.add(at * pitch), w);
            let uv = desc.Height as usize;
            (0..h).chain(uv..uv + h / 2).flat_map(|y| row(y).to_vec()).collect()
        }
    }
    use crate::encoder::win::{MftVideoEncoder, WinVideoEncoder};

    /// Every GPU in this PC decodes what the AMD/Intel encoder path makes.
    /// Run with --ignored --nocapture.
    #[test]
    #[ignore]
    fn every_gpu_decodes_the_vendor_encoder() {
        let _mf = MediaFoundation::start().unwrap();
        for display in crate::capture::win::list_displays().unwrap() {
            let mut capturer = crate::capture::win::DxgiCapturer::new(1920, 1080, Some(&display.id)).unwrap();
            eprintln!("== display on {}", capturer.adapter_name);
            check_every_gpu(&mut capturer);
        }
    }

    fn check_every_gpu(capturer: &mut crate::capture::win::DxgiCapturer) {
        let format = |codec| Format {
            codec,
            width: capturer.encode_width,
            height: capturer.encode_height,
            full_range: true,
        };
        // A picture with every tone, so a wrong plane, range or stale texture shows up.
        let (w, h) = (capturer.encode_width as usize, capturer.encode_height as usize);
        let bgra: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x * 255 / w) as u8, (y * 255 / h) as u8, ((x + y) * 255 / (w + h)) as u8, 255]
            })
            .collect();
        let inverted: Vec<u8> = bgra.iter().map(|value| !value).collect();
        let mut expected = Vec::new();
        crate::encoder::bgra_to_nv12(&bgra, w, h, &mut expected);
        let formats = [format(VideoCodec::Hevc), format(VideoCodec::H264)];
        for (gpu, format) in crate::capture::win::list_gpus().into_iter().flat_map(|gpu| formats.map(|format| (gpu.clone(), format))) {
            let mut encoder = match MftVideoEncoder::new(capturer, Some(&gpu), 60, 20_000_000, format.codec, false, false) {
                Ok(encoder) => encoder,
                Err(error) => {
                    eprintln!("{} {:?}: {error}", gpu.name, format.codec);
                    assert!(format.codec == VideoCodec::Hevc && format.width % 8 != 0);
                    continue;
                }
            };
            eprintln!("{}", encoder.pipeline_label());
            let frames: Vec<_> = (0..60u32)
                .filter_map(|n| {
                    // A different first half, so a frame the encoder read too late shows up too.
                    let picture = if n < 30 { &inverted } else { &bgra };
                    unsafe {
                        capturer.context.UpdateSubresource(capturer.texture(), 0, None, picture.as_ptr().cast(), (w * 4) as u32, 0)
                    };
                    let unit = encoder.encode(capturer, 0).unwrap()?;
                    Some(ReassembledFrame {
                        frame_id: n,
                        codec: 0,
                        timestamp_us: u64::from(n) * 16_667,
                        is_keyframe: unit.is_keyframe,
                        fec_recovered_shards: 0,
                        payload: unit.payload.into(),
                        meta: Default::default(),
                    })
                })
                .collect();
            let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.unwrap();
            for index in 0.. {
                let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else { break };
                let desc = unsafe { adapter.GetDesc1() }.unwrap();
                if desc.VendorId == 0x1414 {
                    continue; // Microsoft's software adapter
                }
                let name = String::from_utf16_lossy(&desc.Description);
                let mut device = None;
                unsafe {
                    D3D11CreateDevice(
                        &adapter,
                        windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
                        Default::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        None,
                    )
                }
                .unwrap();
                let device = device.unwrap();
                unsafe {
                    let _ = device.cast::<ID3D11Multithread>().unwrap().SetMultithreadProtected(true);
                }
                let decoder = Decoder::new(&device, format).unwrap();
                let started = Instant::now();
                let mut last = None;
                let decoded = frames.iter().filter(|frame| decoder.decode(frame).unwrap().map(|sample| last = Some(sample)).is_some()).count();
                eprintln!(
                    "{}: {decoded}/{} frames, {:.1} ms each",
                    name.trim_end_matches('\0'),
                    frames.len(),
                    started.elapsed().as_secs_f32() * 1000.0 / frames.len() as f32
                );
                assert_eq!(decoded, frames.len());
                let picture = read_nv12(&device, &last.unwrap(), w, h);
                let off = |range: std::ops::Range<usize>| {
                    let len = range.len() as f32;
                    range.map(|i| f32::from(picture[i].abs_diff(expected[i]))).sum::<f32>() / len
                };
                let (luma, chroma) = (off(0..w * h), off(w * h..w * h * 3 / 2));
                eprintln!("   off by {luma:.2} luma, {chroma:.2} chroma");
                assert!(luma < 0.3 && chroma < 1.0);
            }
        }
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct Format {
    codec: VideoCodec,
    width: u32,
    height: u32,
    full_range: bool,
}

fn play(hwnd: HWND, input: &(Mutex<Pending>, Condvar)) -> Result<(), String> {
    let _mf = MediaFoundation::start().map_err(|e| e.to_string())?;
    // Playout waits are a few ms; the default 15.6 ms tick would turn them into judder.
    let _timer = crate::capture::WindowsTimerPeriod::new();
    let mut output = Renderer::new(hwnd).map_err(|e| e.to_string())?;
    let mut decoder: Option<(Format, Decoder)> = None;
    let mut previous = None;
    let mut awaiting_key = false;
    let mut key_requested = false;
    let mut decode_stalled = None;
    let mut presentation_stalled = None;
    let mut playout = Playout::new();
    let mut behind;
    // Hardware decoder restarts since the last shown frame; WebCodecs takes over after this.
    const MAX_RESTARTS: u32 = 3;
    let mut restarts = 0u32;
    loop {
        let ((frame, arrival), sharpness) = {
            let mut guard = input
                .1
                .wait_while(input.0.lock().map_err(|_| "Viewer lock poisoned".to_string())?, |pending| {
                    !pending.stopped && pending.frames.is_empty()
                })
                .map_err(|_| "Viewer lock poisoned".to_string())?;
            if guard.stopped {
                return Ok(());
            }
            // Show each frame at the host's rhythm plus a buffer sized to this link's
            // jitter, so a late frame and the one after it are not shown back to back.
            let delay = playout.next_delay();
            if let Some(wait) = guard.frames.front().and_then(|(f, _)| playout.wait(f.timestamp_us, delay)) {
                guard = input
                    .1
                    .wait_timeout_while(guard, wait, |pending| !pending.stopped)
                    .map_err(|_| "Viewer lock poisoned".to_string())?
                    .0;
                if guard.stopped {
                    return Ok(());
                }
            }
            // A backlog overflow can clear the queue while we wait.
            let Some(item) = guard.frames.pop_front() else { continue };
            // The next frame is already due: decode this one for its references only.
            behind = guard.frames.front().is_some_and(|(f, _)| playout.wait(f.timestamp_us, delay).is_none());
            (item, guard.sharpness)
        };
        playout.observe(arrival, frame.timestamp_us);
        let format = Format {
            codec: VideoCodec::from_u8(frame.codec).ok_or("Unknown video codec")?,
            width: u32::from(frame.meta.width),
            height: u32::from(frame.meta.height),
            full_range: frame.meta.is_full_range(),
        };
        let stalled_since = decode_stalled.get_or_insert_with(Instant::now);
        if !(16..=8192).contains(&format.width) || !(16..=8192).contains(&format.height) {
            return Err("Unsupported video dimensions".into());
        }
        let gap = previous.is_some_and(|id: u32| id.wrapping_add(1) != frame.frame_id);
        previous = Some(frame.frame_id);
        if decoder
            .as_ref()
            .is_some_and(|(active, _)| *active != format)
        {
            decoder = None;
        }
        // After a gap the references are gone: skip to the next keyframe, then reuse the decoder.
        awaiting_key |= gap || decoder.is_none();
        if awaiting_key {
            if !frame.is_keyframe {
                // One request per gap (an IDR can take longer than the PLI throttle to arrive);
                // re-ask every 2 s in case it was lost. Keyframe loss is the network, not the decoder.
                if !key_requested || stalled_since.elapsed() >= Duration::from_secs(2) {
                    input.0.lock().unwrap().playback.needs_keyframe = true;
                    key_requested = true;
                    decode_stalled = None;
                }
                continue;
            }
            awaiting_key = false;
            key_requested = false;
            *stalled_since = Instant::now();
            match &decoder {
                Some((_, active)) => unsafe {
                    active.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)
                }
                .map_err(|e| e.to_string())?,
                None => {
                    decoder = Some((
                        format,
                        Decoder::new(&output.device, format).map_err(|e| e.to_string())?,
                    ))
                }
            }
        }
        let started = Instant::now();
        let Some(sample) = decoder
            .as_mut()
            .unwrap()
            .1
            .decode(&frame)
            .map_err(|e| e.to_string())?
        else {
            if stalled_since.elapsed() >= Duration::from_secs(2) {
                restarts += 1;
                if restarts > MAX_RESTARTS {
                    return Err("Hardware decoder produced no output".into());
                }
                // A wedged decoder recovers from a fresh instance and the next keyframe.
                tracing::info!(restarts, "Restarting the hardware video decoder");
                decoder = None;
                decode_stalled = None;
                input.0.lock().unwrap().playback.needs_keyframe = true;
            }
            continue;
        };
        decode_stalled = None;
        let decode_us = started.elapsed().as_micros() as u64;
        crate::capture::record_decode_latency_us(decode_us.min(u64::from(u32::MAX)) as u32);
        if behind {
            input.0.lock().unwrap().playback.decoded += 1;
            continue;
        }
        let render_started = Instant::now();
        let displayed = output.present(&sample, format, sharpness)?;
        let render_submit_us = render_started.elapsed().as_micros() as u64;
        let mut state = input.0.lock().unwrap();
        state.playback.decoded += 1;
        state.playback.decode_us += decode_us;
        state.playback.render_submit_us += render_submit_us;
        state.playback.render_attempts += 1;
        state.playback.size = Some((format.width, format.height));
        if displayed == Some(true) {
            state.playback.presented += 1;
            presentation_stalled = None;
            restarts = 0;
        } else {
            state.playback.dropped += 1;
            if !state.visible || displayed.is_none() {
                presentation_stalled = None;
            } else if presentation_stalled
                .get_or_insert_with(Instant::now)
                .elapsed()
                >= Duration::from_secs(2)
            {
                return Err("D3D11 swap chain produced no output".into());
            }
        }
    }
}

struct Decoder {
    transform: IMFTransform,
    _manager: IMFDXGIDeviceManager,
    output_type: windows_core::GUID,
}

impl Decoder {
    fn new(device: &ID3D11Device, format: Format) -> windows_core::Result<Self> {
        let (subtype, output_type) = match format.codec {
            VideoCodec::H264 => (MFVideoFormat_H264, MFVideoFormat_NV12),
            VideoCodec::Hevc => (MFVideoFormat_HEVC, MFVideoFormat_NV12),
            VideoCodec::HevcMain10 => (MFVideoFormat_HEVC, MFVideoFormat_P010),
            VideoCodec::Hevc444 => (MFVideoFormat_HEVC, MFVideoFormat_AYUV),
            VideoCodec::Av1 => (MFVideoFormat_AV1, MFVideoFormat_NV12),
        };
        unsafe {
            let mut manager = None;
            let mut token = 0;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.unwrap();
            manager.ResetDevice(device, token)?;
            let input = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: subtype,
            };
            let mut entries = std::ptr::null_mut();
            let mut count = 0;
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_DECODER,
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                Some(&input),
                None,
                &mut entries,
                &mut count,
            )?;
            let mut selected = None;
            if count > 0 && !entries.is_null() {
                for entry in std::slice::from_raw_parts_mut(entries, count as usize) {
                    let Some(entry) = entry.take() else { continue };
                    if selected.is_none() {
                        selected =
                            Self::configure(&entry, &manager, subtype, output_type, format).ok();
                    }
                }
            }
            CoTaskMemFree(Some(entries.cast()));
            let transform = selected.ok_or_else(|| {
                windows_core::Error::new(
                    MF_E_INVALIDMEDIATYPE,
                    "No DXVA-capable decoder accepted the stream",
                )
            })?;
            Ok(Self {
                transform,
                _manager: manager,
                output_type,
            })
        }
    }

    fn configure(
        entry: &IMFActivate,
        manager: &IMFDXGIDeviceManager,
        subtype: windows_core::GUID,
        output_type: windows_core::GUID,
        format: Format,
    ) -> windows_core::Result<IMFTransform> {
        unsafe {
            let transform: IMFTransform = entry.ActivateObject()?;
            let attrs = transform.GetAttributes()?;
            if attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or_default() == 0 {
                return Err(windows_core::Error::from_hresult(MF_E_INVALIDMEDIATYPE));
            }
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
            input.SetUINT64(
                &MF_MT_FRAME_SIZE,
                (u64::from(format.width) << 32) | u64::from(format.height),
            )?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            let nominal_range = if format.full_range {
                MFNominalRange_0_255
            } else {
                MFNominalRange_16_235
            };
            for (attribute, value) in [
                (MF_MT_VIDEO_NOMINAL_RANGE, nominal_range.0),
                (MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0),
                (MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0),
                (MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0),
            ] {
                input.SetUINT32(&attribute, value as u32)?;
            }
            transform.SetInputType(0, &input, 0)?;
            Self::select_output(&transform, output_type)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(transform)
        }
    }

    fn select_output(
        transform: &IMFTransform,
        subtype: windows_core::GUID,
    ) -> windows_core::Result<()> {
        unsafe {
            for index in 0.. {
                let candidate = transform.GetOutputAvailableType(0, index)?;
                if candidate.GetGUID(&MF_MT_SUBTYPE)? == subtype {
                    return transform.SetOutputType(0, &candidate, 0);
                }
            }
        }
        unreachable!()
    }

    fn decode(&self, frame: &ReassembledFrame) -> windows_core::Result<Option<IMFSample>> {
        unsafe {
            let sample = MFCreateSample()?;
            let buffer = MFCreateMemoryBuffer(frame.payload.len() as u32)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(frame.payload.as_ptr(), ptr, frame.payload.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(frame.payload.len() as u32)?;
            sample.AddBuffer(&buffer)?;
            sample
                .SetSampleTime(frame.timestamp_us.saturating_mul(10).min(i64::MAX as u64) as i64)?;
            if frame.is_keyframe {
                sample.SetUINT32(&MFSampleExtension_CleanPoint, 1)?;
            }
            let mut latest = None;
            if let Err(error) = self.transform.ProcessInput(0, &sample, 0) {
                if error.code() != MF_E_NOTACCEPTING {
                    return Err(error);
                }
                latest = self.drain()?;
                self.transform.ProcessInput(0, &sample, 0)?;
            }
            Ok(self.drain()?.or(latest))
        }
    }

    fn drain(&self) -> windows_core::Result<Option<IMFSample>> {
        let mut latest = None;
        for _ in 0..16 {
            let mut output = MFT_OUTPUT_DATA_BUFFER::default();
            let result = unsafe {
                self.transform
                    .ProcessOutput(0, std::slice::from_mut(&mut output), &mut 0)
            };
            let sample = unsafe { ManuallyDrop::take(&mut output.pSample) };
            drop(unsafe { ManuallyDrop::take(&mut output.pEvents) });
            match result {
                Ok(()) => {
                    if sample.is_some() {
                        latest = sample;
                    }
                }
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    Self::select_output(&self.transform, self.output_type)?
                }
                Err(error) => return Err(error),
            }
        }
        Ok(latest)
    }
}

struct Renderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain2,
    ready: HANDLE,
    flags: DXGI_SWAP_CHAIN_FLAG,
    present_flags: DXGI_PRESENT,
    converter: Option<(Format, VideoScaler, Option<u8>)>,
    cas_shaders: Option<cas::Shaders>,
    cas_pass: Option<cas::Pass>,
}

impl Renderer {
    fn new(hwnd: HWND) -> windows_core::Result<Self> {
        unsafe {
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.unwrap();
            let context = context.unwrap();
            let _ = context
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let mut allow_tearing = windows_core::BOOL(0);
            if let Ok(factory5) = factory.cast::<IDXGIFactory5>() {
                let _ = factory5.CheckFeatureSupport(
                    DXGI_FEATURE_PRESENT_ALLOW_TEARING,
                    (&mut allow_tearing as *mut windows_core::BOOL).cast(),
                    std::mem::size_of_val(&allow_tearing) as u32,
                );
            }
            let mut flags = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
            let mut present_flags = DXGI_PRESENT_DO_NOT_WAIT;
            if allow_tearing.as_bool() {
                flags |= DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING;
                present_flags |= DXGI_PRESENT_ALLOW_TEARING;
            }
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: 1,
                Height: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: flags.0 as u32,
                ..Default::default()
            };
            let swap_chain: IDXGISwapChain2 = factory
                .CreateSwapChainForHwnd(&device, hwnd, &desc, None, None)?
                .cast()?;
            swap_chain.SetMaximumFrameLatency(crate::native_d3d11::MAX_FRAME_LATENCY)?;
            let ready = swap_chain.GetFrameLatencyWaitableObject();
            if ready.is_invalid() {
                return Err(windows_core::Error::from_thread());
            }
            let cas_shaders = cas::Shaders::new(&device)
                .map_err(|error| tracing::warn!(%error, "Native CAS shader unavailable"))
                .ok();
            Ok(Self {
                device,
                context,
                swap_chain,
                ready,
                flags,
                present_flags,
                converter: None,
                cas_shaders,
                cas_pass: None,
            })
        }
    }

    fn present(
        &mut self,
        sample: &IMFSample,
        format: Format,
        sharpness: u8,
    ) -> Result<Option<bool>, String> {
        unsafe {
            // Up to one 60 Hz refresh: two frames bunched into one refresh show on two, instead of losing one.
            // None: the compositor is not taking frames (lock screen, display off), not a swap-chain fault.
            if WaitForSingleObject(self.ready, 17) != WAIT_OBJECT_0 {
                return Ok(None);
            }
            let buffer = sample
                .GetBufferByIndex(0)
                .and_then(|b| b.cast::<IMFDXGIBuffer>())
                .map_err(|_| "Decoder output is not a DXGI surface".to_string())?;
            let mut raw = std::ptr::null_mut();
            buffer
                .GetResource(&ID3D11Texture2D::IID, &mut raw)
                .map_err(|e| e.to_string())?;
            if raw.is_null() {
                return Err("Decoder returned an empty DXGI surface".into());
            }
            let texture = ID3D11Texture2D::from_raw(raw);
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            let slice =
                buffer.GetSubresourceIndex().map_err(|e| e.to_string())? / desc.MipLevels.max(1);
            if self
                .converter
                .as_ref()
                .is_none_or(|(current, _, _)| *current != format)
            {
                self.converter = None;
                self.cas_pass = None;
                self.context.ClearState();
                let preferred_format = if format.codec == VideoCodec::HevcMain10 {
                    DXGI_FORMAT_R10G10B10A2_UNORM
                } else {
                    DXGI_FORMAT_B8G8R8A8_UNORM
                };
                if let Err(err) = self.swap_chain.ResizeBuffers(
                    2,
                    format.width,
                    format.height,
                    preferred_format,
                    self.flags,
                ) {
                    if preferred_format != DXGI_FORMAT_B8G8R8A8_UNORM {
                        tracing::debug!(%err, "10-bit swapchain unsupported, falling back to BGRA8");
                        self.swap_chain
                            .ResizeBuffers(
                                2,
                                format.width,
                                format.height,
                                DXGI_FORMAT_B8G8R8A8_UNORM,
                                self.flags,
                            )
                            .map_err(|e| e.to_string())?;
                    } else {
                        return Err(err.to_string());
                    }
                }
                let target = self.swap_chain.GetBuffer(0).map_err(|e| e.to_string())?;
                self.cas_pass = self.cas_shaders.as_ref().and_then(|_| {
                    cas::Pass::new(&self.device, &target, format.width, format.height)
                        .map_err(|error| tracing::warn!(%error, "Native CAS surface unavailable"))
                        .ok()
                });
                let video_target = self.cas_pass.as_ref().map_or(&target, |pass| &pass.input);
                let converter = VideoScaler::new(
                    &self.device,
                    &self.context,
                    video_target,
                    format.width,
                    format.height,
                    format.width,
                    format.height,
                )?;
                converter.set_yuv_input(format.full_range)?;
                self.converter = Some((format, converter, None));
            }
            let (_, converter, applied_sharpness) = self.converter.as_mut().unwrap();
            if self.cas_pass.is_none() && *applied_sharpness != Some(sharpness) {
                converter.set_sharpness(sharpness);
                *applied_sharpness = Some(sharpness);
            }
            converter.scale_slice(&texture, slice)?;
            if let (Some(pass), Some(shaders)) = (&mut self.cas_pass, &self.cas_shaders) {
                pass.draw(&self.context, shaders, sharpness);
            }
            let status = self.swap_chain.Present(
                crate::native_d3d11::PRESENT_SYNC_INTERVAL,
                self.present_flags,
            );
            if status == DXGI_STATUS_OCCLUDED {
                return Ok(None);
            }
            if status == DXGI_ERROR_WAS_STILL_DRAWING {
                return Ok(Some(false));
            }
            status.ok().map_err(|e| e.to_string())?;
            Ok(Some(true))
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.ready) };
    }
}
