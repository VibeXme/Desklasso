use anyhow::{Result, bail, ensure};
use bytes::{BufMut, Bytes, BytesMut};
use iroh::endpoint::Connection;
use reed_solomon_erasure::galois_8::ReedSolomon;
use ring::aead;
use rusty_enet::{EventNoRef, Host, HostSettings, MTU_MAX, Packet, PacketReceived, PeerID, Socket};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    net::SocketAddr,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    net::UdpSocket,
    sync::{Notify, oneshot},
};

use super::{INPUT_COPIES, Incoming, Path, StreamTransport, rtc::CARRIER_DATAGRAM_BUFFER};
use crate::{
    network::{ConnectionPath, OutboundVideoFrame},
    presenter::SMOOTHEST,
    protocol::{ChannelId, ControlMessage, InputPacket, MAX_NACK_CHUNKS, ReassembledFrame, VideoNack},
    stun::socket_target,
    telemetry::{FrameTelemetry, TELEMETRY_LEN},
};

const ENET: u8 = 0xfe;
const HEADER: usize = 12;
const BODY: usize = 1160 - HEADER - 24; // ciphertext and sequence number fit in one datagram
const FRAME_INFO: usize = 1 + 8 + 4 + TELEMETRY_LEN;
const GROUP: usize = 16;
/// Most repair packets per group. Viewers before 7.14 ignore those beyond `COMMON_PARITY`.
const MAX_PARITY: usize = 8;
/// Most repair packets per group for any viewer since 6.3.4.
const COMMON_PARITY: usize = 4;
/// Set in a packet's frame size when its groups have the repair of [`Repair::Deep`].
const DEEP: u16 = 0x8000;
/// Groups whose packets are mixed on the wire, so a burst of loss is shared between them.
const INTERLEAVE: usize = 4;
/// How long a link that needed a resend keeps getting `COMMON_PARITY`.
const LOSSY_FOR: Duration = Duration::from_secs(10);
/// Loss the viewer reports (in percent) that gives every group `COMMON_PARITY` at once.
const REPORTED_LOSS_PCT: f64 = 0.5;
/// Steady radio loss (in percent) from which `COMMON_PARITY` is too little.
pub(crate) const DEEP_LOSS_PCT: f64 = 1.0;
const MAX_SHARDS: usize = 4096;
/// ENet repeats a lost greeting after 0.5, 1.5 and 3.5 s.
const START_LIMIT: Duration = Duration::from_secs(5);
const KEYFRAME_AGE: Duration = Duration::from_secs(5);
const KEYFRAME_PACING_MARGIN: Duration = Duration::from_millis(350);
// This is a recovery cutoff, not a playout buffer. Complete frames are
// handed off immediately. Allow a scheduling hiccup to finish a reference.
const DELTA_AGE: Duration = Duration::from_millis(60);
// Nothing after the newest frame has arrived yet, so a silent radio delays it rather than losing it.
const NEWEST_AGE: Duration = Duration::from_millis(250);
/// Sound waiting on its own connection: about a sixth of a second.
const SOUND_WAITING: usize = 8 * 1024;
const TICK: Duration = Duration::from_millis(3);
// Batch sub-millisecond packet slots into one wake while bounding the burst.
const VIDEO_PACING_WINDOW: Duration = Duration::from_millis(2);
const MAX_PACED_BATCH: usize = 64;
const LAN_DELTA_WIRE_RATE: u32 = 160_000_000;
const VIDEO_RECEIVE_BUFFER: usize = 8 * 1024 * 1024;
// Windows fills this whenever the local link is slower than the stream, and every byte in it is
// delay: 8 MiB held seconds of video. Full means WouldBlock, so late frames expire instead.
const VIDEO_SEND_BUFFER: usize = 256 * 1024;
// A full send buffer must not hold up the session loop; the datagram then counts as lost.
const SEND_WAIT: Duration = Duration::from_millis(20);
const RECEIVE_DRAIN_LIMIT: usize = 32;
const RECEIVE_RING_CAPACITY: usize = 2048;
// Frames encoded while a large one paces wait here; the room's watch keeps only the newest.
const VIDEO_QUEUE: usize = 12;

// Second byte of a video packet. Viewers before 6.3.4 only check for 1.
const KEYFRAME: u8 = 1;
const DELTA_WITH_RESENDS: u8 = 2;
/// A packet overtaken by a later one for this long is lost, not reordered.
const REORDER: Duration = Duration::from_millis(4);
/// Wi-Fi loses the request or its answer as easily as the packet itself, and the next try is
/// a round trip away, so a small request is repeated this soon.
const ECHO: Duration = Duration::from_millis(8);
/// Nothing overtakes the last packets of a frame on a still screen, so silence counts too.
const SILENCE: Duration = Duration::from_millis(25);
/// Beyond this a resend is no faster than a new keyframe.
const MAX_RESEND_RTT: Duration = Duration::from_millis(250);
const MAX_HOLD: Duration = Duration::from_millis(300);
/// More whole frames than this cost more to resend than the keyframe that replaces them.
const MAX_LOST_FRAMES: u32 = 3;
/// The same two limits for a viewer that chose [`SMOOTHEST`]: its playout buffer hides the wait.
const SMOOTHEST_HOLD: Duration = Duration::from_millis(200);
const SMOOTHEST_LOST_FRAMES: u32 = 8;
const MAX_HELD_FRAMES: usize = 40; // the viewer's decoder queue
/// Packets kept for resending: 3 s at 12 Mbps, 0.7 s at 50 Mbps.
const RESEND_HISTORY: usize = 4096;
const MAX_QUEUED_RESENDS: usize = 512;

struct Datagram {
    from: SocketAddr,
    bytes: [u8; 1500],
    len: usize,
}

struct ReceiveRing {
    packets: concurrent_queue::ConcurrentQueue<Datagram>,
    ready: Notify,
    drops: AtomicU64,
}

impl ReceiveRing {
    fn spawn(socket: &UdpSocket) -> io::Result<(Arc<Self>, oneshot::Sender<()>)> {
        let ring = Arc::new(Self {
            packets: concurrent_queue::ConcurrentQueue::bounded(RECEIVE_RING_CAPACITY),
            ready: Notify::new(),
            drops: AtomicU64::new(0),
        });
        let (stop, mut stopped) = oneshot::channel();
        let socket: std::net::UdpSocket = socket2::SockRef::from(socket).try_clone()?.into();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let worker_ring = Arc::clone(&ring);
        std::thread::Builder::new().name("vmax-udp-recv".into()).spawn(move || {
            prioritize_receive_thread();
            runtime.block_on(async {
                let Ok(socket) = UdpSocket::from_std(socket) else { return };
                loop {
                    let mut bytes = [0; 1500];
                    let result = tokio::select! {
                        biased;
                        _ = &mut stopped => break,
                        result = socket.recv_from(&mut bytes) => result,
                    };
                    match result {
                        Ok((len, from)) => {
                            if worker_ring.packets.push(Datagram { from, bytes, len }).is_err() {
                                worker_ring.drops.fetch_add(1, Ordering::Relaxed);
                            }
                            worker_ring.ready.notify_one();
                        }
                        Err(error) if transient_socket_error(&error) => continue,
                        // The network is gone for a moment; ENet ends a lasting outage.
                        Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                    }
                }
            });
            worker_ring.packets.close();
            worker_ring.ready.notify_one();
        })?;
        Ok((ring, stop))
    }

    async fn wait(&self) {
        if self.packets.is_empty() && !self.packets.is_closed() {
            self.ready.notified().await;
        }
    }
}

fn transient_socket_error(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset)
}

fn prioritize_receive_thread() {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    #[cfg(target_os = "android")]
    unsafe {
        let _ = libc::setpriority(libc::PRIO_PROCESS, 0, -4);
    }
    #[cfg(target_os = "linux")]
    crate::priority_linux::raise_current_thread(crate::priority_linux::ABOVE_NORMAL);
}

pub(super) struct RawLink {
    socket: UdpSocket,
    receive: Arc<ReceiveRing>,
    _stop_receive: oneshot::Sender<()>,
    /// The peer's first address. ENet knows it by this one for the whole session.
    peer_addr: SocketAddr,
    /// Where the peer's newest packet came from. A phone that moves from Wi-Fi to 5G, or a
    /// router that picks another port, changes it, and the stream follows.
    /// The socket stays unconnected: the system then picks the network for every packet.
    route: SocketAddr,
    enet: Host<EnetSocket>,
    peer: Option<PeerID>,
    cipher: Cipher,
    /// Sound and voices go over the connection that set this link up, where no video waits
    /// before them. `None` with a peer before 8.6.
    sound: Option<Connection>,
    input: VecDeque<Incoming>,
    /// Copies of sent ENet datagrams; ENet drops the ones that were not needed.
    copies: Vec<(Instant, Bytes)>,
    video: VecDeque<Pending>,
    next_video_slot: Instant,
    assembly: BTreeMap<u32, Assembly>,
    packets: u64,
    received_video_bytes: u64,
    sent_packets: u64,
    missing_packets: u64,
    traffic_class: Option<u32>,
    last_completed: Option<u32>,
    loss: f64,
    remote_loss: Option<f64>,
    /// Steady loss (in percent) that sending less does not lower.
    radio_loss: f64,
    /// Host: sent packets by frame, and the ones a viewer asked for again.
    history: VecDeque<(u32, Vec<Bytes>)>,
    history_packets: usize,
    /// When each was asked for: a viewer gives up on a frame after `MAX_HOLD`.
    resend: VecDeque<(Instant, Bytes)>,
    spacing: Duration,
    lossy_until: Option<Instant>,
    /// Both ends split frames into evenly sized repair groups (7.0.9 and later).
    balanced_groups: bool,
    /// Host: the viewer understands [`Repair::Deep`] (7.14 and later).
    deep_repair: bool,
    /// Viewer: whether the host answers resend requests; unknown until its first delta.
    host_resends: Option<bool>,
    /// A reference is gone for good: nothing is worth repairing until the next keyframe.
    broken: bool,
    /// The furthest `(frame, block of INTERLEAVE groups)` seen, and when any video last arrived.
    front: Option<(u32, usize)>,
    last_video: Instant,
}

struct Pending {
    id: u32,
    shards: std::vec::IntoIter<Bytes>,
    next: Instant,
    deadline: Instant,
    age: Duration,
    spacing: Duration,
    keyframe: bool,
    blocked_until: Instant,
}

impl RawLink {
    /// A host's and a viewer's end inside this computer, for the benchmark and the tests.
    #[cfg(any(test, target_os = "windows", target_os = "linux"))]
    pub(super) async fn local_pair() -> Result<(Self, Self)> {
        let sender = UdpSocket::bind("127.0.0.1:0").await?;
        let receiver = UdpSocket::bind("127.0.0.1:0").await?;
        let sender_addr = sender.local_addr()?;
        let receiver_addr = receiver.local_addr()?;
        tokio::try_join!(
            Self::new(sender, receiver_addr, [1; 32], [2; 32], true),
            Self::new(receiver, sender_addr, [2; 32], [1; 32], false),
        )
    }

