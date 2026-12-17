//! Graphics backend selection and the low-latency graphics device policy.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// Pick the best available: D3D12 when present, else D3D11.
    Auto,
    D3D11,
    D3D12,
    Vulkan,
    /// The viewer draws through the graphics driver's OpenGL, for cards whose
    /// Direct3D 11 and Vulkan drivers are missing or broken.
    OpenGl,
}

impl Backend {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "d3d11" => Self::D3D11,
            "d3d12" => Self::D3D12,
            "vulkan" => Self::Vulkan,
            "opengl" | "gl" => Self::OpenGl,
            _ => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::D3D11 => "D3D11",
            Self::D3D12 => "D3D12",
            Self::Vulkan => "Vulkan",
            Self::OpenGl => "OpenGL",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::D3D11 => "d3d11",
            Self::D3D12 => "d3d12",
            Self::Vulkan => "vulkan",
            Self::OpenGl => "opengl",
        }
    }
}

/// How the Windows viewer (WebView2) draws, as `--use-angle=` takes it.
/// `None` keeps WebView2's own Direct3D 11 drawing.
pub fn webview_angle(requested: Backend, d3d11: bool, vulkan: bool) -> Option<&'static str> {
    match requested {
        Backend::OpenGl => Some("gl"),
        Backend::Vulkan if vulkan => Some("vulkan"),
        // Without a hardware Direct3D 11 device WebView2 falls back to drawing
        // on the CPU; the card's OpenGL driver is the faster way out.
        _ if !d3d11 => Some("gl"),
        _ => None,
    }
}

/// WebView2 arguments for the chosen drawing path. A `--use-angle` already in
/// `base` is replaced, so the setting always wins.
pub fn webview_args(base: &str, angle: Option<&str>) -> String {
    let mut args: Vec<&str> = base
        .split_whitespace()
        .filter(|arg| !arg.starts_with("--use-angle"))
        .collect();
    let angle = angle.map(|backend| format!("--use-angle={backend}"));
    args.extend(angle.as_deref());
    args.join(" ")
}

const CHOICE_FILE: &str = "graphics-backend.txt";

/// The viewer's drawing path is fixed when its window opens, so the choice is
/// kept on disk for the next start.
pub fn save_choice(dir: &std::path::Path, requested: Backend) -> std::io::Result<()> {
    let path = dir.join(CHOICE_FILE);
    if std::fs::read_to_string(&path).is_ok_and(|saved| Backend::parse(&saved) == requested) {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    std::fs::write(path, requested.key())
}

pub fn load_choice(dir: &std::path::Path) -> Backend {
    std::fs::read_to_string(dir.join(CHOICE_FILE)).map_or(Backend::Auto, |saved| Backend::parse(&saved))
}

/// What the viewer was opened with this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Startup {
    pub requested: Backend,
    pub angle: Option<&'static str>,
}

static STARTUP: std::sync::OnceLock<Startup> = std::sync::OnceLock::new();

pub fn set_startup(startup: Startup) {
    let _ = STARTUP.set(startup);
}

pub fn startup() -> Option<Startup> {
    STARTUP.get().copied()
}

/// The native Direct3D 11 viewer stays off when the viewer was opened on
/// OpenGL or Vulkan: the user or this PC said Direct3D 11 does not work.
pub fn native_d3d11_allowed() -> bool {
    startup().is_none_or(|startup| startup.angle.is_none())
}

/// Picks how the viewer draws this run and remembers it.
#[cfg(target_os = "windows")]
pub fn choose_startup(requested: Backend) -> Startup {
    let vulkan = has_export("vulkan-1.dll", "vkCreateInstance");
    let startup = Startup { requested, angle: webview_angle(requested, hardware_d3d11(), vulkan) };
    set_startup(startup);
    startup
}

