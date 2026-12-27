//! Chat, files and the people list of a multi-player room.
//!
//! A packet is `[channel, from, to, kind, body...]`. The host stamps `from` and passes a guest's
//! packet on to the others, so nobody can speak as somebody else. Versions without this feature
//! ignore the channel.
use crate::{commands::AppState, network::SessionTx, protocol::ChannelId, voice::Voice};
use base64::Engine;
use bytes::{BufMut, Bytes, BytesMut};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, atomic::{AtomicU16, Ordering}},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::{sync::watch, time::Instant};

/// Guests are 0 to 3, by player slot.
pub const HOST: u8 = 0xfe;
pub const EVERYONE: u8 = 0xff;
const MESSAGE: u8 = 0;
const CHUNK: u8 = 1;
const HEADER: usize = 4;
/// Both transports carry a packet up to 8 KB.
pub const MAX_PACKET: usize = 8 * 1024;
const CHUNK_LEN: usize = 4 * 1024;
/// The page hands a file over in pieces this big, and waits for the other side in between.
const PART_LEN: usize = 64 * 1024;
/// shortcut: a fixed 8 Mbps for all files together, so they never crowd out the video; follow the
/// stream's own rate if that turns out too slow.
// Shares the link with the game, so it stays well below what the video needs.
const BYTES_PER_SEC: u64 = 512 * 1024;
/// Sent but not yet confirmed. Waiting for every part made far-away files crawl.
const IN_FLIGHT: u64 = 2 * PART_LEN as u64;
const MAX_FILE: u64 = 1024 * 1024 * 1024;
const MAX_CHAT: usize = 1_000;
/// Voice chats came with this version, so nobody there cuts a longer text.
const MAX_ROOM_CHAT: usize = 1_800;
/// The same list as in src/lib/social.ts.
const REACTIONS: [&str; 8] = ["👍", "❤️", "😂", "😮", "😢", "🎉", "🔥", "👀"];
const MAX_AVATAR: usize = 6_000;
/// Unanswered offers kept from one person.
const MAX_OFFERS: usize = 8;
const ACK_TIMEOUT: Duration = Duration::from_secs(30);
const EVENT: &str = "vmax://social";
const ROOM_EVENT: &str = "vmax://room-social";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: u8,
    pub name: Option<String>,
    /// False for a guest whose Desklasso is too old for chat.
    pub social: bool,
    pub voice: bool,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SocialMessage {
    /// A guest can chat. Sent once, when it joins.
    Hello,
    /// The sender joined or left the voice chat, or muted itself.
    Voice { joined: bool, muted: bool },
    /// From the host only.
    Roster { you: u8, people: Vec<Person> },
    Chat {
        text: String,
        /// What answers and reactions point at. 0 from versions without them.
        #[serde(default)]
        id: u32,
        /// The message this one answers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply: Option<u32>,
    },
    /// The sender puts a small sign on a message, or takes it away.
    React { id: u32, emoji: String, on: bool },
    /// The sender is writing right now.
    Typing,
    /// How the sender looks in the chat. Versions before 7.8.3 ignore it.
    Profile { name: Option<String>, avatar: Option<String> },
    FileOffer {
        id: u32,
        name: String,
        size: u64,
        /// A small picture of a picture.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview: Option<String>,
    },
    FileAccept { id: u32 },
    FileAck { id: u32, received: u64 },
    FileCancel { id: u32 },
    /// A part of a text or picture someone copied, between the host and a guest only.
    Clipboard { id: u32, part: u16, of: u16, picture: bool, text: String },
    /// A guest wants the host's games.
    AskGames,
    /// The host's games, in pages. `on` is false when the host does not share them.
    Games { on: bool, first: bool, list: Vec<crate::games::Game> },
    /// A guest wants the host to start one of them.
    StartGame { id: u32 },
    /// What the host can take from this guest, sent once after its `Hello`.
    Features { pen: bool, draw: bool },
    /// Part of a line a guest draws on the host's shared screen, in 65535ths of the picture.
    Draw { line: u32, points: Vec<[u16; 2]> },
    /// The host started a game for someone.
    GameStarted { name: String },
    /// A guest that may only watch asks for more.
    AskControl,
    /// What this guest may use now, from the host. Also its answer when it says no.
    Control { keyboard: bool, mouse: bool, controller: bool },
    #[serde(other)]
    Unknown,
}

impl SocialMessage {
    /// Nobody is the host of a voice chat, so nobody there may say what only a host may.
    fn fits_a_room(&self) -> bool {
        matches!(
            self,
            Self::Chat { .. } | Self::React { .. } | Self::Typing | Self::FileOffer { .. } | Self::FileAccept { .. } | Self::FileAck { .. } | Self::FileCancel { .. }
        )
    }

    pub fn features() -> Self {
        Self::Features { pen: cfg!(any(target_os = "windows", target_os = "linux")), draw: crate::drawing::possible() }
    }
}

pub enum Body<'a> {
    Message(SocialMessage),
    Chunk { id: u32, offset: u64, data: &'a [u8] },
}

