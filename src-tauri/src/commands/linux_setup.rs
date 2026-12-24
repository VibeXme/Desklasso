//! What a Linux PC needs for Desklasso to share its screen and encode, checked on the PC itself so
//! an error can name the missing package instead of only GStreamer's or PipeWire's words.
use std::path::Path;

/// The desktop's own screen sharing portal, by `XDG_CURRENT_DESKTOP` (for example
/// "Hyprland", "KDE" or "ubuntu:GNOME"). Most distributions call the package the same.
pub(super) fn portal_backend(desktop: &str) -> Option<&'static str> {
    let names: Vec<String> = desktop.split(':').map(|name| name.trim().to_ascii_lowercase()).collect();
    let has = |wanted: &[&str]| names.iter().any(|name| wanted.contains(&name.as_str()));
    if has(&["hyprland"]) {
        Some("xdg-desktop-portal-hyprland")
    } else if has(&["kde"]) {
        Some("xdg-desktop-portal-kde")
    } else if has(&["cosmic"]) {
        Some("xdg-desktop-portal-cosmic")
    } else if has(&["gnome", "unity", "pantheon", "budgie", "niri"]) {
        // niri and Budgie use GNOME's screen sharing portal.
        Some("xdg-desktop-portal-gnome")
    } else if has(&["sway", "river", "wayfire", "labwc", "dwl", "hikari", "wlroots", "mango", "qtile"]) {
        Some("xdg-desktop-portal-wlr")
    } else {
        None
    }
}

fn desktop() -> String {
    std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
}

/// The installed portals that can share a screen, read from their description files.
pub(super) fn screencast_portals(dirs: &[&Path]) -> Vec<String> {
    let mut found: Vec<String> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "portal"))
        .filter(|entry| {
            std::fs::read_to_string(entry.path()).is_ok_and(|text| {
                text.lines().any(|line| {
                    line.trim_start().starts_with("Interfaces")
                        && line.contains("org.freedesktop.impl.portal.ScreenCast")
                })
            })
        })
        .filter_map(|entry| Some(entry.path().file_stem()?.to_str()?.to_owned()))
        .collect();
    found.sort();
    found.dedup();
    found
}

const PORTAL_DIRS: [&str; 2] = ["/usr/share/xdg-desktop-portal/portals", "/usr/local/share/xdg-desktop-portal/portals"];

fn installed_screencast_portals() -> Vec<String> {
    let dirs: Vec<&Path> = PORTAL_DIRS.iter().map(Path::new).collect();
    screencast_portals(&dirs)
}

/// Whether the user's PipeWire is running, by its socket.
fn pipewire_running() -> Option<bool> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(Path::new(&runtime).join("pipewire-0").exists())
}

/// What a Wayland desktop needs to share the screen, as one sentence for an error.
pub(super) fn screen_share_needs(desktop: &str, portals: &[String], pipewire: Option<bool>) -> String {
    let backend = portal_backend(desktop);
    if pipewire == Some(false) {
        return "PipeWire is not running. Install pipewire and wireplumber (Arch: pacman -S pipewire wireplumber), \
                then log out and back in."
            .into();
    }
    if portals.is_empty() {
        return match backend {
            Some(backend) => format!(
                "No screen sharing portal is installed. Install xdg-desktop-portal and {backend}, then log out and back in."
            ),
            None => "No screen sharing portal is installed. Install xdg-desktop-portal and your desktop's portal \
                     (for example xdg-desktop-portal-wlr, -gnome, -kde or -hyprland), then log out and back in."
                .into(),
        };
    }
    match backend {
        Some(backend) if !portals.iter().any(|portal| backend.ends_with(&format!("-{portal}"))) => format!(
            "Your desktop's own portal, {backend}, is not installed (found: {}). Install it, then log out and back in.",
            portals.join(", ")
        ),
        Some(backend) => format!(
            "Check that pipewire, xdg-desktop-portal and {backend} are up to date and running \
             (systemctl --user restart xdg-desktop-portal)."
        ),
        None => "Check that pipewire, xdg-desktop-portal and your desktop's portal are up to date and running \
                 (systemctl --user restart xdg-desktop-portal)."
            .into(),
    }
}