/// Whether the graphics card's driver gives a hardware Direct3D 11 device.
/// Asked once per run; creating a device takes a few milliseconds.
#[cfg(target_os = "windows")]
pub fn hardware_d3d11() -> bool {
    static WORKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WORKS.get_or_init(create_hardware_d3d11)
}

#[cfg(target_os = "windows")]
fn create_hardware_d3d11() -> bool {
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_11_0,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };
    let levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            None,
            None,
            None,
        )
    }
    .is_ok()
}

#[cfg(not(target_os = "windows"))]
pub fn hardware_d3d11() -> bool {
    false
}

/// What this machine can actually create.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendCaps {
    pub d3d11: bool,
    pub d3d12: bool,
    pub vulkan: bool,
    pub opengl: bool,
    /// How the viewer draws this run.
    pub viewer: &'static str,
    /// Backend the capture path will use for the requested setting.
    pub effective: &'static str,
    /// Why the effective backend differs from the requested one.
    pub note: &'static str,
}

#[cfg(target_os = "windows")]
fn has_export(dll: &str, symbol: &str) -> bool {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{PCSTR, PCWSTR};

    let wide: Vec<u16> = dll.encode_utf16().chain(std::iter::once(0)).collect();
    let Ok(name) = std::ffi::CString::new(symbol) else {
        return false;
    };
    unsafe {
        let Ok(module) = LoadLibraryW(PCWSTR(wide.as_ptr())) else {
            return false;
        };
        GetProcAddress(module, PCSTR(name.as_ptr() as *const u8)).is_some()
    }
}

#[cfg(not(target_os = "windows"))]
fn has_export(_dll: &str, _symbol: &str) -> bool {
    false
}

fn viewer_label(angle: Option<&str>) -> &'static str {
    match angle {
        Some("gl") => "OpenGL",
        Some("vulkan") => "Vulkan",
        _ => "Direct3D 11",
    }
}

