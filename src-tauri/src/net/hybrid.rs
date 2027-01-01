//! Persistent, authenticated room with separate transport and queues per viewer.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) mod benchmark;
pub(crate) mod motion;
pub(crate) mod raw;
mod rtc;
pub(crate) mod setup;
pub(crate) mod sound;
mod web;
use rtc::RtcLink;

use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use iroh::{
    EndpointId,
    endpoint::Connection,
    protocol::{AcceptError, ProtocolHandler, Router},
};
use rand::{Rng, distr::Alphanumeric};
use serde::{Deserialize, Serialize};
use std::{
    future::Future,
    net::SocketAddr,
    sync::{
        Arc, Mutex as SyncMutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore, broadcast, mpsc, oneshot, watch};

use super::host::{HOST_FULL_CODE, HOST_FULL_REASON, Limits, MAX_PLAYERS, PlayerPresence};
use crate::{
    bitrate::{BitrateDecision, CongestionState, DrainGate, LinkReport, LossProbe, QueueEstimate, SentHistory, StreamRate, START_BITRATE_BPS, FULL_LINK_FOR, codec_floor, steady_loss, without_loss},
    net::regional,
    network::{
        ConnectionPath, ConnectionPhase, NetworkConfig, NetworkError, NetworkEvent,
        NetworkTelemetry, OutboundVideoFrame, VideoBacklog, queue_received_video, set_phase,
    },
    protocol::{AudioPacket, ChannelId, ControlMessage, InputEvent, InputPacket, ReassembledFrame, VideoCodec},
    social::{self, Person, SocialMessage},
};

const ALPN: &[u8] = b"vmax/hybrid/1";
const BANDWIDTH_CODE: u32 = 429;
/// The host ended a viewer's session because something failed; the reason text says what.
const CLOSED_CODE: u32 = 400;

fn all_full(slots: &[Option<Player>; MAX_PLAYERS]) -> bool {
    let mut watching = slots.iter().flatten().filter(|player| player.active).peekable();
    watching.peek().is_some() && watching.all(|player| player.full)
}

/// When one guest last got to ask for a keyframe, and how long until it may ask again.
#[derive(Default)]
struct KeyframeAsks {
    last: Option<Instant>,
    wait: Duration,
}

impl KeyframeAsks {
    /// Every keyframe goes to all guests. With `shared` one guest on a weak link must not
    /// keep the others at five keyframes a second, so its wait doubles while it keeps asking.
    fn allowed(&mut self, now: Instant, shared: bool) -> bool {
        let since = self.last.map(|last| now.saturating_duration_since(last));
        let wait = if shared { self.wait.max(PLI_INTERVAL) } else { PLI_INTERVAL };
        if since.is_some_and(|since| since < wait) {
            return false;
        }
        let calm = since.is_none_or(|since| since >= 3 * MAX_PLI_INTERVAL);
        self.wait = if calm { PLI_INTERVAL } else { (wait * 2).min(MAX_PLI_INTERVAL) };
        self.last = Some(now);
        true
    }
}

/// `None` for a message this version does not know, or cannot read: a newer version may send
/// more kinds, and one of them must not end the session.
fn read_control(bytes: &[u8]) -> Option<ControlMessage> {
    ControlMessage::decode_datagram(bytes)
        .inspect_err(|error| tracing::debug!(%error, "ignoring an unreadable control message"))
        .ok()
}

/// A short, single-line reason that fits in a QUIC close frame.
fn close_text(error: &anyhow::Error) -> String {
    let text = format!("{error:#}").replace(['\n', '\r'], " ");
    let mut end = text.len().min(160);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}
const INVITE_PATH: &str = "/auto";
/// Viewers report five times a second; this long without one is a gap in the link.
const SILENT: Duration = Duration::from_millis(600);
const LONG_SILENCE: Duration = Duration::from_secs(3);
/// Time between the keyframes a silent viewer gets.
const UNASKED_KEYFRAME: Duration = Duration::from_millis(500);
const PLI_INTERVAL: Duration = Duration::from_millis(200);
/// A guest that asks again and again waits longer each time, up to this.
const MAX_PLI_INTERVAL: Duration = Duration::from_secs(1);
const GONE: &str = "This guest already left";
const IDLE_TIMEOUT: Duration = Duration::from_secs(10);
const BUFFER: usize = 32;
/// Browser connections at once: seated guests, people waiting and requests for the page.
const MAX_BROWSER_CONNECTIONS: usize = 24;
/// Room for two whole file parts and the talk around them.
const SOCIAL_BUFFER: usize = 128;
const REMOVED: &str = "The host removed you from the stream.";
// A lasting base-RTT rise (cell handover, route change) must not read as congestion forever.
// The link's parity and resends hide this much loss, and a lower bitrate does not cure radio loss.
const REPAIRED_LOSS_PCT: f64 = 8.0;
const RTT_WINDOW: Duration = Duration::from_secs(10);
// Per window, so a queue that never drains is not taken for the new base RTT at once.
const MAX_BASE_RTT_RISE: Duration = Duration::from_millis(100);
// In all, over the lowest base this viewer ever had. A new route adds tens of milliseconds;
// a relay that carries less than the floor rate holds seconds of queue that never drains,
// and 100 ms per window let that become the base in five minutes.
const MAX_BASE_RTT_TOTAL_RISE: Duration = Duration::from_millis(300);

type Events = mpsc::UnboundedSender<NetworkEvent>;
type Telemetry = Arc<Mutex<NetworkTelemetry>>;

#[derive(Clone, Copy, Debug)]
struct Path {
    kind: ConnectionPath,
    address: Option<SocketAddr>,
    rtt: Duration,
    loss: f64,
    estimate: Option<u32>,
}

enum Incoming {
    Video(Box<ReassembledFrame>),
    Packet(Bytes),
    Keyframe,
    VideoReady,
}

/// Both transports consume the same access unit and return the same decoded
/// wire messages. A transport owns its packetization, pacing and feedback.
/// When a key or button packet is sent again. Without copies, one lost packet holds the
/// key until the transport's resend timer fires: at least 1 s in SCTP.
const INPUT_COPIES: [Duration; 2] = [Duration::from_millis(8), Duration::from_millis(24)];

trait StreamTransport: Send {
    fn path(&self) -> Path;
    /// Carries every codec, not only the two that WebRTC knows here.
    fn any_codec(&self) -> bool {
        false
    }
    fn keyframe_in_flight(&self) -> bool {
        false
    }
    fn update_remote_loss(&mut self, _loss: f64) {}
    /// The part of it (in percent) that sending less does not lower.
    fn update_radio_loss(&mut self, _loss: f64) {}
    fn can_accept_video(&self) -> bool {
        true
    }
    fn video(
        &mut self,
        frame: OutboundVideoFrame,
        rate: u32,
    ) -> impl Future<Output = Result<bool>> + Send;
    fn send(&mut self, packet: Bytes) -> impl Future<Output = Result<()>> + Send;
    /// Sends on the lane that keeps order and loses nothing, whatever the packet is.
    fn send_in_order(&mut self, packet: Bytes) -> impl Future<Output = Result<()>> + Send;
    fn next(&mut self) -> impl Future<Output = Result<Incoming>> + Send;
    fn take_video_packets(&mut self) -> u64;
    fn take_video_bytes(&mut self) -> u64;
    fn take_sent_packets(&mut self) -> u64;
    fn take_receive_drops(&mut self) -> (u64, u64) {
        (0, 0)
    }
    /// Drops video that is queued here and not sent yet, so a pause empties the link at once.
    fn pause_video(&mut self) {}
}

#[derive(Clone)]
pub(crate) struct HostControl(Arc<HostState>);

struct HostState {
    permits: Arc<Semaphore>,
    slots: SyncMutex<[Option<Player>; MAX_PLAYERS]>,
    target: AtomicU32,
    upload: AtomicU32,
    fixed: AtomicBool,
    current_rate: AtomicU32,
    last_idr: SyncMutex<Option<Instant>>,
    strict: AtomicBool,
    codec: AtomicU32,
    /// Video bits handed to all viewers since the last bitrate decision.
    sent_bits: AtomicU64,
    /// The loss probe found that the loss does not come from the stream's own rate.
    /// shortcut: one verdict for all viewers, on the worst link; keep one each if mixed rooms suffer.
    radio_loss: AtomicBool,
    backlog: VideoBacklog,
    /// A viewer that joined with the bare room code waits here for the host's answer.
    pending_join: SyncMutex<Option<oneshot::Sender<bool>>>,
    /// A guest was removed, so the link they still have no longer lets anyone in unasked.
    ask_everyone: AtomicBool,
    /// The host in the people list.
    me: SyncMutex<Person>,
    passes: SyncMutex<Vec<Pass>>,
    /// Connections from web browsers, and their way to the running host.
    browsers: mpsc::Sender<tokio::net::TcpStream>,
    browsers_rx: SyncMutex<Option<mpsc::Receiver<tokio::net::TcpStream>>>,
}

/// A link made for one person. Whoever uses it first keeps it until hosting ends, so a dropped
/// connection can come back.
struct Pass {
    key: String,
    until: Instant,
    limits: Limits,
    holder: Option<String>,
}

fn random_key() -> String {
    rand::rng().sample_iter(Alphanumeric).take(32).map(char::from).collect()
}

/// Six digits both ends work out from their encrypted connection, so nobody has to send them.
/// shortcut: someone who runs the code lookup and has a lot of computing power could forge a match, until the host commits to a secret first.
fn pairing_pin(connection: &Connection) -> Option<String> {
    let mut secret = [0u8; 4];
    connection.export_keying_material(&mut secret, b"vmax pairing pin/1", b"").ok()?;
    Some(format!("{:06}", u32::from_be_bytes(secret) % 1_000_000))
}

struct Player {
    id: EndpointId,
    active: bool,
    limits: Option<Limits>,
    control: mpsc::Sender<ControlMessage>,
    /// Chat, file and voice packets on their way to this guest.
    social: mpsc::Sender<Bytes>,
    /// Can chat; older versions can't.
    can_chat: bool,
    voice: bool,
    muted: bool,
    /// Tells this guest's session that the host removed it.
    removed: Arc<tokio::sync::Notify>,
    rumble: watch::Sender<crate::haptics::Rumble>,
    path: Option<Path>,
    limit: Option<u32>,
    codecs: Vec<VideoCodec>,
    remote_loss: f64,
    /// `remote_loss` averaged over seconds, while it is the radio's and not a full link's; else 0.
    radio_loss: f64,
    average_loss: f64,
    min_rtt: Option<Duration>,
    rtt_window: Option<RttWindow>,
    last_relative_motion: motion::Received,
    display: Option<crate::handshake::ClientDisplay>,
    /// The viewer's computer name, for the host's guest list.
    name: Option<String>,
    /// The viewer understands the host's screen list (7.1 and later).
    display_switch: bool,
    /// The best sound this viewer can play, see `sound`.
    sound: u8,
    /// Round trips measured from the host's own probe stamps.
    probes: Probes,
    /// Video wire bits per second the viewer received (viewers from 7.0 report it).
    received_bps: Option<u32>,
    /// When that report arrived.
    received_at: Option<Instant>,
    /// This viewer's link at the last tick, for the room's rate decision.
    report: Option<LinkReport>,
    /// Takes no picture now: its send queue is full, or video is paused while the link empties.
    full: bool,
    /// Video waiting on the way to this viewer, worked out from its reports.
    queue: Option<Duration>,
    estimate: QueueEstimate,
    drain: DrainGate,
    /// What went out each tick, to set beside the reports that come back a round trip later.
    sent: SentHistory,
}

impl Player {
    fn new(
        id: EndpointId,
        control: mpsc::Sender<ControlMessage>,
        social: mpsc::Sender<Bytes>,
        rumble: watch::Sender<crate::haptics::Rumble>,
        codecs: Vec<VideoCodec>,
    ) -> Self {
        Self {
            id,
            active: false,
            limits: None,
            control,
            social,
            can_chat: false,
            voice: false,
            muted: false,
            removed: Arc::default(),
            rumble,
            path: None,
            limit: None,
            codecs,
            remote_loss: 0.0,
            radio_loss: 0.0,
            average_loss: 0.0,
            min_rtt: None,
            rtt_window: None,
            last_relative_motion: motion::Received::default(),
            display: None,
            name: None,
            display_switch: false,
            sound: sound::PLAIN,
            probes: Probes::default(),
            received_bps: None,
            received_at: None,
            report: None,
            full: false,
            queue: None,
            estimate: QueueEstimate::default(),
            drain: DrainGate::default(),
            sent: SentHistory::default(),
        }
    }
}

/// Round-trip probes: each Ping carries the time it left, and the Pong echoes it.
#[derive(Default)]
struct Probes {
    /// When the probes that have no answer yet left, oldest first.
    waiting: std::collections::VecDeque<Instant>,
    /// A sample that arrived since the last tick, and when its probe left.
    fresh: Option<(Duration, Instant)>,
    last: Option<Duration>,
    /// When the viewer was heard again after a silence. Probes from before it only measured that.
    since: Option<Instant>,
}

impl Probes {
    const MAX_WAITING: usize = 64;

    /// Measures afresh from `now`.
    fn restart(&mut self, now: Instant) {
        *self = Self { since: Some(now), ..Self::default() };
    }

    /// Nothing measured yet since the silence. A probe out for `SILENT` counts by itself.
    fn unsettled(&self, now: Instant) -> bool {
        self.last.is_none() && self.since.is_some_and(|since| now.saturating_duration_since(since) < SILENT)
    }

    fn stamp(&mut self) -> u64 {
        let stamp = probe_stamp(Instant::now());
        if self.waiting.len() == Self::MAX_WAITING {
            self.waiting.pop_front();
        }
        // The stamp's own instant, rounded to the microsecond, so its answer matches it.
        self.waiting.extend(probe_instant(stamp));
        stamp
    }

    fn answer(&mut self, stamp: u64) {
        let Some(left) = probe_instant(stamp) else { return };
        if self.since.is_some_and(|since| left < since) {
            return;
        }
        // A later answer also settles probes that were lost on the way.
        while self.waiting.front().is_some_and(|at| *at <= left) {
            self.waiting.pop_front();
        }
        let rtt = left.elapsed();
        self.fresh = Some((rtt, left));
        self.last = Some(rtt);
    }

    /// The latest round trip, or longer while probes are overdue: on a link that is
    /// filling up, no answer comes back for the whole time. One unanswered probe may just
    /// have been lost, so it takes two in a row, timed from the later one.
    fn rtt(&self, now: Instant) -> Option<Duration> {
        let overdue = self.waiting.get(1).map(|left| now.saturating_duration_since(*left));
        match (self.last, overdue) {
            (Some(last), Some(overdue)) => Some(last.max(overdue)),
            (None, Some(overdue)) if self.since.is_some() => Some(overdue),
            (last, _) => last,
        }
    }
}

/// Process-wide clock for probe stamps; 0 stays free for "no stamp" (older hosts send it).
fn probe_epoch() -> Instant {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn probe_stamp(at: Instant) -> u64 {
    at.saturating_duration_since(probe_epoch()).as_micros() as u64 + 1
}

fn probe_instant(stamp: u64) -> Option<Instant> {
    let at = probe_epoch().checked_add(Duration::from_micros(stamp.checked_sub(1)?))?;
    (at <= Instant::now()).then_some(at)
}

/// Bits on the wire per raw video packet, sealed and with its UDP and IP headers.
const WIRE_PACKET_BITS: u64 = (1160 + 28) * 8;

struct Slot {
    state: HostControl,
    index: usize,
    events: Events,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
        let left = slots[self.index].take();
        self.state.0.backlog.set_guests_full(all_full(&slots));
        if left.is_some_and(|player| player.active) {
            let _ = self
                .events
                .send(NetworkEvent::PlayerPresence(PlayerPresence {
                    slot: self.index,
                    joined: false,
                    limits: None,
                }));
            drop(slots);
            self.state.send_roster(&self.events);
        }
    }
}

impl HostControl {
    pub(crate) fn new(config: &NetworkConfig) -> Self {
        let (browsers, browsers_rx) = mpsc::channel(8);
        Self(Arc::new(HostState {
            permits: Arc::new(Semaphore::new(MAX_PLAYERS)),
            slots: SyncMutex::default(),
            target: AtomicU32::new(config.max_bitrate_bps),
            upload: AtomicU32::new(
                config
                    .upload_budget_bps
                    .or(config.strict_upload_bps)
                    .unwrap_or(config.max_bitrate_bps),
            ),
            fixed: AtomicBool::new(config.fixed_bitrate),
            current_rate: AtomicU32::new(config.initial_bitrate_bps),
            last_idr: SyncMutex::new(None),
            strict: AtomicBool::new(config.strict_upload_bps.is_some()),
            codec: AtomicU32::new(config.host_codec.unwrap_or(VideoCodec::Hevc) as u32),
            sent_bits: AtomicU64::new(0),
            radio_loss: AtomicBool::new(false),
            backlog: VideoBacklog::new(),
            pending_join: SyncMutex::default(),
            ask_everyone: AtomicBool::new(false),
            me: SyncMutex::new(Person { id: social::HOST, social: true, ..Person::default() }),
            passes: SyncMutex::default(),
            browsers,
            browsers_rx: SyncMutex::new(Some(browsers_rx)),
        }))
    }

    /// Takes connections to the page for browser guests. Closed once hosting ended.
    #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn browser_door(&self) -> mpsc::Sender<tokio::net::TcpStream> {
        self.0.browsers.clone()
    }

    /// Someone was removed, so even the full link needs the owner's yes.
    fn asks_everyone(&self) -> bool {
        self.0.ask_everyone.load(Ordering::Acquire)
    }

    /// Makes the key of a link that lets one person in, with these limits.
    pub(crate) fn one_time_key(&self, limits: Limits, lasts: Duration) -> String {
        let key = random_key();
        let mut passes = self.0.passes.lock().unwrap_or_else(|e| e.into_inner());
        if passes.len() == 50 {
            passes.remove(0);
        }
        passes.push(Pass { key: key.clone(), until: Instant::now() + lasts, limits, holder: None });
        key
    }

    /// The limits of the one-time link this viewer came with, or none for any other link.
    fn use_pass(&self, key: &str, viewer: &str) -> Result<Option<Limits>> {
        let mut passes = self.0.passes.lock().unwrap_or_else(|e| e.into_inner());
        let Some(pass) = passes.iter_mut().find(|pass| pass.key == key) else { return Ok(None) };
        match &pass.holder {
            // Versions before this one don't say who they are, so they can't come back.
            Some(holder) => ensure!(!holder.is_empty() && holder == viewer, "This one-time link was already used"),
            None => {
                ensure!(Instant::now() < pass.until, "This one-time link has expired");
                pass.holder = Some(viewer.to_owned());
            }
        }
        Ok(Some(pass.limits))
    }

    /// Asks the host's owner to let a viewer in. A viewer that gives up (`gone`) frees the
    /// question at once, so its next try is not turned away.
    async fn ask_to_join<T>(&self, events: &Events, pin: Option<String>, gone: impl Future<Output = T>) -> Result<()> {
        let (reply, answer) = oneshot::channel();
        {
            let mut pending = self.0.pending_join.lock().unwrap_or_else(|e| e.into_inner());
            ensure!(pending.as_ref().is_none_or(|old| old.is_closed()), "Host is answering another viewer");
            *pending = Some(reply);
        }
        let _ = events.send(NetworkEvent::JoinRequest { pin });
        let allowed = tokio::select! {
            _ = gone => bail!("The viewer gave up waiting"),
            answer = tokio::time::timeout(Duration::from_secs(60), answer) => matches!(answer, Ok(Ok(true))),
        };
        ensure!(allowed, "The host did not allow this viewer");
        Ok(())
    }

    /// Ends one guest's stream. The host closes the link itself, so it works on any version.
    pub(crate) fn remove(&self, slot: usize) -> bool {
        let slots = self.0.slots.lock().unwrap_or_else(|e| e.into_inner());
        let Some(player) = slots.get(slot).and_then(Option::as_ref) else { return false };
        self.0.ask_everyone.store(true, Ordering::Release);
        player.removed.notify_one();
        true
    }

    /// Sends the host's own chat, file or voice packet. False when nobody could take it.
    pub(crate) fn send_social(&self, bytes: &Bytes) -> bool {
        self.pass_on(&social::stamp(bytes, social::HOST), social::HOST)
    }

    fn pass_on(&self, bytes: &Bytes, from: u8) -> bool {
        let (Some(&channel), Some(&to)) = (bytes.first(), bytes.get(2)) else { return false };
        let voice = channel == ChannelId::Voice as u8;
        let mut sent = false;
        for (slot, player) in self.0.slots.lock().unwrap_or_else(|e| e.into_inner()).iter().enumerate() {
            let slot = slot as u8;
            if let Some(player) = player
                && player.active
                && player.can_chat
                && slot != from
                && (to == social::EVERYONE || to == slot)
                && (!voice || player.voice)
            {
                sent |= player.social.try_send(bytes.clone()).is_ok();
            }
        }
        sent
    }

    /// Handles a guest's packet: what is for the host goes up, the rest goes on to the others.
    fn receive_social(&self, slot: usize, bytes: &Bytes, events: &Events) {
        let from = slot as u8;
        let bytes = social::stamp(bytes, from);
        if bytes.first() == Some(&(ChannelId::Voice as u8)) {
            let heard = bytes.len() <= social::MAX_PACKET
                && self.0.slots.lock().unwrap_or_else(|e| e.into_inner())[slot].as_ref().is_some_and(|player| player.voice);
            if heard {
                self.pass_on(&bytes, from);
                let _ = events.send(NetworkEvent::Social(bytes));
            }
            return;
        }
        let Some((_, to, body)) = social::decode(&bytes) else { return };
        if let social::Body::Message(message) = &body {
            let mut slots = self.0.slots.lock().unwrap_or_else(|e| e.into_inner());
            let Some(player) = slots[slot].as_mut() else { return };
            match message {
                SocialMessage::Hello => {
                    player.can_chat = true;
                    let _ = player.social.try_send(social::message(from, &SocialMessage::features()));
                }
                SocialMessage::Voice { joined, muted } => {
                    player.can_chat = true;
                    player.voice = *joined;
                    player.muted = *muted;
                }
                // Only the host says who is here, and who may control its PC.
                SocialMessage::Roster { .. } | SocialMessage::Features { .. } | SocialMessage::Control { .. } => return,
                _ => {
                    drop(slots);
                    self.pass_on(&bytes, from);
                    if matches!(to, social::HOST | social::EVERYONE) {
                        let _ = events.send(NetworkEvent::Social(bytes));
                    }
                    return;
                }
            }
            drop(slots);
            self.send_roster(events);
            return;
        }
        if to == social::HOST {
            let _ = events.send(NetworkEvent::Social(bytes));
        } else {
            self.pass_on(&bytes, from);
        }
    }

    /// Sets how the host shows up in the people list.
    pub(crate) fn set_host_person(&self, update: impl FnOnce(&mut Person)) {
        update(&mut self.0.me.lock().unwrap_or_else(|e| e.into_inner()));
        self.broadcast_roster();
    }

    fn people(&self) -> Vec<Person> {
        let me = self.0.me.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let slots = self.0.slots.lock().unwrap_or_else(|e| e.into_inner());
        std::iter::once(me)
            .chain(slots.iter().enumerate().filter_map(|(slot, player)| {
                let player = player.as_ref().filter(|player| player.active)?;
                Some(Person {
                    id: slot as u8,
                    name: player.name.clone(),
                    social: player.can_chat,
                    voice: player.voice,
                    muted: player.muted,
                })
            }))
            .collect()
    }

    fn broadcast_roster(&self) {
        let people = self.people();
        for (slot, player) in self.0.slots.lock().unwrap_or_else(|e| e.into_inner()).iter().enumerate() {
            if let Some(player) = player.as_ref().filter(|player| player.active && player.can_chat) {
                let you = slot as u8;
                let _ = player.social.try_send(social::message(you, &SocialMessage::Roster { you, people: people.clone() }));
            }
        }
    }

    /// Tells everyone, the host's own window included, who is here.
    fn send_roster(&self, events: &Events) {
        self.broadcast_roster();
        let _ = events.send(NetworkEvent::Social(self.host_roster()));
    }

    pub(crate) fn host_roster(&self) -> Bytes {
        social::message(social::HOST, &SocialMessage::Roster { you: social::HOST, people: self.people() })
    }

    /// Answers the waiting code-only viewer. Returns false when nobody is waiting.
    pub(crate) fn answer_join(&self, allow: bool) -> bool {
        self.0.pending_join.lock().unwrap_or_else(|e| e.into_inner()).take().is_some_and(|reply| reply.send(allow).is_ok())
    }

    pub(crate) fn update_budget(&self, target: u32, upload: u32, fixed: bool, strict: bool) {
        self.0.target.store(target, Ordering::Relaxed);
        self.0.upload.store(upload, Ordering::Relaxed);
        self.0.fixed.store(fixed, Ordering::Relaxed);
        self.0.strict.store(strict, Ordering::Relaxed);
    }

    fn strict_upload(&self) -> Option<u32> {
        self.0
            .strict
            .load(Ordering::Relaxed)
            .then(|| self.0.upload.load(Ordering::Relaxed))
    }

    /// Lets the encoder skip pictures nobody can take. One guest with room is enough to go on.
    fn set_full(&self, slot: usize, full: bool) {
        let mut slots = self.0.slots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(player) = &mut slots[slot] {
            player.full = full;
        }
        self.0.backlog.set_guests_full(all_full(&slots));
    }

    pub(crate) fn backlog(&self) -> VideoBacklog {
        self.0.backlog.clone()
    }

    pub(crate) fn rumble(&self, slot: usize, update: crate::haptics::Rumble) {
        if let Some(player) = self
            .0
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(slot)
            .and_then(Option::as_ref)
        {
            player.rumble.send_replace(update);
        }
    }

    pub(crate) fn control(&self, slot: usize, message: ControlMessage) {
        if let Some(player) = self
            .0
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(slot)
            .and_then(Option::as_ref)
        {
            let _ = player.control.try_send(message);
        }
    }

    fn codec(&self) -> VideoCodec {
        VideoCodec::from_u8(self.0.codec.load(Ordering::Relaxed) as u8).unwrap_or(VideoCodec::H264)
    }
}

