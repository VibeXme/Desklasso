use anyhow::{Result, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use ring::hmac;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use tokio::{
    net::UdpSocket,
    time::{interval, timeout},
};

use super::{raw::RawLink, rtc::RtcLink};
use crate::{
    net::{regional, regional_wire::TurnGrant},
    network::NetworkConfig,
    stun::{DEFAULT_STUN_SERVERS, canonical_addr, gather_candidates, ipv4_mappings, socket_target},
    wan_transport::gather_candidates_with_upnp,
};

const SETUP_TIMEOUT: Duration = Duration::from_secs(10);
// Mobile data needs time for STUN and for both sides to open their NAT before falling back to relay.
// STUN gives up on its own after 1.3 s and the router's UPnP after 1.5 s; this only catches a hang.
// It used to be 1 s, which threw away an answer that came on STUN's retry and every UPnP mapping.
const GATHER_LIMIT: Duration = Duration::from_millis(1700);
/// How long to wait for second opinions on this PC's public port, to spot a symmetric NAT.
const NAT_CHECK: Duration = Duration::from_millis(400);
/// With Direct only on there is no relay to save time for, so wait longer for those opinions.
const NAT_CHECK_DIRECT_ONLY: Duration = Duration::from_millis(1000);
// A path that answers ends the wait at once; only a stream that falls back waits it all.
// 1 s often ended before a 5G radio woke from idle and opened its side, so it fell to the relay.
const DIRECT_PROBE: Duration = Duration::from_millis(2500);
/// After an IPv4 answer, how long the host still waits for IPv6, which needs no NAT.
const IPV6_GRACE: Duration = Duration::from_millis(250);
/// The probe window when one side guesses the other's ports, which takes longer than a plain answer.
const SPRAY_PROBE: Duration = Duration::from_millis(5000);
/// Extra sockets the side whose NAT changes ports opens, so the other side has 256 ports to find.
const EXTRA_SOCKETS: usize = 256;
/// Random ports the other side tries every 25 ms: about 3,000 over the window, which finds one
/// of 256 open ports in a NAT's whole port range about 99.99% of the time.
const GUESSES_PER_TICK: usize = 16;
/// Half the guesses stay this close to the port STUN saw, since carrier NATs often hand each home a block of ports.
const NEAR_PORTS: u16 = 1024;
const MAX_MESSAGE: usize = 32 * 1024;

pub(crate) async fn write<T: Serialize>(send: &mut SendStream, message: &T) -> Result<()> {
    let bytes = serde_json::to_vec(message)?;
    ensure!(bytes.len() <= MAX_MESSAGE, "Handshake message is too large");
    timeout(SETUP_TIMEOUT, async {
        send.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
        send.write_all(&bytes).await
    })
    .await??;
    Ok(())
}

pub(super) async fn read<T: DeserializeOwned>(recv: &mut RecvStream) -> Result<T> {
    read_within(recv, SETUP_TIMEOUT).await
}

pub(crate) async fn read_within<T: DeserializeOwned>(recv: &mut RecvStream, limit: Duration) -> Result<T> {
    timeout(limit, async {
        let mut header = [0; 4];
        recv.read_exact(&mut header).await?;
        let len = u32::from_be_bytes(header) as usize;
        ensure!(len <= MAX_MESSAGE, "Handshake message is too large");
        let mut bytes = vec![0; len];
        recv.read_exact(&mut bytes).await?;
        Ok(serde_json::from_slice(&bytes)?)
    })
    .await?
}

#[derive(Serialize, Deserialize)]
struct Candidates {
    direct: Vec<SocketAddr>,
    key: [u8; 32],
    relay_only: bool,
    /// Understands evenly sized video repair groups (7.0.9 and later).
    #[serde(default)]
    balanced_groups: bool,
    /// Takes up to eight repair packets per group (7.14 and later).
    #[serde(default)]
    deep_repair: bool,
    /// Hears sound and voices on the first connection, apart from the video (8.6 and later).
    #[serde(default)]
    own_sound: bool,
    /// The public IPv4 address STUN saw (7.2.2 and later).
    #[serde(default)]
    public: Option<SocketAddr>,
    /// This side's NAT gives each destination its own port.
    #[serde(default)]
    hard_nat: bool,
    /// Can open many ports or guess ports so two NATs meet (7.2.2 and later).
    #[serde(default)]
    birthday: bool,
    /// Never use a relay: end the stream with an error when no direct path opens (7.2.2 and later).
    #[serde(default)]
    direct_only: bool,
    /// With Direct only, tries port guessing both ways after a plain attempt fails (7.3.2 and later).
    #[serde(default)]
    guess_rounds: bool,
}

/// How a side helps when only one NAT changes its port for each destination.
///
/// The side behind that NAT cannot say which port the other side should use, so it opens many
/// sockets toward the other side's public address, each with its own port. The other side keeps
/// one port, so it guesses ports on the first side's address until one of those sockets answers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spray {
    None,
    /// Open extra sockets toward this public address.
    Open(SocketAddr),
    /// Guess ports on this public address, starting near its port.
    Guess(SocketAddr),
}

fn spray_plan(local: &Candidates, remote: &Candidates) -> Spray {
    if !local.birthday || !remote.birthday || local.relay_only || remote.relay_only {
        return Spray::None;
    }
    match (local.hard_nat, remote.hard_nat, local.public, remote.public) {
        (true, false, Some(_), Some(peer)) => Spray::Open(peer),
        (false, true, Some(_), Some(peer)) => Spray::Guess(peer),
        _ => Spray::None,
    }
}

