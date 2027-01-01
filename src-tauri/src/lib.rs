#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod adaptive_bitrate;
#[cfg(target_os = "android")]
mod android_mouse;
#[cfg(target_os = "windows")]
mod admin;
pub mod audio;
pub mod bitrate;
pub mod capture;
pub mod codec_tiers;
pub mod color;
pub mod commands;
pub mod congestion;
pub mod connections;
pub mod connectivity;
pub mod cursor;
pub mod encoder;
pub mod encoder_quality;
pub mod encoder_recovery;
mod call_sounds;
mod clipboard;
mod file_picker;
mod games;
mod drawing;
mod game_overlay;
mod matroska;
#[cfg(target_os = "windows")]
mod monitor_span;
#[cfg(target_os = "windows")]
mod privacy;
pub mod recording;
mod virtual_display;
pub mod graphics;
pub mod handshake;
pub mod haptics;
pub mod identity;
pub mod input;
pub mod internet;
pub mod jitter_buffer;
pub mod nat_mobility;

#[cfg(target_os = "windows")]
pub mod native_client;
#[cfg(target_os = "linux")]
#[path = "native_client_linux.rs"]
pub mod native_client;

#[cfg(any(target_os = "windows", target_os = "android", target_os = "linux"))]
pub mod native_d3d11;

pub(crate) mod net;
pub mod network;
pub mod nvenc;
#[cfg(target_os = "windows")]
mod nvprefs;
pub mod pacer;
pub mod pacing;
pub(crate) mod presenter;
pub mod presence;
#[cfg(target_os = "linux")]
mod priority_linux;
pub mod protocol;
pub mod qos;
pub mod quality;
pub mod recovery_jitter;
mod relay_probe;
mod report;
mod relay_upgrade;
mod turn_relay;
mod updater;
mod relay_usage;
mod secret_store;
mod service_client;
mod service_proto;
mod cloud_sync;
mod vmax_relay_client;
pub mod voice;
pub mod voice_dsp;
pub mod voice_room;
pub mod vmax_relay_wire;
pub mod signaling;
pub mod social;
mod stream_preview;
pub mod stun;
pub mod telemetry;
pub mod transport;
mod vmax_relay_ice;
pub mod wan_transport;
mod wifi_tuning;

#[cfg(target_os = "android")]
pub mod android_jni;
#[cfg(target_os = "android")]
mod phone;

use commands::AppState;
use getrandom;
use tauri::{Emitter, Manager, WindowEvent};
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

/// Opts the process out of Windows' background power throttling.
///
/// Windows 11 places a process that is not the foreground window under EcoQoS
/// and may coalesce its timers. That starves the capture/encode threads on the
/// host and the WebView's decode/present tasks on the client. The picture stays
/// smooth but arrives hundreds of milliseconds late, which is exactly the
/// "worse when the app is out of focus" symptom. This is a per-process setting,
/// so it covers both roles for the lifetime of the app.
#[cfg(target_os = "windows")]
fn disable_power_throttling() {
    // PROCESS_POWER_THROTTLING_STATE. Declared locally with raw FFI so this
    // stays independent of the windows-crate feature set, matching the crash
    // handler above.
    #[repr(C)]
    struct ProcessPowerThrottlingState {
        version: u32,
        control_mask: u32,
        state_mask: u32,
    }
    const CURRENT_VERSION: u32 = 1;
    const EXECUTION_SPEED: u32 = 0x1;
    const IGNORE_TIMER_RESOLUTION: u32 = 0x4;
    // ProcessPowerThrottling in PROCESS_INFORMATION_CLASS.
    const PROCESS_POWER_THROTTLING: i32 = 4;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetProcessInformation(
            process: *mut std::ffi::c_void,
            information_class: i32,
            information: *mut std::ffi::c_void,
            information_length: u32,
        ) -> i32;
    }

    let mut state = ProcessPowerThrottlingState {
        version: CURRENT_VERSION,
        // Opt out of both EcoQoS execution-speed throttling and background
        // timer coalescing. The latter turns a 1–5 ms network tick into a
        // visibly delayed ping when the window loses focus.
        control_mask: EXECUTION_SPEED | IGNORE_TIMER_RESOLUTION,
        // A clear StateMask bit means "do not throttle".
        state_mask: 0,
    };
    // SAFETY: `state` is a correctly sized PROCESS_POWER_THROTTLING_STATE and
    // outlives the call. Failure is non-fatal: the app still runs throttled.
    let applied = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            PROCESS_POWER_THROTTLING,
            (&raw mut state).cast(),
            std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
        ) == 1
    };
    if !applied {
        tracing::debug!("process power throttling opt-out was not applied");
    }

    // Keep the realtime path ahead of ordinary background work, but do not use
    // REALTIME_PRIORITY_CLASS: Desklasso must never starve input, audio, or the
    // user's foreground applications.
    const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetPriorityClass(process: *mut std::ffi::c_void, priority: u32) -> i32;
    }
    let priority_applied = unsafe {
        SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) == 1
    };
    if !priority_applied {
        tracing::debug!("process above-normal priority was not applied");
    }
}