#[derive(Clone)]
struct Room {
    token: Arc<str>,
    state: HostControl,
    config: NetworkConfig,
    frames: watch::Receiver<Option<OutboundVideoFrame>>,
    audio: broadcast::Sender<AudioPacket>,
    events: Events,
    region: Option<Arc<regional::Room>>,
}

impl std::fmt::Debug for Room {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Room").finish_non_exhaustive()
    }
}

impl ProtocolHandler for Room {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let result = tokio::select! {
            _ = connection.closed() => return Ok(()),
            result = self.accept_peer(&connection) => result,
        };
        if let Err(error) = result {
            tracing::info!(%error, "Hybrid viewer left");
            if error.to_string() == crate::network::BANDWIDTH_FULL {
                connection.close(
                    BANDWIDTH_CODE.into(),
                    crate::network::BANDWIDTH_FULL.as_bytes(),
                );
            } else {
                // The viewer shows this, so "host connection closed" always says why.
                connection.close(CLOSED_CODE.into(), close_text(&error).as_bytes());
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Hello {
    token: String,
    codecs: Vec<VideoCodec>,
    #[serde(default)]
    regional: bool,
    /// The same for as long as this viewer's Desklasso runs. Older versions leave it out.
    #[serde(default)]
    viewer: String,
}

#[derive(Serialize, Deserialize)]
struct Welcome {
    slot: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    region: Option<Admission>,
}

#[derive(Serialize, Deserialize)]
struct Admission {
    endpoint: String,
    room: String,
    pair: String,
}

/// A guest's place in the room, and what the host says to them.
struct Seat {
    slot: Slot,
    control: mpsc::Sender<ControlMessage>,
    control_rx: mpsc::Receiver<ControlMessage>,
    social_rx: mpsc::Receiver<Bytes>,
    rumble_rx: watch::Receiver<crate::haptics::Rumble>,
}

#[derive(Debug, thiserror::Error)]
enum NoSeat {
    #[error("The host is full")]
    Full,
    #[error("{}", crate::network::BANDWIDTH_FULL)]
    Bandwidth,
    #[error("Viewer already connected")]
    Twice,
}

impl Room {
    fn seat(&self, id: EndpointId, codecs: Vec<VideoCodec>, limits: Option<Limits>) -> Result<Seat, NoSeat> {
        let permit = self.state.0.permits.clone().try_acquire_owned().map_err(|_| NoSeat::Full)?;
        let (control, control_rx) = mpsc::channel(BUFFER);
        let (social, social_rx) = mpsc::channel(SOCIAL_BUFFER);
        let (rumble, rumble_rx) = watch::channel(crate::haptics::Rumble::default());
        let mut slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
        let index = slots.iter().position(Option::is_none).ok_or(NoSeat::Full)?;
        let hevc = |codecs: &[VideoCodec]| codecs.contains(&VideoCodec::Hevc);
        let codec = if hevc(&codecs)
            && self.state.codec() != VideoCodec::H264
            && slots.iter().flatten().all(|player| hevc(&player.codecs))
        {
            VideoCodec::Hevc
        } else {
            VideoCodec::H264
        };
        if let Some(upload) = self.state.strict_upload()
            && upload / codec_floor(codec) < slots.iter().flatten().count() as u32 + 1
        {
            return Err(NoSeat::Bandwidth);
        }
        if slots.iter().flatten().any(|player| player.id == id) {
            return Err(NoSeat::Twice);
        }
        let mut player = Player::new(id, control.clone(), social, rumble, codecs);
        player.limits = limits;
        slots[index] = Some(player);
        let slot = Slot { state: self.state.clone(), index, events: self.events.clone(), _permit: permit };
        Ok(Seat { slot, control, control_rx, social_rx, rumble_rx })
    }

    async fn accept_peer(&self, connection: &Connection) -> Result<()> {
        let (mut send, mut recv) =
            tokio::time::timeout(Duration::from_secs(5), connection.accept_bi()).await??;
        let hello: Hello = setup::read(&mut recv).await?;
        // The full link carries the key and joins at once; a bare room code needs the host's yes,
        // and so does everyone once the host removed someone.
        let limits = self.state.use_pass(&hello.token, &hello.viewer)?;
        let invited = limits.is_some() || hello.token == self.token.as_ref();
        if !invited || self.state.asks_everyone() {
            let pin = if hello.viewer.is_empty() { None } else { pairing_pin(connection) };
            self.state.ask_to_join(&self.events, pin, connection.closed()).await?;
        }
        // What the link can carry is known once it stands; the viewer then says its codecs again.
        let codecs = supported_codecs(hello.codecs, false);
        let Seat { slot, control_rx, social_rx, rumble_rx, .. } = match self.seat(connection.remote_id(), codecs, limits) {
            Ok(seat) => seat,
            Err(NoSeat::Full) => {
                connection.close(HOST_FULL_CODE.into(), HOST_FULL_REASON);
                return Ok(());
            }
            Err(NoSeat::Bandwidth) => {
                connection.close(BANDWIDTH_CODE.into(), crate::network::BANDWIDTH_FULL.as_bytes());
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let region = self.region.as_ref().filter(|_| hello.regional);
        let admission = region.and_then(|room| {
            Some(Admission {
                endpoint: room.url.to_string(),
                room: room.code()?,
                pair: rand::rng()
                    .sample_iter(Alphanumeric)
                    .take(32)
                    .map(char::from)
                    .collect(),
            })
        });
        let welcome = Welcome {
            slot: slot.index,
            region: admission,
        };
        setup::write(&mut send, &welcome).await?;
        let exchange = if let (Some(region), Some(admission)) = (region, welcome.region) {
            Some(region.pair(connection, admission.pair).await)
        } else {
            None
        };
        let exchange = setup::Exchange::select(send, recv, exchange).await?;
        // Boxed: the setup future is large, and a debug build ran out of stack on a worker.
        match Box::pin(setup::negotiate(connection.clone(), exchange, &self.config, true)).await?.0 {
            setup::Transport::Raw(link) => self.stream(link, slot, control_rx, social_rx, rumble_rx).await,
            setup::Transport::Rtc(link) => self.stream(link, slot, control_rx, social_rx, rumble_rx).await,
        }
    }

    async fn stream<T: StreamTransport>(
        &self,
        mut link: T,
        slot: Slot,
        mut control: mpsc::Receiver<ControlMessage>,
        mut social: mpsc::Receiver<Bytes>,
        mut rumble: watch::Receiver<crate::haptics::Rumble>,
    ) -> Result<()> {
        let index = slot.index;
        let mut video = self.frames.clone();
        video.borrow_and_update();
        let mut audio = self.audio.subscribe();
        let mut copies = sound::Copies::default();
        let mut tick = tokio::time::interval(Duration::from_millis(200));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let (removed, limits) = {
            let mut slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
            let Some(player) = slots[index].as_mut() else { bail!("{GONE}") };
            player.active = true;
            (player.removed.clone(), player.limits)
        };
        let _ = self
            .events
            .send(NetworkEvent::PlayerPresence(PlayerPresence {
                slot: index,
                joined: true,
                limits,
            }));
        self.state.send_roster(&self.events);
        let mut asks = KeyframeAsks::default();
        let mut last_frame: Option<u32> = None;
        let mut waiting_for_keyframe = true;
        let mut last_seen = Instant::now();
        let mut last_tick = Instant::now();
        // Video held back while seconds of it wait in a router on the way.
        let mut draining = false;
        let mut last_pause: Option<Instant> = None;
        let mut told_full = None;
        if let Some(player) = &mut self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner())[index] {
            seed_base_rtt(player, link.path().rtt);
        }
        loop {
            let full = draining || !link.can_accept_video();
            if told_full.replace(full) != Some(full) {
                self.state.set_full(index, full);
            }
            tokio::select! {
                incoming = link.next() => {
                    match incoming? {
                        Incoming::Keyframe => {
                            waiting_for_keyframe = true;
                            if !draining {
                                self.request_idr(&mut asks);
                            }
                        }
                        Incoming::Packet(bytes) => {
                            last_seen = Instant::now();
                            self.receive(index, &mut link, bytes, &mut asks).await?;
                        }
                        Incoming::Video(_) | Incoming::VideoReady => {}
                    }
                }
                Ok(()) = video.changed(), if link.can_accept_video() => {
                    let frame = video.borrow_and_update().clone();
                    if let Some(frame) = frame {
                        self.state.0.codec.store(frame.codec as u32, Ordering::Relaxed);
                        if let Some(upload) = self.state.strict_upload() {
                            let slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
                            let rank = slots[..=index].iter().flatten().filter(|player| player.active).count() as u32;
                            ensure!(rank <= upload / codec_floor(frame.codec), "{}", crate::network::BANDWIDTH_FULL);
                        }
                        if draining {
                            // The restart after the pause begins at a keyframe.
                            waiting_for_keyframe = true;
                        } else if !frame.is_keyframe && (waiting_for_keyframe
                            || last_frame.is_some_and(|last| last.wrapping_add(1) != frame.frame_id))
                        {
                            waiting_for_keyframe = true;
                            if !link.keyframe_in_flight() {
                                self.request_idr(&mut asks);
                            }
                        } else {
                            let id = frame.frame_id;
                            let bits = frame.payload.len() as u64 * 8;
                            waiting_for_keyframe = !link.video(frame, self.rate()).await?;
                            if !waiting_for_keyframe {
                                self.state.0.sent_bits.fetch_add(bits, Ordering::Relaxed);
                                last_frame = Some(id);
                            }
                        }
                    }
                }
                result = audio.recv() => {
                    if let Ok(packet) = result {
                        let plays = self.state.0.slots.lock().ok().and_then(|slots| Some(slots[index].as_ref()?.sound)).unwrap_or(sound::PLAIN);
                        // Every packet comes twice, plain and compressed: each guest gets one of them.
                        if (plays != sound::PLAIN) == (packet.header.codec == crate::protocol::AudioCodec::Opus as u8) {
                            let packet = if plays >= sound::OPUS_COPIES { copies.pack(packet) } else { packet };
                            link.send(packet.encode()).await?;
                        }
                    }
                }
                Some(message) = control.recv() => link.send(message.encode_datagram()?).await?,
                Some(bytes) = social.recv() => link.send(bytes).await?,
                _ = removed.notified() => {
                    // Asked to leave, the viewer ends cleanly and does not try to come back. One
                    // that stays is cut off.
                    link.send(ControlMessage::Disconnect { reason: REMOVED.into() }.encode_datagram()?).await?;
                    let _ = tokio::time::timeout(Duration::from_secs(1), async {
                        while link.next().await.is_ok() {}
                    }).await;
                    bail!("{REMOVED}");
                }
                Ok(()) = rumble.changed() => {
                    let update = *rumble.borrow_and_update();
                    link.send(update.encode()).await?;
                }
                _ = tick.tick() => {
                    ensure!(last_seen.elapsed() < IDLE_TIMEOUT, "Viewer stopped responding");
                    let now = Instant::now();
                    let elapsed = now.saturating_duration_since(last_tick).max(Duration::from_millis(50));
                    last_tick = now;
                    let packets = link.take_sent_packets();
                    self.state.0.backlog.note_raw_packets(packets);
                    let silent;
                    let radio = self.state.0.radio_loss.load(Ordering::Relaxed)
                        && last_pause.is_none_or(|at| now.saturating_duration_since(at) >= FULL_LINK_FOR);
                    let (pause, stamp, radio_loss) = {
                        let mut slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
                        let Some(player) = slots[index].as_mut() else { bail!("{GONE}") };
                        let mut path = link.path();
                        path.loss = path.loss.max(player.remote_loss);
                        let waited = player.received_at.map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
                        silent = waited >= SILENT;
                        // The transport's own RTT is smoothed over seconds; the probes show a
                        // queue as it builds, including probes still waiting for an answer.
                        if let Some(rtt) = player.probes.rtt(now) {
                            path.rtt = rtt;
                        }
                        // A queue delays the viewer's reports but they keep coming; a radio gap stops
                        // them. The late answers after one are no queue, and pausing for them only
                        // made the freeze longer. Past `LONG_SILENCE` the video may well pile up.
                        let gap = silent && waited < LONG_SILENCE || player.probes.unsettled(now);
                        if !path.rtt.is_zero() && !gap {
                            track_min_rtt(&mut player.min_rtt, &mut player.rtt_window, path.rtt, now);
                        }
                        let base = player.min_rtt.unwrap_or(path.rtt);
                        player.sent.push(now, elapsed, packets * WIRE_PACKET_BITS);
                        // The viewer's report counts video that left a base round trip before
                        // the report arrived.
                        let sent_bps = player.sent.rate(now, elapsed, base + waited);
                        // A relay path judges its loss itself.
                        player.radio_loss = if radio && path.estimate.is_none() { player.average_loss } else { 0.0 };
                        let report = LinkReport {
                            rtt: path.rtt,
                            base_rtt: base,
                            received_bps: player.received_bps.map(|bps| without_loss(bps, player.radio_loss)),
                            sent_bps: Some(sent_bps),
                        }
                        .without_foreign_delay(player.drain.foreign_delay(now));
                        let queue = if gap { None } else { player.estimate.update(elapsed, &report) };
                        let probe = player.probes.fresh.take().map(|(rtt, at)| (rtt.saturating_sub(base), at));
                        let pause = player.drain.update(now, queue, probe);
                        player.report = (!path.rtt.is_zero() && !gap).then_some(report);
                        player.queue = queue;
                        player.path = Some(path);
                        (pause, player.probes.stamp(), player.radio_loss)
                    };
                    link.update_radio_loss(radio_loss);
                    if pause && !draining {
                        tracing::info!(slot = index, "pausing video while the link's queue empties");
                        link.pause_video();
                        last_pause = Some(now);
                        waiting_for_keyframe = true;
                    }
                    draining = pause;
                    // A viewer that can't be heard can't ask for a keyframe either, and one lost
                    // frame would freeze its picture until it is.
                    let unasked = silent && asks.last.is_none_or(|at| at.elapsed() >= UNASKED_KEYFRAME);
                    if (waiting_for_keyframe || unasked) && !draining && !link.keyframe_in_flight() {
                        self.request_idr(&mut asks);
                    }
                    link.send(ControlMessage::Ping { client_ts_us: stamp }.encode_datagram()?).await?;
                }
            }
        }
    }

    async fn receive<T: StreamTransport>(
        &self,
        slot: usize,
        link: &mut T,
        bytes: Bytes,
        asks: &mut KeyframeAsks,
    ) -> Result<()> {
        match bytes.first().and_then(|tag| ChannelId::try_from(*tag).ok()) {
            Some(ChannelId::Input) => {
                let mut slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(player) = &mut slots[slot] {
                    motion::receive(&bytes, &mut player.last_relative_motion, |packet| {
                        let _ = self.events.send(NetworkEvent::PlayerInput { slot, packet });
                    });
                }
            }
            Some(ChannelId::Social | ChannelId::Voice) => self.state.receive_social(slot, &bytes, &self.events),
            Some(ChannelId::Control) => if let Some(message) = read_control(&bytes) { match message {
                ControlMessage::Ping { client_ts_us } => {
                    link.send(
                        ControlMessage::Pong {
                            client_ts_us,
                            peer_ts_us: 0,
                        }
                        .encode_datagram()?,
                    )
                    .await?;
                }
                ControlMessage::Pong { client_ts_us, .. } if client_ts_us != 0 => {
                    let mut slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(player) = &mut slots[slot] {
                        player.probes.answer(client_ts_us);
                    }
                }
                ControlMessage::RequestKeyframe { .. } => {
                    let draining = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner())[slot].as_ref().is_some_and(|player| player.drain.draining());
                    if !draining && !link.keyframe_in_flight() {
                        self.request_idr(asks);
                    }
                }
                ControlMessage::ClientBitrateLimit { mbps } => {
                    let mut slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(player) = &mut slots[slot] {
                        player.limit = Some(mbps.clamp(1, 200) * 1_000_000);
                    }
                }
                ControlMessage::ClientCapabilities {
                    preferred_codecs,
                    mut display,
                    display_switch,
                    name,
                    sound,
                } => {
                    let mut renamed = false;
                    let wants_screens = {
                        let mut slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
                        let Some(player) = &mut slots[slot] else { bail!("{GONE}") };
                        player.codecs = supported_codecs(preferred_codecs, link.any_codec());
                        if let Some(display) = &mut display {
                            display.hevc_main10 &=
                                link.any_codec() && player.codecs.contains(&VideoCodec::Hevc);
                            display.hevc_444 = false;
                        }
                        player.display = display;
                        player.sound = sound;
                        if let Some(name) = name.as_deref().and_then(crate::protocol::guest_name) {
                            renamed = player.name.as_ref() != Some(&name);
                            player.name = Some(name);
                        }
                        let first = display_switch && !player.display_switch;
                        player.display_switch |= display_switch;
                        first
                    };
                    if renamed {
                        self.state.send_roster(&self.events);
                    }
                    if wants_screens {
                        let _ = self.events.send(NetworkEvent::DisplaysWanted { slot });
                    }
                }
                // Only viewers that were sent the screen list know this message.
                message @ ControlMessage::SwitchDisplay { .. } => {
                    let _ = self
                        .events
                        .send(NetworkEvent::PlayerControl { slot, message });
                }
                ControlMessage::TelemetryFeedback { loss_pct, received_bps, .. }
                    if (0.0..=100.0).contains(&loss_pct) =>
                {
                    link.update_remote_loss(loss_pct);
                    let mut slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(player) = &mut slots[slot] else { bail!("{GONE}") };
                    player.remote_loss = loss_pct;
                    player.average_loss = steady_loss(player.average_loss, loss_pct);
                    // 0 means the viewer does not report it (before 7.0), not that nothing arrived.
                    player.received_bps = (received_bps != 0).then_some(received_bps);
                    let now = Instant::now();
                    if player.received_at.replace(now).is_some_and(|at| now.duration_since(at) >= SILENT) {
                        player.probes.restart(now);
                    }
                }
                ControlMessage::Disconnect { .. } => bail!("Viewer disconnected"),
                message @ ControlMessage::ReconnectGamepad => {
                    let _ = self
                        .events
                        .send(NetworkEvent::PlayerControl { slot, message });
                }
                _ => {}
            } },
            _ => {}
        }
        Ok(())
    }

    fn request_idr(&self, asks: &mut KeyframeAsks) {
        let now = Instant::now();
        let shared = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner()).iter().flatten().filter(|peer| peer.active).count() > 1;
        if asks.allowed(now, shared) {
            let mut shared = self.state.0.last_idr.lock().unwrap_or_else(|e| e.into_inner());
            if shared.is_some_and(|stamp| stamp.elapsed() < PLI_INTERVAL) {
                return;
            }
            *shared = Some(now);
            let _ = self.events.send(NetworkEvent::KeyframeRequested {
                last_good_frame_id: None,
                reason: "viewer requires a keyframe".into(),
            });
        }
    }

    /// Who is watching, for the host's guest list.
    fn guests(&self) -> Vec<crate::network::GuestTelemetry> {
        self.state
            .0
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .enumerate()
            .filter_map(|(slot, player)| {
                let player = player.as_ref().filter(|player| player.active)?;
                Some(crate::network::GuestTelemetry {
                    slot: slot as u8,
                    name: player.name.clone(),
                    rtt_ms: player.path.map_or(0.0, |path| path.rtt.as_secs_f64() * 1000.0),
                    limits: player.limits,
                })
            })
            .collect()
    }

    /// The bitrate every guest's link can take: one encoder serves them all.
    fn ceiling(&self, slots: &[Option<Player>; MAX_PLAYERS]) -> u32 {
        let count = slots
            .iter()
            .flatten()
            .filter(|peer| peer.active)
            .count()
            .max(1) as u32;
        let mut rate = self
            .state
            .0
            .target
            .load(Ordering::Relaxed)
            .min(self.state.0.upload.load(Ordering::Relaxed) / count);
        if let Some(limit) = slots
            .iter()
            .flatten()
            .filter(|peer| peer.active)
            .filter_map(|peer| peer.limit)
            .min()
        {
            rate = rate.min(limit);
        }
        rate
    }

    fn rate(&self) -> u32 {
        let slots = self.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
        self.state
            .0
            .current_rate
            .load(Ordering::Relaxed)
            .min(self.ceiling(&slots))
    }
}

/// Keeps the lowest RTT of the last one or two windows as the congestion baseline.
/// Starts the base round trip at the transport's own, measured before any video. The first
/// probe waits behind the first keyframe, which on a slow relay takes seconds to leave: taken
/// as the base, that wait made every queue after it look empty, and the rate never came down
/// (3 s round trips at 2 fps with the target still at 30 Mbps).
fn seed_base_rtt(player: &mut Player, setup_rtt: Duration) {
    if !setup_rtt.is_zero() {
        player.min_rtt = Some(player.min_rtt.map_or(setup_rtt, |min| min.min(setup_rtt)));
    }
}

/// The lowest round trip in the current window, when the window started, and the lowest
/// base the viewer ever had.
type RttWindow = (Duration, Instant, Duration);

fn track_min_rtt(min: &mut Option<Duration>, window: &mut Option<RttWindow>, rtt: Duration, now: Instant) {
    let base = min.map_or(rtt, |min| min.min(rtt));
    *min = Some(base);
    let (low, start, origin) = window.get_or_insert((rtt, now, base));
    *low = (*low).min(rtt);
    *origin = (*origin).min(base);
    if now.duration_since(*start) >= RTT_WINDOW {
        let origin = *origin;
        *min = Some((*low).min(base + MAX_BASE_RTT_RISE).min(origin + MAX_BASE_RTT_TOTAL_RISE));
        *window = Some((rtt, now, origin));
    }
}

/// AV1, H.265, H.264, leaving out what the viewer or its link can't take. A viewer whose own
/// player can't decode AV1 names it last, and it stays there for a host that picked AV1.
fn supported_codecs(offered: Vec<VideoCodec>, av1: bool) -> Vec<VideoCodec> {
    let mut codecs = Vec::with_capacity(3);
    let av1 = av1 && offered.contains(&VideoCodec::Av1);
    let first = offered.first() == Some(&VideoCodec::Av1);
    if av1 && first {
        codecs.push(VideoCodec::Av1);
    }
    if offered.contains(&VideoCodec::Hevc) {
        codecs.push(VideoCodec::Hevc);
    }
    codecs.push(VideoCodec::H264);
    if av1 && !first {
        codecs.push(VideoCodec::Av1);
    }
    codecs
}
pub(crate) fn is_invite(invite: &str) -> bool {
    url::Url::parse(invite.trim()).is_ok_and(|url| {
        url.scheme() == "vmax" && url.host_str() == Some("join") && url.path() == INVITE_PATH
    })
}

fn hybrid_error(error: anyhow::Error) -> NetworkError {
    NetworkError::Hybrid(format!("{error:#}"))
}

/// The host's invite with another key in place of its own.
pub(crate) fn invite_with_key(invite: &str, key: &str) -> Option<String> {
    if !is_invite(invite) {
        return None;
    }
    let mut url = url::Url::parse(&public_invite(&url::Url::parse(invite).ok()?)).ok()?;
    url.query_pairs_mut().append_pair("key", key);
    Some(url.to_string())
}

/// The invite the regional relay gives to anyone who types the room code: no key.
fn public_invite(invite: &url::Url) -> String {
    let mut public = invite.clone();
    public.query_pairs_mut().clear().extend_pairs(invite.query_pairs().filter(|(name, _)| name != "key"));
    public.to_string()
}

pub(crate) async fn run_host(
    state: HostControl,
    config: NetworkConfig,
    frames: watch::Receiver<Option<OutboundVideoFrame>>,
    mut audio: mpsc::Receiver<AudioPacket>,
    mut controls: mpsc::Receiver<ControlMessage>,
    events: Events,
    telemetry: Telemetry,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), NetworkError> {
    let endpoint = if config.relay_only {
        let endpoint = super::builder()
            .clear_ip_transports()
            .bind()
            .await
            .map_err(|e| hybrid_error(e.into()))?;
        tokio::time::timeout(Duration::from_secs(5), endpoint.online())
            .await
            .context("Could not reach the relay for relay-only hosting")
            .map_err(hybrid_error)?;
        endpoint
    } else {
        super::bind_host().await.map_err(hybrid_error)?
    };
    #[allow(clippy::unwrap_used)]
    let mut invite = url::Url::parse("vmax://join/auto").unwrap();
    let token = random_key();
    invite
        .query_pairs_mut()
        .append_pair("ticket", &super::host_ticket(&endpoint))
        .append_pair("key", &token);
    let region = if let Some(url) = regional::endpoint(&config.signaling_url) {
        Some(Arc::new(
            regional::Room::register(url, public_invite(&invite))
                .await
                .map_err(hybrid_error)?,
        ))
    } else {
        None
    };
    let code = region.as_ref().and_then(|room| room.code());
    {
        let mut snapshot = telemetry.lock().await;
        snapshot.invite_uri = Some(invite.to_string());
        snapshot.room_code = code.clone();
    }
    let _ = events.send(NetworkEvent::InviteReady {
        room_code: code.unwrap_or_default(),
        invite_uri: invite.to_string(),
    });
    set_phase(ConnectionPhase::WaitingForPeer, &telemetry, &events).await;
    let room = Room {
        token: token.into(),
        state,
        config,
        frames,
        audio: broadcast::channel(64).0,
        events: events.clone(),
        region,
    };
    let router = Router::builder(endpoint).accept(ALPN, room.clone()).spawn();
    let mut browsers = room.state.0.browsers_rx.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut browser_guests = tokio::task::JoinSet::new();
    let guests = room.audio.clone();
    // On a thread of its own, which ends with the sound: packing takes more stack than a network
    // thread has to spare, and never holds the picture up there.
    std::thread::Builder::new().name("vmax-sound".into()).spawn(move || {
        crate::transport::raise_thread_priority();
        let mut compressor = sound::Compressor::default();
        while let Some(packet) = audio.blocking_recv() {
            let small = compressor.add(&packet, crate::audio::sound_kbps());
            let _ = guests.send(packet);
            if let Some(small) = small {
                let _ = guests.send(small);
            }
        }
    })?;
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let mut previous = None;
    let mut previous_rate = room.config.initial_bitrate_bps;
    // A full link drops packets too; those say nothing the brake does not know already.
    let queue_grows = |link: Option<LinkReport>, queue| link.is_some_and(|link| link.congested(queue));
    // Viewers are told the host's target, so their diagnostics can tell a calm screen that
    // needs few bits from a host that is holding the rate down.
    let mut told_viewers = 0usize;
    let mut previous_codecs = vec![];
    let mut previous_display = None;
    let mut abr = StreamRate::default();
    let mut loss_probe = LossProbe::default();
    let mut was_foreign = false;
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            Some(stream) = async { browsers.as_mut()?.recv().await }, if browser_guests.len() < MAX_BROWSER_CONNECTIONS => {
                browser_guests.spawn(room.clone().browser(stream, shutdown.clone()));
            }
            Some(_) = browser_guests.join_next() => {}
            Some(message) = controls.recv() => {
                for player in room.state.0.slots.lock().unwrap_or_else(|e| e.into_inner()).iter().flatten() {
                    let _ = player.control.try_send(message.clone());
                }
            }
            _ = tick.tick() => {
                let now = Instant::now();
                let is_foreign = room.state.0.slots.lock().unwrap_or_else(|e| e.into_inner()).iter().flatten()
                    .any(|peer| peer.active && !peer.drain.foreign_delay(now).is_zero());
                if is_foreign && !was_foreign {
                    abr.forget_brakes();
                }
                was_foreign = is_foreign;
                let (count, path, codecs, mut ceiling, congested, display, link, queue, fixed, loss) = {
                    let slots = room.state.0.slots.lock().unwrap_or_else(|e| e.into_inner());
                    let count = slots.iter().flatten().filter(|peer| peer.active).count();
                    let path = slots.iter().flatten().filter_map(|peer| peer.path)
                        .max_by_key(|path| path.rtt);
                    let hevc = slots.iter().flatten().filter(|peer| peer.active)
                        .all(|peer| peer.codecs.contains(&VideoCodec::Hevc));
                    let mut codecs = if hevc { vec![VideoCodec::Hevc, VideoCodec::H264] } else { vec![VideoCodec::H264] };
                    let every = |test: fn(&Player) -> bool| slots.iter().flatten().filter(|peer| peer.active).all(test);
                    if count > 0 && every(|peer| peer.codecs.contains(&VideoCodec::Av1)) {
                        let first = every(|peer| peer.codecs.first() == Some(&VideoCodec::Av1));
                        codecs.insert(if first { 0 } else { codecs.len() }, VideoCodec::Av1);
                    }
                    let mut ceiling = room.ceiling(&slots);
                    // Fixed never lowers the picture for the link: only the pause answers a queue.
                    let fixed = room.state.0.fixed.load(Ordering::Relaxed);
                    // A relayed path measures its own capacity: follow a drop at once, not in 15% steps.
                    if !fixed && let Some(estimate) = slots.iter().flatten().filter(|peer| peer.active)
                        .filter_map(|peer| peer.path?.estimate).min()
                        .filter(|&estimate| estimate < previous_rate * 9 / 10)
                    {
                        ceiling = ceiling.min(estimate.max(crate::congestion::DEFAULT_MIN_BITRATE_BPS));
                    }
                    let congested = slots.iter().flatten().filter(|peer| peer.active).any(|peer| {
                        peer.path.is_some_and(|path| {
                            // No rule on the round trip alone: each probe's own round trip
                            // swings by 20 to 40 ms on 5G and Wi-Fi with no queue at all, and
                            // reading that as congestion held the rate at a few Mbps. A real
                            // queue shows in `LinkReport::congested` below.
                            path.loss > REPAIRED_LOSS_PCT && peer.radio_loss == 0.0
                            || path.estimate.is_some_and(|estimate| estimate < previous_rate * 9 / 10)
                        })
                    });
                    let display = if count == 1 {
                        slots.iter().flatten().find(|peer| peer.active).and_then(|peer| peer.display)
                    } else {
                        None
                    };
                    let link = LinkReport::worst(slots.iter().flatten().filter(|peer| peer.active).filter_map(|peer| peer.report));
                    let queue = slots.iter().flatten().filter(|peer| peer.active).filter_map(|peer| peer.queue).max();
                    let congested = congested || queue_grows(link, queue);
                    // A relay path's own estimate already reacts to loss.
                    let loss = slots.iter().flatten().filter(|peer| peer.active).filter_map(|peer| peer.path)
                        .filter(|path| path.estimate.is_none()).map(|path| path.loss).fold(0.0, f64::max);
                    let loss = if queue_grows(link, queue) { 0.0 } else { loss };
                    (count, path, codecs, ceiling, congested, display, link, queue, fixed, loss)
                };
                let new_phase = if count == 0 { ConnectionPhase::WaitingForPeer } else { ConnectionPhase::Connected };
                let sent_bits = room.state.0.sent_bits.swap(0, Ordering::Relaxed) / count.max(1) as u64;
                let mut braked = false;
                if count == 0 || fixed {
                    loss_probe = LossProbe::default();
                } else if let Some(cap) = loss_probe.cap(Instant::now(), loss, previous_rate, sent_bits) {
                    ceiling = ceiling.min(cap);
                }
                room.state.0.radio_loss.store(loss_probe.radio_loss(Instant::now()), Ordering::Relaxed);
                if count == 0 {
                    // The next guest may be on a very different link.
                    abr = StreamRate::default();
                }
                abr.note_sent(sent_bits, link);
                let rate = if fixed { ceiling } else if count == 0 { ceiling.min(START_BITRATE_BPS) } else {
                    let now = Instant::now();
                    match abr.brake(now, previous_rate, ceiling, link, queue) {
                        Some(rate) => {
                            braked = true;
                            rate
                        }
                        None => abr.update(now, previous_rate, ceiling, sent_bits, congested),
                    }
                };
                room.state.0.current_rate.store(rate, Ordering::Relaxed);
                {
                    let mut snapshot = telemetry.lock().await;
                    snapshot.active_players = count as u8;
                    snapshot.guests = room.guests();
                    snapshot.target_bitrate_bps = rate;
                    if let Some(region) = &room.region {
                        // The regional room re-registers under a new code after its socket drops.
                        snapshot.room_code = region.code();
                    }
                    report_path(&mut snapshot, path);
                }
                if count > 0 && (previous_codecs != codecs || previous_display != display) {
                    previous_codecs = codecs.clone();
                    previous_display = display;
                    let _ = events.send(NetworkEvent::ControlReceived(ControlMessage::ClientCapabilities { preferred_codecs: codecs, display, display_switch: false, name: None, sound: 0 }));
                } else if count == 0 {
                    previous_codecs.clear();
                    previous_display = None;
                }
                if count > 0 && (rate != previous_rate || count > told_viewers) {
                    let update = ControlMessage::BitrateUpdate { target_bitrate_bps: rate, reason: String::new() };
                    for player in room.state.0.slots.lock().unwrap_or_else(|e| e.into_inner()).iter().flatten().filter(|player| player.active) {
                        let _ = player.control.try_send(update.clone());
                    }
                }
                told_viewers = count;
                if rate != previous_rate {
                    previous_rate = rate;
                    let mut decision = bitrate_decision(rate, path);
                    if braked {
                        decision.reason = "the link carried less than was sent".into();
                        decision.state = CongestionState::SevereCongestion;
                    }
                    let _ = events.send(NetworkEvent::BitrateUpdated(decision));
                }
                if previous.replace(new_phase) != Some(new_phase) {
                    set_phase(new_phase, &telemetry, &events).await;
                } else {
                    let _ = events.send(NetworkEvent::TelemetryUpdated(Box::new(telemetry.lock().await.clone())));
                }
            }
        }
    }
    // Browser guests are told first; whatever still runs after that ends with this function.
    let _ = tokio::time::timeout(Duration::from_millis(500), async { while browser_guests.join_next().await.is_some() {} }).await;
    let _ = router.shutdown().await;
    set_phase(ConnectionPhase::Disconnected, &telemetry, &events).await;
    Ok(())
}