/// The help for a screen share that failed on this PC.
pub(super) fn screen_share_help() -> String {
    screen_share_needs(&desktop(), &installed_screencast_portals(), pipewire_running())
}

const VA_DRIVER_DIRS: [&str; 4] =
    ["/usr/lib/dri", "/usr/lib/x86_64-linux-gnu/dri", "/usr/lib64/dri", "/usr/lib/aarch64-linux-gnu/dri"];

/// Whether a VA-API driver named `name` (iHD, i965, radeonsi) is installed.
fn va_driver_installed(name: &str) -> bool {
    let file = format!("{name}_drv_video.so");
    let extra = std::env::var("LIBVA_DRIVERS_PATH").unwrap_or_default();
    extra
        .split(':')
        .filter(|dir| !dir.is_empty())
        .chain(VA_DRIVER_DIRS)
        .any(|dir| Path::new(dir).join(&file).exists())
}

/// The VA-API driver package a graphics chip needs, when its driver is missing.
/// Intel from Broadwell on uses iHD (intel-media-driver); i965 can't encode on 11th gen and newer.
pub(super) fn missing_va_driver(vendor: u32, installed: impl Fn(&str) -> bool) -> Option<&'static str> {
    match vendor {
        0x8086 if !installed("iHD") => Some(
            "Your Intel graphics needs its VA-API driver to encode: install intel-media-driver \
             (Ubuntu/Debian: intel-media-va-driver-non-free; Fedora: intel-media-driver from RPM Fusion).",
        ),
        0x1002 if !installed("radeonsi") => Some(
            "Your AMD graphics needs its VA-API driver to encode: install mesa or libva-mesa-driver (Arch), \
             mesa-va-drivers (Ubuntu/Debian) or mesa-va-drivers-freeworld (Fedora).",
        ),
        _ => None,
    }
}

/// The missing VA-API driver for the first Intel or AMD chip in this PC.
pub(super) fn va_driver_help(vendors: &[u32]) -> Option<&'static str> {
    vendors.iter().find_map(|&vendor| missing_va_driver(vendor, va_driver_installed))
}

/// The desktop's part of the report a user can copy.
pub(super) fn report_lines(capture: &str) -> Vec<(&'static str, String)> {
    let wayland = crate::input::type_linux::is_wayland();
    let capture = match (capture, wayland) {
        ("", true) => "PipeWire (not hosting now)",
        ("", false) => "X11 (not hosting now)",
        (capture, _) => capture,
    };
    let mut lines = vec![
        ("desktop", format!("{} ({})", desktop(), if wayland { "Wayland" } else { "X11" })),
        ("capture", capture.to_owned()),
    ];
    if wayland {
        lines.push(("portals", installed_screencast_portals().join(", ")));
        let running = pipewire_running().map_or("unknown", |on| if on { "running" } else { "not running" });
        lines.push(("pipewire", running.to_owned()));
        lines.push(("portal versions", portal_line(&portals())));
        lines.push(("global keys", crate::input::app_keys::portal_state()));
    }
    lines
}

/// The package families whose commands are known.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Family {
    Arch,
    Debian,
    Fedora,
    Suse,
}

fn family(os_release: &str) -> Option<Family> {
    let ids: Vec<&str> = os_release
        .lines()
        .filter_map(|line| line.strip_prefix("ID=").or_else(|| line.strip_prefix("ID_LIKE=")))
        .flat_map(|value| value.trim_matches('"').split_whitespace())
        .collect();
    ids.iter().find_map(|id| match *id {
        "arch" => Some(Family::Arch),
        "debian" | "ubuntu" => Some(Family::Debian),
        "fedora" | "rhel" => Some(Family::Fedora),
        "suse" | "opensuse" => Some(Family::Suse),
        _ => None,
    })
}

