//! Desklasso's own keys while a game is in front, on X11: push-to-talk, and the overlay's.
//!
//! X11 tells which keyboard a key came from, so one typed for a guest never counts: a guest must
//! never open the host's microphone. Nothing is swallowed and no other key is remembered.
//! shortcut: Wayland keeps keys from apps in the background, so there they need Desklasso in front
//! until the desktops' global shortcuts portal is used.
use super::{host_linux, type_linux};
use std::{
    os::fd::AsRawFd,
    sync::{Mutex, atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering}},
};
use tauri::Emitter;
use x11rb::{
    connection::Connection,
    protocol::{Event, xinput::{self, ConnectionExt, XIEventMask}},
    rust_connection::RustConnection,
};

/// Odd while listening. Each change ends the thread of the one before.
static TURN: AtomicU32 = AtomicU32::new(0);
static CHANGE: Mutex<()> = Mutex::new(());
/// Key code of the talk key; 0 for none.
static TALK: AtomicU32 = AtomicU32::new(0);
static OVERLAY: AtomicBool = AtomicBool::new(false);

/// The talk key's scan code, and whether the overlay's keys are wanted. False when only the page can
/// hear them.
pub fn set(app: &tauri::AppHandle, talk: Option<u32>, overlay: bool) -> Result<bool, String> {
    if type_linux::is_wayland() {
        return Ok(false);
    }
    let _change = CHANGE.lock().unwrap_or_else(|e| e.into_inner());
    let talk = talk.and_then(host_linux::key_code).map_or(0, |key| u32::from(key.0));
    if TALK.swap(talk, Ordering::Relaxed) != talk {
        crate::voice::talk_key(false);
    }
    OVERLAY.store(overlay, Ordering::Relaxed);
    let turn = TURN.load(Ordering::Acquire);
    let (wanted, listening) = (overlay || talk != 0, turn % 2 == 1);
    if wanted && !listening {
        let app = app.clone();
        listen(turn + 1, move |key| {
            let _ = app.emit("vmax://overlay-key", key);
        })?;
    } else if !wanted && listening {
        TURN.store(turn + 1, Ordering::Release);
    }
    Ok(true)
}

fn listen(turn: u32, overlay: impl Fn(&'static str) + Send + 'static) -> Result<(), String> {
    let conn = connect().map_err(|error| error.to_string())?;
    TURN.store(turn, Ordering::Release);
    std::thread::Builder::new()
        .name("vmax-app-keys".into())
        .spawn(move || {
            if let Err(error) = run(&conn, turn, &overlay) {
                tracing::warn!(%error, "keys outside Desklasso are not heard any more");
                // The next `set` starts again.
                let _ = TURN.compare_exchange(turn, turn + 1, Ordering::AcqRel, Ordering::Acquire);
            }
            crate::voice::talk_key(false);
        })
        .map_err(|error| {
            TURN.store(turn + 1, Ordering::Release);
            error.to_string()
        })?;
    Ok(())
}

fn connect() -> Result<RustConnection, Box<dyn std::error::Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    // From 2.1 on, keys are also told while a game holds the keyboard.
    let version = conn.xinput_xi_query_version(2, 2)?.reply()?;
    if (version.major_version, version.minor_version) < (2, 1) {
        return Err("this X server is too old".into());
    }
    let root = conn.setup().roots[screen].root;
    let mask = XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_KEY_RELEASE;
    let masks = [xinput::EventMask { deviceid: xinput::Device::ALL_MASTER.into(), mask: vec![mask] }];
    conn.xinput_xi_select_events(root, &masks)?.check()?;
    Ok(conn)
}

fn run(conn: &RustConnection, turn: u32, overlay: &dyn Fn(&'static str)) -> Result<(), Box<dyn std::error::Error>> {
    let held = AtomicU16::new(0);
    while TURN.load(Ordering::Acquire) == turn {
        let Some(event) = conn.poll_for_event()? else {
            let mut waiting = libc::pollfd { fd: conn.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 };
            unsafe { libc::poll(&mut waiting, 1, 250) };
            continue;
        };
        let (key, pressed) = match event {
            Event::XinputRawKeyPress(key) => (key, true),
            Event::XinputRawKeyRelease(key) => (key, false),
            _ => continue,
        };
        // X11 counts keys from 8.
        let code = key.detail.saturating_sub(8);
        let talk = TALK.load(Ordering::Relaxed);
        let for_talk = talk != 0 && code == talk;
        let scan = match code {
            97 => 0xe01d,
            100 => 0xe038,
            code => code,
        };
        if !(for_talk || matches!(scan, 0x1d | 0xe01d | 0x2a | 0x36 | 0x38 | 0xe038 | 0x18 | 0x40..=0x42)) || from_a_guest(conn, key.sourceid) {
            continue;
        }
        if for_talk {
            crate::voice::talk_key(pressed);
        }
        if let Some(key) = super::overlay_key(&held, scan, pressed) && !for_talk && OVERLAY.load(Ordering::Relaxed) {
            overlay(key);
        }
    }
    Ok(())
}

/// Keys Desklasso types for guests come from its own virtual keyboard, or from X11's.
fn from_a_guest(conn: &RustConnection, device: u16) -> bool {
    let name = conn
        .xinput_xi_query_device(device)
        .ok()
        .and_then(|reply| reply.reply().ok())
        .and_then(|reply| Some(String::from_utf8_lossy(&reply.infos.first()?.name).into_owned()));
    // A keyboard that cannot be told apart does not count either.
    name.is_none_or(|name| name.starts_with("VmaX") || name.contains("XTEST"))
}

/// Needs an X server (`xvfb-run ... --ignored`). Its own keyboard is the XTEST one, which must
/// not count.
#[cfg(test)]
#[test]
#[ignore]
fn real_linux_x11_keys_typed_for_a_guest_do_not_count() {
    use x11rb::protocol::{xproto::{KEY_PRESS_EVENT, KEY_RELEASE_EVENT}, xtest::ConnectionExt as _};
    let heard = connect().unwrap();
    let (conn, screen) = x11rb::connect(None).unwrap();
    let root = conn.setup().roots[screen].root;
    for kind in [KEY_PRESS_EVENT, KEY_RELEASE_EVENT] {
        // Right Ctrl.
        conn.xtest_fake_input(kind, 97 + 8, 0, root, 0, 0, 0).unwrap().check().unwrap();
    }
    let mut seen = vec![];
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while seen.len() < 2 && std::time::Instant::now() < end {
        match heard.poll_for_event().unwrap() {
            Some(Event::XinputRawKeyPress(key)) => seen.push((key.detail, true, from_a_guest(&heard, key.sourceid))),
            Some(Event::XinputRawKeyRelease(key)) => seen.push((key.detail, false, from_a_guest(&heard, key.sourceid))),
            _ => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
    assert_eq!(seen, [(105, true, true), (105, false, true)], "heard in the background, and known as not the user's");
    assert!(!from_a_guest(&heard, 3), "the main keyboard itself is the user's");
}
