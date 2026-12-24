//! Text typed on a viewer's phone, on a Linux host, in whatever keyboard layout the host uses.
//!
//! Windows types any character directly. Linux has no single way, so the best available one is
//! used, in this order:
//! 1. Wayland with the desktop's remote control portal: the desktop types the character itself.
//! 2. X11: the character's key in the current layout, or a spare key lent to it for a moment.
//! 3. Wayland without that portal (Sway, Hyprland): the `wtype` program, where it is installed.
//! 4. Otherwise the virtual keyboard, which assumes a US layout.
//!
//! Characters are typed one at a time, in order, on their own thread, so a slow desktop never
//! holds up mouse or controller input.
use ashpd::desktop::Session;
use ashpd::desktop::remote_desktop::{KeyState, RemoteDesktop};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

/// A spare X11 key goes back to having no character this long after the last one typed.
const LEND_FOR: Duration = Duration::from_millis(500);

type Portal = (Arc<RemoteDesktop>, Weak<Session<RemoteDesktop>>);
static PORTAL: Mutex<Option<Portal>> = Mutex::new(None);

/// The screen share's remote control session, while it lasts.
pub fn attach_portal(proxy: Arc<RemoteDesktop>, session: &Arc<Session<RemoteDesktop>>) {
    *PORTAL.lock().unwrap_or_else(|e| e.into_inner()) = Some((proxy, Arc::downgrade(session)));
}

/// Queues `character` to be typed on this PC.
pub fn type_char(character: char) {
    static TYPIST: OnceLock<Mutex<Sender<char>>> = OnceLock::new();
    let sender = TYPIST.get_or_init(|| {
        let (sender, receiver) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("vmax-typing".into())
            .spawn(move || typist(receiver));
        Mutex::new(sender)
    });
    let _ = sender.lock().unwrap_or_else(|e| e.into_inner()).send(character);
}

fn typist(characters: mpsc::Receiver<char>) {
    let mut x11 = None::<X11Keys>;
    let mut x11_tried = false;
    loop {
        let character = match characters.recv_timeout(LEND_FOR) {
            Ok(character) => character,
            Err(RecvTimeoutError::Timeout) => {
                if let Some(keys) = x11.as_mut() {
                    keys.give_back();
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let keysym = keysym(character);
        super::host_linux::typing_for_a_guest();
        if through_portal(keysym) {
            continue;
        }
        if is_wayland() {
            if !character.is_control() && with_wtype(character) {
                continue;
            }
        } else {
            if !x11_tried {
                x11_tried = true;
                x11 = X11Keys::connect()
                    .inspect_err(|error| tracing::info!(%error, "X11 typing unavailable"))
                    .ok();
            }
            if let Some(keys) = x11.as_mut() {
                match keys.type_keysym(keysym) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(error) => {
                        tracing::warn!(%error, "X11 typing failed");
                        x11 = None;
                        x11_tried = false;
                    }
                }
            }
        }
        super::host_linux::type_us(character);
    }
}

pub(crate) fn is_wayland() -> bool {
    // Started with X11 forced on a Wayland desktop, X11 itself would only show a black screen.
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty())
        || std::env::var_os("XDG_SESSION_TYPE").is_some_and(|kind| kind == "wayland")
}

fn through_portal(keysym: u32) -> bool {
    let portal = PORTAL.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some((proxy, session)) = portal else {
        return false;
    };
    let Some(session) = session.upgrade() else {
        return false;
    };
    tauri::async_runtime::block_on(async {
        for state in [KeyState::Pressed, KeyState::Released] {
            proxy
                .notify_keyboard_keysym(&session, keysym as i32, state, Default::default())
                .await?;
        }
        Ok::<_, ashpd::Error>(())
    })
    .inspect_err(|error| tracing::warn!(%error, "portal typing failed"))
    .is_ok()
}

/// `wtype` brings its own keyboard layout, so any character works.
fn with_wtype(character: char) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let typed = || -> std::io::Result<bool> {
        let mut child = Command::new("wtype").arg("-").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        // Dropping its input ends the text.
        if let Some(mut input) = child.stdin.take() {
            input.write_all(character.encode_utf8(&mut [0; 4]).as_bytes())?;
        }
        Ok(child.wait()?.success())
    };
    typed().unwrap_or(false)
}

/// The X11 key symbol for a character.
fn keysym(character: char) -> u32 {
    match character {
        '\n' | '\r' => 0xff0d, // Return
        '\t' => 0xff09,        // Tab
        '\u{8}' => 0xff08,     // BackSpace
        '\u{7f}' => 0xffff,    // Delete
        ' '..='~' | '\u{a0}'..='\u{ff}' => character as u32,
        other => 0x0100_0000 | other as u32,
    }
}

const SHIFT_L: u32 = 0xffe1;

/// The X server's key table, with keys lent to characters it has no key for.
struct X11Keys {
    conn: x11rb::rust_connection::RustConnection,
    first: u8,
    per_key: u8,
    table: Vec<u32>,
    /// Keys with no character, free to lend.
    spare: Vec<u8>,
    /// Keys lent out, oldest first.
    lent: Vec<u8>,
}

