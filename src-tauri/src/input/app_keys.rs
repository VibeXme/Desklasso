//! VmaX's own keys while a game is in front: push-to-talk, and Ctrl+Shift+O for the overlay.
//!
//! A keyboard hook, because only that tells the user's own key from one typed for a guest: a
//! guest must never open the host's microphone. It swallows nothing and remembers nothing else.
//! shortcut: a key let go while Windows shows its secure screen is missed, so talking goes on
//! until the key is pressed and let go again.
use std::sync::{Mutex, OnceLock, atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering}};
use tauri::{AppHandle, Emitter};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE,
        PeekMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_QUIT, WM_TIMER, WM_USER,
    },
};

static APP: OnceLock<AppHandle> = OnceLock::new();
static THREAD: Mutex<Option<u32>> = Mutex::new(None);
/// Scan code of the talk key; 0 for none.
static TALK: AtomicU32 = AtomicU32::new(0);
static OVERLAY: AtomicBool = AtomicBool::new(false);
/// Left and right Ctrl and Shift, one bit each, and the O key.
static HELD: AtomicU8 = AtomicU8::new(0);
const O: u8 = 16;

/// The talk key's scan code, and whether Ctrl+Shift+O is wanted. Neither ends the hook.
pub fn set(app: &AppHandle, talk: Option<u32>, overlay: bool) -> Result<(), String> {
    let _ = APP.set(app.clone());
    let mut thread = THREAD.lock().unwrap_or_else(|e| e.into_inner());
    if TALK.swap(talk.unwrap_or(0), Ordering::Relaxed) != talk.unwrap_or(0) {
        crate::voice::talk_key(false);
    }
    OVERLAY.store(overlay, Ordering::Relaxed);
    let wanted = overlay || talk.is_some();
    if wanted && thread.is_none() {
        HELD.store(0, Ordering::Relaxed);
        let (ready, started) = std::sync::mpsc::channel();
        std::thread::Builder::new().name("vmax-app-keys".into()).spawn(move || run(&ready)).map_err(|error| error.to_string())?;
        *thread = Some(started.recv().map_err(|error| error.to_string())??);
    } else if !wanted && let Some(id) = thread.take() {
        let _ = unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
    Ok(())
}

fn run(ready: &std::sync::mpsc::Sender<Result<u32, String>>) {
    unsafe {
        let mut message = MSG::default();
        let _ = PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE);
        let set = || SetWindowsHookExW(WH_KEYBOARD_LL, Some(event), None, 0);
        let mut hook = match set() {
            Ok(hook) => hook,
            Err(error) => {
                let _ = ready.send(Err(error.to_string()));
                return;
            }
        };
        let _ = ready.send(Ok(GetCurrentThreadId()));
        // Windows drops a hook that was slow once without a word.
        SetTimer(None, 0, 5_000, None);
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.message == WM_TIMER && let Ok(new) = set() {
                let _ = UnhookWindowsHookEx(std::mem::replace(&mut hook, new));
            }
        }
        let _ = UnhookWindowsHookEx(hook);
        crate::voice::talk_key(false);
    }
}

unsafe extern "system" fn event(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if !key.flags.contains(LLKHF_INJECTED) {
            note(super::keyboard_capture::scan_code(key.scanCode, key.flags.contains(LLKHF_EXTENDED)), !key.flags.contains(LLKHF_UP));
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// One of the user's own keys. Keyboard capture calls this too, because it keeps keys from the
/// hook above; hearing about the same key twice changes nothing.
pub fn note(scan: u32, pressed: bool) {
    let talk = TALK.load(Ordering::Relaxed);
    if talk != 0 && scan == talk {
        crate::voice::talk_key(pressed);
    }
    if OVERLAY.load(Ordering::Relaxed) && wants_overlay(&HELD, scan, pressed) && let Some(app) = APP.get() {
        let app = app.clone();
        // The hook has to return at once.
        tauri::async_runtime::spawn(async move {
            let _ = app.emit("vmax://toggle-game-overlay", ());
        });
    }
}

fn wants_overlay(held: &AtomicU8, scan: u32, pressed: bool) -> bool {
    let bit = match scan {
        0x1d => 1,
        0xe01d => 2,
        0x2a => 4,
        0x36 => 8,
        0x18 => O,
        _ => return false,
    };
    let before = if pressed { held.fetch_or(bit, Ordering::Relaxed) } else { held.fetch_and(!bit, Ordering::Relaxed) };
    pressed && bit == O && before & O == 0 && before & 3 != 0 && before & 12 != 0
}

#[cfg(test)]
#[test]
fn ctrl_shift_o_counts_once_per_press() {
    let held = AtomicU8::new(0);
    assert!(!wants_overlay(&held, 0x18, true));
    wants_overlay(&held, 0x18, false);
    wants_overlay(&held, 0x1d, true);
    wants_overlay(&held, 0x36, true);
    assert!(wants_overlay(&held, 0x18, true));
    assert!(!wants_overlay(&held, 0x18, true), "held down, or heard twice");
    wants_overlay(&held, 0x18, false);
    assert!(wants_overlay(&held, 0x18, true));
}
