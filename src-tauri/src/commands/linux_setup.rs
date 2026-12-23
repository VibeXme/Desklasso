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
    }
    lines
}

/// For `vmax --self-test`: the desktop, screen sharing and graphics driver setup.
pub(super) fn report(vendors: &[u32]) -> String {
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    let wayland = crate::input::type_linux::is_wayland();
    let mut lines = vec![format!(
        "Desktop: {} ({})",
        if desktop().is_empty() { "unknown".into() } else { desktop() },
        if wayland { "Wayland" } else if session.is_empty() { "X11" } else { session.as_str() }
    )];
    lines.push(format!(
        "PipeWire running: {}",
        match pipewire_running() {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        }
    ));
    let portals = installed_screencast_portals();
    lines.push(format!(
        "Screen sharing portals: {}",
        if portals.is_empty() { "none".into() } else { portals.join(", ") }
    ));
    if wayland {
        lines.push(format!("Screen sharing: {}", screen_share_help()));
    }
    lines.push(format!(
        "VA-API drivers: iHD {}, i965 {}, radeonsi {}",
        yes(va_driver_installed("iHD")),
        yes(va_driver_installed("i965")),
        yes(va_driver_installed("radeonsi"))
    ));
    if let Some(help) = va_driver_help(vendors) {
        lines.push(help.into());
    }
    lines.join("\n")
}

fn yes(found: bool) -> &'static str {
    if found { "yes" } else { "no" }
}

#[cfg(test)]
mod tests {
    use super::*;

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
