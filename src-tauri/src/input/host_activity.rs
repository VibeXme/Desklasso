//! Notices when the person at this PC uses its own keyboard or mouse.
//!
//! `GetLastInputInfo` also counts what Desklasso types and clicks for guests. Raw input names the
//! device, and events made by a program have none.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIM_TYPEMOUSE,
    RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG, PostThreadMessageW,
    RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_QUIT, WNDCLASSW,
};
use windows::core::w;

/// Milliseconds since `epoch`, plus one; 0 while nothing was seen.
static LAST: AtomicU64 = AtomicU64::new(0);
static WATCHER: Mutex<(usize, Option<u32>)> = Mutex::new((0, None));

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// When the host's own keyboard or mouse was last used.
pub fn last() -> Option<Instant> {
    let stamp = LAST.load(Ordering::Relaxed);
    (stamp != 0).then(|| epoch() + Duration::from_millis(stamp - 1))
}

/// Watches while any of these exist.
pub struct Watch(());

impl Watch {
    pub fn start() -> Self {
        epoch();
        let mut watcher = WATCHER.lock().unwrap_or_else(|e| e.into_inner());
        watcher.0 += 1;
        if watcher.1.is_none() {
            LAST.store(0, Ordering::Relaxed);
            let (ready, started) = std::sync::mpsc::channel();
            let _ = std::thread::Builder::new().name("vmax-host-activity".into()).spawn(move || run(&ready));
            watcher.1 = started.recv().ok().flatten();
        }
        Self(())
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut watcher = WATCHER.lock().unwrap_or_else(|e| e.into_inner());
        watcher.0 -= 1;
        if watcher.0 == 0
            && let Some(thread) = watcher.1.take()
        {
            let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
    }
}

fn run(ready: &std::sync::mpsc::Sender<Option<u32>>) {
    let class = w!("VmaXHostActivity");
    let window = unsafe { GetModuleHandleW(None) }.and_then(|module| unsafe {
        // Fails when it exists from the last session, which is fine.
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(window_event), hInstance: module.into(), lpszClassName: class, ..Default::default() });
        CreateWindowExW(WINDOW_EX_STYLE(0), class, None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module.into()), None)
    });
    let window = match window {
        Ok(window) => window,
        Err(error) => {
            tracing::warn!(%error, "the host's own input is not watched");
            let _ = ready.send(None);
            return;
        }
    };
    // Generic desktop page: 2 is a mouse, 6 a keyboard.
    let devices = [2, 6].map(|usage| RAWINPUTDEVICE { usUsagePage: 1, usUsage: usage, dwFlags: RIDEV_INPUTSINK, hwndTarget: window });
    if let Err(error) = unsafe { RegisterRawInputDevices(&devices, size_of::<RAWINPUTDEVICE>() as u32) } {
        tracing::warn!(%error, "the host's own input is not watched");
    }
    let _ = ready.send(Some(unsafe { GetCurrentThreadId() }));
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        unsafe { DispatchMessageW(&message) };
    }
    let _ = unsafe { DestroyWindow(window) };
}

/// A mouse on a shaky desk reports a step now and then. Only movement that adds up within a
/// moment is somebody using it.
fn on_purpose(now: u64, (dx, dy): (i32, i32)) -> bool {
    static MOVED: Mutex<(u64, u32)> = Mutex::new((0, 0));
    let mut moved = MOVED.lock().unwrap_or_else(|e| e.into_inner());
    if now.saturating_sub(moved.0) > 300 {
        *moved = (now, 0);
    }
    moved.1 = moved.1.saturating_add(dx.unsigned_abs()).saturating_add(dy.unsigned_abs());
    moved.1 >= 12
}

unsafe extern "system" fn window_event(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_INPUT {
        let mut input = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let read = unsafe {
            GetRawInputData(HRAWINPUT(lparam.0 as *mut _), RID_INPUT, Some((&raw mut input).cast()), &mut size, size_of::<RAWINPUTHEADER>() as u32)
        };
        if read != u32::MAX && !input.header.hDevice.is_invalid() {
            let now = epoch().elapsed().as_millis() as u64 + 1;
            let moved_only = input.header.dwType == RIM_TYPEMOUSE.0
                && unsafe { input.data.mouse.Anonymous.Anonymous.usButtonFlags } == 0;
            if !moved_only || on_purpose(now, unsafe { (input.data.mouse.lLastX, input.data.mouse.lLastY) }) {
                LAST.store(now, Ordering::Relaxed);
            }
        }
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

#[cfg(test)]
#[test]
fn a_shaky_desk_is_not_somebody_moving_the_mouse() {
    assert!(!on_purpose(10_000, (1, 0)));
    assert!(!on_purpose(10_200, (0, -2)));
    assert!(!on_purpose(11_000, (9, 0)), "the earlier steps are long gone");
    assert!(on_purpose(11_100, (0, -5)));
}
