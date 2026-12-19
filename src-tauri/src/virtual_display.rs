//! Turns a virtual screen on and off, for a host without a monitor.
//!
//! Windows needs a signed driver for that. VmaX uses the open-source Virtual Display Driver when
//! the user has installed it; its screen then shows up in the host's screen list like any other.

/// "missing" without the driver, else "on" or "off".
#[tauri::command]
pub async fn virtual_display() -> Result<&'static str, String> {
    #[cfg(target_os = "windows")]
    return tauri::async_runtime::spawn_blocking(|| win::device(|_, on| Ok(if on { "on" } else { "off" })))
        .await
        .map_err(|error| error.to_string())?
        .map(|state| state.unwrap_or("missing"));
    #[cfg(not(target_os = "windows"))]
    Ok("missing")
}

#[tauri::command]
pub async fn set_virtual_display(on: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return tauri::async_runtime::spawn_blocking(move || win::device(|device, _| win::switch(device, on)))
        .await
        .map_err(|error| error.to_string())??
        .ok_or_else(|| "The virtual display driver is not installed.".into());
    #[cfg(not(target_os = "windows"))]
    {
        let _ = on;
        Err("The virtual display is for Windows".into())
    }
}

#[cfg(target_os = "windows")]
mod win {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_DEVNODE_STATUS_FLAGS, CM_Disable_DevNode, CM_Enable_DevNode, CM_Get_DevNode_Status, CM_PROB, CM_PROB_DISABLED,
        CR_ACCESS_DENIED, CR_SUCCESS, DIGCF_PRESENT, GUID_DEVCLASS_DISPLAY, HDEVINFO, SP_DEVINFO_DATA, SPDRP_HARDWAREID,
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW,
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

    pub fn switch(device: u32, on: bool) -> Result<(), String> {
        match unsafe { if on { CM_Enable_DevNode(device, 0) } else { CM_Disable_DevNode(device, PERSIST) } } {
            CR_SUCCESS => Ok(()),
            CR_ACCESS_DENIED => Err("VmaX has to run as administrator for this.".into()),
            other => Err(format!("Windows could not switch the virtual display ({}).", other.0)),
        }
    }

    /// Reads only; this computer's screens stay as they are.
    #[test]
    fn looking_for_the_driver_works_without_it() {
        assert!(device(|_, _| Ok(())).is_ok());
    }
}