pub(crate) async fn run_client(
    config: NetworkConfig,
    invite: String,
    input: mpsc::Receiver<InputPacket>,
    control: mpsc::Receiver<ControlMessage>,
    social: mpsc::Receiver<Bytes>,
    events: Events,
    telemetry: Telemetry,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), NetworkError> {
    let result = tokio::select! {
        _ = shutdown.changed() => Ok(()),
        result = connect_client(config, &invite, input, control, social, &events, &telemetry) => result,
    };
    if result.is_ok() {
        set_phase(ConnectionPhase::Disconnected, &telemetry, &events).await;
    }
    result.map_err(hybrid_error)
}

async fn connect_client(
    config: NetworkConfig,
    invite: &str,
    input: mpsc::Receiver<InputPacket>,
    mut control: mpsc::Receiver<ControlMessage>,
    social: mpsc::Receiver<Bytes>,
    events: &Events,
    telemetry: &Telemetry,
) -> Result<()> {
    let url = url::Url::parse(invite.trim())?;
    let field = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let ticket = super::parse_host_ticket(&field("ticket").context("Missing host ticket")?)?;
    // A link from a bare room code has no key; the host is then asked to allow the viewer.
    let token = field("key").filter(|key| key.len() == 32).unwrap_or_default();
    set_phase(ConnectionPhase::HolePunching, telemetry, events).await;
    let endpoint = super::bind_client().await?;
    // Over mobile data the relay and address lookup can take well over 10 s.
    let connection = tokio::time::timeout(
        Duration::from_secs(25),
        endpoint.connect(ticket.endpoint_addr().clone(), ALPN),
    )
    .await??;
    let _close = ClosePeer(connection.clone(), endpoint.clone());
    let (mut send, mut recv) = connection.open_bi().await?;
    let mut codecs = config.viewer_codecs.clone();
    let mut initial_controls = Vec::new();
    while let Ok(message) = control.try_recv() {
        if let ControlMessage::ClientCapabilities {
            preferred_codecs, ..
        } = &message
        {
            codecs = preferred_codecs.clone();
        }
        initial_controls.push(message);
    }
    static VIEWER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    // The host's owner may have to press Allow, even for a full link once someone was removed,
    // and has 60 s for it. A host that is gone ends the connection sooner.
    let wait = Duration::from_secs(65);
    setup::write(
        &mut send,
        &Hello {
            token,
            codecs,
            regional: true,
            viewer: VIEWER.get_or_init(random_key).clone(),
        },
    )
    .await?;
    let answer = {
        let answer = setup::read_within(&mut recv, wait);
        tokio::pin!(answer);
        tokio::select! {
            answer = &mut answer => answer,
            // Only the host's owner takes this long.
            _ = tokio::time::sleep(Duration::from_secs(1)) => {
                if let Some(pin) = pairing_pin(&connection) {
                    let _ = events.send(NetworkEvent::PairingPin(pin));
                }
                answer.await
            }
        }
    };
    let welcome: Welcome = match answer {
        Ok(value) => value,
        Err(error) => return Err(join_error(connection.close_reason(), error)),
    };
    ensure!(welcome.slot < MAX_PLAYERS, "Invalid player slot");
    telemetry.lock().await.player_slot = Some(welcome.slot as u8);
    tokio::select! {
        biased;
        reason = connection.closed() => {
            if matches!(&reason, iroh::endpoint::ConnectionError::ApplicationClosed(close) if close.error_code == 0u32.into()) { return Ok(()); }
            Err(join_error(Some(reason), anyhow::anyhow!("Host connection closed")))
        }
        result = async {
            let region = if let Some(admission) = welcome.region {
                Some(async {
                    let url = regional::endpoint(&admission.endpoint).context("Invalid regional signaling URL")?;
                    regional::Exchange::viewer(&url, &connection, admission.room, admission.pair).await
                }.await)
            } else {
                None
            };
            let exchange = setup::Exchange::select(send, recv, region).await?;
            let (transport, why) = Box::pin(setup::negotiate(connection.clone(), exchange, &config, false)).await?;
            if let Some(why) = &why {
                tracing::info!(reason = %why, "streaming through a relay");
            }
            telemetry.lock().await.relay_reason = why;
            match transport {
                setup::Transport::Raw(link) => client_stream(link, input, control, social, initial_controls, events, telemetry).await,
                setup::Transport::Rtc(link) => client_stream(link, input, control, social, initial_controls, events, telemetry).await,
            }
        } => result.map_err(|error| join_error(connection.close_reason(), error)),
    }
}