/// Something this PC lacks.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Need {
    PipeWire,
    Portal(&'static str),
    IntelDriver,
    AmdDriver,
    NvidiaDriver,
    /// The graphics card is there, but this user may not open it.
    CardAccess,
    Uinput,
}

/// One line for a terminal that puts it right.
fn fix(need: Need, family: Option<Family>) -> String {
    let packages = match (need, family) {
        (Need::CardAccess, _) => return "sudo usermod -aG render,video \"$USER\"   # then log out and back in".into(),
        (Need::Uinput, _) => {
            return "echo 'KERNEL==\"uinput\", SUBSYSTEM==\"misc\", OPTIONS+=\"static_node=uinput\", TAG+=\"uaccess\"' | \
                    sudo tee /etc/udev/rules.d/60-vmax-uinput.rules && sudo udevadm control --reload && \
                    sudo modprobe uinput && sudo udevadm trigger --name-match=uinput"
                .into();
        }
        (Need::PipeWire, _) => "pipewire wireplumber".to_owned(),
        (Need::Portal(backend), _) => format!("xdg-desktop-portal {backend}"),
        (Need::IntelDriver, Some(Family::Debian)) => "intel-media-va-driver-non-free".into(),
        (Need::IntelDriver, _) => "intel-media-driver".into(),
        (Need::AmdDriver, Some(Family::Debian)) => "mesa-va-drivers".into(),
        (Need::AmdDriver, Some(Family::Fedora)) => "mesa-va-drivers-freeworld".into(),
        (Need::AmdDriver, Some(Family::Suse)) => "Mesa-libva".into(),
        (Need::AmdDriver, _) => "mesa".into(),
        (Need::NvidiaDriver, Some(Family::Arch)) => "nvidia-utils".into(),
        (Need::NvidiaDriver, Some(Family::Debian)) => "libnvidia-encode1".into(),
        (Need::NvidiaDriver, Some(Family::Fedora)) => "akmod-nvidia xorg-x11-drv-nvidia-cuda-libs".into(),
        (Need::NvidiaDriver, _) => return "install NVIDIA's own driver with its video encoding library".into(),
    };
    match family {
        Some(Family::Arch) => format!("sudo pacman -S --needed {packages}"),
        Some(Family::Debian) => format!("sudo apt install {packages}"),
        Some(Family::Fedora) => format!("sudo dnf install {packages}"),
        Some(Family::Suse) => format!("sudo zypper install {packages}"),
        None => format!("install {packages}"),
    }
}

/// The desktop's portals Desklasso uses, asked over D-Bus: the version each answers with.
fn portals() -> Vec<(&'static str, Result<u32, String>)> {
    use ashpd::desktop::{global_shortcuts::GlobalShortcuts, remote_desktop::RemoteDesktop, screencast::Screencast};
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(3);
    async fn version<T>(asked: impl Future<Output = ashpd::Result<T>>, read: fn(&T) -> u32) -> Result<u32, String> {
        match tokio::time::timeout(LIMIT, asked).await {
            Ok(answer) => answer.map(|portal| read(&portal)).map_err(|error| error.to_string()),
            Err(_) => Err("no answer".into()),
        }
    }
    // Its own thread: a report may be asked for from inside the runtime, which cannot wait for itself.
    std::thread::spawn(|| {
        tauri::async_runtime::block_on(async {
            let (cast, remote, keys) = tokio::join!(
                version(Screencast::new(), Screencast::version),
                version(RemoteDesktop::new(), RemoteDesktop::version),
                version(GlobalShortcuts::new(), GlobalShortcuts::version),
            );
            vec![("ScreenCast", cast), ("RemoteDesktop", remote), ("GlobalShortcuts", keys)]
        })
    })
    .join()
    .unwrap_or_default()
}

fn portal_line(portals: &[(&str, Result<u32, String>)]) -> String {
    let shown: Vec<String> = portals
        .iter()
        .map(|(name, answer)| match answer {
            Ok(version) => format!("{name} v{version}"),
            Err(error) => format!("{name} no ({error})"),
        })
        .collect();
    shown.join(", ")
}

