use super::FrontendInputPayload;
use std::{
    cell::RefCell,
    collections::HashSet,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::{
            CallNextHookEx, GetForegroundWindow, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
            LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE, PeekMessageW,
            PostQuitMessage, PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx,
            WH_KEYBOARD_LL, WM_QUIT, WM_TIMER, WM_USER,
        },
    },
    core::PCWSTR,
};

/// The hook's own thread, by capture id and thread id. Windows quietly removes a
/// low-level hook whose thread is slow to answer, and the app's UI thread can be busy
/// for that long; then Alt+Tab and Win reach this PC instead of the host. A thread that
/// does nothing else always answers in time.
static HOOK_THREAD: std::sync::Mutex<Option<(u32, u32)>> = std::sync::Mutex::new(None);

/// How often the hook is set again. Windows drops a slow hook without a word, and a hook another
/// program sets later sees the keys first; either way Alt+Tab would stay on this PC.
const REHOOK_MS: u32 = 2_000;
const ESCAPE: u32 = 0x01;
/// A second Esc press within this time gives mouse and keyboard back to this PC.
const DOUBLE_ESCAPE: Duration = Duration::from_millis(400);

/// The page knows this text and keeps quiet about it.
const NOT_IN_FRONT: &str = "The stream window is not in front";

pub enum CaptureEvent {
    Key(FrontendInputPayload),
    ToggleOverlay,
    NextScreen,
    /// Capture ended; true when the user asked for it.
    Released(bool),
}

struct Capture {
    id: u32,
    hook: HHOOK,
    hwnd: HWND,
    shortcut: (u32, u8),
    last_escape: Option<Instant>,
    held: HashSet<u32>,
    by_user: bool,
    sender: mpsc::UnboundedSender<CaptureEvent>,
}

thread_local! {
    static CAPTURE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

fn modifier(scan: u32) -> u8 {
    match scan {
        0x2a | 0x36 => 1,
        0x1d | 0xe01d => 2,
        0x38 | 0xe038 => 4,
        0xe05b | 0xe05c => 8,
        _ => 0,
    }
}

enum Action {
    Forward,
    PassThrough,
    Release,
}

impl Capture {
    fn key(&mut self, code: u32, pressed: bool, now: Instant) -> Action {
        let modifiers = self
            .held
            .iter()
            .fold(0, |mask, &scan| mask | modifier(scan));
        if pressed && (code, modifiers) == self.shortcut {
            return Action::Release;
        }
        // A single Esc belongs to the game. Auto-repeat of a held Esc is not a second press.
        if pressed && !self.held.contains(&code) {
            let previous = self.last_escape.take();
            if code == ESCAPE && modifiers == 0 {
                if previous.is_some_and(|at| now.duration_since(at) <= DOUBLE_ESCAPE) {
                    return Action::Release;
                }
                self.last_escape = Some(now);
            }
        }
        // Ctrl+Shift+M opens the stream overlay even while keys go to the host.
        if pressed && code == 0x32 && modifiers == 3 {
            let _ = self.sender.send(CaptureEvent::ToggleOverlay);
            return Action::Forward;
        }
        // Ctrl+Shift+O turns the game overlay on and off; see `app_keys`.
        if pressed && code == 0x18 && modifiers == 3 {
            return Action::Forward;
        }
        // Ctrl+Shift+D shows the host's next screen.
        if pressed && code == 0x20 && modifiers == 3 {
            let _ = self.sender.send(CaptureEvent::NextScreen);
            return Action::Forward;
        }
        if pressed {
            self.held.insert(code);
        } else if !self.held.remove(&code) {
            // Pressed before capture began: the page sent the press, so it sends the release.
            return Action::PassThrough;
        }
        let _ = self
            .sender
            .send(CaptureEvent::Key(FrontendInputPayload::Key {
                scan_code: code,
                pressed,
                modifiers: 0,
            }));
        Action::Forward
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWindowsHookEx(self.hook) };
        for scan_code in self.held.drain() {
            let _ = self
                .sender
                .send(CaptureEvent::Key(FrontendInputPayload::Key {
                    scan_code,
                    pressed: false,
                    modifiers: 0,
                }));
        }
        let _ = self.sender.send(CaptureEvent::Released(self.by_user));
    }
}

fn set_hook() -> windows::core::Result<HHOOK> {
    unsafe {
        let module = GetModuleHandleW(PCWSTR::null())?;
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_event), Some(HINSTANCE(module.0)), 0)
    }
}