/// The socket one guest's video goes through.
pub(super) fn bind_media(config: &NetworkConfig) -> std::io::Result<UdpSocket> {
    let bound = if config.bind_addr.ip().is_unspecified() {
        crate::wan_transport::bind_dual_stack(crate::wan_transport::DIRECT_PORT)
            .or_else(|_| crate::wan_transport::bind_dual_stack(0))
            .or_else(|_| std::net::UdpSocket::bind("0.0.0.0:0"))?
    } else {
        std::net::UdpSocket::bind(config.bind_addr)?
    };
    bound.set_nonblocking(true)?;
    crate::transport::tune_udp_socket(&bound)?;
    UdpSocket::from_std(bound)
}

/// IPv4 sockets for `Spray::Open`, as many as the system allows up to `count`.
fn bind_extras(count: usize) -> Vec<UdpSocket> {
    let mut sockets = Vec::with_capacity(count);
    for _ in 0..count {
        let Ok(bound) = std::net::UdpSocket::bind("0.0.0.0:0") else { break };
        if bound.set_nonblocking(true).is_err() {
            break;
        }
        let _ = crate::transport::tune_udp_socket(&bound);
        match UdpSocket::from_std(bound) {
            Ok(socket) => sockets.push(socket),
            Err(_) => break,
        }
    }
    sockets
}

/// What the probe saw, kept for after it ends.
#[derive(Default)]
struct Seen {
    /// Host addresses the client saw on authenticated probes, which a symmetric NAT can make
    /// differ from the address the host advertised.
    peers: Vec<SocketAddr>,
    /// Sockets (0 is the main one) that got a probe, with the public address the peer saw them as, if it said.
    hits: Vec<(usize, Option<SocketAddr>)>,
}

impl Seen {
    fn hit(&mut self, socket: usize, public: Option<SocketAddr>) {
        if let Some(entry) = self.hits.iter_mut().find(|(index, _)| *index == socket) {
            entry.1 = public.or(entry.1);
        } else if self.hits.len() < 16 {
            self.hits.push((socket, public));
        }
    }

    /// The socket the peer reaches at `public`: the one it said it saw there, or the only one it reached.
    fn socket_for(&self, public: SocketAddr) -> usize {
        if let Some((index, _)) = self.hits.iter().find(|(_, seen)| *seen == Some(public)) {
            return *index;
        }
        match self.hits.as_slice() {
            [(index, _)] => *index,
            _ => 0,
        }
    }
}

pub(super) enum Exchange {
    Iroh { send: SendStream, recv: RecvStream },
    Regional(Box<regional::Exchange>),
}

impl Exchange {
    pub(super) async fn select(
        mut send: SendStream,
        mut recv: RecvStream,
        regional: Option<Result<regional::Exchange>>,
    ) -> Result<Self> {
        if let Some(regional) = regional {
            if let Err(error) = &regional {
                tracing::debug!(%error, "Regional signaling unavailable for this peer");
            }
            write(&mut send, &regional.is_ok()).await?;
            let ready: bool = read(&mut recv).await?;
            if let (true, Ok(regional)) = (ready, regional) {
                send.finish()?;
                tracing::debug!("Regional WebSocket selected for peer setup");
                return Ok(Self::Regional(Box::new(regional)));
            }
        }
        Ok(Self::Iroh { send, recv })
    }

    pub(super) async fn send<T: Serialize + Sync>(&mut self, value: &T) -> Result<()> {
        match self {
            Self::Iroh { send, .. } => write(send, value).await,
            Self::Regional(exchange) => exchange.write(value).await,
        }
    }

    pub(super) async fn recv<T: DeserializeOwned>(&mut self) -> Result<T> {
        match self {
            Self::Iroh { recv, .. } => read(recv).await,
            Self::Regional(exchange) => exchange.read().await,
        }
    }

    pub(super) fn turn(&self) -> Option<&TurnGrant> {
        match self {
            Self::Regional(exchange) => Some(&exchange.turn),
            Self::Iroh { .. } => None,
        }
    }