#[cfg(target_os = "windows")]
fn install_crash_handler() {
    use std::fs::{File, create_dir_all};
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::Once;
    use std::ffi::c_void;

    // Win32 API constants
    const EXCEPTION_EXECUTE_HANDLER: i32 = 1;
    const EXCEPTION_ACCESS_VIOLATION: u32 = 0xC0000005;
    const EXCEPTION_STACK_OVERFLOW: u32 = 0xC00000FD;
    const EXCEPTION_INT_DIVIDE_BY_ZERO: u32 = 0xC0000094;
    const EXCEPTION_BREAKPOINT: u32 = 0x80000003;
    const EXCEPTION_ILLEGAL_INSTRUCTION: u32 = 0xC000001D;

    // Use raw Win32 API via std::ffi to avoid windows crate type complexity
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetUnhandledExceptionFilter(lpTopLevelExceptionFilter: *mut c_void) -> *mut c_void;
        fn GetCurrentProcessId() -> u32;
    }

    #[repr(C)]
    struct ExceptionRecord {
        exception_code: u32,
        exception_flags: u32,
        exception_record: *mut ExceptionRecord,
        exception_address: *mut c_void,
        number_parameters: u32,
        exception_information: [usize; 15],
    }

    #[repr(C)]
    struct ExceptionPointers {
        exception_record: *mut ExceptionRecord,
        context_record: *mut c_void,
    }

    static INIT: Once = Once::new();

    // Crash log directory: %TEMP%\Desklasso (always writable)
    fn crash_log_dir() -> PathBuf {
        std::env::temp_dir().join("Desklasso")
    }

    fn crash_log_path() -> PathBuf {
        crash_log_dir().join("crash.log")
    }

    fn startup_log_path() -> PathBuf {
        crash_log_dir().join("startup.log")
    }

    fn ensure_log_dir() {
        let _ = create_dir_all(crash_log_dir());
    }

    fn write_log(path: &PathBuf, content: &str) {
        ensure_log_dir();
        if let Ok(mut file) = File::options().create(true).append(true).open(path) {
            let _ = writeln!(file, "{}", content);
        }
    }

    INIT.call_once(|| {
        ensure_log_dir();
        // Startup verification log
        write_log(
            &startup_log_path(),
            &format!(
                "[{}] Desklasso crash handler installed (PID: {})",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                unsafe { GetCurrentProcessId() }
            ),
        );

        // 1. Rust panic hook
        std::panic::set_hook(Box::new(|info| {
            write_crash_log("Panic", &format!("{:?}", info), info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())));
        }));

        // 2. Windows unhandled exception filter (catches access violations, stack overflow, etc.)
        unsafe {
            SetUnhandledExceptionFilter(exception_filter as *mut c_void);
        }
    });

    unsafe extern "system" fn exception_filter(pointers: *mut ExceptionPointers) -> i32 {
        if !pointers.is_null() {
            let record = unsafe { &*(*pointers).exception_record };
            let code = record.exception_code;
            let addr = record.exception_address;
            let addr_str = if addr.is_null() {
                "unknown".to_string()
            } else {
                format!("{:p}", addr)
            };
            let desc = match code {
                EXCEPTION_ACCESS_VIOLATION => "Access Violation",
                EXCEPTION_STACK_OVERFLOW => "Stack Overflow",
                EXCEPTION_INT_DIVIDE_BY_ZERO => "Integer Divide by Zero",
                EXCEPTION_BREAKPOINT => "Breakpoint",
                EXCEPTION_ILLEGAL_INSTRUCTION => "Illegal Instruction",
                _ => "Unknown Exception",
            };
            write_crash_log(
                "Native Exception",
                &format!("{} (0x{:08X}) at {}", desc, code, addr_str),
                None,
            );
        }
        EXCEPTION_EXECUTE_HANDLER
    }

    fn write_crash_log(kind: &str, msg: &str, location: Option<String>) {
        use std::fs::File;
        use std::io::Write;
        let path = crash_log_path();
        ensure_log_dir();
        if let Ok(mut file) = File::create(&path) {
            let _ = writeln!(file, "=== Desklasso Crash Report ===");
            let _ = writeln!(file, "Time: {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"));
            let _ = writeln!(file, "Type: {}", kind);
            let _ = writeln!(file, "Message: {}", msg);
            if let Some(loc) = location {
                let _ = writeln!(file, "Location: {}", loc);
            }
            let _ = writeln!(file, "\nBacktrace:\n{}", std::backtrace::Backtrace::force_capture());
        }
        // Also append to a rotating log
        let log_entry = format!(
            "[{}] {} - {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            kind,
            msg
        );
        write_log(&startup_log_path(), &log_entry);
        tracing::error!(type = %kind, message = %msg, "Application crashed");
    }
}