/// Probe the process for available graphics APIs.
pub fn probe() -> BackendCaps {
    #[cfg(target_os = "windows")]
    {
        let d3d11 = hardware_d3d11();
        let vulkan = has_export("vulkan-1.dll", "vkCreateInstance");
        let angle = startup().and_then(|startup| startup.angle);
        BackendCaps {
            d3d11,
            d3d12: has_export("d3d12.dll", "D3D12CreateDevice"),
            vulkan,
            opengl: has_export("opengl32.dll", "wglCreateContext"),
            viewer: viewer_label(angle),
            effective: if d3d11 { "D3D11" } else { "OpenGL" },
            note: if d3d11 {
                "Screen sharing uses Direct3D 11; the viewer can switch to Vulkan or OpenGL"
            } else {
                "No working Direct3D 11 driver: the viewer draws with OpenGL"
            },
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        BackendCaps {
            d3d11: false,
            d3d12: false,
            vulkan: has_export("libvulkan.so.1", "vkCreateInstance"),
            opengl: true,
            viewer: "OpenGL",
            effective: "OpenGL",
            note: "The viewer draws with OpenGL and falls back to the CPU",
        }
    }
}


/// Resolve a requested backend to the one the capture path will use.
pub fn effective(requested: Backend) -> (Backend, &'static str) {
    let caps = probe();
    match requested {
        Backend::Auto => (Backend::D3D11, "auto: lowest-latency zero-copy path"),
        Backend::D3D11 => (Backend::D3D11, "D3D11 approved"),
        Backend::D3D12 if caps.d3d12 => (
            Backend::D3D12,
            "D3D12 detected; capture still uses D3D11 duplication",
        ),
        Backend::Vulkan if caps.vulkan => (
            Backend::Vulkan,
            "Vulkan detected; capture still uses D3D11 duplication",
        ),
        Backend::D3D12 => (Backend::D3D11, "D3D12 unavailable on this machine"),
        Backend::Vulkan => (Backend::D3D11, "Vulkan loader unavailable"),
        Backend::OpenGl => (Backend::D3D11, "viewer uses OpenGL; capture still uses D3D11 duplication"),
    }
}

/// One-frame-deep frame latency on the DXGI device. Must be called once the
/// device exists; a failure is non-fatal on old drivers.
#[cfg(target_os = "windows")]
pub fn apply_d3d11_latency_policy(device: &windows::Win32::Graphics::Direct3D11::ID3D11Device) {
    use windows::Win32::Graphics::Dxgi::IDXGIDevice1;
    use windows::core::Interface;
    if let Ok(dxgi) = device.cast::<IDXGIDevice1>() {
        let _ = unsafe { dxgi.SetMaximumFrameLatency(1) };
    }
}

#[cfg(not(target_os = "windows"))]
pub fn apply_d3d11_latency_policy<T>(_device: &T) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_parsing_is_forgiving() {
        assert_eq!(Backend::parse("D3D12"), Backend::D3D12);
        assert_eq!(Backend::parse(" vulkan "), Backend::Vulkan);
        assert_eq!(Backend::parse("d3d11"), Backend::D3D11);
        assert_eq!(Backend::parse("garbage"), Backend::Auto);
        assert_eq!(Backend::Auto.label(), "Auto");
        assert_eq!(Backend::parse("OpenGL"), Backend::OpenGl);
        assert_eq!(Backend::parse("gl"), Backend::OpenGl);
    }

    #[test]
    fn the_viewer_falls_back_to_opengl_when_direct3d_11_does_not_work() {
        for requested in [Backend::Auto, Backend::D3D11, Backend::D3D12] {
            assert_eq!(webview_angle(requested, true, true), None);
            assert_eq!(webview_angle(requested, false, true), Some("gl"));
        }
        assert_eq!(webview_angle(Backend::Vulkan, true, true), Some("vulkan"));
        assert_eq!(webview_angle(Backend::Vulkan, false, true), Some("vulkan"));
        // No Vulkan driver: Direct3D 11 if it works, otherwise OpenGL.
        assert_eq!(webview_angle(Backend::Vulkan, true, false), None);
        assert_eq!(webview_angle(Backend::Vulkan, false, false), Some("gl"));
        assert_eq!(webview_angle(Backend::OpenGl, true, true), Some("gl"));
    }

    #[test]
    fn webview_arguments_keep_the_app_flags_and_take_the_choice() {
        let base = "--disable-features=msWebOOUI --autoplay-policy=no-user-gesture-required";
        assert_eq!(webview_args(base, None), base);
        assert_eq!(
            webview_args(base, Some("gl")),
            format!("{base} --use-angle=gl")
        );
        assert_eq!(
            webview_args("--use-angle=d3d11  --x", Some("vulkan")),
            "--x --use-angle=vulkan"
        );
    }

    #[test]
    fn the_choice_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("vmax-graphics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_choice(&dir), Backend::Auto);
        save_choice(&dir, Backend::OpenGl).expect("save");
        assert_eq!(load_choice(&dir), Backend::OpenGl);
        save_choice(&dir, Backend::Vulkan).expect("save");
        assert_eq!(load_choice(&dir), Backend::Vulkan);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_never_reports_an_impossible_effective_backend() {
        let caps = probe();
        let (backend, note) = effective(Backend::Auto);
        assert!(!note.is_empty());
        if !caps.d3d12 {
            assert_eq!(effective(Backend::D3D12).0, Backend::D3D11);
        }
        if !caps.vulkan {
            assert_eq!(effective(Backend::Vulkan).0, Backend::D3D11);
        }
        assert!(matches!(
            backend,
            Backend::D3D11 | Backend::D3D12 | Backend::Vulkan
        ));
    }

    #[test]
    fn caps_serialize_for_the_ui() {
        let json = serde_json::to_value(probe()).expect("serialize");
        for key in ["d3d11", "d3d12", "vulkan", "opengl", "viewer", "effective", "note"] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
    }
}