    pub(super) async fn finish(self) -> Result<()> {
        match self {
            Self::Iroh { mut send, .. } => send.finish().map_err(Into::into),
            Self::Regional(exchange) => {
                exchange.finish().await;
                Ok(())
            }
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Direct {
    host: SocketAddr,
    client: SocketAddr,
}

pub(super) enum Transport {
    Raw(RawLink),
    Rtc(RtcLink),
}

/// Why `negotiate` chose the relay, in words the viewer's diagnostics show.
fn relay_reason(relay_only: bool, found_public: bool, ports_change: bool, peer_ports_change: bool, step: &str) -> String {
    if relay_only {
        return "Relay chosen in settings on this PC or the host".into();
    }
    let mut reason = step.to_string();
    if !found_public {
        reason.push_str("; this PC found no public address (STUN got no answer)");
    } else if ports_change && peer_ports_change {
        reason.push_str("; both routers give each destination its own port, so IPv4 can't link them directly");
    } else if ports_change {
        reason.push_str("; this PC's router gives each destination its own port");
    } else if peer_ports_change {
        reason.push_str("; the other side's router gives each destination its own port");
    }
    reason
}

pub(super) async fn negotiate(
    carrier: Connection,
    mut signaling: Exchange,
    config: &NetworkConfig,
    host: bool,
) -> Result<(Transport, Option<String>)> {
    let bind = || bind_media(config);
    let mut socket = bind()?;
    let seen = std::sync::Mutex::new(Seen::default());
    // The regional relay's STUN first, then the public servers: one server that does not
    // answer must not leave this PC without a public address, which forces the relay.
    let mut stun: Vec<String> = signaling
        .turn()
        .map(|grant| format!("{}:{}", grant.domain, grant.udp_port))
        .into_iter()
        .collect();
    if config.stun_servers.is_empty() {
        stun.extend(DEFAULT_STUN_SERVERS.iter().map(|server| server.to_string()));
    } else {
        stun.extend(config.stun_servers.iter().cloned());
    }
    let (local, predicted) = if config.enable_stun && !config.relay_only {
        let local = match timeout(GATHER_LIMIT, gather_candidates_with_upnp(&socket, &stun, true)).await {
            Ok(candidates) => candidates,
            Err(_) => gather_candidates(&socket, &[], false).await,
        };
        let predicted = match local.public_reflexive {
            Some(public) => {
                let servers: Vec<&str> = stun.iter().map(String::as_str).collect();
                let check = if config.direct_only { NAT_CHECK_DIRECT_ONLY } else { NAT_CHECK };
                predicted_targets(public, &ipv4_mappings(&socket, &servers, check).await)
            }
            None => Vec::new(),
        };
        (local, predicted)
    } else {
        (gather_candidates(&socket, &[], false).await, Vec::new())
    };
    let found_public = local.public_reflexive.is_some();
    let ports_change = !predicted.is_empty();
    let mut key = [0; 32];
    getrandom::getrandom(&mut key).map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let mut direct = local.ordered_targets();
    for addr in predicted {
        if direct.len() < MAX_CANDIDATES && !direct.contains(&addr) {
            direct.push(addr);
        }
    }
    let current = Candidates {
        direct,
        key,
        relay_only: config.relay_only,
        balanced_groups: true,
        deep_repair: true,
        own_sound: true,
        public: local.public_reflexive.filter(SocketAddr::is_ipv4),
        hard_nat: ports_change,
        birthday: true,
        direct_only: config.direct_only && !config.relay_only,
        guess_rounds: true,
    };
    signaling.send(&current).await?;
    let remote: Candidates = signaling.recv().await?;
    ensure!(remote.direct.len() <= MAX_CANDIDATES, "Too many candidates");
    let relay_only = current.relay_only || remote.relay_only;
    let spray = spray_plan(&current, &remote);
    let mut extras = match spray {
        Spray::Open(_) => bind_extras(EXTRA_SOCKETS),
        _ => Vec::new(),
    };
    if spray != Spray::None {
        tracing::info!(?spray, extra_sockets = extras.len(), "One NAT changes ports; guessing ports for a direct link");
    }
    // With no relay to fall back to, a slow path is still better than none, so wait longer.
    let direct_only = !relay_only && (current.direct_only || remote.direct_only);
    let why = |step: &str| Some(relay_reason(relay_only, found_public, ports_change, remote.hard_nat, step));
    let no_relay = |step: &str| {
        anyhow::anyhow!(
            "No direct connection: {}. Direct only is on, so Desklasso did not use a relay.",
            relay_reason(false, found_public, ports_change, remote.hard_nat, step)
        )
    };
    if direct_only {
        tracing::info!("Direct only: this stream will not use a relay");
    }
    // Direct only, no relay to fall back to: when the plain attempt finds nothing, each side in
    // turn opens many ports while the other guesses, in case STUN saw a NAT as easier than it is.
    let rounds = if direct_only && current.guess_rounds && remote.guess_rounds && current.public.is_some() && remote.public.is_some() {
        1 + GUESS_ROUNDS
    } else {
        1
    };
    let mut plan = spray;
    let mut winner = 0;
    let mut decided: Option<Direct> = None;
    for round in 0..rounds {
    if round > 0 {
        plan = guess_round(round, host, remote.public);
        extras = match plan {
            Spray::Open(_) => bind_extras(EXTRA_SOCKETS),
            _ => Vec::new(),
        };
        *seen.lock().unwrap_or_else(|e| e.into_inner()) = Seen::default();
        tracing::info!(round, ?plan, extra_sockets = extras.len(), "Direct only: no answer yet, guessing ports");
    }
    let window = if plan == Spray::None && !direct_only { DIRECT_PROBE } else { SPRAY_PROBE };
    let sockets = Sockets { main: &socket, extras: &extras, spray: plan, window };
    decided = if host {
        let direct = if relay_only {
            None
        } else {
            Box::pin(probe(&sockets, &current, &remote, true, &seen)).await?
        };
        if let Some((_, socket)) = direct {
            winner = socket;
        }
        let direct = direct.map(|(direct, _)| direct);
        signaling.send(&direct).await?;
        direct
    } else if relay_only {
        signaling.recv().await?
    } else {
        // Answers the host's probes until the host has decided.
        let probes = async {
            match Box::pin(probe(&sockets, &current, &remote, false, &seen)).await {
                Err(error) => error,
                Ok(_) => std::future::pending().await,
            }
        };
        let decided: Option<Direct> = tokio::select! {
            decided = signaling.recv() => decided?,
            error = probes => return Err(error),
        };
        if let Some(direct) = decided {
            winner = seen.lock().unwrap_or_else(|e| e.into_inner()).socket_for(direct.client);
        }
        decided
    };
    if decided.is_some() {
        break;
    }
    }
    if winner > 0 && winner <= extras.len() {
        tracing::info!(socket = winner, "Direct link found on a guessed port");
        socket = extras.swap_remove(winner - 1);
    }
    drop(extras);
    if let Some(direct) = decided {
        let peer = if host { direct.client } else { direct.host };
        let local_addr = if host { direct.host } else { direct.client };
        // Both participants validate the addresses from the encrypted exchange. Either address may be
        // peer-reflexive (symmetric/carrier NAT): the host learns the client's from authenticated probes,
        // and the client accepts a host address only if the host advertised it or probed from it.
        let own = if host {
            valid_candidate(local_addr)
        } else {
            remote.direct.contains(&peer) || seen.lock().unwrap_or_else(|e| e.into_inner()).peers.contains(&peer)
        };
        let valid = valid_candidate(peer) && own;
        signaling.send(&valid).await?;
        let remote_valid: bool = signaling.recv().await?;
        if !valid || !remote_valid {
            if direct_only {
                return Err(no_relay("A direct address was refused as not the peer's"));
            }
            let rtc = RtcLink::connect(socket, carrier, signaling, config, host, relay_only).await?;
            return Ok((Transport::Rtc(rtc), why("A direct address was refused as not the peer's")));
        }
        let mut raw = RawLink::new(socket, peer, media_key(key), media_key(remote.key), host).await.map(|mut raw| {
            raw.balance_groups(remote.balanced_groups);
            raw.allow_deep_repair(remote.deep_repair);
            if remote.own_sound {
                raw.sound_apart(carrier.clone());
            }
            raw
        });
        signaling.send(&raw.is_ok()).await?;
        let remote_ready: bool = match &mut raw {
            Ok(raw) => raw.answer_until(signaling.recv()).await?,
            Err(_) => signaling.recv().await?,
        };
        if let Ok(raw) = raw
            && remote_ready
        {
            signaling.finish().await?;
            return Ok((Transport::Raw(raw), None));
        }
        if direct_only {
            return Err(no_relay("The direct link answered but did not start"));
        }
        socket = bind()?;
        let rtc = RtcLink::connect(socket, carrier, signaling, config, host, relay_only).await?;
        return Ok((Transport::Rtc(rtc), why("The direct link answered but did not start")));
    }
    let waited = if rounds > 1 { SPRAY_PROBE * rounds as u32 } else if spray == Spray::None && !direct_only { DIRECT_PROBE } else { SPRAY_PROBE };
    let guessed = if rounds > 1 { ", also with port guessing both ways" } else { "" };
    let step = if host {
        format!("No direct answer from the viewer within {} s{guessed}", waited.as_secs_f32())
    } else {
        format!("The host got no direct answer from this PC within {} s{guessed}", waited.as_secs_f32())
    };
    if direct_only {
        return Err(no_relay(&step));
    }
    let rtc = RtcLink::connect(socket, carrier, signaling, config, host, relay_only).await?;
    Ok((Transport::Rtc(rtc), why(&step)))
}

/// Port guessing rounds after a failed plain attempt with Direct only: the viewer opens ports, then the host.
const GUESS_ROUNDS: usize = 2;

/// Who opens ports and who guesses in a Direct only retry round. Both sides compute the same plan.
fn guess_round(round: usize, host: bool, peer: Option<SocketAddr>) -> Spray {
    let Some(peer) = peer else { return Spray::None };
    // Round 1: the viewer opens ports and the host guesses; round 2 swaps.
    let opens = if round == 1 { !host } else { host };
    if opens { Spray::Open(peer) } else { Spray::Guess(peer) }
}

/// Older versions refuse a longer list.
const MAX_CANDIDATES: usize = 16;

/// Where a peer should aim when this PC's NAT gives every destination its own port.
///
/// `public` is the address the first STUN server saw; `seen` are the answers of others. When
/// they agree the NAT keeps one port per socket and STUN's answer is right, so nothing is
/// added. When they differ, the port this PC will use toward the peer is not known yet: it is
/// one of the next few the NAT hands out, so the peer probes those too. A NAT that also moves
/// between public addresses cannot be predicted this way.
fn predicted_targets(public: SocketAddr, seen: &[SocketAddr]) -> Vec<SocketAddr> {
    let mut predictor = crate::connectivity::PortPredictor::new();
    predictor.observe(public.port());
    for addr in seen.iter().filter(|addr| addr.ip() == public.ip()) {
        predictor.observe(addr.port());
    }
    let ports = predictor.observations();
    if ports.len() < 2 || ports.iter().all(|&port| port == ports[0]) {
        return Vec::new();
    }
    predictor
        .predict(crate::connectivity::PREDICTED_PORT_COUNT)
        .into_iter()
        .map(|port| SocketAddr::new(public.ip(), port))
        .collect()
}

fn media_key(key: [u8; 32]) -> [u8; 32] {
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &key), b"vmax raw media encryption/1");
    let mut key = [0; 32];
    key.copy_from_slice(tag.as_ref());
    key
}

fn valid_candidate(addr: SocketAddr) -> bool {
    addr.port() != 0
        && !addr.ip().is_unspecified()
        && !addr.ip().is_multicast()
        && !matches!(addr.ip(), IpAddr::V4(ip) if ip.is_broadcast())
}

/// The sockets a probe sends and listens on.
struct Sockets<'a> {
    main: &'a UdpSocket,
    /// IPv4 sockets for `Spray::Open`; empty otherwise.
    extras: &'a [UdpSocket],
    spray: Spray,
    /// How long the host waits for an answer.
    window: Duration,
}

