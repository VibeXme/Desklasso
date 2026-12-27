use crate::protocol::{InputEvent, InputPacket, TouchAction};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(target_os = "windows")]
pub mod gamepad;
#[cfg(target_os = "linux")]
#[path = "input/gamepad_host_linux.rs"]
pub mod gamepad;
#[cfg(target_os = "linux")]
#[path = "input/host_linux.rs"]
pub mod host_linux;
#[cfg(target_os = "linux")]
#[path = "input/type_linux.rs"]
pub mod type_linux;
#[cfg(target_os = "linux")]
#[path = "input/cursor_linux.rs"]
mod cursor_linux;
pub mod gamepad_client;
#[cfg(target_os = "linux")]
mod gamepad_linux;
#[cfg(target_os = "windows")]
pub mod app_keys;
#[cfg(target_os = "linux")]
#[path = "input/app_keys_linux.rs"]
pub mod app_keys;
#[cfg(target_os = "windows")]
pub mod keyboard_capture;
#[cfg(target_os = "windows")]
pub mod text_focus;
#[cfg(target_os = "linux")]
#[path = "input/keyboard_grab_linux.rs"]
pub mod keyboard_grab_linux;
#[cfg(target_os = "linux")]
#[path = "input/text_focus_linux.rs"]
pub mod text_focus_linux;
pub mod touch_gamepad;
#[cfg(target_os = "windows")]
pub mod host_activity;
#[cfg(target_os = "windows")]
mod pen_windows;
pub mod turn;

/// Typed IPC input payload sent from Client frontend (`StreamViewer`) to Rust backend.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FrontendInputPayload {
    Pen {
        #[serde(rename = "xNorm")]
        x_norm: f32,
        #[serde(rename = "yNorm")]
        y_norm: f32,
        pressure: u16,
        #[serde(rename = "tiltX")]
        tilt_x: i8,
        #[serde(rename = "tiltY")]
        tilt_y: i8,
        state: u8,
    },
    MouseMoveRel {
        dx: i32,
        dy: i32,
    },
    MouseMoveAbs {
        #[serde(rename = "xNorm")]
        x_norm: f32,
        #[serde(rename = "yNorm")]
        y_norm: f32,
    },
    TouchPointer {
        #[serde(rename = "xNorm")]
        x_norm: f32,
        #[serde(rename = "yNorm")]
        y_norm: f32,
        action: TouchAction,
        #[serde(rename = "tapId")]
        tap_id: u32,
    },
    MouseButton {
        button: u8,
        pressed: bool,
    },
    MouseWheel {
        #[serde(rename = "deltaX")]
        delta_x: i16,
        #[serde(rename = "deltaY")]
        delta_y: i16,
    },
    Key {
        #[serde(rename = "scanCode")]
        scan_code: u32,
        pressed: bool,
        modifiers: u8,
    },
}

impl From<FrontendInputPayload> for InputEvent {
    fn from(value: FrontendInputPayload) -> Self {
        match value {
            FrontendInputPayload::Pen { x_norm, y_norm, pressure, tilt_x, tilt_y, state } => {
                Self::Pen { x_norm, y_norm, pressure, tilt_x, tilt_y, state }
            }
            FrontendInputPayload::MouseMoveRel { dx, dy } => Self::MouseMoveRel { dx, dy },
            FrontendInputPayload::MouseMoveAbs { x_norm, y_norm } => {
                Self::MouseMoveAbs { x_norm, y_norm }
            }
            FrontendInputPayload::TouchPointer {
                x_norm,
                y_norm,
                action,
                tap_id,
            } => Self::TouchPointer {
                x_norm,
                y_norm,
                action,
                tap_id,
            },
            FrontendInputPayload::MouseButton { button, pressed } => {
                Self::MouseButton { button, pressed }
            }
            FrontendInputPayload::MouseWheel { delta_x, delta_y } => {
                Self::MouseWheel { delta_x, delta_y }
            }
            FrontendInputPayload::Key {
                scan_code,
                pressed,
                modifiers,
            } => Self::Key {
                scan_code,
                pressed,
                modifiers,
            },
        }
    }
}