    pub(super) async fn new(
        socket: UdpSocket,
        peer_addr: SocketAddr,
        send_key: [u8; 32],
        recv_key: [u8; 32],
        host: bool,
    ) -> Result<Self> {
        // Keep several paced batches in the kernel if the receiver is
        // briefly descheduled. Reassembly still enforces its frame deadline.
        let sock = socket2::SockRef::from(&socket);
        let _ = sock.set_recv_buffer_size(VIDEO_RECEIVE_BUFFER);
        let _ = sock.set_send_buffer_size(VIDEO_SEND_BUFFER);
        let route = socket_target(peer_addr, socket.local_addr()?.is_ipv6());
        let mut enet = Host::new(
            EnetSocket::default(),
            HostSettings {
                peer_limit: 1,
                channel_limit: 2,
                ..Default::default()
            },
        )
        .map_err(|e| anyhow::anyhow!("ENet setup: {e:?}"))?;
        enet.set_mtu(1136)
            .map_err(|e| anyhow::anyhow!("Invalid ENet datagram MTU: {e:?}"))?;
        if !host {
            enet.connect(peer_addr, 2, 0)
                .map_err(|e| anyhow::anyhow!("ENet connect: {e:?}"))?;
        }
        let (receive, stop_receive) = ReceiveRing::spawn(&socket)?;
        let mut link = Self {
            socket,
            receive,
            _stop_receive: stop_receive,
            peer_addr,
            route,
            enet,
            peer: None,
            cipher: Cipher::new(send_key, recv_key)?,
            sound: None,
            input: VecDeque::new(),
            copies: Vec::new(),
            video: VecDeque::new(),
            next_video_slot: Instant::now(),
            assembly: BTreeMap::new(),
            packets: 0,
            received_video_bytes: 0,
            sent_packets: 0,
            missing_packets: 0,
            traffic_class: None,
            last_completed: None,
            loss: 0.0,
            remote_loss: None,
            radio_loss: 0.0,
            history: VecDeque::new(),
            history_packets: 0,
            resend: VecDeque::new(),
            spacing: Duration::from_millis(1),
            lossy_until: None,
            balanced_groups: false,
            deep_repair: false,
            host_resends: None,
            broken: true,
            front: None,
            last_video: Instant::now(),
        };
        tokio::time::timeout(START_LIMIT, async {
            while link.peer.is_none() {
                link.pump().await?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        Ok(link)
    }

    /// Keeps answering the peer until `done`. The peer repeats its greeting when our answer to it
    /// was lost, and gives this link up when nobody listens.
    pub(super) async fn answer_until<T>(&mut self, done: impl Future<Output = T>) -> T {
        tokio::pin!(done);
        // With something received the peer is past its greeting, and `pump` would not wait.
        while self.input.is_empty() {
            tokio::select! {
                biased;
                done = &mut done => return done,
                pumped = self.pump() => if pumped.is_err() { break },
            }
        }
        done.await
    }

    async fn packet(&mut self, bytes: &[u8]) -> Result<()> {
        let sealed = self.seal_packet(bytes)?;
        // A failed send is a lost datagram: Wi-Fi can drop for a second. ENet ends a lasting outage.
        let _ = tokio::time::timeout(SEND_WAIT, self.socket.send_to(&sealed, self.route)).await;
        Ok(())
    }

    fn seal_packet(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        use crate::wan_transport::{DSCP_AF41, DSCP_EF, mark_traffic_class};
        let class = if bytes.first() == Some(&(ChannelId::Video as u8)) {
            DSCP_AF41
        } else {
            DSCP_EF
        };
        if self.traffic_class != Some(class) {
            mark_traffic_class(&socket2::SockRef::from(&self.socket), class);
            self.traffic_class = Some(class);
        }
        self.cipher.seal(bytes)
    }

    /// Sends requested packets ahead of new video, inside the same pacing budget.
    fn send_due_resends(&mut self) -> Result<()> {
        while let Some((asked, packet)) = self.resend.front().cloned() {
            let now = Instant::now();
            if now.duration_since(asked) >= MAX_HOLD {
                self.resend.pop_front();
                continue;
            }
            if self.next_video_slot > now + VIDEO_PACING_WINDOW {
                break;
            }
            let sealed = self.seal_packet(&packet)?;
            match self.socket.try_send_to(&sealed, self.route) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    self.next_video_slot = now + Duration::from_millis(1);
                    break;
                }
                Ok(_) => self.sent_packets += 1,
                Err(_) => {} // lost, as in packet()
            }
            self.resend.pop_front();
            self.next_video_slot = self.next_video_slot.max(now) + self.spacing;
            if let Some(video) = self.video.front_mut() {
                video.next = video.next.max(self.next_video_slot);
                video.deadline += self.spacing;
            }
        }
        Ok(())
    }

    /// Whether every group gets `COMMON_PARITY` repair packets. A resend costs a round trip
    /// (40 to 80 ms on 5G), past the frame's deadline, while a repair packet fixes a loss as
    /// soon as it arrives. So the extra repair starts as soon as the viewer reports loss,
    /// not only after the first frame that already needed a resend.
    fn lossy(&self) -> bool {
        self.lossy_until.is_some_and(|until| Instant::now() < until)
            || self.remote_loss.is_some_and(|loss| loss >= REPORTED_LOSS_PCT)
    }

    fn repair_level(&self) -> Repair {
        if self.deep_repair && self.balanced_groups && self.radio_loss >= DEEP_LOSS_PCT {
            Repair::Deep
        } else if self.lossy() {
            Repair::Lossy
        } else {
            Repair::Light
        }
    }

    fn queue_resend(&mut self, nack: &VideoNack) {
        let Some((_, sent)) = self.history.iter().rev().find(|(id, _)| u64::from(*id) == nack.frame_id) else {
            return;
        };
        self.lossy_until = Some(Instant::now() + LOSSY_FOR);
        let room = MAX_QUEUED_RESENDS.saturating_sub(self.resend.len());
        let wanted = |packet: &&Bytes| {
            let number = |at: usize| u16::from_be_bytes([packet[at], packet[at + 1]]);
            nack.chunks.is_empty()
                || usize::from(number(8)) < GROUP && nack.chunks.contains(&(number(6) * GROUP as u16 + number(8)))
        };
        let now = Instant::now();
        self.resend.extend(sent.iter().filter(wanted).take(room).map(|packet| (now, packet.clone())));
    }

    fn remember(&mut self, frame: u32, shard: Bytes) {
        match self.history.back_mut() {
            Some((id, sent)) if *id == frame => sent.push(shard),
            _ => self.history.push_back((frame, vec![shard])),
        }
        self.history_packets += 1;
        // The frame being sent stays, however large it is.
        while self.history_packets > RESEND_HISTORY && self.history.len() > 1 {
            self.history_packets -= self.history.pop_front().map_or(0, |(_, sent)| sent.len());
        }
    }

    fn send_due_video(&mut self) -> Result<()> {
        self.send_due_resends()?;
        let now = Instant::now();
        let horizon = now + VIDEO_PACING_WINDOW;
        for _ in 0..MAX_PACED_BATCH {
            let now = Instant::now();
            let Some(video) = self
                .video
                .front()
                .filter(|video| video.next <= horizon && video.blocked_until <= now)
            else {
                break;
            };
            if now >= video.deadline {
                // Deltas queued behind the expired frame reference it; a queued keyframe does not.
                self.video.pop_front();
                while self.video.front().is_some_and(|next| !next.keyframe) {
                    self.video.pop_front();
                }
                if self.video.is_empty() {
                    self.input.push_back(Incoming::Keyframe);
                } else {
                    self.start_video();
                }
                break;
            }
            let shard = video.shards.as_slice()[0].clone();
            let sealed = self.seal_packet(&shard)?;
            let Some(video) = self.video.front_mut() else { break };
            match self.socket.try_send_to(&sealed, self.route) {
                Ok(_) => self.sent_packets += 1,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    video.blocked_until = now + Duration::from_millis(1);
                    break;
                }
                Err(_) => {} // lost, as in packet()
            }
            video.shards.next();
            let frame = video.id;
            // Carry the slot across timer overshoot. Per-batch, per-frame,
            // and deadline bounds cap catch-up without losing send capacity.
            video.next += video.spacing;
            self.next_video_slot = video.next;
            let finished = video.shards.len() == 0;
            self.remember(frame, shard);
            if finished {
                self.video.pop_front();
                self.start_video();
                self.input.push_back(Incoming::VideoReady);
                break;
            }
        }
        Ok(())
    }

    /// Starts the time budget and pacing schedule of the frame at the queue front.
    fn start_video(&mut self) {
        let now = Instant::now();
        let slot = self.next_video_slot;
        if let Some(video) = self.video.front_mut() {
            // Carry the pacing schedule across frames, including slots sent early.
            video.next = slot.max(now);
            // Charge only time in this frame's send slot to the network budget.
            video.deadline = now + video.age;
            video.blocked_until = now;
        }
    }

    async fn send_due_copies(&mut self) -> Result<()> {
        let now = Instant::now();
        while let Some(index) = self.copies.iter().position(|(due, _)| *due <= now) {
            let (_, packet) = self.copies.swap_remove(index);
            self.packet(&packet).await?;
        }
        Ok(())
    }

    async fn flush_enet(&mut self, copy: bool) -> Result<()> {
        self.enet.flush();
        while let Some(data) = self.enet.socket_mut().outgoing.pop_front() {
            let mut packet = BytesMut::with_capacity(data.len() + 1);
            packet.put_u8(ENET);
            packet.extend_from_slice(&data);
            self.packet(&packet).await?;
            if copy {
                let now = Instant::now();
                for delay in INPUT_COPIES {
                    let mut packet = packet.clone();
                    // ENet measures RTT from the echoed send time: move it to the copy's own.
                    if packet.len() >= 5 && packet[1] & 0x80 != 0 {
                        let sent = u16::from_be_bytes([packet[3], packet[4]]);
                        let sent = sent.wrapping_add(delay.as_millis() as u16);
                        packet[3..5].copy_from_slice(&sent.to_be_bytes());
                    }
                    self.copies.push((now + delay, packet.freeze()));
                }
            }
        }
        Ok(())
    }

    async fn pump(&mut self) -> Result<()> {
        self.send_due_video()?;
        for _ in 0..32 {
            match self.enet.service()?.map(|event| event.no_ref()) {
                Some(EventNoRef::Connect { peer, .. }) => {
                    // ENet's throttle drops almost all mouse motion for seconds whenever RTT rises.
                    self.enet.peer_mut(peer).set_throttle(5_000, 32, 0);
                    self.peer = Some(peer);
                }
                Some(EventNoRef::Disconnect { .. }) => bail!("ENet peer disconnected"),
                // pump() only runs on an empty queue and this loop is capped, so it stays bounded.
                Some(EventNoRef::Receive { packet, .. }) => {
                    self.input
                        .push_back(Incoming::Packet(Bytes::copy_from_slice(packet.data())));
                }
                None => break,
            }
        }
        // A greeting whose every try is lost costs the direct link.
        self.flush_enet(self.peer.is_none()).await?;
        self.send_due_copies().await?;
        if !self.input.is_empty() {
            return Ok(());
        }

        let mut next = self.video.front().map_or(Instant::now() + TICK, |video| {
            video.next.max(video.blocked_until).min(Instant::now() + TICK)
        });
        if !self.resend.is_empty() {
            next = next.min(self.next_video_slot);
        }
        let sound = async {
            match &self.sound {
                Some(sound) => sound.read_datagram().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            Ok(bytes) = sound => {
                if matches!(bytes.first().map(|tag| ChannelId::try_from(*tag)), Some(Ok(ChannelId::Audio | ChannelId::Voice))) {
                    self.input.push_back(Incoming::Packet(bytes));
                }
            }
            _ = tokio::time::sleep_until(next.into()) => {
                self.send_due_video()?;
            }
            _ = self.receive.wait() => {
                for _ in 0..RECEIVE_DRAIN_LIMIT {
                    let Ok(mut packet) = self.receive.packets.pop() else { break };
                    self.consume_datagram(packet.from, &mut packet.bytes[..packet.len])?;
                }
                ensure!(!self.receive.packets.is_closed(), "Raw UDP receive worker stopped");
            }
        }
        // What already arrived must not count as missing.
        if self.receive.packets.is_empty() {
            self.repair().await?;
        }
        Ok(())
    }

    /// Sends and hears sound and voices on `connection` from now on.
    pub(super) fn sound_apart(&mut self, connection: Connection) {
        self.sound = Some(connection);
    }

    /// False when this packet has to go with the video: the other connection only has a relay,
    /// which is slower than this link and may not be allowed, or more waits there already.
    fn send_apart(&self, packet: &Bytes) -> bool {
        self.sound.as_ref().is_some_and(|sound| {
            sound.paths().iter().any(|path| path.is_selected() && path.is_ip())
                && CARRIER_DATAGRAM_BUFFER.saturating_sub(sound.datagram_send_buffer_space()) < SOUND_WAITING
                && sound.send_datagram(packet.clone()).is_ok()
        })
    }

    /// Uses evenly sized repair groups, once both ends said they understand them.
    pub(super) fn balance_groups(&mut self, balanced: bool) {
        self.balanced_groups = balanced;
    }

    /// Lets a host send more repair than viewers before 7.14 can use.
    pub(super) fn allow_deep_repair(&mut self, deep: bool) {
        self.deep_repair = deep;
    }

    fn rtt(&self) -> Duration {
        self.peer.map(|peer| self.enet.peer(peer).round_trip_time()).unwrap_or_default()
    }

    /// Whether a frame with lost packets is worth waiting for.
    fn repairs(&self) -> bool {
        !self.broken && self.host_resends != Some(false) && self.rtt() <= MAX_RESEND_RTT
    }

    /// Asks for lost packets again, and gives up on frames that cannot be saved in time.
    async fn repair(&mut self) -> Result<()> {
        if self.assembly.is_empty() {
            return Ok(());
        }
        let newest = self.assembly.keys().next_back().copied();
        if !self.repairs() {
            let expired: Vec<_> = self.assembly.iter().filter(|&(&id, frame)| {
                let age = if Some(id) == newest { frame.age().max(NEWEST_AGE) } else { frame.age() };
                frame.started.elapsed() >= age
            }).map(|(&id, _)| id).collect();
            for id in expired {
                if let Some(frame) = self.assembly.remove(&id) {
                    self.note_abandoned(&frame);
                    self.broken = true;
                    self.input.push_back(Incoming::Keyframe);
                }
            }
            return Ok(());
        }
        let now = Instant::now();
        let rtt = self.rtt();
        // Time for two attempts, or one when the round trip is long.
        let least = if SMOOTHEST.load(Ordering::Relaxed) { SMOOTHEST_HOLD } else { DELTA_AGE };
        let hold = (rtt * 5 / 2 + Duration::from_millis(40)).clamp(least, MAX_HOLD);
        let retry = rtt * 5 / 4 + Duration::from_millis(10);
        if self.last_video.elapsed() >= SILENCE
            && let Some((frame, block)) = self.front
            && let Some(frame) = self.assembly.get_mut(&frame)
        {
            frame.overtake((block + 2) * INTERLEAVE, now);
        }
        let late = self.assembly.iter().find(|&(&id, frame)| {
            let waited = if Some(id) == newest { NEWEST_AGE } else { Duration::ZERO };
            !frame.finished()
                && (frame.lost_for(now) >= hold && frame.started.elapsed() >= waited
                    || frame.started.elapsed() >= KEYFRAME_AGE)
        }).map(|(&id, _)| id);
        if let Some(id) = late {
            self.give_up(id);
        }
        let mut requests = vec![];
        for (&id, frame) in &mut self.assembly {
            let frame_id = u64::from(id);
            if let Some(chunks) = frame.request(now, retry) {
                if chunks.is_empty() {
                    requests.push(VideoNack { frame_id, chunks });
                } else {
                    requests.extend(chunks.chunks(MAX_NACK_CHUNKS).map(|chunks| VideoNack { frame_id, chunks: chunks.to_vec() }));
                }
            }
        }
        for request in requests {
            self.packet(&request.encode_datagram()).await?;
        }
        Ok(())
    }

    /// Drops an unrepairable frame and the ones that need it, up to the next keyframe.
    fn give_up(&mut self, lost: u32) {
        let keyframe = self.assembly.range(lost.saturating_add(1)..).find(|(_, frame)| frame.keyframe).map(|(&id, _)| id);
        let rest = keyframe.map(|id| self.assembly.split_off(&id)).unwrap_or_default();
        let dropped = std::mem::replace(&mut self.assembly, rest);
        for (id, frame) in dropped {
            // Its late packets must not start the frame again.
            self.last_completed = Some(id);
            self.note_abandoned(&frame);
        }
        if keyframe.is_none() {
            self.broken = true;
            self.input.push_back(Incoming::Keyframe);
        }
    }

    fn note_abandoned(&mut self, frame: &Assembly) {
        self.missing_packets += frame.missing() as u64;
        note_loss(&mut self.loss, frame);
    }

    fn consume_datagram(&mut self, from: SocketAddr, buffer: &mut [u8]) -> Result<()> {
        let newest = self.cipher.highest;
        let Some(bytes) = self.cipher.open(buffer) else { return Ok(()) };
        // Only the peer can seal a packet, and only its newest one counts: a late or repeated
        // packet from the old address must not turn the stream back.
        if self.cipher.highest > newest && from != self.route {
            tracing::info!("the peer's address changed; the stream follows");
            self.route = from;
        }
        match bytes.first().copied() {
            Some(ENET) if bytes.len() <= MTU_MAX + 1 => {
                self.enet.socket_mut().incoming.push_back((self.peer_addr, Bytes::copy_from_slice(&bytes[1..])));
            }
            Some(tag) if tag == ChannelId::Video as u8 => {
                self.packets += 1;
                self.received_video_bytes += bytes.len() as u64;
                self.collect(bytes)?;
            }
            Some(tag) if tag == ChannelId::Nack as u8 => {
                if let Some(nack) = VideoNack::decode_datagram(bytes) {
                    self.queue_resend(&nack);
                }
            }
            Some(tag) if matches!(ChannelId::try_from(tag), Ok(ChannelId::Audio | ChannelId::Haptics | ChannelId::Voice)) => {
                self.input.push_back(Incoming::Packet(Bytes::copy_from_slice(bytes)));
            }
            _ => {}
        }
        Ok(())
    }

    fn collect(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() != HEADER + BODY {
            return Ok(());
        }
        let keyframe = bytes[1] == KEYFRAME;
        let frame = u32::from_be_bytes(bytes[2..6].try_into()?);
        if self
            .last_completed
            .is_some_and(|last| (frame.wrapping_sub(last) as i32) <= 0)
        {
            return Ok(());
        }
        let group = usize::from(u16::from_be_bytes(bytes[6..8].try_into()?));
        let shard = usize::from(u16::from_be_bytes(bytes[8..10].try_into()?));
        let size = u16::from_be_bytes(bytes[10..12].try_into()?);
        let (data, deep) = (usize::from(size & !DEEP), size & DEEP != 0);
        if !(1..=MAX_SHARDS).contains(&data) || group >= data.div_ceil(GROUP) {
            return Ok(());
        }
        let count = group_len(data, group, self.balanced_groups);
        if shard >= count + MAX_PARITY {
            return Ok(());
        }
        self.last_video = Instant::now();
        if !keyframe {
            self.host_resends = Some(bytes[1] == DELTA_WITH_RESENDS);
        } else if self.broken && !self.assembly.contains_key(&frame) {
            // A fresh start: nothing before it is needed.
            self.drop_before(frame);
            self.broken = false;
        }
        if !self.assembly.contains_key(&frame) {
            if self.repairs() {
                if self.assembly.len() >= MAX_HELD_FRAMES {
                    self.give_up(frame.wrapping_sub(1));
                }
            } else if self.assembly.len() >= 2 {
                if let Some((_, abandoned)) = self.assembly.pop_first() {
                    self.note_abandoned(&abandoned);
                }
                self.broken = true;
                self.input.push_back(Incoming::Keyframe);
            }
        }
        let repairs = self.repairs();
        let buffer = self
            .assembly
            .entry(frame)
            .or_insert_with(|| Assembly::new(data, keyframe));
        if buffer.data == 0 {
            buffer.identify(data, keyframe);
        }
        buffer.balanced = self.balanced_groups;
        buffer.deep = deep;
        if buffer.data != data || buffer.keyframe != keyframe {
            return Ok(());
        }
        buffer.put(group, count, shard, &bytes[HEADER..])?;
        let finished = buffer.finished();
        if repairs {
            buffer.note_gap(group, shard, Instant::now());
        }
        self.advance(frame, group / INTERLEAVE, keyframe);
        if finished && (keyframe || !self.repairs()) {
            self.broken |= self.drop_before(frame) && !keyframe;
        }
        while self.assembly.first_key_value().is_some_and(|(_, frame)| frame.finished()) {
            let Some((id, finished)) = self.assembly.pop_first() else { break };
            self.last_completed = Some(id);
            note_loss(&mut self.loss, &finished);
            if let Some(frame) = finished.frame(id)? {
                self.input.push_back(Incoming::Video(Box::new(frame)));
            }
        }
        Ok(())
    }

    /// Notes what a packet of `(frame, block)` overtook: the host sends blocks strictly in order.
    fn advance(&mut self, frame: u32, block: usize, keyframe: bool) {
        let Some(front) = self.front.replace((frame, block)) else { return };
        let ahead = frame.wrapping_sub(front.0) as i32;
        if (ahead, block) <= (0, front.1) {
            self.front = Some(front);
            return;
        }
        if !self.repairs() {
            return;
        }
        // Frame numbers only skip ahead at a keyframe, so a gap before a delta is loss.
        if ahead > 1 && !keyframe {
            let most = if SMOOTHEST.load(Ordering::Relaxed) { SMOOTHEST_LOST_FRAMES } else { MAX_LOST_FRAMES };
            if ahead as u32 - 1 > most {
                self.give_up(frame);
                return;
            }
            for lost in front.0.wrapping_add(1)..frame {
                self.assembly.entry(lost).or_insert_with(Assembly::lost);
            }
        }
        let now = Instant::now();
        for (&id, item) in self.assembly.range_mut(..=frame) {
            item.overtake(if id == frame { block * INTERLEAVE } else { usize::MAX }, now);
        }
    }

    /// Drops everything older than `frame`; true when something unfinished was among it.
    fn drop_before(&mut self, frame: u32) -> bool {
        let rest = self.assembly.split_off(&frame);
        let dropped = std::mem::replace(&mut self.assembly, rest);
        for frame in dropped.values() {
            self.note_abandoned(frame);
        }
        !dropped.is_empty()
    }
}

impl StreamTransport for RawLink {
    fn any_codec(&self) -> bool {
        true
    }