/// The next datagram on any of `sockets`, with the index of the socket it came on.
async fn recv_any(
    sockets: &[&UdpSocket],
    buf: &mut [u8],
    start: &mut usize,
) -> (usize, std::io::Result<(usize, SocketAddr)>) {
    std::future::poll_fn(|cx| {
        let count = sockets.len();
        for step in 0..count {
            let index = (*start + step) % count;
            let mut read = tokio::io::ReadBuf::new(buf);
            if let std::task::Poll::Ready(result) = sockets[index].poll_recv_from(cx, &mut read) {
                let size = read.filled().len();
                // Start with the next socket next time, so one busy socket cannot starve the others.
                *start = (index + 1) % count;
                return std::task::Poll::Ready((index, result.map(|from| (size, from))));
            }
        }
        std::task::Poll::Pending
    })
    .await
}

/// A port to try on a NAT that changes ports: near the one STUN saw half the time, anywhere otherwise.
fn guess_port(rng: &mut impl rand::Rng, near: u16) -> u16 {
    if rng.random_bool(0.5) {
        let low = near.saturating_sub(NEAR_PORTS).max(1024);
        let high = near.saturating_add(NEAR_PORTS).max(low);
        rng.random_range(low..=high)
    } else {
        rng.random_range(1024..=u16::MAX)
    }
}

