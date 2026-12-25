//! A virtual screen in the viewer's own size, there only while someone watches.
//!
//! Windows needs a signed driver for that. Desklasso uses the open-source Virtual Display Driver when
//! the user has installed it, and turns it off again afterwards; Windows then goes back to the
//! layout it remembers for the real screens by itself.
//! shortcut: beside a real monitor it is a second, empty desktop until the user makes it the main
//! screen once in Windows' display settings, which Windows then remembers.

/// "missing" without the driver, "locked" while Desklasso may not switch it, else "on" or "off".
#[tauri::command]
pub async fn virtual_display() -> Result<&'static str, String> {
    #[cfg(target_os = "windows")]
    return tauri::async_runtime::spawn_blocking(|| win::device(|_, on| Ok(match on {
        _ if !unsafe { windows::Win32::UI::Shell::IsUserAnAdmin() }.as_bool() => "locked",
        true => "on",
        false => "off",
    })))
        .await
        .map_err(|error| error.to_string())?
        .map(|state| state.unwrap_or("missing"));
    #[cfg(not(target_os = "windows"))]
    Ok("missing")
}

#[cfg(target_os = "windows")]
pub use win::{Screen, changed_mode, restore_after_crash};

#[cfg(target_os = "windows")]
mod win {
    use crate::capture::win::DisplayMode;
    use std::{path::PathBuf, time::{Duration, Instant}};
    use windows::{
        Win32::{
            Devices::DeviceAndDriverInstallation::{
                CM_DEVNODE_STATUS_FLAGS, CM_Disable_DevNode, CM_Enable_DevNode, CM_Get_DevNode_Status, CM_PROB, CM_PROB_DISABLED,
                CR_ACCESS_DENIED, CR_SUCCESS, DIGCF_PRESENT, GUID_DEVCLASS_DISPLAY, HDEVINFO, SP_DEVINFO_DATA, SPDRP_HARDWAREID,
                SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW,
            },
            Graphics::Gdi::{CDS_TYPE, ChangeDisplaySettingsExW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICEW, EnumDisplayDevicesW},
            System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        },
        core::{PCWSTR, w},
    };

    /// `CM_DISABLE_PERSIST`: stays off after a restart.
    const PERSIST: u32 = 8;
    const DRIVER: &str = "MTTVDD";

    struct List(HDEVINFO);
    impl Drop for List {
        fn drop(&mut self) {
            let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
        }
    }

    fn text(units: &[u16]) -> String {
        String::from_utf16_lossy(&units[..units.iter().position(|unit| *unit == 0).unwrap_or(units.len())])
    }

