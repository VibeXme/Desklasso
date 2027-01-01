//! Voice rooms: talk at any time, with or without a stream.
//!
//! Everyone is connected to everyone else directly, so nobody's voice waits on somebody else's
//! upload. A room is a random key plus the address of anyone in it. Whoever joins shows the key,
//! hears who else is there, and calls each of them. Voices travel as datagrams, which are never
//! sent twice; names, muting and requests go over an ordered stream beside them.
use crate::{
    net::{host::Limits, host_ticket, hybrid::{is_invite, setup}, parse_host_ticket},
    protocol::{ChannelId, guest_name},
    social::{Body, EVERYONE, MAX_PACKET, Social, SocialMessage, decode, is_small_avatar, stamp},
    stream_preview::Preview,
    voice::{Heard, Voice},
};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use iroh::{
    Endpoint, EndpointAddr, EndpointId,
    endpoint::{Connection, ConnectionError, QuicTransportConfig, RecvStream, SendStream},
    protocol::{AcceptError, ProtocolHandler, Router},
};
use rand::{Rng, distr::Alphanumeric};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State as Managed};
use tokio::{sync::mpsc, time::timeout};

const ALPN: &[u8] = b"desklasso/voice/1";
/// Each voice is sent to everyone else, so a room stays small.
const MAX_PEOPLE: usize = 8;
const KEY_LEN: usize = 32;
/// Chat packets waiting for one person.
const PACKETS: usize = 128;
/// Messages kept for someone who comes back.
const KEEP_SAID: usize = 40;
const LEFT: u32 = 0;
const DUPLICATE: u32 = 1;
const SETUP: Duration = Duration::from_secs(10);
const DIAL: Duration = Duration::from_secs(15);
/// Someone whose connection broke is called again for this long.
const GIVE_UP: Duration = Duration::from_secs(60);
/// A voice packet is far smaller; anything longer is not one.
const MAX_VOICE: usize = 1_200;
/// One person may ask to watch this often.
const ASK_EVERY: Duration = Duration::from_secs(2);
/// Previews are sent every 12 seconds; faster ones are not worth the work.
const PREVIEW_EVERY: Duration = Duration::from_secs(4);
/// How long an asked-for link to a stream is still welcome.
const ASK_LASTS: Duration = Duration::from_secs(20);

/// What the others see of someone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Face {
    name: Option<String>,
    avatar: Option<String>,
    muted: bool,
    deafened: bool,
    /// Shares a screen that people in the room may watch.
    streaming: bool,
    /// Their Desklasso has text chat here.
    chat: bool,
}

impl Face {
    /// This device's own, whatever its page says about it.
    fn mine(self) -> Self {
        Self { chat: true, ..self }.checked()
    }

    fn checked(self) -> Self {
        Self { name: self.name.as_deref().and_then(guest_name), avatar: self.avatar.filter(|avatar| is_small_avatar(avatar)), ..self }
    }
}

#[derive(Serialize, Deserialize)]
struct Hello {
    key: String,
    ticket: String,
    me: Face,
}

#[derive(Serialize, Deserialize)]
struct Welcome {
    refused: Option<String>,
    me: Face,
    others: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Message {
    Face { me: Face },
    /// Where the sender can be reached now.
    Here { ticket: String },
    /// The sender wants to watch the receiver's stream.
    AskWatch,
    /// The answer: a link that only lets them watch, or none.
    Watch { link: Option<String> },
    /// A small picture of the sender's stream; an empty one takes it back.
    Preview { preview: Preview },
    #[serde(other)]
    Unknown,
}

pub enum Event {
    /// Someone came, left or changed.
    Changed,
    /// This person wants to watch.
    AskWatch(u8),
    /// The stream this device asked for.
    Watch(Option<String>),
    /// What this person shares right now, before anyone watches it.
    Preview(u8, Preview),
    /// Something for the chat, stamped with its sender.
    Packet(Bytes),
}

struct Link {
    connection: Connection,
    messages: mpsc::Sender<Message>,
    /// Chat and files, on a stream of their own so a large file never holds up a request.
    packets: mpsc::Sender<Bytes>,
    dialed_by: EndpointId,
}

struct Peer {
    who: u8,
    address: EndpointAddr,
    face: Face,
    link: Option<Link>,
    /// Since when there is no connection, while there is none.
    lost: Instant,
    /// When they last asked to watch.
    asked: Option<Instant>,
    previewed: Option<Instant>,
    /// Was connected before, so a new connection continues an old one.
    met: bool,
}

struct State {
    me: Face,
    /// The last preview of this device's stream, for whoever comes in later.
    preview: Option<Preview>,
    /// This device's last messages, for someone whose connection broke while they were sent.
    said: std::collections::VecDeque<(Instant, Bytes)>,
    peers: HashMap<EndpointId, Peer>,
    next: u8,
    /// Whose stream this device asked for, and when.
    asked: Option<(EndpointId, Instant)>,
}

pub struct Room {
    endpoint: Endpoint,
    router: Mutex<Option<Router>>,
    key: String,
    state: Mutex<State>,
    voice: Mutex<Option<Voice>>,
    pub(crate) social: Social,
    closed: AtomicBool,
    tell: Box<dyn Fn(&Arc<Room>, Event) + Send + Sync>,
    #[cfg(test)]
    voices: Mutex<Vec<(Instant, Bytes)>>,
}

#[derive(Clone, Serialize)]
pub struct Person {
    id: u8,
    connected: bool,
    #[serde(flatten)]
    face: Face,
}

#[derive(Clone, Serialize)]
pub struct View {
    link: String,
    me: Face,
    people: Vec<Person>,
}

#[derive(Clone)]
struct Door(Weak<Room>);

impl std::fmt::Debug for Door {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("voice room")
    }
}

impl ProtocolHandler for Door {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        if let Some(room) = self.0.upgrade()
            && let Err(error) = room.welcome(connection).await
        {
            tracing::debug!(%error, "someone could not join the voice room");
        }
        Ok(())
    }
}