    fn keyframe_in_flight(&self) -> bool {
        self.video.iter().any(|frame| frame.keyframe)
    }

    fn path(&self) -> Path {
        let rtt = self.rtt();
        let address = SocketAddr::new(self.route.ip().to_canonical(), self.route.port());
        let lan = match address.ip() {
            std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
            std::net::IpAddr::V6(ip) => {
                ip.is_unique_local() || ip.is_loopback() || ip.is_unicast_link_local()
            }
        };
        Path {
            kind: if lan {
                ConnectionPath::LanRawUdp
            } else {
                ConnectionPath::DirectRawUdp
            },
            address: Some(address),
            rtt,
            loss: self.loss,
            estimate: None,
        }
    }

    fn update_remote_loss(&mut self, loss: f64) {
        self.remote_loss = Some(loss);
    }

    fn update_radio_loss(&mut self, loss: f64) {
        self.radio_loss = loss;
    }

    fn can_accept_video(&self) -> bool {
        self.video.len() < VIDEO_QUEUE
    }

    async fn video(&mut self, frame: OutboundVideoFrame, rate: u32) -> Result<bool> {
        self.send_due_video()?;
        // Replacing partially sent references is unsafe, so full queues refuse new frames.
        if self.video.len() >= VIDEO_QUEUE || frame.payload.len() + FRAME_INFO > BODY * MAX_SHARDS {
            return Ok(false);
        }
        let repair = self.repair_level();
        let (id, keyframe, fps) = (frame.frame_id, frame.is_keyframe, frame.fps);
        let shards = shards_in(frame, repair, self.balanced_groups)?;
        let mut wire_rate = if keyframe {
            crate::transport::paced_wire_rate(rate, repair.pace()).max(1)
        } else {
            delta_wire_rate(rate, repair, shards.len(), fps)
        };
        let path = self.path();
        if !keyframe
            && matches!(path.kind, ConnectionPath::LanRawUdp)
            && !path.rtt.is_zero()
            && path.rtt <= Duration::from_millis(6)
            && self.remote_loss.is_some_and(|loss| loss <= 1.0)
        {
            // The encoder sets the average bitrate. On a healthy LAN, deliver
            // one access unit quickly instead of spending a full frame period
            // pacing it at the encoder's average rate.
            wire_rate = wire_rate.max(LAN_DELTA_WIRE_RATE);
        }
        let spacing = Duration::from_secs_f64(1160.0 * 8.0 / f64::from(wire_rate));
        self.spacing = spacing;
        let age = if keyframe {
            // Include every FEC shard in the time budget while retaining the
            // configured wire rate. Reject frames that cannot finish in time.
            let needed = spacing * shards.len() as u32 + KEYFRAME_PACING_MARGIN;
            if needed > KEYFRAME_AGE {
                return Ok(false);
            }
            needed
        } else {
            // A big delta on a slow link needs longer than DELTA_AGE just to be paced. Cutting it
            // off forces a keyframe, which is bigger still. The viewer waits NEWEST_AGE for it.
            (spacing * shards.len() as u32 + DELTA_AGE).min(NEWEST_AGE)
        };
        let now = Instant::now();
        if keyframe {
            self.input
                .retain(|message| !matches!(message, Incoming::Keyframe));
            // Queued deltas that have not started are superseded by this keyframe.
            self.video.truncate(1);
        }
        self.video.push_back(Pending {
            id,
            shards: shards.into_iter(),
            next: now,
            deadline: now,
            age,
            spacing,
            keyframe,
            blocked_until: now,
        });
        if self.video.len() == 1 {
            self.start_video();
        }
        self.send_due_video()?;
        Ok(true)
    }

    async fn send(&mut self, packet: Bytes) -> Result<()> {
        let Some(tag) = packet
            .first()
            .and_then(|byte| ChannelId::try_from(*byte).ok())
        else {
            return Ok(());
        };
        if matches!(tag, ChannelId::Input | ChannelId::Control | ChannelId::Social) {
            let peer = self.peer.context("ENet is not connected")?;
            let message = (tag == ChannelId::Control).then(|| ControlMessage::decode_datagram(&packet).ok()).flatten();
            // Probes and reports are sent every 200 ms and only the latest counts. Sent
            // reliably, one lost packet holds back every later one, so on a lossy link the
            // host saw the queue seconds late, which is when it most needs to see it.
            let periodic = matches!(
                message,
                Some(ControlMessage::Ping { .. } | ControlMessage::Pong { .. } | ControlMessage::TelemetryFeedback { .. })
            );
            let fast = periodic
                || tag == ChannelId::Input
                    && InputPacket::decode(&packet).is_ok_and(|input| input.is_realtime());
            let control = if fast {
                Packet::unreliable(packet.as_ref())
            } else {
                Packet::reliable(packet.as_ref())
            };
            self.enet
                .peer_mut(peer)
                .send(u8::from(fast), &control)
                .map_err(|e| anyhow::anyhow!("ENet send: {e:?}"))?;
            // A lost keyframe request freezes the picture until the next one.
            let urgent = if tag == ChannelId::Input {
                !fast
            } else {
                matches!(message, Some(ControlMessage::RequestKeyframe { .. }))
            };
            self.flush_enet(urgent).await
        } else if matches!(tag, ChannelId::Audio | ChannelId::Voice) && self.send_apart(&packet) {
            Ok(())
        } else {
            self.packet(&packet).await
        }
    }

    async fn send_in_order(&mut self, packet: Bytes) -> Result<()> {
        let peer = self.peer.context("ENet is not connected")?;
        self.enet
            .peer_mut(peer)
            .send(0, &Packet::reliable(packet.as_ref()))
            .map_err(|e| anyhow::anyhow!("ENet send: {e:?}"))?;
        self.flush_enet(false).await
    }

    async fn next(&mut self) -> Result<Incoming> {
        loop {
            if let Some(message) = self.input.pop_front() {
                return Ok(message);
            }
            self.pump().await?;
        }
    }

    fn take_video_bytes(&mut self) -> u64 {
        std::mem::take(&mut self.received_video_bytes)
    }

    fn take_video_packets(&mut self) -> u64 {
        // Polled every 200 ms. With almost no video no new sample corrects an old loss, so it fades.
        if self.packets < GROUP as u64 {
            self.loss *= 0.8;
        }
        std::mem::take(&mut self.packets)
    }
    fn take_receive_drops(&mut self) -> (u64, u64) {
        (
            self.receive.drops.swap(0, Ordering::Relaxed),
            std::mem::take(&mut self.missing_packets),
        )
    }

    fn take_sent_packets(&mut self) -> u64 {
        std::mem::take(&mut self.sent_packets)
    }

    fn pause_video(&mut self) {
        self.video.clear();
        self.resend.clear();
    }
}

use anyhow::Context;

#[derive(Default)]
struct EnetSocket {
    incoming: VecDeque<(SocketAddr, Bytes)>,
    outgoing: VecDeque<Bytes>,
}

impl Socket for EnetSocket {
    type Address = SocketAddr;
    type Error = io::Error;

    fn send(&mut self, _: SocketAddr, buffer: &[u8]) -> io::Result<usize> {
        if self.outgoing.len() < 64 {
            self.outgoing.push_back(Bytes::copy_from_slice(buffer));
        }
        Ok(buffer.len())
    }

    fn receive(
        &mut self,
        buffer: &mut [u8; MTU_MAX],
    ) -> io::Result<Option<(SocketAddr, PacketReceived)>> {
        Ok(self.incoming.pop_front().map(|(address, data)| {
            buffer[..data.len()].copy_from_slice(&data);
            (address, PacketReceived::Complete(data.len()))
        }))
    }
}

struct Cipher {
    send: aead::LessSafeKey,
    recv: aead::LessSafeKey,
    next: u64,
    highest: u64,
    // The replay window tolerates packet reordering across a large IDR.
    replay: [Option<u64>; 1024],
}

impl Cipher {
    fn new(send: [u8; 32], recv: [u8; 32]) -> Result<Self> {
        ensure!(send != recv, "Invalid UDP encryption keys");
        let key = |bytes| {
            aead::UnboundKey::new(&aead::CHACHA20_POLY1305, bytes)
                .map(aead::LessSafeKey::new)
                .map_err(|_| anyhow::anyhow!("UDP encryption initialization failed"))
        };
        Ok(Self {
            send: key(&send)?,
            recv: key(&recv)?,
            next: 0,
            highest: 0,
            replay: [None; 1024],
        })
    }

