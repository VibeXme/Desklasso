use anyhow::{Context, Result, bail, ensure};
use bytes::{BufMut, Bytes, BytesMut};
use iroh::endpoint::Connection;
use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    Candidate, Event, IceConnectionState, Input, Output, Rtc,
    bwe::{Bitrate, BweKind},
    change::{SdpAnswer, SdpOffer},
    channel::{ChannelConfig, ChannelId as DataChannel, Reliability},
    format::Codec,
    media::{Direction, KeyframeRequestKind, MediaKind, MediaTime, Mid},
    net::{Protocol, Receive},
    rtp::{Extension, ExtensionSerializer, ExtensionValues},
};
use tokio::net::UdpSocket;

use super::{INPUT_COPIES, Incoming, Path, StreamTransport, setup};
use crate::{
    network::{ConnectionPath, NetworkConfig, OutboundVideoFrame},
    protocol::{
        AudioCodec, AudioPacket, AudioPacketHeader, ChannelId, ControlMessage, InputPacket,
        ReassembledFrame, VideoCodec,
    },
    stun::{canonical_addr, socket_target},
    telemetry::{FrameTelemetry, TELEMETRY_LEN},
    turn_relay::TurnRelay,
};

const CONTROL: &str = "vmax-control";
const MOTION: &str = "vmax-motion";
const EXT_ID: u8 = 9;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(9);
// One recovered loss releases every frame held behind it in a single drain: up to str0m's 32.
const PENDING_FRAMES: usize = 40;
// A keyframe's tail drains in well under this; a longer wait means the path is stuck.
const SEND_QUEUE_LIMIT: Duration = Duration::from_millis(100);
/// iroh's QUIC holds up to 1 MiB of datagrams before it drops the oldest: 8 s at 1 Mbps.
pub(super) const CARRIER_DATAGRAM_BUFFER: usize = 1024 * 1024;
/// Video waiting in the carrier is held to this long at the current rate, with a floor that
/// still lets a keyframe through.
const CARRIER_QUEUE_LIMIT: Duration = Duration::from_millis(150);
const MIN_CARRIER_QUEUE_BYTES: usize = 64 * 1024;
/// What the data channels may hold in all, and how much of it chat, files, voice and motion may
/// take. The rest is kept for controls and clicks, which end the session when they find no room.
const CHANNEL_BUFFER: usize = 512 * 1024;
const DROPPABLE_BUFFER: usize = 256 * 1024;

pub(super) struct RtcLink {
    /// Boxed, as each async step that passes this on keeps its own copy of it on the stack.
    rtc: Box<Rtc>,
    udp: UdpSocket,
    local: Vec<SocketAddr>,
    turn: Option<TurnRelay>,
    remote_turn: Option<SocketAddr>,
    /// The way through iroh when no direct one works. Browser guests have none.
    carrier: Option<Connection>,
    virtual_local: SocketAddr,
    virtual_remote: SocketAddr,
    path: Path,
    video: Option<Mid>,
    audio: Option<Mid>,
    control: Option<DataChannel>,
    motion: Option<DataChannel>,
    queue: VecDeque<Incoming>,
    pending_frames: VecDeque<ReassembledFrame>,
    received: u64,
    sent: u64,
    receive_base: u64,
    receive_bytes_base: u64,
    received_video_bytes: u64,
    send_base: u64,
    configured_rate: u32,
    connected: bool,
    video_needs_sync: bool,
    video_payload_types: [bool; 128],
    mark: crate::qos::Mark,
    /// Keep a copy of the data channel packets that `drain` sends.
    copy_input: bool,
    /// Copies of sent packets; DTLS and SCTP drop the ones that were not needed.
    copies: Vec<(Instant, SocketAddr, SocketAddr, Vec<u8>)>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Description<T> {
    sdp: T,
    turn: Option<SocketAddr>,
}

impl RtcLink {
    pub(super) async fn connect(
        udp: UdpSocket,
        carrier: Connection,
        mut signaling: setup::Exchange,
        config: &NetworkConfig,
        host: bool,
        relay_only: bool,
    ) -> Result<Self> {
        let grant = signaling.turn().cloned();
        let regional_stun = grant
            .as_ref()
            .map(|grant| vec![format!("{}:{}", grant.domain, grant.udp_port)]);
        let stun = regional_stun.as_deref().unwrap_or(&config.stun_servers);
        let (candidates, turn) = tokio::join!(
            crate::wan_transport::gather_candidates_with_upnp(&udp, stun, config.enable_stun && !relay_only),
            async {
                // Forced relay tries the host's own relays first, but still falls back
                // to the shared regional relay: with neither, media rides the slow
                // public carrier relay and sessions drop.
                if config.relay_plan.prefer_custom
                    && let Some(turn) =
                        TurnRelay::configured(config.custom_turn.clone(), config.relay_plan.clone()).await
                {
                    return Some(turn);
                }
                if let Some(grant) = grant
                    && grant.expires_at
                        > std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs()
                    && let Some(turn) = TurnRelay::regional(
                        &grant.domain,
                        grant.udp_port,
                        grant.tls_port,
                        grant.username,
                        grant.password,
                    )
                    .await
                {
                    return Some(turn);
                }
                if config.relay_plan.prefer_custom {
                    return None; // own relays were already tried above
                }
                TurnRelay::configured(config.custom_turn.clone(), config.relay_plan.clone()).await
            },
        );
        let own_turn = turn.as_ref().and_then(TurnRelay::local_addr);
        let mut link = Self::with_routes(udp, Some(carrier), candidates, turn, config, host, relay_only).await?;
        if host {
            let mut change = link.rtc.sdp_api();
            link.video =
                Some(change.add_media(MediaKind::Video, Direction::SendOnly, None, None, None));
            link.audio =
                Some(change.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None));
            change.add_channel(CONTROL.into());
            change.add_channel_with_config(ChannelConfig {
                label: MOTION.into(),
                ordered: false,
                reliability: Reliability::MaxRetransmits { retransmits: 0 },
                ..Default::default()
            });
            let (sdp, pending) = change.apply().context("Could not create a WebRTC offer")?;
            link.drain().await?;
            signaling
                .send(&Description {
                    sdp,
                    turn: own_turn,
                })
                .await?;
            let answer: Description<SdpAnswer> = signaling.recv().await?;
            link.remote_turn = answer.turn;
            link.rtc.sdp_api().accept_answer(pending, answer.sdp)?;
            link.drain().await?;
        } else {
            let offer: Description<SdpOffer> = signaling.recv().await?;
            link.remote_turn = offer.turn;
            let sdp = link.rtc.sdp_api().accept_offer(offer.sdp)?;
            link.drain().await?;
            signaling
                .send(&Description {
                    sdp,
                    turn: own_turn,
                })
                .await?;
        }
        signaling.finish().await?;
        link.opened(CONNECT_TIMEOUT).await?;
        Ok(link)
    }