/// (address, key) from a room's link.
fn parse_link(link: &str) -> Result<(EndpointAddr, String)> {
    let url = url::Url::parse(link.trim()).context("This is not a voice chat link")?;
    ensure!(is_room_link(link), "This is not a voice chat link");
    let part = |wanted: &str| url.query_pairs().find(|(name, _)| name == wanted).map(|(_, value)| value.into_owned());
    let key = part("key").filter(|key| key.len() == KEY_LEN).context("This voice chat link is incomplete")?;
    let ticket = part("ticket").context("This voice chat link is incomplete")?;
    Ok((parse_host_ticket(&ticket)?.endpoint_addr().clone(), key))
}

pub fn is_room_link(link: &str) -> bool {
    url::Url::parse(link.trim()).is_ok_and(|url| url.scheme() == "vmax" && url.host_str() == Some("join") && url.path() == "/voice")
}

fn same_key(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

fn transport() -> Result<QuicTransportConfig> {
    Ok(QuicTransportConfig::builder()
        .max_idle_timeout(Some(Duration::from_secs(10).try_into()?))
        .keep_alive_interval(Duration::from_secs(3))
        // Half a second of voice. Older sound is dropped, not sent late.
        .datagram_send_buffer_size(8 * 1024)
        .congestion_controller_factory(Arc::new(crate::net::steady::Steady))
        .build())
}

async fn bind() -> Result<Endpoint> {
    Endpoint::builder(iroh::endpoint::presets::N0).transport_config(transport()?).bind().await.context("Could not open a connection for voice chat")
}

impl Room {
    fn open(endpoint: Endpoint, key: String, me: Face, tell: impl Fn(&Arc<Room>, Event) + Send + Sync + 'static) -> Arc<Self> {
        let room = Arc::new(Self {
            endpoint: endpoint.clone(),
            router: Mutex::default(),
            key,
            state: Mutex::new(State { me: me.mine(), preview: None, said: Default::default(), peers: HashMap::new(), next: 0, asked: None }),
            voice: Mutex::default(),
            social: Social::for_room(),
            closed: AtomicBool::new(false),
            tell: Box::new(tell),
            #[cfg(test)]
            voices: Default::default(),
        });
        let router = Router::builder(endpoint).accept(ALPN, Door(Arc::downgrade(&room))).spawn();
        *room.router.lock().unwrap_or_else(|e| e.into_inner()) = Some(router);
        room
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn link(&self) -> String {
        #[allow(clippy::expect_used)]
        let mut url = url::Url::parse("vmax://join/voice").expect("a fixed address");
        url.query_pairs_mut().append_pair("ticket", &host_ticket(&self.endpoint)).append_pair("key", &self.key);
        url.to_string()
    }

    fn view(&self) -> View {
        let mut people: Vec<Person> = self
            .state()
            .peers
            .values()
            .map(|peer| Person { id: peer.who, connected: peer.link.is_some(), face: peer.face.clone() })
            .collect();
        people.sort_by_key(|person| person.id);
        View { link: self.link(), me: self.state().me.clone(), people }
    }

    /// Somebody called. They need the key, and a free place.
    async fn welcome(self: &Arc<Self>, connection: Connection) -> Result<()> {
        let (mut send, mut recv) = timeout(SETUP, connection.accept_bi()).await??;
        let hello: Hello = setup::read_within(&mut recv, SETUP).await?;
        let id = connection.remote_id();
        let refused = if self.closed() || !same_key(&hello.key, &self.key) {
            Some("This voice chat has ended.")
        } else {
            None
        };
        // The address only counts for the one who called.
        let address = parse_host_ticket(&hello.ticket)
            .map(|ticket| ticket.endpoint_addr().clone())
            .ok()
            .filter(|address| address.id == id)
            .unwrap_or_else(|| id.into());
        let answer = refused.map_or_else(|| self.admit(address.clone()), |why| Err(why.to_owned()));
        let (me, others) = match answer {
            Ok(answer) => answer,
            Err(why) => {
                setup::write(&mut send, &Welcome { refused: Some(why), me: Face::default(), others: vec![] }).await?;
                send.finish()?;
                let _ = timeout(Duration::from_secs(5), connection.closed()).await;
                return Ok(());
            }
        };
        setup::write(&mut send, &Welcome { refused: None, me, others }).await?;
        self.connected(connection, address, hello.me, send, recv, id);
        Ok(())
    }

    /// Keeps a place for someone. Says who else is here: of two who join at once, the later one
    /// hears about the earlier, so exactly one of them calls the other.
    fn admit(&self, address: EndpointAddr) -> Result<(Face, Vec<String>), String> {
        use iroh_tickets::{Ticket, endpoint::EndpointTicket};
        let mut state = self.state();
        if !state.peers.contains_key(&address.id) && state.peers.len() + 1 >= MAX_PEOPLE {
            return Err(format!("This voice chat is full ({MAX_PEOPLE}/{MAX_PEOPLE})."));
        }
        let others = state
            .peers
            .values()
            .filter(|peer| peer.address.id != address.id && (peer.link.is_some() || peer.lost.elapsed() < SETUP))
            .map(|peer| EndpointTicket::new(peer.address.clone()).encode_string())
            .collect();
        state.expect(address);
        Ok((state.me.clone(), others))
    }

    /// Calls someone in the room.
    async fn dial(self: &Arc<Self>, address: EndpointAddr) -> Result<()> {
        let connection = timeout(DIAL, self.endpoint.connect(address.clone(), ALPN)).await.context("no answer")??;
        let (mut send, mut recv) = timeout(SETUP, connection.open_bi()).await??;
        let me = self.state().me.clone();
        setup::write(&mut send, &Hello { key: self.key.clone(), ticket: host_ticket(&self.endpoint), me }).await?;
        let welcome: Welcome = setup::read_within(&mut recv, SETUP).await?;
        if let Some(why) = welcome.refused {
            bail!("{}", why.chars().take(120).collect::<String>());
        }
        self.connected(connection, address, welcome.me, send, recv, self.endpoint.id());
        for address in welcome.others.iter().take(MAX_PEOPLE).filter_map(|ticket| parse_host_ticket(ticket).ok()) {
            let address = address.endpoint_addr().clone();
            if address.id != self.endpoint.id() && self.state().expect(address.clone()) {
                self.reach(address, Duration::ZERO);
            }
        }
        Ok(())
    }

    /// Calls until someone answers, or gives them up.
    fn reach(self: &Arc<Self>, address: EndpointAddr, first: Duration) {
        let room = Arc::downgrade(self);
        // Boxed, since calling one person leads to calling the next.
        let calls: std::pin::Pin<Box<dyn Future<Output = ()> + Send>> = Box::pin(async move {
            let (id, mut wait, until) = (address.id, first, Instant::now() + GIVE_UP);
            loop {
                tokio::time::sleep(wait).await;
                let Some(room) = room.upgrade().filter(|room| !room.closed()) else { return };
                let address = match room.state().peers.get(&id) {
                    Some(peer) if peer.link.is_none() => peer.address.clone(),
                    _ => return,
                };
                match room.dial(address).await {
                    Ok(()) => return,
                    Err(error) => tracing::debug!(%error, "a voice chat member did not answer"),
                }
                if Instant::now() >= until {
                    let gone = {
                        let mut state = room.state();
                        let unreachable = state.peers.get(&id).is_some_and(|peer| peer.link.is_none());
                        unreachable.then(|| state.peers.remove(&id)).flatten()
                    };
                    if let Some(gone) = gone {
                        room.forget(gone.who);
                        (room.tell)(&room, Event::Changed);
                    }
                    return;
                }
                wait = (wait * 2).clamp(Duration::from_secs(1), Duration::from_secs(8));
            }
        });
        tokio::spawn(calls);
    }

    /// A connection is up. Both ends keep the same one of two.
    fn connected(self: &Arc<Self>, connection: Connection, address: EndpointAddr, face: Face, send: SendStream, recv: RecvStream, dialed_by: EndpointId) {
        let id = address.id;
        let (messages, outbox) = mpsc::channel(32);
        let (packets, chat) = mpsc::channel(PACKETS);
        {
            let mut state = self.state();
            // Checked under the lock: leaving closes every connection it finds there.
            if self.closed() {
                return connection.close(LEFT.into(), b"left");
            }
            state.expect(address.clone());
            let (me, preview) = (state.me.clone(), state.preview.clone());
            let said: Vec<Bytes> = state.said.iter().filter(|(at, _)| at.elapsed() < GIVE_UP).map(|(_, bytes)| bytes.clone()).collect();
            let Some(peer) = state.peers.get_mut(&id) else { return };
            if let Some(old) = &peer.link
                && old.connection.close_reason().is_none()
            {
                let first = if id.as_bytes() < self.endpoint.id().as_bytes() { id } else { self.endpoint.id() };
                if old.dialed_by == first && dialed_by != first {
                    return connection.close(DUPLICATE.into(), b"duplicate");
                }
                old.connection.close(DUPLICATE.into(), b"duplicate");
            }
            peer.address = address;
            peer.face = face.checked();
            // It may have changed while the connection was made.
            let _ = messages.try_send(Message::Face { me });
            if let Some(preview) = preview {
                let _ = messages.try_send(Message::Preview { preview });
            }
            // Whoever got one of these already knows it by its number.
            if std::mem::replace(&mut peer.met, true) {
                for bytes in said {
                    let _ = packets.try_send(bytes);
                }
            }
            peer.link = Some(Link { connection: connection.clone(), messages, packets, dialed_by });
        }
        tokio::spawn(write_messages(send, outbox));
        tokio::spawn(write_packets(connection.clone(), chat));
        tokio::spawn(read_packets(Arc::downgrade(self), id, connection.clone()));
        tokio::spawn(read_messages(Arc::downgrade(self), id, recv));
        tokio::spawn(hear(Arc::downgrade(self), id, connection));
        (self.tell)(self, Event::Changed);
    }

    /// A connection ended. Unless they left, it is made again.
    fn disconnected(self: &Arc<Self>, id: EndpointId, connection: &Connection, why: &ConnectionError) {
        let left = matches!(why, ConnectionError::ApplicationClosed(close) if close.error_code == LEFT.into());
        let address = {
            let mut state = self.state();
            let Some(peer) = state.peers.get_mut(&id) else { return };
            // Another connection may have taken its place.
            if self.closed() || peer.link.as_ref().is_none_or(|link| link.connection.stable_id() != connection.stable_id()) {
                return;
            }
            peer.link = None;
            peer.lost = Instant::now();
            let (who, address) = (peer.who, peer.address.clone());
            if left {
                state.peers.remove(&id);
                drop(state);
                self.forget(who);
            }
            address
        };
        if !left {
            // One of the two calls first, so they rarely call each other at once.
            let mine = self.endpoint.id().as_bytes() < id.as_bytes();
            self.reach(address, if mine { Duration::from_millis(300) } else { Duration::from_secs(4) });
        }
        (self.tell)(self, Event::Changed);
    }

    fn received(self: &Arc<Self>, id: EndpointId, message: Message) {
        let event = {
            let mut state = self.state();
            let (streaming, asked) = (state.me.streaming, state.asked);
            let Some(peer) = state.peers.get_mut(&id) else { return };
            match message {
                Message::Face { me } => {
                    let face = me.checked();
                    if peer.face == face {
                        return;
                    }
                    peer.face = face;
                    Event::Changed
                }
                Message::Here { ticket } => {
                    if let Ok(ticket) = parse_host_ticket(&ticket)
                        && ticket.endpoint_addr().id == id
                    {
                        peer.address = ticket.endpoint_addr().clone();
                    }
                    return;
                }
                Message::AskWatch => {
                    if peer.asked.is_some_and(|at| at.elapsed() < ASK_EVERY) {
                        return;
                    }
                    peer.asked = Some(Instant::now());
                    if !streaming {
                        if let Some(link) = &peer.link {
                            let _ = link.messages.try_send(Message::Watch { link: None });
                        }
                        return;
                    }
                    Event::AskWatch(peer.who)
                }
                // Nobody can push a stream on someone who did not ask for it.
                Message::Watch { link } => {
                    if asked.is_none_or(|(from, at)| from != id || at.elapsed() > ASK_LASTS) {
                        return;
                    }
                    state.asked = None;
                    Event::Watch(link.filter(|link| is_invite(link)))
                }
                Message::Preview { preview } => {
                    let preview = preview.checked();
                    let early = peer.previewed.is_some_and(|at| at.elapsed() < PREVIEW_EVERY);
                    if !preview.is_empty() && (!peer.face.streaming || early) {
                        return;
                    }
                    if !preview.is_empty() {
                        peer.previewed = Some(Instant::now());
                    }
                    Event::Preview(peer.who, preview)
                }
                Message::Unknown => return,
            }
        };
        (self.tell)(self, event);
    }

    fn send_to(&self, who: u8, message: Message) -> bool {
        let state = self.state();
        let link = state.peers.values().find(|peer| peer.who == who).and_then(|peer| peer.link.as_ref());
        link.is_some_and(|link| link.messages.try_send(message).is_ok())
    }

    /// Sends a chat packet to one person or, as a message, to everyone. False when nobody took it.
    pub(crate) fn send_packet(&self, to: u8, bytes: &Bytes) -> bool {
        let mut state = self.state();
        let taken = state
            .peers
            .values()
            .filter(|peer| to == EVERYONE || peer.who == to)
            .filter(|peer| peer.link.as_ref().is_some_and(|link| link.packets.try_send(bytes.clone()).is_ok()))
            .count();
        if to != EVERYONE {
            return taken > 0;
        }
        if matches!(decode(bytes), Some((_, _, Body::Message(SocialMessage::Typing)))) {
            return taken > 0;
        }
        let waiting = state.peers.values().any(|peer| peer.link.is_none() && peer.met);
        if state.said.len() == KEEP_SAID {
            state.said.pop_front();
        }
        state.said.push_back((Instant::now(), bytes.clone()));
        taken > 0 || waiting
    }

    fn send_all(&self, message: &Message) {
        for link in self.state().peers.values().filter_map(|peer| peer.link.as_ref()) {
            let _ = link.messages.try_send(message.clone());
        }
    }

    fn set_me(&self, me: Face) {
        let me = me.mine();
        if let Some(voice) = self.voice.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            voice.set(me.muted, me.deafened);
        }
        let changed = {
            let mut state = self.state();
            let changed = state.me != me;
            state.me = me.clone();
            if !me.streaming {
                state.preview = None;
            }
            changed
        };
        if changed {
            self.send_all(&Message::Face { me });
        }
    }

    /// Shows the others a picture of this device's stream, or takes it back.
    fn show_preview(&self, preview: Option<Preview>) {
        let preview = {
            let mut state = self.state();
            let preview = preview.filter(|_| state.me.streaming).map(Preview::checked);
            if preview.is_none() && state.preview.is_none() {
                return;
            }
            state.preview = preview.clone();
            preview.unwrap_or_default()
        };
        self.send_all(&Message::Preview { preview });
    }

    fn ask_watch(&self, who: u8) -> bool {
        let id = self.state().peers.iter().find(|(_, peer)| peer.who == who).map(|(id, _)| *id);
        let Some(id) = id else { return false };
        self.state().asked = Some((id, Instant::now()));
        self.send_to(who, Message::AskWatch)
    }

    /// Sends one piece of this device's voice to everyone who listens.
    fn speak(&self, bytes: &Bytes) {
        for peer in self.state().peers.values().filter(|peer| !peer.face.deafened) {
            if let Some(link) = &peer.link {
                let _ = link.connection.send_datagram(bytes.clone());
            }
        }
    }

    fn heard(&self, who: u8, bytes: &[u8]) {
        if bytes.len() > MAX_VOICE || bytes.first() != Some(&(ChannelId::Voice as u8)) {
            return;
        }
        #[cfg(test)]
        self.voices.lock().unwrap().push((Instant::now(), Bytes::copy_from_slice(bytes)));
        if let Some(voice) = self.voice.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            voice.receive(&stamp(bytes, who));
        }
    }

    fn forget(&self, who: u8) {
        self.social.gone(who);
        if let Some(voice) = self.voice.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            voice.forget(who);
        }
    }

    async fn leave(&self) {
        {
            let mut state = self.state();
            self.closed.store(true, Ordering::Release);
            for link in state.peers.drain().filter_map(|(_, peer)| peer.link) {
                link.connection.close(LEFT.into(), b"left");
            }
        }
        self.social.clear();
        let voice = self.voice.lock().unwrap_or_else(|e| e.into_inner()).take();
        let _ = tokio::task::spawn_blocking(move || drop(voice)).await;
        let router = self.router.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(router) = router {
            let _ = router.shutdown().await;
        }
    }
}