pub fn message(to: u8, message: &SocialMessage) -> Bytes {
    let mut bytes = vec![ChannelId::Social as u8, HOST, to, MESSAGE];
    // Plain numbers, strings and lists always encode.
    let _ = serde_json::to_writer(&mut bytes, message);
    bytes.into()
}

fn chunk(to: u8, id: u32, offset: u64, data: &[u8]) -> Bytes {
    let mut bytes = BytesMut::with_capacity(HEADER + 12 + data.len());
    bytes.put_slice(&[ChannelId::Social as u8, HOST, to, CHUNK]);
    bytes.put_u32(id);
    bytes.put_u64(offset);
    bytes.put_slice(data);
    bytes.freeze()
}

/// Who sent a packet, who it is for and what it says. `None` when it is not a whole one.
pub fn decode(bytes: &[u8]) -> Option<(u8, u8, Body<'_>)> {
    if bytes.len() > MAX_PACKET {
        return None;
    }
    let [_, from, to, kind, body @ ..] = bytes else { return None };
    let body = match *kind {
        MESSAGE => Body::Message(serde_json::from_slice(body).ok()?),
        CHUNK if body.len() > 12 => Body::Chunk {
            id: u32::from_be_bytes(body[..4].try_into().ok()?),
            offset: u64::from_be_bytes(body[4..12].try_into().ok()?),
            data: &body[12..],
        },
        _ => return None,
    };
    Some((*from, *to, body))
}

/// The packet as the host passes it on, with the sender it really came from.
pub fn stamp(bytes: &[u8], from: u8) -> Bytes {
    let mut bytes = BytesMut::from(bytes);
    if let Some(sender) = bytes.get_mut(1) {
        *sender = from;
    }
    bytes.freeze()
}

struct Incoming {
    name: String,
    size: u64,
    received: u64,
    acked: u64,
    /// The unfinished file and where it goes when complete. `None` until it is accepted.
    file: Option<(std::io::BufWriter<std::fs::File>, PathBuf, PathBuf)>,
}

impl Drop for Incoming {
    fn drop(&mut self) {
        if let Some((file, part, _)) = self.file.take() {
            drop(file);
            let _ = std::fs::remove_file(part);
        }
    }
}

/// How far the other side got with a file being sent; `None` once it is cancelled.
type Progress = watch::Sender<Option<u64>>;

#[derive(Default)]
pub struct Social {
    /// Of a voice chat, where nobody is the host and there is only text and files.
    room: bool,
    incoming: Mutex<HashMap<(u8, u32), Incoming>>,
    outgoing: Mutex<HashMap<(u8, u32), Progress>>,
    next_send: tokio::sync::Mutex<Option<Instant>>,
    /// My own number in this room, and one more; 0 before the first roster.
    me: AtomicU16,
    copied: Mutex<HashMap<u8, crate::clipboard::Parts>>,
    /// When a guest last asked for something slow.
    asked: Mutex<Option<std::time::Instant>>,
}