fn join_error(
    reason: Option<iroh::endpoint::ConnectionError>,
    source: anyhow::Error,
) -> anyhow::Error {
    match reason {
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(close))
            if close.error_code == HOST_FULL_CODE.into() =>
        {
            anyhow::anyhow!("Host is full (4/4)")
        }
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(close))
            if close.error_code == BANDWIDTH_CODE.into() =>
        {
            anyhow::anyhow!("{}", crate::network::BANDWIDTH_FULL)
        }
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(close))
            if close.error_code == CLOSED_CODE.into() && !close.reason.is_empty() =>
        {
            anyhow::anyhow!("The host closed the connection: {}", String::from_utf8_lossy(&close.reason))
        }
        Some(reason) => anyhow::anyhow!("{source} ({reason})"),
        None => source,
    }
}

struct ClosePeer(Connection, iroh::Endpoint);
impl Drop for ClosePeer {
    fn drop(&mut self) {
        self.0.close(0u32.into(), b"Viewer left");
        // Dropping the endpoint unclosed loses that message, and the host keeps the seat for 10 s.
        let endpoint = self.1.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { endpoint.close().await });
        }
    }
}

async fn client_stream<T: StreamTransport>(
    mut link: T,
    mut input: mpsc::Receiver<InputPacket>,
    mut controls: mpsc::Receiver<ControlMessage>,
    mut social: mpsc::Receiver<Bytes>,
    initial_controls: Vec<ControlMessage>,
    events: &Events,
    telemetry: &Telemetry,
) -> Result<()> {
    {
        let mut snapshot = telemetry.lock().await;
        report_path(&mut snapshot, Some(link.path()));
    }
    set_phase(ConnectionPhase::Connected, telemetry, events).await;
    for message in initial_controls {
        if !matches!(message, ControlMessage::RequestKeyframe { .. }) {
            link.send(message.encode_datagram()?).await?;
        }
    }
    link.send(social::message(social::HOST, &SocialMessage::Hello)).await?;
    let pending = crate::network::LatestVideo::default();
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_seen = Instant::now();
    let mut last_pli = last_seen;
    let mut latest_frame = None;
    let mut waiting = true;
    // A keyframe request was already repeated during this wait.
    let mut repeated = false;
    let mut asked = 0;
    let mut frames = 0;
    let mut dropped = 0;
    let mut packets = 0;
    let mut recovered = 0;
    let mut audio = 0;
    let mut window_bytes = 0u64;
    let mut window_start = Instant::now();
    let mut last_tick = Instant::now();
    // The ping shown to the player. The transport's own RTT is smoothed over seconds, so
    // after a hiccup it kept showing seconds of ping long after the stream was fine again.
    let mut probes = Probes::default();
    let mut unpacker = sound::Unpacker::default();
    let mut relative_motion = motion::History::default();
    let mut motion_replay: Option<(Instant, Bytes)> = None;
    // The mouse's last movement, until a click made sure it arrived.
    let mut pointer: Option<Bytes> = None;
    loop {
        repeated &= waiting;
        // The first keyframe needs a round trip, an encode and pacing to get here.
        let retry = if repeated {
            PLI_INTERVAL.max(link.path().rtt * 3 / 2 + Duration::from_millis(100))
        } else {
            PLI_INTERVAL
        };
        tokio::select! {
            incoming = link.next() => match incoming? {
                Incoming::Video(frame) => {
                    last_seen = Instant::now();
                    let newer = latest_frame.is_none_or(|last: u32| (frame.frame_id.wrapping_sub(last) as i32) > 0);
                    if !newer { continue; }
                    waiting |= latest_frame.is_some_and(|last: u32| frame.frame_id != last.wrapping_add(1));
                    if waiting && !frame.is_keyframe {
                        dropped += 1;
                        continue;
                    }
                    let id = frame.frame_id;
                    let keyframe = frame.is_keyframe;
                    let repaired = frame.fec_recovered_shards;
                    let overflow = queue_received_video(&pending, events, *frame);
                    dropped += u64::from(overflow);
                    waiting = overflow && !keyframe;
                    if !waiting {
                        latest_frame = Some(id);
                        frames += 1;
                        recovered += u64::from(repaired);
                    }
                }
                Incoming::Keyframe => waiting = true,
                Incoming::VideoReady => {}
                Incoming::Packet(bytes) => {
                    last_seen = Instant::now();
                    match bytes.first().and_then(|tag| ChannelId::try_from(*tag).ok()) {
                        Some(ChannelId::Audio) => if let Ok(packet) = AudioPacket::decode(&bytes) {
                            audio += 1;
                            for packet in unpacker.unpack(packet) {
                                let _ = events.send(NetworkEvent::AudioPacketReceived(packet));
                            }
                        },
                        Some(ChannelId::Haptics) => if let Some(rumble) = crate::haptics::Rumble::decode(&bytes) {
                            let _ = events.send(NetworkEvent::RumbleReceived(rumble));
                        },
                        Some(ChannelId::Control) => if let Some(message) = read_control(&bytes) { match message {
                            ControlMessage::Ping { client_ts_us } => link.send(ControlMessage::Pong { client_ts_us, peer_ts_us: 0 }.encode_datagram()?).await?,
                            ControlMessage::Pong { client_ts_us, .. } if client_ts_us != 0 => probes.answer(client_ts_us),
                            ControlMessage::Disconnect { reason } => {
                                telemetry.lock().await.last_error = (!reason.is_empty()).then(|| reason.chars().take(160).collect());
                                return Ok(());
                            }
                            ControlMessage::BitrateUpdate { target_bitrate_bps, .. } => telemetry.lock().await.target_bitrate_bps = target_bitrate_bps,
                            message => { let _ = events.send(NetworkEvent::ControlReceived(message)); }
                        } },
                        Some(ChannelId::Social | ChannelId::Voice) => {
                            let _ = events.send(NetworkEvent::Social(bytes));
                        }
                        _ => {}
                    }
                }
            },
            Some(bytes) = social.recv() => link.send(bytes).await?,
            Some(packet) = input.recv() => {
                // Movement may be lost on the way, clicks are not: a click whose movement was
                // lost landed, or a shot went, wherever the mouse was before.
                let click = matches!(packet.event, InputEvent::MouseButton { .. } | InputEvent::MouseWheel { .. });
                if click && let Some(position) = pointer.take() {
                    link.send_in_order(position).await?;
                }
                let moved = packet.is_high_frequency_motion();
                let replay = motion::relative(&packet)
                    || matches!(packet.event, crate::protocol::InputEvent::GamepadState { .. });
                let bytes = relative_motion.encode(packet);
                if moved {
                    pointer = Some(bytes.clone());
                }
                if replay {
                    // At the end of a mouse movement or a stick release there may be no
                    // next sample soon. Send one trailing repair copy.
                    motion_replay = Some((Instant::now() + Duration::from_millis(6), bytes.clone()));
                }
                link.send(bytes).await?;
            }
            _ = async {
                if let Some((deadline, _)) = &motion_replay {
                    tokio::time::sleep_until((*deadline).into()).await;
                }
            }, if motion_replay.is_some() => {
                if let Some((_, bytes)) = motion_replay.take() {
                    link.send(bytes).await?;
                }
            }
            Some(message) = controls.recv() => {
                if matches!(message, ControlMessage::RequestKeyframe { .. }) {
                    waiting = true;
                } else {
                    link.send(message.encode_datagram()?).await?;
                }
            }
            _ = tokio::time::sleep_until((last_pli + retry).into()), if waiting => {
                last_pli = Instant::now();
                repeated = true;
                asked += 1;
                link.send(ControlMessage::RequestKeyframe {
                    last_good_frame_id: None,
                    reason: "viewer lost a reference".into(),
                }.encode_datagram()?).await?;
            }
            _ = tick.tick() => {
                ensure!(last_seen.elapsed() < IDLE_TIMEOUT, "Host stopped responding");
                let (ring_drops, missing_packets) = link.take_receive_drops();
                let arrived = link.take_video_packets();
                packets += arrived;
                window_bytes += link.take_video_bytes();
                let now = Instant::now();
                let elapsed = now.saturating_duration_since(last_tick).max(Duration::from_millis(50));
                last_tick = now;
                // Counted the way the host counts what it sends, so the two compare directly.
                // At least 1, as 0 means "not reported" to the host.
                let received_bps = ((arrived * WIRE_PACKET_BITS) as f64 / elapsed.as_secs_f64())
                    .clamp(1.0, f64::from(u32::MAX)) as u32;
                let mut path = link.path();
                if let Some(rtt) = probes.rtt(now) {
                    path.rtt = rtt;
                }
                link.send(ControlMessage::Ping { client_ts_us: probes.stamp() }.encode_datagram()?).await?;
                link.send(ControlMessage::TelemetryFeedback {
                    rtt_ms: path.rtt.as_secs_f64() * 1000.0, loss_pct: path.loss,
                    frames_received: frames, frames_dropped: dropped, fec_recovered: recovered,
                    target_bitrate_bps: 0,
                    received_bps,
                }.encode_datagram()?).await?;
                let mut snapshot = telemetry.lock().await;
                report_path(&mut snapshot, Some(path));
                snapshot.video_packets_rx = packets;
                snapshot.video_frames_rx = frames;
                snapshot.video_frames_dropped = dropped;
                snapshot.keyframe_requests = asked;
                snapshot.fec_recovered_shards = recovered;
                snapshot.udp_receive_ring_drops += ring_drops;
                snapshot.udp_missing_data_packets += missing_packets;
                snapshot.audio_packets_rx = audio;
                if window_start.elapsed() >= Duration::from_secs(1) {
                    snapshot.media_bitrate_mbps = (window_bytes as f64 * 8e-6 / window_start.elapsed().as_secs_f64()) as f32;
                    window_bytes = 0;
                    window_start = Instant::now();
                }
                let _ = events.send(NetworkEvent::TelemetryUpdated(Box::new(snapshot.clone())));
            }
        }
    }
}