impl X11Keys {
    fn connect() -> Result<Self, String> {
        use x11rb::connection::{Connection, RequestConnection};
        use x11rb::protocol::xproto::ConnectionExt;
        let (conn, _) = x11rb::connect(None).map_err(|e| e.to_string())?;
        conn.extension_information(x11rb::protocol::xtest::X11_EXTENSION_NAME)
            .map_err(|e| e.to_string())?
            .ok_or("the X server has no XTEST")?;
        let setup = conn.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let reply = conn
            .get_keyboard_mapping(first, last - first + 1)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?;
        let mut keys = Self {
            conn,
            first,
            per_key: reply.keysyms_per_keycode,
            table: reply.keysyms,
            spare: Vec::new(),
            lent: Vec::new(),
        };
        // Lending from the top, far from real keys.
        keys.spare = (first..=last).rev().filter(|&code| keys.syms(code).iter().all(|&s| s == 0)).collect();
        Ok(keys)
    }

    fn syms(&self, code: u8) -> &[u32] {
        let at = usize::from(code - self.first) * usize::from(self.per_key);
        self.table.get(at..at + usize::from(self.per_key)).unwrap_or_default()
    }

    /// Key and whether Shift goes with it, in the first layout group.
    fn find(&self, keysym: u32) -> Option<(u8, bool)> {
        let codes = (0..self.table.len() / usize::from(self.per_key.max(1))).map(|i| self.first + i as u8);
        codes.into_iter().find_map(|code| {
            let syms = self.syms(code);
            if syms.first() == Some(&keysym) {
                Some((code, false))
            } else if syms.get(1) == Some(&keysym) {
                Some((code, true))
            } else {
                None
            }
        })
    }

    /// False when it cannot be typed this way.
    fn type_keysym(&mut self, keysym: u32) -> Result<bool, String> {
        let (code, shift) = match self.find(keysym) {
            Some(found) => found,
            None => match self.lend(keysym)? {
                Some(code) => (code, false),
                None => return Ok(false),
            },
        };
        let shift_key = if shift { self.find(SHIFT_L).map(|(code, _)| code) } else { None };
        if shift && shift_key.is_none() {
            return Ok(false);
        }
        let mut presses = Vec::new();
        presses.extend(shift_key.map(|code| (code, true)));
        presses.extend([(code, true), (code, false)]);
        presses.extend(shift_key.map(|code| (code, false)));
        for (code, down) in presses {
            self.fake(code, down)?;
        }
        self.sync()?;
        Ok(true)
    }

    fn fake(&self, code: u8, down: bool) -> Result<(), String> {
        use x11rb::protocol::xproto::{KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
        use x11rb::protocol::xtest::ConnectionExt;
        let kind = if down { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT };
        self.conn
            .xtest_fake_input(kind, code, x11rb::CURRENT_TIME, x11rb::NONE, 0, 0, 0)
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn sync(&self) -> Result<(), String> {
        use x11rb::protocol::xproto::ConnectionExt;
        self.conn
            .get_input_focus()
            .map_err(|e| e.to_string())?
            .reply()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Points a spare key at `keysym`, with and without Shift.
    fn lend(&mut self, keysym: u32) -> Result<Option<u8>, String> {
        let code = match self.spare.pop() {
            Some(code) => code,
            // All spare keys are lent: take back the oldest.
            None if !self.lent.is_empty() => self.lent.remove(0),
            None => return Ok(None),
        };
        self.map(code, keysym)?;
        self.lent.push(code);
        Ok(Some(code))
    }

    fn map(&mut self, code: u8, keysym: u32) -> Result<(), String> {
        use x11rb::protocol::xproto::ConnectionExt;
        let mut syms = vec![0u32; usize::from(self.per_key)];
        for sym in syms.iter_mut().take(2) {
            *sym = keysym;
        }
        self.conn
            .change_keyboard_mapping(1, code, self.per_key, &syms)
            .map_err(|e| e.to_string())?;
        self.sync()?;
        let at = usize::from(code - self.first) * usize::from(self.per_key);
        if let Some(slot) = self.table.get_mut(at..at + syms.len()) {
            slot.copy_from_slice(&syms);
        }
        Ok(())
    }

    /// Lent keys go back to having no character, as they were.
    fn give_back(&mut self) {
        while let Some(code) = self.lent.pop() {
            if self.map(code, 0).is_err() {
                return;
            }
            self.spare.push(code);
        }
    }
}

impl Drop for X11Keys {
    fn drop(&mut self) {
        self.give_back();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_become_key_symbols() {
        assert_eq!(keysym('a'), 0x61);
        assert_eq!(keysym('~'), 0x7e);
        assert_eq!(keysym('é'), 0xe9);
        assert_eq!(keysym('€'), 0x0100_20ac);
        assert_eq!(keysym('অ'), 0x0100_0985);
        assert_eq!(keysym('\n'), 0xff0d);
        assert_eq!(keysym('\u{8}'), 0xff08);
    }

    /// Needs an X server (`xvfb-run ... --ignored`).
    #[test]
    #[ignore]
    fn real_linux_x11_types_characters_missing_from_the_layout() {
        let mut keys = X11Keys::connect().expect("X11 with XTEST");
        let spare = keys.spare.len();
        assert!(spare > 0, "a spare key to lend");
        assert!(keys.find(keysym('a')).is_some(), "plain letters have their own key");
        assert!(keys.type_keysym(keysym('a')).unwrap());
        // Not on any key of a US layout: a spare key is lent, then given back.
        assert!(keys.find(keysym('অ')).is_none());
        assert!(keys.type_keysym(keysym('অ')).unwrap());
        assert_eq!(keys.find(keysym('অ')).map(|(_, shift)| shift), Some(false));
        keys.give_back();
        assert_eq!(keys.spare.len(), spare);
        assert!(keys.find(keysym('অ')).is_none());
        // The server agrees.
        let fresh = X11Keys::connect().unwrap();
        assert!(fresh.find(keysym('অ')).is_none());
    }
}