/// Each render node and whether this user may use it.
fn render_nodes() -> Vec<(String, std::io::Result<()>)> {
    let mut nodes: Vec<_> = std::fs::read_dir("/dev/dri")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        .map(|entry| entry.path())
        .collect();
    nodes.sort();
    nodes.into_iter().map(|path| (path.display().to_string(), usable(&path))).collect()
}

fn usable(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().read(true).write(true).open(path).map(drop)
}

fn nvidia_encoder_installed() -> bool {
    ["/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu"]
        .iter()
        .any(|dir| Path::new(dir).join("libnvidia-encode.so.1").exists())
}

/// For `vmax --self-test`: the desktop, screen sharing, graphics and input setup, then a command for
/// each thing that is missing.
pub(super) fn report(vendors: &[u32]) -> String {
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    let wayland = crate::input::type_linux::is_wayland();
    let mut needs = Vec::new();
    let mut lines = vec![format!(
        "Desktop: {} ({})",
        if desktop().is_empty() { "unknown".into() } else { desktop() },
        if wayland { "Wayland" } else if session.is_empty() { "X11" } else { session.as_str() }
    )];
    let pipewire = pipewire_running();
    lines.push(format!("PipeWire running: {}", pipewire.map_or("unknown", yes)));
    let installed = installed_screencast_portals();
    lines.push(format!(
        "Screen sharing portals: {}",
        if installed.is_empty() { "none".into() } else { installed.join(", ") }
    ));
    if wayland {
        lines.push(format!("Portals that answer: {}", portal_line(&portals())));
        lines.push(format!("Screen sharing: {}", screen_share_help()));
        if pipewire == Some(false) {
            needs.push(Need::PipeWire);
        }
        if let Some(backend) = portal_backend(&desktop())
            && !installed.iter().any(|portal| backend.ends_with(&format!("-{portal}")))
        {
            needs.push(Need::Portal(backend));
        }
    }
    for (node, access) in render_nodes() {
        lines.push(format!("{node}: {}", access.as_ref().map_or_else(ToString::to_string, |()| "usable".into())));
        if access.is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied) && !needs.contains(&Need::CardAccess) {
            needs.push(Need::CardAccess);
        }
    }
    lines.push(format!(
        "VA-API drivers: iHD {}, i965 {}, radeonsi {}",
        yes(va_driver_installed("iHD")),
        yes(va_driver_installed("i965")),
        yes(va_driver_installed("radeonsi"))
    ));
    for (vendor, installed, need) in [
        (0x8086, va_driver_installed("iHD"), Need::IntelDriver),
        (0x1002, va_driver_installed("radeonsi"), Need::AmdDriver),
        (0x10de, nvidia_encoder_installed(), Need::NvidiaDriver),
    ] {
        if vendors.contains(&vendor) && !installed {
            needs.push(need);
        }
    }
    if vendors.contains(&0x10de) {
        lines.push(format!("NVIDIA encoding library: {}", yes(nvidia_encoder_installed())));
    }
    let uinput = usable(Path::new("/dev/uinput"));
    lines.push(format!("Guests' mouse and keys (/dev/uinput): {}", uinput.as_ref().map_or_else(ToString::to_string, |()| "usable".into())));
    if uinput.is_err() {
        needs.push(Need::Uinput);
    }
    let family = family(&std::fs::read_to_string("/etc/os-release").unwrap_or_default());
    lines.extend(needs.into_iter().map(|need| format!("Fix: {}", fix(need, family))));
    lines.join("\n")
}

