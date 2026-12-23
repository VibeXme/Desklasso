//! Shares copied text and pictures between the host and its viewers. Off until the user turns it
//! on, and then only for what is copied from that moment on.
//! shortcut: text only on Android, whose clipboard hands out pictures as links to other apps' files;
//! read those through its content resolver if someone asks for it.

use crate::{commands::AppState, social::{self, SocialMessage}};
use std::{
    sync::{Mutex, atomic::{AtomicU32, Ordering}},
    time::Duration,
};

/// Odd while sharing. Each change ends the watcher of the one before.
static TURN: AtomicU32 = AtomicU32::new(0);
/// What was copied or received last (a picture as its hash), so nothing is sent back to where it
/// came from.
static LAST: Mutex<String> = Mutex::new(String::new());

/// In characters. One packet holds a part even when every character needs escaping.
const PART: usize = 1_000;
const MAX_PARTS: usize = 64;
/// A picture travels as base64, which needs none.
const PICTURE_PART: usize = 6_000;
/// About 4 MB as PNG: a detailed 1440p screenshot.
const MAX_PICTURE_PARTS: usize = 900;
/// Each way; a bigger one could fill the memory of whoever opens it.
#[cfg(desktop)]
const MAX_SIDE: u32 = 8_192;

/// Something that can be copied.
#[derive(Clone, Debug, PartialEq)]
pub enum Copied {
    Text(String),
    /// PNG in base64.
    Picture(String),
}

pub fn split(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    chars.chunks(PART).map(|part| part.iter().collect()).collect()
}

#[cfg(desktop)]
fn split_picture(base64: &str) -> Vec<String> {
    base64.as_bytes().chunks(PICTURE_PART).map(|part| String::from_utf8_lossy(part).into_owned()).collect()
}

/// Puts the parts of one copy together again.
#[derive(Default)]
pub struct Parts {
    id: u32,
    picture: bool,
    parts: Vec<String>,
}

impl Parts {
    pub fn add(&mut self, id: u32, part: u16, of: u16, picture: bool, text: String) -> Option<Copied> {
        if part == 0 {
            *self = Self { id, picture, parts: vec![] };
        }
        let (most, size) = if picture { (MAX_PICTURE_PARTS, PICTURE_PART) } else { (MAX_PARTS, PART) };
        let fits = id == self.id
            && picture == self.picture
            && usize::from(part) == self.parts.len()
            && part < of
            && usize::from(of) <= most;
        if !fits || text.chars().count() > size {
            self.parts.clear();
            return None;
        }
        self.parts.push(text);
        (self.parts.len() == usize::from(of)).then(|| {
            let whole = std::mem::take(&mut self.parts).concat();
            if picture { Copied::Picture(whole) } else { Copied::Text(whole) }
        })
    }
}

#[cfg(target_os = "android")]
static PHONE: Mutex<Option<std::sync::Arc<crate::phone::Phone>>> = Mutex::new(None);

#[cfg(target_os = "android")]
fn phone() -> Option<std::sync::Arc<crate::phone::Phone>> {
    PHONE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn sharing() -> bool {
    TURN.load(Ordering::Acquire) % 2 == 1
}

#[tauri::command]
pub async fn set_clipboard_sharing(app: tauri::AppHandle, on: bool) -> Result<(), String> {
    let turn = TURN.load(Ordering::Acquire);
    if (turn % 2 == 1) == on {
        return Ok(());
    }
    #[cfg(target_os = "android")]
    if on {
        let phone = crate::phone::Phone::new(&app).await?;
        *PHONE.lock().unwrap_or_else(|e| e.into_inner()) = Some(phone.into());
    }
    TURN.store(turn + 1, Ordering::Release);
    if on {
        std::thread::Builder::new()
            .name("vmax-clipboard".into())
            .spawn(move || watch(&app, turn + 1))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Something another person in the stream copied.
pub fn receive(app: &tauri::AppHandle, copied: Copied) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if !sharing() {
            return;
        }
        if matches!(&copied, Copied::Text(text) if *text == *last) {
            return;
        }
        let written = write(&app, &copied);
        if let Err(error) = written {
            tracing::warn!(%error, "what someone copied could not be put on this clipboard");
            return;
        }
        #[cfg(target_os = "android")]
        if let Copied::Text(text) = copied {
            *last = text;
        }
        // The system may give it back with other line ends or transparency.
        #[cfg(desktop)]
        if let Some((mark, _)) = read(&app) {
            *last = mark;
        }
    });
}