/// Finds a direct path. The host returns it with the socket that found it (0 is the main one).
async fn probe(
    sockets: &Sockets<'_>,
    local: &Candidates,
    remote: &Candidates,
    host: bool,
    seen: &std::sync::Mutex<Seen>,
) -> Result<Option<(Direct, usize)>> {
    let socket = sockets.main;
    let mut all = vec![socket];
    all.extend(sockets.extras.iter());
    let outgoing = hmac::Key::new(hmac::HMAC_SHA256, &local.key);
    let incoming = hmac::Key::new(hmac::HMAC_SHA256, &remote.key);
    let ipv6 = socket.local_addr()?.is_ipv6();
    let is_ipv6 = |index: usize| index == 0 && ipv6;
    const PROBE_DATA: usize = 30;
    let mut buf = [0; PROBE_DATA + 32];
    let mut ticks = interval(Duration::from_millis(25));
    let mut tick: usize = 0;
    let mut start = 0;
    let deadline = tokio::time::sleep(sockets.window);
    tokio::pin!(deadline);
    // The first answer is the shortest way, so a network both are in wins at once. Over the internet
    // IPv6 is preferred when both sides have it: a public IPv4 answer waits a moment for one.
    let has_ipv6 = |list: &[SocketAddr]| list.iter().any(|addr| is_global(addr.ip()));
    let both_ipv6 = has_ipv6(&local.direct) && has_ipv6(&remote.direct);
    let mut ipv4: Option<(Direct, usize)> = None;
    // With both a cable and Wi-Fi between them, Wi-Fi can answer first and still stutters more.
    let cables = if host { crate::stun::by_cable(remote.direct.iter().map(|addr| canonical_addr(*addr).ip())) } else { Vec::new() };
    let mut nonce = [0; 8];
    getrandom::getrandom(&mut nonce).map_err(|e| anyhow::anyhow!(e.to_string()))?;
    // Host only: client addresses seen on authenticated probes but not advertised (peer-reflexive),
    // as behind a symmetric 5G carrier NAT the STUN-reported port is not the one the host sees.
    let mut learned: Vec<SocketAddr> = Vec::new();
    loop {
        tokio::select! {
            _ = &mut deadline => return Ok(ipv4),
            _ = ticks.tick() => {
                for (index, &target) in remote.direct.iter().enumerate() {
                    if !valid_candidate(target) { continue; }
                    let msg = probe_packet(&outgoing, 1, index as u8, nonce, None);
                    let _ = socket.send_to(&msg, socket_target(target, ipv6)).await;
                }
                for &target in &learned {
                    let msg = probe_packet(&outgoing, 1, LEARNED, nonce, None);
                    let _ = socket.send_to(&msg, socket_target(target, ipv6)).await;
                }
                match sockets.spray {
                    Spray::Open(target) => {
                        // Every socket opens its port at once; after that a quarter of them each tick keeps it open.
                        let msg = probe_packet(&outgoing, 1, SPRAY, nonce, None);
                        for (index, extra) in sockets.extras.iter().enumerate() {
                            if tick == 0 || index % 4 == tick % 4 {
                                let _ = extra.send_to(&msg, target).await;
                            }
                        }
                    }
                    Spray::Guess(target) => {
                        let msg = probe_packet(&outgoing, 1, SPRAY, nonce, None);
                        let ports: Vec<u16> = {
                            let mut rng = rand::rng();
                            (0..GUESSES_PER_TICK).map(|_| guess_port(&mut rng, target.port())).collect()
                        };
                        for port in ports {
                            let guess = SocketAddr::new(target.ip(), port);
                            let _ = socket.send_to(&msg, socket_target(guess, ipv6)).await;
                        }
                    }
                    Spray::None => {}
                }
                tick += 1;
            },
            (index, received) = recv_any(&all, &mut buf, &mut start) => {
                let Ok((size, from)) = received else { continue };
                if size != buf.len() || hmac::verify(&incoming, &buf[..PROBE_DATA], &buf[PROBE_DATA..]).is_err() { continue; }
                let from = canonical_addr(from);
                let on = all[index];
                if buf[0] == 1 {
                    {
                        let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
                        if !host && seen.peers.len() < 8 && !seen.peers.contains(&from) {
                            seen.peers.push(from);
                        }
                        seen.hit(index, None);
                    }
                    let msg = probe_packet(&outgoing, 2, buf[1], buf[2..10].try_into()?, Some(from));
                    let _ = on.send_to(&msg, socket_target(from, is_ipv6(index))).await;
                    if index > 0 {
                        // A guess got through: probe back at once so the answer does not wait for the next tick.
                        let msg = probe_packet(&outgoing, 1, SPRAY, nonce, None);
                        let _ = on.send_to(&msg, from).await;
                    }
                    if host && index == 0 && learned.len() < 4 && valid_candidate(from) && !remote.direct.contains(&from) && !learned.contains(&from) {
                        learned.push(from);
                    }
                } else if buf[0] == 2 && buf[2..10] == nonce {
                    let probed = buf[1];
                    if probed != LEARNED && probed != SPRAY && remote.direct.get(usize::from(probed)).is_none() { continue; }
                    let ip = std::net::Ipv6Addr::from(<[u8; 16]>::try_from(&buf[10..26])?);
                    // The peer reports where this probe came from. Behind a symmetric NAT that is
                    // not the advertised address, and it is the one the peer must send to.
                    let observed = canonical_addr(SocketAddr::new(ip.into(), u16::from_be_bytes(buf[26..28].try_into()?)));
                    if !valid_candidate(observed) { continue; }
                    seen.lock().unwrap_or_else(|e| e.into_inner()).hit(index, Some(observed));
                    if !host { continue; }
                    let found = (Direct { host: observed, client: from }, index);
                    if settles(from.ip(), &cables, both_ipv6) {
                        return Ok(Some(found));
                    }
                    // Two homes often use the same addresses, so the cable may not lead there at all.
                    let held = ipv4.as_ref().map(|(held, _)| held.client.ip());
                    if held.is_some_and(|held| !settles(held, &[], both_ipv6) && settles(from.ip(), &[], both_ipv6)) {
                        ipv4 = Some(found);
                    } else if held.is_none() {
                        ipv4 = Some(found);
                        let grace = tokio::time::Instant::now() + IPV6_GRACE;
                        if grace < deadline.deadline() {
                            deadline.as_mut().reset(grace);
                        }
                    }
                }
            }
        }
    }
}