    fn seal(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        let seq = self.next;
        self.next = seq.checked_add(1).context("UDP sequence exhausted")?;
        let mut out = Vec::with_capacity(bytes.len() + 24);
        out.extend_from_slice(&seq.to_be_bytes());
        out.extend_from_slice(bytes);
        let tag = self
            .send
            .seal_in_place_separate_tag(nonce(seq), aead::Aad::empty(), &mut out[8..])
            .map_err(|_| anyhow::anyhow!("UDP encryption failed"))?;
        out.extend_from_slice(tag.as_ref());
        Ok(out)
    }

    fn open<'a>(&mut self, bytes: &'a mut [u8]) -> Option<&'a [u8]> {
        let seq = u64::from_be_bytes(bytes.get(..8)?.try_into().ok()?);
        let slot = seq as usize % self.replay.len();
        if self.highest.saturating_sub(seq) >= self.replay.len() as u64
            || self.replay[slot] == Some(seq)
        {
            return None;
        }
        let plain = self
            .recv
            .open_in_place(nonce(seq), aead::Aad::empty(), &mut bytes[8..])
            .ok()?;
        self.highest = self.highest.max(seq);
        self.replay[slot] = Some(seq);
        Some(plain)
    }
}

fn nonce(sequence: u64) -> aead::Nonce {
    let mut bytes = [0; 12];
    bytes[4..].copy_from_slice(&sequence.to_be_bytes());
    aead::Nonce::assume_unique_for_key(bytes)
}

fn parity(data: usize) -> usize {
    data.div_ceil(8)
}

/// Repair packets for a group of `data` packets. Four on every group of a lossy link doubled
/// what a 2 Mbps stream sends, as its frames are only four packets long: the repair filled the
/// slow link it was meant to help.
fn parity_for(data: usize, repair: Repair) -> usize {
    match repair {
        Repair::Light => parity(data),
        // Smaller frames have as many repair packets as data already.
        Repair::Deep if data > 4 => (data.div_ceil(2) + 2).min(MAX_PARITY),
        _ => (data.div_ceil(4) + 1).min(COMMON_PARITY),
    }
}

/// How many repair packets go with the video.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Repair {
    Light,
    Lossy,
    /// For steady loss, and only for viewers that said they understand it.
    Deep,
}

impl Repair {
    /// What `paced_wire_rate` adds for it, in thousandths of the bitrate.
    fn pace(self) -> u16 {
        match self {
            Self::Light => 125,
            Self::Lossy => 140,
            Self::Deep => 450,
        }
    }
}

/// Wire bits per second a delta of `packets` is sent at. Never so slow that it takes longer
/// than its own frame time, or every later frame waits behind it: at low bitrates the headers
/// and repair packets weigh far more than the share `paced_wire_rate` allows for.
fn delta_wire_rate(rate: u32, repair: Repair, packets: usize, fps: u16) -> u32 {
    let needed = packets as u64 * 1160 * 8 * u64::from(fps.max(1)) * 5 / 4;
    crate::transport::paced_wire_rate(rate, repair.pace()).max(needed.min(u64::from(u32::MAX)) as u32)
}

/// How many packets a frame of `data` packets takes and the time between them.
#[cfg(test)]
pub(crate) fn plan(data: usize, repair: Repair, rate: u32, fps: Option<u16>) -> (usize, Duration) {
    let groups = data.div_ceil(GROUP);
    let count = data + (0..groups).map(|group| parity_for(group_len(data, group, true), repair)).sum::<usize>();
    let wire_rate = match fps {
        Some(fps) => delta_wire_rate(rate, repair, count, fps),
        None => crate::transport::paced_wire_rate(rate, repair.pace()),
    };
    (count, Duration::from_secs_f64(1160.0 * 8.0 / f64::from(wire_rate.max(1))))
}

/// Data packets in `group` of a frame of `data` packets.
///
/// Fixed groups fill 16 packets and leave the rest: a frame of 18 packets became 16 + 2, and
/// the big group's four repair packets were the frame's weak spot, so a burst there needed a
/// resend (a round trip of frozen picture). Balanced groups split the same packets evenly
/// (9 + 9), each with its own repair packets, for the same number of packets on the wire.
fn group_len(data: usize, group: usize, balanced: bool) -> usize {
    if !balanced {
        return (data - group * GROUP).min(GROUP);
    }
    let groups = data.div_ceil(GROUP);
    data / groups + usize::from(group < data % groups)
}

/// Adds one finished or discarded frame to the smoothed loss, weighted by its size: one lost
/// packet of a one-packet frame is not 100% loss.
fn note_loss(loss: &mut f64, frame: &Assembly) {
    if frame.data == 0 {
        return;
    }
    let lost = frame.missing() + frame.recovered as usize + frame.resent;
    let weight = 0.2 * (frame.data as f64 / GROUP as f64).min(1.0);
    *loss += (100.0 * lost as f64 / frame.data as f64 - *loss) * weight;
}

// 1 to GROUP data packets and at most MAX_PARITY repair packets are always a valid code.
#[allow(clippy::unwrap_used)]
fn coder(data: usize, parity_shards: usize) -> &'static ReedSolomon {
    static CODECS: [OnceLock<[ReedSolomon; GROUP]>; MAX_PARITY] = [const { OnceLock::new() }; MAX_PARITY];
    &CODECS[parity_shards - 1].get_or_init(|| {
        std::array::from_fn(|index| ReedSolomon::new(index + 1, parity_shards).unwrap())
    })[data - 1]
}

fn shards(frame: OutboundVideoFrame, lossy: bool) -> Result<Vec<Bytes>> {
    shards_in(frame, if lossy { Repair::Lossy } else { Repair::Light }, false)
}

fn shards_in(frame: OutboundVideoFrame, repair: Repair, balanced: bool) -> Result<Vec<Bytes>> {
    let data = (frame.payload.len() + FRAME_INFO).div_ceil(BODY);
    // Nine packets get two repair packets instead of one, and receivers ignore the padding.
    let data = match data % GROUP {
        tail @ (7 | 8) if !balanced => data + 9 - tail,
        _ => data,
    };
    let mut padded = BytesMut::with_capacity(data * BODY);
    padded.put_u8(frame.codec as u8);
    padded.put_u64(frame.timestamp_us);
    padded.put_u32(frame.payload.len() as u32);
    frame.meta.encode(&mut padded);
    padded.extend_from_slice(&frame.payload);
    padded.resize(data * BODY, 0);
    let groups = data.div_ceil(GROUP);
    let mut output = Vec::with_capacity(data + groups * MAX_PARITY);
    let mut start = 0;
    for group in 0..groups {
        let count = group_len(data, group, balanced);
        let chunk = &padded[start * BODY..(start + count) * BODY];
        start += count;
        let mut pieces: Vec<_> = chunk.chunks(BODY).map(<[u8]>::to_vec).collect();
        // Deltas need two parity shards too: one loss repair per group failed ~6% of 5G frames.
        let parity_shards = parity_for(count, repair);
        pieces.resize_with(count + parity_shards, || vec![0; BODY]);
        coder(count, parity_shards).encode(&mut pieces)?;
        for (index, piece) in pieces.iter().enumerate() {
            let mut bytes = BytesMut::with_capacity(HEADER + BODY);
            bytes.put_u8(ChannelId::Video as u8);
            bytes.put_u8(if frame.is_keyframe { KEYFRAME } else { DELTA_WITH_RESENDS });
            bytes.put_u32(frame.frame_id);
            bytes.put_u16(group as u16);
            bytes.put_u16(index as u16);
            bytes.put_u16(data as u16 | if repair == Repair::Deep { DEEP } else { 0 });
            bytes.extend_from_slice(piece);
            // Its place within the block: every group is spread evenly over it.
            let place = (group / INTERLEAVE, (index * 2 + 1) * (GROUP + MAX_PARITY) * 64 / pieces.len());
            output.push((place, bytes.freeze()));
        }
    }
    output.sort_by_key(|(place, _)| *place);
    Ok(output.into_iter().map(|(_, packet)| packet).collect())
}

struct Assembly {
    /// Groups are evenly sized, see [`group_len`].
    balanced: bool,
    /// Its groups have the repair packets of [`Repair::Deep`].
    deep: bool,
    started: Instant,
    keyframe: bool,
    data: usize,
    groups_remaining: usize,
    groups: Vec<Vec<Option<Vec<u8>>>>,
    recovered: u32,
    /// Packets that only arrived because they were asked for again.
    resent: usize,
    /// Groups that later packets overtook while incomplete.
    losses: Vec<Option<Loss>>,
}

#[derive(Clone, Copy)]
struct Loss {
    since: Instant,
    asked: Option<Instant>,
    /// The request was already repeated, see [`ECHO`].
    echoed: bool,
    packets: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presenter::screen_sim::{Channel, Link, Rng};
    use crate::protocol::VideoCodec;