#[cfg(desktop)]
fn write(app: &tauri::AppHandle, copied: &Copied) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    match copied {
        Copied::Text(text) => app.clipboard().write_text(text.clone()).map_err(|error| error.to_string()),
        Copied::Picture(png) => {
            let (rgba, width, height) = unpack(png)?;
            app.clipboard().write_image(&tauri::image::Image::new_owned(rgba, width, height)).map_err(|error| error.to_string())
        }
    }
}

#[cfg(target_os = "android")]
fn write(_: &tauri::AppHandle, copied: &Copied) -> Result<(), String> {
    match copied {
        Copied::Text(text) => phone().ok_or("not sharing")?.copy(text),
        Copied::Picture(_) => Err("pictures are for computers".into()),
    }
}

enum Content {
    Text,
    #[cfg(desktop)]
    Picture(Vec<u8>, u32, u32),
}

/// What is on the clipboard, with a mark to know it again: the text, or the picture's hash.
#[cfg(desktop)]
fn read(app: &tauri::AppHandle) -> Option<(String, Content)> {
    use sha2::Digest;
    use tauri_plugin_clipboard_manager::ClipboardExt;
    if let Ok(text) = app.clipboard().read_text()
        && !text.is_empty()
    {
        return Some((text, Content::Text));
    }
    let image = app.clipboard().read_image().ok()?;
    let (width, height) = (image.width(), image.height());
    let mark = format!("picture {width} {}", hex::encode(sha2::Sha256::digest(image.rgba())));
    Some((mark, Content::Picture(image.rgba().to_vec(), width, height)))
}

#[cfg(target_os = "android")]
fn read(_: &tauri::AppHandle) -> Option<(String, Content)> {
    phone()?.copied_text().filter(|text| !text.is_empty()).map(|text| (text, Content::Text))
}

/// The text on this device's clipboard, whether or not it is shared.
pub async fn text(app: &tauri::AppHandle) -> Option<String> {
    #[cfg(desktop)]
    let text = tauri_plugin_clipboard_manager::ClipboardExt::clipboard(app).read_text().ok();
    #[cfg(target_os = "android")]
    let text = crate::phone::Phone::new(app).await.ok()?.copied_text();
    text.filter(|text| !text.is_empty())
}

/// PNG in base64, or `None` when it is too big to share.
#[cfg(desktop)]
fn pack(rgba: &[u8], width: u32, height: u32) -> Option<String> {
    use base64::Engine;
    if width.max(height) > MAX_SIDE {
        return None;
    }
    let mut file = vec![];
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    let text = base64::engine::general_purpose::STANDARD.encode(file);
    (text.len() <= PICTURE_PART * MAX_PICTURE_PARTS).then_some(text)
}

#[cfg(desktop)]
fn unpack(text: &str) -> Result<(Vec<u8>, u32, u32), String> {
    use base64::Engine;
    let file = base64::engine::general_purpose::STANDARD.decode(text).map_err(|error| error.to_string())?;
    let mut reader = png::Decoder::new(std::io::Cursor::new(file)).read_info().map_err(|error| error.to_string())?;
    let (width, height) = (reader.info().width, reader.info().height);
    // Only what `pack` makes: another kind of PNG is not from Desklasso.
    if width.max(height) > MAX_SIDE || reader.output_color_type() != (png::ColorType::Rgba, png::BitDepth::Eight) {
        return Err("not a picture Desklasso sends".into());
    }
    let mut rgba = vec![0; width as usize * height as usize * 4];
    reader.next_frame(&mut rgba).map_err(|error| error.to_string())?;
    Ok((rgba, width, height))
}