#[cfg(target_os = "android")]
fn android_startup_error(message: &str) {
    use std::ffi::{CString, c_char, c_int};

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    if let Ok(text) = CString::new(message) {
        // Android's logger copies the tag and text before this call returns.
        unsafe { __android_log_write(6, c"Desklasso".as_ptr(), text.as_ptr()) };
    }
}

#[cfg(target_os = "android")]
fn install_crash_handler() {
    std::panic::set_hook(Box::new(|info| {
        android_startup_error(&format!("Rust panic: {info}"));
    }));
}

#[cfg(not(any(target_os = "windows", target_os = "android")))]
fn install_crash_handler() {
    std::panic::set_hook(Box::new(|info| {
        use std::fs::File;
        use std::io::Write;
        use std::path::PathBuf;
        let mut path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
        path.pop();
        path.push("crash.log");
        if let Ok(mut file) = File::create(&path) {
            let _ = writeln!(file, "=== Desklasso Crash Report ===");
            let _ = writeln!(file, "Time: {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"));
            let _ = writeln!(file, "Panic: {:?}", info);
            if let Some(loc) = info.location() {
                let _ = writeln!(file, "Location: {}:{}:{}", loc.file(), loc.line(), loc.column());
            }
            let _ = writeln!(file, "\nBacktrace:\n{}", std::backtrace::Backtrace::force_capture());
        }
        tracing::error!(panic = %info, "Application panicked");
    }));
}

#[cfg(desktop)]
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

#[tauri::command]
async fn set_remote_keyboard(window: tauri::WebviewWindow, visible: bool) -> Result<(), String> {
    call_android_screen(&window, "setKeyboard", visible)
}