pub fn now_unix_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

pub fn build_input_packet(seq: u64, payload: FrontendInputPayload) -> InputPacket {
    InputPacket {
        seq,
        client_ts_us: now_unix_us(),
        event: payload.into(),
    }
}

/// The shared monitor: a pixel rectangle on Windows, fractions of the desktop on Linux.
#[cfg(target_os = "windows")]
pub type DesktopBounds = windows::Win32::Foundation::RECT;
#[cfg(target_os = "linux")]
pub type DesktopBounds = DesktopArea;

/// Part of the whole desktop, as fractions of its size.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesktopArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[cfg(target_os = "linux")]
impl Default for DesktopArea {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, width: 1.0, height: 1.0 }
    }
}

#[cfg(target_os = "linux")]
pub use cursor_linux::desktop_size;

/// Where a tap lands in desktop pixels, when the desktop reports its size (X11).
#[cfg(target_os = "linux")]
pub fn tapped_pixel(x_norm: f32, y_norm: f32, area: Option<DesktopArea>) -> Option<(i32, i32)> {
    let (width, height) = cursor_linux::desktop_size()?;
    Some(pixel_in(x_norm, y_norm, area.unwrap_or_default(), width, height))
}

#[cfg(target_os = "linux")]
fn pixel_in(x_norm: f32, y_norm: f32, area: DesktopArea, width: i32, height: i32) -> (i32, i32) {
    let at = |norm: f32, start: f32, size: f32, pixels: i32| {
        let fraction = (start + norm.clamp(0.0, 1.0) * size).clamp(0.0, 1.0);
        ((fraction * pixels as f32) as i32).min(pixels - 1).max(0)
    };
    (at(x_norm, area.x, area.width, width), at(y_norm, area.y, area.height, height))
}

#[cfg(target_os = "windows")]
use win32::inject_win32_input as inject_native;
#[cfg(target_os = "linux")]
use host_linux::inject as inject_native;

#[cfg(any(target_os = "windows", target_os = "linux"))]
#[derive(Default)]
pub struct HeldRemoteInputs {
    keys: std::collections::HashSet<u32>,
    buttons: std::collections::HashSet<u8>,
    /// The state of a pen that is on or near the screen.
    pen: Option<u8>,
    /// Highest sequence already applied from the unordered datagram lane, kept apart for
    /// mouse movement and each controller: a controller report must not make a mouse
    /// movement that left the viewer at the same moment look old and drop it.
    last_relative_seq: Option<u64>,
    last_gamepad_seq: [Option<u64>; 8],
    last_position_seq: Option<u64>,
    /// Last absolute viewer position, in desktop pixels.
    last_absolute: Option<(i32, i32)>,
}

/// True when the window in front belongs to an administrator process and Desklasso is not
/// one: Windows then drops injected keyboard and mouse input without reporting it.
#[cfg(target_os = "windows")]
pub fn foreground_blocks_input() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // None: the token is unreadable, which from a normal process means it is elevated.
    fn elevated(process: HANDLE) -> Option<bool> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
            let mut info = TOKEN_ELEVATION::default();
            let mut len = 0;
            let read = GetTokenInformation(
                token,
                TokenElevation,
                Some((&raw mut info).cast()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            );
            let _ = CloseHandle(token);
            read.ok()?;
            Some(info.TokenIsElevated != 0)
        }
    }
    unsafe {
        if elevated(GetCurrentProcess()) != Some(false) {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let blocked = elevated(process) != Some(false);
        let _ = CloseHandle(process);
        blocked
    }
}

/// True while a game has hidden the cursor to read raw mouse movement.
///
/// Games on LWJGL 2, such as Minecraft 1.8.9, and many older engines never hide the cursor:
/// they swap in an empty one, put it back in the middle of the window every frame and read
/// how far it moved. Treating that cursor as visible sent the viewer's absolute position,
/// which the game read as a long move away from the middle on every frame, so the camera
/// spun without stopping.
#[cfg(target_os = "windows")]
pub fn cursor_hidden() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{CURSOR_SHOWING, CURSORINFO, GetCursorInfo};
    let mut info = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetCursorInfo(&mut info) }.is_err() {
        return false;
    }
    // flags == 0 is hidden; touch "suppressed" is a different value.
    if info.flags.0 == 0 {
        return true;
    }
    info.flags.0 & CURSOR_SHOWING.0 != 0 && (info.hCursor.is_invalid() || empty_cursor::is_empty(info.hCursor))
}