fn watch(app: &tauri::AppHandle, turn: u32) {
    use tauri::Manager;
    let mut change = None;
    let mut first = true;
    while TURN.load(Ordering::Acquire) == turn {
        let now = change_number();
        if now.is_none() || now != change {
            change = now;
            // Android says so on screen when an app reads the clipboard: only for a new copy.
            if first && cfg!(target_os = "android") {
                first = now.is_none();
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            let copied = if is_secret() { None } else { read(app) };
            // Asked again: a password may have been copied while this was read.
            if let Some((mark, content)) = copied.filter(|(mark, _)| *mark != *last && !is_secret()) {
                last.clone_from(&mark);
                drop(last);
                // What was copied before sharing began stays here.
                if !first {
                    let (picture, parts) = match content {
                        Content::Text => (false, split(&mark)),
                        #[cfg(desktop)]
                        Content::Picture(rgba, width, height) => {
                            (true, pack(&rgba, width, height).map(|text| split_picture(&text)).unwrap_or_default())
                        }
                    };
                    tauri::async_runtime::block_on(send(app.state::<AppState>().inner(), picture, parts));
                }
            }
            first = false;
        }
        std::thread::sleep(Duration::from_millis(if now.is_some() { 300 } else { 1_000 }));
    }
}

async fn send(state: &AppState, picture: bool, parts: Vec<String>) {
    if !picture && parts.len() > MAX_PARTS {
        return;
    }
    let Ok(tx) = social::session(state).await else { return };
    // Guests share with the host only.
    let to = if tx.hybrid.is_some() { social::EVERYONE } else { social::HOST };
    let id = rand::random();
    let of = parts.len() as u16;
    for (part, text) in parts.into_iter().enumerate() {
        if !tx.send_social(social::message(to, &SocialMessage::Clipboard { id, part: part as u16, of, picture, text })) {
            return;
        }
        // The queue is short, and chat and voice use it too. Slow enough (2 Mbps for a picture)
        // to leave the video its room.
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Goes up with every copy; `None` where the system does not count them.
fn change_number() -> Option<i64> {
    #[cfg(target_os = "windows")]
    return Some(unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }.into());
    #[cfg(target_os = "android")]
    return phone()?.clipboard_stamp();
    #[cfg(not(any(target_os = "windows", target_os = "android")))]
    None
}

/// Password managers mark what they copy as not for clipboard tools. On Android those never get
/// this far, see `readClipboard` in tools/VmaxPhone.kt.
fn is_secret() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::{Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW}, core::w};
        [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")]
            .into_iter()
            .any(|name| unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok() })
    }
    #[cfg(target_os = "linux")]
    {
        // KeePassXC, KWallet, Bitwarden and others use this one.
        const MARK: &str = "x-kde-passwordManagerHint";
        use wl_clipboard_rs::paste::{ClipboardType, Seat, get_mime_types};
        if crate::input::type_linux::is_wayland()
            && let Ok(kinds) = get_mime_types(ClipboardType::Regular, Seat::Unspecified)
        {
            return kinds.contains(MARK);
        }
        x11_offers(MARK).unwrap_or(false)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    false
}