impl State {
    /// Makes a place for someone. False when they already had one.
    fn expect(&mut self, address: EndpointAddr) -> bool {
        if self.peers.contains_key(&address.id) || self.peers.len() + 1 >= MAX_PEOPLE {
            return false;
        }
        // A new number for everyone, so nobody continues where someone else stopped.
        while self.peers.values().any(|peer| peer.who == self.next) {
            self.next = self.next.wrapping_add(1) % 250;
        }
        let who = self.next;
        self.next = (self.next + 1) % 250;
        self.peers.insert(address.id, Peer { who, address, face: Face::default(), link: None, lost: Instant::now(), asked: None, previewed: None, met: false });
        true
    }
}

async fn write_messages(mut send: SendStream, mut outbox: mpsc::Receiver<Message>) {
    while let Some(message) = outbox.recv().await {
        if setup::write(&mut send, &message).await.is_err() {
            return;
        }
    }
}

async fn read_messages(room: Weak<Room>, id: EndpointId, mut recv: RecvStream) {
    while let Ok(message) = setup::read_within(&mut recv, Duration::MAX).await {
        let Some(room) = room.upgrade() else { return };
        room.received(id, message);
    }
}

/// Opened with the first packet, so a version without chat never sees a stream it does not know.
async fn write_packets(connection: Connection, mut outbox: mpsc::Receiver<Bytes>) {
    let Some(mut next) = outbox.recv().await else { return };
    let Ok(mut send) = connection.open_uni().await else { return };
    loop {
        if send.write_all(&(next.len() as u32).to_be_bytes()).await.is_err() || send.write_all(&next).await.is_err() {
            return;
        }
        match outbox.recv().await {
            Some(bytes) => next = bytes,
            None => return,
        }
    }
}