    #[tokio::test(flavor = "multi_thread")]
    async fn sound_goes_apart_from_the_video_and_with_it_when_it_must() -> Result<()> {
        let bind = || iroh::Endpoint::builder(iroh::endpoint::presets::Minimal).relay_mode(iroh::RelayMode::Disabled).clear_ip_transports().alpns(vec![b"t".to_vec()]).bind_addr("127.0.0.1:0").unwrap().bind();
        let (a, b) = (bind().await?, bind().await?);
        let (dialed, accepted) = tokio::join!(b.connect(a.addr(), b"t"), async { a.accept().await.unwrap().await });
        let (dialed, accepted) = (dialed?, accepted?);
        let (mut host, mut viewer) = loopback_pair().await?;
        host.sound_apart(accepted.clone());
        viewer.sound_apart(dialed.clone());
        async fn hears(link: &mut RawLink, from: &mut RawLink, packet: &'static [u8]) -> Result<()> {
            from.send(Bytes::from_static(packet)).await?;
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Incoming::Packet(bytes) = link.next().await? && bytes == packet {
                        return Ok(());
                    }
                }
            }).await?
        }
        let sent = |connection: &Connection| connection.stats().frame_tx.datagram;
        hears(&mut viewer, &mut host, &[ChannelId::Audio as u8, 1]).await?;
        hears(&mut host, &mut viewer, &[ChannelId::Voice as u8, 2]).await?;
        assert_eq!((sent(&accepted), sent(&dialed)), (1, 1));
        // Without that connection the sound goes on, next to the video.
        dialed.close(0u32.into(), b"");
        accepted.closed().await;
        hears(&mut viewer, &mut host, &[ChannelId::Audio as u8, 3]).await?;
        Ok(())
    }

    async fn loopback_pair() -> Result<(RawLink, RawLink)> {
        RawLink::local_pair().await
    }

    /// The viewer's address changes, as when a phone moves from Wi-Fi to 5G: the host follows
    /// it. A stranger, or a copy of an old packet, can't take the stream over.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_stream_follows_a_viewer_whose_address_changes() -> Result<()> {
        let (host, viewer) = (UdpSocket::bind("127.0.0.1:0").await?, UdpSocket::bind("127.0.0.1:0").await?);
        let wifi = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
        let mobile = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
        let (host_addr, viewer_addr) = (host.local_addr()?, viewer.local_addr()?);
        let front = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
        let (front_addr, wifi_addr) = (front.local_addr()?, wifi.local_addr()?);
        let moved = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let last = Arc::new(std::sync::Mutex::new(vec![]));
        // viewer -> front -> (wifi or mobile) -> host, and back through either.
        for network in [Arc::clone(&wifi), Arc::clone(&mobile)] {
            let front = Arc::clone(&front);
            tokio::spawn(async move {
                let mut bytes = [0; 1500];
                while let Ok(len) = network.recv(&mut bytes).await {
                    let _ = front.send_to(&bytes[..len], viewer_addr).await;
                }
            });
        }
        let (networks, flag, seen) = ([Arc::clone(&wifi), Arc::clone(&mobile)], Arc::clone(&moved), Arc::clone(&last));
        tokio::spawn(async move {
            let mut bytes = [0; 1500];
            while let Ok(len) = front.recv(&mut bytes).await {
                *seen.lock().unwrap() = bytes[..len].to_vec();
                let _ = networks[usize::from(flag.load(Ordering::Acquire))].send_to(&bytes[..len], host_addr).await;
            }
        });
        let (mut host, mut viewer) = tokio::try_join!(
            RawLink::new(host, wifi_addr, [1; 32], [2; 32], true),
            RawLink::new(viewer, front_addr, [2; 32], [1; 32], false),
        )?;
        let settle = async |host: &mut RawLink, viewer: &mut RawLink, ms| {
            let _ = tokio::time::timeout(Duration::from_millis(ms), async {
                loop {
                    tokio::select! { _ = host.next() => {}, _ = viewer.next() => {} }
                }
            }).await;
        };
        assert_eq!(host.route, wifi_addr);
        moved.store(true, Ordering::Release);
        viewer.send(Bytes::from_static(&[ChannelId::Audio as u8, 1])).await?;
        settle(&mut host, &mut viewer, 300).await;
        assert_eq!(host.route, mobile.local_addr()?);
        // Both ways still work, and neither a copy nor junk from elsewhere moves it.
        let copy = last.lock().unwrap().clone();
        let stranger = UdpSocket::bind("127.0.0.1:0").await?;
        stranger.send_to(&copy, host_addr).await?;
        stranger.send_to(&[5; 200], host_addr).await?;
        settle(&mut host, &mut viewer, 100).await;
        assert_eq!(host.route, mobile.local_addr()?);
        host.send(Bytes::from_static(&[ChannelId::Audio as u8, 2])).await?;
        let reply = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                tokio::select! {
                    result = host.next() => { result?; }
                    message = viewer.next() => if let Incoming::Packet(bytes) = message? { return Ok::<_, anyhow::Error>(bytes); }
                }
            }
        }).await??;
        assert_eq!(&reply[..], [ChannelId::Audio as u8, 2]);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sustained_1440p_sized_video_has_no_udp_drops() -> Result<()> {
        // Match the timer resolution enabled by the Windows capture worker.
        #[cfg(target_os = "windows")]
        let _timer = crate::capture::WindowsTimerPeriod::new();
        let (mut host, mut viewer) = loopback_pair().await?;
        let total = 360;
        let payload = Bytes::from(vec![0x65; 41_667]);
        let send_payload = payload.clone();
        let sender = tokio::spawn(async move {
            let mut frames = tokio::time::interval(Duration::from_micros(16_667));
            frames.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut next = 1;
            while next <= total || !host.video.is_empty() {
                tokio::select! {
                    _ = frames.tick(), if next <= total && host.can_accept_video() => {
                        ensure!(host.video(OutboundVideoFrame {
                            meta: FrameTelemetry::full_range_hardware(1, 2560, 1440),
                            codec: VideoCodec::Hevc,
                            frame_id: next,
                            timestamp_us: u64::from(next) * 16_667,
                            captured_at: Instant::now(),
                            fps: 60,
                            is_keyframe: next == 1,
                            payload: send_payload.clone(),
                        }, 25_000_000).await?, "sender rejected frame {next}");
                        next += 1;
                    }
                    event = host.next() => {
                        ensure!(!matches!(event?, Incoming::Keyframe), "sender expired frame {}", next - 1);
                    }
                }
            }
            Ok::<_, anyhow::Error>(())
        });
        let receiver = async {
            let mut received = 0;
            while received < total {
                match viewer.next().await? {
                    Incoming::Video(frame) => {
                        received += 1;
                        assert_eq!(frame.frame_id, received);
                        assert_eq!(frame.payload, payload);
                    }
                    Incoming::Keyframe => bail!("viewer expired frame {}", received + 1),
                    _ => {}
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        tokio::time::timeout(Duration::from_secs(8), async {
            tokio::try_join!(async { sender.await? }, receiver)
        }).await??;
        assert_eq!(viewer.take_receive_drops(), (0, 0));
        Ok(())
    }

    /// Everything that reads what the other side sent, with 60,000 packets that are not what they should be:
    /// cut short, too long, and with changed bytes. In tests an overflow counts as a crash too.
    #[tokio::test]
    async fn broken_packets_never_crash_what_reads_them() -> Result<()> {
        use crate::protocol::{AudioPacket, AudioPacketHeader, InputEvent, VideoReassembler};
        let mut rng = Rng(0x5EED_0F_BAD);
        let mut random = move |below: usize| (rng.unit() * below as f64) as usize;
        let frame = |id: u32, is_keyframe| OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(1, 2560, 1440),
            codec: VideoCodec::Hevc,
            frame_id: id,
            timestamp_us: u64::from(id) * 16_667,
            captured_at: Instant::now(),
            fps: 60,
            is_keyframe,
            payload: Bytes::from(vec![7; 9_000]),
        };
        let input = InputPacket { seq: 9, client_ts_us: 5, event: InputEvent::MouseMoveRel { dx: 3, dy: -4 } };
        let audio = AudioPacketHeader { codec: 0, flags: 0, channels: 2, seq: 4, timestamp_us: 77 };
        let mut good: Vec<Bytes> = vec![
            input.encode(),
            super::super::motion::History::default().encode(input),
            AudioPacket { header: audio, payload: Bytes::from(vec![3; 200]) }.encode(),
            ControlMessage::Ping { client_ts_us: 5 }.encode_datagram()?,
            crate::haptics::Rumble::default().encode(),
            VideoNack { frame_id: 3, chunks: vec![1, 2, 9] }.encode_datagram(),
            crate::social::message(crate::social::EVERYONE, &crate::social::SocialMessage::Chat { text: "hi".into(), id: 1, reply: None }),
        ];
        good.extend(crate::protocol::packetize_video_frame(3, 50_000, true, &frame(3, true).payload, 1200, 8)?);
        for (id, repair) in [(3, Repair::Light), (4, Repair::Lossy), (5, Repair::Deep)] {
            good.extend(shards_in(frame(id, id == 3), repair, id == 5)?);
        }

        let (host, viewer) = (UdpSocket::bind("127.0.0.1:0").await?, UdpSocket::bind("127.0.0.1:0").await?);
        let (host_addr, viewer_addr) = (host.local_addr()?, viewer.local_addr()?);
        let (_host, mut link) = tokio::try_join!(
            RawLink::new(host, viewer_addr, [1; 32], [2; 32], true),
            RawLink::new(viewer, host_addr, [2; 32], [1; 32], false),
        )?;
        let mut old = VideoReassembler::new(Duration::from_millis(20));
        old.enable_retransmit();
        let (mut sound, mut motion) = (super::super::sound::Unpacker::default(), super::super::motion::Received::default());
        let mut playout = crate::audio::playout_for_test();
        let start = std::time::Instant::now();
        for turn in 0..60_000 {
            let mut bytes = good[random(good.len())].to_vec();
            for _ in 0..random(4) {
                let at = random(bytes.len().min(if turn % 2 == 0 { 24 } else { usize::MAX }));
                bytes[at] = [0, 1, 0x7F, 0x80, 0xFF, random(256) as u8][random(6)];
            }
            match random(12) {
                0 => bytes.truncate(random(bytes.len())),
                1 => bytes.extend(std::iter::repeat_n(0xFF, random(40))),
                _ => {}
            }
            let _ = InputPacket::decode(&bytes);
            let _ = ControlMessage::decode_datagram(&bytes);
            let _ = crate::haptics::Rumble::decode(&bytes);
            let _ = FrameTelemetry::decode(&bytes);
            let _ = crate::social::decode(&bytes);
            super::super::motion::receive(&bytes, &mut motion, |_| {});
            let _ = old.push_datagram(&bytes);
            if let Some(nack) = VideoNack::decode_datagram(&bytes) {
                link.queue_resend(&nack);
            }
            if let Ok(packet) = AudioPacket::decode(&bytes) {
                for packet in sound.unpack(packet) {
                    playout(packet, turn);
                }
            }
            link.collect(&bytes)?;
            link.input.clear();
            if turn % 50 == 0 {
                link.balanced_groups = turn % 100 == 0;
                link.host_resends = Some(turn % 200 == 0);
            }
            assert!(link.assembly.len() <= 2 * MAX_HELD_FRAMES, "{} pictures held", link.assembly.len());
            if start.elapsed() > Duration::from_secs(20) {
                println!("stopped after {turn} packets");
                break;
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn delta_recovers_one_missing_packet_per_group() -> Result<()> {
        let payload = Bytes::from(vec![0x55; BODY * 32 - FRAME_INFO]);
        let frame = OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(1, 2560, 1440),
            codec: VideoCodec::Hevc,
            frame_id: 2,
            timestamp_us: 16_667,
            captured_at: Instant::now(),
            fps: 60,
            is_keyframe: false,
            payload: payload.clone(),
        };
        let packets = shards(frame, false)?;
        assert_eq!(packets.len(), 36);
        let (mut host, mut viewer) = loopback_pair().await?;
        let send = async {
            for packet in packets {
                let shard = u16::from_be_bytes(packet[8..10].try_into()?);
                if shard != 3 {
                    host.packet(&packet).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        let receive = async {
            loop {
                match viewer.next().await? {
                    Incoming::Video(frame) => return Ok::<_, anyhow::Error>(frame),
                    Incoming::Keyframe => bail!("viewer expired an FEC-repairable frame"),
                    _ => {}
                }
            }
        };
        let (_, frame) = tokio::time::timeout(Duration::from_secs(1), async {
            tokio::try_join!(send, receive)
        }).await??;
        assert_eq!(frame.fec_recovered_shards, 2);
        assert_eq!(frame.payload, payload);
        Ok(())
    }

    #[tokio::test]
    async fn paced_join_keyframe_survives_an_encoder_stall_and_a_slow_link() -> Result<()> {
        let (mut host, mut viewer) = loopback_pair().await?;
        let payload = Bytes::from(vec![0x65; 450_000]);
        let frame = OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(2, 1920, 1080),
            codec: VideoCodec::H264,
            frame_id: 1,
            timestamp_us: 0,
            captured_at: Instant::now() - Duration::from_millis(100),
            fps: 60,
            is_keyframe: true,
            payload: payload.clone(),
        };
        assert!(host.video(frame, 1_700_000).await?);
        let delivered = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                tokio::select! {
                    outgoing = host.next() => {
                        assert!(!matches!(outgoing?, Incoming::Keyframe), "sender expired a paced keyframe");
                    }
                    incoming = viewer.next() => match incoming? {
                        Incoming::Video(frame) => return Ok::<_, anyhow::Error>(frame),
                        Incoming::Keyframe => bail!("viewer expired a paced keyframe"),
                        Incoming::Packet(_) | Incoming::VideoReady => {}
                    }
                }
            }
        }).await??;
        assert_eq!(delivered.payload, payload);
        Ok(())
    }

    #[tokio::test]
    async fn high_bitrate_delta_drains_and_wakes_the_host() -> Result<()> {
        let (mut host, mut viewer) = loopback_pair().await?;
        let payload = Bytes::from(vec![0x41; 180_000]);
        let frame = OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(2, 1920, 1080),
            codec: VideoCodec::H264,
            frame_id: 1,
            timestamp_us: 0,
            captured_at: Instant::now(),
            fps: 144,
            is_keyframe: false,
            payload: payload.clone(),
        };
        assert!(host.video(frame, 200_000_000).await?);
        assert!(!host.video.is_empty());
        tokio::time::timeout(Duration::from_secs(1), async {
            let mut ready = false;
            let mut delivered = false;
            while !ready || !delivered {
                tokio::select! {
                    outgoing = host.next(), if !ready => {
                        match outgoing? {
                            Incoming::VideoReady => ready = true,
                            Incoming::Keyframe => bail!("sender expired the delta frame"),
                            _ => {}
                        }
                    }
                    incoming = viewer.next(), if !delivered => {
                        match incoming? {
                            Incoming::Video(frame) => {
                                assert_eq!(frame.payload, payload);
                                delivered = true;
                            }
                            Incoming::Keyframe => bail!("viewer expired the delta frame"),
                            _ => {}
                        }
                    }
                }
            }
            Ok::<_, anyhow::Error>(())
        }).await??;
        assert!(host.video.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn a_lost_key_release_does_not_wait_for_a_resend_timeout() -> Result<()> {
        use crate::protocol::InputEvent;
        use std::sync::atomic::AtomicBool;

        #[cfg(target_os = "windows")]
        let _timer = crate::capture::WindowsTimerPeriod::new();
        let host = UdpSocket::bind("127.0.0.1:0").await?;
        let viewer = UdpSocket::bind("127.0.0.1:0").await?;
        let to_host = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
        let to_viewer = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
        let (host_addr, viewer_addr) = (host.local_addr()?, viewer.local_addr()?);
        let (host_side, viewer_side) = (to_host.local_addr()?, to_viewer.local_addr()?);
        let lose_next = Arc::new(AtomicBool::new(false));
        // A 50 ms link that loses the first viewer datagram after `lose_next` is set.
        for (from, to, addr, lossy) in [
            (Arc::clone(&to_viewer), Arc::clone(&to_host), host_addr, true),
            (to_host, to_viewer, viewer_addr, false),
        ] {
            let lose_next = Arc::clone(&lose_next);
            tokio::spawn(async move {
                let mut bytes = [0; 1500];
                while let Ok(len) = from.recv(&mut bytes).await {
                    if lossy && lose_next.swap(false, Ordering::AcqRel) {
                        continue;
                    }
                    let (to, data) = (Arc::clone(&to), bytes[..len].to_vec());
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        let _ = to.send_to(&data, addr).await;
                    });
                }
            });
        }
        let (mut host, mut viewer) = tokio::try_join!(
            RawLink::new(host, host_side, [1; 32], [2; 32], true),
            RawLink::new(viewer, viewer_side, [2; 32], [1; 32], false),
        )?;
        let (arrived, mut arrivals) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok(message) = host.next().await {
                if let Incoming::Packet(bytes) = message
                    && let Ok(packet) = InputPacket::decode(&bytes)
                {
                    let _ = arrived.send((packet.seq, Instant::now()));
                }
            }
        });
        let mut worst = Duration::ZERO;
        for seq in 0..60u64 {
            let pressed = seq % 2 == 0;
            let lose = !pressed && seq >= 40;
            lose_next.store(lose, Ordering::Release);
            let sent = Instant::now();
            let event = InputEvent::Key { scan_code: 0x11, pressed, modifiers: 0 };
            viewer.send(InputPacket { seq, client_ts_us: 0, event }.encode()).await?;
            let _ = tokio::time::timeout(Duration::from_millis(150), viewer.next()).await;
            let (got, at) = loop {
                tokio::select! {
                    arrival = arrivals.recv() => break arrival.context("host stopped")?,
                    _ = viewer.next() => {}
                }
            };
            ensure!(got == seq, "transition {got} arrived instead of {seq}");
            if lose {
                worst = worst.max(at - sent);
            }
        }
        println!("worst lost release: {worst:?}");
        ensure!(worst < Duration::from_millis(60), "a lost release held the key for {worst:?}");
        Ok(())
    }

    #[tokio::test]
    async fn a_big_delta_on_a_slow_link_is_late_instead_of_lost() -> Result<()> {
        let (mut host, mut viewer) = loopback_pair().await?;
        let frame = OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(2, 1920, 1080),
            codec: VideoCodec::H264,
            frame_id: 1,
            timestamp_us: 0,
            captured_at: Instant::now(),
            fps: 60,
            is_keyframe: false,
            payload: Bytes::from(vec![7; 40_000]),
        };
        assert!(host.video(frame, 2_000_000).await?);
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                tokio::select! {
                    outgoing = host.next() => ensure!(!matches!(outgoing?, Incoming::Keyframe), "sender expired the frame"),
                    incoming = viewer.next() => match incoming? {
                        Incoming::Video(_) => return Ok(()),
                        Incoming::Keyframe => bail!("viewer expired the frame"),
                        _ => {}
                    }
                }
            }
        }).await?
    }

    #[tokio::test]
    async fn a_radio_stall_inside_a_frame_does_not_lose_it() -> Result<()> {
        let (mut host, mut viewer) = loopback_pair().await?;
        let packets = shards(OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(2, 1920, 1080),
            codec: VideoCodec::H264,
            frame_id: 2,
            timestamp_us: 16_667,
            captured_at: Instant::now(),
            fps: 60,
            is_keyframe: false,
            payload: Bytes::from(vec![7; 20_000]),
        }, false)?;
        let send = async {
            for (index, packet) in packets.iter().enumerate() {
                if index == packets.len() / 2 {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                }
                host.packet(packet).await?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let receive = async {
            loop {
                match viewer.next().await? {
                    Incoming::Video(frame) => return Ok::<_, anyhow::Error>(frame.frame_id),
                    Incoming::Keyframe => bail!("viewer threw away a frame that was only late"),
                    _ => {}
                }
            }
        };
        let (_, id) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::try_join!(send, receive)
        }).await??;
        assert_eq!(id, 2);
        Ok(())
    }

    #[tokio::test]
    async fn frames_encoded_while_a_keyframe_paces_queue_behind_it() -> Result<()> {
        let (mut host, mut viewer) = loopback_pair().await?;
        for id in 1..=8u32 {
            let frame = OutboundVideoFrame {
                meta: FrameTelemetry::full_range_hardware(2, 1920, 1080),
                codec: VideoCodec::H264,
                frame_id: id,
                timestamp_us: u64::from(id) * 16_667,
                captured_at: Instant::now(),
                fps: 60,
                is_keyframe: id == 1,
                payload: Bytes::from(vec![id as u8; 30_000]),
            };
            assert!(host.can_accept_video());
            assert!(host.video(frame, 4_000_000).await?, "sender refused frame {id}");
        }
        assert!(host.keyframe_in_flight());
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut expected = 1;
            while expected <= 8 {
                tokio::select! {
                    outgoing = host.next() => {
                        ensure!(!matches!(outgoing?, Incoming::Keyframe), "sender expired a queued frame");
                    }
                    incoming = viewer.next() => match incoming? {
                        Incoming::Video(frame) => {
                            assert_eq!(frame.frame_id, expected);
                            expected += 1;
                        }
                        Incoming::Keyframe => bail!("viewer lost frame {expected}"),
                        _ => {}
                    }
                }
            }
            Ok::<_, anyhow::Error>(())
        }).await??;
        Ok(())
    }

    #[tokio::test]
    async fn loss_counts_broken_frames_and_fades_on_a_still_screen() -> Result<()> {
        let (_host, mut viewer) = loopback_pair().await?;
        let frame = |id: u32, packets: usize| {
            shards(OutboundVideoFrame {
                meta: FrameTelemetry::full_range_hardware(2, 1920, 1080),
                codec: VideoCodec::H264,
                frame_id: id,
                timestamp_us: 0,
                captured_at: Instant::now(),
                fps: 60,
                is_keyframe: false,
                payload: Bytes::from(vec![7; packets * BODY - FRAME_INFO]),
            }, false)
        };
        // One repaired packet of a tiny frame is not congestion.
        for packet in frame(1, 1)?.iter().skip(1) {
            viewer.collect(packet)?;
        }
        assert_eq!(viewer.last_completed, Some(1));
        assert!(viewer.path().loss < 2.0, "{}", viewer.path().loss);
        // Every second frame loses more than its repair packets can fix.
        for id in 2..60 {
            for (index, packet) in frame(id, 36)?.iter().enumerate() {
                if id % 2 == 1 || index >= 8 {
                    viewer.collect(packet)?;
                }
            }
        }
        let loss = viewer.path().loss;
        assert!((8.0..15.0).contains(&loss), "{loss}");
        for _ in 0..20 {
            viewer.packets = 0;
            viewer.take_video_packets();
        }
        assert!(viewer.path().loss < 1.0);
        Ok(())
    }

    fn delta(id: u32, packets: usize) -> Result<Vec<Bytes>> {
        shards(OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(2, 1920, 1080),
            codec: VideoCodec::H264,
            frame_id: id,
            timestamp_us: 0,
            captured_at: Instant::now(),
            fps: 60,
            is_keyframe: false,
            payload: Bytes::from(vec![7; packets * BODY - FRAME_INFO]),
        }, false)
    }

    fn place(packet: &Bytes) -> (usize, usize) {
        let number = |at: usize| usize::from(u16::from_be_bytes([packet[at], packet[at + 1]]));
        (number(6), number(8))
    }

    #[tokio::test]
    async fn a_repaired_group_counts_each_lost_packet_once() -> Result<()> {
        let (_host, mut viewer) = loopback_pair().await?;
        viewer.broken = false;
        let packets = delta(1, 16)?;
        // Three data packets of one group lost: the two repair packets fix two, a resend the third.
        let lost = |packet: &Bytes| matches!(place(packet), (0, 3 | 5 | 9));
        for packet in packets.iter().filter(|packet| !lost(packet)) {
            viewer.collect(packet)?;
        }
        let lost_at = Instant::now();
        viewer.assembly.get_mut(&1).unwrap().overtake(1, lost_at);
        let now = lost_at + REORDER;
        let asked = viewer.assembly.get_mut(&1).unwrap().request(now, Duration::from_millis(50)).unwrap();
        assert_eq!(asked.len(), 1, "{asked:?}");
        let resent = packets.iter().find(|packet| place(packet) == (0, usize::from(asked[0]))).unwrap();
        let frame = viewer.assembly.remove(&1).map(|mut frame| {
            frame.put(0, 16, usize::from(asked[0]), &resent[HEADER..]).map(|()| frame)
        }).unwrap()?;
        assert!(frame.finished());
        assert_eq!(frame.recovered as usize + frame.resent, 3);
        Ok(())
    }

    #[test]
    fn a_whole_frame_resend_is_not_asked_for_again_while_it_arrives() {
        let asked = Instant::now() - Duration::from_millis(70);
        let mut frame = Assembly::lost();
        frame.overtake(usize::MAX, asked);
        assert_eq!(frame.request(asked + REORDER, Duration::from_millis(60)), Some(vec![]));
        // The resend is paced: its first packet shows the frame's size 70 ms later.
        let arrived = Instant::now();
        frame.identify(40, false);
        assert_eq!(frame.request(arrived, Duration::from_millis(60)), None, "asked again for packets still on their way");
        assert!(frame.request(arrived + Duration::from_millis(61), Duration::from_millis(60)).is_some());
    }

    /// Every connection makes the viewer answer the host's greeting once; Wi-Fi may lose that.
    #[tokio::test]
    async fn a_lost_answer_does_not_cost_the_direct_link() -> Result<()> {
        let (host, viewer) = (UdpSocket::bind("127.0.0.1:0").await?, UdpSocket::bind("127.0.0.1:0").await?);
        let (host_addr, viewer_addr) = (host.local_addr()?, viewer.local_addr()?);
        let (to_host, to_viewer) = (UdpSocket::bind("127.0.0.1:0").await?, UdpSocket::bind("127.0.0.1:0").await?);
        let (host_side, viewer_side) = (to_host.local_addr()?, to_viewer.local_addr()?);
        tokio::spawn(async move {
            let (mut up, mut down, mut sent) = ([0; 1500], [0; 1500], 0);
            loop {
                tokio::select! {
                    Ok(len) = to_viewer.recv(&mut up) => {
                        sent += 1;
                        // The first packet asks, the second one answers.
                        if sent != 2 {
                            let _ = to_host.send_to(&up[..len], host_addr).await;
                        }
                    }
                    Ok(len) = to_host.recv(&mut down) => { let _ = to_viewer.send_to(&down[..len], viewer_addr).await; }
                }
            }
        });
        let (ready, host_ready) = oneshot::channel();
        let hosting = async {
            let link = RawLink::new(host, host_side, [1; 32], [2; 32], true).await;
            let _ = ready.send(link.is_ok());
            link
        };
        let viewing = async {
            let mut link = RawLink::new(viewer, viewer_side, [2; 32], [1; 32], false).await?;
            Ok(link.answer_until(host_ready).await?)
        };
        let (_host, answered) = tokio::try_join!(hosting, viewing)?;
        assert!(answered);
        Ok(())
    }

    #[tokio::test]
    async fn the_host_drops_resends_the_viewer_no_longer_waits_for() -> Result<()> {
        let (mut host, _viewer) = loopback_pair().await?;
        for packet in delta(1, 4)? {
            host.remember(1, packet);
        }
        host.queue_resend(&VideoNack { frame_id: 1, chunks: vec![] });
        let queued = host.resend.len();
        assert!(queued >= 4);
        for (at, _) in &mut host.resend {
            *at -= MAX_HOLD;
        }
        let sent = host.sent_packets;
        host.send_due_resends()?;
        assert!(host.resend.is_empty());
        assert_eq!(host.sent_packets, sent, "stale resends went out");
        Ok(())
    }

    #[test]
    fn an_eight_packet_frame_survives_any_two_losses() -> Result<()> {
        let payload = Bytes::from(vec![9; BODY * 8 - FRAME_INFO]);
        let packets = shards(OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(1, 1920, 1080),
            codec: VideoCodec::Hevc,
            frame_id: 3,
            timestamp_us: 0,
            captured_at: Instant::now(),
            fps: 60,
            is_keyframe: false,
            payload: payload.clone(),
        }, false)?;
        assert_eq!(packets.len(), 11);
        for first in 0..packets.len() {
            for second in first + 1..packets.len() {
                let mut frame = Assembly::new(9, false);
                for (shard, packet) in packets.iter().enumerate() {
                    if shard != first && shard != second {
                        frame.put(0, 9, shard, &packet[HEADER..])?;
                    }
                }
                assert_eq!(frame.groups_remaining, 0);
                assert_eq!(frame.frame(3)?.unwrap().payload, payload);
            }
        }
        Ok(())
    }

    #[test]
    fn raw_shards_recover_two_lost_data_packets_per_full_group() -> Result<()> {
        let payload = Bytes::from(
            (0..(BODY * 35))
                .map(|byte| (byte % 251) as u8)
                .collect::<Vec<_>>(),
        );
        let frame = OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(1, 1920, 1080),
            codec: VideoCodec::Hevc,
            frame_id: 7,
            timestamp_us: 900,
            captured_at: Instant::now(),
            fps: 60,
            is_keyframe: true,
            payload: payload.clone(),
        };
        let mut recovered = Assembly::new((payload.len() + FRAME_INFO).div_ceil(BODY), true);
        for datagram in shards(frame, false)? {
            let group = usize::from(u16::from_be_bytes(datagram[6..8].try_into()?));
            let shard = usize::from(u16::from_be_bytes(datagram[8..10].try_into()?));
            if group < 2 && matches!(shard, 3 | 8) {
                continue;
            }
            let count = (recovered.data - group * GROUP).min(GROUP);
            recovered.put(group, count, shard, &datagram[HEADER..])?;
        }
        assert_eq!(recovered.groups_remaining, 0);
        let assembled = recovered.frame(7)?.unwrap();
        assert_eq!(assembled.fec_recovered_shards, 4);
        assert_eq!(assembled.payload, payload);
        Ok(())
    }

    #[test]
    fn balanced_groups_repair_every_frame_size_for_the_same_packets() -> Result<()> {
        for data in 1..=48usize {
            let payload = Bytes::from((0..data * BODY - FRAME_INFO).map(|byte| (byte % 251) as u8).collect::<Vec<_>>());
            let frame = |id| OutboundVideoFrame {
                meta: FrameTelemetry::full_range_hardware(1, 1920, 1080),
                codec: VideoCodec::Hevc,
                frame_id: id,
                timestamp_us: 5,
                captured_at: Instant::now(),
                fps: 60,
                is_keyframe: false,
                payload: payload.clone(),
            };
            for repair in [Repair::Lossy, Repair::Deep] {
                let balanced = shards_in(frame(1), repair, true)?;
                assert!(balanced.len() <= data + data.div_ceil(GROUP) * MAX_PARITY, "{data} packets: {}", balanced.len());
                let groups = data.div_ceil(GROUP);
                let sizes: Vec<_> = (0..groups).map(|group| group_len(data, group, true)).collect();
                assert_eq!(sizes.iter().sum::<usize>(), data);
                assert!(sizes.iter().max().unwrap() - sizes.iter().min().unwrap() <= 1);
                // Losing as many packets of every group as it has repair packets is still repaired.
                let mut frame = Assembly::new(data, false);
                frame.balanced = true;
                for datagram in &balanced {
                    let group = usize::from(u16::from_be_bytes(datagram[6..8].try_into()?));
                    let shard = usize::from(u16::from_be_bytes(datagram[8..10].try_into()?));
                    if shard < parity_for(group_len(data, group, true), repair) {
                        continue;
                    }
                    frame.put(group, group_len(data, group, true), shard, &datagram[HEADER..])?;
                }
                assert_eq!(frame.groups_remaining, 0, "{data} packets, {repair:?}");
                assert_eq!(frame.frame(1)?.unwrap().payload, payload);
            }
        }
        Ok(())
    }

    #[test]
    fn eighteen_packets_survive_a_loss_the_fixed_groups_could_not_repair() -> Result<()> {
        // Five data packets lost from the first 16: fixed groups have four repair packets
        // there; balanced groups (9 + 9) lose four from one half and one from the other.
        let payload = Bytes::from((0..18 * BODY - FRAME_INFO).map(|byte| (byte % 251) as u8).collect::<Vec<_>>());
        let outbound = OutboundVideoFrame {
            meta: FrameTelemetry::full_range_hardware(1, 1920, 1080),
            codec: VideoCodec::Hevc,
            frame_id: 2,
            timestamp_us: 5,
            captured_at: Instant::now(),
            fps: 60,
            is_keyframe: false,
            payload: payload.clone(),
        };
        let repaired = |balanced: bool| -> Result<bool> {
            let mut frame = Assembly::new(18, false);
            frame.balanced = balanced;
            for datagram in shards_in(outbound.clone(), Repair::Lossy, balanced)? {
                let group = usize::from(u16::from_be_bytes(datagram[6..8].try_into()?));
                let shard = usize::from(u16::from_be_bytes(datagram[8..10].try_into()?));
                let start = (0..group).map(|g| group_len(18, g, balanced)).sum::<usize>();
                let count = group_len(18, group, balanced);
                if shard < count && [3, 4, 5, 6, 12].contains(&(start + shard)) {
                    continue;
                }
                frame.put(group, count, shard, &datagram[HEADER..])?;
            }
            Ok(frame.groups_remaining == 0)
        };
        assert!(!repaired(false)?);
        assert!(repaired(true)?);
        Ok(())
    }

    /// Real host and viewer loops over a link with delay and bursty loss both ways. Prints what
    /// the viewer would see. Run with --ignored --nocapture.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore]
    async fn freezes_on_a_lossy_link() -> Result<()> {
        #[cfg(target_os = "windows")]
        let _timer = crate::capture::WindowsTimerPeriod::new();
        let mut runs = tokio::task::JoinSet::new();
        for (rtt, mbps) in [(10, 12), (40, 4), (40, 12), (40, 24), (100, 12), (180, 12)] {
            // RTT=40/12 runs one link.
            if std::env::var("RTT").is_ok_and(|link| link != format!("{rtt}/{mbps}")) {
                continue;
            }
            // LOSS=0.005 runs one loss level: all of them at once overload a debug build.
            for loss in std::env::var("LOSS").map_or(vec![0.0, 0.001, 0.005, 0.02], |l| vec![l.parse().unwrap()]) {
                runs.spawn(async move { ((rtt, mbps), loss, lossy_session(rtt, mbps, loss, 30).await) });
            }
        }
        let mut lines = vec![];
        while let Some(run) = runs.join_next().await {
            let ((rtt, mbps), loss, seen) = run?;
            lines.push(((rtt, mbps, (loss * 1000.0) as u32), seen?));
        }
        lines.sort_by_key(|(key, _)| *key);
        for ((rtt, mbps, loss), seen) in lines {
            println!("{rtt:>3} ms {mbps:>2} Mbps {:.1}% loss: {seen}", f64::from(loss) / 10.0);
        }
        Ok(())
    }

    #[tokio::test]
    async fn only_a_viewer_that_understands_it_gets_the_deep_repair() -> Result<()> {
        let (mut host, _viewer) = loopback_pair().await?;
        host.balance_groups(true);
        host.update_remote_loss(6.0);
        host.update_radio_loss(6.0);
        assert_eq!(host.repair_level(), Repair::Lossy, "a viewer before 7.14");
        host.allow_deep_repair(true);
        assert_eq!(host.repair_level(), Repair::Deep);
        host.update_radio_loss(0.0);
        assert_eq!(host.repair_level(), Repair::Lossy, "loss from a full link");
        Ok(())
    }

    #[test]
    fn a_heavy_loss_is_asked_for_within_its_own_frame_and_once_more_soon_after() -> Result<()> {
        let (start, retry) = (Instant::now(), Duration::from_millis(60));
        let after = |ms| start + Duration::from_millis(ms);
        let part = vec![0; BODY];
        let mut frame = Assembly::new(9, false);
        frame.balanced = true;
        // Four missing may still be repaired by the packets to come; five can't be.
        for (shard, lost) in [(0, false), (5, false), (7, true)] {
            frame.put(0, 9, shard, &part)?;
            frame.note_gap(0, shard, start);
            assert_eq!(frame.losses[0].is_some(), lost, "after packet {shard}");
        }
        assert!(frame.request(after(3), retry).is_none(), "may only be reordered");
        let asked = frame.request(after(4), retry).unwrap();
        assert!(asked.starts_with(&[1, 2, 3, 4, 6]), "{asked:?}");
        assert!(frame.request(after(11), retry).is_none());
        assert_eq!(frame.request(after(12), retry), Some(asked), "the request or its answer may be lost too");
        assert!(frame.request(after(71), retry).is_none(), "then a round trip apart, as before");
        assert!(frame.request(after(72), retry).is_some());
        Ok(())
    }

    /// The same loops over `screen_sim`'s Wi-Fi: stalls and jitter as well as loss. Run one
    /// link at a time with WIFI="crowded 2.4 GHz"; MBPS sets the bitrate.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore]
    async fn freezes_on_wifi() -> Result<()> {
        #[cfg(target_os = "windows")]
        let _timer = crate::capture::WindowsTimerPeriod::new();
        // SMOOTHEST=1 measures that choice.
        SMOOTHEST.store(std::env::var("SMOOTHEST").is_ok(), Ordering::Relaxed);
        let mbps = std::env::var("MBPS").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
        // The 2026-12-22 report: gaps of one to three seconds, then everything at once.
        let gaps = Link {
            name: "gaps",
            one_way: 50_000.0,
            jitter: 5_000.0,
            stall_every: 6_000_000.0,
            stall_len: (1_000_000.0, 3_000_000.0),
            loss: 0.02,
            burst: 4.0,
            ..Link::default()
        };
        // The 2026-12-23 report: hardly any silence, but steady loss and a delay that swings.
        let steady_loss = Link {
            name: "steady loss",
            one_way: 30_000.0,
            jitter: 10_000.0,
            swing: 100_000.0,
            loss: 0.03,
            burst: 3.0,
            outage_every: 20_000_000.0,
            outage_len: 4_000_000.0,
            outage_loss: 0.12,
            ..Link::default()
        };
        for link in crate::presenter::screen_sim::links().into_iter().chain([gaps, steady_loss]) {
            if std::env::var("WIFI").is_ok_and(|name| name != link.name) {
                continue;
            }
            let run = |seed| Box::pin(session_over(&link, mbps, 30, seed));
            let (a, b, c) = tokio::try_join!(run(1), run(2), run(3))?;
            for seen in [a, b, c] {
                println!("{:<20} {mbps} Mbps: {seen}", link.name);
            }
        }
        Ok(())
    }

    struct Seen {
        seconds: u64,
        shown: usize,
        sent: u32,
        /// Pictures that stayed on screen for over 2.5 frames, before playout smoothing.
        freezes: usize,
        frozen: Duration,
        longest: Duration,
        keyframes: u32,
        hitches: u32,
        delay: Duration,
        wire_packets: u64,
    }

    impl std::fmt::Display for Seen {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let per_minute = |count: f64| count * 60.0 / self.seconds as f64;
            write!(
                f,
                "{:>5.1}% shown, {:>5.1} freezes/min ({:>6.0} ms/min, longest {:>3.0} ms), {:>5.1} new pictures/min, after smoothing {:>5.1} hitches/min at +{:.1} ms, {} packets",
                100.0 * self.shown as f64 / f64::from(self.sent),
                per_minute(self.freezes as f64),
                per_minute(self.frozen.as_secs_f64() * 1000.0),
                self.longest.as_secs_f64() * 1000.0,
                per_minute(f64::from(self.keyframes)),
                per_minute(f64::from(self.hitches)),
                self.delay.as_secs_f64() * 1000.0,
                self.wire_packets,
            )
        }
    }

    /// Carries every datagram over `link`, in order as Wi-Fi does.
    fn lossy_hop(from: Arc<UdpSocket>, to: Arc<UdpSocket>, addr: SocketAddr, link: Link, seed: u64) -> Arc<AtomicU64> {
        let carried = Arc::new(AtomicU64::new(0));
        let (queue, mut due) = tokio::sync::mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
        let count = Arc::clone(&carried);
        tokio::spawn(async move {
            let (mut rng, mut channel, origin) = (Rng((seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)), Channel::new(), Instant::now());
            let (mut bytes, mut last) = ([0; 1500], origin);
            while let Ok(len) = from.recv(&mut bytes).await {
                count.fetch_add(1, Ordering::Relaxed);
                if let Some(at) = channel.carry(&link, origin.elapsed().as_micros() as f64, &mut rng) {
                    last = last.max(origin + Duration::from_micros(at as u64));
                    let _ = queue.send((last, bytes[..len].to_vec()));
                }
            }
        });
        tokio::spawn(async move {
            while let Some((at, bytes)) = due.recv().await {
                if at > Instant::now() {
                    tokio::time::sleep_until(at.into()).await;
                }
                let _ = to.send_to(&bytes, addr).await;
            }
        });
        carried
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn guests_talk_click_and_are_removed_by_the_host() -> Result<()> {
        use super::super::*;
        use crate::social::{Body, EVERYONE, HOST, SocialMessage, decode, message};
        let config = NetworkConfig::default();
        let state = HostControl::new(&config);
        let (host_events, mut host_seen) = mpsc::unbounded_channel();
        let (_frames, frames_rx) = watch::channel(None);
        let room = Arc::new(Room { token: "".into(), state: state.clone(), config, frames: frames_rx, audio: broadcast::channel(8).0, events: host_events.clone(), region: None });
        let mut guests = vec![];
        for index in 0..2 {
            let (host, viewer) = (UdpSocket::bind("127.0.0.1:0").await?, UdpSocket::bind("127.0.0.1:0").await?);
            let (host_addr, viewer_addr) = (host.local_addr()?, viewer.local_addr()?);
            let (host, viewer) = tokio::try_join!(
                RawLink::new(host, viewer_addr, [1; 32], [2; 32], true),
                RawLink::new(viewer, host_addr, [2; 32], [1; 32], false),
            )?;
            let (control, control_rx) = mpsc::channel(8);
            let (social, social_rx) = mpsc::channel(SOCIAL_BUFFER);
            let (rumble, rumble_rx) = watch::channel(crate::haptics::Rumble::default());
            state.0.slots.lock().unwrap()[index] =
                Some(Player::new(iroh::SecretKey::generate().public(), control, social, rumble, vec![VideoCodec::Hevc]));
            let slot = Slot { state: state.clone(), index, events: host_events.clone(), _permit: Arc::clone(&state.0.permits).acquire_owned().await? };
            let room = Arc::clone(&room);
            tokio::spawn(async move { room.stream(host, slot, control_rx, social_rx, rumble_rx).await });
            let (input, input_rx) = mpsc::channel(8);
            let (social, social_rx) = mpsc::channel(8);
            let (events, seen) = mpsc::unbounded_channel();
            let telemetry = Telemetry::default();
            let shared = telemetry.clone();
            let watching = tokio::spawn(async move {
                let (_controls, controls) = mpsc::channel(1);
                client_stream(viewer, input_rx, controls, social_rx, vec![], &events, &shared).await
            });
            guests.push((input, social, seen, telemetry, watching));
        }
        async fn next(seen: &mut mpsc::UnboundedReceiver<NetworkEvent>, what: &str, wanted: impl Fn(&NetworkEvent) -> bool) -> NetworkEvent {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let event = seen.recv().await.expect(what);
                    if wanted(&event) {
                        return event;
                    }
                }
            }).await.unwrap_or_else(|_| panic!("no {what}"))
        }
        let people = |event: &NetworkEvent, count: usize| matches!(event, NetworkEvent::Social(bytes)
            if matches!(decode(bytes), Some((HOST, _, Body::Message(SocialMessage::Roster { people, .. }))) if people.iter().filter(|person| person.social).count() == count));
        for guest in &mut guests {
            next(&mut guest.2, "list of three people", |event| people(event, 3)).await;
        }

        // Said to everyone, with a false name: the host and the other guest hear guest 0.
        let chat = SocialMessage::Chat { text: "hello".into(), id: 1, reply: None };
        guests[0].1.send(message(EVERYONE, &chat)).await?;
        let said = |event: &NetworkEvent| matches!(event, NetworkEvent::Social(bytes)
            if matches!(decode(bytes), Some((0, EVERYONE, Body::Message(SocialMessage::Chat { text, .. }))) if text == "hello"));
        next(&mut host_seen, "chat at the host", said).await;
        next(&mut guests[1].2, "chat at the other guest", said).await;

        // Only people in the voice chat get voices.
        let voice = |event: &NetworkEvent| matches!(event, NetworkEvent::Social(bytes) if bytes.first() == Some(&(ChannelId::Voice as u8)));
        let spoken = Bytes::from_static(&[ChannelId::Voice as u8, HOST, EVERYONE, 0, 1, 2, 3]);
        ensure!(!state.send_social(&spoken), "nobody is in the voice chat yet");
        guests[1].1.send(message(HOST, &SocialMessage::Voice { joined: true, muted: false })).await?;
        next(&mut host_seen, "voice state", |event| matches!(event, NetworkEvent::Social(bytes)
            if matches!(decode(bytes), Some((_, _, Body::Message(SocialMessage::Roster { people, .. }))) if people.iter().any(|person| person.id == 1 && person.voice)))).await;
        ensure!(state.send_social(&spoken));
        next(&mut guests[1].2, "voice at the guest", voice).await;

        // A click always arrives after the position it belongs to.
        let packet = |seq, event| InputPacket { seq, client_ts_us: 0, event };
        guests[1].0.send(packet(1, InputEvent::MouseMoveAbs { x_norm: 0.25, y_norm: 0.5 })).await?;
        guests[1].0.send(packet(2, InputEvent::MouseButton { button: 0, pressed: true })).await?;
        let mut placed = 0;
        loop {
            match next(&mut host_seen, "click", |event| matches!(event, NetworkEvent::PlayerInput { .. })).await {
                NetworkEvent::PlayerInput { slot: 1, packet: InputPacket { event: InputEvent::MouseMoveAbs { .. }, .. } } => placed += 1,
                NetworkEvent::PlayerInput { slot: 1, packet: InputPacket { event: InputEvent::MouseButton { .. }, .. } } => break,
                _ => {}
            }
        }
        ensure!(placed >= 1, "the click came first");

        // A removed guest ends cleanly and learns why; the other one stays.
        ensure!(state.remove(1) && !state.remove(3));
        let removed = guests.pop().unwrap();
        tokio::time::timeout(Duration::from_secs(5), removed.4).await???;
        assert_eq!(removed.3.lock().await.last_error.as_deref(), Some(REMOVED));
        next(&mut host_seen, "leave", |event| matches!(event, NetworkEvent::PlayerPresence(presence) if presence.slot == 1 && !presence.joined)).await;
        ensure!(state.0.ask_everyone.load(Ordering::Acquire) && !guests[0].4.is_finished());
        Ok(())
    }

    /// Connects both ends. As in `setup`, the viewer goes on answering until the host is ready
    /// too: the host repeats its greeting when the viewer's last answer was lost.
    async fn greet(host: (UdpSocket, SocketAddr), viewer: (UdpSocket, SocketAddr)) -> Result<(RawLink, RawLink)> {
        let (ready, host_ready) = oneshot::channel();
        tokio::try_join!(
            async {
                let link = RawLink::new(host.0, host.1, [1; 32], [2; 32], true).await;
                let _ = ready.send(());
                link
            },
            async {
                let mut link = RawLink::new(viewer.0, viewer.1, [2; 32], [1; 32], false).await?;
                let _ = link.answer_until(host_ready).await;
                Ok(link)
            },
        )
    }

    /// Delay and loss in bursts of two on average.
    async fn lossy_session(rtt_ms: u64, mbps: u32, loss: f64, seconds: u64) -> Result<Seen> {
        let link = Link { one_way: rtt_ms as f64 * 500.0, loss, burst: 2.0, ..Link::default() };
        session_over(&link, mbps, seconds, rtt_ms + u64::from(mbps)).await
    }

    async fn session_over(link: &Link, mbps: u32, seconds: u64, seed: u64) -> Result<Seen> {
        use super::super::*;
        let host = UdpSocket::bind("127.0.0.1:0").await?;
        let viewer = UdpSocket::bind("127.0.0.1:0").await?;
        let to_host = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
        let to_viewer = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
        let (host_addr, viewer_addr) = (host.local_addr()?, viewer.local_addr()?);
        let (host_side, viewer_side) = (to_host.local_addr()?, to_viewer.local_addr()?);
        let wire = lossy_hop(Arc::clone(&to_host), Arc::clone(&to_viewer), viewer_addr, link.clone(), seed);
        lossy_hop(to_viewer, to_host, host_addr, link.clone(), 99 + seed);
        let (mut host, mut viewer) = greet((host, host_side), (viewer, viewer_side)).await?;
        // GROUPS=fixed measures the layout before 7.0.9.
        let balanced = std::env::var("GROUPS").map_or(true, |groups| groups != "fixed");
        host.balance_groups(balanced);
        viewer.balance_groups(balanced);
        // REPAIR=old measures the most repair before 7.14.
        let deep = std::env::var("REPAIR").map_or(true, |repair| repair != "old");
        host.allow_deep_repair(deep);

        let rate = mbps * 1_000_000;
        let config = NetworkConfig { max_bitrate_bps: rate, initial_bitrate_bps: rate, upload_budget_bps: None, strict_upload_bps: None, ..Default::default() };
        let state = HostControl::new(&config);
        // The loss of these links never comes from the rate.
        state.0.radio_loss.store(deep, Ordering::Relaxed);
        let (control, control_rx) = mpsc::channel(8);
        let (social, social_rx) = mpsc::channel(8);
        let (rumble, rumble_rx) = watch::channel(crate::haptics::Rumble { large: 0, small: 0, pad: 0 });
        state.0.slots.lock().unwrap()[0] =
            Some(Player::new(iroh::SecretKey::generate().public(), control, social, rumble, vec![VideoCodec::Hevc]));
        let (host_events, mut host_seen) = mpsc::unbounded_channel();
        let slot = Slot { state: state.clone(), index: 0, events: host_events.clone(), _permit: Arc::clone(&state.0.permits).acquire_owned().await? };
        let (frames, frames_rx) = watch::channel(None);
        let room = Room { token: "".into(), state, config, frames: frames_rx, audio: broadcast::channel(8).0, events: host_events, region: None };
        let hosting = tokio::spawn(async move { room.stream(host, slot, control_rx, social_rx, rumble_rx).await });
        let (viewer_events, mut viewer_seen) = mpsc::unbounded_channel();
        let watching = tokio::spawn(async move {
            let (_input, input) = mpsc::channel(1);
            let (_controls, controls) = mpsc::channel(1);
            let (_social, social) = mpsc::channel(1);
            client_stream(viewer, input, controls, social, vec![], &viewer_events, &Telemetry::default()).await
        });

        let origin = Instant::now();
        let encoding = tokio::spawn(async move {
            let mut clock = tokio::time::interval(Duration::from_micros(16_667));
            let (mut id, mut keyframe, mut keyframes) = (0u32, true, 0);
            while origin.elapsed().as_secs() < seconds {
                clock.tick().await;
                while let Ok(event) = host_seen.try_recv() {
                    keyframe |= matches!(event, NetworkEvent::KeyframeRequested { .. });
                }
                id += 1;
                keyframes += u32::from(keyframe);
                frames.send_replace(Some(OutboundVideoFrame {
                    meta: FrameTelemetry::full_range_hardware(1, 1920, 1080),
                    codec: VideoCodec::Hevc,
                    frame_id: id,
                    timestamp_us: origin.elapsed().as_micros() as u64,
                    captured_at: Instant::now(),
                    fps: 60,
                    is_keyframe: std::mem::take(&mut keyframe),
                    // What the encoders make of their bitrate: see `gpu_encoders_1080p60_in_real_time`.
                    payload: Bytes::from(vec![7; (rate / 480) as usize * 8 / 10]),
                }));
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
            (id, keyframes)
        });
        let mut arrivals: Vec<(Instant, u64)> = vec![];
        let (sent, keyframes) = {
            tokio::pin!(encoding);
            loop {
                tokio::select! {
                    done = &mut encoding => break done?,
                    Some(event) = viewer_seen.recv() => if let NetworkEvent::VideoFramePending(queue) = event
                        && let Some(frame) = queue.lock().unwrap().pop_front()
                    {
                        arrivals.push((Instant::now(), frame.timestamp_us));
                    },
                }
            }
        };
        if hosting.is_finished() {
            bail!("the host ended early: {:?}", hosting.await?);
        }
        if watching.is_finished() {
            bail!("the viewer ended early: {:?}", watching.await?);
        }
        hosting.abort();
        watching.abort();
        let gaps: Vec<_> = arrivals.windows(2).map(|pair| pair[1].0 - pair[0].0).filter(|gap| *gap > Duration::from_micros(41_667)).collect();
        let (hitches, delay) = crate::presenter::replay_playout(&arrivals, Duration::from_micros(16_667));
        Ok(Seen {
            seconds,
            shown: arrivals.len(),
            sent,
            freezes: gaps.len(),
            frozen: gaps.iter().sum(),
            longest: gaps.iter().copied().max().unwrap_or_default(),
            keyframes: keyframes - 1,
            hitches,
            delay,
            wire_packets: wire.load(Ordering::Relaxed),
        })
    }
}