    /// Calls `act` with the driver's device and whether it is on. `None` without the driver.
    pub fn device<T>(act: impl FnOnce(u32, bool) -> Result<T, String>) -> Result<Option<T>, String> {
        unsafe {
            let list = List(
                SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_DISPLAY), None, None, DIGCF_PRESENT).map_err(|error| error.to_string())?,
            );
            for index in 0.. {
                let mut info = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
                if SetupDiEnumDeviceInfo(list.0, index, &mut info).is_err() {
                    break;
                }
                let mut id = [0u8; 512];
                if SetupDiGetDeviceRegistryPropertyW(list.0, &info, SPDRP_HARDWAREID, None, Some(&mut id), None).is_err() {
                    continue;
                }
                let id: Vec<u16> = id.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
                if !String::from_utf16_lossy(&id).to_uppercase().contains(DRIVER) {
                    continue;
                }
                let (mut status, mut problem) = (CM_DEVNODE_STATUS_FLAGS::default(), CM_PROB::default());
                let known = CM_Get_DevNode_Status(&mut status, &mut problem, info.DevInst, 0) == CR_SUCCESS;
                return act(info.DevInst, !(known && problem == CM_PROB_DISABLED)).map(Some);
            }
            Ok(None)
        }
    }

    fn switch(device: u32, on: bool) -> Result<(), String> {
        match unsafe { if on { CM_Enable_DevNode(device, 0) } else { CM_Disable_DevNode(device, PERSIST) } } {
            CR_SUCCESS => Ok(()),
            CR_ACCESS_DENIED => Err("The virtual display needs Desklasso to run as administrator.".into()),
            other => Err(format!("Windows could not switch the virtual display ({}).", other.0)),
        }
    }

    /// The viewer's own shape, no bigger than what is streamed. Encoders want even sizes.
    pub fn size_for(viewer: (u32, u32), most: (u32, u32)) -> Option<(u32, u32)> {
        let (width, height) = (viewer.0.max(viewer.1), viewer.0.min(viewer.1));
        if height == 0 || width > 16_384 || most.0 == 0 || most.1 == 0 {
            return None;
        }
        let area = |(width, height): (u32, u32)| f64::from(width) * f64::from(height);
        let scale = (area(most) / area((width, height))).sqrt().min(1.0);
        let even = |side: u32| (f64::from(side) * scale / 2.0).floor() as u32 * 2;
        Some((even(width).max(640), even(height).max(360)))
    }

    /// The driver's settings with this mode in them, or `None` when it is there already.
    fn with_mode(settings: &str, (width, height, hz): (u32, u32, u32)) -> Option<String> {
        let mode = format!("<resolution><width>{width}</width><height>{height}</height><refresh_rate>{hz}</refresh_rate></resolution>");
        let plain: String = settings.split_whitespace().collect();
        if plain.contains(&mode) {
            return None;
        }
        let end = settings.rfind("</resolutions>")?;
        Some(format!("{}    {mode}\n    {}", &settings[..end], &settings[end..]))
    }

    /// Where the driver looks for its settings.
    fn settings_file() -> PathBuf {
        let mut folder = [0u16; 512];
        let mut bytes = size_of_val(&folder) as u32;
        let found = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\MikeTheTech\\VirtualDisplayDriver"), w!("VDDPATH"), RRF_RT_REG_SZ, None,
                Some(folder.as_mut_ptr().cast()), Some(&mut bytes))
        };
        let folder = if found.is_ok() { text(&folder) } else { "C:\\VirtualDisplayDriver".into() };
        PathBuf::from(folder).join("vdd_settings.xml")
    }

    /// The screen's name once Windows shows something on it.
    fn name() -> Option<String> {
        (0..)
            .map_while(|index| {
                let mut adapter = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
                unsafe { EnumDisplayDevicesW(None, index, &mut adapter, 0) }.as_bool().then_some(adapter)
            })
            .find(|adapter| {
                adapter.StateFlags.contains(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) && text(&adapter.DeviceID).to_uppercase().contains(DRIVER)
            })
            .map(|adapter| text(&adapter.DeviceName))
    }

    /// What this run of Desklasso changed about the screens, for the next one if this one crashes.
    fn note() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("ProgramData")?).join("Desklasso").join("screens-changed.txt"))
    }

    fn remember(line: &str, on: bool) {
        static NOTE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = NOTE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(path) = note() else { return };
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        let mut lines: Vec<&str> = before.lines().filter(|old| *old != line).collect();
        if on {
            lines.push(line);
        }
        let written = if lines.is_empty() {
            std::fs::remove_file(&path).or_else(|error| if path.exists() { Err(error) } else { Ok(()) })
        } else {
            path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, lines.join("\n")))
        };
        if let Err(error) = written {
            tracing::warn!(%error, "screen changes could not be noted");
        }
    }

    /// A real monitor got another mode (`on`), or its own back.
    pub fn changed_mode(monitor: &str, on: bool) {
        remember(monitor, on);
    }

    /// Puts the screens back when Desklasso ended without doing so.
    pub fn restore_after_crash() {
        let Some(changed) = note().and_then(|path| std::fs::read_to_string(path).ok()) else { return };
        for line in changed.lines() {
            let restored = if line == DRIVER {
                device(|device, on| if on { switch(device, false) } else { Ok(()) }).map(|_| ())
            } else if line.starts_with("\\\\.\\DISPLAY") {
                let monitor: Vec<u16> = line.encode_utf16().chain([0]).collect();
                // No mode given: back to the one saved in Windows' settings.
                unsafe { ChangeDisplaySettingsExW(PCWSTR(monitor.as_ptr()), None, None, CDS_TYPE(0), None) };
                Ok(())
            } else {
                Ok(())
            };
            match restored {
                Ok(()) => remember(line, false),
                Err(error) => tracing::warn!(%error, "a screen could not be put back"),
            }
        }
    }

    /// The virtual screen, on until this is dropped.
    pub struct Screen {
        name: String,
        _mode: Option<DisplayMode>,
        /// Last: the mode is given back while the screen is still there.
        _off: TurnOff,
    }

    struct TurnOff(bool);
    impl Drop for TurnOff {
        fn drop(&mut self) {
            if !self.0 {
                return;
            }
            match device(|device, _| switch(device, false)) {
                Ok(_) => remember(DRIVER, false),
                Err(error) => tracing::warn!(%error, "the virtual display stayed on"),
            }
        }
    }

    impl Screen {
        pub fn name(&self) -> &str {
            &self.name
        }

        /// Takes a few seconds: Windows starts the driver and sets the screen up.
        pub fn start(viewer: (u32, u32), most: (u32, u32), hz: u32) -> Result<Self, String> {
            let (width, height) = size_for(viewer, most).ok_or("The viewer's screen size is unknown.")?;
            let mode = (width, height, hz);
            let was_on = device(|_, on| Ok(on))?.ok_or("The virtual display driver is not installed.")?;
            let file = settings_file();
            let added = std::fs::read_to_string(&file).ok().and_then(|settings| with_mode(&settings, mode));
            if let Some(settings) = &added {
                std::fs::write(&file, settings).map_err(|error| format!("The virtual display's settings can't be changed: {error}"))?;
            }
            if !was_on {
                remember(DRIVER, true);
            }
            // From here on every way out turns it off again.
            let off = TurnOff(!was_on);
            device(|device, on| {
                // It reads its settings only when it starts.
                if on && added.is_some() {
                    switch(device, false)?;
                }
                switch(device, true)
            })?;
            let until = Instant::now() + Duration::from_secs(6);
            let name = loop {
                if let Some(name) = name() {
                    break name;
                }
                if Instant::now() > until {
                    return Err("The virtual display did not come up.".into());
                }
                std::thread::sleep(Duration::from_millis(100));
            };
            let applied = DisplayMode::apply(&name, mode).unwrap_or_else(|error| {
                tracing::warn!(%error, width, height, hz, "the virtual display keeps its own size");
                None
            });
            Ok(Self { name, _mode: applied, _off: off })
        }
    }

    /// Reads only; this computer's screens stay as they are.
    #[test]
    fn looking_for_the_driver_works_without_it() {
        assert!(device(|_, _| Ok(())).is_ok());
        let _ = name();
    }

    #[test]
    fn the_screen_takes_the_viewers_shape_within_the_stream_size() {
        assert_eq!(size_for((1080, 2400), (7680, 4320)), Some((2400, 1080)));
        assert_eq!(size_for((3440, 1440), (3840, 2160)), Some((3440, 1440)));
        let (width, height) = size_for((2400, 1080), (1920, 1080)).unwrap();
        assert!(width * height <= 1920 * 1080 && width % 2 == 0 && height % 2 == 0);
        assert!((f64::from(width) / f64::from(height) - 2400.0 / 1080.0).abs() < 0.01);
        assert_eq!(size_for((0, 0), (1920, 1080)), None);
    }

    #[test]
    fn a_mode_is_added_to_the_drivers_settings_once() {
        let settings = "<vdd_settings>\n  <resolutions>\n    <resolution>\n      <width>1920</width>\n      <height>1080</height>\n      <refresh_rate>60</refresh_rate>\n    </resolution>\n  </resolutions>\n</vdd_settings>";
        assert_eq!(with_mode(settings, (1920, 1080, 60)), None);
        let more = with_mode(settings, (2400, 1080, 120)).unwrap();
        assert!(more.contains("<width>2400</width>") && more.ends_with("</resolutions>\n</vdd_settings>"));
        assert_eq!(with_mode(&more, (2400, 1080, 120)), None);
        assert_eq!(with_mode("not its settings", (2400, 1080, 120)), None);
    }
}