#[derive(Clone, Serialize)]
struct Event<'a> {
    from: u8,
    #[serde(flatten)]
    what: What<'a>,
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum What<'a> {
    Message { message: &'a SocialMessage },
    Progress { id: u32, received: u64, path: Option<&'a str> },
}

fn emit(app: &AppHandle, event: &str, from: u8, what: What<'_>) {
    let _ = app.emit(event, Event { from, what });
}

impl Social {
    pub fn for_room() -> Self {
        Self { room: true, ..Self::default() }
    }

    fn max_chat(&self) -> usize {
        if self.room { MAX_ROOM_CHAT } else { MAX_CHAT }
    }

    fn event(&self) -> &'static str {
        if self.room { ROOM_EVENT } else { EVENT }
    }

    /// Someone left: their transfers end.
    pub fn gone(&self, who: u8) {
        self.incoming.lock().unwrap_or_else(|e| e.into_inner()).retain(|key, _| key.0 != who);
        self.outgoing.lock().unwrap_or_else(|e| e.into_inner()).retain(|key, progress| {
            if key.0 == who {
                progress.send_replace(None);
            }
            key.0 != who
        });
    }

    /// Ends every transfer, with the session.
    pub fn clear(&self) {
        self.me.store(0, Ordering::Relaxed);
        self.copied.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.incoming.lock().unwrap_or_else(|e| e.into_inner()).clear();
        for (_, progress) in self.outgoing.lock().unwrap_or_else(|e| e.into_inner()).drain() {
            progress.send_replace(None);
        }
    }

    /// Transfers with anyone who is not here any more end.
    fn keep(&self, people: &[Person]) {
        let here = |id: u8| people.iter().any(|person| person.id == id);
        self.incoming.lock().unwrap_or_else(|e| e.into_inner()).retain(|key, _| here(key.0));
        self.outgoing.lock().unwrap_or_else(|e| e.into_inner()).retain(|key, progress| {
            if !here(key.0) {
                progress.send_replace(None);
            }
            here(key.0)
        });
    }

    fn hosting(&self) -> bool {
        self.me.load(Ordering::Relaxed) == u16::from(HOST) + 1
    }

    /// Lists or starts the host's games for a guest, away from the stream's own work.
    fn games(&self, app: &AppHandle, from: u8, start: Option<u32>) {
        if !self.hosting() {
            return;
        }
        let Ok(mut asked) = self.asked.lock() else { return };
        // Reading the list takes a moment, and one press is one game.
        if asked.is_some_and(|at| at.elapsed() < Duration::from_millis(500)) {
            return;
        }
        *asked = Some(std::time::Instant::now());
        drop(asked);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let shared = crate::games::shared();
            let mut answers = vec![];
            match start {
                Some(id) if shared => {
                    if let Ok(Ok(name)) = tauri::async_runtime::spawn_blocking(move || crate::games::start(id)).await {
                        let started = SocialMessage::GameStarted { name };
                        emit(&app, EVENT, from, What::Message { message: &started });
                        answers.push(started);
                    }
                }
                _ => {
                    let list = if shared { tauri::async_runtime::spawn_blocking(crate::games::list).await.unwrap_or_default() } else { vec![] };
                    let mut pages = list.chunks(crate::games::PAGE).map(<[_]>::to_vec);
                    answers.push(SocialMessage::Games { on: shared, first: true, list: pages.next().unwrap_or_default() });
                    answers.extend(pages.map(|list| SocialMessage::Games { on: shared, first: false, list }));
                }
            }
            let Ok(tx) = session(app.state::<AppState>().inner()).await else { return };
            for answer in answers {
                tx.send_social(self::message(from, &answer));
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        });
    }

    /// Handles one packet. Returns what to send back, if anything.
    pub fn receive(&self, app: &AppHandle, bytes: &[u8]) -> Option<Bytes> {
        let (from, _, body) = decode(bytes)?;
        match body {
            Body::Message(mut message) => {
                if self.room && !message.fits_a_room() {
                    return None;
                }
                match &mut message {
                    SocialMessage::Chat { text, .. } => {
                        *text = clean_chat(text, self.max_chat())?;
                    }
                    SocialMessage::React { emoji, .. } if !REACTIONS.contains(&emoji.as_str()) => return None,
                    SocialMessage::React { .. } | SocialMessage::Typing => {}
                    SocialMessage::Profile { name, avatar } => {
                        *name = name.as_deref().and_then(crate::protocol::guest_name);
                        *avatar = avatar.take().filter(|avatar| is_small_avatar(avatar));
                    }
                    SocialMessage::FileOffer { id, name, size, preview } => {
                        *preview = preview.take().filter(|preview| is_small_avatar(preview));
                        *name = safe_file_name(name);
                        let mut incoming = self.incoming.lock().ok()?;
                        // Sent again to someone whose connection broke, who already has it.
                        if self.room && incoming.contains_key(&(from, *id)) {
                            return None;
                        }
                        let waiting = incoming.iter().filter(|(key, file)| key.0 == from && file.file.is_none()).count();
                        if *size > MAX_FILE || waiting >= MAX_OFFERS || incoming.contains_key(&(from, *id)) {
                            return Some(self::message(from, &SocialMessage::FileCancel { id: *id }));
                        }
                        incoming.insert((from, *id), Incoming { name: name.clone(), size: *size, received: 0, acked: 0, file: None });
                    }
                    SocialMessage::FileAck { id, received } => {
                        if let Some(progress) = self.outgoing.lock().ok()?.get(&(from, *id)) {
                            progress.send_replace(Some(*received));
                        }
                    }
                    SocialMessage::FileCancel { id } => {
                        self.incoming.lock().ok()?.remove(&(from, *id));
                        if let Some(progress) = self.outgoing.lock().ok()?.remove(&(from, *id)) {
                            progress.send_replace(None);
                        }
                    }
                    SocialMessage::Unknown | SocialMessage::Hello => return None,
                    SocialMessage::Clipboard { id, part, of, picture, text } => {
                        // Between the host and a guest, never from one guest to another.
                        if crate::clipboard::sharing() && (self.hosting() || from == HOST) {
                            let whole = self.copied.lock().ok()?.entry(from).or_default().add(*id, *part, *of, *picture, std::mem::take(text));
                            if let Some(copied) = whole {
                                crate::clipboard::receive(app, copied);
                            }
                        }
                        return None;
                    }
                    SocialMessage::AskGames => {
                        self.games(app, from, None);
                        return None;
                    }
                    SocialMessage::StartGame { id } => {
                        self.games(app, from, Some(*id));
                        return None;
                    }
                    SocialMessage::Draw { line, points } => {
                        #[cfg(desktop)]
                        if self.hosting() && from != HOST {
                            crate::drawing::draw(app, from, *line, points);
                        }
                        #[cfg(not(desktop))]
                        let _ = (line, points);
                        return None;
                    }
                    SocialMessage::Features { .. } | SocialMessage::Control { .. } if from != HOST => return None,
                    SocialMessage::Control { .. } => {}
                    SocialMessage::AskControl if !self.hosting() => return None,
                    SocialMessage::AskControl => {}
                    SocialMessage::Features { .. } => {}
                    // Only the host has games to show.
                    SocialMessage::Games { .. } | SocialMessage::GameStarted { .. } if from != HOST => return None,
                    SocialMessage::Games { .. } | SocialMessage::GameStarted { .. } => {}
                    SocialMessage::Roster { you, people } => {
                        self.me.store(u16::from(*you) + 1, Ordering::Relaxed);
                        self.keep(people);
                    }
                    SocialMessage::Voice { .. } | SocialMessage::FileAccept { .. } => {}
                }
                emit(app, self.event(), from, What::Message { message: &message });
                None
            }
            Body::Chunk { id, offset, data } => {
                let mut incoming = self.incoming.lock().ok()?;
                let file = incoming.get_mut(&(from, id))?;
                match file.write(offset, data) {
                    Ok(None) => None,
                    Ok(Some(done)) => {
                        let received = file.received;
                        if done.is_some() {
                            incoming.remove(&(from, id));
                        }
                        emit(app, self.event(), from, What::Progress { id, received, path: done.as_deref().and_then(Path::to_str) });
                        Some(self::message(from, &SocialMessage::FileAck { id, received }))
                    }
                    Err(error) => {
                        tracing::warn!(%error, "a shared file was stopped");
                        incoming.remove(&(from, id));
                        let cancel = SocialMessage::FileCancel { id };
                        emit(app, self.event(), from, What::Message { message: &cancel });
                        Some(self::message(from, &cancel))
                    }
                }
            }
        }
    }

    /// Takes an offered file: it goes to Downloads, under a name that is not in use yet.
    pub fn accept(&self, app: &AppHandle, from: u8, id: u32) -> Result<(), String> {
        let folder = app.path().download_dir().map_err(|e| e.to_string())?.join("Desklasso");
        let mut incoming = self.incoming.lock().map_err(|e| e.to_string())?;
        let offer = incoming.get_mut(&(from, id)).ok_or("That file is no longer offered.")?;
        offer.open(&folder)
    }

    pub fn forget(&self, peer: u8, id: u32) {
        self.incoming.lock().unwrap_or_else(|e| e.into_inner()).remove(&(peer, id));
        if let Some(progress) = self.outgoing.lock().unwrap_or_else(|e| e.into_inner()).remove(&(peer, id)) {
            progress.send_replace(None);
        }
    }

    /// Sends one piece of a file and waits until the other side has it.
    pub async fn send_part(
        &self,
        to: u8,
        id: u32,
        offset: u64,
        data: &str,
        last: bool,
        send: impl Fn(Bytes) -> bool,
    ) -> Result<(), String> {
        const STOPPED: &str = "The file was stopped.";
        let data = base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string())?;
        if data.is_empty() || data.len() > PART_LEN {
            return Err("That piece of the file has the wrong size.".into());
        }
        let mut progress = {
            let mut outgoing = self.outgoing.lock().map_err(|e| e.to_string())?;
            if offset == 0 {
                outgoing.insert((to, id), watch::channel(Some(0)).0);
            }
            outgoing.get(&(to, id)).ok_or(STOPPED)?.subscribe()
        };
        let end = offset + data.len() as u64;
        for (index, piece) in data.chunks(CHUNK_LEN).enumerate() {
            self.pace(piece.len()).await;
            if progress.borrow().is_none() {
                return Err(STOPPED.into());
            }
            let bytes = chunk(to, id, offset + (index * CHUNK_LEN) as u64, piece);
            if !send(bytes) {
                self.forget(to, id);
                return Err("The connection is too busy for this file. Try again.".into());
            }
        }
        let needed = if last { end } else { end.saturating_sub(IN_FLIGHT) };
        let arrived = tokio::time::timeout(ACK_TIMEOUT, progress.wait_for(|got| got.is_none_or(|got| got >= needed))).await;
        let complete = matches!(&arrived, Ok(Ok(got)) if got.is_some());
        drop(arrived);
        if last || !complete {
            self.forget(to, id);
        }
        if complete { Ok(()) } else { Err(STOPPED.into()) }
    }

    /// Waits for this many bytes' turn. Short sleeps overshoot on Windows, so a late wake-up is
    /// made up for, up to a point.
    async fn pace(&self, len: usize) {
        let mut next = self.next_send.lock().await;
        let now = Instant::now();
        let at = next.map_or(now, |at| at.max(now - Duration::from_millis(50)));
        *next = Some(at + Duration::from_micros(len as u64 * 1_000_000 / BYTES_PER_SEC));
        tokio::time::sleep_until(at).await;
    }
}