impl Assembly {
    fn new(data: usize, keyframe: bool) -> Self {
        let groups = data.div_ceil(GROUP);
        Self {
            data,
            keyframe,
            groups_remaining: groups,
            groups: vec![vec![]; groups],
            started: Instant::now(),
            recovered: 0,
            resent: 0,
            losses: vec![None; groups],
            balanced: false,
            deep: false,
        }
    }

    /// A frame of which nothing arrived: its size is unknown until a resend shows it.
    fn lost() -> Self {
        Self {
            data: 0,
            groups: vec![vec![]],
            groups_remaining: 1,
            losses: vec![None],
            ..Self::new(1, false)
        }
    }

    fn identify(&mut self, data: usize, keyframe: bool) {
        // The whole frame is on its way, paced: ask again only a retry after it started
        // arriving. The give-up clock keeps running from the first loss.
        let loss = self.losses[0].map(|loss| Loss { asked: Some(Instant::now()), echoed: true, ..loss });
        *self = Self { started: self.started, balanced: self.balanced, ..Self::new(data, keyframe) };
        self.losses.fill(loss);
    }

    fn finished(&self) -> bool {
        self.groups_remaining == 0
    }

    /// Data packets in `group` (1 for an unknown frame, so it never looks complete).
    fn count(&self, group: usize) -> usize {
        group_len(self.data.max(1), group, self.balanced)
    }

