#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
#[path = "../service_proto.rs"]
mod service_proto;

#[cfg(target_os = "windows")]
fn main() {
    let code = win::run();
    if code != 0 {
        std::process::exit(code);
    }
}

#[cfg(target_os = "windows")]
mod win {
    use crate::service_proto::{
        OLD_SERVICE_NAME, PIPE_NAME, PROTO_VERSION, PipeRequest, PipeResponse, SERVICE_FILES, SERVICE_NAME, WireInputEvent,
        read_packet, write_packet,
    };
    use core::ffi::c_void;
    use std::io::{self, Read, Write};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_CALL_NOT_IMPLEMENTED, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL,
        INVALID_HANDLE_VALUE, LocalFree, NO_ERROR, POINT, RECT,
    };
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
        CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HALFTONE,
        HBITMAP, HDC, HGDIOBJ, ROP_CODE, ReleaseDC, SRCCOPY, SelectObject, SetBrushOrgEx,
        SetStretchBltMode, StretchBlt,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        DuplicateTokenEx, GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        SecurityImpersonation, TOKEN_ALL_ACCESS, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
        TokenPrimary, TokenSessionId, SetTokenInformation,
    };
    use windows::Win32::Storage::FileSystem::{
        FlushFileBuffers, MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW, PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
    use windows::Win32::System::Services::{
        ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService,
        CreateServiceW, DeleteService, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx,
        RegisterServiceCtrlHandlerExW, SC_MANAGER_ALL_ACCESS, SC_STATUS_PROCESS_INFO,
        SERVICE_ACCEPT_SESSIONCHANGE, SERVICE_ACCEPT_STOP, SERVICE_ACCEPT_SHUTDOWN,
        SERVICE_AUTO_START, SERVICE_CONFIG_DESCRIPTION, SERVICE_CONTROL_INTERROGATE,
        SERVICE_CONTROL_SESSIONCHANGE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
        SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_QUERY_STATUS,
        SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS, SERVICE_STATUS_HANDLE,
        SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOP_PENDING, SERVICE_STOPPED,
        SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SERVICE_ALL_ACCESS, SetServiceStatus,
        StartServiceCtrlDispatcherW, StartServiceW,
    };
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, GetUserObjectInformationW,
        HDESK, OpenInputDesktop, SetThreadDesktop, UOI_NAME,
    };
    use windows::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, GetCurrentProcess,
        GetExitCodeProcess, OpenProcess, OpenProcessToken, PROCESS_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW, TerminateProcess,
    };
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
        MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_MOVE_NOCOALESCE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP,
        MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_PAUSE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo,
        GetSystemMetrics, HICON, ICONINFO, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };
    use windows::core::{HSTRING, PCWSTR, PWSTR, w};

    static STOP_SERVICE: AtomicBool = AtomicBool::new(false);
    static SESSION_DIRTY: AtomicBool = AtomicBool::new(false);
    // A handle is pointer-sized: cut to 32 bits, Windows never heard that the service is stopping.
    static STATUS_HANDLE: AtomicUsize = AtomicUsize::new(0);
    static SERVICE_CHECKPOINT: AtomicU32 = AtomicU32::new(1);

    pub fn run() -> i32 {
        let arg = std::env::args().nth(1).unwrap_or_default();
        match arg.as_str() {
            "--service" => run_service_dispatcher(),
            "--helper" => run_helper(),
            "--install" => match install_service() {
                Ok(()) => 0,
                Err(_) => 1,
            },
            "--start" => match start_service() {
                Ok(()) => 0,
                Err(_) => 1,
            },
            "--stop" => match stop_service() {
                Ok(()) => 0,
                Err(_) => 1,
            },
            "--uninstall" => match uninstall_service() {
                Ok(()) => 0,
                Err(_) => 1,
            },
            _ => 1,
        }
    }

    fn program_files_dir() -> Result<PathBuf, String> {
        std::env::var_os("ProgramW6432")
            .or_else(|| std::env::var_os("ProgramFiles"))
            .map(PathBuf::from)
            .ok_or_else(|| "Could not find Program Files folder.".into())
    }

    fn installed_exe_path() -> Result<PathBuf, String> {
        Ok(program_files_dir()?.join(SERVICE_FILES[0].0).join(SERVICE_FILES[0].1))
    }

    fn wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn wait_stopped(svc: windows::Win32::System::Services::SC_HANDLE) {
        let mut status = SERVICE_STATUS_PROCESS::default();
        for _ in 0..40 {
            let mut needed = 0u32;
            let buf = unsafe {
                std::slice::from_raw_parts_mut(
                    (&raw mut status).cast::<u8>(),
                    size_of::<SERVICE_STATUS_PROCESS>(),
                )
            };
            if unsafe { QueryServiceStatusEx(svc, SC_STATUS_PROCESS_INFO, Some(buf), &mut needed) }
                .is_err()
                || status.dwCurrentState == SERVICE_STOPPED
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    fn stop_service() -> Result<(), String> {
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
                .map_err(|e| e.to_string())?;
            for name in [SERVICE_NAME, OLD_SERVICE_NAME] {
                if let Ok(svc) = OpenServiceW(scm, &HSTRING::from(name), SERVICE_STOP | SERVICE_QUERY_STATUS) {
                    let mut status = SERVICE_STATUS::default();
                    let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
                    wait_stopped(svc);
                    let _ = CloseServiceHandle(svc);
                }
            }
            let _ = CloseServiceHandle(scm);
            Ok(())
        }
    }

    fn start_service() -> Result<(), String> {
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
                .map_err(|e| e.to_string())?;
            let svc = OpenServiceW(
                scm,
                &HSTRING::from(SERVICE_NAME),
                SERVICE_START | SERVICE_QUERY_STATUS,
            )
            .map_err(|e| e.to_string())?;
            let res = StartServiceW(svc, None);
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);
            res.map_err(|e| e.to_string())
        }
    }

    fn install_service() -> Result<(), String> {
        let current = std::env::current_exe().map_err(|e| e.to_string())?;
        let target = installed_exe_path()?;
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let _ = stop_service();
        if current != target {
            std::fs::copy(&current, &target).map_err(|e| e.to_string())?;
        }
        // Up to 8.1 the service had the app's old name.
        remove(OLD_SERVICE_NAME, SERVICE_FILES[1])?;
        let bin_path = format!("\"{}\" --service", target.display());
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
                .map_err(|e| e.to_string())?;
            let name = HSTRING::from(SERVICE_NAME);
            let display = w!("Desklasso Secure Desktop Service");
            let bin = HSTRING::from(bin_path);
            let svc = match CreateServiceW(
                scm,
                &name,
                display,
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                &bin,
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
            ) {
                Ok(svc) => svc,
                Err(_) => {
                    let svc = OpenServiceW(scm, &name, SERVICE_ALL_ACCESS)
                        .map_err(|e| e.to_string())?;
                    ChangeServiceConfigW(
                        svc,
                        SERVICE_WIN32_OWN_PROCESS,
                        SERVICE_AUTO_START,
                        SERVICE_ERROR_NORMAL,
                        &bin,
                        PCWSTR::null(),
                        None,
                        PCWSTR::null(),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        display,
                    )
                    .map_err(|e| e.to_string())?;
                    svc
                }
            };
            let mut desc_buf = wide_nul(
                "Allows Desklasso hosts to display and control Windows UAC prompts and the lock screen when opted in.",
            );
            let desc = SERVICE_DESCRIPTIONW {
                lpDescription: PWSTR(desc_buf.as_mut_ptr()),
            };
            let _ = ChangeServiceConfig2W(
                svc,
                SERVICE_CONFIG_DESCRIPTION,
                Some((&raw const desc).cast()),
            );
            let start_res = StartServiceW(svc, None);
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);
            start_res.map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn uninstall_service() -> Result<(), String> {
        let _ = stop_service();
        remove(SERVICE_NAME, SERVICE_FILES[0])?;
        remove(OLD_SERVICE_NAME, SERVICE_FILES[1])
    }

    /// Deletes a stopped service and its file.
    fn remove(name: &str, (folder, file): (&str, &str)) -> Result<(), String> {
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
                .map_err(|e| e.to_string())?;
            if let Ok(svc) = OpenServiceW(scm, &HSTRING::from(name), SERVICE_ALL_ACCESS) {
                let _ = DeleteService(svc);
                let _ = CloseServiceHandle(svc);
            }
            let _ = CloseServiceHandle(scm);
        }
        let target = program_files_dir()?.join(folder).join(file);
        if target.exists() {
            if std::fs::remove_file(&target).is_err() {
                unsafe {
                    let _ = MoveFileExW(
                        &HSTRING::from(target.as_os_str()),
                        PCWSTR::null(),
                        MOVEFILE_DELAY_UNTIL_REBOOT,
                    );
                }
            }
            if let Some(dir) = target.parent() {
                let _ = std::fs::remove_dir(dir);
            }
        }
        Ok(())
    }

    // --------------------------------------------------------- SCM service ---

    fn run_service_dispatcher() -> i32 {
        let mut name = wide_nul(SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(name.as_mut_ptr()),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR::null(),
                lpServiceProc: None,
            },
        ];
        if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.is_ok() {
            0
        } else {
            1
        }
    }

    fn report_status(
        handle: SERVICE_STATUS_HANDLE,
        state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE,
        wait_hint_ms: u32,
    ) {
        let controls = if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
        } else {
            0
        };
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: controls,
            dwWin32ExitCode: 0,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: if state == SERVICE_RUNNING || state == SERVICE_STOPPED {
                0
            } else {
                SERVICE_CHECKPOINT.fetch_add(1, Ordering::Relaxed)
            },
            dwWaitHint: wait_hint_ms,
        };
        unsafe {
            let _ = SetServiceStatus(handle, &status);
        }
    }

    unsafe extern "system" fn service_ctrl_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut c_void,
        _context: *mut c_void,
    ) -> u32 {
        let handle = SERVICE_STATUS_HANDLE(STATUS_HANDLE.load(Ordering::Acquire) as *mut c_void);
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                STOP_SERVICE.store(true, Ordering::Release);
                if !handle.is_invalid() {
                    report_status(handle, SERVICE_STOP_PENDING, 3000);
                }
                NO_ERROR.0
            }
            SERVICE_CONTROL_SESSIONCHANGE => {
                SESSION_DIRTY.store(true, Ordering::Release);
                NO_ERROR.0
            }
            SERVICE_CONTROL_INTERROGATE => NO_ERROR.0,
            _ => ERROR_CALL_NOT_IMPLEMENTED.0,
        }
    }

    fn spawn_session_helper(session_id: u32) -> Option<HANDLE> {
        let exe = std::env::current_exe().ok()?;
        let mut cmd = wide_nul(&format!("\"{}\" --helper", exe.display()));
        let mut desktop = wide_nul("winsta0\\default");
        unsafe {
            let mut process_token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut process_token).is_err() {
                return None;
            }
            let mut session_token = HANDLE::default();
            let dup = DuplicateTokenEx(
                process_token,
                TOKEN_ALL_ACCESS,
                None,
                SecurityImpersonation,
                TokenPrimary,
                &mut session_token,
            );
            let _ = CloseHandle(process_token);
            if dup.is_err() {
                return None;
            }
            if SetTokenInformation(
                session_token,
                TokenSessionId,
                (&raw const session_id).cast(),
                size_of::<u32>() as u32,
            )
            .is_err()
            {
                let _ = CloseHandle(session_token);
                return None;
            }
            let si = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                lpDesktop: PWSTR(desktop.as_mut_ptr()),
                ..Default::default()
            };
            let mut pi = PROCESS_INFORMATION::default();
            let created = CreateProcessAsUserW(
                Some(session_token),
                PCWSTR::null(),
                Some(PWSTR(cmd.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                None,
                PCWSTR::null(),
                &si,
                &mut pi,
            );
            let _ = CloseHandle(session_token);
            if created.is_err() {
                return None;
            }
            let _ = CloseHandle(pi.hThread);
            Some(pi.hProcess)
        }
    }

    fn process_alive(handle: HANDLE) -> bool {
        let mut code = 0u32;
        unsafe { GetExitCodeProcess(handle, &mut code) }.is_ok() && code == 259
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
        let Ok(handle) = (unsafe {
            RegisterServiceCtrlHandlerExW(
                &HSTRING::from(SERVICE_NAME),
                Some(service_ctrl_handler),
                None,
            )
        }) else {
            return;
        };
        STATUS_HANDLE.store(handle.0 as usize, Ordering::Release);
        report_status(handle, SERVICE_RUNNING, 0);

        let mut helper: Option<(u32, HANDLE)> = None;
        while !STOP_SERVICE.load(Ordering::Acquire) {
            let active_session = unsafe { WTSGetActiveConsoleSessionId() };
            let dirty = SESSION_DIRTY.swap(false, Ordering::AcqRel);
            let need_restart = match helper {
                None => active_session != u32::MAX,
                Some((sid, proc_handle)) => {
                    dirty && sid != active_session
                        || sid != active_session
                        || !process_alive(proc_handle)
                }
            };
            if need_restart {
                if let Some((_, old)) = helper.take() {
                    unsafe {
                        let _ = TerminateProcess(old, 0);
                        let _ = CloseHandle(old);
                    }
                }
                if active_session != u32::MAX
                    && let Some(proc_handle) = spawn_session_helper(active_session)
                {
                    helper = Some((active_session, proc_handle));
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }

        if let Some((_, old)) = helper.take() {
            unsafe {
                let _ = TerminateProcess(old, 0);
                let _ = CloseHandle(old);
            }
        }
        report_status(handle, SERVICE_STOPPED, 0);
    }

    // -------------------------------------------------------- session helper ---

    const DESKTOP_ACCESS_ALL: u32 = 0x01FF;

    fn active_desktop_info() -> Option<(HDESK, String, bool)> {
        unsafe {
            let desk = OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(DESKTOP_ACCESS_ALL),
            )
            .ok()?;
            let mut buf = [0u16; 128];
            let mut needed = 0u32;
            let ok = GetUserObjectInformationW(
                HANDLE(desk.0),
                UOI_NAME,
                Some(buf.as_mut_ptr().cast()),
                (buf.len() * 2) as u32,
                Some(&mut needed),
            )
            .is_ok();
            let name = if ok {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                String::from_utf16_lossy(&buf[..len])
            } else {
                String::new()
            };
            let secure = name.eq_ignore_ascii_case("Winlogon");
            Some((desk, name, secure))
        }
    }

    fn switch_thread_desktop(current_name: &mut String, current_desk: &mut Option<HDESK>) -> bool {
        let Some((desk, name, secure)) = active_desktop_info() else {
            return false;
        };
        if name != *current_name || current_desk.is_none() {
            if unsafe { SetThreadDesktop(desk) }.is_ok() {
                if let Some(old) = current_desk.replace(desk) {
                    unsafe {
                        let _ = CloseDesktop(old);
                    }
                }
                *current_name = name;
            } else {
                unsafe {
                    let _ = CloseDesktop(desk);
                }
            }
        } else {
            unsafe {
                let _ = CloseDesktop(desk);
            }
        }
        secure
    }

    struct HelperGrab {
        screen: HDC,
        memory: HDC,
        bitmap: HBITMAP,
        previous: HGDIOBJ,
        bits: *mut u8,
        bounds: RECT,
        width: u32,
        height: u32,
        last: Vec<u8>,
    }

    impl HelperGrab {
        fn new(bounds: RECT, width: u32, height: u32) -> Result<Self, String> {
            unsafe {
                let screen = GetDC(None);
                if screen.is_invalid() {
                    return Err("GetDC failed".into());
                }
                let memory = CreateCompatibleDC(Some(screen));
                if memory.is_invalid() {
                    ReleaseDC(None, screen);
                    return Err("CreateCompatibleDC failed".into());
                }
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width as i32,
                        biHeight: -(height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let bitmap = match CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                    Ok(bitmap) if !bits.is_null() => bitmap,
                    result => {
                        if let Ok(bitmap) = result {
                            let _ = DeleteObject(bitmap.into());
                        }
                        let _ = DeleteDC(memory);
                        ReleaseDC(None, screen);
                        return Err("CreateDIBSection failed".into());
                    }
                };
                let previous = SelectObject(memory, bitmap.into());
                SetStretchBltMode(memory, HALFTONE);
                let _ = SetBrushOrgEx(memory, 0, 0, None);
                Ok(Self {
                    screen,
                    memory,
                    bitmap,
                    previous,
                    bits: bits.cast(),
                    bounds,
                    width,
                    height,
                    last: Vec::new(),
                })
            }
        }

        fn grab(&mut self, pointer: bool) -> Result<bool, String> {
            let RECT { left, top, right, bottom } = self.bounds;
            let (src_w, src_h) = (right - left, bottom - top);
            let (w, h) = (self.width as i32, self.height as i32);
            let rop = ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0);
            unsafe {
                let copied = if (src_w, src_h) == (w, h) {
                    BitBlt(self.memory, 0, 0, w, h, Some(self.screen), left, top, rop).is_ok()
                } else {
                    StretchBlt(self.memory, 0, 0, w, h, Some(self.screen), left, top, src_w, src_h, rop)
                        .as_bool()
                };
                if !copied {
                    return Err("BitBlt/StretchBlt failed on desktop".into());
                }
                if pointer {
                    self.draw_pointer(src_w, src_h);
                }
                let _ = GdiFlush();
            }
            let len = self.width as usize * self.height as usize * 4;
            let pixels = unsafe { std::slice::from_raw_parts(self.bits, len) };
            let changed = self.last.as_slice() != pixels;
            if changed {
                self.last.clear();
                self.last.extend_from_slice(pixels);
            }
            Ok(changed)
        }

        unsafe fn draw_pointer(&self, src_w: i32, src_h: i32) {
            let mut cursor = CURSORINFO {
                cbSize: size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetCursorInfo(&mut cursor) }.is_err()
                || cursor.flags.0 & CURSOR_SHOWING.0 == 0
                || cursor.hCursor.is_invalid()
            {
                return;
            }
            let icon = HICON(cursor.hCursor.0);
            let mut info = ICONINFO::default();
            let hotspot = if unsafe { GetIconInfo(icon, &mut info) }.is_ok() {
                for bmp in [info.hbmMask, info.hbmColor] {
                    if !bmp.is_invalid() {
                        let _ = unsafe { DeleteObject(bmp.into()) };
                    }
                }
                (info.xHotspot as i32, info.yHotspot as i32)
            } else {
                (0, 0)
            };
            let scale = |at: i32, from: i32, to: i32| {
                (i64::from(at) * i64::from(to) / i64::from(from.max(1))) as i32
            };
            let x = scale(cursor.ptScreenPos.x - self.bounds.left, src_w, self.width as i32) - hotspot.0;
            let y = scale(cursor.ptScreenPos.y - self.bounds.top, src_h, self.height as i32) - hotspot.1;
            let _ = unsafe { DrawIconEx(self.memory, x, y, icon, 0, 0, 0, None, DI_NORMAL) };
        }
    }

    impl Drop for HelperGrab {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.memory, self.previous);
                let _ = DeleteObject(self.bitmap.into());
                let _ = DeleteDC(self.memory);
                ReleaseDC(None, self.screen);
            }
        }
    }

    enum CaptureJob {
        Grab {
            bounds: RECT,
            dst_w: u32,
            dst_h: u32,
            draw_cursor: bool,
            reply: mpsc::SyncSender<PipeResponse>,
        },
    }

    enum InputJob {
        Inject {
            bounds: Option<RECT>,
            event: WireInputEvent,
            reply: mpsc::SyncSender<PipeResponse>,
        },
    }

    fn spawn_capture_worker() -> mpsc::SyncSender<CaptureJob> {
        let (tx, rx) = mpsc::sync_channel::<CaptureJob>(2);
        std::thread::spawn(move || {
            unsafe {
                let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            let mut desktop_name = String::new();
            let mut desk_handle: Option<HDESK> = None;
            let mut grab: Option<HelperGrab> = None;
            while let Ok(job) = rx.recv() {
                match job {
                    CaptureJob::Grab {
                        bounds,
                        dst_w,
                        dst_h,
                        draw_cursor,
                        reply,
                    } => {
                        let Some((_, name, secure)) = active_desktop_info() else {
                            let _ = reply.send(PipeResponse::Error("No active input desktop".into()));
                            continue;
                        };
                        if name != desktop_name {
                            // Release old desktop GDI handles before switching thread desktop.
                            grab = None;
                            let _ = switch_thread_desktop(&mut desktop_name, &mut desk_handle);
                        }
                        let mismatch = grab.as_ref().is_none_or(|g| {
                            g.bounds != bounds || g.width != dst_w || g.height != dst_h
                        });
                        if mismatch {
                            grab = HelperGrab::new(bounds, dst_w, dst_h).ok();
                        }
                        let resp = match grab.as_mut() {
                            Some(g) => match g.grab(draw_cursor) {
                                Ok(changed) => PipeResponse::Frame {
                                    width: dst_w,
                                    height: dst_h,
                                    secure_desktop: secure,
                                    changed,
                                    pixels: if changed { g.last.clone() } else { Vec::new() },
                                },
                                Err(err) => {
                                    grab = None;
                                    PipeResponse::Error(err)
                                }
                            },
                            None => PipeResponse::Error("Could not capture active desktop".into()),
                        };
                        let _ = reply.send(resp);
                    }
                }
            }
            drop(grab);
            if let Some(d) = desk_handle {
                unsafe {
                    let _ = CloseDesktop(d);
                }
            }
        });
        tx
    }

    fn virtual_desktop() -> RECT {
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

    fn desktop_point(x_norm: f32, y_norm: f32, bounds: Option<RECT>) -> POINT {
        let bounds = bounds.unwrap_or_else(virtual_desktop);
        let scale = |value: f32, start: i32, end: i32| {
            start + (value.clamp(0.0, 1.0) * (end - start - 1).max(0) as f32).round() as i32
        };
        POINT {
            x: scale(x_norm, bounds.left, bounds.right),
            y: scale(y_norm, bounds.top, bounds.bottom),
        }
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

    fn submit_inputs(inputs: &[INPUT]) -> bool {
        unsafe { SendInput(inputs, size_of::<INPUT>() as i32) as usize == inputs.len() }
    }

    fn inject_wire_event(event: WireInputEvent, bounds: Option<RECT>) -> bool {
        const XBUTTON1: u32 = 0x0001;
        const XBUTTON2: u32 = 0x0002;
        const ABSOLUTE_MOVE: MOUSE_EVENT_FLAGS = MOUSE_EVENT_FLAGS(
            MOUSEEVENTF_MOVE.0 | MOUSEEVENTF_ABSOLUTE.0 | MOUSEEVENTF_VIRTUALDESK.0,
        );
        let abs_move = |x_norm: f32, y_norm: f32| {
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
        };
        match event {
            WireInputEvent::MouseMoveRel { dx, dy } => {
                submit_inputs(&[mouse_input(dx, dy, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_MOVE_NOCOALESCE)])
            }
            WireInputEvent::MouseMoveAbs { x_norm, y_norm } => submit_inputs(&[abs_move(x_norm, y_norm)]),
            WireInputEvent::TouchPointer {
                x_norm,
                y_norm,
                action,
                ..
            } => {
                let (first, release) = match action {
                    0 => (MOUSEEVENTF_LEFTDOWN, Some(MOUSEEVENTF_LEFTUP)),
                    1 => (MOUSEEVENTF_LEFTDOWN, None),
                    2 => (MOUSEEVENTF_LEFTUP, None),
                    3 => (MOUSEEVENTF_RIGHTDOWN, Some(MOUSEEVENTF_RIGHTUP)),
                    _ => (MOUSE_EVENT_FLAGS::default(), None),
                };
                let input = [
                    abs_move(x_norm, y_norm),
                    mouse_input(0, 0, 0, first),
                    mouse_input(0, 0, 0, release.unwrap_or_default()),
                ];
                let len = if release.is_some() {
                    3
                } else if action == 4 {
                    1
                } else {
                    2
                };
                submit_inputs(&input[..len])
            }
            WireInputEvent::Unicode { codepoint } => {
                let Some(ch) = char::from_u32(codepoint) else {
                    return true;
                };
                let mut utf16 = [0; 2];
                let mut keys = [INPUT::default(); 4];
                let units = ch.encode_utf16(&mut utf16);
                for (i, &mut unit) in units.iter_mut().enumerate() {
                    keys[i * 2] = key_input(unit, KEYEVENTF_UNICODE);
                    keys[i * 2 + 1] = key_input(unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
                }
                submit_inputs(&keys[..units.len() * 2])
            }
            WireInputEvent::MouseButton { button, pressed } => {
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
                submit_inputs(&[mouse_input(0, 0, data, flags)])
            }
            WireInputEvent::MouseWheel { delta_x, delta_y } => {
                let v = delta_y == 0
                    || submit_inputs(&[mouse_input(0, 0, (-delta_y as i32) as u32, MOUSEEVENTF_WHEEL)]);
                let h = delta_x == 0
                    || submit_inputs(&[mouse_input(0, 0, (delta_x as i32) as u32, MOUSEEVENTF_HWHEEL)]);
                v && h
            }
            WireInputEvent::Key {
                scan_code,
                pressed,
                modifiers: _,
            } => {
                if scan_code == 0 {
                    return true;
                }
                // Num Lock is the odd one: keyboards report it as extended, Windows only injects it as plain.
                let is_extended = (scan_code & 0xFF00) == 0xE000 && scan_code != 0xE045;
                let hw_scan = (scan_code & 0xFF) as u16;
                let mut flags = KEYEVENTF_SCANCODE;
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
                submit_inputs(&[key_input(hw_scan, flags)])
            }
        }
    }

    fn spawn_input_worker() -> mpsc::SyncSender<InputJob> {
        let (tx, rx) = mpsc::sync_channel::<InputJob>(32);
        std::thread::spawn(move || {
            // Desklasso sends the screen's real pixels. Without this, Windows gives scaled ones here
            // and on a 125% or 150% screen every click lands away from Yes and No.
            unsafe {
                let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            let mut desktop_name = String::new();
            let mut desk_handle: Option<HDESK> = None;
            while let Ok(job) = rx.recv() {
                match job {
                    InputJob::Inject {
                        bounds,
                        event,
                        reply,
                    } => {
                        let secure = switch_thread_desktop(&mut desktop_name, &mut desk_handle);
                        let ok = inject_wire_event(event, bounds);
                        let _ = reply.send(PipeResponse::InputAck {
                            ok,
                            secure_desktop: secure,
                        });
                    }
                }
            }
            if let Some(d) = desk_handle {
                unsafe {
                    let _ = CloseDesktop(d);
                }
            }
        });
        tx
    }

    struct PipeStream(HANDLE);

    impl Read for PipeStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut read = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
            unsafe {
                windows::Win32::Storage::FileSystem::ReadFile(
                    self.0,
                    Some(&mut buf[..len as usize]),
                    Some(&mut read),
                    None,
                )
            }
            .map_err(|e| io::Error::other(e.to_string()))?;
            Ok(read as usize)
        }
    }

    impl Write for PipeStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut written = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
            unsafe {
                windows::Win32::Storage::FileSystem::WriteFile(
                    self.0,
                    Some(&buf[..len as usize]),
                    Some(&mut written),
                    None,
                )
            }
            .map_err(|e| io::Error::other(e.to_string()))?;
            Ok(written as usize)
        }

        fn flush(&mut self) -> io::Result<()> {
            unsafe { FlushFileBuffers(self.0) }.map_err(|e| io::Error::other(e.to_string()))
        }
    }

    fn client_is_elevated(pipe: HANDLE) -> bool {
        unsafe {
            let mut pid = 0u32;
            if GetNamedPipeClientProcessId(pipe, &mut pid).is_err() || pid == 0 {
                return false;
            }
            let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return false;
            };
            let mut token = HANDLE::default();
            let opened = OpenProcessToken(proc_handle, TOKEN_QUERY, &mut token);
            let _ = CloseHandle(proc_handle);
            if opened.is_err() {
                return false;
            }
            let mut info = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some((&raw mut info).cast()),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && info.TokenIsElevated != 0
        }
    }

    fn create_secure_pipe() -> Result<HANDLE, String> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // Restrict pipe access strictly to LocalSystem (SY) and elevated Administrators (BA).
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("D:(A;;GA;;;SY)(A;;GA;;;BA)"),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let pipe = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(PIPE_NAME),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                4,
                65_536,
                4 * 1024 * 1024,
                1000,
                Some(&sa),
            )
        };
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
        if pipe == INVALID_HANDLE_VALUE || pipe.is_invalid() {
            return Err("CreateNamedPipeW failed".into());
        }
        Ok(pipe)
    }

    fn run_helper() -> i32 {
        let capture_tx = spawn_capture_worker();
        let input_tx = spawn_input_worker();

        loop {
            let Ok(pipe) = create_secure_pipe() else {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };
            let connected = match unsafe { ConnectNamedPipe(pipe, None) } {
                Ok(()) => true,
                Err(e) => e.code() == ERROR_PIPE_CONNECTED.into(),
            };
            if connected && client_is_elevated(pipe) {
                let mut stream = PipeStream(pipe);
                while let Ok(raw) = read_packet(&mut stream) {
                    let resp = match PipeRequest::decode(&raw) {
                        Ok(PipeRequest::Status) => {
                            if let Some((desk, name, secure)) = active_desktop_info() {
                                unsafe {
                                    let _ = CloseDesktop(desk);
                                }
                                PipeResponse::Status {
                                    protocol_version: PROTO_VERSION,
                                    secure_desktop: secure,
                                    desktop_name: name,
                                }
                            } else {
                                PipeResponse::Error("No active input desktop".into())
                            }
                        }
                        Ok(PipeRequest::Capture {
                            left,
                            top,
                            right,
                            bottom,
                            dst_w,
                            dst_h,
                            draw_cursor,
                        }) => {
                            let (tx, rx) = mpsc::sync_channel(1);
                            if capture_tx
                                .send(CaptureJob::Grab {
                                    bounds: RECT {
                                        left,
                                        top,
                                        right,
                                        bottom,
                                    },
                                    dst_w,
                                    dst_h,
                                    draw_cursor,
                                    reply: tx,
                                })
                                .is_ok()
                            {
                                rx.recv().unwrap_or_else(|_| {
                                    PipeResponse::Error("Capture worker stopped".into())
                                })
                            } else {
                                PipeResponse::Error("Capture worker unavailable".into())
                            }
                        }
                        Ok(PipeRequest::InjectInput { bounds, event }) => {
                            let (tx, rx) = mpsc::sync_channel(1);
                            if input_tx
                                .send(InputJob::Inject {
                                    bounds: bounds.map(|[left, top, right, bottom]| RECT {
                                        left,
                                        top,
                                        right,
                                        bottom,
                                    }),
                                    event,
                                    reply: tx,
                                })
                                .is_ok()
                            {
                                rx.recv().unwrap_or_else(|_| {
                                    PipeResponse::Error("Input worker stopped".into())
                                })
                            } else {
                                PipeResponse::Error("Input worker unavailable".into())
                            }
                        }
                        Err(err) => PipeResponse::Error(err),
                    };
                    if write_packet(&mut stream, &resp.encode()).is_err() {
                        break;
                    }
                }
            }
            unsafe {
                let _ = DisconnectNamedPipe(pipe);
                let _ = CloseHandle(pipe);
            }
        }
    }
}