/// Whether this answer is taken at once instead of waiting a moment for a better way.
fn settles(from: IpAddr, cables: &[IpAddr], both_ipv6: bool) -> bool {
    if cables.is_empty() {
        from.is_ipv6() || !both_ipv6 || crate::stun::is_nearby(from)
    } else {
        cables.contains(&from)
    }
}

/// A public IPv6 address (2000::/3), not link-local, unique-local or loopback.
fn is_global(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V6(ip) if ip.segments()[0] & 0xe000 == 0x2000)
}

/// Probe index for a peer-reflexive target the host learned; candidate lists hold at most 16.
const LEARNED: u8 = 0xFF;
/// Probe index for a guessed port or an extra socket's probe.
const SPRAY: u8 = 0xFE;

fn probe_packet(
    key: &hmac::Key,
    kind: u8,
    index: u8,
    nonce: [u8; 8],
    observed: Option<SocketAddr>,
) -> [u8; 62] {
    let mut bytes = [0; 62];
    bytes[..2].copy_from_slice(&[kind, index]);
    bytes[2..10].copy_from_slice(&nonce);
    if let Some(addr) = observed {
        let ip = match addr.ip() {
            IpAddr::V4(ip) => ip.to_ipv6_mapped(),
            IpAddr::V6(ip) => ip,
        };
        bytes[10..26].copy_from_slice(&ip.octets());
        bytes[26..28].copy_from_slice(&addr.port().to_be_bytes());
    }
    let tag = hmac::sign(key, &bytes[..30]);
    bytes[30..].copy_from_slice(tag.as_ref());
    bytes
}

#[cfg(test)]
fn candidates(direct: Vec<SocketAddr>, key: u8) -> Candidates {
    Candidates { direct, key: [key; 32], relay_only: false, balanced_groups: true, deep_repair: true, own_sound: true, public: None, hard_nat: false, birthday: true, direct_only: false, guess_rounds: true }
}

#[cfg(test)]
fn plain(main: &UdpSocket) -> Sockets<'_> {
    Sockets { main, extras: &[], spray: Spray::None, window: DIRECT_PROBE }
}

#[cfg(test)]
mod spray_tests {
    use super::*;

    fn side(hard: bool, public: Option<&str>) -> Candidates {
        Candidates { hard_nat: hard, public: public.map(|text| text.parse().unwrap()), ..candidates(Vec::new(), 1) }
    }

    #[test]
    fn direct_only_retries_open_ports_on_the_viewer_then_the_host() {
        let peer: SocketAddr = "49.36.1.1:4000".parse().unwrap();
        assert_eq!(guess_round(1, false, Some(peer)), Spray::Open(peer));
        assert_eq!(guess_round(1, true, Some(peer)), Spray::Guess(peer));
        assert_eq!(guess_round(2, false, Some(peer)), Spray::Guess(peer));
        assert_eq!(guess_round(2, true, Some(peer)), Spray::Open(peer));
        assert_eq!(guess_round(1, true, None), Spray::None);
    }

    #[test]
    fn only_one_changing_nat_gets_the_guessing() {
        let (easy, hard) = (side(false, Some("49.36.1.1:4000")), side(true, Some("49.36.2.2:5000")));
        assert_eq!(spray_plan(&hard, &easy), Spray::Open("49.36.1.1:4000".parse().unwrap()));
        assert_eq!(spray_plan(&easy, &hard), Spray::Guess("49.36.2.2:5000".parse().unwrap()));
        assert_eq!(spray_plan(&hard, &side(true, Some("49.36.1.1:4000"))), Spray::None);
        assert_eq!(spray_plan(&easy, &side(false, Some("49.36.2.2:5000"))), Spray::None);
        assert_eq!(spray_plan(&easy, &side(true, None)), Spray::None);
        let old = Candidates { birthday: false, ..side(true, Some("49.36.2.2:5000")) };
        assert_eq!(spray_plan(&easy, &old), Spray::None);
        let relay = Candidates { relay_only: true, ..side(false, Some("49.36.1.1:4000")) };
        assert_eq!(spray_plan(&relay, &hard), Spray::None);
    }

