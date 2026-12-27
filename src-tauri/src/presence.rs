use tauri::{AppHandle, Emitter, Manager};

#[cfg(windows)]
pub(crate) fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    use windows::Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| "Account state is too large")?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                windows_core::PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(|e| e.to_string())?;
        let result = if output.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
    }
}

#[derive(Default)]
pub struct PresenceState {
    deep_link: std::sync::Mutex<Option<String>>,
}

pub(crate) fn device(app: &AppHandle) -> Result<crate::identity::DeviceIdentity, String> {
    crate::identity::DeviceIdentity::load_or_create(&crate::commands::app_data_file(
        app,
        crate::identity::IDENTITY_FILE,
    )?)
}

pub(crate) fn queue_link(app: &AppHandle, link: &str) {
    if link.len() > 2048 || !link.starts_with("vmax://join/") {
        return;
    }
    let state = app.state::<PresenceState>();
    if let Ok(mut pending) = state.deep_link.lock() {
        *pending = Some(link.to_owned());
    }
    let _ = app.emit("vmax://deep-link-ready", ());
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[tauri::command]
pub fn take_deep_link(state: tauri::State<'_, PresenceState>) -> Option<String> {
    state.deep_link.lock().ok()?.take()
}

#[tauri::command]
pub fn identity_summary(app: AppHandle) -> Result<crate::identity::IdentitySummary, String> {
    Ok(device(&app)?.summary(cfg!(any(windows, target_os = "linux"))))
}