    fn complete(&self, group: usize) -> bool {
        let parts = &self.groups[group];
        !parts.is_empty() && parts[..self.count(group)].iter().all(Option::is_some)
    }

    /// Marks the incomplete groups before `group` as lost.
    fn overtake(&mut self, group: usize, now: Instant) {
        for index in 0..group.min(self.groups.len()) {
            if self.losses[index].is_none() && !self.complete(index) {
                self.losses[index] = Some(Loss { since: now, asked: None, echoed: false, packets: 0 });
            }
        }
    }

    /// Marks `group` as lost once more packets before `shard` are missing than it has repair
    /// packets for. A small frame is one block, so nothing else shows this before the next frame.
    fn note_gap(&mut self, group: usize, shard: usize, now: Instant) {
        let before = self.groups[group].iter().take(shard).filter(|part| part.is_none()).count();
        let repair = if self.deep { parity_for(self.count(group), Repair::Deep) } else { COMMON_PARITY };
        if before > repair && self.losses[group].is_none() && !self.complete(group) {
            self.losses[group] = Some(Loss { since: now, asked: None, echoed: false, packets: 0 });
        }
    }

    fn lost_for(&self, now: Instant) -> Duration {
        (0..self.groups.len())
            .filter(|&group| !self.complete(group))
            .filter_map(|group| self.losses[group])
            .map(|loss| now.duration_since(loss.since))
            .max()
            .unwrap_or_default()
    }