    #[test]
    fn an_older_peer_reads_as_no_guessing_and_relay_allowed() {
        let old = format!(r#"{{"direct":[],"key":{:?},"relay_only":false}}"#, [7u8; 32]);
        let old: Candidates = serde_json::from_str(&old).unwrap();
        assert!(!old.birthday && !old.hard_nat && !old.direct_only && old.public.is_none());
        assert_eq!(spray_plan(&side(false, Some("49.36.1.1:4000")), &old), Spray::None);
    }

    #[test]
    fn guesses_stay_on_real_ports_and_half_stay_near() {
        let mut rng = rand::rng();
        for near in [1024, 3000, 40000, u16::MAX] {
            let guesses: Vec<u16> = (0..2000).map(|_| guess_port(&mut rng, near)).collect();
            assert!(guesses.iter().all(|&port| port >= 1024));
            let close = guesses.iter().filter(|&&port| port.abs_diff(near) <= NEAR_PORTS).count();
            assert!(close > 900, "{close} of 2000 near {near}");
        }
    }

    #[test]
    fn the_socket_the_peer_named_wins() {
        let mut seen = Seen::default();
        let public: SocketAddr = "49.36.2.2:5123".parse().unwrap();
        assert_eq!(seen.socket_for(public), 0);
        seen.hit(7, None);
        assert_eq!(seen.socket_for(public), 7, "the only socket reached");
        seen.hit(0, None);
        assert_eq!(seen.socket_for(public), 0, "two reached and neither named: keep the main one");
        seen.hit(7, Some(public));
        assert_eq!(seen.socket_for(public), 7);
    }

    async fn sockets(count: usize) -> Vec<UdpSocket> {
        let mut list = Vec::new();
        for _ in 0..count {
            list.push(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        }
        list
    }

    #[tokio::test]
    async fn a_host_whose_nat_changes_ports_is_found_on_an_extra_socket() {
        let (host, client) = (UdpSocket::bind("127.0.0.1:0").await.unwrap(), UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let extras = sockets(8).await;
        // Neither main socket is reachable at what it advertised, as behind a NAT that changes ports.
        let mut host_c = candidates(vec!["127.0.0.1:9".parse().unwrap()], 1);
        host_c.hard_nat = true;
        let client_c = candidates(vec!["127.0.0.1:9".parse().unwrap()], 2);
        let host_s = Sockets { main: &host, extras: &extras, spray: Spray::Open(client.local_addr().unwrap()), window: SPRAY_PROBE };
        let client_s = Sockets { main: &client, extras: &[], spray: Spray::Guess(host.local_addr().unwrap()), window: SPRAY_PROBE };
        let (host_seen, client_seen) = Default::default();
        let found = tokio::select! {
            found = probe(&host_s, &host_c, &client_c, true, &host_seen) => found.unwrap(),
            _ = probe(&client_s, &client_c, &host_c, false, &client_seen) => unreachable!(),
        };
        let (direct, socket) = found.expect("the host should find the client through an extra socket");
        assert!(socket > 0, "found on the main socket, which nothing could reach");
        assert_eq!(direct.host, extras[socket - 1].local_addr().unwrap());
        assert_eq!(direct.client, client.local_addr().unwrap());
        assert!(client_seen.lock().unwrap().peers.contains(&direct.host), "the client would refuse it");
    }

    #[tokio::test]
    async fn a_viewer_whose_nat_changes_ports_uses_the_extra_socket_the_host_reached() {
        let (host, client) = (UdpSocket::bind("127.0.0.1:0").await.unwrap(), UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let extras = sockets(8).await;
        let host_c = candidates(vec!["127.0.0.1:9".parse().unwrap()], 1);
        let mut client_c = candidates(vec!["127.0.0.1:9".parse().unwrap()], 2);
        client_c.hard_nat = true;
        let host_s = Sockets { main: &host, extras: &[], spray: Spray::Guess(client.local_addr().unwrap()), window: SPRAY_PROBE };
        let client_s = Sockets { main: &client, extras: &extras, spray: Spray::Open(host.local_addr().unwrap()), window: SPRAY_PROBE };
        let (host_seen, client_seen) = Default::default();
        let client_probe = probe(&client_s, &client_c, &host_c, false, &client_seen);
        tokio::pin!(client_probe);
        let found = tokio::select! {
            found = probe(&host_s, &host_c, &client_c, true, &host_seen) => found.unwrap(),
            _ = &mut client_probe => unreachable!(),
        };
        // The decision reaches the viewer over the signaling channel, which takes a moment.
        let _ = timeout(Duration::from_millis(200), &mut client_probe).await;
        let (direct, socket) = found.expect("the host should find the viewer's extra socket");
        assert_eq!(socket, 0);
        let chosen = client_seen.lock().unwrap().socket_for(direct.client);
        assert!(chosen > 0, "the viewer would stay on its main socket");
        assert_eq!(extras[chosen - 1].local_addr().unwrap(), direct.client);
    }
}

#[cfg(test)]
mod relay_reason_tests {
    use super::*;

    #[test]
    fn the_reason_names_what_this_pc_saw() {
        assert!(relay_reason(true, false, true, false, "x").contains("settings"));
        let step = "The host got no direct answer from this PC within 2.5 s";
        assert!(relay_reason(false, false, false, false, step).ends_with("found no public address (STUN got no answer)"));
        assert!(relay_reason(false, true, true, false, step).ends_with("this PC's router gives each destination its own port"));
        assert!(relay_reason(false, true, false, true, step).ends_with("the other side's router gives each destination its own port"));
        assert!(relay_reason(false, true, true, true, step).contains("both routers"));
        assert_eq!(relay_reason(false, true, false, false, step), step);
    }
}

#[cfg(test)]
mod nat_prediction_tests {
    use super::*;

    fn addr(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }

    #[test]
    fn a_nat_that_keeps_one_port_adds_nothing() {
        let public = addr("203.0.113.9:3478");
        assert!(predicted_targets(public, &[public, public]).is_empty());
        assert!(predicted_targets(public, &[]).is_empty());
    }

    #[test]
    fn a_symmetric_nat_is_reached_on_the_ports_it_hands_out_next() {
        let predicted = predicted_targets(
            addr("203.0.113.9:40000"),
            &[addr("203.0.113.9:40000"), addr("203.0.113.9:40001"), addr("203.0.113.9:40002")],
        );
        assert_eq!(predicted.first(), Some(&addr("203.0.113.9:40003")));
        assert_eq!(predicted.len(), crate::connectivity::PREDICTED_PORT_COUNT);
        assert!(predicted.iter().all(|target| target.ip() == addr("203.0.113.9:1").ip()));
    }

    #[test]
    fn answers_from_another_public_address_are_not_a_pattern() {
        let public = addr("203.0.113.9:40000");
        assert!(predicted_targets(public, &[addr("198.51.100.4:51000")]).is_empty());
    }

    #[tokio::test]
    async fn the_longer_list_with_predicted_ports_still_finds_the_client() {
        // A counting NAT shows the host the port after the ones STUN saw. Loopback has no NAT
        // to filter, so this checks the prediction covers that port and the probe accepts it.
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_port = client.local_addr().unwrap().port();
        let stun_saw = SocketAddr::new([127, 0, 0, 1].into(), client_port - 2);
        let second_saw = SocketAddr::new([127, 0, 0, 1].into(), client_port - 1);
        let mut direct = vec![addr("127.0.0.1:9")];
        direct.extend(predicted_targets(stun_saw, &[second_saw]));
        assert!(direct.contains(&client.local_addr().unwrap()));
        // Keys of its own: the probe tries neighbouring ports, where other tests listen.
        let host_c = candidates(vec![host.local_addr().unwrap()], 71);
        let client_c = candidates(direct, 72);
        let (host_seen, client_seen) = Default::default();
        let (host_s, client_s) = (plain(&host), plain(&client));
        let selected = tokio::select! {
            selected = probe(&host_s, &host_c, &client_c, true, &host_seen) => selected.unwrap(),
            _ = probe(&client_s, &client_c, &host_c, false, &client_seen) => unreachable!(),
        };
        assert_eq!(selected.map(|(direct, _)| direct.client), Some(client.local_addr().unwrap()));
    }
}

#[cfg(test)]
mod peer_reflexive_tests {
    use super::*;

    #[test]
    fn a_cable_is_waited_for_when_wifi_answers_first() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        let (usb, wifi, internet) = (ip("192.168.42.129"), ip("192.168.1.20"), ip("203.0.113.9"));
        assert!(settles(usb, &[usb], false) && !settles(wifi, &[usb], false) && !settles(internet, &[usb], false));
        assert!(settles(wifi, &[], true) && settles(internet, &[], false) && !settles(internet, &[], true));
        assert!(crate::stun::by_cable([ip("203.0.113.9"), ip("2001:db8::1")].into_iter()).is_empty());
    }

    #[tokio::test]
    async fn host_selects_a_client_address_it_only_saw_on_probes() {
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let host_c = candidates(vec![host.local_addr().unwrap()], 1);
        // The client advertised a wrong port, as a symmetric NAT's STUN answer would give.
        let client_c = candidates(vec!["127.0.0.1:9".parse().unwrap()], 2);
        let (host_seen, client_seen) = Default::default();
        let (host_s, client_s) = (plain(&host), plain(&client));
        let started = std::time::Instant::now();
        let selected = tokio::select! {
            found = probe(&host_s, &host_c, &client_c, true, &host_seen) => found,
            _ = probe(&client_s, &client_c, &host_c, false, &client_seen) => panic!("the host waited for the whole probe window"),
        };
        assert!(started.elapsed() < DIRECT_PROBE / 2);
        let (selected, _) = selected.unwrap().expect("host should pick the learned client address");
        assert_eq!(selected.host, host.local_addr().unwrap());
        assert_eq!(selected.client, client.local_addr().unwrap());
    }

    #[tokio::test]
    async fn a_host_behind_a_symmetric_nat_is_reached_at_the_address_the_client_saw() {
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // The host's STUN answer named a port its NAT does not use toward this client.
        let host_c = candidates(vec!["127.0.0.1:9".parse().unwrap()], 1);
        let client_c = candidates(vec![client.local_addr().unwrap()], 2);
        let seen = std::sync::Mutex::new(Seen::default());
        // The host is told the client's address, and the client learns the host's from its probes.
        let host_seen = Default::default();
        let (host_s, client_s) = (plain(&host), plain(&client));
        let host_probe = probe(&host_s, &host_c, &client_c, true, &host_seen);
        let client_probe = probe(&client_s, &client_c, &host_c, false, &seen);
        let selected = tokio::select! {
            found = host_probe => found,
            _ = client_probe => panic!("the host gave up"),
        };
        let (selected, _) = selected.unwrap().expect("the host should accept the address the client saw");
        assert_eq!(selected.host, host.local_addr().unwrap());
        assert!(seen.lock().unwrap().peers.contains(&selected.host), "the client would refuse it");
    }

    #[test]
    fn only_public_ipv6_counts_for_the_preference() {
        assert!(is_global("2409:4060::1".parse().unwrap()));
        assert!(!is_global("fe80::1".parse().unwrap()));
        assert!(!is_global("fd00::1".parse().unwrap()));
        assert!(!is_global("::1".parse().unwrap()));
        assert!(!is_global("49.36.1.1".parse().unwrap()));
    }
}