/// Runs a `VmaxScreen` method (tools/VmaxScreen.kt) on Android's main thread.
#[cfg(target_os = "android")]
fn call_android_screen(window: &tauri::WebviewWindow, method: &'static str, on: bool) -> Result<(), String> {
    use jni::objects::{JClass, JValue};
    window
        .with_webview(move |webview| {
            webview.jni_handle().exec(move |env, activity, webview| {
                let result = (|| {
                    let name = env.new_string("com.vmax.app.VmaxScreen")?;
                    let class = env
                        .call_method(activity, "getAppClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?
                        .l()?;
                    env.call_static_method(
                        JClass::from(class),
                        method,
                        "(Landroid/app/Activity;Landroid/webkit/WebView;Z)V",
                        &[JValue::Object(activity), JValue::Object(webview), JValue::Bool(on.into())],
                    )?;
                    Ok::<_, jni::errors::Error>(())
                })();
                if let Err(error) = result {
                    let _ = env.exception_clear();
                    tracing::warn!(%error, method, "Android screen control failed");
                }
            });
        })
        .map_err(|error| error.to_string())
}

#[cfg(not(target_os = "android"))]
fn call_android_screen(_: &tauri::WebviewWindow, _: &'static str, _: bool) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
async fn set_stream_immersive(window: tauri::WebviewWindow, active: bool) -> Result<(), String> {
    call_android_screen(&window, "setStreaming", active)
}

/// Turns an Android viewer upright while a stream plays, or back on its side.
#[tauri::command]
async fn set_stream_upright(window: tauri::WebviewWindow, active: bool) -> Result<(), String> {
    call_android_screen(&window, "setUpright", active)
}

/// Goes on showing the stream in a small window over other Android apps.
#[tauri::command]
async fn enter_small_window(window: tauri::WebviewWindow) -> Result<(), String> {
    call_android_screen(&window, "setSmallWindow", true)
}

/// Captures a USB or Bluetooth mouse on an Android viewer, or releases it.
#[tauri::command]
async fn set_mouse_capture(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, commands::AppState>,
    active: bool,
) -> Result<(), String> {
    #[cfg(target_os = "android")]
    if active {
        android_mouse::start(state.active_tx.clone(), state.seq_counter.clone());
    }
    #[cfg(not(target_os = "android"))]
    let _ = &state;
    call_android_screen(&window, "setMouseCapture", active)
}

#[tauri::command]
fn autostart_enabled(app: tauri::AppHandle) -> Result<bool, String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        app.autolaunch().is_enabled().map_err(|e| e.to_string())
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Ok(false)
    }
}

#[tauri::command]
fn set_autostart(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        let manager = app.autolaunch();
        if enabled {
            manager.enable()
        } else {
            manager.disable()
        }
        .map_err(|e| e.to_string())
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, enabled);
        Err("Autostart is available on desktop".into())
    }
}

/// Up to 8.1 the entry that starts Desklasso with the system was called VmaX.
#[cfg(desktop)]
fn rename_autostart(app: &tauri::AppHandle) {
    use tauri_plugin_autostart::ManagerExt;
    let old = std::env::current_exe().ok()
        .and_then(|exe| auto_launch::AutoLaunchBuilder::new().set_app_name("VmaX").set_app_path(exe.to_str()?).build().ok());
    let Some(old) = old else { return };
    if old.is_enabled().unwrap_or(false) && let Err(error) = app.autolaunch().enable() {
        tracing::warn!(%error, "could not rename the autostart entry");
        return;
    }
    let _ = old.disable();
}

#[tauri::command]
fn run_as_admin_enabled() -> bool {
    #[cfg(target_os = "windows")]
    return admin::enabled();
    #[cfg(not(target_os = "windows"))]
    false
}

#[tauri::command]
fn set_run_as_admin(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return admin::set_enabled(enabled);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enabled;
        Err("Running as administrator is available on Windows.".into())
    }
}

/// On Windows the main window is opened here rather than from the config, so
/// WebView2 can draw with OpenGL or Vulkan when Direct3D 11 does not work.
#[cfg(target_os = "windows")]
fn open_main_window(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let requested = app
        .path()
        .app_local_data_dir()
        .map_or(graphics::Backend::Auto, |dir| graphics::load_choice(&dir));
    let startup = graphics::choose_startup(requested);
    let Some(config) = app.config().app.windows.iter().find(|window| window.label == "main") else {
        return Ok(());
    };
    let base = config.additional_browser_args.clone().unwrap_or_default();
    let args = game_overlay::WEBVIEW_ARGS.get_or_init(|| graphics::webview_args(&base, startup.angle));
    tauri::WebviewWindowBuilder::from_config(app.handle(), config)?
        .additional_browser_args(args)
        .build()?;
    tracing::info!(
        requested = requested.label(),
        angle = startup.angle.unwrap_or("default"),
        "viewer graphics chosen"
    );
    Ok(())
}