impl Incoming {
    fn open(&mut self, folder: &Path) -> Result<(), String> {
        if self.file.is_some() {
            return Ok(());
        }
        std::fs::create_dir_all(folder).map_err(|e| format!("Could not open {}: {e}", folder.display()))?;
        let (stem, extension) = match self.name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() => (stem.to_string(), format!(".{extension}")),
            _ => (self.name.clone(), String::new()),
        };
        for copy in 0..1_000 {
            let name = if copy == 0 { self.name.clone() } else { format!("{stem} ({copy}){extension}") };
            let target = folder.join(&name);
            let part = folder.join(format!("{name}.part"));
            if target.exists() {
                continue;
            }
            // `create_new` never opens somebody else's file, so nothing is ever overwritten.
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&part) {
                Ok(file) => {
                    self.file = Some((std::io::BufWriter::with_capacity(PART_LEN, file), part, target));
                    return Ok(());
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("Could not save the file: {error}")),
            }
        }
        Err("Too many files have that name.".into())
    }

    /// `None` while there is nothing to report, `Some(None)` after each piece and
    /// `Some(Some(path))` when the file is whole.
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<Option<Option<PathBuf>>, String> {
        let (file, _, _) = self.file.as_mut().ok_or("not accepted")?;
        if offset != self.received || self.received + data.len() as u64 > self.size {
            return Err("a piece is missing".into());
        }
        file.write_all(data).map_err(|e| e.to_string())?;
        self.received += data.len() as u64;
        if self.received == self.size {
            let Some((file, part, target)) = self.file.take() else { return Ok(None) };
            drop(file.into_inner().map_err(|e| e.to_string())?);
            if target.exists() {
                return Err(format!("{} appeared meanwhile", target.display()));
            }
            std::fs::rename(&part, &target).map_err(|e| e.to_string())?;
            mark_from_internet(&target);
            return Ok(Some(Some(target)));
        }
        // The sender waits after each whole part.
        if self.received - self.acked >= PART_LEN as u64 {
            self.acked = self.received;
            return Ok(Some(None));
        }
        Ok(None)
    }
}

