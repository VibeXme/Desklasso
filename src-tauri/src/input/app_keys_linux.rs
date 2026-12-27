//! Desklasso's own keys while a game is in front: push-to-talk, the overlay's, and taking control back.
//!
//! X11 tells which keyboard a key came from, so one typed for a guest never counts: a guest must
//! never open the host's microphone. Nothing is swallowed and no other key is remembered.
//!
//! Wayland keeps keys from apps in the background. There the desktop's global shortcuts portal listens
//! for four of them, asks the user once, and lets them choose other keys in the desktop's settings.
//! F6 to F8 are left out: the desktop would keep them from every game and from a host being played on.
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use futures_util::StreamExt;
use super::{host_linux, type_linux};
use std::{
    os::fd::AsRawFd,
    sync::{Mutex, OnceLock, atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering}},
};
use tokio::sync::watch;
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
        ask_desktop(app, talk.is_some() || overlay);
        // The page listens too: the desktop keeps a key it took to itself, so none counts twice.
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
        listen(turn + 1, move |key| super::app_key(&app, key))?;
    } else if !wanted && listening {
        TURN.store(turn + 1, Ordering::Release);
    }
    Ok(true)
}

const TALK_ID: &str = "push-to-talk";
/// Name, what the desktop's settings call it, the key it starts with, and what `app_key` does for it.
const SHORTCUTS: [(&str, &str, &str, &str); 4] = [
    (TALK_ID, "Push to talk", "CTRL+ALT+v", ""),
    ("overlay", "Show or hide the overlay", "CTRL+SHIFT+o", "open"),
    ("mute", "Mute or unmute the microphone", "CTRL+SHIFT+F9", "mute"),
    ("take-back", "Take control back from guests", "CTRL+SHIFT+BackSpace", super::TAKE_BACK),
];
/// A key press this soon after one typed for a guest may be the guest's.
const GUEST_ECHO: std::time::Duration = std::time::Duration::from_millis(250);

static PORTAL: Mutex<Option<String>> = Mutex::new(None);

/// How the desktop's global shortcuts went, for reports.
pub fn portal_state() -> String {
    PORTAL.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| "not used yet".into())
}

fn note_portal(state: String) {
    *PORTAL.lock().unwrap_or_else(|e| e.into_inner()) = Some(state);
}

fn ask_desktop(app: &tauri::AppHandle, wanted: bool) {
    static WANTED: OnceLock<watch::Sender<bool>> = OnceLock::new();
    let sender = WANTED.get_or_init(|| {
        let (sender, mut receiver) = watch::channel(false);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            while receiver.wait_for(|wanted| *wanted).await.is_ok() {
                if let Err(error) = portal_keys(&app, &mut receiver).await {
                    // Someone who said no is not asked again until Desklasso starts again.
                    tracing::info!(%error, "no global shortcuts, keys need Desklasso in front");
                    note_portal(format!("unavailable: {error}"));
                    return;
                }
            }
        });
        sender
    });
    sender.send_replace(wanted);
}

async fn portal_keys(app: &tauri::AppHandle, wanted: &mut watch::Receiver<bool>) -> ashpd::Result<()> {
    let portal = GlobalShortcuts::new().await?;
    let session = portal.create_session(Default::default()).await?;
    let ended = async {
        let mut pressed = std::pin::pin!(portal.receive_activated().await?);
        let mut released = std::pin::pin!(portal.receive_deactivated().await?);
        let keys = SHORTCUTS.map(|(id, name, key, _)| NewShortcut::new(id, name).preferred_trigger(key));
        let bound = portal.bind_shortcuts(&session, &keys, None, Default::default()).await?.response()?;
        note_portal(format!("on, {} of {} keys", bound.shortcuts().len(), SHORTCUTS.len()));
        loop {
            tokio::select! {
                key = pressed.next() => {
                    let Some(key) = key else { return Err(ashpd::Error::NoResponse) };
                    // The desktop does not say whose key it was, and a guest must not open the microphone.
                    if host_linux::typed_for_a_guest_within(GUEST_ECHO) {
                        continue;
                    }
                    if key.shortcut_id() == TALK_ID {
                        crate::voice::talk_key(true);
                    } else if let Some((.., asks)) = SHORTCUTS.iter().find(|(id, ..)| *id == key.shortcut_id()) {
                        super::app_key(app, asks);
                    }
                }
                key = released.next() => {
                    let Some(key) = key else { return Err(ashpd::Error::NoResponse) };
                    if key.shortcut_id() == TALK_ID {
                        crate::voice::talk_key(false);
                    }
                }
                changed = wanted.changed() => {
                    // Joining voice lets go of the keys for a moment; that is no reason to close.
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    if changed.is_err() || !*wanted.borrow_and_update() {
                        return Ok(());
                    }
                }
            }
        }
    }
    .await;
    crate::voice::talk_key(false);
    let _ = session.close().await;
    ended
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
        if !(for_talk || matches!(scan, 0x1d | 0xe01d | 0x2a | 0x36 | 0x38 | 0xe038 | 0x18 | 0x0e | 0x40..=0x43)) || from_a_guest(conn, key.sourceid) {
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
    name.is_none_or(|name| name.starts_with("Desklasso") || name.contains("XTEST"))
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