/// Links may start with the app's name. The rest of Desklasso knows them as `vmax://`, which
/// versions up to 8.1 need.
/// shortcut: Desklasso still writes vmax:// links; switch once those versions are gone.
fn open_link(app: &tauri::AppHandle, url: &str) {
    let url = url.strip_prefix("desklasso://").map_or_else(|| url.to_owned(), |rest| format!("vmax://{rest}"));
    if !cloud_sync::take_auth_link(&url) {
        presence::queue_link(app, &url);
    }
}

fn setup_app(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use tauri_plugin_deep_link::DeepLinkExt;
    #[cfg(target_os = "windows")]
    open_main_window(app)?;
    #[cfg(target_os = "windows")]
    admin::accept_forwarded_links();
    let handle = app.handle().clone();
    #[cfg(target_os = "windows")]
    std::thread::spawn(virtual_display::restore_after_crash);
    if let Ok(dir) = app.path().app_local_data_dir() {
        secret_store::init(dir.join("relay-secrets.bin"));
        relay_usage::init(dir.join("relay-usage.json"));
    }
    if let Err(error) = presence::device(&handle) {
        tracing::warn!(%error, "device identity initialization failed");
    }
    #[cfg(any(windows, target_os = "linux"))]
    if let Err(error) = app.deep_link().register_all() {
        tracing::warn!(%error, "could not register invite links");
    }
    let links = handle.clone();
    app.deep_link().on_open_url(move |event| {
        for url in event.urls() {
            open_link(&links, url.as_str());
        }
    });
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        for url in urls {
            open_link(&handle, url.as_str());
        }
    }
    // Not under `tauri dev`, which would start the development copy with the system.
    #[cfg(desktop)]
    if !cfg!(debug_assertions) {
        rename_autostart(app.handle());
    }
    #[cfg(desktop)]
    {
        fn show(app: &tauri::AppHandle) {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }
        let open = MenuItem::with_id(app, "show", "Open Desklasso", true, None::<&str>)?;
        let copy = MenuItem::with_id(
            app,
            "copy_invite",
            "Copy Quick Invite Link",
            true,
            None::<&str>,
        )?;
        let toggle = MenuItem::with_id(app, "toggle_host", "Toggle Hosting", true, None::<&str>)?;
        let mute = MenuItem::with_id(app, "mute", "Mute or Unmute Microphone", true, Some("Ctrl+Shift+F9"))?;
        let quit = MenuItem::with_id(app, "quit", "Quit Desklasso", true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&open, &copy, &toggle, &mute, &quit])?;
        let mut tray = TrayIconBuilder::new()
            .tooltip("Desklasso")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, event| match event.id.as_ref() {
                "show" => show(app),
                "quit" => app.exit(0),
                // The page knows which voice chat is on.
                "mute" => {
                    let _ = app.emit("vmax://overlay-key", "mute");
                }
                "toggle_host" => {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        // Starting shows the window, where a failed start is explained.
                        let hosting = commands::get_network_snapshot(app.state()).await.is_ok_and(|now| {
                            now.role == Some(network::SessionRole::Host)
                                && !matches!(now.phase, network::ConnectionPhase::Idle | network::ConnectionPhase::Disconnected | network::ConnectionPhase::Failed)
                        });
                        if !hosting {
                            show(&app);
                        }
                        // The settings to host with are the window's, so it does the work.
                        let _ = app.emit("vmax://toggle-host", ());
                    });
                }
                "copy_invite" => {
                    use tauri_plugin_clipboard_manager::ClipboardExt;
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let result = commands::live_invite(app.state()).await.and_then(|link| {
                            // The same web form as webInvite in src/lib/inviteLink.ts.
                            let link = link.replacen("vmax://join/", "https://vibexme.github.io/Desklasso/join.html#", 1);
                            app.clipboard().write_text(link).map_err(|e| e.to_string())
                        });
                        if let Err(error) = result {
                            show(&app);
                            let _ = app.emit("vmax://tray-error", error);
                        }
                    });
                }
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    show(tray.app_handle());
                }
            });
        if let Some(icon) = app.default_window_icon().cloned() {
            tray = tray.icon(icon);
        }
        tray.build(app)?;
        if std::env::args_os().any(|arg| arg == "--minimized")
            && let Some(window) = app.get_webview_window("main")
        {
            let _ = window.hide();
        }
    }
    Ok(())
}

