// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // After an update the old version starts this one, and only one Desklasso may run at a time.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    if let Some(pid) = std::env::args()
        .nth(1)
        .and_then(|arg| arg.strip_prefix("--wait-for-vmax=")?.parse::<u32>().ok())
        && pid != std::process::id()
    {
        #[cfg(target_os = "windows")]
        {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::{
                OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
            };
            if let Ok(process) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
                unsafe {
                    let _ = WaitForSingleObject(process, 15_000);
                    let _ = CloseHandle(process);
                }
            }
        }
        #[cfg(target_os = "linux")]
        for _ in 0..150 {
            if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    vmax_lib::run()
}