/// Whether a cursor draws nothing. Windows has several cursor formats (mask only, colour plus
/// mask, alpha), so the cursor is drawn the way Windows draws it, once over black and once
/// over white, and checked for any changed pixel. Cursor handles are stable, so the answer is
/// kept for the last one.
#[cfg(target_os = "windows")]
mod empty_cursor {
    use std::sync::Mutex;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DrawIconEx, HCURSOR, HICON};

    /// Large enough for any cursor Windows draws, at any pointer size.
    const SIZE: i32 = 256;

    static LAST: Mutex<Option<(usize, bool)>> = Mutex::new(None);

    pub(super) fn is_empty(cursor: HCURSOR) -> bool {
        let key = cursor.0 as usize;
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((seen, empty)) = *last
            && seen == key
        {
            return empty;
        }
        let empty = unsafe { draws_nothing(cursor) }.unwrap_or(false);
        *last = Some((key, empty));
        empty
    }

    /// `None` when the cursor could not be drawn; it then counts as visible, as before.
    unsafe fn draws_nothing(cursor: HCURSOR) -> Option<bool> {
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return None;
            }
            let memory = CreateCompatibleDC(Some(screen));
            if memory.is_invalid() {
                ReleaseDC(None, screen);
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: SIZE,
                    biHeight: -SIZE,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let result = match CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) if !bits.is_null() => {
                    let previous = SelectObject(memory, bitmap.into());
                    let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (SIZE * SIZE * 4) as usize);
                    let mut empty = Some(true);
                    for fill in [0x00, 0xff] {
                        pixels.fill(fill);
                        if DrawIconEx(memory, 0, 0, HICON(cursor.0), 0, 0, 0, None, DI_NORMAL).is_err() {
                            empty = None;
                            break;
                        }
                        let _ = GdiFlush();
                        if !super::untouched(pixels, fill) {
                            empty = Some(false);
                            break;
                        }
                    }
                    SelectObject(memory, previous);
                    let _ = DeleteObject(bitmap.into());
                    empty
                }
                Ok(bitmap) => {
                    let _ = DeleteObject(bitmap.into());
                    None
                }
                Err(_) => None,
            };
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            result
        }
    }
}

/// True when no colour in a BGRA picture changed from `fill`. Drawing may touch the unused
/// fourth byte, so only colour is compared.
#[cfg(any(target_os = "windows", test))]
fn untouched(pixels: &[u8], fill: u8) -> bool {
    pixels.chunks_exact(4).all(|pixel| pixel[..3].iter().all(|&channel| channel == fill))
}

#[cfg(test)]
#[test]
fn an_empty_cursor_leaves_both_backgrounds_alone() {
    assert!(untouched(&[0, 0, 0, 0, 0, 0, 0, 255], 0));
    assert!(untouched(&[255, 255, 255, 0], 255));
    // One white pixel of an arrow on black, one black outline pixel on white.
    assert!(!untouched(&[0, 0, 0, 0, 255, 255, 255, 255], 0));
    assert!(!untouched(&[255, 255, 255, 255, 0, 0, 0, 255], 255));
}

/// True while a game has hidden the cursor to read raw mouse movement.
#[cfg(target_os = "linux")]
pub fn cursor_hidden() -> bool {
    cursor_linux::hidden()
}

/// Movement between two viewer positions. A jump over a quarter of the screen is a
/// new click or touch, not a mouse movement, and would spin the game camera.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn viewer_delta(previous: Option<(i32, i32)>, now: (i32, i32), size: (i32, i32)) -> Option<(i32, i32)> {
    let (dx, dy) = (now.0 - previous?.0, now.1 - previous?.1);
    ((dx, dy) != (0, 0) && dx.abs() <= size.0 / 4 && dy.abs() <= size.1 / 4).then_some((dx, dy))
}