/// WebKitGTK's DMA-BUF renderer shows a blank window, or ends with a Wayland error, on NVIDIA's own
/// driver. The WebKitGTK inside the AppImage cannot use it on newer distros at all.
#[cfg(target_os = "linux")]
fn avoid_blank_window() {
    const RENDERER: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
    let nvidia = std::path::Path::new("/proc/driver/nvidia/version").exists();
    if (nvidia || std::env::var_os("APPIMAGE").is_some()) && std::env::var_os(RENDERER).is_none_or(|value| value.is_empty()) {
        // SAFETY: called first in `run`, before any other thread exists.
        unsafe { std::env::set_var(RENDERER, "1") };
    }
}

/// The AppImage carries GStreamer 1.20 and its plugins; the system may have another GStreamer.
#[cfg(target_os = "linux")]
fn prepare_appimage_environment() {
    let (Some(appdir), Some(_)) = (std::env::var_os("APPDIR"), std::env::var_os("APPIMAGE")) else {
        return;
    };
    let unset = |name: &str| std::env::var_os(name).is_none_or(|value| value.is_empty());
    // A separate plugin list, so the bundled and the system GStreamer stop rewriting each other's.
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join(".cache")));
    let bundled = std::path::Path::new(&appdir).join("usr/lib/gstreamer-1.0").is_dir();
    // SAFETY: called first in `run`, before any other thread exists.
    unsafe {
        if bundled && unset("GST_REGISTRY_1_0") && unset("GST_REGISTRY") && let Some(cache) = cache {
            std::env::set_var("GST_REGISTRY_1_0", cache.join("vmax/gstreamer-1.0-appimage.bin"));
        }
    }
    // libva comes from the system, to match its graphics drivers. Software decoding needs it too,
    // so a system without it gets the AppImage's copy.
    let fallback = std::path::Path::new(&appdir).join("usr/lib/vmax-fallback");
    if fallback.is_dir() && !load_library(std::path::Path::new("libva.so.2"), false) {
        for name in ["libva.so.2", "libva-drm.so.2", "libva-x11.so.2", "libva-wayland.so.2"] {
            // Loaded by path now, so every library that needs it later finds it already loaded.
            load_library(&fallback.join(name), true);
        }
        // The plugin scanner and WebKit's processes find it through their search path.
        let mut path = std::ffi::OsString::from(&fallback);
        if let Some(existing) = std::env::var_os("LD_LIBRARY_PATH").filter(|p| !p.is_empty()) {
            path.push(":");
            path.push(existing);
        }
        // SAFETY: still before any other thread exists.
        unsafe { std::env::set_var("LD_LIBRARY_PATH", path) };
    }
}

/// Loads a shared library and keeps it loaded; `global` lets later libraries use its symbols.
#[cfg(target_os = "linux")]
fn load_library(path: &std::path::Path, global: bool) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mode = libc::RTLD_NOW | if global { libc::RTLD_GLOBAL } else { libc::RTLD_LOCAL };
    // SAFETY: a valid C string; the handle is never closed, so nothing it loads goes away.
    !unsafe { libc::dlopen(name.as_ptr(), mode) }.is_null()
}