/// Windows then warns before it runs a program someone sent, as it does for a download.
fn mark_from_internet(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(not(target_os = "windows"))]
    let _ = path;
}

/// A picture small enough for one packet, and nothing but a picture.
pub(crate) fn is_small_avatar(avatar: &str) -> bool {
    is_jpeg(avatar, MAX_AVATAR)
}

/// A picture the page can show, of at most `max` characters, and nothing else.
pub(crate) fn is_jpeg(url: &str, max: usize) -> bool {
    url.len() <= max
        && url.strip_prefix("data:image/jpeg;base64,").is_some_and(|data| {
            !data.is_empty() && data.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+/=".contains(&byte))
        })
}

/// What a chat line may hold; `None` when nothing is left.
fn clean_chat(text: &str, max: usize) -> Option<String> {
    let text: String = text.chars().filter(|ch| *ch == '\n' || !ch.is_control()).take(max).collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// A plain file name: no folders, no characters or device names that mean something to Windows.
pub fn safe_file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        // Invisible direction marks can make "gpj.exe" read as "exe.jpg".
        .filter(|ch| !ch.is_control() && !matches!(ch, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|ch| if "<>:\"|?*".contains(ch) { '_' } else { ch })
        .collect();
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    // Keeps the ending, which says what the file is.
    let length = clean.chars().count();
    let clean: String = if length > 120 { clean.chars().skip(length - 120).collect() } else { clean.to_string() };
    let stem = clean.split('.').next().unwrap_or_default().trim().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|ch: char| ch.is_ascii_digit());
    if clean.is_empty() || clean.starts_with('.') || device {
        format!("file_{}", clean.trim_start_matches('.'))
    } else {
        clean
    }
}

/// Ends chat, transfers and voice with the session.
pub(crate) fn end(social: &Social, voice: &Mutex<Option<Voice>>) {
    social.clear();
    let voice = voice.lock().unwrap_or_else(|e| e.into_inner()).take();
    if voice.is_some() {
        // Closing the microphone waits for its thread.
        std::thread::spawn(move || drop(voice));
    }
}

const NO_CHAT: &str = "This connection has no chat. Both sides need this version of Desklasso and the Auto protocol.";

pub(crate) async fn session(state: &AppState) -> Result<SessionTx, String> {
    state.active_tx.lock().await.clone().filter(SessionTx::has_social).ok_or_else(|| NO_CHAT.to_string())
}

fn sent(ok: bool) -> Result<(), String> {
    if ok { Ok(()) } else { Err("Nobody could receive that yet.".into()) }
}

/// Where chat goes: the stream, or the voice chat beside it.
enum Way {
    Stream(SessionTx),
    Room(std::sync::Arc<crate::voice_room::Room>),
}

impl Way {
    async fn find(state: &AppState, room: bool) -> Result<Self, String> {
        if room { Ok(Self::Room(crate::voice_room::room(state).await?)) } else { Ok(Self::Stream(session(state).await?)) }
    }

    fn send(&self, to: u8, bytes: Bytes) -> bool {
        match self {
            Self::Stream(tx) => tx.send_social(bytes),
            Self::Room(room) => room.send_packet(to, &bytes),
        }
    }

    fn tell(&self, to: u8, what: &SocialMessage) -> Result<(), String> {
        sent(self.send(to, message(to, what)))
    }

