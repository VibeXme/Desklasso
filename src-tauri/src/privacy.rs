//! Keeps people near the host PC from watching a guest: its screens go black while someone is
//! connected, and the PC locks once the last guest is gone.
//!
//! The black window is left out of screen captures, so guests still see everything.
//! shortcut: Windows draws the Start menu, notifications and Alt+Tab above every ordinary window,
//! so those still show; covering them needs a signed program with UI access.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::Duration;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, BeginPaint, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DrawTextW, EndPaint, GetStockObject, HBRUSH,
    PAINTSTRUCT, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW, GetSystemMetrics, HWND_TOPMOST,
    LWA_ALPHA, MSG, PostQuitMessage, PostThreadMessageW, RegisterClassW, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetTimer,
    SetWindowDisplayAffinity, SetWindowPos, WDA_EXCLUDEFROMCAPTURE, WM_PAINT, WM_QUIT, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WTS_SESSION_UNLOCK,
};
use windows::core::w;

/// A short connection loss is not the end of a visit.
const GONE_AFTER: Duration = Duration::from_secs(5);
/// Somebody who touched the PC this recently is sitting at it.
const AT_THE_PC: Duration = Duration::from_secs(10);

static HIDE: AtomicBool = AtomicBool::new(false);
static LOCK: AtomicBool = AtomicBool::new(false);
/// One bit for each connected guest, by player slot.
static GUESTS: AtomicU8 = AtomicU8::new(0);
/// Counts changes of `GUESTS`, so a delayed step knows it is out of date.
static VISIT: AtomicU32 = AtomicU32::new(0);
/// Someone signed in at the PC: it stays visible until the guests have left.
static LIFTED: AtomicBool = AtomicBool::new(false);
/// The thread that owns the black window.
static COVER: Mutex<Option<u32>> = Mutex::new(None);

#[tauri::command]
pub async fn set_privacy(hide: bool, lock: bool) -> Result<(), String> {
    if hide && !HIDE.load(Ordering::Acquire) {
        // Without this the guests would only get a black picture.
        open_window(RECT { left: 0, top: 0, right: 1, bottom: 1 })
            .map(|window| drop(unsafe { DestroyWindow(window) }))
            .map_err(|_| "Hiding the screen needs Windows 10 version 2004 or newer.")?;
    }
    HIDE.store(hide, Ordering::Release);
    LOCK.store(lock, Ordering::Release);
    LIFTED.store(false, Ordering::Release);
    update();
    Ok(())
}

/// A guest came or left.
pub fn guest(slot: usize, here: bool) {
    let bit = 1u8 << slot.min(7);
    let before = if here { GUESTS.fetch_or(bit, Ordering::AcqRel) } else { GUESTS.fetch_and(!bit, Ordering::AcqRel) };
    if (before & bit != 0) == here {
        return;
    }
    let visit = VISIT.fetch_add(1, Ordering::AcqRel) + 1;
    if here || before != bit {
        update();
        return;
    }
    let left = move || {
        std::thread::sleep(GONE_AFTER);
        if VISIT.load(Ordering::Acquire) != visit {
            return;
        }
        let at_the_pc = crate::input::host_activity::last().is_some_and(|at| at.elapsed() < AT_THE_PC);
        if LOCK.load(Ordering::Acquire) && !at_the_pc {
            // First the lock screen, then the light: nobody sees what the guest left open.
            if let Err(error) = unsafe { LockWorkStation() } {
                tracing::warn!(%error, "the PC could not be locked");
            }
            std::thread::sleep(Duration::from_millis(1_500));
        }
        if VISIT.load(Ordering::Acquire) == visit {
            LIFTED.store(false, Ordering::Release);
            update();
        }
    };
    if std::thread::Builder::new().name("vmax-guest-left".into()).spawn(left).is_err() {
        update();
    }
}

/// Shows the screens again when hosting ends, however it ends. Hosting is stopped at the PC, so
/// that does not lock it.
pub struct ShowWhenDone;

impl Drop for ShowWhenDone {
    fn drop(&mut self) {
        // The last guest just left: that thread locks the PC and shows it after.
        if GUESTS.swap(0, Ordering::AcqRel) != 0 {
            VISIT.fetch_add(1, Ordering::AcqRel);
            LIFTED.store(false, Ordering::Release);
            update();
        }
    }
}