pub fn stop(id: u32) {
    let mut current = HOOK_THREAD.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((active, thread)) = *current
        && active == id
    {
        *current = None;
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

pub fn start(
    id: u32,
    hwnd: HWND,
    shortcut: (u32, u8),
    sender: mpsc::UnboundedSender<CaptureEvent>,
) -> Result<(), String> {
    let (scan, mask) = shortcut;
    if !matches!(scan, 1..=0x7f | 0xe001..=0xe07f)
        || modifier(scan) != 0
        || mask & !7 != 0
        || mask.count_ones() < 2
    {
        return Err("Use two modifiers and a regular key to release capture".into());
    }
    let mut current = HOOK_THREAD.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((_, thread)) = current.take() {
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
    // The page asks again and again, also while another window is in front.
    if unsafe { GetForegroundWindow() } != hwnd {
        return Err(NOT_IN_FRONT.into());
    }
    let window = hwnd.0 as usize;
    let (ready, started) = std::sync::mpsc::channel::<Result<u32, String>>();
    std::thread::Builder::new()
        .name("vmax-keyboard-capture".into())
        .spawn(move || {
            let mut message = MSG::default();
            // Gives this thread a message queue before anyone posts to it.
            let _ = unsafe { PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE) };
            let hook = match set_hook() {
                Ok(hook) => hook,
                Err(error) => {
                    let _ = ready.send(Err(error.to_string()));
                    return;
                }
            };
            CAPTURE.with_borrow_mut(|capture| {
                *capture = Some(Capture {
                    id,
                    hook,
                    hwnd: HWND(window as *mut _),
                    shortcut,
                    last_escape: None,
                    held: HashSet::new(),
                    by_user: false,
                    sender,
                });
            });
            let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
            // The hook runs inside this wait.
            unsafe { SetTimer(None, 0, REHOOK_MS, None) };
            while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
                if message.message == WM_TIMER && let Ok(hook) = set_hook() {
                    CAPTURE.with_borrow_mut(|capture| {
                        let old = match capture {
                            Some(capture) => std::mem::replace(&mut capture.hook, hook),
                            None => hook,
                        };
                        let _ = unsafe { UnhookWindowsHookEx(old) };
                    });
                }
            }
            // Unhooks and releases any key still held on the host.
            CAPTURE.with_borrow_mut(|capture| {
                capture.take();
            });
            // A later stop must not post to a thread id that Windows has handed out again.
            let mut current = HOOK_THREAD.lock().unwrap_or_else(|error| error.into_inner());
            if *current == Some((id, unsafe { GetCurrentThreadId() })) {
                *current = None;
            }
        })
        .map_err(|error| error.to_string())?;
    let thread = started
        .recv()
        .map_err(|_| "Keyboard capture did not start".to_string())??;
    *current = Some((id, thread));
    Ok(())
}

pub(super) fn scan_code(scan: u32, extended: bool) -> u32 {
    let scan = scan & 0xff;
    // Windows flags Right Shift as extended, but its scan code has no E0 prefix.
    if extended && scan != 0x36 { 0xe000 | scan } else { scan }
}

#[cfg(test)]
#[test]
fn right_shift_is_not_an_extended_key() {
    assert_eq!(scan_code(0x36, true), 0x36);
    assert_eq!(scan_code(0x38, true), 0xe038);
    assert_eq!(scan_code(0x1d, false), 0x1d);
}

unsafe extern "system" fn keyboard_event(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if !event.flags.contains(LLKHF_INJECTED) && event.scanCode != 0 {
            let swallowed = CAPTURE.with_borrow_mut(|slot| {
                let Some(capture) = slot.as_mut() else {
                    return false;
                };
                if unsafe { GetForegroundWindow() } != capture.hwnd || capture.sender.is_closed() {
                    slot.take();
                    unsafe { PostQuitMessage(0) };
                    return false;
                }
                let scan = scan_code(event.scanCode, event.flags.contains(LLKHF_EXTENDED));
                super::app_keys::note(scan, !event.flags.contains(LLKHF_UP));
                match capture.key(
                    scan,
                    !event.flags.contains(LLKHF_UP),
                    Instant::now(),
                ) {
                    Action::Forward => true,
                    Action::PassThrough => false,
                    Action::Release => {
                        capture.by_user = true;
                        slot.take();
                        unsafe { PostQuitMessage(0) };
                        true
                    }
                }
            });
            if swallowed {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
#[test]
fn keys_held_before_capture_are_released_by_the_page() {
    let (sender, mut events) = mpsc::unbounded_channel();
    let mut capture = Capture {
        id: 1,
        hook: HHOOK::default(),
        hwnd: HWND::default(),
        shortcut: (0x58, 6),
        last_escape: None,
        held: HashSet::new(),
        by_user: false,
        sender,
    };
    let now = Instant::now();
    assert!(matches!(capture.key(0x11, false, now), Action::PassThrough));
    assert!(matches!(capture.key(0x11, true, now), Action::Forward));
    assert!(matches!(capture.key(0x11, false, now), Action::Forward));
    assert!(matches!(capture.key(0x1d, true, now), Action::Forward));
    assert!(matches!(capture.key(0x38, true, now), Action::Forward));
    assert!(matches!(capture.key(0x58, true, now), Action::Release));
    assert!(matches!(events.try_recv(), Ok(CaptureEvent::Key(_))));
    capture.held.clear();
    assert!(matches!(capture.key(0x1d, true, now), Action::Forward));
    assert!(matches!(capture.key(0x2a, true, now), Action::Forward));
    assert!(matches!(capture.key(0x32, true, now), Action::Forward));
    while let Ok(event) = events.try_recv() {
        if matches!(event, CaptureEvent::ToggleOverlay) { return; }
    }
    panic!("Ctrl+Shift+M did not toggle the overlay");
}

#[cfg(test)]
#[test]
fn only_a_quick_second_escape_releases_capture() {
    let (sender, _events) = mpsc::unbounded_channel();
    let mut capture = Capture {
        id: 1,
        hook: HHOOK::default(),
        hwnd: HWND::default(),
        shortcut: (0x58, 6),
        last_escape: None,
        held: HashSet::new(),
        by_user: false,
        sender,
    };
    let start = Instant::now();
    let mut press = |code, pressed, ms| capture.key(code, pressed, start + Duration::from_millis(ms));
    // Held down with auto-repeat, then a slow second press: both go to the game.
    for ms in [0, 250, 280, 310] {
        assert!(matches!(press(ESCAPE, true, ms), Action::Forward));
    }
    press(ESCAPE, false, 320);
    assert!(matches!(press(ESCAPE, true, 800), Action::Forward));
    press(ESCAPE, false, 820);
    // Another key in between is not a double press.
    press(0x11, true, 850);
    press(0x11, false, 860);
    assert!(matches!(press(ESCAPE, true, 900), Action::Forward));
    press(ESCAPE, false, 920);
    assert!(matches!(press(ESCAPE, true, 1100), Action::Release));
}