    fn social<'a>(&'a self, state: &'a AppState) -> &'a Social {
        match self {
            Self::Stream(_) => &state.social,
            Self::Room(room) => &room.social,
        }
    }
}

#[tauri::command]
pub async fn send_chat(state: State<'_, AppState>, room: bool, id: u32, text: String, reply: Option<u32>) -> Result<String, String> {
    let way = Way::find(&state, room).await?;
    let text = clean_chat(&text, way.social(&state).max_chat()).ok_or("Type a message first.")?;
    way.tell(EVERYONE, &SocialMessage::Chat { text: text.clone(), id, reply })?;
    Ok(text)
}

#[tauri::command]
pub async fn send_reaction(state: State<'_, AppState>, room: bool, id: u32, emoji: String, on: bool) -> Result<(), String> {
    Way::find(&state, room).await?.tell(EVERYONE, &SocialMessage::React { id, emoji, on })
}

#[tauri::command]
pub async fn send_typing(state: State<'_, AppState>, room: bool) -> Result<(), String> {
    Way::find(&state, room).await?.tell(EVERYONE, &SocialMessage::Typing)
}

/// Shows this user's name and picture to one person, or to everyone in the room.
#[tauri::command]
pub async fn send_profile(state: State<'_, AppState>, to: Option<u8>, name: Option<String>, avatar: Option<String>) -> Result<(), String> {
    let name = name.as_deref().and_then(crate::protocol::guest_name);
    let avatar = avatar.filter(|avatar| is_small_avatar(avatar));
    sent(session(&state).await?.send_social(message(to.unwrap_or(EVERYONE), &SocialMessage::Profile { name, avatar })))
}

/// Offers a file to everyone in the room. Nothing is sent until someone takes it.
#[tauri::command]
pub async fn offer_file(state: State<'_, AppState>, room: bool, id: u32, name: String, size: u64, preview: Option<String>) -> Result<(), String> {
    if size == 0 {
        return Err("That file is empty.".into());
    }
    if size > MAX_FILE {
        return Err("Files can be up to 1 GB.".into());
    }
    let preview = preview.filter(|preview| is_small_avatar(preview));
    Way::find(&state, room).await?.tell(EVERYONE, &SocialMessage::FileOffer { id, name: safe_file_name(&name), size, preview })
}

/// Asks the host for its games; they arrive as a message.
#[tauri::command]
pub async fn ask_games(state: State<'_, AppState>) -> Result<(), String> {
    sent(session(&state).await?.send_social(message(HOST, &SocialMessage::AskGames)))
}

#[tauri::command]
pub async fn ask_start_game(state: State<'_, AppState>, id: u32) -> Result<(), String> {
    sent(session(&state).await?.send_social(message(HOST, &SocialMessage::StartGame { id })))
}

/// Asks the host for the keyboard, mouse and controller. The answer arrives as a message.
#[tauri::command]
pub async fn ask_control(state: State<'_, AppState>) -> Result<(), String> {
    sent(session(&state).await?.send_social(message(HOST, &SocialMessage::AskControl)))
}

/// Part of a line on the host's shared screen. No points: drawing is about to begin.
#[tauri::command]
pub async fn send_drawing(state: State<'_, AppState>, line: u32, points: Vec<[u16; 2]>) -> Result<(), String> {
    if points.len() > crate::drawing::MAX_POINTS {
        return Err("Too many points at once.".into());
    }
    sent(session(&state).await?.send_social(message(HOST, &SocialMessage::Draw { line, points })))
}

#[tauri::command]
pub async fn answer_file(app: AppHandle, state: State<'_, AppState>, room: bool, from: u8, id: u32, accept: bool) -> Result<(), String> {
    let way = Way::find(&state, room).await?;
    let answer = if accept {
        way.social(&state).accept(&app, from, id)?;
        SocialMessage::FileAccept { id }
    } else {
        way.social(&state).forget(from, id);
        SocialMessage::FileCancel { id }
    };
    way.tell(from, &answer)
}

#[tauri::command]
pub async fn send_file_part(
    state: State<'_, AppState>,
    room: bool,
    to: u8,
    id: u32,
    offset: u64,
    data: String,
    last: bool,
) -> Result<(), String> {
    let way = Way::find(&state, room).await?;
    way.social(&state).send_part(to, id, offset, &data, last, |bytes| way.send(to, bytes)).await
}

/// Stops one transfer, in either direction.
#[tauri::command]
pub async fn cancel_file(state: State<'_, AppState>, room: bool, peer: u8, id: u32) -> Result<(), String> {
    let way = Way::find(&state, room).await?;
    way.social(&state).forget(peer, id);
    let _ = way.tell(peer, &SocialMessage::FileCancel { id });
    Ok(())
}