/// Opens or closes the black window to match everything above.
fn update() {
    let mut cover = COVER.lock().unwrap_or_else(|e| e.into_inner());
    let wanted = HIDE.load(Ordering::Acquire) && GUESTS.load(Ordering::Acquire) != 0 && !LIFTED.load(Ordering::Acquire);
    match (wanted, *cover) {
        (true, None) => {
            let (ready, started) = mpsc::channel();
            let spawned = std::thread::Builder::new().name("vmax-privacy".into()).spawn(move || run(&ready));
            *cover = spawned.ok().and_then(|_| started.recv().ok()).flatten();
        }
        (false, Some(thread)) => {
            let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
            *cover = None;
        }
        _ => {}
    }
}

fn all_screens() -> RECT {
    let [left, top, width, height] =
        [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN].map(|metric| unsafe { GetSystemMetrics(metric) });
    RECT { left, top, right: left + width, bottom: top + height }
}

/// A black window above the others that lets every click through and that captures leave out.
fn open_window(place: RECT) -> windows::core::Result<HWND> {
    let class = w!("DesklassoPrivacy");
    unsafe {
        let module = GetModuleHandleW(None)?;
        // Fails when it exists from the last time, which is fine.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_event),
            hInstance: module.into(),
            lpszClassName: class,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class,
            w!("Desklasso privacy"),
            WS_POPUP,
            place.left,
            place.top,
            place.right - place.left,
            place.bottom - place.top,
            None,
            None,
            Some(module.into()),
            None,
        )?;
        let ready = SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA)
            .and_then(|()| SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE));
        if let Err(error) = ready {
            let _ = DestroyWindow(window);
            return Err(error);
        }
        Ok(window)
    }
}

fn cover_all(window: HWND) {
    let RECT { left, top, right, bottom } = all_screens();
    // Again and again: another window may have become the topmost one, or a screen was added.
    let _ = unsafe { SetWindowPos(window, Some(HWND_TOPMOST), left, top, right - left, bottom - top, SWP_NOACTIVATE | SWP_SHOWWINDOW) };
}

fn run(ready: &mpsc::Sender<Option<u32>>) {
    let window = match open_window(all_screens()) {
        Ok(window) => window,
        Err(error) => {
            tracing::warn!(%error, "the screen could not be hidden");
            let _ = ready.send(None);
            return;
        }
    };
    let thread = unsafe { GetCurrentThreadId() };
    cover_all(window);
    unsafe {
        let _ = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
        SetTimer(Some(window), 1, 500, None);
    }
    let _ = ready.send(Some(thread));
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        unsafe { DispatchMessageW(&message) };
    }
    unsafe {
        let _ = WTSUnRegisterSessionNotification(window);
        let _ = DestroyWindow(window);
    }
    // Lifted from here: `update` must be able to open a new one.
    let mut cover = COVER.lock().unwrap_or_else(|e| e.into_inner());
    if *cover == Some(thread) {
        *cover = None;
    }
}

unsafe extern "system" fn window_event(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_TIMER => cover_all(window),
        // The way back for whoever is at the PC: lock it and sign in. A guest who does that from
        // afar does not show the screens to the room.
        WM_WTSSESSION_CHANGE if wparam.0 == WTS_SESSION_UNLOCK as usize && !crate::service_client::guest_typed_lately() => {
            LIFTED.store(true, Ordering::Release);
            unsafe { PostQuitMessage(0) };
        }
        WM_PAINT => unsafe {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(window, &mut paint);
            let mut whole = RECT::default();
            let _ = GetClientRect(window, &mut whole);
            // On the main screen, which starts at (0, 0) of the desktop.
            let screens = all_screens();
            let (left, top) = (-screens.left, -screens.top);
            let mut main = RECT { left, top, right: left + GetSystemMetrics(SM_CXSCREEN), bottom: top + GetSystemMetrics(SM_CYSCREEN) };
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x0060_6060));
            let mut text: Vec<u16> = "In use from another device. Press Win+L and sign in to see this PC.".encode_utf16().collect();
            DrawTextW(dc, &mut text, &mut main, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            let _ = EndPaint(window, &paint);
        },
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "blacks out a 90 pixel corner of the screen for a moment"]
    fn live_the_black_window_is_not_captured() {
        use windows::Win32::UI::WindowsAndMessaging::{PM_REMOVE, PeekMessageW, SW_SHOWNOACTIVATE, ShowWindow};
        let window = open_window(RECT { left: 0, top: 0, right: 90, bottom: 90 }).unwrap();
        unsafe {
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            let mut message = MSG::default();
            for _ in 0..200 {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = DestroyWindow(window);
        }
    }
}
