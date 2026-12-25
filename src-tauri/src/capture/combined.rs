// All of the host's screens in one picture, laid out as they are on the desktop.
use super::*;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use windows::Win32::Graphics::Direct3D11::ID3D11RenderTargetView;

/// Every decoder takes pictures up to this size.
/// shortcut: three 1440p screens side by side get 0.53 of their size, raise it for HEVC-only viewers.
const LONGEST_SIDE: f64 = 4096.0;

pub(super) struct Part {
    source: Source,
    /// Where its top left corner goes in the combined picture, and its size there.
    at: (u32, u32),
    size: (u32, u32),
    /// Its place on the desktop, counted from the top left screen edge.
    offset: (i32, i32),
}

enum Source {
    Here(Box<DxgiCapturer>),
    Away(Away),
}

type Pointer = Option<((i32, i32), Option<std::sync::Arc<crate::cursor::PointerShape>>)>;

fn pointer_of(source: &DxgiCapturer) -> Pointer {
    source.pointer_visible.then(|| (source.pointer_position, source.pointer_shape.clone()))
}

/// A screen on another graphics card than the first, as on laptops with two. Its pixels go
/// through memory, which takes a while, so its own thread fetches them.
struct Away {
    news: Arc<Mutex<News>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct News {
    pixels: Vec<u8>,
    changed: bool,
    pointer: Pointer,
    error: Option<String>,
    /// When the stream last looked. Without a viewer nobody does, and the thread rests.
    asked: Option<Instant>,
}

impl Away {
    fn start(mut source: DxgiCapturer) -> Result<Self, String> {
        let (news, stop) = (Arc::new(Mutex::new(News::default())), Arc::new(AtomicBool::new(false)));
        let (shared, stopped) = (news.clone(), stop.clone());
        let thread = std::thread::Builder::new().name("vmax-second-card".into()).spawn(move || {
            let mut pixels = Vec::new();
            while !stopped.load(Ordering::Acquire) {
                let asked = shared.lock().unwrap_or_else(|e| e.into_inner()).asked;
                if asked.is_none_or(|at| at.elapsed() > Duration::from_secs(1)) {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                // Nothing else uses this graphics device, so waiting in it holds nobody up.
                let mut result = source.capture_frame(16, false);
                let changed = matches!(result, Ok(true)) && !source.static_screen;
                if changed && let Err(error) = source.read_bgra_into(&mut pixels) {
                    result = Err(error);
                }
                let mut news = shared.lock().unwrap_or_else(|e| e.into_inner());
                news.pointer = pointer_of(&source);
                if let Err(error) = result {
                    news.error = Some(error);
                    return;
                }
                if changed {
                    std::mem::swap(&mut news.pixels, &mut pixels);
                    news.changed = true;
                }
                drop(news);
                if source.compatibility {
                    std::thread::sleep(Duration::from_millis(33));
                } else if source.duplication.is_none() && !changed {
                    // A permission prompt or the lock screen: Windows gives the screen back after it.
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }).map_err(|e| e.to_string())?;
        Ok(Self { news, stop, thread: Some(thread) })
    }
}

impl Drop for Away {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The rectangle around all screens, and how much smaller the picture of it is. No screen
/// gets bigger than it would be alone, so two of them cost about twice the bitrate and work.
fn plan(screens: &[RECT], max_width: u32, max_height: u32) -> (RECT, f64) {
    let around = screens.iter().skip(1).fold(screens[0], |a, b| RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    });
    let alone = screens.iter().map(|screen| {
        let (w, h) = ((screen.right - screen.left) as u32, (screen.bottom - screen.top) as u32);
        f64::from(fit_resolution(w, h, max_width, max_height).0) / f64::from(w.max(1))
    }).fold(1.0, f64::min);
    let longest = f64::from((around.right - around.left).max(around.bottom - around.top));
    (around, alone.min(LONGEST_SIDE / longest))
}

fn even(length: i32, scale: f64) -> u32 {
    ((f64::from(length) * scale).round() as u32 & !1).max(64)
}

impl DxgiCapturer {
    /// The size its picture should have within these limits, to tell when to open it again.
    pub(crate) fn fitted(&self, max_width: u32, max_height: u32) -> (u32, u32) {
        if self.screens.is_empty() {
            return fit_resolution(self.native_width, self.native_height, max_width, max_height);
        }
        let (around, scale) = plan(&self.screens, max_width, max_height);
        (even(around.right - around.left, scale), even(around.bottom - around.top, scale))
    }

    pub(super) fn all_screens(max_width: u32, max_height: u32) -> Result<Self, String> {
        let displays = list_displays()?;
        if displays.is_empty() {
            return Err("Windows reports no active display.".into());
        }
        let screens: Vec<RECT> = displays.iter().map(CaptureDisplay::area).collect();
        let (around, scale) = plan(&screens, max_width, max_height);
        let mut opened: Vec<(DxgiCapturer, (u32, u32), (i32, i32))> = Vec::new();
        for (display, screen) in displays.iter().zip(&screens) {
            let size = (even(screen.right - screen.left, scale), even(screen.bottom - screen.top, scale));
            let device = opened.first().map(|(first, ..)| (first.device.clone(), first.context.clone(), first.adapter_luid));
            let source = Self::open(size.0, size.1, Some(&display.id), device)?;
            let offset = (screen.left - around.left, screen.top - around.top);
            let at = |offset: i32| (f64::from(offset) * scale).round() as u32;
            opened.push((source, (at(offset.0), at(offset.1)), offset));
        }
        let (width, height) = (even(around.right - around.left, scale), even(around.bottom - around.top, scale));
        let first = &opened[0].0;
        let work_tex = create_bgra_texture(&first.device, width, height, false)?;
        // Between screens of different sizes nothing is ever drawn.
        unsafe {
            let mut view: Option<ID3D11RenderTargetView> = None;
            first.device.CreateRenderTargetView(&work_tex, None, Some(&mut view)).map_err(|e| e.to_string())?;
            first.context.ClearRenderTargetView(view.as_ref().ok_or("No view of the combined picture")?, &[0.0, 0.0, 0.0, 1.0]);
        }
        let mut all = Self::view_of(first, work_tex);
        for (source, at, offset) in opened {
            let size = (source.encode_width, source.encode_height);
            let source = if source.device == all.device { Source::Here(Box::new(source)) } else { Source::Away(Away::start(source)?) };
            all.parts.push(Part { source, at, size, offset });
        }
        all.native_width = (around.right - around.left) as u32;
        all.native_height = (around.bottom - around.top) as u32;
        (all.encode_width, all.encode_height) = (width, height);
        all.rotation = DXGI_MODE_ROTATION_IDENTITY;
        all.desktop_bounds = around;
        all.screens = screens;
        Ok(all)
    }

    pub(super) fn capture_parts(&mut self, force_frame: bool) -> Result<bool, String> {
        let mut changed = false;
        let mut pointer: Pointer = None;
        for part in &mut self.parts {
            // Rounding may leave a screen a pixel past the edge.
            let width = part.size.0.min(self.encode_width.saturating_sub(part.at.0));
            let height = part.size.1.min(self.encode_height.saturating_sub(part.at.1));
            let area = |(left, top): (u32, u32)| D3D11_BOX { left, top, front: 0, right: left + width, bottom: top + height, back: 1 };
            let there = match &mut part.source {
                Source::Here(source) => {
                    let captured = source.capture_frame(0, false)?;
                    self.capture_discontinuity |= source.take_capture_discontinuity();
                    if captured && !source.static_screen {
                        changed = true;
                        unsafe {
                            self.context.CopySubresourceRegion(&self.work_tex, 0, part.at.0, part.at.1, 0, &source.work_tex, 0, Some(&area((0, 0))));
                        }
                    }
                    self.has_valid_frame |= source.has_valid_frame;
                    pointer_of(source)
                }
                Source::Away(away) => {
                    let mut news = away.news.lock().unwrap_or_else(|e| e.into_inner());
                    news.asked = Some(Instant::now());
                    if let Some(error) = news.error.take() {
                        return Err(error);
                    }
                    if std::mem::take(&mut news.changed) {
                        changed = true;
                        unsafe {
                            self.context.UpdateSubresource(&self.work_tex, 0, Some(&area(part.at)), news.pixels.as_ptr().cast(), part.size.0 * 4, 0);
                        }
                    }
                    news.pointer.clone()
                }
            };
            if let Some(((x, y), shape)) = there {
                pointer = Some(((x + part.offset.0, y + part.offset.1), shape));
            }
        }
        let before = (self.pointer_position, self.pointer_visible);
        self.pointer_visible = pointer.is_some();
        if let Some((position, shape)) = pointer {
            self.pointer_position = position;
            self.pointer_shape = shape;
        }
        let moved = before != (self.pointer_position, self.pointer_visible);
        if !changed && !(moved && self.pointer_overlay && self.has_valid_frame) {
            return Ok(self.should_emit_static_frame(force_frame));
        }
        self.static_screen = !changed;
        self.refinement_frames_left = 2;
        self.last_picture = Instant::now();
        Ok(self.has_valid_frame)
    }

    pub(super) fn each_part(&mut self, change: impl Fn(&mut DxgiCapturer)) {
        for part in &mut self.parts {
            if let Source::Here(source) = &mut part.source {
                change(source);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_limit_holds_for_each_screen() {
        let wide = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };
        let upright = RECT { left: 2560, top: 247, right: 3640, bottom: 2167 };
        let left = RECT { left: -2560, top: 0, right: 0, bottom: 1440 };
        assert_eq!(plan(&[wide, upright], 2560, 1440), (RECT { left: 0, top: 0, right: 3640, bottom: 2167 }, 1.0));
        // At 1080p the wide screen gets three quarters, and the upright one goes along.
        assert_eq!(plan(&[wide, upright], 1920, 1080).1, 0.75);
        // Two 1440p screens are 5120 wide.
        let (around, scale) = plan(&[wide, left], 2560, 1440);
        assert_eq!((around.left, around.right, scale), (-2560, 2560, 0.8));
        assert_eq!((even(5120, scale), even(1440, scale)), (4096, 1152));
    }

    /// Real desktop, moves the mouse for a moment: what the picture shows and how long a capture takes.
    #[test]
    #[ignore = "needs a display; run with --ignored --nocapture"]
    fn live_all_screens() {
        let _screen = test_screen();
        let mut source = DxgiCapturer::new(1920, 1080, Some(ALL_SCREENS)).unwrap();
        let watch = |source: &mut DxgiCapturer, seconds: u64| {
            let (mut times, start) = (Vec::new(), Instant::now());
            while start.elapsed() < Duration::from_secs(seconds) {
                let began = Instant::now();
                if source.capture_frame(0, false).unwrap() {
                    times.push(began.elapsed());
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            times.sort();
            times
        };
        watch(&mut source, 1);
        let times = watch(&mut source, 3);
        println!("{}x{} of {}x{}, {} screens, {} pictures, median {:?}, slowest {:?}", source.encode_width, source.encode_height,
            source.native_width, source.native_height, source.parts.len(), times.len(), times.get(times.len() / 2), times.last());
        use windows::Win32::UI::WindowsAndMessaging::{CURSORINFO, GetCursorInfo, GetCursorPos, SetCursorPos};
        let mut home = Default::default();
        unsafe { GetCursorPos(&mut home).unwrap() };
        for screen in source.screens.clone() {
            let (x, y) = ((screen.left + screen.right) / 2, screen.top + 300);
            if let Err(error) = unsafe { SetCursorPos(x, y) } { println!("pointer not moved: {error}"); }
            watch(&mut source, 1);
            let hotspot = source.pointer_shape.as_ref().map_or((0, 0), |shape| (shape.hotspot_x, shape.hotspot_y));
            let seen = (source.pointer_position.0 + hotspot.0 + source.desktop_bounds.left, source.pointer_position.1 + hotspot.1 + source.desktop_bounds.top);
            let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
            let _ = unsafe { GetCursorInfo(&mut info) };
            println!("Windows has it at {:?}, state {:?}", info.ptScreenPos, info.flags);
            println!("pointer put at {:?}, seen at {seen:?}, drawn {:?}", (x, y), source.draw_pointer());
        }
        let _ = unsafe { SetCursorPos(home.x, home.y) };
        let mut pixels = Vec::new();
        source.read_bgra_into(&mut pixels).unwrap();
        if let Ok(path) = std::env::var("SHOT") {
            let mut file = format!("P6 {} {} 255\n", source.encode_width, source.encode_height).into_bytes();
            file.extend(pixels.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]));
            std::fs::write(path, file).unwrap();
        }
        assert!(source.has_valid_frame());
    }
}