/// Whether what is on the X11 clipboard also comes as `kind`.
#[cfg(target_os = "linux")]
fn x11_offers(kind: &str) -> Option<bool> {
    use x11rb::{connection::Connection, protocol::{Event, xproto::{ConnectionExt, CreateWindowAux, WindowClass}}};
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    let window = conn.generate_id().ok()?;
    conn.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new()).ok()?;
    let atom = |name: &str| Some(conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
    let (clipboard, targets, kind) = (atom("CLIPBOARD")?, atom("TARGETS")?, atom(kind)?);
    conn.convert_selection(window, clipboard, targets, targets, x11rb::CURRENT_TIME).ok()?;
    conn.flush().ok()?;
    let end = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        match conn.poll_for_event().ok()? {
            Some(Event::SelectionNotify(answer)) if answer.property == x11rb::NONE => return None,
            Some(Event::SelectionNotify(_)) => break,
            _ if std::time::Instant::now() > end => return None,
            _ => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    let list = conn.get_property(true, window, targets, x11rb::protocol::xproto::AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?;
    Some(list.value32()?.any(|offered| offered == kind))
}

/// Needs an X server (`xvfb-run ... --ignored`).
#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore]
fn real_linux_x11_passwords_are_told_apart() {
    use x11rb::{connection::Connection, protocol::{Event, xproto::*}, wrapper::ConnectionExt as _};
    let (conn, screen) = x11rb::connect(None).unwrap();
    let window = conn.generate_id().unwrap();
    let root = conn.setup().roots[screen].root;
    conn.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new()).unwrap();
    let atom = |name: &str| conn.intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom;
    for (kinds, secret) in [(vec!["UTF8_STRING"], false), (vec!["UTF8_STRING", "x-kde-passwordManagerHint"], true)] {
        conn.set_selection_owner(window, atom("CLIPBOARD"), x11rb::CURRENT_TIME).unwrap().check().unwrap();
        let asked = std::thread::spawn(|| x11_offers("x-kde-passwordManagerHint"));
        let request = loop {
            if let Event::SelectionRequest(request) = conn.wait_for_event().unwrap() {
                break request;
            }
        };
        let offered: Vec<u32> = kinds.iter().map(|kind| atom(kind)).collect();
        conn.change_property32(PropMode::REPLACE, request.requestor, request.property, AtomEnum::ATOM, &offered).unwrap();
        let answer = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: request.property,
        };
        conn.send_event(false, request.requestor, EventMask::NO_EVENT, answer).unwrap().check().unwrap();
        assert_eq!(asked.join().unwrap(), Some(secret), "{kinds:?}");
    }
}

#[cfg(test)]
#[test]
fn a_long_text_arrives_whole_and_a_broken_one_not_at_all() {
    let text = "äß\n\u{1f600}".repeat(1_000);
    let parts = split(&text);
    let of = parts.len() as u16;
    let mut got = Parts::default();
    let mut whole = None;
    for (index, part) in parts.iter().enumerate() {
        assert_eq!(whole, None);
        whole = got.add(7, index as u16, of, false, part.clone());
    }
    assert_eq!(whole, Some(Copied::Text(text)));
    assert_eq!(got.add(8, 0, 2, false, "a".into()), None);
    assert_eq!(got.add(9, 1, 2, false, "b".into()), None, "a part of another text");
    assert_eq!(got.add(8, 1, 2, false, "b".into()), None, "its start is gone");
    assert_eq!(got.add(1, 0, 200, false, "a".into()), None);
    assert_eq!(got.add(1, 0, 1, false, "x".repeat(PART + 1)), None);
    assert_eq!(got.add(2, 0, 2, true, "a".into()), None);
    assert_eq!(got.add(2, 1, 2, false, "b".into()), None, "a picture does not end as text");
}

#[cfg(all(test, desktop))]
#[test]
fn a_picture_arrives_as_it_was() {
    let rgba: Vec<u8> = (0..300 * 200 * 4u32).map(|at| (at * 7 % 251) as u8).collect();
    let packed = pack(&rgba, 300, 200).unwrap();
    assert_eq!(split_picture(&packed).concat(), packed);
    assert_eq!(unpack(&packed).unwrap(), (rgba, 300, 200));
    assert!(unpack("AAAA").is_err());
    assert!(pack(&[], MAX_SIDE + 1, 1).is_none());
}