    /// The data packets to ask for now, by number; an empty list means the whole frame.
    fn request(&mut self, now: Instant, retry: Duration) -> Option<Vec<u16>> {
        let mut chunks = vec![];
        let mut due = false;
        for group in 0..self.groups.len() {
            let Some(loss) = self.losses[group] else { continue };
            if self.complete(group)
                || now.duration_since(loss.since) < REORDER
                || loss.asked.is_some_and(|asked| {
                    let echo = !loss.echoed && self.data != 0;
                    now.duration_since(asked) < if echo { ECHO.min(retry) } else { retry }
                })
            {
                continue;
            }
            due = true;
            let mut packets = 0;
            if self.data != 0 {
                let count = self.count(group);
                let parts = &self.groups[group];
                let has = |shard: usize| parts.get(shard).is_some_and(Option::is_some);
                packets = count - parts.iter().flatten().count();
                chunks.extend((0..count).filter(|&shard| !has(shard)).take(packets).map(|shard| (group * GROUP + shard) as u16));
            }
            self.losses[group] = Some(Loss { asked: Some(now), echoed: loss.asked.is_some(), packets: loss.packets.max(packets), ..loss });
        }
        due.then_some(chunks)
    }

    fn age(&self) -> Duration {
        if self.keyframe {
            KEYFRAME_AGE
        } else {
            DELTA_AGE
        }
    }

    fn missing(&self) -> usize {
        self.groups
            .iter()
            .enumerate()
            .map(|(index, group)| {
                let count = group_len(self.data, index, self.balanced);
                count - group.iter().take(count).flatten().count()
            })
            .sum()
    }

    fn put(&mut self, group: usize, count: usize, shard: usize, bytes: &[u8]) -> Result<()> {
        let parts = &mut self.groups[group];
        if parts.is_empty() {
            parts.resize_with(count + MAX_PARITY, || None);
        }
        if parts[..count].iter().all(Option::is_some) {
            return Ok(());
        }
        if parts[shard].is_none() {
            parts[shard] = Some(bytes.to_vec());
        }
        if parts.iter().flatten().count() >= count {
            let missing = parts[..count]
                .iter()
                .filter(|piece| piece.is_none())
                .count();
            if missing > 0 {
                coder(count, MAX_PARITY).reconstruct_data(parts)?;
            }
            self.recovered += missing as u32;
            self.resent += self.losses[group].map_or(0, |loss| loss.packets);
            self.groups_remaining -= 1;
        }
        Ok(())
    }

    fn frame(self, frame_id: u32) -> Result<Option<ReassembledFrame>> {
        let mut bytes = BytesMut::with_capacity(self.data * BODY);
        for (index, group) in self.groups.into_iter().enumerate() {
            let count = group_len(self.data, index, self.balanced);
            for part in group.into_iter().take(count).flatten() {
                bytes.extend_from_slice(&part);
            }
        }
        let (codec, timestamp_us) = (bytes[0], u64::from_be_bytes(bytes[1..9].try_into()?));
        let len = u32::from_be_bytes(bytes[9..13].try_into()?) as usize;
        let Some(meta) = FrameTelemetry::decode(&bytes[13..FRAME_INFO]) else {
            return Ok(None);
        };
        if len > bytes.len() - FRAME_INFO {
            return Ok(None);
        }
        Ok(Some(ReassembledFrame {
            frame_id,
            codec,
            timestamp_us,
            is_keyframe: self.keyframe,
            fec_recovered_shards: self.recovered,
            meta,
            payload: bytes.freeze().slice(FRAME_INFO..FRAME_INFO + len),
        }))
    }
}
