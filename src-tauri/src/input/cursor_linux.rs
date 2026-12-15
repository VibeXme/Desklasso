//! Whether a game on this Linux desktop has hidden the pointer, as Windows' GetCursorInfo tells.
//!
//! Games that read raw mouse movement (SDL, Wine, Unity, Unreal) hide the pointer by giving it
//! an empty image, which XFixes reports. Wayland keeps this from other programs, so there the
//! viewer's mouse lock stays in the person's hands.
use std::sync::Mutex;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::rust_connection::RustConnection;

/// Input arrives up to a thousand times a second; the pointer changes far less often.
const FRESH: Duration = Duration::from_millis(100);

struct Watch {
    conn: Option<(RustConnection, usize)>,
    tried: bool,
    checked: Option<(Instant, bool)>,
}

static WATCH: Mutex<Watch> = Mutex::new(Watch { conn: None, tried: false, checked: None });

fn connect() -> Option<(RustConnection, usize)> {
    use x11rb::protocol::xfixes::ConnectionExt;
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty()) {
        return None;
    }
    let (conn, screen) = x11rb::connect(None).ok()?;
    conn.xfixes_query_version(4, 0).ok()?.reply().ok()?;
    Some((conn, screen))
}

/// True while the pointer shows nothing.
pub fn hidden() -> bool {
    let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, hidden)) = watch.checked
        && at.elapsed() < FRESH
    {
        return hidden;
    }
    if watch.conn.is_none() && !watch.tried {
        watch.tried = true;
        watch.conn = connect();
    }
    let hidden = match &watch.conn {
        Some((conn, _)) => match cursor_is_empty(conn) {
            Some(hidden) => hidden,
            None => {
                // The X server went away; try again on the next check.
                watch.conn = None;
                watch.tried = false;
                false
            }
        },
        None => false,
    };
    watch.checked = Some((Instant::now(), hidden));
    hidden
}

fn cursor_is_empty(conn: &RustConnection) -> Option<bool> {
    use x11rb::protocol::xfixes::ConnectionExt;
    let image = conn.xfixes_get_cursor_image().ok()?.reply().ok()?;
    Some(image.cursor_image.iter().all(|pixel| pixel >> 24 == 0))
}

/// The whole desktop's size in pixels.
pub fn desktop_size() -> Option<(i32, i32)> {
    let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    if watch.conn.is_none() && !watch.tried {
        watch.tried = true;
        watch.conn = connect();
    }
    let (conn, screen) = watch.conn.as_ref()?;
    let root = conn.setup().roots.get(*screen)?;
    Some((i32::from(root.width_in_pixels), i32::from(root.height_in_pixels)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs an X server (`xvfb-run ... --ignored`).
    #[test]
    #[ignore]
    fn real_linux_x11_sees_a_game_hide_the_pointer() {
        use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, EventMask, WindowClass};
        use x11rb::wrapper::ConnectionExt as _;
        assert!(desktop_size().is_some_and(|(w, h)| w > 0 && h > 0));
        assert!(!hidden(), "the desktop starts with a visible pointer");

        // A "game": a full-screen window with an empty pointer, under the pointer.
        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[screen].clone();
        let window = conn.generate_id().unwrap();
        let empty = conn.generate_id().unwrap();
        let pixmap = conn.generate_id().unwrap();
        conn.create_pixmap(1, pixmap, root.root, 1, 1).unwrap();
        conn.create_cursor(empty, pixmap, pixmap, 0, 0, 0, 0, 0, 0, 0, 0).unwrap();
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT, window, root.root, 0, 0,
            root.width_in_pixels, root.height_in_pixels, 0, WindowClass::INPUT_OUTPUT, 0,
            &CreateWindowAux::new().cursor(empty).event_mask(EventMask::EXPOSURE),
        ).unwrap();
        conn.map_window(window).unwrap();
        conn.warp_pointer(x11rb::NONE, root.root, 0, 0, 0, 0, 10, 10).unwrap();
        conn.sync().unwrap();
        std::thread::sleep(FRESH * 2);
        assert!(hidden(), "the game's empty pointer counts as hidden");

        conn.destroy_window(window).unwrap();
        conn.sync().unwrap();
        std::thread::sleep(FRESH * 2);
        assert!(!hidden(), "closing the game shows the pointer again");
    }
}