async fn read_packets(room: Weak<Room>, id: EndpointId, connection: Connection) {
    let Ok(mut recv) = connection.accept_uni().await else { return };
    let mut header = [0; 4];
    while recv.read_exact(&mut header).await.is_ok() {
        let len = u32::from_be_bytes(header) as usize;
        let mut bytes = vec![0; len.min(MAX_PACKET)];
        if len > MAX_PACKET || recv.read_exact(&mut bytes).await.is_err() {
            return;
        }
        let Some(room) = room.upgrade() else { return };
        let Some(who) = room.state().peers.get(&id).map(|peer| peer.who) else { return };
        // Nobody can write in someone else's name.
        (room.tell)(&room, Event::Packet(stamp(&bytes, who)));
    }
}

async fn hear(room: Weak<Room>, id: EndpointId, connection: Connection) {
    let Some(who) = room.upgrade().and_then(|room| room.state().peers.get(&id).map(|peer| peer.who)) else { return };
    loop {
        match connection.read_datagram().await {
            Ok(bytes) => match room.upgrade() {
                Some(room) => room.heard(who, &bytes),
                None => return,
            },
            Err(why) => {
                if let Some(room) = room.upgrade() {
                    room.disconnected(id, &connection, &why);
                }
                return;
            }
        }
    }
}