/// Joins, leaves or changes the voice chat. Returns why the microphone is missing, if it is.
#[tauri::command]
pub async fn set_voice(
    app: AppHandle,
    state: State<'_, AppState>,
    joined: bool,
    muted: bool,
    deafened: bool,
) -> Result<Option<String>, String> {
    let tx = session(&state).await?;
    let mut problem = None;
    if joined && state.room.joined().await {
        return Err("You are already in a voice chat.".into());
    }
    if joined {
        if state.voice.lock().map_err(|e| e.to_string())?.is_none() {
            #[cfg(target_os = "android")]
            crate::phone::ready_to_talk(&app).await;
            let (talk, speaker) = (tx.clone(), app.clone());
            let (voice, error) = tauri::async_runtime::spawn_blocking(move || {
                Voice::start(
                    move |who| {
                        let _ = speaker.emit("vmax://speaking", who);
                    },
                    move |bytes| {
                        talk.send_social(bytes);
                    },
                )
            })
            .await
            .map_err(|e| e.to_string())?;
            problem = error;
            *state.voice.lock().map_err(|e| e.to_string())? = Some(voice);
        }
        if let Some(voice) = state.voice.lock().map_err(|e| e.to_string())?.as_ref() {
            voice.set(muted, deafened);
        }
    } else {
        let voice = state.voice.lock().map_err(|e| e.to_string())?.take();
        let _ = tauri::async_runtime::spawn_blocking(move || drop(voice)).await;
    }
    let muted = muted || deafened || problem.is_some();
    if let Some(room) = tx.hybrid.as_ref() {
        room.set_host_person(|me| {
            me.voice = joined;
            me.muted = muted;
        });
        state.social.receive(&app, &room.host_roster());
    } else {
        sent(tx.send_social(message(HOST, &SocialMessage::Voice { joined, muted })))?;
    }
    Ok(problem)
}

/// How loud one person is for me, 0 to 200%.
#[tauri::command]
pub fn set_person_volume(state: State<'_, AppState>, who: u8, percent: u16) -> Result<(), String> {
    if let Some(voice) = state.voice.lock().map_err(|e| e.to_string())?.as_ref() {
        voice.set_volume(who, percent);
    }
    Ok(())
}

/// The microphones and speakers of this device.
#[tauri::command]
pub async fn sound_devices() -> Result<serde_json::Value, String> {
    let (inputs, outputs) = tauri::async_runtime::spawn_blocking(crate::audio::sound_devices).await.map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "inputs": inputs, "outputs": outputs }))
}

