//! A small see-through window over the game: who is talking, new messages, ping and frame rate.
//!
//! It never takes a click or the focus, and Windows leaves it out of screen captures, so viewers
//! don't see the host's overlay in the stream.
//! shortcut: an ordinary topmost window, so a game in exclusive fullscreen covers it; drawing
//! inside the game needs code injection, which anti-cheat software bans.

pub const LABEL: &str = "game-overlay";

/// WebView2 refuses a second window in the same profile with other arguments than the first.
#[cfg(target_os = "windows")]
pub static WEBVIEW_ARGS: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// A window that shows only what its page draws and never takes the focus. The caller lets clicks
/// through with `set_ignore_cursor_events`.
#[cfg(desktop)]
pub fn see_through<'a>(app: &'a tauri::AppHandle, label: &str, title: &str) -> tauri::WebviewWindowBuilder<'a, tauri::Wry, tauri::AppHandle> {
    let builder = tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::default())
        .title(title)
        .inner_size(300.0, 420.0)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .focused(false)
        .focusable(false);
    #[cfg(target_os = "windows")]
    let builder = builder.additional_browser_args(WEBVIEW_ARGS.get().map_or("", String::as_str));
    builder
}

/// Opens, moves or closes the overlay. The host's goes on the main screen, where games run; a
/// viewer's goes on the screen that shows the stream.
// Async: building a window inside a blocking command deadlocks on Windows.
#[tauri::command]
pub async fn set_game_overlay(app: tauri::AppHandle, on: bool, host: bool, corner: String, scale: f64) -> Result<(), String> {
    #[cfg(desktop)]
    {
        use tauri::Manager;
        // Off right after on must wait for the window, or it would stay.
        static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _turn = TURN.lock().await;
        let open = app.get_webview_window(LABEL);
        if !on {
            // `close` only hides windows here, see `on_window_event`.
            return open.map_or(Ok(()), |window| window.destroy().map_err(|error| error.to_string()));
        }
        let main = app.get_webview_window("main").ok_or("Desklasso has no window")?;
        let monitor = if host { main.primary_monitor() } else { main.current_monitor() };
        let monitor = monitor.map_err(|error| error.to_string())?.ok_or("No screen found")?;
        // In real pixels: screens can have different scaling.
        let place = |window: &tauri::WebviewWindow| {
            let scale = monitor.scale_factor() * scale.clamp(0.5, 2.0);
            let (width, height, gap) = ((300.0 * scale) as u32, (420.0 * scale) as u32, (12.0 * scale) as i32);
            // Below the stream's own control bar, and other programs' counters at the top edge.
            let top = (64.0 * monitor.scale_factor()) as i32;
            let (at, size) = (monitor.position(), monitor.size());
            let x = if corner.ends_with("right") { size.width as i32 - width as i32 - gap } else { gap };
            let y = if corner.starts_with("bottom") { size.height as i32 - height as i32 - gap } else { top };
            // The place first: on another screen Windows would change the size again.
            let _ = window.set_position(tauri::PhysicalPosition::new(at.x + x, at.y + y));
            let _ = window.set_size(tauri::PhysicalSize::new(width, height));
        };
        if let Some(window) = open {
            place(&window);
            return Ok(());
        }
        let window = see_through(&app, LABEL, "Desklasso overlay").content_protected(true).build().map_err(|error| error.to_string())?;
        if let Err(error) = window.set_ignore_cursor_events(true) {
            // Better no overlay than one that swallows clicks meant for the game.
            let _ = window.destroy();
            return Err(error.to_string());
        }
        // The page is still empty, so nobody sees it move; showing a hidden window instead could
        // take the focus from the game.
        place(&window);
        Ok(())
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, on, host, corner, scale);
        Err("The game overlay is for computers".into())
    }
}