fn yes(found: bool) -> &'static str {
    if found { "yes" } else { "no" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_distribution_gets_its_own_command() {
        assert_eq!(family("NAME=\"Arch Linux\"\nID=arch\n"), Some(Family::Arch));
        assert_eq!(family("ID=cachyos\nID_LIKE=arch"), Some(Family::Arch));
        assert_eq!(family("ID=linuxmint\nID_LIKE=\"ubuntu debian\""), Some(Family::Debian));
        assert_eq!(family("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\""), Some(Family::Suse));
        assert_eq!(family("ID=nixos"), None);
        assert_eq!(fix(Need::IntelDriver, Some(Family::Debian)), "sudo apt install intel-media-va-driver-non-free");
        assert_eq!(fix(Need::AmdDriver, Some(Family::Fedora)), "sudo dnf install mesa-va-drivers-freeworld");
        assert_eq!(
            fix(Need::Portal("xdg-desktop-portal-hyprland"), Some(Family::Arch)),
            "sudo pacman -S --needed xdg-desktop-portal xdg-desktop-portal-hyprland"
        );
        assert_eq!(fix(Need::PipeWire, None), "install pipewire wireplumber");
        // The same rule the packages install.
        let rule = include_str!("../../linux/60-vmax-uinput.rules").lines().last().unwrap();
        assert!(fix(Need::Uinput, None).contains(rule), "{}", fix(Need::Uinput, None));
    }

    #[test]
    fn each_desktop_gets_its_own_portal() {
        assert_eq!(portal_backend("Hyprland"), Some("xdg-desktop-portal-hyprland"));
        assert_eq!(portal_backend("KDE"), Some("xdg-desktop-portal-kde"));
        assert_eq!(portal_backend("ubuntu:GNOME"), Some("xdg-desktop-portal-gnome"));
        assert_eq!(portal_backend("niri"), Some("xdg-desktop-portal-gnome"));
        assert_eq!(portal_backend("sway"), Some("xdg-desktop-portal-wlr"));
        assert_eq!(portal_backend("COSMIC"), Some("xdg-desktop-portal-cosmic"));
        assert_eq!(portal_backend("i3"), None);
        assert_eq!(portal_backend(""), None);
    }

    #[test]
    fn only_portals_that_share_screens_are_found() {
        let dir = std::env::temp_dir().join(format!("vmax-portals-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("hyprland.portal"),
            "[portal]\nDBusName=org.freedesktop.impl.portal.desktop.hyprland\n\
             Interfaces=org.freedesktop.impl.portal.Screenshot;org.freedesktop.impl.portal.ScreenCast;\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("gtk.portal"),
            "[portal]\nInterfaces=org.freedesktop.impl.portal.FileChooser;org.freedesktop.impl.portal.AppChooser;\n",
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "Interfaces=org.freedesktop.impl.portal.ScreenCast").unwrap();
        let found = screencast_portals(&[dir.as_path(), Path::new("/nonexistent")]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, vec!["hyprland".to_string()]);
    }

    #[test]
    fn the_missing_package_is_named() {
        let none: Vec<String> = Vec::new();
        assert!(screen_share_needs("Hyprland", &none, Some(false)).contains("PipeWire is not running"));
        assert!(screen_share_needs("Hyprland", &none, Some(true)).contains("xdg-desktop-portal-hyprland"));
        let gtk_only = vec!["gtk".to_string()];
        let message = screen_share_needs("Hyprland", &gtk_only, Some(true));
        assert!(message.contains("xdg-desktop-portal-hyprland, is not installed"), "{message}");
        let right = vec!["hyprland".to_string()];
        let message = screen_share_needs("Hyprland", &right, None);
        assert!(message.contains("up to date") && message.contains("xdg-desktop-portal-hyprland"), "{message}");
        assert!(screen_share_needs("i3", &none, Some(true)).contains("your desktop's portal"));
    }

    #[test]
    fn a_missing_va_driver_is_named_for_intel_and_amd() {
        let nothing = |_: &str| false;
        let everything = |_: &str| true;
        assert!(missing_va_driver(0x8086, nothing).unwrap().contains("intel-media-driver"));
        // i965 alone can't encode on 11th gen Intel, so it still counts as missing.
        assert!(missing_va_driver(0x8086, |name| name == "i965").is_some());
        assert!(missing_va_driver(0x1002, nothing).unwrap().contains("mesa"));
        assert_eq!(missing_va_driver(0x8086, everything), None);
        assert_eq!(missing_va_driver(0x10de, nothing), None);
    }
}