/// Tells the encoder how many packets get lost on the way to whoever has it worst.
async fn watch_loss(room: Weak<Room>) {
    /// Fewer packets say nothing yet.
    const ENOUGH: u64 = 50;
    let mut before: HashMap<EndpointId, (u64, u64, u8)> = HashMap::new();
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let Some(room) = room.upgrade().filter(|room| !room.closed()) else { return crate::voice::set_loss(None) };
        let links: Vec<_> = room.state().peers.iter().filter_map(|(id, peer)| Some((*id, peer.link.as_ref()?.connection.clone()))).collect();
        before.retain(|id, _| links.iter().any(|(here, _)| here == id));
        for (id, connection) in links {
            let paths = connection.paths();
            let path = paths.iter().find(|path| path.is_selected());
            let (sent, lost) = path.as_ref().map_or((0, 0), |path| {
                let stats = path.stats();
                // Probes for bigger packets are meant to get lost.
                (stats.sent_packets - stats.sent_plpmtud_probes, stats.lost_packets.saturating_sub(stats.lost_plpmtud_probes))
            });
            let (was_sent, was_lost, percent) = before.entry(id).or_default();
            // Another path or another connection counts from the start again.
            if sent < *was_sent || lost < *was_lost {
                (*was_sent, *was_lost) = (sent, lost);
            } else if sent - *was_sent >= ENOUGH {
                *percent = ((lost - *was_lost) * 100 / (sent - *was_sent)).min(100) as u8;
                (*was_sent, *was_lost) = (sent, lost);
            }
            if let Some(path) = path {
                crate::qos::observe(&format!("voice {id}"), (!path.is_relay()).then(|| (path.rtt().as_secs_f64() * 1_000.0, f64::from(*percent))));
            }
        }
        crate::voice::set_loss(before.values().map(|(.., percent)| *percent).max());
    }
}

// ---------------------------------------------------------------- commands ---

/// The room this device is in.
#[derive(Default)]
pub struct Current(tokio::sync::Mutex<Option<Arc<Room>>>);

impl Current {
    pub async fn joined(&self) -> bool {
        self.0.lock().await.is_some()
    }

    /// Says goodbye, so the others don't wait for this device to come back.
    pub fn leave_on_exit(&self) {
        if let Ok(mut current) = self.0.try_lock()
            && let Some(room) = current.take()
        {
            let _ = tauri::async_runtime::block_on(timeout(Duration::from_millis(700), room.leave()));
        }
    }
}

const ROOM: &str = "vmax://voice-room";
const NO_ROOM: &str = "You are not in a voice chat.";

fn on_event(app: &AppHandle, room: &Arc<Room>, event: Event) {
    match event {
        Event::Changed => {
            let _ = app.emit(ROOM, room.view());
        }
        Event::Watch(link) => {
            let _ = app.emit("vmax://voice-room-watch", link);
        }
        Event::Packet(bytes) => {
            if let Some(answer) = room.social.receive(app, &bytes)
                && let Some(to) = bytes.get(1)
            {
                room.send_packet(*to, &answer);
            }
        }
        Event::Preview(who, preview) => {
            let _ = app.emit("vmax://voice-room-preview", (who, preview));
        }
        Event::AskWatch(who) => {
            let (app, room) = (app.clone(), Arc::clone(room));
            tauri::async_runtime::spawn(async move {
                // Watching only. The host's side enforces it, whatever the guest's app says.
                let watch = Limits { keyboard: false, mouse: false, controller: false };
                let link = crate::commands::one_time_invite(app.state(), 5, watch).await.ok();
                room.send_to(who, Message::Watch { link });
            });
        }
    }
}

#[derive(Serialize)]
pub struct Joined {
    room: View,
    /// Why the others can't hear this device, if they can't.
    problem: Option<String>,
}

