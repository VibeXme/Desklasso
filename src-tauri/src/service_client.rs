//! Client for the optional `DesklassoService` Windows background service that captures
//! and injects input on the Windows secure desktop (`WinSta0\Winlogon`, UAC
//! prompts and the lock screen).

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UacServiceStatus {
    pub supported: bool,
    pub installed: bool,
    pub running: bool,
    pub helper_present: bool,
    pub process_elevated: bool,
    pub pipe_reachable: bool,
    pub secure_desktop_active: bool,
}

#[cfg(not(target_os = "windows"))]
pub fn is_secure_desktop_active() -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn query_status() -> UacServiceStatus {
    UacServiceStatus {
        supported: false,
        installed: false,
        running: false,
        helper_present: false,
        process_elevated: false,
        pipe_reachable: false,
        secure_desktop_active: false,
    }
}

#[cfg(not(target_os = "windows"))]
pub fn run_action(_action: &str) -> Result<UacServiceStatus, String> {
    Err("The UAC background service is only available on Windows.".into())
}

#[cfg(target_os = "windows")]
mod win {
    use super::UacServiceStatus;
    use crate::protocol::{InputEvent, TouchAction};
    use crate::service_proto::{
        OLD_SERVICE_NAME, PIPE_NAME, PipeRequest, PipeResponse, SERVICE_FILES, SERVICE_NAME, WireInputEvent, read_packet,
        write_packet,
    };
    use std::io::{self, Read, Write};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, RECT,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE, FlushFileBuffers, OPEN_EXISTING,
        ReadFile, WriteFile,
    };
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx,
        SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_STATUS_PROCESS,
    };
    use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    use windows::core::{HSTRING, PCWSTR, w};

    static SECURE_DESKTOP_ACTIVE: AtomicBool = AtomicBool::new(false);
    static CLIENT: Mutex<Option<PipeConnection>> = Mutex::new(None);
    static LAST_CONNECT_FAIL: Mutex<Option<Instant>> = Mutex::new(None);

    pub fn is_secure_desktop_active() -> bool {
        SECURE_DESKTOP_ACTIVE.load(Ordering::Relaxed)
    }

    pub fn set_secure_desktop_active(active: bool) {
        SECURE_DESKTOP_ACTIVE.store(active, Ordering::Release);
    }

    struct PipeHandle(HANDLE);

    unsafe impl Send for PipeHandle {}

    impl Drop for PipeHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = FlushFileBuffers(self.0);
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    impl Read for PipeHandle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut read = 0u32;
            let to_read = buf.len().min(u32::MAX as usize) as u32;
            unsafe { ReadFile(self.0, Some(&mut buf[..to_read as usize]), Some(&mut read), None) }
                .map_err(|e| io::Error::other(e.to_string()))?;
            Ok(read as usize)
        }
    }

    impl Write for PipeHandle {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut written = 0u32;
            let to_write = buf.len().min(u32::MAX as usize) as u32;
            unsafe { WriteFile(self.0, Some(&buf[..to_write as usize]), Some(&mut written), None) }
                .map_err(|e| io::Error::other(e.to_string()))?;
            Ok(written as usize)
        }

        fn flush(&mut self) -> io::Result<()> {
            unsafe { FlushFileBuffers(self.0) }.map_err(|e| io::Error::other(e.to_string()))
        }
    }

    struct PipeConnection {
        handle: PipeHandle,
    }

    impl PipeConnection {
        fn connect() -> Result<Self, String> {
            let handle = unsafe {
                CreateFileW(
                    &HSTRING::from(PIPE_NAME),
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            }
            .map_err(|e| format!("Could not connect to Desklasso UAC service: {e}"))?;
            if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
                return Err("Could not open Desklasso UAC service pipe.".into());
            }
            Ok(Self {
                handle: PipeHandle(handle),
            })
        }

        fn request(&mut self, req: &PipeRequest) -> Result<PipeResponse, String> {
            write_packet(&mut self.handle, &req.encode()).map_err(|e| e.to_string())?;
            let raw = read_packet(&mut self.handle).map_err(|e| e.to_string())?;
            PipeResponse::decode(&raw)
        }
    }

    fn installed_service_exe() -> Option<PathBuf> {
        let base = std::env::var_os("ProgramW6432")
            .or_else(|| std::env::var_os("ProgramFiles"))?;
        SERVICE_FILES.iter().map(|(folder, file)| PathBuf::from(&base).join(folder).join(file)).find(|file| file.is_file())
    }

    fn bundled_service_exe() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        SERVICE_FILES.iter().map(|(_, file)| exe.with_file_name(file)).find(|file| file.is_file())
            .or_else(installed_service_exe)
    }

    fn query_scm() -> (bool, bool) {
        unsafe {
            let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) else {
                return (false, false);
            };
            let service = OpenServiceW(scm, &HSTRING::from(SERVICE_NAME), SERVICE_QUERY_STATUS)
                .or_else(|_| OpenServiceW(scm, &HSTRING::from(OLD_SERVICE_NAME), SERVICE_QUERY_STATUS));
            let result = match service {
                Ok(svc) => {
                    let mut status = SERVICE_STATUS_PROCESS::default();
                    let mut needed = 0u32;
                    let buf = std::slice::from_raw_parts_mut(
                        (&raw mut status).cast::<u8>(),
                        size_of::<SERVICE_STATUS_PROCESS>(),
                    );
                    let running = QueryServiceStatusEx(
                        svc,
                        SC_STATUS_PROCESS_INFO,
                        Some(buf),
                        &mut needed,
                    )
                    .is_ok()
                        && status.dwCurrentState == SERVICE_RUNNING;
                    let _ = CloseServiceHandle(svc);
                    (true, running)
                }
                Err(_) => (false, false),
            };
            let _ = CloseServiceHandle(scm);
            result
        }
    }

    fn with_pipe<F, R>(mut op: F) -> Result<R, String>
    where
        F: FnMut(&mut PipeConnection) -> Result<R, String>,
    {
        if let Ok(last) = LAST_CONNECT_FAIL.lock()
            && last.is_some_and(|at| at.elapsed() < Duration::from_millis(250))
        {
            return Err("Desklasso UAC service pipe recently failed.".into());
        }
        let mut guard = CLIENT.lock().map_err(|_| "Pipe client lock poisoned")?;
        if let Some(conn) = guard.as_mut()
            && let Ok(res) = op(conn)
        {
            return Ok(res);
        }
        *guard = None;
        let mut conn = match PipeConnection::connect() {
            Ok(c) => c,
            Err(err) => {
                if let Ok(mut last) = LAST_CONNECT_FAIL.lock() {
                    *last = Some(Instant::now());
                }
                return Err(err);
            }
        };
        if let Ok(mut last) = LAST_CONNECT_FAIL.lock() {
            *last = None;
        }
        let res = op(&mut conn);
        if res.is_ok() {
            *guard = Some(conn);
        }
        res
    }

    pub fn probe_status() -> Option<(bool, String)> {
        match with_pipe(|conn| conn.request(&PipeRequest::Status)) {
            Ok(PipeResponse::Status {
                secure_desktop,
                desktop_name,
                ..
            }) => {
                set_secure_desktop_active(secure_desktop);
                Some((secure_desktop, desktop_name))
            }
            _ => None,
        }
    }

    pub fn capture_frame(
        bounds: RECT,
        dst_w: u32,
        dst_h: u32,
        draw_cursor: bool,
    ) -> Result<(bool, bool, Vec<u8>), String> {
        let req = PipeRequest::Capture {
            left: bounds.left,
            top: bounds.top,
            right: bounds.right,
            bottom: bounds.bottom,
            dst_w,
            dst_h,
            draw_cursor,
        };
        match with_pipe(|conn| conn.request(&req))? {
            PipeResponse::Frame {
                secure_desktop,
                changed,
                pixels,
                ..
            } => {
                set_secure_desktop_active(secure_desktop);
                Ok((secure_desktop, changed, pixels))
            }
            PipeResponse::Error(err) => Err(err),
            _ => Err("Unexpected response from Desklasso UAC service.".into()),
        }
    }

    fn to_wire_input(event: &InputEvent) -> Option<WireInputEvent> {
        Some(match *event {
            InputEvent::MouseMoveRel { dx, dy } => WireInputEvent::MouseMoveRel { dx, dy },
            InputEvent::MouseMoveAbs { x_norm, y_norm } => {
                WireInputEvent::MouseMoveAbs { x_norm, y_norm }
            }
            InputEvent::TouchPointer {
                x_norm,
                y_norm,
                action,
                tap_id,
            } => WireInputEvent::TouchPointer {
                x_norm,
                y_norm,
                action: match action {
                    TouchAction::Tap => 0,
                    TouchAction::Down => 1,
                    TouchAction::Up => 2,
                    TouchAction::Context => 3,
                    TouchAction::Drag => 4,
                },
                tap_id,
            },
            InputEvent::Unicode { codepoint } => WireInputEvent::Unicode { codepoint },
            InputEvent::MouseButton { button, pressed } => {
                WireInputEvent::MouseButton { button, pressed }
            }
            InputEvent::MouseWheel { delta_x, delta_y } => {
                WireInputEvent::MouseWheel { delta_x, delta_y }
            }
            InputEvent::Key {
                scan_code,
                pressed,
                modifiers,
            } => WireInputEvent::Key {
                scan_code,
                pressed,
                modifiers,
            },
            InputEvent::GamepadState { .. } | InputEvent::Pen { .. } => return None,
        })
    }

    /// When a guest last used the lock screen or an administrator prompt.
    static LAST_TYPED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

    pub fn guest_typed_lately() -> bool {
        LAST_TYPED.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed().as_secs() < 30)
    }

    pub fn inject_input(event: &InputEvent, bounds: Option<RECT>) -> Option<bool> {
        let wire = to_wire_input(event)?;
        *LAST_TYPED.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
        let bounds = bounds.map(|r| [r.left, r.top, r.right, r.bottom]);
        let req = PipeRequest::InjectInput { bounds, event: wire };
        match with_pipe(|conn| conn.request(&req)) {
            Ok(PipeResponse::InputAck { ok, secure_desktop }) => {
                set_secure_desktop_active(secure_desktop);
                Some(ok)
            }
            _ => None,
        }
    }

    pub fn query_status() -> UacServiceStatus {
        let (installed, running) = query_scm();
        let helper_present = bundled_service_exe().is_some();
        let process_elevated = unsafe { IsUserAnAdmin() }.as_bool();
        let pipe = if running && process_elevated {
            probe_status()
        } else {
            None
        };
        if !running {
            set_secure_desktop_active(false);
        }
        UacServiceStatus {
            supported: true,
            installed,
            running,
            helper_present,
            process_elevated,
            pipe_reachable: pipe.is_some(),
            secure_desktop_active: pipe.is_some_and(|(sec, _)| sec),
        }
    }

    pub fn run_action(action: &str) -> Result<UacServiceStatus, String> {
        let flag = match action {
            "install" => "--install",
            "start" => "--start",
            "stop" => "--stop",
            "uninstall" => "--uninstall",
            _ => return Err("Unknown UAC service action.".into()),
        };
        let exe = match action {
            "install" => bundled_service_exe().ok_or(
                "The service's file is missing next to Desklasso. Run Desklasso-Setup.exe to install it.",
            )?,
            _ => installed_service_exe()
                .or_else(bundled_service_exe)
                .ok_or("The Desklasso service is not installed.")?,
        };
        // Clear any cached pipe handle before changing service state.
        if let Ok(mut guard) = CLIENT.lock() {
            *guard = None;
        }
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("runas"),
                &HSTRING::from(exe.as_os_str()),
                &HSTRING::from(flag),
                PCWSTR::null(),
                SW_HIDE,
            )
        };
        if result.0 as isize <= 32 {
            return Err("Administrator permission was declined or could not be requested.".into());
        }
        // Give SCM a moment to complete the transition before polling status.
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(150));
            let status = query_status();
            let done = match action {
                "install" | "start" => status.installed && status.running,
                "stop" => !status.running,
                "uninstall" => !status.installed,
                _ => true,
            };
            if done {
                return Ok(status);
            }
        }
        Ok(query_status())
    }
}

#[cfg(target_os = "windows")]
pub use win::{
    capture_frame, guest_typed_lately, inject_input, is_secure_desktop_active, probe_status, query_status, run_action,
    set_secure_desktop_active,
};
