//! What guests draw appears on the host's shared screen for a few seconds, in a see-through window
//! that takes no clicks. It is part of the picture, so everyone who watches sees it too.

use serde::Serialize;

/// Points of one message. A viewer sends what it collected about 30 times a second.
pub const MAX_POINTS: usize = 64;
/// With nothing new for this long the window closes.
#[cfg(desktop)]
const IDLE: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Clone, Serialize)]
struct Stroke<'a> {
    from: u8,
    line: u32,
    points: &'a [[u16; 2]],
}

/// Drawing on the shared screen works here. Wayland lets no window place itself.
pub fn possible() -> bool {
    #[cfg(target_os = "windows")]
    return true;
    #[cfg(target_os = "linux")]
    return crate::input::desktop_size().is_some();
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    false
}

/// Shows part of a line. One without points opens the window, so the first line isn't missed.
#[cfg(desktop)]
pub fn draw(app: &tauri::AppHandle, from: u8, line: u32, points: &[[u16; 2]]) {
    use std::sync::Mutex;
    use std::time::Instant;
    use tauri::Emitter;
    /// When something was last drawn, while the window is open.
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);

    if points.len() > MAX_POINTS || !possible() {
        return;
    }
    let _ = app.emit("vmax://drawing", Stroke { from, line, points });
    if LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(Instant::now()).is_some() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let window = match open(&app) {
            Ok(window) => window,
            Err(error) => {
                tracing::warn!(%error, "guests cannot draw on this screen");
                // Not tried again for every point.
                tokio::time::sleep(IDLE).await;
                *LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
                return;
            }
        };
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            // The host may switch the shared screen.
            if let Some(place) = shared_screen(&app) {
                cover(&window, place);
            }
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if last.is_none_or(|at| at.elapsed() > IDLE) {
                *last = None;
                let _ = window.destroy();
                return;
            }
        }
    });
}

/// Left, top, width and height of the screen guests see, in pixels.
#[cfg(desktop)]
fn shared_screen(app: &tauri::AppHandle) -> Option<(i32, i32, u32, u32)> {
    use tauri::Manager;
    let shared = app.state::<crate::commands::AppState>().shared_bounds()?;
    #[cfg(target_os = "windows")]
    return Some((shared.left, shared.top, (shared.right - shared.left) as u32, (shared.bottom - shared.top) as u32));
    #[cfg(target_os = "linux")]
    {
        let (width, height) = crate::input::desktop_size()?;
        let part = |fraction: f32, of: i32| (fraction * of as f32).round() as i32;
        Some((part(shared.x, width), part(shared.y, height), part(shared.width, width) as u32, part(shared.height, height) as u32))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    None
}

#[cfg(desktop)]
fn cover(window: &tauri::WebviewWindow, (left, top, width, height): (i32, i32, u32, u32)) {
    let (at, size) = (tauri::PhysicalPosition::new(left, top), tauri::PhysicalSize::new(width, height));
    if window.outer_position().is_ok_and(|now| now == at) && window.inner_size().is_ok_and(|now| now == size) {
        return;
    }
    // The place first: on another screen Windows would change the size again.
    let _ = window.set_position(at);
    let _ = window.set_size(size);
}

#[cfg(desktop)]
fn open(app: &tauri::AppHandle) -> Result<tauri::WebviewWindow, String> {
    let place = shared_screen(app).ok_or("no shared screen")?;
    let window = crate::game_overlay::see_through(app, "drawing", "Desklasso drawing").build().map_err(|error| error.to_string())?;
    if let Err(error) = window.set_ignore_cursor_events(true) {
        // Better no drawing than a screen that takes no clicks.
        let _ = window.destroy();
        return Err(error.to_string());
    }
    cover(&window, place);
    Ok(window)
}