/// The microphone for voice and the speaker for voice and the stream. Takes effect at once.
#[tauri::command]
pub fn set_sound_devices(input: Option<String>, output: Option<String>) {
    crate::audio::choose_sound_devices(input, output);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_round_trip_and_the_host_names_the_sender() {
        let chat = SocialMessage::Chat { text: "hi".into(), id: 7, reply: Some(3) };
        let sent = stamp(&message(EVERYONE, &chat), 2);
        let Some((2, EVERYONE, Body::Message(got))) = decode(&sent) else { panic!("not decoded") };
        assert_eq!(got, chat);
        let bytes = chunk(1, 7, 4096, b"data");
        let Some((HOST, 1, Body::Chunk { id: 7, offset: 4096, data: b"data" })) = decode(&bytes) else { panic!("not decoded") };
        assert!(chunk(1, 1, 0, &[0; CHUNK_LEN]).len() <= MAX_PACKET);
        assert!(decode(&[8, 0]).is_none());
        assert!(decode(&[8, 0, 0, CHUNK, 1]).is_none());
        // Something a later version sends must not be an error.
        let Some((_, _, Body::Message(SocialMessage::Unknown))) = decode(b"\x08\x00\xff\x00{\"type\":\"later\"}") else { panic!("not decoded") };
    }

    #[test]
    fn the_longest_message_fits_and_a_room_has_no_host() {
        // The worst case: every letter takes four bytes, or is escaped.
        for letter in ["😀", "\""] {
            let text = clean_chat(&letter.repeat(9_000), MAX_ROOM_CHAT).unwrap();
            assert!(message(EVERYONE, &SocialMessage::Chat { text, id: u32::MAX, reply: Some(u32::MAX) }).len() <= MAX_PACKET);
        }
        // Older versions send only the text.
        let Some((_, _, Body::Message(old))) = decode(b"\x08\x00\xff\x00{\"type\":\"chat\",\"text\":\"hi\"}") else { panic!("not decoded") };
        assert_eq!(old, SocialMessage::Chat { text: "hi".into(), id: 0, reply: None });
        assert!(old.fits_a_room());
        assert!(!SocialMessage::Control { keyboard: true, mouse: true, controller: true }.fits_a_room());
        assert!(!SocialMessage::Roster { you: 0, people: vec![] }.fits_a_room());
        assert!(!SocialMessage::Clipboard { id: 0, part: 0, of: 1, picture: false, text: String::new() }.fits_a_room());
    }

    #[test]
    fn a_profile_fits_one_packet_and_carries_only_a_picture() {
        let picture = |len| format!("data:image/jpeg;base64,{}", "A".repeat(len));
        assert!(is_small_avatar(&picture(100)));
        assert!(!is_small_avatar(&picture(MAX_AVATAR)));
        assert!(!is_small_avatar("data:image/svg+xml;base64,AAAA"));
        assert!(!is_small_avatar("data:image/jpeg;base64,AA\"x"));
        let widest = SocialMessage::Profile { name: Some("\u{1f600}".repeat(40)), avatar: Some(picture(MAX_AVATAR - 23)) };
        assert!(message(EVERYONE, &widest).len() <= MAX_PACKET);
        assert!(decode(&message(EVERYONE, &widest)).is_some());
    }

    #[test]
    fn games_previews_and_copied_text_fit_one_packet() {
        let list = vec![crate::games::Game { id: u32::MAX, name: "\u{6c49}".repeat(38) }; crate::games::PAGE];
        let copied = crate::clipboard::split(&"\u{1}".repeat(1_500)).remove(0);
        let preview = Some(format!("data:image/jpeg;base64,{}", "A".repeat(MAX_AVATAR - 23)));
        for widest in [
            SocialMessage::Games { on: true, first: true, list },
            SocialMessage::Draw { line: u32::MAX, points: vec![[u16::MAX; 2]; crate::drawing::MAX_POINTS] },
            SocialMessage::features(),
            SocialMessage::Clipboard { id: 1, part: 0, of: 2, picture: false, text: copied },
            SocialMessage::Clipboard { id: 1, part: 899, of: 900, picture: true, text: "A".repeat(6_000) },
            SocialMessage::FileOffer { id: 1, name: "\u{6c49}".repeat(120), size: MAX_FILE, preview },
        ] {
            assert!(decode(&message(EVERYONE, &widest)).is_some(), "{} bytes", message(EVERYONE, &widest).len());
        }
        // An offer from before previews.
        let old = b"\x08\x00\xff\x00{\"type\":\"file_offer\",\"id\":1,\"name\":\"a\",\"size\":2}";
        assert!(matches!(decode(old), Some((_, _, Body::Message(SocialMessage::FileOffer { preview: None, .. })))));
    }

    #[test]
    fn a_sent_name_can_not_leave_the_folder() {
        for (given, kept) in [
            ("..\\..\\Windows\\evil.exe", "evil.exe"),
            ("/etc/passwd", "passwd"),
            ("..", "file_"),
            (".bashrc", "file_bashrc"),
            ("a:b?.txt", "a_b_.txt"),
            ("con.txt", "file_con.txt"),
            ("LPT1", "file_LPT1"),
            ("photo\u{202e}gpj.exe", "photogpj.exe"),
            ("name. . ", "name"),
            ("", "file_"),
        ] {
            assert_eq!(safe_file_name(given), kept, "{given:?}");
        }
        assert!(safe_file_name(&format!("{}.png", "x".repeat(400))).ends_with(".png"));
        assert_eq!(clean_chat(" \u{7} \n", MAX_CHAT), None);
        assert_eq!(clean_chat(&"x".repeat(9_000), MAX_CHAT).map(|text| text.len()), Some(MAX_CHAT));
        let widest = SocialMessage::Chat { text: "\u{1f600}".repeat(MAX_CHAT), id: 1, reply: None };
        assert!(message(EVERYONE, &widest).len() <= MAX_PACKET);
    }

    #[test]
    fn a_file_arrives_whole_and_never_replaces_another() {
        let folder = std::env::temp_dir().join(format!("vmax-social-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "mine").unwrap();
        let offer = |size| Incoming { name: "a.txt".into(), size, received: 0, acked: 0, file: None };
        let mut file = offer(6);
        assert!(file.write(0, b"abc").is_err(), "nothing is written before it is accepted");
        file.open(&folder).unwrap();
        assert_eq!(file.write(0, b"abc"), Ok(None));
        assert!(file.write(0, b"abc").is_err(), "a repeated piece");
        assert!(file.write(3, b"defg").is_err(), "more than was offered");
        let done = file.write(3, b"def").unwrap().flatten().unwrap();
        assert_eq!(done, folder.join("a (1).txt"));
        assert_eq!(std::fs::read(&done).unwrap(), b"abcdef");
        assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"mine");
        let mut stopped = offer(6);
        stopped.open(&folder).unwrap();
        stopped.write(0, b"abc").unwrap();
        drop(stopped);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2, "an unfinished file is removed");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test]
    async fn a_part_waits_for_the_other_side() {
        let social = Social::default();
        let data = base64::engine::general_purpose::STANDARD.encode([1u8; 5_000]);
        let sent = Mutex::new(0);
        social.send_part(1, 9, 0, &data, false, |bytes| {
            let Some((_, _, Body::Chunk { data, .. })) = decode(&bytes) else { panic!("not a chunk") };
            let mut total = sent.lock().unwrap();
            *total += data.len() as u64;
            social.outgoing.lock().unwrap()[&(1, 9)].send_replace(Some(*total));
            true
        }).await.unwrap();
        assert_eq!(*sent.lock().unwrap(), 5_000);
        social.keep(&[]);
        assert!(social.send_part(1, 9, 5_000, &data, true, |_| true).await.is_err(), "they left");
    }
}
