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
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CallNextHookEx, GetForegroundWindow, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED,
            LLKHF_INJECTED, LLKHF_UP, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
        },
    },
    core::PCWSTR,
};

const ESCAPE: u32 = 0x01;
/// A second Esc press within this time gives mouse and keyboard back to this PC.
const DOUBLE_ESCAPE: Duration = Duration::from_millis(400);

pub enum CaptureEvent {
    Key(FrontendInputPayload),
    ToggleOverlay,
    NextScreen,
    Released,
}

struct Capture {
    id: u32,
    hook: HHOOK,
    hwnd: HWND,
    shortcut: (u32, u8),
    last_escape: Option<Instant>,
    held: HashSet<u32>,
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
        let _ = self.sender.send(CaptureEvent::Released);
    }
}

pub fn stop(id: u32) {
    CAPTURE.with_borrow_mut(|capture| {
        if capture.as_ref().is_some_and(|active| active.id == id) {
            capture.take();
        }
    });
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
    CAPTURE.with_borrow_mut(|capture| {
        capture.take();
    });
    let module = unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|error| error.to_string())?;
    let hook = unsafe {
        SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard_event),
            Some(HINSTANCE(module.0)),
            0,
        )
    }
    .map_err(|error| error.to_string())?;
    CAPTURE.with_borrow_mut(|capture| {
        *capture = Some(Capture {
            id,
            hook,
            hwnd,
            shortcut,
            last_escape: None,
            held: HashSet::new(),
            sender,
        });
    });
    Ok(())
}

fn scan_code(scan: u32, extended: bool) -> u32 {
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
                    return false;
                }
                match capture.key(
                    scan_code(event.scanCode, event.flags.contains(LLKHF_EXTENDED)),
                    !event.flags.contains(LLKHF_UP),
                    Instant::now(),
                ) {
                    Action::Forward => true,
                    Action::PassThrough => false,
                    Action::Release => {
                        slot.take();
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