fn report_path(snapshot: &mut NetworkTelemetry, path: Option<Path>) {
    snapshot.connection_path = path.map(|path| match (path.kind, path.address) {
        (kind @ (ConnectionPath::Relay | ConnectionPath::Turn), _) | (kind, None) => kind,
        (kind, Some(address)) => match (crate::stun::reach(address.ip()), kind) {
            (crate::stun::Reach::Mesh, _) => ConnectionPath::DirectMesh,
            (crate::stun::Reach::Lan, ConnectionPath::DirectInternet) => ConnectionPath::DirectLan,
            _ => kind,
        },
    });
    snapshot.active_peer_addr = path.and_then(|path| path.address);
    snapshot.rtt_ms = path.map_or(0.0, |path| path.rtt.as_secs_f64() * 1000.0);
    snapshot.packet_loss_pct = path.map_or(0.0, |path| path.loss);
    snapshot.peer_packet_loss_pct = path.map(|path| path.loss);
    snapshot.relayed =
        path.is_some_and(|path| matches!(path.kind, ConnectionPath::Relay | ConnectionPath::Turn));
}

fn bitrate_decision(rate: u32, path: Option<Path>) -> BitrateDecision {
    BitrateDecision {
        target_bitrate_bps: rate,
        reason: "shared upload and path budget".into(),
        state: CongestionState::Stable,
        rtt_ms: path.map_or(0.0, |path| path.rtt.as_secs_f64() * 1000.0),
        min_rtt_ms: 0.0,
        loss_pct: path.map_or(0.0, |path| path.loss),
        encoder_reconfigure_recommended: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guest_that_keeps_asking_waits_longer_only_when_others_watch() {
        let start = Instant::now();
        // Asks every 50 ms for five seconds: how many keyframes come of it.
        let granted = |shared| {
            let mut asks = KeyframeAsks::default();
            (0..100).filter(|step| asks.allowed(start + Duration::from_millis(step * 50), shared)).count()
        };
        assert_eq!(granted(false), 25);
        assert!((6..=8).contains(&granted(true)), "{}", granted(true));
        // After a calm stretch a loss is answered as fast as the first one.
        let mut asks = KeyframeAsks::default();
        for ms in [0, 200, 600, 1400] {
            assert!(asks.allowed(start + Duration::from_millis(ms), true));
        }
        assert!(!asks.allowed(start + Duration::from_millis(2300), true));
        for ms in [6000, 6200] {
            assert!(asks.allowed(start + Duration::from_millis(ms), true));
        }
    }

    /// A guest whose link takes everything at once, or nothing at all.
    struct Fake { stuck: bool, got: mpsc::UnboundedSender<u32>, dies: Arc<tokio::sync::Notify> }

    impl StreamTransport for Fake {
        fn path(&self) -> Path {
            Path { kind: ConnectionPath::DirectRawUdp, address: None, rtt: Duration::from_millis(20), loss: 0.0, estimate: None }
        }
        fn can_accept_video(&self) -> bool {
            !self.stuck
        }
        async fn video(&mut self, frame: OutboundVideoFrame, _rate: u32) -> Result<bool> {
            self.got.send(frame.frame_id)?;
            Ok(true)
        }
        async fn send(&mut self, _packet: Bytes) -> Result<()> {
            Ok(())
        }
        async fn send_in_order(&mut self, _packet: Bytes) -> Result<()> {
            Ok(())
        }
        async fn next(&mut self) -> Result<Incoming> {
            self.dies.notified().await;
            bail!("the network is gone")
        }
        fn take_video_packets(&mut self) -> u64 { 0 }
        fn take_video_bytes(&mut self) -> u64 { 0 }
        fn take_sent_packets(&mut self) -> u64 { 0 }
    }

    #[tokio::test]
    async fn a_stuck_guest_costs_the_others_nothing_and_a_lost_one_is_reported() -> Result<()> {
        let config = config(false);
        let state = HostControl::new(&config);
        let (events, mut seen) = mpsc::unbounded_channel();
        let (frames, frames_rx) = watch::channel(None);
        let room = Arc::new(Room { token: "".into(), state: state.clone(), config, frames: frames_rx, audio: broadcast::channel(8).0, events: events.clone(), region: None });
        let mut guests = vec![];
        for (index, stuck) in [(0, true), (1, false)] {
            let (got, pictures) = mpsc::unbounded_channel();
            let dies = Arc::new(tokio::sync::Notify::new());
            let (control, control_rx) = mpsc::channel(8);
            let (social, social_rx) = mpsc::channel(8);
            let (rumble, rumble_rx) = watch::channel(Default::default());
            state.0.slots.lock().unwrap()[index] = Some(Player::new(iroh::SecretKey::generate().public(), control, social, rumble, vec![VideoCodec::Hevc]));
            let slot = Slot { state: state.clone(), index, events: events.clone(), _permit: Arc::clone(&state.0.permits).acquire_owned().await? };
            let (room, link) = (Arc::clone(&room), Fake { stuck, got, dies: dies.clone() });
            tokio::spawn(async move { room.stream(link, slot, control_rx, social_rx, rumble_rx).await });
            guests.push((pictures, dies));
        }
        let wait = Duration::from_secs(5);
        for joined in 0..2 {
            tokio::time::timeout(wait, async {
                while !matches!(seen.recv().await, Some(NetworkEvent::PlayerPresence(guest)) if guest.joined) {}
            }).await.with_context(|| format!("guest {joined} never joined"))?;
        }
        for id in 1..=200 {
            frames.send(Some(OutboundVideoFrame {
                meta: crate::telemetry::FrameTelemetry::full_range_hardware(1, 1920, 1080),
                codec: VideoCodec::Hevc,
                frame_id: id,
                timestamp_us: u64::from(id) * 16_667,
                captured_at: Instant::now(),
                fps: 60,
                is_keyframe: id == 1,
                payload: Bytes::from_static(&[1; 64]),
            }))?;
            assert_eq!(tokio::time::timeout(wait, guests[1].0.recv()).await.with_context(|| format!("picture {id} never came"))?, Some(id));
        }
        assert!(guests[0].0.try_recv().is_err() && !state.backlog().saturated());

        // The good one drops out. The host hears of it, which lets go of its keys, and with only
        // the stuck one left the encoder may rest.
        guests[1].1.notify_one();
        let left = tokio::time::timeout(wait, async {
            loop {
                if let Some(NetworkEvent::PlayerPresence(guest)) = seen.recv().await && !guest.joined {
                    return guest.slot;
                }
            }
        }).await?;
        assert!(left == 1 && state.backlog().saturated());
        Ok(())
    }

    #[test]
    fn the_encoder_skips_pictures_only_when_nobody_can_take_them() {
        let host = HostControl::new(&config(false));
        let join = |slot: usize| {
            let mut guest = Player::new(iroh::SecretKey::generate().public(), mpsc::channel(1).0, mpsc::channel(1).0, watch::channel(Default::default()).0, vec![]);
            guest.active = true;
            host.0.slots.lock().unwrap()[slot] = Some(guest);
            host.set_full(slot, false);
        };
        assert!(!host.backlog().saturated());
        join(0);
        join(2);
        host.set_full(0, true);
        assert!(!host.backlog().saturated(), "one slow guest must not stop the others");
        host.set_full(2, true);
        assert!(host.backlog().saturated());
        join(1);
        assert!(!host.backlog().saturated(), "a new guest has room");
        host.set_full(1, true);
        host.set_full(0, false);
        assert!(!host.backlog().saturated());
        // Everyone left: the next guest starts fresh.
        host.0.slots.lock().unwrap().fill_with(|| None);
        host.set_full(0, true);
        assert!(!host.backlog().saturated());
    }

    #[test]
    fn a_control_message_from_a_newer_version_is_skipped() {
        let known = ControlMessage::ReconnectGamepad.encode_datagram().unwrap();
        assert!(matches!(read_control(&known), Some(ControlMessage::ReconnectGamepad)));
        for body in [&b"{\"type\":\"from_the_future\"}"[..], b"\"from_the_future\"", b"{", b"\xff\xfe", b""] {
            let bytes = [&[ChannelId::Control as u8][..], body].concat();
            assert!(read_control(&bytes).is_none());
        }
    }

    #[test]
    fn late_answers_from_a_gap_in_the_link_are_not_a_queue() {
        let mut probes = Probes::default();
        let old = probes.stamp();
        std::thread::sleep(Duration::from_millis(5));
        let heard_again = Instant::now();
        probes.restart(heard_again);
        probes.answer(old);
        assert!(probes.fresh.is_none() && probes.unsettled(heard_again));
        // Answers that stay away afterwards are a queue again.
        probes.stamp();
        probes.stamp();
        assert!(probes.rtt(heard_again + Duration::from_secs(2)) > Some(Duration::from_secs(1)));
        assert!(!probes.unsettled(heard_again + SILENT));
        let new = probes.stamp();
        probes.answer(new);
        assert!(probes.fresh.is_some() && !probes.unsettled(heard_again));
    }

    #[tokio::test]
    async fn a_viewer_that_gave_up_does_not_block_the_next_one() {
        let host = HostControl::new(&NetworkConfig::default());
        let (events, mut seen) = mpsc::unbounded_channel();
        assert!(host.ask_to_join(&events, None, std::future::ready(())).await.is_err());
        let _ = seen.recv().await;
        let asking = host.ask_to_join(&events, None, std::future::pending::<()>());
        let answering = async {
            assert!(matches!(seen.recv().await, Some(NetworkEvent::JoinRequest { .. })));
            assert!(host.answer_join(true));
        };
        assert!(tokio::join!(asking, answering).0.is_ok());
    }

    #[test]
    fn a_one_time_link_works_for_one_person_until_it_expires() {
        let host = HostControl::new(&NetworkConfig::default());
        let watch = Limits { keyboard: false, mouse: false, controller: false };
        let key = host.one_time_key(watch, Duration::from_secs(60));
        assert_eq!(host.use_pass("another key", "ann").unwrap(), None);
        assert_eq!(host.use_pass(&key, "ann").unwrap(), Some(watch));
        assert_eq!(host.use_pass(&key, "ann").unwrap(), Some(watch), "a dropped connection comes back");
        assert!(host.use_pass(&key, "bob").is_err());
        let old = host.one_time_key(watch, Duration::ZERO);
        assert!(host.use_pass(&old, "ann").is_err());
        let unnamed = host.one_time_key(watch, Duration::from_secs(60));
        assert!(host.use_pass(&unnamed, "").is_ok());
        assert!(host.use_pass(&unnamed, "").is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn both_ends_show_the_same_digits_and_a_one_time_link_brings_its_limits() {
        tokio::time::timeout(Duration::from_secs(30), async {
            let mut host = start_host_session(config(false)).await.unwrap();
            let full = invite(&mut host).await;
            let code_only = public_invite(&url::Url::parse(&full).unwrap());
            let mut viewer = start_client_session(config(false), code_only).await.unwrap();
            let asked = loop {
                if let NetworkEvent::JoinRequest { pin } = host.event_rx.recv().await.unwrap() {
                    break pin.unwrap();
                }
            };
            let shown = loop {
                if let NetworkEvent::PairingPin(pin) = viewer.event_rx.recv().await.unwrap() {
                    break pin;
                }
            };
            assert_eq!(asked, shown);
            assert_eq!(asked.len(), 6);
            viewer.tx.close();

            let pad = Limits { keyboard: false, mouse: false, controller: true };
            let key = host.tx.hybrid.clone().unwrap().one_time_key(pad, Duration::from_secs(60));
            let link = invite_with_key(&full, &key).unwrap();
            let mut guest = start_client_session(config(false), link).await.unwrap();
            connected(&mut guest).await;
            loop {
                if let NetworkEvent::PlayerPresence(presence) = host.event_rx.recv().await.unwrap() {
                    assert_eq!(presence.limits, Some(pad));
                    break;
                }
            }
            host.tx.close();
        })
        .await
        .unwrap();
    }

    #[test]
    fn av1_goes_first_unless_the_viewer_or_the_link_says_no() {
        use VideoCodec::{Av1, H264, Hevc};
        assert_eq!(supported_codecs(vec![Av1, Hevc, H264], true), [Av1, Hevc, H264]);
        assert_eq!(supported_codecs(vec![Hevc, H264, Av1], true), [Hevc, H264, Av1]);
        assert_eq!(supported_codecs(vec![Av1, H264], true), [Av1, H264]);
        assert_eq!(supported_codecs(vec![Av1, Hevc, H264], false), [Hevc, H264]);
    }

    #[test]
    fn close_reasons_stay_short_and_on_one_line() {
        let long = anyhow::anyhow!("{}\nsecond line", "é".repeat(200));
        let text = close_text(&long);
        assert!(text.len() <= 160);
        assert!(!text.contains('\n'));
        assert_eq!(close_text(&anyhow::anyhow!("Viewer stopped responding")), "Viewer stopped responding");
    }
    use crate::network::{
        SessionHandle, TransportProtocol, start_client_session, start_host_session,
    };

    #[test]
    fn probes_measure_the_round_trip_and_see_a_queue_before_the_answer() {
        let mut probes = Probes::default();
        assert_eq!(probes.rtt(Instant::now()), None);
        let stamp = probes.stamp();
        assert_ne!(stamp, 0, "0 is what hosts before 7.0 send");
        probes.answer(stamp);
        let (rtt, _) = probes.fresh.take().unwrap();
        assert!(rtt < Duration::from_millis(50));
        // One lost probe is no queue.
        probes.stamp();
        let later = Instant::now() + Duration::from_secs(1);
        assert!(probes.rtt(later).unwrap() < Duration::from_millis(50));
        // Two in a row without an answer: the wait itself is the round trip so far.
        probes.stamp();
        assert!(probes.rtt(later).unwrap() >= Duration::from_millis(900));
        // A later answer settles the lost ones too.
        let last = probes.stamp();
        probes.answer(last);
        assert!(probes.waiting.is_empty());
        // Stamps from a peer's own clock, or garbage, are ignored.
        probes.answer(u64::MAX);
        assert!(probes.fresh.is_some_and(|(rtt, _)| rtt < Duration::from_millis(50)));
    }

    #[test]
    fn telemetry_from_older_viewers_still_decodes() {
        let old = br#"{"type":"telemetry_feedback","rtt_ms":12.0,"loss_pct":0.0,"frames_received":1,"frames_dropped":0,"fec_recovered":0,"target_bitrate_bps":0}"#;
        let mut packet = vec![ChannelId::Control as u8];
        packet.extend_from_slice(old);
        assert!(matches!(
            ControlMessage::decode_datagram(&packet).unwrap(),
            ControlMessage::TelemetryFeedback { received_bps: 0, .. }
        ));
    }

    #[test]
    fn min_rtt_follows_a_lasting_base_rtt_rise_after_the_window() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        let (mut min, mut window) = (None, None);
        track_min_rtt(&mut min, &mut window, ms(18), start);
        track_min_rtt(&mut min, &mut window, ms(50), start + ms(200));
        assert_eq!(min, Some(ms(18)));
        // The first window still held the old path; the second holds only the new one.
        track_min_rtt(&mut min, &mut window, ms(50), start + RTT_WINDOW);
        track_min_rtt(&mut min, &mut window, ms(52), start + RTT_WINDOW * 2);
        assert_eq!(min, Some(ms(50)));
    }

    #[test]
    fn a_queue_from_the_first_keyframe_is_seen_when_the_base_comes_from_setup() {
        // A 1 Mbps relay: the first keyframe takes about 3 s to leave, and the first probe
        // waits behind it. The relay's round trip at setup was 150 ms.
        let ms = Duration::from_millis;
        let start = Instant::now();
        let report = |min: Option<Duration>, rtt| {
            let base = min.unwrap_or(rtt);
            LinkReport { rtt, base_rtt: base, received_bps: Some(1_100_000), sent_bps: Some(1_200_000) }
        };
        let (mut unseeded, mut window) = (None, None);
        let (mut seeded, mut seeded_window) = (Some(ms(150)), None);
        for tick in 1..=50u64 {
            let now = start + ms(200 * tick);
            track_min_rtt(&mut unseeded, &mut window, ms(3_200), now);
            track_min_rtt(&mut seeded, &mut seeded_window, ms(3_200), now);
        }
        // Before: the queue became the base, so the link looked clean and the rate stayed up.
        assert!(!report(unseeded, ms(3_200)).congested(None));
        // After: the queue is seen, so the rate comes down until it empties.
        assert!(report(seeded, ms(3_200)).congested(None));
    }

    #[test]
    fn a_standing_queue_does_not_become_the_base_rtt() {
        let start = Instant::now();
        let (mut min, mut window) = (None, None);
        track_min_rtt(&mut min, &mut window, Duration::from_millis(50), start);
        // A minute on a link slower than the lowest bitrate: the queue never drains.
        for tick in 1..=300u64 {
            track_min_rtt(&mut min, &mut window, Duration::from_secs(2), start + Duration::from_millis(200 * tick));
        }
        assert!(min.unwrap() < Duration::from_secs(1), "a 2 s queue reads as a healthy link: {min:?}");
    }

    #[test]
    fn a_relay_queue_that_never_drains_is_still_a_queue_ten_minutes_later() {
        // The 7.2.1 relay session: a 150 ms relay holding 3.4 s of video. The base crept up
        // 100 ms every 10 s, so after five minutes the queue read as the link's normal round
        // trip, the rate went back to 25 Mbps and the picture ran at 2 fps.
        let ms = Duration::from_millis;
        let start = Instant::now();
        let (mut min, mut window) = (Some(ms(150)), None);
        for tick in 1..=3_000u64 {
            track_min_rtt(&mut min, &mut window, ms(3_400), start + ms(200 * tick));
        }
        let base = min.unwrap();
        assert!(base <= ms(450), "the base crept to {base:?}");
        let report = LinkReport { rtt: ms(3_400), base_rtt: base, received_bps: Some(900_000), sent_bps: Some(1_000_000) };
        assert!(report.congested(None));
    }

    fn config(relay_only: bool) -> NetworkConfig {
        NetworkConfig {
            protocol: TransportProtocol::Auto,
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            enable_stun: false,
            relay_only,
            max_bitrate_bps: 24_000_000,
            upload_budget_bps: Some(24_000_000),
            ..Default::default()
        }
    }

    async fn invite(host: &mut SessionHandle) -> String {
        loop {
            if let NetworkEvent::InviteReady { invite_uri, .. } =
                host.event_rx.recv().await.unwrap()
            {
                return invite_uri;
            }
        }
    }

    async fn connected(viewer: &mut SessionHandle) {
        loop {
            match viewer.event_rx.recv().await.unwrap() {
                NetworkEvent::PhaseChanged(ConnectionPhase::Connected) => return,
                NetworkEvent::PhaseChanged(ConnectionPhase::Failed) => panic!(
                    "{}",
                    viewer.telemetry.lock().await.last_error.as_ref().unwrap()
                ),
                _ => {}
            }
        }
    }

    fn frame(id: u32) -> OutboundVideoFrame {
        OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(0, 1920, 1080),
            codec: VideoCodec::H264,
            frame_id: id,
            timestamp_us: u64::from(id) * 16_667,
            captured_at: Instant::now(),
            fps: 60,
            is_keyframe: true,
            payload: Bytes::from_static(&[0, 0, 0, 1, 0x65, 0x88, 0x80, 0x00]),
        }
    }

    use crate::telemetry::FrameTelemetry;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires VMAX_TEST_REGIONAL_URL and VMAX_REGIONAL_HOST_TOKEN for a local regional server"]
    async fn regional_room_code_connects_over_raw_udp_and_webrtc() {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .with_test_writer()
            .try_init();
        tokio::time::timeout(Duration::from_secs(35), async {
            let mut cfg = config(false);
            cfg.signaling_url = std::env::var("VMAX_TEST_REGIONAL_URL").unwrap();
            let mut host = start_host_session(cfg.clone()).await.unwrap();
            let full_invite = invite(&mut host).await;
            let code = host.telemetry.lock().await.room_code.clone().unwrap();
            assert!(regional::is_code(&code));
            let looked_up = regional::lookup(&regional::endpoint(&cfg.signaling_url).unwrap(), &code)
                .await
                .unwrap();
            assert!(!looked_up.contains("key="));
            let approver = host.tx.hybrid.clone().unwrap();
            tokio::spawn(async move {
                while !approver.answer_join(true) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
            let mut raw = start_client_session(cfg.clone(), code).await.unwrap();
            connected(&mut raw).await;
            assert!(matches!(
                raw.telemetry.lock().await.connection_path,
                Some(ConnectionPath::LanRawUdp)
            ));
            let rtc_cfg = NetworkConfig {
                bind_addr: "[::1]:0".parse().unwrap(),
                signaling_url: NetworkConfig::default().signaling_url,
                ..cfg
            };
            let mut rtc = start_client_session(rtc_cfg, full_invite).await.unwrap();
            connected(&mut rtc).await;
            assert!(matches!(
                rtc.telemetry.lock().await.connection_path,
                Some(ConnectionPath::DirectLan | ConnectionPath::DirectInternet | ConnectionPath::Relay | ConnectionPath::Turn)
            ));
            while host.telemetry.lock().await.active_players != 2 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            host.tx.video_tx.publish(frame(1)).unwrap();
            for viewer in [&mut raw, &mut rtc] {
                loop {
                    let event = viewer.event_rx.recv().await.unwrap();
                    if let NetworkEvent::VideoFrameReceived(unit) = event {
                        assert_eq!(unit.frame_id, 1);
                        break;
                    }
                    assert!(!matches!(
                        event,
                        NetworkEvent::PhaseChanged(ConnectionPhase::Failed)
                    ));
                }
            }
            host.tx.close();
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn auto_room_fans_out_to_four_mixed_viewers_and_reuses_a_slot() {
        tokio::time::timeout(Duration::from_secs(55), async {
            let cfg = config(false);
            let mut host = start_host_session(cfg.clone()).await.unwrap();
            let code = invite(&mut host).await;
            let mut viewers = Vec::new();
            let ipv6 = !crate::stun::no_ipv6("[::1]:0", "the fourth viewer connects directly, not over WebRTC");
            for index in 0..4 {
                let mut viewer_config = cfg.clone();
                if index == 3 && ipv6 {
                    viewer_config.bind_addr = "[::1]:0".parse().unwrap();
                }
                let mut viewer = start_client_session(viewer_config, code.clone())
                    .await
                    .unwrap();
                connected(&mut viewer).await;
                let snapshot = viewer.telemetry.lock().await;
                assert_eq!(snapshot.player_slot, Some(index));
                assert_eq!(
                    matches!(snapshot.connection_path, Some(ConnectionPath::LanRawUdp)),
                    index < 3 || !ipv6
                );
                drop(snapshot);
                viewers.push(viewer);
            }
            while host.telemetry.lock().await.active_players != 4 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(host.telemetry.lock().await.target_bitrate_bps, 6_000_000);
            let extra = start_client_session(cfg.clone(), code.clone())
                .await
                .unwrap();
            assert_eq!(
                extra.join_handle.await.unwrap().unwrap_err().to_string(),
                "Host is full (4/4)"
            );
            host.tx.video_tx.publish(frame(1)).unwrap();
            for viewer in &mut viewers {
                loop {
                    if let NetworkEvent::VideoFrameReceived(unit) =
                        viewer.event_rx.recv().await.unwrap()
                    {
                        assert_eq!(unit.frame_id, 1);
                        assert_eq!(unit.meta.width, 1920);
                        assert!(unit.is_keyframe);
                        break;
                    }
                }
            }
            // Viewers that say so get compressed sound on every kind of link, older ones plain.
            for index in [0, 3] {
                viewers[index].tx.control_tx.try_send(ControlMessage::ClientCapabilities {
                    preferred_codecs: vec![VideoCodec::H264], display: None, display_switch: false, name: None, sound: sound::OPUS_COPIES,
                }).unwrap();
            }
            let microphone = host.tx.audio_tx.clone();
            let playing = tokio::spawn(async move {
                for seq in 0.. {
                    let header = crate::protocol::AudioPacketHeader { codec: crate::protocol::AudioCodec::PcmI16 as u8, flags: 0, channels: 2, seq, timestamp_us: u64::from(seq) * 5_000 };
                    let _ = microphone.send(AudioPacket { header, payload: Bytes::from(vec![0; 960]) }).await;
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            });
            for (index, codec) in [(0, crate::protocol::AudioCodec::Opus), (1, crate::protocol::AudioCodec::PcmI16), (3, crate::protocol::AudioCodec::Opus)] {
                let (mut run, mut last) = (0, None);
                while run < 20 {
                    if let NetworkEvent::AudioPacketReceived(packet) = viewers[index].event_rx.recv().await.unwrap() {
                        let follows = last.is_some_and(|last: u32| last + 1 == packet.header.seq);
                        run = if follows && packet.header.codec == codec as u8 { run + 1 } else { 0 };
                        last = Some(packet.header.seq);
                    }
                }
            }
            playing.abort();
            viewers[2]
                .tx
                .input_tx
                .send(InputPacket {
                    seq: 1,
                    client_ts_us: 0,
                    event: crate::protocol::InputEvent::GamepadState {
                        index: 0,
                        buttons: 1,
                        left_trigger: 0,
                        right_trigger: 0,
                        left_x: 0,
                        left_y: 0,
                        right_x: 0,
                        right_y: 0,
                    },
                })
                .await
                .unwrap();
            loop {
                if let NetworkEvent::PlayerInput { slot, packet } =
                    host.event_rx.recv().await.unwrap()
                {
                    assert_eq!(slot, 2);
                    assert_eq!(packet.seq, 1);
                    break;
                }
            }
            let viewer = viewers.remove(2);
            viewer.tx.close();
            let _ = viewer.join_handle.await.unwrap();
            // Without a goodbye the host only notices after its 10 s idle limit.
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if let NetworkEvent::PlayerPresence(PlayerPresence {
                        slot: 2,
                        joined: false,
                        ..
                    }) = host.event_rx.recv().await.unwrap()
                    {
                        break;
                    }
                }
            })
            .await
            .expect("the host should free a seat as soon as its viewer leaves");
            let mut reconnect = start_client_session(cfg, code).await.unwrap();
            connected(&mut reconnect).await;
            assert_eq!(reconnect.telemetry.lock().await.player_slot, Some(2));
            host.tx.close();
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn strict_mode_refuses_the_third_h264_viewer_on_a_thirty_megabit_uplink() {
        tokio::time::timeout(Duration::from_secs(30), async {
            let mut cfg = config(false);
            cfg.strict_upload_bps = Some(24_000_000);
            cfg.host_codec = Some(VideoCodec::H264);
            let mut host = start_host_session(cfg.clone()).await.unwrap();
            let code = invite(&mut host).await;
            let mut first = start_client_session(cfg.clone(), code.clone())
                .await
                .unwrap();
            let mut second = start_client_session(cfg.clone(), code.clone())
                .await
                .unwrap();
            tokio::join!(connected(&mut first), connected(&mut second));
            let third = start_client_session(cfg, code).await.unwrap();
            assert_eq!(
                third.join_handle.await.unwrap().unwrap_err().to_string(),
                crate::network::BANDWIDTH_FULL
            );
            host.tx.close();
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn auto_room_falls_back_to_encrypted_webrtc_and_delivers_an_access_unit() {
        // Only an IPv6 loopback viewer can't reach the host's IPv4 loopback socket directly.
        if crate::stun::no_ipv6("[::1]:0", "skipping auto_room_falls_back_to_encrypted_webrtc_and_delivers_an_access_unit") {
            return;
        }
        tokio::time::timeout(Duration::from_secs(30), async {
            let cfg = config(false);
            let mut host = start_host_session(cfg.clone()).await.unwrap();
            let viewer_config = NetworkConfig {
                bind_addr: "[::1]:0".parse().unwrap(),
                ..cfg
            };
            let mut viewer = start_client_session(viewer_config, invite(&mut host).await)
                .await
                .unwrap();
            connected(&mut viewer).await;
            while host.telemetry.lock().await.active_players != 1 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let mut video = frame(1);
            let mut payload = video.payload.to_vec();
            payload.resize(24_000, 0x55);
            video.payload = Bytes::from(payload);
            let expected = video.payload.clone();
            host.tx.video_tx.publish(video).unwrap();
            loop {
                match viewer.event_rx.recv().await.unwrap() {
                    NetworkEvent::VideoFrameReceived(unit) => {
                        assert_eq!(unit.frame_id, 1);
                        assert_eq!(unit.meta.width, 1920);
                        assert_eq!(unit.payload, expected);
                        break;
                    }
                    NetworkEvent::PhaseChanged(ConnectionPhase::Failed) => {
                        panic!("{:?}", viewer.telemetry.lock().await.last_error)
                    }
                    _ => {}
                }
            }
            host.tx.close();
        })
        .await
        .unwrap();
    }
}