/// Opens a voice room, or joins the one behind `link`.
#[tauri::command]
pub async fn voice_room_join(app: AppHandle, state: Managed<'_, crate::commands::AppState>, link: Option<String>, me: Face) -> Result<Joined, String> {
    let mut current = state.room.0.lock().await;
    if state.voice.lock().map_err(|e| e.to_string())?.is_some() {
        return Err("Leave the stream's voice chat first.".into());
    }
    let target = link.as_deref().map(parse_link).transpose().map_err(|e| e.to_string())?;
    if let Some(old) = current.take() {
        if target.as_ref().is_some_and(|(_, key)| same_key(key, &old.key)) {
            let view = old.view();
            *current = Some(old);
            return Ok(Joined { room: view, problem: None });
        }
        old.leave().await;
        let _ = app.emit(ROOM, None::<View>);
    }
    let endpoint = bind().await.map_err(|e| format!("{e:#}"))?;
    let key = target.as_ref().map_or_else(|| rand::rng().sample_iter(Alphanumeric).take(KEY_LEN).map(char::from).collect(), |(_, key)| key.clone());
    let teller = app.clone();
    let (muted, deafened) = (me.muted, me.deafened);
    let room = Room::open(endpoint.clone(), key, me, move |room, event| on_event(&teller, room, event));
    if let Some((address, _)) = target {
        if let Err(error) = room.dial(address).await {
            tracing::info!(%error, "could not join the voice chat");
            room.leave().await;
            let text = error.to_string();
            return Err(if text.starts_with("This voice chat") { text } else { "Could not reach this voice chat. Whoever shared the link may have left it.".into() });
        }
    } else {
        // The link needs the relay's address to work from another network.
        let _ = timeout(SETUP, endpoint.online()).await;
    }
    tauri::async_runtime::spawn(watch_loss(Arc::downgrade(&room)));
    let later = Arc::downgrade(&room);
    tauri::async_runtime::spawn(async move {
        endpoint.online().await;
        if let Some(room) = later.upgrade().filter(|room| !room.closed()) {
            room.send_all(&Message::Here { ticket: host_ticket(&endpoint) });
            (room.tell)(&room, Event::Changed);
        }
    });
    #[cfg(target_os = "android")]
    crate::phone::ready_to_talk(&app).await;
    let (talker, speaker) = (Arc::downgrade(&room), app.clone());
    let (voice, problem) = tauri::async_runtime::spawn_blocking(move || {
        Voice::start(
            move |who| {
                let _ = speaker.emit("vmax://voice-room-speaking", who);
            },
            move |bytes| {
                if let Some(room) = talker.upgrade() {
                    room.speak(&bytes);
                }
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?;
    voice.set(muted, deafened);
    *room.voice.lock().unwrap_or_else(|e| e.into_inner()) = Some(voice);
    let view = room.view();
    *current = Some(room);
    Ok(Joined { room: view, problem })
}

#[tauri::command]
pub async fn voice_room_leave(app: AppHandle, state: Managed<'_, crate::commands::AppState>) -> Result<(), String> {
    if let Some(room) = state.room.0.lock().await.take() {
        room.leave().await;
    }
    let _ = app.emit(ROOM, None::<View>);
    Ok(())
}

pub(crate) async fn room(state: &crate::commands::AppState) -> Result<Arc<Room>, String> {
    state.room.0.lock().await.clone().ok_or_else(|| NO_ROOM.into())
}

/// The room this device is in, for a page that was reloaded.
#[tauri::command]
pub async fn voice_room(state: Managed<'_, crate::commands::AppState>) -> Result<Option<View>, String> {
    Ok(state.room.0.lock().await.as_ref().map(|room| room.view()))
}

/// How the others see this device, and whether it is muted.
#[tauri::command]
pub async fn voice_room_me(state: Managed<'_, crate::commands::AppState>, me: Face) -> Result<(), String> {
    room(&state).await?.set_me(me);
    Ok(())
}

#[tauri::command]
pub async fn voice_room_volume(state: Managed<'_, crate::commands::AppState>, who: u8, percent: u16) -> Result<(), String> {
    if let Some(voice) = room(&state).await?.voice.lock().map_err(|e| e.to_string())?.as_ref() {
        voice.set_volume(who, percent);
    }
    Ok(())
}

/// Shows the others a picture of this device's stream, or nothing any more.
#[tauri::command]
pub async fn voice_room_preview(state: Managed<'_, crate::commands::AppState>, preview: Option<Preview>) -> Result<(), String> {
    room(&state).await?.show_preview(preview);
    Ok(())
}

/// Asks someone in the room for a link to their stream. It arrives as an event.
#[tauri::command]
pub async fn voice_room_watch(state: Managed<'_, crate::commands::AppState>, who: u8) -> Result<(), String> {
    if room(&state).await?.ask_watch(who) { Ok(()) } else { Err("They are not connected right now.".into()) }
}

#[derive(Default, Serialize)]
pub struct VoiceStats {
    /// This device's own voice as sent.
    kbps: f32,
    /// The stream's sound is lowered right now.
    ducking: bool,
    people: Vec<PersonStats>,
}

#[derive(Serialize)]
struct PersonStats {
    id: u8,
    /// Missing in a stream's own voice chat, which goes through its host.
    rtt_ms: Option<f64>,
    relayed: bool,
    #[serde(flatten)]
    heard: Heard,
}

/// Voice numbers since the last call, from the room or else the stream's own voice chat.
#[tauri::command]
pub async fn voice_stats(state: Managed<'_, crate::commands::AppState>) -> Result<VoiceStats, String> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let since = LAST.lock().map_err(|e| e.to_string())?.replace(Instant::now()).map_or(1.0, |at| at.elapsed().as_secs_f32().max(0.1));
    let kbps = crate::voice::take_sent_bytes() as f32 * 8.0 / 1_000.0 / since;
    let current = state.room.0.lock().await.clone();
    let people = if let Some(room) = current {
        let heard = room.voice.lock().map_err(|e| e.to_string())?.as_ref().map(Voice::heard).unwrap_or_default();
        let state = room.state();
        state
            .peers
            .values()
            .filter_map(|peer| {
                let paths = peer.link.as_ref()?.connection.paths();
                let path = paths.iter().find(|path| path.is_selected());
                Some(PersonStats {
                    id: peer.who,
                    rtt_ms: path.as_ref().map(|path| path.rtt().as_secs_f64() * 1_000.0),
                    relayed: path.is_some_and(|path| path.is_relay()),
                    heard: heard.get(&peer.who).copied().unwrap_or_default(),
                })
            })
            .collect()
    } else {
        let heard = state.voice.lock().map_err(|e| e.to_string())?.as_ref().map(Voice::heard).unwrap_or_default();
        heard.into_iter().map(|(id, heard)| PersonStats { id, rtt_ms: None, relayed: false, heard }).collect()
    };
    Ok(VoiceStats { kbps, ducking: crate::voice_dsp::ducking(), people })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::endpoint::presets::Minimal;

    type Events = Arc<Mutex<Vec<Event>>>;

    async fn open(key: &str, name: &str) -> (Arc<Room>, Events) {
        open_at(key, name, "127.0.0.1:0").await
    }

    async fn open_at(key: &str, name: &str, address: &str) -> (Arc<Room>, Events) {
        // Loopback: Windows refuses iroh's replies to this computer's own network address.
        let endpoint = Endpoint::builder(Minimal).relay_mode(iroh::RelayMode::Disabled).transport_config(transport().unwrap()).clear_ip_transports().bind_addr(address).unwrap().bind().await.unwrap();
        let events = Events::default();
        let kept = Arc::clone(&events);
        let me = Face { name: Some(name.into()), ..Face::default() };
        (Room::open(endpoint, key.into(), me, move |_, event| kept.lock().unwrap().push(event)), events)
    }

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        for _ in 0..300 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what}");
    }

    fn names(room: &Room) -> Vec<String> {
        let mut names: Vec<String> = room.view().people.into_iter().filter(|person| person.connected).filter_map(|person| person.face.name).collect();
        names.sort();
        names
    }

    fn id_of(room: &Room, name: &str) -> u8 {
        room.view().people.into_iter().find(|person| person.face.name.as_deref() == Some(name)).unwrap().id
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn everyone_reaches_everyone_and_comes_back_after_a_break() {
        let key = "k".repeat(KEY_LEN);
        let ((ann, _), (bob, _), (cy, _)) = (open(&key, "Ann").await, open(&key, "Bob").await, open(&key, "Cy").await);
        bob.dial(ann.endpoint.addr()).await.unwrap();
        // Through Bob, who tells Cy about Ann.
        cy.dial(bob.endpoint.addr()).await.unwrap();
        until("the three did not find each other", || names(&ann) == ["Bob", "Cy"] && names(&bob) == ["Ann", "Cy"] && names(&cy) == ["Ann", "Bob"]).await;

        cy.speak(&Bytes::from_static(&[ChannelId::Voice as u8, 0, 0, 0, 1]));
        until("Cy was not heard by both", || [&ann, &bob].iter().all(|room| room.voices.lock().unwrap().len() == 1)).await;
        // Someone who listens to nobody gets no sound.
        let me = bob.view().me;
        bob.set_me(Face { deafened: true, ..me });
        until("Bob's state did not arrive", || cy.view().people.iter().any(|person| person.face.deafened)).await;
        cy.speak(&Bytes::from_static(&[ChannelId::Voice as u8, 0, 0, 0, 2]));
        until("Ann did not hear Cy again", || ann.voices.lock().unwrap().len() == 2).await;
        assert_eq!(bob.voices.lock().unwrap().len(), 1);

        // A connection that breaks is made again, and only one of the two calls counts.
        let broken = ann.state().peers[&cy.endpoint.id()].link.as_ref().unwrap().connection.clone();
        broken.close(9u32.into(), b"network change");
        until("Cy still looks connected", || names(&ann) == ["Bob"]).await;
        until("Ann and Cy did not come back", || names(&ann) == ["Bob", "Cy"] && names(&cy) == ["Ann", "Bob"]).await;

        // Whoever leaves is gone at once.
        bob.leave().await;
        until("Bob is still there", || ann.view().people.len() == 1 && cy.view().people.len() == 1).await;
        ann.leave().await;
        cy.leave().await;
    }

    /// Passes packets on 100 ms late and loses every tenth, as a link does that a stream fills.
    /// It joins IPv4 to IPv6, so the two ends can't find a way around it.
    async fn bad_link(to: std::net::SocketAddr, late: Duration, loss: u32) -> std::net::SocketAddr {
        let near = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let far = Arc::new(tokio::net::UdpSocket::bind("[::1]:0").await.unwrap());
        let address = near.local_addr().unwrap();
        let caller = Arc::new(Mutex::new(to));
        for (from, onto, out) in [(Arc::clone(&near), Arc::clone(&far), true), (far, near, false)] {
            let caller = Arc::clone(&caller);
            tokio::spawn(async move {
                let (mut bytes, mut seen) = ([0; 2_048], 0u32);
                loop {
                    let Ok((len, who)) = from.recv_from(&mut bytes).await else { continue };
                    if out {
                        *caller.lock().unwrap() = who;
                    }
                    seen += 1;
                    // The first ones set the connection up.
                    if seen > 30 && rand::random_ratio(loss, 100) {
                        continue;
                    }
                    let target = if out { to } else { *caller.lock().unwrap() };
                    let (onto, packet) = (Arc::clone(&onto), bytes[..len].to_vec());
                    tokio::spawn(async move {
                        tokio::time::sleep(late).await;
                        let _ = onto.send_to(&packet, target).await;
                    });
                }
            });
        }
        address
    }

    /// Ten seconds of voice over a bad link: percent heard, and the delay 19 of 20 packets stay under.
    async fn talk_over(late: Duration, loss: u32) -> (usize, Duration) {
        let key = "k".repeat(KEY_LEN);
        let ((ann, _), (bob, _)) = (open_at(&key, "Ann", "[::1]:0").await, open(&key, "Bob").await);
        let bad = bad_link(ann.endpoint.bound_sockets()[0], late, loss).await;
        bob.dial(EndpointAddr::new(ann.endpoint.id()).with_ip_addr(bad)).await.unwrap();
        until("not connected", || names(&ann) == ["Bob"] && names(&bob) == ["Ann"]).await;
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        let mut said = vec![];
        for number in 0..500u16 {
            tick.tick().await;
            said.push(Instant::now());
            bob.speak(&Bytes::from([&[ChannelId::Voice as u8, 0, 0, 0][..], &number.to_be_bytes(), &[1; 258]].concat()));
        }
        tokio::time::sleep(late + Duration::from_millis(700)).await;
        let mut delays: Vec<Duration> = ann.voices.lock().unwrap().iter().map(|(at, bytes)| *at - said[usize::from(u16::from_be_bytes([bytes[4], bytes[5]]))]).collect();
        delays.sort();
        (delays.len() * 100 / said.len(), delays[delays.len() * 95 / 100])
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_link_that_loses_packets_does_not_hold_voices_back() {
        // Over IPv4 alone the two ends would find a way around the bad link.
        if crate::stun::no_ipv6("[::1]:0", "skipping a_link_that_loses_packets_does_not_hold_voices_back") {
            return;
        }
        let links = [(100, 10), (100, 25), (300, 10)];
        let runs = links.map(|(late, loss)| (late, loss, tokio::spawn(talk_over(Duration::from_millis(late), loss))));
        for (late, loss, run) in runs {
            let (heard, delay) = run.await.unwrap();
            println!("{late} ms one way, {loss}% lost: {heard}% heard, 95% within {delay:?}");
            assert!(heard as u32 >= 100 - loss - 8, "{late} ms, {loss}% lost: only {heard}% heard");
            assert!(delay <= Duration::from_millis(late + 100), "{late} ms, {loss}% lost: heard {delay:?} late");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrong_key_and_a_full_room_are_turned_away() {
        let key = "k".repeat(KEY_LEN);
        let (ann, _) = open(&key, "Ann").await;
        let (eve, _) = open(&"x".repeat(KEY_LEN), "Eve").await;
        let error = eve.dial(ann.endpoint.addr()).await.unwrap_err().to_string();
        assert_eq!(error, "This voice chat has ended.");
        assert!(ann.view().people.is_empty());
        for seed in 1..MAX_PEOPLE as u8 {
            assert!(ann.state().expect(iroh::SecretKey::from_bytes(&[seed; 32]).public().into()));
        }
        let (bob, _) = open(&key, "Bob").await;
        let error = bob.dial(ann.endpoint.addr()).await.unwrap_err().to_string();
        assert_eq!(error, "This voice chat is full (8/8).");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_stream_that_was_asked_for_arrives() {
        let key = "k".repeat(KEY_LEN);
        let ((ann, asked), (bob, got)) = (open(&key, "Ann").await, open(&key, "Bob").await);
        bob.dial(ann.endpoint.addr()).await.unwrap();
        until("not connected", || names(&ann) == ["Bob"] && names(&bob) == ["Ann"]).await;
        let link = "vmax://join/auto?ticket=t&key=k".to_string();
        let watched = |events: &Events| events.lock().unwrap().iter().filter_map(|event| if let Event::Watch(link) = event { Some(link.clone()) } else { None }).collect::<Vec<_>>();

        ann.send_to(id_of(&ann, "Bob"), Message::Watch { link: Some(link.clone()) });
        let me = ann.view().me;
        ann.set_me(Face { streaming: true, ..me });
        until("Bob does not see the stream", || bob.view().people.iter().any(|person| person.face.streaming)).await;
        assert!(watched(&got).is_empty(), "a link nobody asked for got through");

        assert!(bob.ask_watch(id_of(&bob, "Ann")));
        until("Ann was not asked", || asked.lock().unwrap().iter().any(|event| matches!(event, Event::AskWatch(_)))).await;
        ann.send_to(id_of(&ann, "Bob"), Message::Watch { link: Some(link.clone()) });
        until("the link did not arrive", || watched(&got) == [Some(link.clone())]).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn chat_names_its_sender_and_reaches_someone_who_comes_back() {
        use crate::social::message;
        let key = "k".repeat(KEY_LEN);
        let ((ann, _), (bob, got)) = (open(&key, "Ann").await, open(&key, "Bob").await);
        assert!(!ann.send_packet(EVERYONE, &message(EVERYONE, &SocialMessage::Typing)), "nobody is there");
        bob.dial(ann.endpoint.addr()).await.unwrap();
        until("not connected", || names(&ann) == ["Bob"] && names(&bob) == ["Ann"]).await;
        assert!(ann.view().people[0].face.chat);
        let say = |text: &str| message(EVERYONE, &SocialMessage::Chat { text: text.into(), id: 1, reply: None });
        let heard = |events: &Events| {
            let events = events.lock().unwrap();
            let packets = events.iter().filter_map(|event| if let Event::Packet(bytes) = event { decode(bytes) } else { None });
            packets.filter_map(|(from, _, body)| if let Body::Message(SocialMessage::Chat { text, .. }) = body { Some((from, text)) } else { None }).collect::<Vec<_>>()
        };
        let from = id_of(&bob, "Ann");
        // Under a false name.
        assert!(ann.send_packet(EVERYONE, &stamp(&say("hi"), 77)));
        until("no message", || heard(&got) == [(from, "hi".into())]).await;

        let broken = ann.state().peers[&bob.endpoint.id()].link.as_ref().unwrap().connection.clone();
        broken.close(9u32.into(), b"network change");
        until("Bob still looks connected", || names(&ann).is_empty()).await;
        assert!(ann.send_packet(EVERYONE, &say("still there?")));
        until("the message was lost", || heard(&got).last() == Some(&(from, "still there?".into()))).await;
        ann.leave().await;
        bob.leave().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_preview_is_shown_only_while_its_stream_runs() {
        let key = "k".repeat(KEY_LEN);
        let ((ann, _), (bob, got)) = (open(&key, "Ann").await, open(&key, "Bob").await);
        bob.dial(ann.endpoint.addr()).await.unwrap();
        until("not connected", || names(&ann) == ["Bob"] && names(&bob) == ["Ann"]).await;
        let seen = |events: &Events| events.lock().unwrap().iter().filter_map(|event| if let Event::Preview(_, preview) = event { Some(preview.clone()) } else { None }).collect::<Vec<_>>();
        // As large as one may be, to prove that it fits a message.
        let preview = Preview::sample();

        ann.show_preview(Some(preview.clone()));
        ann.send_all(&Message::Preview { preview: preview.clone() });
        let me = ann.view().me;
        ann.set_me(Face { streaming: true, ..me.clone() });
        until("Bob does not see the stream", || bob.view().people.iter().any(|person| person.face.streaming)).await;
        assert!(seen(&got).is_empty(), "a picture came without a stream");

        ann.show_preview(Some(preview.clone()));
        until("no preview", || seen(&got) == [preview.clone()]).await;
        // Whoever comes later sees it too.
        let (cy, late) = open(&key, "Cy").await;
        cy.dial(ann.endpoint.addr()).await.unwrap();
        until("Cy has no preview", || seen(&late) == [preview.clone()]).await;
        ann.show_preview(None);
        until("the preview is still there", || seen(&got).last().is_some_and(Preview::is_empty)).await;
        ann.set_me(me);
        assert!(ann.state().preview.is_none());
    }

    #[test]
    fn a_room_link_needs_an_address_and_a_key() {
        use iroh_tickets::{Ticket, endpoint::EndpointTicket};
        let id = iroh::SecretKey::from_bytes(&[7; 32]).public();
        let ticket = EndpointTicket::new(EndpointAddr::new(id)).encode_string();
        let key = "k".repeat(KEY_LEN);
        let (address, found) = parse_link(&format!("vmax://join/voice?ticket={ticket}&key={key}")).unwrap();
        assert_eq!((address.id, found), (id, key.clone()));
        assert!(parse_link(&format!("vmax://join/auto?ticket={ticket}&key={key}")).is_err());
        assert!(parse_link(&format!("vmax://join/voice?ticket={ticket}&key=short")).is_err());
        assert!(parse_link("vmax://join/voice?ticket=bad&key=kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk").is_err());
    }
}
