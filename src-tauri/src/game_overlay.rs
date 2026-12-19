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

/// Opens or closes the overlay. The host's goes on the main screen, where games run; a
/// viewer's goes on the screen that shows the stream.
// Async: building a window inside a blocking command deadlocks on Windows.
#[tauri::command]
pub async fn set_game_overlay(app: tauri::AppHandle, on: bool, host: bool) -> Result<(), String> {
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
        if open.is_some() {
            return Ok(());
        }
        let main = app.get_webview_window("main").ok_or("VmaX has no window")?;
        let monitor = if host { main.primary_monitor() } else { main.current_monitor() };
        let monitor = monitor.map_err(|error| error.to_string())?.ok_or("No screen found")?;
        let corner = monitor.position().to_logical::<f64>(monitor.scale_factor());
        let builder = tauri::WebviewWindowBuilder::new(&app, LABEL, tauri::WebviewUrl::default())
            .title("VmaX overlay")
            .inner_size(300.0, 420.0)
            .position(corner.x + 12.0, corner.y + 12.0)
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .resizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .content_protected(true)
            .focused(false)
            .focusable(false);
        #[cfg(target_os = "windows")]
        let builder = builder.additional_browser_args(WEBVIEW_ARGS.get().map_or("", String::as_str));
        let window = builder.build().map_err(|error| error.to_string())?;
        if let Err(error) = window.set_ignore_cursor_events(true) {
            // Better no overlay than one that swallows clicks meant for the game.
            let _ = window.destroy();
            return Err(error.to_string());
        }
        Ok(())
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, on, host);
        Err("The game overlay is for computers".into())
    }
}
