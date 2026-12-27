//! Windows viewer: Media Foundation decodes onto D3D11 surfaces, which the
//! video processor renders into an HWND swap chain on the same device.

use crate::{
    capture::win::{VideoScaler, create_bgra_texture},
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
        CloseHandle, DXGI_STATUS_OCCLUDED, E_POINTER, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT,
        WAIT_OBJECT_0, WPARAM,
    },
    Graphics::{
        Direct3D::D3D_DRIVER_TYPE_HARDWARE,
        Direct3D11::*,
        Dxgi::{Common::*, *},
        Gdi::{CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, RGN_DIFF, SetWindowRgn},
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

use crate::native_d3d11::{Piece, SurfaceLayout};
use crate::presenter::{Cadence, Playout, SMOOTHEST, frame_interval};

#[derive(Clone, Copy, Debug, Default)]
pub struct Playback {
    pub size: Option<(u32, u32)>,
    pub decoded: u64,
    pub presented: u64,
    pub dropped: u64,
    pub decode_us: u64,
    pub render_submit_us: u64,
    pub render_attempts: u64,
    /// Between a picture's arrival and its decoding: the queue, and what evens out the network.
    pub wait_us: u64,
    pub failed: bool,
    pub needs_keyframe: bool,
}

#[derive(Default)]
struct Pending {
    frames: VecDeque<(ReassembledFrame, Instant)>,
    stopped: bool,
    visible: bool,
    sharpness: u8,
    spread: Option<Spread>,
    playback: Playback,
    /// Why the last run ended, while WebCodecs plays the stream.
    problem: Option<String>,
}

/// The picture cut into pieces, and the size of the window they go on.
#[derive(Clone, Debug, PartialEq)]
struct Spread {
    size: (u32, u32),
    pieces: Vec<Piece>,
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
                let mut tries = 0;
                loop {
                    let shown = input.0.lock().unwrap_or_else(|e| e.into_inner()).playback.presented;
                    let Err(error) = play(hwnd, &input) else { return };
                    tracing::warn!(%error, tries, "Windows native playback switched to WebCodecs");
                    let mut pending = input.0.lock().unwrap_or_else(|e| e.into_inner());
                    let wait = retry_after(&mut tries, pending.playback.presented - shown);
                    pending.playback.failed = true;
                    pending.playback.size = None;
                    pending.problem = Some(error);
                    pending.frames.clear();
                    let _ = unsafe { PostMessageW(Some(hwnd), WM_APP + 1, WPARAM(0), LPARAM(0)) };
                    let Some(wait) = wait else { return };
                    let (mut pending, _) = input.1.wait_timeout_while(pending, wait, |pending| !pending.stopped).unwrap_or_else(|e| e.into_inner());
                    if pending.stopped {
                        return;
                    }
                    pending.playback.failed = false;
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
                let mut pending = self.pending.0.lock().unwrap_or_else(|e| e.into_inner());
                pending.visible = visible;
                pending.sharpness = layout.sharpness.min(100);
                pending.spread = (!layout.pieces.is_empty()).then(|| Spread {
                    size: (picture.width.max(1) as u32, picture.height.max(1) as u32),
                    pieces: layout.pieces.iter().take(16).copied().collect(),
                });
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
                key.extend([
                    left,
                    top,
                    left.saturating_add(rect.width),
                    top.saturating_add(rect.height),
                    rect.rx.max(0),
                    rect.ry.max(0),
                ]);
            }
            let mut applied = self.clip.lock().unwrap_or_else(|error| error.into_inner());
            if *applied != key {
                let region = CreateRectRgn(0, 0, picture.width, picture.height);
                if region.is_invalid() {
                    return Err("Could not clip the native video window".into());
                }
                for hole in key[2..].chunks_exact(6) {
                    // A square hole around a rounded control shows the WebView's black
                    // in its corners. CreateRoundRectRgn takes the corner ellipse's size,
                    // and like CreateRectRgn leaves out the right and bottom edges, so one
                    // extra pixel keeps the curve from cutting into the control's border.
                    let exclusion = if hole[4] > 0 || hole[5] > 0 {
                        CreateRoundRectRgn(
                            hole[0],
                            hole[1],
                            hole[2] + 1,
                            hole[3] + 1,
                            hole[4] * 2,
                            hole[5] * 2,
                        )
                    } else {
                        CreateRectRgn(hole[0], hole[1], hole[2], hole[3])
                    };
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
        self.pending.0.lock().unwrap_or_else(|e| e.into_inner()).playback
    }

    pub fn problem(&self) -> Option<String> {
        let pending = self.pending.0.lock().unwrap_or_else(|e| e.into_inner());
        pending.playback.failed.then(|| pending.problem.clone()).flatten()
    }

    pub fn take_keyframe_request(&self) -> bool {
        std::mem::take(&mut self.pending.0.lock().unwrap_or_else(|e| e.into_inner()).playback.needs_keyframe)
    }
}

/// How long WebCodecs plays before this player tries again. Each try costs a keyframe, so a
/// player that keeps failing within seconds gives up for the session.
fn retry_after(tries: &mut u32, shown: u64) -> Option<Duration> {
    // Ten seconds of video at 60 FPS: it works on this PC, so the count starts over.
    *tries = if shown >= 600 { 1 } else { *tries + 1 };
    // Never under 2 s: the session has to see the failure to ask for a keyframe.
    [3, 15, 60].get(*tries as usize - 1).map(|&seconds| Duration::from_secs(seconds))
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let mut pending = self.pending.0.lock().unwrap_or_else(|e| e.into_inner());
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

pub(crate) struct MediaFoundation;
impl MediaFoundation {
    pub(crate) fn start() -> windows_core::Result<Self> {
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

    #[test]
    fn a_failed_player_tries_again_but_not_forever() {
        let mut tries = 0;
        let waits: Vec<_> = [0, 0, 0, 0].map(|shown| retry_after(&mut tries, shown).map(|wait| wait.as_secs())).into();
        assert_eq!(waits, [Some(3), Some(15), Some(60), None]);
        assert_eq!(retry_after(&mut tries, 600).map(|wait| wait.as_secs()), Some(3), "one that worked starts over");
    }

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

    /// The whole player shows every kind of video the NVIDIA encoder makes, 10-bit included.
    /// Its window sits outside all monitors. Run with --ignored --nocapture.
    #[test]
    #[ignore]
    fn the_player_shows_every_nvidia_format() {
        use crate::encoder::win::NvencD3d11Encoder;
        let parent = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP | WS_VISIBLE,
                -20_000, -20_000, 1280, 720, None, None, None, None,
            )
        }.unwrap();
        let mut results = Vec::new();
        for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::HevcMain10] {
            let mut capturer = crate::capture::win::DxgiCapturer::new(1920, 1080, None).unwrap();
            let (w, h) = (capturer.encode_width as usize, capturer.encode_height as usize);
            let mut encoder = match NvencD3d11Encoder::new(&capturer, codec, 60, 20_000_000, crate::encoder::win::preset_p4_guid(), Default::default()) {
                Ok(encoder) => encoder,
                Err(error) => { eprintln!("{codec:?}: no encoder: {error}"); continue }
            };
            let viewer = Viewer::new(parent).unwrap();
            viewer.pending.0.lock().unwrap().visible = true;
            unsafe { let _ = SetWindowPos(HWND(viewer.hwnd as *mut _), None, 0, 0, 1280, 720, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW); }
            for n in 0..180u32 {
                let row: Vec<u8> = (0..w * 4).map(|i| (i / 4 + n as usize * 4) as u8).collect();
                let picture = row.repeat(h);
                unsafe { capturer.context.UpdateSubresource(capturer.texture(), 0, None, picture.as_ptr().cast(), (w * 4) as u32, 0) };
                if let Some(unit) = encoder.encode(&mut capturer, 0).unwrap() {
                    viewer.offer(&ReassembledFrame {
                        frame_id: n, codec: codec as u8, timestamp_us: u64::from(n) * 16_667, is_keyframe: unit.is_keyframe,
                        fec_recovered_shards: 0, payload: unit.payload.into(),
                        meta: crate::telemetry::FrameTelemetry { width: w as u16, height: h as u16, ..Default::default() },
                    });
                }
                let mut message = MSG::default();
                while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe { DispatchMessageW(&message); }
                }
                thread::sleep(Duration::from_millis(5));
            }
            let playback = viewer.playback();
            eprintln!("{codec:?} via {}: {playback:?}", encoder.pipeline_label());
            results.push((codec, playback.failed, playback.decoded));

            // A frame it can't take ends the run; it says why, waits, and plays again.
            let mut frame = ReassembledFrame {
                frame_id: 180, codec: codec as u8, timestamp_us: 180 * 16_667, is_keyframe: true, fec_recovered_shards: 0,
                payload: Vec::new().into(), meta: crate::telemetry::FrameTelemetry { width: 8, height: 8, ..Default::default() },
            };
            viewer.offer(&frame);
            thread::sleep(Duration::from_millis(500));
            assert!(viewer.playback().failed && viewer.playback().size.is_none() && !viewer.offer(&frame));
            assert_eq!(viewer.problem().as_deref(), Some("Unsupported video dimensions"));
            thread::sleep(Duration::from_secs(3));
            encoder.force_keyframe();
            for n in 200..260u32 {
                let unit = encoder.encode(&mut capturer, 0).unwrap().unwrap();
                frame = ReassembledFrame {
                    frame_id: n, timestamp_us: u64::from(n) * 16_667, is_keyframe: unit.is_keyframe, payload: unit.payload.into(),
                    meta: crate::telemetry::FrameTelemetry { width: w as u16, height: h as u16, ..Default::default() }, ..frame
                };
                viewer.offer(&frame);
                thread::sleep(Duration::from_millis(16));
            }
            let again = viewer.playback();
            eprintln!("   after an error: {} more shown, problem {:?}", again.presented - playback.presented, viewer.problem());
            assert!(!again.failed && again.size.is_some() && again.presented > playback.presented + 30 && viewer.problem().is_none());
        }
        assert!(results.iter().all(|(_, failed, decoded)| !failed && *decoded > 100), "{results:?}");
    }

    /// What lands in the window has the colours the host sent, also in 10-bit and in pieces.
    #[test]
    #[ignore]
    fn the_window_has_the_hosts_colours() {
        use crate::encoder::win::NvencD3d11Encoder;
        let _mf = MediaFoundation::start().unwrap();
        for codec in [VideoCodec::Hevc, VideoCodec::HevcMain10] {
            let mut capturer = crate::capture::win::DxgiCapturer::new(1920, 1080, None).unwrap();
            let (w, h) = (capturer.encode_width, capturer.encode_height);
            let mut encoder = NvencD3d11Encoder::new(&capturer, codec, 60, 40_000_000, crate::encoder::win::preset_p4_guid(), Default::default()).unwrap();
            // Blue, green, red, white, black and grey bars.
            let bars = [[255u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255], [0, 0, 0, 255], [90, 90, 90, 255]];
            let row: Vec<u8> = (0..w as usize).flat_map(|x| bars[x * bars.len() / w as usize]).collect();
            let picture = row.repeat(h as usize);
            let full = Piece { from: [0.0, 0.0, 1.0, 1.0], to: [0, 0, w as i32, h as i32], turn: 0 };
            for spread in [None, Some(Spread { size: (w, h), pieces: vec![full] })] {
                let window = unsafe {
                    CreateWindowExW(
                        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP | WS_VISIBLE,
                        -20_000, -20_000, 1280, 720, None, None, None, None,
                    )
                }.unwrap();
                let mut renderer = Renderer::new(window).unwrap();
                let format = Format { codec, width: w, height: h, full_range: true };
                let decoder = Decoder::new(&renderer.device, format).unwrap();
                encoder.force_keyframe();
                for n in 0..12u32 {
                    unsafe { capturer.context.UpdateSubresource(capturer.texture(), 0, None, picture.as_ptr().cast(), w * 4, 0) };
                    let unit = encoder.encode(&mut capturer, 0).unwrap().unwrap();
                    let sample = decoder.decode(&ReassembledFrame {
                        frame_id: n, codec: codec as u8, timestamp_us: u64::from(n) * 16_667, is_keyframe: unit.is_keyframe,
                        fec_recovered_shards: 0, payload: unit.payload.into(), meta: Default::default(),
                    }).unwrap().unwrap();
                    renderer.present(&sample, format, 0, spread.clone()).unwrap();
                    thread::sleep(Duration::from_millis(20));
                }
                let seen: Vec<[i32; 3]> = unsafe {
                    let shown: ID3D11Texture2D = renderer.swap_chain.GetBuffer(0).unwrap();
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    shown.GetDesc(&mut desc);
                    let staging = crate::capture::win::create_capture_texture(&renderer.device, desc.Width, desc.Height, true, desc.Format).unwrap();
                    renderer.context.CopyResource(&staging, &shown);
                    let mut mapped = Default::default();
                    renderer.context.Map(&staging, 0, windows::Win32::Graphics::Direct3D11::D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
                    eprintln!("{codec:?} pieces={} drawn as {:?}", spread.is_some(), desc.Format);
                    (0..bars.len()).map(|bar| {
                        let x = (bar * 2 + 1) * w as usize / (bars.len() * 2);
                        let pixel = (mapped.pData as *const u8).add(h as usize / 2 * mapped.RowPitch as usize + x * 4).cast::<u32>().read_unaligned();
                        if desc.Format == DXGI_FORMAT_R10G10B10A2_UNORM {
                            [pixel >> 22 & 255, pixel >> 12 & 255, pixel >> 2 & 255].map(|value| value as i32)
                        } else {
                            [pixel & 255, pixel >> 8 & 255, pixel >> 16 & 255].map(|value| value as i32)
                        }
                    }).collect()
                };
                eprintln!("   blue, green, red of each bar: {seen:?}");
                for (bar, seen) in bars.iter().zip(&seen) {
                    assert!((0..3).all(|i| (i32::from(bar[i]) - seen[i]).abs() <= 5), "{codec:?}: sent {bar:?}, got {seen:?}");
                }
                drop(renderer);
                let _ = unsafe { DestroyWindow(window) };
            }
        }
    }

    /// Picture error of NVENC's settings on a moving, detailed picture. Prints a report.
    #[test]
    #[ignore]
    fn picture_quality_of_nvenc_settings() {
        use crate::{encoder::win::NvencD3d11Encoder, nvenc::NvencSettings};
        let _mf = MediaFoundation::start().unwrap();
        let mut capturer = crate::capture::win::DxgiCapturer::new(1920, 1080, None).unwrap();
        let (w, h) = (capturer.encode_width as usize, capturer.encode_height as usize);
        // Smooth shapes with fine grain and hard edges, larger than the screen so it can pan.
        let (tw, th) = (w + 1024, h + 256);
        let mut seed = 7u32;
        let texture: Vec<u8> = (0..tw * th).flat_map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let (x, y) = ((i % tw) as f32, (i / tw) as f32);
            let shape = (x / 47.0).sin() * 45.0 + (y / 31.0).cos() * 35.0 + ((x + y) / 9.0).sin() * 14.0;
            let edge = if (x as usize / 90 + y as usize / 70) % 5 == 0 { 55.0 } else { 0.0 };
            let tone = 105.0 + shape + edge + (seed >> 27) as f32 * 1.6;
            [(tone * 0.8) as u8, tone as u8, (tone * 1.05).min(255.0) as u8, 255]
        }).collect();
        let base = NvencSettings::default();
        let settings = [
            ("as now", base),
            ("P5", NvencSettings { preset: 5, ..base }),
            ("buffer 2 frames", NvencSettings { vbv_frames: 2, ..base }),
            ("refresh every 6 s", NvencSettings { refresh_period: 360, ..base }),
            ("refresh every 10 s", NvencSettings { refresh_period: 600, ..base }),
        ];
        for mbps in [10, 25] {
            for (name, settings) in settings {
                let mut encoder = NvencD3d11Encoder::new(&capturer, VideoCodec::Hevc, 60, mbps * 1_000_000,
                    if settings.preset == 5 { mini_nvcodec::guids::NV_ENC_PRESET_P5_GUID } else { crate::encoder::win::preset_p4_guid() }, settings).unwrap();
                let decoder = Decoder::new(&capturer.device, Format { codec: VideoCodec::Hevc, width: w as u32, height: h as u32, full_range: true }).unwrap();
                let (mut error, mut compared, mut bytes, mut largest, mut time) = (0.0, 0, 0, 0, Duration::ZERO);
                for n in 0..240u32 {
                    let at = (n as usize * 4) + (n as usize) * tw;
                    unsafe { capturer.context.UpdateSubresource(capturer.texture(), 0, None, texture[at * 4..].as_ptr().cast(), (tw * 4) as u32, 0) };
                    let started = Instant::now();
                    let unit = encoder.encode(&mut capturer, 0).unwrap().unwrap();
                    time += started.elapsed();
                    if n >= 60 {
                        bytes += unit.payload.len();
                        largest = largest.max(unit.payload.len());
                    }
                    let sample = decoder.decode(&ReassembledFrame {
                        frame_id: n, codec: VideoCodec::Hevc as u8, timestamp_us: u64::from(n) * 16_667, is_keyframe: unit.is_keyframe,
                        fec_recovered_shards: 0, payload: unit.payload.into(), meta: Default::default(),
                    }).unwrap().unwrap();
                    if n >= 60 && n % 15 == 7 {
                        let picture: Vec<u8> = (0..h).flat_map(|y| &texture[(at + y * tw) * 4..][..w * 4]).copied().collect();
                        let mut expected = Vec::new();
                        crate::encoder::bgra_to_nv12(&picture, w, h, &mut expected);
                        let seen = read_nv12(&capturer.device, &sample, w, h);
                        error += (0..w * h).map(|i| f64::from(seen[i].abs_diff(expected[i])).powi(2)).sum::<f64>() / (w * h) as f64;
                        compared += 1;
                    }
                }
                eprintln!("{mbps:>2} Mbps {name:<18} {:.2} dB, {:.1} Mbps, largest frame {:.1}x, {:.1} ms each",
                    10.0 * (255.0f64.powi(2) / (error / f64::from(compared))).log10(),
                    bytes as f64 * 8.0 * 60.0 / 180.0 / 1e6, largest as f64 * 180.0 / bytes as f64, time.as_secs_f64() * 1000.0 / 240.0);
            }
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
    let mut cadence = Cadence::default();
    // The stream's frame interval stands in for the refresh: presents wait on the swap chain.
    let mut interval_us = 16_667i64;
    let mut previous_sent = None;
    let mut behind;
    // Hardware decoder restarts since the last shown frame; WebCodecs takes over after this.
    const MAX_RESTARTS: u32 = 3;
    let mut restarts = 0u32;
    loop {
        let ((frame, arrival), sharpness, spread) = {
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
            playout.smoothest = SMOOTHEST.load(std::sync::atomic::Ordering::Relaxed);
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
            // Late frames go on consecutive refreshes; `cadence` drops one now and then to
            // catch up, and then it is decoded for its references only.
            let newer_due = guard.frames.front().is_some_and(|(f, _)| playout.wait(f.timestamp_us, delay).is_none());
            let lag = playout.lag_us(item.0.timestamp_us, delay);
            behind = cadence.drop_late(lag, interval_us, newer_due);
            interval_us = frame_interval(interval_us, previous_sent, item.0.timestamp_us);
            previous_sent = Some(item.0.timestamp_us);
            if !behind {
                guard.playback.wait_us += item.1.elapsed().as_micros() as u64;
            }
            (item, guard.sharpness, guard.spread.clone())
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
                    input.0.lock().unwrap_or_else(|e| e.into_inner()).playback.needs_keyframe = true;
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
        let Some((_, active)) = decoder.as_mut() else { continue };
        let Some(sample) = active.decode(&frame).map_err(|e| e.to_string())? else {
            if stalled_since.elapsed() >= Duration::from_secs(2) {
                restarts += 1;
                if restarts > MAX_RESTARTS {
                    return Err("Hardware decoder produced no output".into());
                }
                // A wedged decoder recovers from a fresh instance and the next keyframe.
                tracing::info!(restarts, "Restarting the hardware video decoder");
                decoder = None;
                decode_stalled = None;
                input.0.lock().unwrap_or_else(|e| e.into_inner()).playback.needs_keyframe = true;
            }
            continue;
        };
        decode_stalled = None;
        let decode_us = started.elapsed().as_micros() as u64;
        crate::capture::record_decode_latency_us(decode_us.min(u64::from(u32::MAX)) as u32);
        if behind {
            input.0.lock().unwrap_or_else(|e| e.into_inner()).playback.decoded += 1;
            continue;
        }
        let render_started = Instant::now();
        let displayed = output.present(&sample, format, sharpness, spread)?;
        let render_submit_us = render_started.elapsed().as_micros() as u64;
        let mut state = input.0.lock().unwrap_or_else(|e| e.into_inner());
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

/// Whether this PC's graphics card decodes AV1 for the built-in player. Windows gets its AV1
/// decoder from the Store, so a card that can may still have none.
pub fn plays_av1() -> bool {
    static PLAYS: OnceLock<bool> = OnceLock::new();
    *PLAYS.get_or_init(|| {
        let format = Format { codec: VideoCodec::Av1, width: 1920, height: 1080, full_range: true };
        let tried = MediaFoundation::start().and_then(|_mf| {
            let (device, _) = video_device()?;
            Decoder::new(&device, format).map(drop)
        });
        tracing::info!(problem = tried.as_ref().err().map(tracing::field::display), "AV1 in the built-in player");
        tried.is_ok()
    })
}

/// The graphics card's device, able to decode video.
fn video_device() -> windows_core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    unsafe {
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
    }
    match (device, context) {
        (Some(device), Some(context)) => {
            unsafe {
                let _ = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            }
            Ok((device, context))
        }
        _ => Err(windows_core::Error::from_hresult(E_POINTER)),
    }
}

/// The player's decoder without a window, for the benchmark.
pub(crate) struct BenchmarkPlayer {
    decoder: Decoder,
    _device: ID3D11Device,
    // Last, so Media Foundation is still there while the others close.
    _media: MediaFoundation,
}

impl BenchmarkPlayer {
    pub(crate) fn new(codec: VideoCodec, (width, height): (u32, u32)) -> Result<Self, String> {
        let open = || {
            let media = MediaFoundation::start()?;
            let (device, _) = video_device()?;
            let decoder = Decoder::new(&device, Format { codec, width, height, full_range: true })?;
            Ok(Self { decoder, _device: device, _media: media })
        };
        open().map_err(|error: windows_core::Error| error.to_string())
    }

    /// The pictures that came out, by number: this one, or none yet.
    pub(crate) fn decode(&mut self, frame: &ReassembledFrame) -> Result<Vec<u32>, String> {
        let picture = self.decoder.decode(frame).map_err(|error| error.to_string())?;
        Ok(picture.map(|_| frame.frame_id).into_iter().collect())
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
            let manager = manager.ok_or_else(|| windows_core::Error::from_hresult(E_POINTER))?;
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
            // Before it has seen the stream, the H.265 decoder offers 8-bit output only. It reports a
            // stream change at the first 10-bit keyframe, and `drain` picks the right output then.
            if Self::select_output(&transform, output_type).is_err() {
                transform.SetOutputType(0, &transform.GetOutputAvailableType(0, 0)?, 0)?;
            }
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
    /// The whole picture, and what takes each piece of it to the window.
    pieces: Option<(ID3D11Texture2D, ID3D11RenderTargetView, Vec<VideoScaler>)>,
    spread: Option<Spread>,
    cas_shaders: Option<cas::Shaders>,
    cas_pass: Option<cas::Pass>,
}

impl Renderer {
    fn new(hwnd: HWND) -> windows_core::Result<Self> {
        unsafe {
            let (device, context) = video_device()?;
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
                pieces: None,
                spread: None,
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
        spread: Option<Spread>,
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
                || self.spread != spread
            {
                self.converter = None;
                self.pieces = None;
                self.spread = spread;
                let (width, height) = self.spread.as_ref().map_or((format.width, format.height), |spread| spread.size);
                self.cas_pass = None;
                self.context.ClearState();
                let preferred_format = if format.codec == VideoCodec::HevcMain10 && self.spread.is_none() {
                    DXGI_FORMAT_R10G10B10A2_UNORM
                } else {
                    DXGI_FORMAT_B8G8R8A8_UNORM
                };
                if let Err(err) = self.swap_chain.ResizeBuffers(
                    2,
                    width,
                    height,
                    preferred_format,
                    self.flags,
                ) {
                    if preferred_format != DXGI_FORMAT_B8G8R8A8_UNORM {
                        tracing::debug!(%err, "10-bit swapchain unsupported, falling back to BGRA8");
                        self.swap_chain
                            .ResizeBuffers(
                                2,
                                width,
                                height,
                                DXGI_FORMAT_B8G8R8A8_UNORM,
                                self.flags,
                            )
                            .map_err(|e| e.to_string())?;
                    } else {
                        return Err(err.to_string());
                    }
                }
                let mut target: ID3D11Texture2D = self.swap_chain.GetBuffer(0).map_err(|e| e.to_string())?;
                if let Some(spread) = &self.spread {
                    let whole = create_bgra_texture(&self.device, format.width, format.height, false)?;
                    let mut view = None;
                    self.device.CreateRenderTargetView(&target, None, Some(&mut view)).map_err(|e| e.to_string())?;
                    let movers = spread.pieces.iter().map(|piece| {
                        let mover = VideoScaler::new(&self.device, &self.context, &target, format.width, format.height, width, height)?;
                        let edge = |at: f32, length: u32| (at.clamp(0.0, 1.0) * length as f32).round() as i32;
                        let [left, top, right, bottom] = piece.from;
                        let from = RECT { left: edge(left, format.width), top: edge(top, format.height), right: edge(right, format.width), bottom: edge(bottom, format.height) };
                        let [left, top, right, bottom] = piece.to;
                        let to = RECT { left: left.max(0), top: top.max(0), right: right.min(width as i32), bottom: bottom.min(height as i32) };
                        if from.right <= from.left || from.bottom <= from.top || to.right <= to.left || to.bottom <= to.top {
                            return Err("A piece of the picture has no size".to_string());
                        }
                        mover.place(from, to, piece.turn);
                        Ok(mover)
                    }).collect::<Result<Vec<_>, String>>()?;
                    self.pieces = Some((whole.clone(), view.ok_or("No view of the video window")?, movers));
                    target = whole;
                }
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
            let Some((_, converter, applied_sharpness)) = self.converter.as_mut() else {
                return Err("no colour converter".into());
            };
            if self.cas_pass.is_none() && *applied_sharpness != Some(sharpness) {
                converter.set_sharpness(sharpness);
                *applied_sharpness = Some(sharpness);
            }
            converter.scale_slice(&texture, slice)?;
            if let (Some(pass), Some(shaders)) = (&mut self.cas_pass, &self.cas_shaders) {
                pass.draw(&self.context, shaders, sharpness);
            }
            if let Some((whole, view, movers)) = &self.pieces {
                self.context.ClearRenderTargetView(view, &[0.0, 0.0, 0.0, 1.0]);
                for mover in movers {
                    mover.scale(whole)?;
                }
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