#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
#[test]
fn hidden_cursor_turns_positions_into_movement() {
    let size = (1920, 1080);
    assert_eq!(viewer_delta(None, (10, 10), size), None);
    assert_eq!(viewer_delta(Some((10, 10)), (22, 6), size), Some((12, -4)));
    assert_eq!(viewer_delta(Some((10, 10)), (10, 10), size), None);
    assert_eq!(viewer_delta(Some((10, 10)), (900, 10), size), None);
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn taps_land_on_the_right_desktop_pixel() {
    let whole = DesktopArea::default();
    assert_eq!(pixel_in(0.5, 0.5, whole, 1920, 1080), (960, 540));
    assert_eq!(pixel_in(1.0, 1.0, whole, 1920, 1080), (1919, 1079));
    let right_screen = DesktopArea { x: 0.5, y: 0.0, width: 0.5, height: 1.0 };
    assert_eq!(pixel_in(0.0, 0.0, right_screen, 3840, 1080), (1920, 0));
}

#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
#[test]
fn controller_reports_do_not_drop_mouse_movement() {
    let mut held = HeldRemoteInputs::default();
    let pad = InputEvent::GamepadState {
        index: 0,
        buttons: 0,
        left_trigger: 0,
        right_trigger: 0,
        left_x: 0,
        left_y: 0,
        right_x: 0,
        right_y: 0,
    };
    let packet = |seq, event| InputPacket {
        seq,
        client_ts_us: 0,
        event,
    };
    // The controller report took seq 7 but overtook the mouse movement with seq 6.
    held.inject(&packet(7, pad), None);
    held.inject(&packet(6, InputEvent::MouseMoveRel { dx: 0, dy: 0 }), None);
    assert_eq!(held.last_relative_seq, Some(6));
    // A repeated movement is still applied once.
    held.inject(&packet(6, InputEvent::MouseMoveRel { dx: 0, dy: 0 }), None);
    assert_eq!(held.last_relative_seq, Some(6));
    assert_eq!(held.last_gamepad_seq[0], Some(7));
}

#[cfg(all(test, target_os = "windows"))]
#[test]
fn late_stream_release_is_not_dropped_after_newer_datagram() {
    let mut held = HeldRemoteInputs::default();
    held.buttons.insert(4);
    let packet = |seq, event| InputPacket { seq, client_ts_us: 0, event };
    held.inject(&packet(2, InputEvent::MouseMoveRel { dx: 0, dy: 0 }), None);
    held.inject(&packet(1, InputEvent::MouseButton { button: 4, pressed: false }), None);
    assert!(held.buttons.is_empty());
}

#[cfg(target_os = "windows")]
pub fn desktop_point(
    x_norm: f32,
    y_norm: f32,
    bounds: Option<windows::Win32::Foundation::RECT>,
) -> windows::Win32::Foundation::POINT {
    use windows::Win32::Foundation::POINT;
    let bounds = bounds.unwrap_or_else(win32::virtual_desktop);
    let scale = |value: f32, start: i32, end: i32| {
        start + (value.clamp(0.0, 1.0) * (end - start - 1).max(0) as f32).round() as i32
    };
    POINT {
        x: scale(x_norm, bounds.left, bounds.right),
        y: scale(y_norm, bounds.top, bounds.bottom),
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl HeldRemoteInputs {
    /// A key or mouse button is down right now.
    pub fn holding(&self) -> bool {
        !self.keys.is_empty()
            || !self.buttons.is_empty()
            || self.pen.is_some_and(|state| state & crate::protocol::PEN_CONTACT != 0)
    }

    pub fn release_all(&mut self) {
        self.release_keyboard();
        self.release_mouse();
    }

    pub(crate) fn inject_ordered_relative_motion(
        &self,
        event: &InputEvent,
        bounds: Option<DesktopBounds>,
    ) -> bool {
        // The hybrid link has already de-duplicated its separate motion lane.
        inject_native(event, bounds)
    }

    pub fn release_keyboard(&mut self) {
        for scan_code in self.keys.drain() {
            let_go(InputEvent::Key { scan_code, pressed: false, modifiers: 0 });
        }
    }

    pub fn release_mouse(&mut self) {
        if self.pen.take().is_some() {
            let_go(InputEvent::Pen { x_norm: 0.0, y_norm: 0.0, pressure: 0, tilt_x: 0, tilt_y: 0, state: 0 });
        }
        for button in self.buttons.drain() {
            let_go(InputEvent::MouseButton { button, pressed: false });
        }
    }

    pub fn inject(
        &mut self,
        packet: &InputPacket,
        bounds: Option<DesktopBounds>,
    ) -> bool {
        let event = &packet.event;
        // Only the unordered datagram lane needs this; stream transitions must never lose to a newer datagram seq.
        let last = match *event {
            InputEvent::MouseMoveRel { .. } => Some(&mut self.last_relative_seq),
            InputEvent::GamepadState { index, .. } => {
                Some(&mut self.last_gamepad_seq[usize::from(index) % 8])
            }
            _ => None,
        };
        if let Some(last) = last {
            if last.is_some_and(|last| packet.seq <= last) {
                return true;
            }
            *last = Some(packet.seq);
        }
        if matches!(
            event,
            InputEvent::MouseMoveAbs { .. } | InputEvent::TouchPointer { .. }
        ) {
            if matches!(
                event,
                InputEvent::MouseMoveAbs { .. }
                    | InputEvent::TouchPointer {
                        action: TouchAction::Drag,
                        ..
                    }
            ) && self
                .last_position_seq
                .is_some_and(|last| packet.seq <= last)
            {
                return true;
            }
            self.last_position_seq = Some(
                self.last_position_seq
                    .map_or(packet.seq, |last| last.max(packet.seq)),
            );
        }
        match *event {
            InputEvent::Pen { state, .. } => self.pen = Some(state).filter(|state| *state != 0),
            InputEvent::Key {
                scan_code, pressed, ..
            } if scan_code != 0 => {
                if pressed {
                    self.keys.insert(scan_code);
                } else {
                    self.keys.remove(&scan_code);
                }
            }
            InputEvent::MouseButton { button, pressed } if button <= 4 => {
                if pressed {
                    self.buttons.insert(button);
                } else {
                    self.buttons.remove(&button);
                }
            }
            InputEvent::TouchPointer {
                action: TouchAction::Down,
                ..
            } => {
                self.buttons.insert(0);
            }
            InputEvent::TouchPointer {
                action: TouchAction::Up,
                ..
            } => {
                if !self.buttons.remove(&0) {
                    return true;
                }
            }
            InputEvent::TouchPointer {
                action: TouchAction::Drag,
                ..
            } if !self.buttons.contains(&0) => return true,
            _ => {}
        }
        // Games that lock the mouse ignore absolute positions: send movement instead.
        #[cfg(target_os = "windows")]
        if let InputEvent::MouseMoveAbs { x_norm, y_norm } = *event {
            let area = bounds.unwrap_or_else(win32::virtual_desktop);
            let point = desktop_point(x_norm, y_norm, Some(area));
            let previous = self.last_absolute.replace((point.x, point.y));
            if !crate::service_client::is_secure_desktop_active() && cursor_hidden() {
                let size = (area.right - area.left, area.bottom - area.top);
                return viewer_delta(previous, (point.x, point.y), size).is_none_or(|(dx, dy)| {
                    inject_native(&InputEvent::MouseMoveRel { dx, dy }, bounds)
                });
            }
        }
        #[cfg(target_os = "linux")]
        if let InputEvent::MouseMoveAbs { x_norm, y_norm } = *event
            && let Some((width, height)) = cursor_linux::desktop_size()
        {
            let area = bounds.unwrap_or_default();
            let (w, h) = ((area.width * width as f32) as i32, (area.height * height as f32) as i32);
            let point = (
                ((area.x + x_norm.clamp(0.0, 1.0) * area.width) * width as f32).round() as i32,
                ((area.y + y_norm.clamp(0.0, 1.0) * area.height) * height as f32).round() as i32,
            );
            let previous = self.last_absolute.replace(point);
            if cursor_hidden() {
                return viewer_delta(previous, point, (w, h)).is_none_or(|(dx, dy)| {
                    inject_native(&InputEvent::MouseMoveRel { dx, dy }, bounds)
                });
            }
        }
        inject_native(event, bounds)
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn let_go(event: InputEvent) {
    #[cfg(test)]
    LET_GO.with_borrow_mut(|all| all.push(event));
    #[cfg(not(test))]
    inject_native(&event, None);
}

#[cfg(test)]
thread_local!(static LET_GO: std::cell::RefCell<Vec<InputEvent>> = const { std::cell::RefCell::new(Vec::new()) });

/// The host puts a fresh one in a guest's place when it leaves, however it left.
#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
#[test]
fn a_guest_that_disappears_lets_go_of_everything_it_held() {
    let mut seats = [HeldRemoteInputs::default(), HeldRemoteInputs::default()];
    seats[0].keys.extend([17, 42]);
    seats[0].buttons.extend([0, 1]);
    seats[0].pen = Some(crate::protocol::PEN_CONTACT);
    seats[1].keys.insert(30);
    seats[0] = HeldRemoteInputs::default();
    let gone = LET_GO.with_borrow_mut(std::mem::take);
    let count = |wanted: fn(&InputEvent) -> bool| gone.iter().filter(|event| wanted(event)).count();
    assert_eq!(count(|event| matches!(event, InputEvent::Key { scan_code: 17 | 42, pressed: false, .. })), 2);
    assert_eq!(count(|event| matches!(event, InputEvent::MouseButton { button: 0 | 1, pressed: false })), 2);
    assert_eq!(count(|event| matches!(event, InputEvent::Pen { state: 0, .. })), 1);
    assert_eq!(gone.len(), 5, "the other guest keeps its key");
    assert!(!seats[0].holding() && seats[1].holding());
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl Drop for HeldRemoteInputs {
    fn drop(&mut self) {
        self.release_keyboard();
        self.release_mouse();
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::desktop_point;
    use crate::protocol::{InputEvent, TouchAction};
    use std::mem::size_of;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
        MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_MOVE_NOCOALESCE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
        SendInput, VIRTUAL_KEY, VK_PAUSE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };

    const XBUTTON1: u32 = 0x0001;
    const XBUTTON2: u32 = 0x0002;
    const ABSOLUTE_MOVE: MOUSE_EVENT_FLAGS =
        MOUSE_EVENT_FLAGS(MOUSEEVENTF_MOVE.0 | MOUSEEVENTF_ABSOLUTE.0 | MOUSEEVENTF_VIRTUALDESK.0);

    pub(super) fn virtual_desktop() -> RECT {
        unsafe {
            let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
            RECT {
                left,
                top,
                right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
            }
        }
    }

    fn absolute_move(x_norm: f32, y_norm: f32, bounds: Option<RECT>) -> INPUT {
        let desktop = virtual_desktop();
        let point = desktop_point(x_norm, y_norm, bounds.or(Some(desktop)));
        let normalize = |offset: i32, size: i32| {
            ((f64::from(offset) + 0.5) * 65536.0 / f64::from(size.max(1))).clamp(0.0, 65535.0)
                as i32
        };
        mouse_input(
            normalize(point.x - desktop.left, desktop.right - desktop.left),
            normalize(point.y - desktop.top, desktop.bottom - desktop.top),
            0,
            ABSOLUTE_MOVE,
        )
    }

    fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: mouse_data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn submit(inputs: &[INPUT]) -> bool {
        unsafe { SendInput(inputs, size_of::<INPUT>() as i32) as usize == inputs.len() }
    }

    fn send_mouse(dx: i32, dy: i32, mouse_data: u32, flags: MOUSE_EVENT_FLAGS) -> bool {
        submit(&[mouse_input(dx, dy, mouse_data, flags)])
    }

    fn key_input(scan_code: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: if flags.contains(KEYEVENTF_SCANCODE) || flags.contains(KEYEVENTF_UNICODE) { VIRTUAL_KEY(0) } else { VK_PAUSE },
                    wScan: scan_code,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    pub(super) fn inject_win32_input(event: &InputEvent, bounds: Option<RECT>) -> bool {
        if crate::service_client::is_secure_desktop_active()
            && let Some(ok) = crate::service_client::inject_input(event, bounds)
        {
            return ok;
        }
        match *event {
            InputEvent::Pen { .. } => super::pen_windows::inject(event, bounds),
            // Without NOCOALESCE Windows merges moves that queue up and a game that reads
            // the cursor sees uneven steps.
            InputEvent::MouseMoveRel { dx, dy } => {
                send_mouse(dx, dy, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_MOVE_NOCOALESCE)
            }
            InputEvent::MouseMoveAbs { x_norm, y_norm } => {
                submit(&[absolute_move(x_norm, y_norm, bounds)])
            }
            InputEvent::TouchPointer {
                x_norm,
                y_norm,
                action,
                ..
            } => {
                let (first, release) = match action {
                    TouchAction::Tap => (MOUSEEVENTF_LEFTDOWN, Some(MOUSEEVENTF_LEFTUP)),
                    TouchAction::Down => (MOUSEEVENTF_LEFTDOWN, None),
                    TouchAction::Up => (MOUSEEVENTF_LEFTUP, None),
                    TouchAction::Context => (MOUSEEVENTF_RIGHTDOWN, Some(MOUSEEVENTF_RIGHTUP)),
                    TouchAction::Drag => (MOUSE_EVENT_FLAGS::default(), None),
                };
                let input = [
                    absolute_move(x_norm, y_norm, bounds),
                    mouse_input(0, 0, 0, first),
                    mouse_input(0, 0, 0, release.unwrap_or_default()),
                ];
                let len = if release.is_some() {
                    3
                } else if action == TouchAction::Drag {
                    1
                } else {
                    2
                };
                submit(&input[..len])
            }
            InputEvent::Unicode { codepoint } => {
                let Some(character) = char::from_u32(codepoint) else {
                    return true;
                };
                let mut utf16 = [0; 2];
                let mut keys = [INPUT::default(); 4];
                let units = character.encode_utf16(&mut utf16);
                for (index, &mut unit) in units.iter_mut().enumerate() {
                    keys[index * 2] = key_input(unit, KEYEVENTF_UNICODE);
                    keys[index * 2 + 1] = key_input(unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
                }
                submit(&keys[..units.len() * 2])
            }
            InputEvent::MouseButton { button, pressed } => {
                let (flags, data) = match (button, pressed) {
                    (0, true) => (MOUSEEVENTF_LEFTDOWN, 0),
                    (0, false) => (MOUSEEVENTF_LEFTUP, 0),
                    (1, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                    (1, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                    (2, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
                    (2, false) => (MOUSEEVENTF_RIGHTUP, 0),
                    (3, true) => (MOUSEEVENTF_XDOWN, XBUTTON1),
                    (3, false) => (MOUSEEVENTF_XUP, XBUTTON1),
                    (4, true) => (MOUSEEVENTF_XDOWN, XBUTTON2),
                    (4, false) => (MOUSEEVENTF_XUP, XBUTTON2),
                    _ => return true,
                };
                send_mouse(0, 0, data, flags)
            }
            InputEvent::MouseWheel { delta_x, delta_y } => {
                let vertical =
                    delta_y == 0 || send_mouse(0, 0, (-i32::from(delta_y)) as u32, MOUSEEVENTF_WHEEL);
                let horizontal =
                    delta_x == 0 || send_mouse(0, 0, (delta_x as i32) as u32, MOUSEEVENTF_HWHEEL);
                vertical && horizontal
            }
            InputEvent::Key {
                scan_code,
                pressed,
                modifiers: _,
            } => {
                if scan_code == 0 {
                    return true;
                }
                // Bit 8 (0xE0xx) signals an extended AT/PS2 scan code (e.g., arrows, RAlt, RCtrl, Insert/Delete).
                // Num Lock is the odd one: keyboards report it as extended, Windows only injects it as plain.
                let is_extended = (scan_code & 0xFF00) == 0xE000 && scan_code != 0xE045;
                let hw_scan = (scan_code & 0xFF) as u16;
                let mut flags: KEYBD_EVENT_FLAGS = KEYEVENTF_SCANCODE;
                if scan_code == 0x45 {
                    // Pause has no single scan code of its own.
                    flags = KEYBD_EVENT_FLAGS(0);
                }
                if is_extended {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                if !pressed {
                    flags |= KEYEVENTF_KEYUP;
                }
                submit(&[key_input(hw_scan, flags)])
            }
            InputEvent::GamepadState { .. } => true,
        }
    }
}

/// What an overlay key asks for: Ctrl+Shift+O the overlay itself, F6 its performance line, F7 its
/// voices, F8 everything. Ctrl+Shift+Backspace takes control back from every guest, Ctrl+Shift+F9
/// mutes the microphone. `held` has a bit for each Ctrl, Shift and Alt, and for each of these keys.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn overlay_key(held: &std::sync::atomic::AtomicU16, scan: u32, pressed: bool) -> Option<&'static str> {
    use std::sync::atomic::Ordering;
    let (bit, asks) = match scan {
        0x1d => (1, None),
        0xe01d => (2, None),
        0x2a => (4, None),
        0x36 => (8, None),
        0x38 => (16, None),
        0xe038 => (32, None),
        0x18 => (64, Some("open")),
        0x40 => (128, Some("stats")),
        0x41 => (256, Some("voice")),
        0x42 => (512, Some("all")),
        0x0e => (1024, Some(TAKE_BACK)),
        0x43 => (2048, Some("mute")),
        _ => return None,
    };
    let before = if pressed { held.fetch_or(bit, Ordering::Relaxed) } else { held.fetch_and(!bit, Ordering::Relaxed) };
    let combined = if bit == 64 || bit >= 1024 { before & 3 != 0 && before & 12 != 0 } else { before & 63 == 0 };
    asks.filter(|_| pressed && before & bit == 0 && combined)
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
const TAKE_BACK: &str = "take-back";

/// Does what `overlay_key` found. Taking control back does not wait for the page.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn app_key(app: &tauri::AppHandle, key: &'static str) {
    use tauri::Emitter;
    if key == TAKE_BACK {
        crate::commands::take_input_back(app.clone());
    } else {
        let _ = app.emit("vmax://overlay-key", key);
    }
}

#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
#[test]
fn overlay_keys_count_once_per_press() {
    let held = std::sync::atomic::AtomicU16::new(0);
    assert_eq!(overlay_key(&held, 0x18, true), None);
    overlay_key(&held, 0x18, false);
    assert_eq!(overlay_key(&held, 0x41, true), Some("voice"));
    assert_eq!(overlay_key(&held, 0x41, true), None, "held down, or heard twice");
    overlay_key(&held, 0x41, false);
    overlay_key(&held, 0x38, true);
    assert_eq!(overlay_key(&held, 0x42, true), None, "Alt+F8 resizes windows on Linux");
    overlay_key(&held, 0x42, false);
    overlay_key(&held, 0x38, false);
    overlay_key(&held, 0x1d, true);
    overlay_key(&held, 0x36, true);
    assert_eq!(overlay_key(&held, 0x42, true), None, "Ctrl+Shift+F8 is another program's");
    assert_eq!(overlay_key(&held, 0x18, true), Some("open"));
    assert_eq!(overlay_key(&held, 0x18, true), None);
    overlay_key(&held, 0x18, false);
    assert_eq!(overlay_key(&held, 0x18, true), Some("open"));
    assert_eq!(overlay_key(&held, 0x0e, true), Some(TAKE_BACK));
    assert_eq!(overlay_key(&held, 0x43, true), Some("mute"));
    overlay_key(&held, 0x43, false);
    overlay_key(&held, 0x0e, false);
    overlay_key(&held, 0x36, false);
    assert_eq!(overlay_key(&held, 0x0e, true), None, "Ctrl+Backspace deletes a word");
    assert_eq!(overlay_key(&held, 0x43, true), None, "F9 alone belongs to the game");
}