/// A window program has no console of its own; this writes to the one it was started from.
#[cfg(target_os = "windows")]
fn attach_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: takes no pointers. It fails when there is no such console, and then nothing is shown.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    {
        // NVIDIA's encoder counts graphics cards in slot order, as the GPU picker lists them.
        if std::env::var_os("CUDA_DEVICE_ORDER").is_none() {
            // SAFETY: first in `run`, before any other thread exists.
            unsafe { std::env::set_var("CUDA_DEVICE_ORDER", "PCI_BUS_ID") };
        }
        avoid_blank_window();
        prepare_appimage_environment();
        if std::env::args_os().any(|arg| arg == "--self-test") {
            std::process::exit(commands::linux_self_test());
        }
        if std::env::args_os().any(|arg| arg == "--benchmark") {
            std::process::exit(commands::print_benchmark());
        }
    }
    #[cfg(target_os = "windows")]
    if std::env::args_os().any(|arg| arg == nvprefs::HELPER_ARG) {
        std::process::exit(nvprefs::apply_exit_code());
    }
    #[cfg(target_os = "windows")]
    if std::env::args_os().any(|arg| arg == "--self-test") {
        attach_console();
        std::process::exit(report::windows_self_test());
    }
    #[cfg(target_os = "windows")]
    if std::env::args_os().any(|arg| arg == "--benchmark") {
        attach_console();
        std::process::exit(commands::print_benchmark());
    }
    // Not under `tauri dev`, which would lose track of the relaunched process.
    #[cfg(target_os = "windows")]
    if !cfg!(debug_assertions) && (admin::continue_as_desklasso() || admin::take_over_startup()) {
        return;
    }

    #[cfg(target_os = "android")]
    install_crash_handler();

    // Prime the Windows OS RNG before rustls/aws-lc-rs initializes its entropy
    // source, preventing a JitterEntropy panic on systems where the CNG RNG
    // has not yet been primed.
    let _ = getrandom::getrandom(&mut [0u8; 32]);

    // Both the `ring` and `aws-lc-rs` rustls features are enabled transitively,
    // so rustls cannot choose a provider itself. Install `ring` once before any
    // TLS/reqwest client is built.
    signaling::ensure_rustls_provider();

    // Install crash logging for both Rust panics AND native Windows exceptions (access violations, etc.)
    #[cfg(not(target_os = "android"))]
    install_crash_handler();

    // Latency must not depend on window focus: keep capture/encode and the
    // WebView pipeline out of Windows' background EcoQoS throttling.
    #[cfg(target_os = "windows")]
    disable_power_throttling();

    let _ = tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with(tracing_subscriber::fmt::layer())
        .with(report::ProblemLog)
        .try_init();

    // Keeps NVIDIA clocks up so NVENC holds 60 FPS on a quiet desktop.
    #[cfg(target_os = "windows")]
    std::thread::spawn(nvprefs::prefer_max_performance);

    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));
    #[cfg(desktop)]
    let builder = builder
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args(["--minimized"])
                .app_name("Desklasso")
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init());
    let result = builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_deep_link::init())
        .manage(file_picker::PickedFiles::default())
        .manage(AppState::default())
        .manage(presence::PresenceState::default())
        .setup(setup_app)
        .on_window_event(|window, event| {
            #[cfg(desktop)]
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
            #[cfg(not(desktop))]
            let _ = (window, event);
        })
        .invoke_handler(tauri::generate_handler![
            commands::relay_secrets_status,
            commands::save_relay_secrets,
            commands::sync_status,
            commands::sync_password_reset,
            commands::sync_email_sign_in,
            commands::sync_google_sign_in,
            commands::sync_sign_out,
            commands::sync_upload,
            commands::sync_restore,
            commands::account_publish_device,
            commands::account_devices,
            net::wake::wake_listen,
            net::wake::wake_device,
            updater::check_for_update,
            updater::install_update,
            updater::restart_to_update,
            commands::account_save_settings,
            commands::account_load_settings,
            presence::identity_summary,
            presence::take_deep_link,
            autostart_enabled,
            set_autostart,
            run_as_admin_enabled,
            set_run_as_admin,
            set_remote_keyboard,
            set_stream_immersive,
            set_mouse_capture,
            enter_small_window,
            set_stream_upright,
            #[cfg(target_os = "windows")]
            monitor_span::span_monitors,
            commands::start_host_session,
            commands::list_host_displays,
            commands::list_encoder_gpus,
            commands::list_host_audio_outputs,
            commands::set_guest_screens,
            commands::prepare_internet,
            commands::controller_driver_status,
            commands::install_controller_driver,
            commands::restart_as_administrator,
            commands::uac_service_status,
            commands::control_uac_service,
            commands::join_session,
            commands::stop_session,
            commands::get_network_snapshot,
            commands::get_saved_connections,
            commands::update_saved_connections,
            commands::toggle_local_signaling,
            commands::scan_lan_hosts,
            commands::list_relay_rooms,
            commands::test_media_relay,
            commands::test_turn_relay,
            commands::send_probe_packet,
            commands::subscribe_stream_frames,
            commands::acknowledge_stream_frame,
            commands::unsubscribe_stream_frames,
            commands::send_input_event,
            commands::set_fullscreen_keyboard_capture,
            commands::send_remote_text,
            commands::type_clipboard,
            commands::set_stream_input_paused,
            commands::set_host_only_input,
            commands::take_input_back,
            commands::is_chromebook,
            commands::set_exclusive_input,
            file_picker::pick_files,
            file_picker::read_picked,
            file_picker::close_picked,
            game_overlay::set_game_overlay,
            clipboard::set_clipboard_sharing,
            recording::start_recording,
            #[cfg(target_os = "windows")]
            privacy::set_privacy,
            recording::stop_recording,
            recording::whole_picture,
            recording::save_screenshot,
            games::share_games,
            games::list_games,
            games::start_game,
            virtual_display::virtual_display,
            social::ask_games,
            social::ask_start_game,
            social::ask_control,
            social::send_drawing,
            voice::set_push_to_talk,
            voice::push_to_talk_down,
            voice::set_app_keys,
            audio::set_stream_volume,
            voice_dsp::set_voice_options,
            voice_dsp::voice_level,
            voice_room::voice_room,
            voice_room::voice_room_join,
            voice_room::voice_room_leave,
            voice_room::voice_room_me,
            voice_room::voice_room_volume,
            voice_room::voice_room_watch,
            voice_room::voice_room_preview,
            stream_preview::look_at_stream,
            voice_room::voice_stats,
            social::send_chat,
            social::send_reaction,
            social::send_typing,
            social::send_profile,
            social::offer_file,
            social::answer_file,
            social::send_file_part,
            social::cancel_file,
            social::set_voice,
            social::set_person_volume,
            social::sound_devices,
            call_sounds::play_call_sound,
            call_sounds::ring_call,
            social::set_sound_devices,
            qos::set_qos,
            qos::qos_status,
            commands::set_guest_slot_permissions,
            commands::set_guest_control,
            commands::remove_guest,
            commands::one_time_invite,
            commands::browser_invite,
            commands::nat_type,
            commands::notify_if_away,
            commands::save_diagnostics,
            report::finish_report,
            commands::run_benchmark,
            report::note_page_problem,
            commands::set_viewer_label,
            commands::account_friends,
            commands::answer_join_request,
            commands::set_touch_gamepad,
            commands::report_client_capabilities,
            commands::viewer_refresh_hz,
            commands::request_keyframe,
            commands::set_stream_bitrate_limit,
            commands::switch_host_display,
            commands::reconnect_stream_gamepad,
            commands::native_video_state,
            commands::report_client_decode_latency,
            commands::set_constant_fps_mode,
            commands::update_runtime_audio_denoise,
            commands::update_settings,
            commands::graphics_backends,
            commands::set_smoothest,
            commands::set_haptics_enabled,
            commands::get_haptics_settings,

            #[cfg(target_os = "windows")]
            commands::native_d3d11_backend_state,
            #[cfg(target_os = "windows")]
            commands::native_video_problem,
            #[cfg(any(target_os = "windows", target_os = "android", target_os = "linux"))]
            commands::layout_native_video,

            commands::get_crash_log,
            commands::get_startup_log,
        ])
        .build(tauri_context::get());

    match result {
        Ok(app) => app.run(|handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                handle.state::<AppState>().stop_internet_on_exit();
            }
        }),
        Err(err) => {
            #[cfg(target_os = "android")]
            android_startup_error(&format!("Could not start Desklasso: {err}"));
            tracing::error!(error = %err, "error while running Desklasso application");
        }
    }
}

/// Tauri context generation.
///
/// Every target, Android included, uses the macro. The hand-written
/// `Context::new` variant that `build.rs` used to emit for Android was written
/// against an older Tauri API (`PatternKind`, the `semver` crate, a different
/// `Context::new` signature) and could no longer compile, which is why the
/// mobile build broke as soon as that generated file was regenerated.
mod tauri_context {
    pub fn get() -> tauri::Context<tauri::Wry> {
        tauri::generate_context!()
    }
}
