//! What a voice chat sees of a shared screen before anyone watches it: a small picture every few
//! seconds and a few facts. No video is sent or decoded for it.
use crate::{commands::AppState, protocol::guest_name, social::is_jpeg};
use serde::{Deserialize, Serialize};
use tauri::{State, ipc::Response};

/// With everything around it, a preview stays within one 32 KB message.
const MAX_PICTURE: usize = 28_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preview {
    /// A JPEG as a data address. Missing where the system has no cheap picture of the screen.
    picture: Option<String>,
    /// The program in front.
    app: Option<String>,
    /// The stream's size; 0 takes a preview back.
    width: u16,
    height: u16,
    fps: u16,
    viewers: u8,
    /// What a guest may get: "viewer", "gamepad" or "controller". Only shown, never trusted.
    access: Option<String>,
}

impl Preview {
    pub fn checked(self) -> Self {
        Self {
            picture: self.picture.filter(|picture| is_jpeg(picture, MAX_PICTURE)),
            app: self.app.as_deref().and_then(guest_name),
            access: self.access.filter(|access| matches!(access.as_str(), "viewer" | "gamepad" | "controller")),
            ..self
        }
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    #[cfg(test)]
    pub fn sample() -> Self {
        let head = "data:image/jpeg;base64,";
        Self { picture: Some(format!("{head}{}", "A".repeat(MAX_PICTURE - head.len()))), app: Some("Paint".into()), width: 1920, height: 1080, fps: 60, viewers: 2, access: Some("viewer".into()) }
    }
}

#[derive(Serialize)]
struct Look {
    app: Option<String>,
    /// Of the shared screen.
    width: i32,
    height: i32,
    /// Of the picture that follows; 0 without one.
    picture_width: u32,
    picture_height: u32,
}

/// The size the encoder makes. The shared area on Linux is only known as a part of the desktop.
#[cfg(target_os = "linux")]
pub static STREAM_SIZE: std::sync::Mutex<(u32, u32)> = std::sync::Mutex::new((0, 0));

/// The shared screen right now: the length of some JSON in four bytes, that JSON, and the picture as
/// RGBA. The page packs it, because it already knows how to make a JPEG.
#[tauri::command]
pub async fn look_at_stream(state: State<'_, AppState>) -> Result<Response, String> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        let bounds = state.shared_bounds().ok_or("No screen is shared right now.")?;
        let packed = tauri::async_runtime::spawn_blocking(move || {
            #[cfg(target_os = "windows")]
            let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
            #[cfg(target_os = "linux")]
            let (width, height) = {
                let _ = bounds;
                let size = STREAM_SIZE.lock().map_or((0, 0), |size| *size);
                (size.0 as i32, size.1 as i32)
            };
            #[cfg(target_os = "windows")]
            let ((picture_width, picture_height, pixels), app) = (crate::capture::win::small_picture(bounds, 480, 270).unwrap_or_default(), front_program());
            // shortcut: Linux has no cheap look at the screen, so its previews have no picture; use the
            // stream's own frames once the Linux capture keeps the last one.
            #[cfg(target_os = "linux")]
            let ((picture_width, picture_height, pixels), app) = ((0, 0, Vec::<u8>::new()), None);
            let about = serde_json::to_vec(&Look { app, width, height, picture_width, picture_height }).unwrap_or_default();
            let mut bytes = Vec::with_capacity(4 + about.len() + pixels.len());
            bytes.extend((about.len() as u32).to_le_bytes());
            bytes.extend(about);
            bytes.extend(pixels);
            bytes
        })
        .await
        .map_err(|e| e.to_string())?;
        Ok(Response::new(packed))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = state;
        Err("This device shows no previews.".into())
    }
}

/// The file name of the program in front, without ".exe". Its window title may hold more than the
/// person wants to tell.
#[cfg(target_os = "windows")]
fn front_program() -> Option<String> {
    use windows::{
        Win32::{
            Foundation::CloseHandle,
            System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
            UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
        },
        core::PWSTR,
    };
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let read = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        read.ok()?;
    }
    let path = String::from_utf16_lossy(&path[..len as usize]);
    std::path::Path::new(&path).file_stem()?.to_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_carries_only_a_picture_and_known_words() {
        assert_eq!(Preview::sample().checked(), Preview::sample());
        let odd = Preview {
            picture: Some("data:image/svg+xml;base64,AAAA".into()),
            app: Some("a\n b".into()),
            access: Some("<b>".into()),
            ..Preview::sample()
        };
        let odd = odd.checked();
        assert_eq!((odd.picture, odd.app.as_deref(), odd.access), (None, Some("a b"), None));
        assert!(Preview::default().is_empty());
    }

    /// Needs a desktop, which build servers do not have.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore]
    fn real_screen_picture() {
        let bounds = windows::Win32::Foundation::RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let start = std::time::Instant::now();
        let (width, height, pixels) = crate::capture::win::small_picture(bounds, 480, 270).unwrap();
        println!("{width}x{height} in {:?}, program {:?}", start.elapsed(), front_program());
        assert_eq!(pixels.len(), (width * height * 4) as usize);
        assert!(pixels.iter().any(|byte| *byte != 0 && *byte != 255));
    }
}