    /// Answers a web browser's offer. It can reach this PC directly or through the host's own TURN relay.
    pub(super) async fn answer_browser(udp: UdpSocket, config: &NetworkConfig, offer: &str) -> Result<(Self, String)> {
        let offer = SdpOffer::from_sdp_string(&usable_candidates(offer)).context("The browser's offer is damaged")?;
        let (candidates, turn) = tokio::join!(
            crate::wan_transport::gather_candidates_with_upnp(&udp, &config.stun_servers, config.enable_stun && !config.relay_only),
            TurnRelay::configured(config.custom_turn.clone(), config.relay_plan.clone()),
        );
        ensure!(turn.is_some() || !config.relay_only, "The host allows only relayed connections and has no relay of its own for browsers");
        let mut link = Self::with_routes(udp, None, candidates, turn, config, true, config.relay_only).await?;
        let answer = link.rtc.sdp_api().accept_offer(offer)?;
        link.drain().await?;
        Ok((link, answer.to_sdp_string()))
    }

    /// Waits until media and both data channels can be used.
    pub(super) async fn opened(&mut self, limit: Duration) -> Result<()> {
        tokio::time::timeout(limit, async {
            while !self.connected || self.control.is_none() || self.motion.is_none() {
                self.pump().await?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("WebRTC ICE or DTLS handshake timed out")?
    }

    async fn with_routes(
        udp: UdpSocket,
        carrier: Option<Connection>,
        candidates: crate::stun::IceCandidates,
        turn: Option<TurnRelay>,
        config: &NetworkConfig,
        host: bool,
        relay_only: bool,
    ) -> Result<Self> {
        let own_turn = turn.as_ref().and_then(TurnRelay::local_addr);
        let virtual_local = virtual_addr(host);
        let virtual_remote = virtual_addr(!host);
        // The virtual ICE pair puts an entire encrypted RTP packet inside an
        // Iroh datagram. Reserve room for SRTP and the custom frame extension.
        let carrier_mtu = carrier
            .as_ref()
            .and_then(Connection::max_datagram_size)
            .unwrap_or(str0m::DATAGRAM_MTU_TARGET);
        let target_mtu = carrier_mtu
            .saturating_sub(80)
            .clamp(str0m::DATAGRAM_MTU_TARGET_MIN, 1070);
        // The carrier's round trip from before any video: the base a queue is measured against.
        let setup_rtt = carrier
            .as_ref()
            .and_then(|carrier| carrier.paths().iter().find(|path| path.is_selected()).map(|path| path.rtt()))
            .unwrap_or_default();
        let rtc = Rtc::builder()
            .set_mtu(target_mtu..=carrier_mtu.max(target_mtu))
            .clear_codecs()
            .enable_h264(true)
            .enable_h265(true)
            .enable_opus(true, false)
            .set_extension(
                EXT_ID,
                Extension::with_serializer("urn:vmax:frame-meta:1", MetaExtension),
            )
            .set_reordering_size_video(32)
            .set_sctp_max_buffered_amount(CHANNEL_BUFFER)
            .set_stats_interval(Some(Duration::from_millis(500)))
            .enable_bwe(Some(Bitrate::bps(u64::from(config.initial_bitrate_bps))))
            .build(Instant::now());
        let mut link = Self {
            rtc: Box::new(rtc),
            udp,
            local: candidates.lan_addrs.clone(),
            turn,
            remote_turn: None,
            carrier,
            virtual_local,
            virtual_remote,
            path: Path {
                kind: ConnectionPath::DirectInternet,
                address: None,
                rtt: setup_rtt,
                loss: 0.0,
                estimate: None,
            },
            video: None,
            audio: None,
            control: None,
            motion: None,
            queue: VecDeque::new(),
            pending_frames: VecDeque::new(),
            received: 0,
            sent: 0,
            receive_base: 0,
            receive_bytes_base: 0,
            received_video_bytes: 0,
            send_base: 0,
            configured_rate: 0,
            connected: false,
            video_needs_sync: true,
            video_payload_types: [false; 128],
            mark: Default::default(),
            copy_input: false,
            copies: Vec::new(),
        };
        link.drain().await?;
        if !relay_only {
            for addr in &candidates.lan_addrs {
                if let Ok(candidate) = Candidate::host(*addr, "udp") {
                    link.rtc.add_local_candidate(candidate);
                    link.drain().await?;
                }
            }
            for addr in [candidates.public_reflexive, candidates.upnp_mapped, candidates.public_reflexive_v6]
                .into_iter()
                .flatten()
            {
                if let Some(base) = link
                    .local
                    .iter()
                    .copied()
                    .find(|base| base.is_ipv6() == addr.is_ipv6())
                    && let Ok(candidate) = Candidate::server_reflexive(addr, base, "udp")
                {
                    link.rtc.add_local_candidate(candidate);
                    link.drain().await?;
                }
            }
        }
        if let Some(addr) = own_turn {
            link.rtc
                .add_local_candidate(Candidate::relayed(addr, addr, "udp")?);
            link.drain().await?;
        }
        // Keep a relay route available even for installations without TURN
        // credentials. The browser-independent RTC stack still authenticates
        // and encrypts its SRTP and SCTP traffic end to end over this carrier.
        if link.carrier.is_some() {
            link.rtc
                .add_local_candidate(Candidate::relayed(virtual_local, virtual_local, "udp")?);
            link.drain().await?;
        }
        Ok(link)
    }

    async fn drain(&mut self) -> Result<Instant> {
        loop {
            match self.rtc.poll_output()? {
                Output::Timeout(deadline) => return Ok(deadline),
                Output::Event(event) => self.event(event)?,
                Output::Transmit(packet) => {
                    let source = canonical_addr(packet.source);
                    let target = canonical_addr(packet.destination);
                    // First byte 20..=63 is DTLS (RFC 7983), which carries the data channels.
                    if self.copy_input && packet.contents.first().is_some_and(|b| (20..=63).contains(b)) {
                        let now = Instant::now();
                        for delay in INPUT_COPIES {
                            self.copies.push((now + delay, source, target, packet.contents.to_vec()));
                        }
                    }
                    self.transmit(source, target, &packet.contents).await?;
                }
            }
        }
    }

    async fn transmit(&mut self, source: SocketAddr, target: SocketAddr, bytes: &[u8]) -> Result<()> {
        if source == self.virtual_local {
            if target == self.virtual_remote
                && let Some(carrier) = &self.carrier
            {
                let _ = carrier.send_datagram(Bytes::copy_from_slice(bytes));
            }
        } else if target != self.virtual_remote {
            if let Some(allocation) = self
                .turn
                .as_ref()
                .filter(|turn| turn.local_addr() == Some(source))
            {
                if crate::turn_relay::is_public_peer(target) {
                    let _ = allocation.conn().send_to(bytes, target).await;
                }
            } else {
                let video = bytes.len() >= 12
                    && bytes[0] >> 6 == 2
                    && !(192..=223).contains(&bytes[1])
                    && self.video_payload_types[usize::from(bytes[1] & 0x7f)];
                let peer = self.path.address.is_some_and(|peer| canonical_addr(peer) == canonical_addr(target));
                let target = socket_target(target, self.udp.local_addr()?.is_ipv6());
                // Not for every address tried on the way to a connection: each costs a flow on Windows.
                if peer {
                    self.mark.set((&self.udp).into(), target, video);
                }
                let _ = self.udp.try_send_to(bytes, target);
            }
        }
        Ok(())
    }

    async fn pump(&mut self) -> Result<()> {
        let now = Instant::now();
        while let Some(index) = self.copies.iter().position(|copy| copy.0 <= now) {
            let (_, source, target, bytes) = self.copies.swap_remove(index);
            self.transmit(source, target, &bytes).await?;
        }
        let deadline = self.drain().await?;
        let copy_due = self.copies.iter().map(|copy| copy.0).min();
        let mut udp = [0; 2048];
        let mut relay = [0; 2048];
        let allocation = self.turn.as_ref().map(TurnRelay::conn);
        let relay_addr = self.turn.as_ref().and_then(TurnRelay::local_addr);
        let tick = tokio::time::sleep_until(deadline.into());
        let input = tokio::select! {
            _ = tick => Input::Timeout(Instant::now()),
            _ = tokio::time::sleep_until(copy_due.unwrap_or(deadline).into()), if copy_due.is_some() => return Ok(()),
            packet = async {
                if let Some(carrier) = &self.carrier { carrier.read_datagram().await } else { std::future::pending().await }
            } => {
                let packet = packet?;
                self.handle_datagram(self.virtual_remote, self.virtual_local, &packet).await?;
                return Ok(());
            }
            received = self.udp.recv_from(&mut udp) => {
                let Ok((len, source)) = received else { return Ok(()) };
                let source = canonical_addr(source);
                let destination = self.local.iter().copied().find(|addr| {
                    source.is_ipv6() == addr.is_ipv6() && source.ip().is_loopback() == addr.ip().is_loopback()
                }).or_else(|| self.local.iter().copied().find(|addr| source.is_ipv6() == addr.is_ipv6()));
                if let Some(destination) = destination {
                    self.handle_datagram(source, destination, &udp[..len]).await?;
                }
                return Ok(());
            }
            received = async {
                if let Some(conn) = allocation { conn.recv_from(&mut relay).await } else { std::future::pending().await }
            } => {
                match (received, relay_addr) {
                    (Ok((len, source)), Some(destination)) => {
                        self.handle_datagram(source, destination, &relay[..len]).await?;
                    }
                    // A closed relay answers at once every time, which would spin this loop.
                    (Err(_), _) => self.turn = None,
                    _ => {}
                }
                return Ok(());
            }
        };
        self.rtc.handle_input(input)?;
        self.drain().await?;
        Ok(())
    }

    async fn handle_datagram(
        &mut self,
        source: SocketAddr,
        destination: SocketAddr,
        bytes: &[u8],
    ) -> Result<()> {
        if let Ok(receive) = Receive::new(Protocol::Udp, source, destination, bytes) {
            let input = Input::Receive(Instant::now(), receive);
            if self.rtc.accepts(&input) {
                self.rtc.handle_input(input)?;
                self.drain().await?;
            }
        }
        Ok(())
    }

    fn event(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Connected => self.connected = true,
            Event::Closed => bail!("WebRTC peer disconnected"),
            Event::IceConnectionStateChange(IceConnectionState::Disconnected) if self.connected => {
                bail!("WebRTC ICE disconnected")
            }
            Event::MediaAdded(media) => match media.kind {
                MediaKind::Video => self.video = Some(media.mid),
                MediaKind::Audio => self.audio = Some(media.mid),
            },
            Event::ChannelOpen(id, label) if label == CONTROL => self.control = Some(id),
            Event::ChannelOpen(id, label) if label == MOTION => self.motion = Some(id),
            // SCTP's receive window bounds one drain; reliable input must not be dropped.
            Event::ChannelData(data) if data.binary && data.data.len() <= 8192 => {
                self.queue
                    .push_back(Incoming::Packet(Bytes::from(data.data)));
            }
            Event::PeerStats(stats) => {
                if let Some(pair) = stats.selected_candidate_pair {
                    let local = pair.local.addr;
                    let remote = pair.remote.addr;
                    self.path.kind = if local == self.virtual_local || remote == self.virtual_remote
                    {
                        if self.carrier.as_ref().is_some_and(|carrier| {
                            carrier.paths().iter().any(|path| path.is_selected() && path.is_ip())
                        }) {
                            ConnectionPath::DirectInternet
                        } else {
                            ConnectionPath::Relay
                        }
                    } else if self.turn.as_ref().and_then(TurnRelay::local_addr) == Some(local)
                        || self.remote_turn == Some(remote)
                    {
                        ConnectionPath::Turn
                    } else {
                        ConnectionPath::DirectInternet
                    };
                    self.path.address = (remote != self.virtual_remote).then_some(remote);
                    self.path.rtt = pair
                        .current_round_trip_time
                        .or(stats.rtt)
                        .unwrap_or(self.path.rtt);
                }
                self.path.loss = 100.0
                    * f64::from(
                        stats
                            .egress_loss_fraction
                            .or(stats.ingress_loss_fraction)
                            .unwrap_or(0.0),
                    );
            }
            Event::MediaIngressStats(stats) if Some(stats.mid) == self.video => {
                self.received += stats.packets.saturating_sub(self.receive_base);
                self.receive_base = stats.packets;
                self.received_video_bytes += stats.bytes.saturating_sub(self.receive_bytes_base);
                self.receive_bytes_base = stats.bytes;
            }
            Event::MediaEgressStats(stats) if Some(stats.mid) == self.video => {
                self.sent += stats.packets.saturating_sub(self.send_base);
                self.send_base = stats.packets;
            }
            Event::EgressBitrateEstimate(BweKind::Twcc {
                estimate,
                can_probe: true,
            })
            | Event::EgressBitrateEstimate(BweKind::Remb { estimate, .. }) => {
                self.path.estimate = Some(estimate.as_f64().clamp(1.0, u32::MAX as f64) as u32);
            }
            Event::KeyframeRequest(_) => self.queue.push_back(Incoming::Keyframe),
            Event::MediaData(data) => {
                let Some(meta) = data.ext_vals.user_values.get::<RtpMeta>() else {
                    return Ok(());
                };
                match *meta {
                    RtpMeta::Video {
                        frame_id,
                        timestamp_us,
                        codec,
                        meta,
                        is_keyframe,
                    } => {
                        if !data.contiguous && !is_keyframe {
                            self.queue.push_back(Incoming::Keyframe);
                            return Ok(());
                        }
                        let frame = ReassembledFrame {
                            frame_id,
                            codec,
                            timestamp_us,
                            meta,
                            is_keyframe,
                            fec_recovered_shards: 0,
                            payload: Bytes::from_owner(data.data),
                        };
                        if frame.is_keyframe {
                            self.queue
                                .retain(|message| !matches!(message, Incoming::Keyframe));
                            self.pending_frames.clear();
                            self.pending_frames.push_back(frame);
                        } else if self.pending_frames.len() >= PENDING_FRAMES {
                            self.pending_frames.clear();
                            self.queue.push_back(Incoming::Keyframe);
                        } else {
                            self.pending_frames.push_back(frame);
                        }
                    }
                    RtpMeta::Audio(header) => {
                        if self.queue.len() < 64 {
                            self.queue.push_back(Incoming::Packet(
                                AudioPacket {
                                    header,
                                    payload: Bytes::from_owner(data.data),
                                }
                                .encode(),
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    async fn media(
        &mut self,
        mid: Mid,
        codec: Codec,
        stamp: u64,
        bytes: Bytes,
        meta: RtpMeta,
    ) -> Result<()> {
        let Some(writer) = self.rtc.writer(mid) else {
            return Ok(());
        };
        // The encoders make High profile, so a browser that names it gets it under that number.
        let browser = self.carrier.is_none();
        let pt = writer
            .payload_params()
            .filter(|params| params.spec().codec == codec && params.spec().format.packetization_mode != Some(0))
            .min_by_key(|params| browser && params.spec().format.profile_level_id.is_none_or(|id| id >> 16 != 0x64))
            .map(|params| (params.pt(), params.resend()));
        let Some((pt, resend)) = pt else {
            bail!("Codec was not negotiated for WebRTC");
        };
        if Some(mid) == self.video {
            self.video_payload_types[usize::from(*pt)] = true;
            if let Some(rtx) = resend {
                self.video_payload_types[usize::from(*rtx)] = true;
            }
        }
        writer.user_extension_value(meta).write(
            pt,
            Instant::now(),
            MediaTime::from_micros(stamp),
            Arc::<[u8]>::from(bytes.as_ref()),
        )?;
        self.drain().await?;
        Ok(())
    }
}

impl StreamTransport for RtcLink {
    fn path(&self) -> Path {
        self.path
    }

    async fn video(&mut self, frame: OutboundVideoFrame, rate: u32) -> Result<bool> {
        let Some(mid) = self.video else {
            return Ok(false);
        };
        let codec = match frame.codec {
            VideoCodec::H264 => Codec::H264,
            VideoCodec::Hevc => Codec::H265,
            _ => return Ok(false),
        };
        if !frame.is_keyframe && self.video_needs_sync {
            return Ok(false);
        }
        // A browser that joins an H.265 room gets its first picture once the encoder switched.
        if !self.rtc.writer(mid).is_some_and(|writer| writer.payload_params().any(|params| params.spec().codec == codec)) {
            self.video_needs_sync = true;
            return Ok(false);
        }
        self.drain().await?;
        let queued = self
            .rtc
            .direct_api()
            .stream_tx_by_mid(mid, None)
            .and_then(|stream| stream.queue_info())
            .and_then(|info| info.first_unsent())
            .is_some_and(|first| first.elapsed() > SEND_QUEUE_LIMIT)
            || self.carrier.as_ref().is_some_and(|carrier| carrier_backed_up(carrier.datagram_send_buffer_space(), rate));
        if queued {
            self.video_needs_sync = true;
            if !self
                .queue
                .iter()
                .any(|event| matches!(event, Incoming::Keyframe))
            {
                self.queue.push_back(Incoming::Keyframe);
            }
            return Ok(false);
        }
        if self.configured_rate.abs_diff(rate) >= 100_000 {
            self.rtc
                .bwe()
                .set_bitrate(Bitrate::bps(0), Bitrate::bps(u64::from(rate)));
            self.drain().await?;
            self.configured_rate = rate;
        }
        self.media(
            mid,
            codec,
            frame.timestamp_us,
            frame.payload,
            RtpMeta::Video {
                frame_id: frame.frame_id,
                timestamp_us: frame.timestamp_us,
                codec: frame.codec as u8,
                meta: frame.meta,
                is_keyframe: frame.is_keyframe,
            },
        )
        .await?;
        self.video_needs_sync = false;
        Ok(true)
    }

    async fn send(&mut self, packet: Bytes) -> Result<()> {
        if matches!(
            ControlMessage::decode_datagram(&packet),
            Ok(ControlMessage::RequestKeyframe { .. })
        ) && let Some(mid) = self.video
            && let Some(mut writer) = self.rtc.writer(mid)
        {
            let _ = writer.request_keyframe(None, KeyframeRequestKind::Pli);
            self.drain().await?;
            // Also use the ordered control channel. RTP feedback can be lost
            // on the same path that dropped the video reference.
        }
        if packet.first() == Some(&(ChannelId::Audio as u8))
            && let Some(mid) = self.audio
            && let Ok(audio) = AudioPacket::decode(&packet)
            && audio.header.codec == AudioCodec::Opus as u8
        {
            return self
                .media(
                    mid,
                    Codec::Opus,
                    audio.header.timestamp_us,
                    audio.payload,
                    RtpMeta::Audio(audio.header),
                )
                .await;
        }
        let fast = match packet
            .first()
            .and_then(|tag| ChannelId::try_from(*tag).ok())
        {
            Some(ChannelId::Input) => {
                InputPacket::decode(&packet).is_ok_and(|input| input.is_realtime())
            }
            Some(ChannelId::Control | ChannelId::Social) => false,
            _ => true,
        };
        self.write(packet, fast).await
    }

    async fn send_in_order(&mut self, packet: Bytes) -> Result<()> {
        self.write(packet, false).await
    }

    async fn next(&mut self) -> Result<Incoming> {
        loop {
            if let Some(frame) = self.pending_frames.pop_front() {
                return Ok(Incoming::Video(Box::new(frame)));
            }
            if let Some(message) = self.queue.pop_front() {
                return Ok(message);
            }
            self.pump().await?;
        }
    }

    fn take_video_bytes(&mut self) -> u64 {
        std::mem::take(&mut self.received_video_bytes)
    }

    fn take_video_packets(&mut self) -> u64 {
        std::mem::take(&mut self.received)
    }
    fn take_sent_packets(&mut self) -> u64 {
        std::mem::take(&mut self.sent)
    }
}

impl RtcLink {
    async fn write(&mut self, packet: Bytes, fast: bool) -> Result<()> {
        let id = if fast { self.motion } else { self.control };
        if let Some(id) = id {
            // A file piece that finds no room fails that file, never the stream.
            let may_drop = fast || packet.first() == Some(&(ChannelId::Social as u8));
            let sent = write_channel(&mut self.rtc, [self.control, self.motion], id, &packet, may_drop)?;
            self.copy_input = !fast && packet.first() == Some(&(ChannelId::Input as u8));
            let drained = self.drain().await;
            self.copy_input = false;
            drained?;
            ensure!(
                sent || may_drop,
                "The WebRTC control channel exceeded its send limit"
            );
        }
        Ok(())
    }
}

/// Drops candidates that are names: browsers hide their local address behind one that only they can
/// look up. Their own packets then show the real one.
fn usable_candidates(sdp: &str) -> String {
    sdp.split_inclusive('\n')
        .filter(|line| {
            !line.starts_with("a=candidate:") || line.split(' ').nth(4).is_some_and(|address| address.parse::<std::net::IpAddr>().is_ok())
        })
        .collect()
}

/// Queues a packet, or says there is no room. One that may be dropped leaves room for the rest.
fn write_channel(rtc: &mut Rtc, all: [Option<DataChannel>; 2], id: DataChannel, packet: &[u8], may_drop: bool) -> Result<bool> {
    if may_drop {
        let waiting: usize =
            all.into_iter().flatten().filter_map(|id| rtc.channel(id).map(|mut channel| channel.buffered_amount())).sum();
        if waiting + packet.len() > DROPPABLE_BUFFER {
            return Ok(false);
        }
    }
    match rtc.channel(id) {
        Some(mut channel) => Ok(channel.write(true, packet)?),
        None => Ok(true),
    }
}

/// More video waits in the carrier than leaves in `CARRIER_QUEUE_LIMIT` at `rate`. Over a
/// relay the carrier can hold seconds of it, which played as 3 s round trips at 2 fps.
fn carrier_backed_up(space: usize, rate: u32) -> bool {
    let waiting = CARRIER_DATAGRAM_BUFFER.saturating_sub(space);
    let limit = (f64::from(rate) / 8.0 * CARRIER_QUEUE_LIMIT.as_secs_f64()) as usize;
    waiting > limit.max(MIN_CARRIER_QUEUE_BYTES)
}

fn virtual_addr(host: bool) -> SocketAddr {
    ([192, 0, 2, if host { 1 } else { 2 }], 45000).into()
}

#[derive(Clone, Copy)]
enum RtpMeta {
    Video {
        frame_id: u32,
        timestamp_us: u64,
        codec: u8,
        meta: FrameTelemetry,
        is_keyframe: bool,
    },
    Audio(AudioPacketHeader),
}

#[derive(Debug)]
struct MetaExtension;

impl ExtensionSerializer for MetaExtension {
    fn write_to(&self, out: &mut [u8], value: &ExtensionValues) -> usize {
        let Some(meta) = value.user_values.get::<RtpMeta>() else {
            return 0;
        };
        let mut bytes = BytesMut::with_capacity(32);
        match *meta {
            RtpMeta::Video {
                frame_id,
                timestamp_us,
                codec,
                meta,
                is_keyframe,
            } => {
                bytes.put_u8(1);
                bytes.put_u32(frame_id);
                bytes.put_u64(timestamp_us);
                bytes.put_u8(codec);
                bytes.put_u8(u8::from(is_keyframe));
                meta.encode(&mut bytes);
            }
            RtpMeta::Audio(header) => {
                bytes.put_u8(2);
                bytes.put_u32(header.seq);
                bytes.put_u64(header.timestamp_us);
                bytes.extend_from_slice(&[header.codec, header.flags, header.channels]);
            }
        }
        if out.len() < bytes.len() {
            return 0;
        }
        out[..bytes.len()].copy_from_slice(&bytes);
        bytes.len()
    }

    fn parse_value(&self, bytes: &[u8], value: &mut ExtensionValues) -> bool {
        use bytes::Buf;
        let meta = match bytes {
            [1, rest @ ..] if rest.len() == 14 + TELEMETRY_LEN => {
                let Some(meta) = FrameTelemetry::decode(&rest[14..]) else {
                    return false;
                };
                let mut rest = rest;
                RtpMeta::Video {
                    frame_id: rest.get_u32(),
                    timestamp_us: rest.get_u64(),
                    codec: rest.get_u8(),
                    is_keyframe: rest.get_u8() != 0,
                    meta,
                }
            }
            [2, rest @ ..] if rest.len() == 15 => RtpMeta::Audio({
                let mut rest = rest;
                AudioPacketHeader {
                    seq: rest.get_u32(),
                    timestamp_us: rest.get_u64(),
                    codec: rest.get_u8(),
                    flags: rest.get_u8(),
                    channels: rest.get_u8(),
                }
            }),
            _ => return false,
        };
        value.user_values.set(meta);
        true
    }

    fn is_video(&self) -> bool {
        true
    }
    fn is_audio(&self) -> bool {
        true
    }
    fn requires_two_byte_form(&self, _: &ExtensionValues) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_waits_when_the_carrier_holds_more_than_it_can_send_soon() {
        let full = |waiting: usize| CARRIER_DATAGRAM_BUFFER - waiting;
        // 1 Mbps sends about 19 KB in 150 ms, so the 64 KB floor decides.
        assert!(!carrier_backed_up(full(60 * 1024), 1_000_000));
        assert!(carrier_backed_up(full(200 * 1024), 1_000_000));
        // 30 Mbps sends about 560 KB in 150 ms.
        assert!(!carrier_backed_up(full(400 * 1024), 30_000_000));
        assert!(carrier_backed_up(full(700 * 1024), 30_000_000));
        assert!(!carrier_backed_up(CARRIER_DATAGRAM_BUFFER, 1_000_000));
    }

    /// Moves packets between two peers on a simulated clock with no delay. Datagrams for
    /// which `lose` is true are returned instead of delivered.
    fn exchange(peers: &mut [Rtc; 2], addrs: [SocketAddr; 2], now: Instant, lose: bool) -> (Vec<Vec<u8>>, Vec<Event>) {
        let (mut lost, mut events) = (Vec::new(), Vec::new());
        for rtc in peers.iter_mut() {
            rtc.handle_input(Input::Timeout(now)).unwrap();
        }
        loop {
            let mut idle = true;
            for from in 0..2 {
                loop {
                    match peers[from].poll_output().unwrap() {
                        Output::Timeout(_) => break,
                        Output::Event(event) => events.push(event),
                        Output::Transmit(packet) => {
                            idle = false;
                            let bytes = packet.contents.to_vec();
                            if lose && from == 0 && (20..=63).contains(&bytes[0]) {
                                lost.push(bytes);
                            } else {
                                deliver(&mut peers[1 - from], addrs[from], addrs[1 - from], now, &bytes);
                            }
                        }
                    }
                }
            }
            if idle {
                return (lost, events);
            }
        }
    }

    fn deliver(rtc: &mut Rtc, source: SocketAddr, destination: SocketAddr, now: Instant, bytes: &[u8]) {
        let contents = bytes.try_into().unwrap();
        rtc.handle_input(Input::Receive(now, Receive { proto: Protocol::Udp, source, destination, contents })).unwrap();
    }

    fn data(events: &[Event]) -> usize {
        events.iter().filter(|event| matches!(event, Event::ChannelData(_))).count()
    }

    #[test]
    fn a_file_on_a_stuck_link_leaves_room_for_controls() {
        let mut now = Instant::now();
        let addrs: [SocketAddr; 2] = ["10.0.0.1:1000".parse().unwrap(), "10.0.0.2:2000".parse().unwrap()];
        let mut peers = addrs.map(|addr| {
            let mut rtc = Rtc::builder().set_sctp_max_buffered_amount(CHANNEL_BUFFER).build(now);
            rtc.add_local_candidate(Candidate::host(addr, "udp").unwrap());
            rtc
        });
        let mut change = peers[0].sdp_api();
        let id = change.add_channel(CONTROL.into());
        let (offer, pending) = change.apply().unwrap();
        let answer = peers[1].sdp_api().accept_offer(offer).unwrap();
        peers[0].sdp_api().accept_answer(pending, answer).unwrap();
        for _ in 0..1000 {
            now += Duration::from_millis(5);
            exchange(&mut peers, addrs, now, false);
        }
        // Nothing is delivered from here on.
        let piece = [7u8; 4096 + 16];
        let pieces = (0..1000).take_while(|_| write_channel(&mut peers[0], [Some(id), None], id, &piece, true).unwrap()).count();
        assert!(pieces * 4096 >= 192 * 1024, "a file's pieces on their way fit: {pieces}");
        assert!(pieces < 1000, "the file was held back");
        // Ten seconds of probes and reports, after which the viewer counts as gone.
        for _ in 0..200 {
            assert!(write_channel(&mut peers[0], [Some(id), None], id, &[2u8; 64], false).unwrap());
        }
    }

    #[test]
    fn a_copied_datagram_replaces_a_lost_key_release_once() {
        let mut now = Instant::now();
        let addrs: [SocketAddr; 2] = ["10.0.0.1:1000".parse().unwrap(), "10.0.0.2:2000".parse().unwrap()];
        let mut peers = addrs.map(|addr| {
            let mut rtc = Rtc::new(now);
            rtc.add_local_candidate(Candidate::host(addr, "udp").unwrap());
            rtc
        });
        let mut change = peers[0].sdp_api();
        let id = change.add_channel(CONTROL.into());
        let (offer, pending) = change.apply().unwrap();
        let answer = peers[1].sdp_api().accept_offer(offer).unwrap();
        peers[0].sdp_api().accept_answer(pending, answer).unwrap();
        for _ in 0..1000 {
            now += Duration::from_millis(5);
            exchange(&mut peers, addrs, now, false);
        }
        for copied in [false, true] {
            assert!(peers[0].channel(id).unwrap().write(true, b"release").unwrap());
            let sent = now;
            let (lost, events) = exchange(&mut peers, addrs, now, true);
            assert!(!lost.is_empty() && data(&events) == 0);
            let mut arrivals = Vec::new();
            for step in 1..=1000 {
                now += Duration::from_millis(4);
                if copied && INPUT_COPIES.contains(&Duration::from_millis(step * 4)) {
                    for bytes in &lost {
                        deliver(&mut peers[1], addrs[0], addrs[1], now, bytes);
                    }
                }
                for _ in 0..data(&exchange(&mut peers, addrs, now, false).1) {
                    arrivals.push(now - sent);
                }
            }
            println!("copied={copied}: arrived after {arrivals:?}");
            assert_eq!(arrivals.len(), 1);
            assert_eq!(arrivals[0] == INPUT_COPIES[0], copied);
        }
    }
}
