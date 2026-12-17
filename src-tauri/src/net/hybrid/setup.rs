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
// A path that answers ends the wait at once; only a stream that falls back waits it all.
// 1 s often ended before a 5G radio woke from idle and opened its side, so it fell to the relay.
const DIRECT_PROBE: Duration = Duration::from_millis(2500);
/// After an IPv4 answer, how long the host still waits for IPv6, which needs no NAT.
const IPV6_GRACE: Duration = Duration::from_millis(250);
const MAX_MESSAGE: usize = 32 * 1024;

pub(super) async fn write<T: Serialize>(send: &mut SendStream, message: &T) -> Result<()> {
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

pub(super) async fn read_within<T: DeserializeOwned>(recv: &mut RecvStream, limit: Duration) -> Result<T> {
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
fn relay_reason(relay_only: bool, found_public: bool, ports_change: bool, step: &str) -> String {
    if relay_only {
        return "Relay chosen in settings on this PC or the host".into();
    }
    let mut reason = step.to_string();
    if !found_public {
        reason.push_str("; this PC found no public address (STUN got no answer)");
    } else if ports_change {
        reason.push_str("; this PC's router gives each destination its own port");
    }
    reason
}

pub(super) async fn negotiate(
    carrier: Connection,
    mut signaling: Exchange,
    config: &NetworkConfig,
    host: bool,
) -> Result<(Transport, Option<String>)> {
    let bind = || -> std::io::Result<UdpSocket> {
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
    };
    let mut socket = bind()?;
    // Host addresses the client saw on authenticated probes, which a symmetric NAT can make
    // differ from the address the host advertised.
    let seen = std::sync::Mutex::new(Vec::new());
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
                predicted_targets(public, &ipv4_mappings(&socket, &servers, NAT_CHECK).await)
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
    };
    signaling.send(&current).await?;
    let remote: Candidates = signaling.recv().await?;
    ensure!(remote.direct.len() <= MAX_CANDIDATES, "Too many candidates");
    let relay_only = current.relay_only || remote.relay_only;
    let why = |step: &str| Some(relay_reason(relay_only, found_public, ports_change, step));
    let decided: Option<Direct> = if host {
        let direct = if relay_only {
            None
        } else {
            probe(&socket, &current, &remote, true, &seen).await?
        };
        signaling.send(&direct).await?;
        direct
    } else if relay_only {
        signaling.recv().await?
    } else {
        // Answers the host's probes until the host has decided.
        let probes = async {
            match probe(&socket, &current, &remote, false, &seen).await {
                Err(error) => error,
                Ok(_) => std::future::pending().await,
            }
        };
        tokio::select! {
            decided = signaling.recv() => decided?,
            error = probes => return Err(error),
        }
    };
    if let Some(direct) = decided {
        let peer = if host { direct.client } else { direct.host };
        let local_addr = if host { direct.host } else { direct.client };
        // Both participants validate the addresses from the encrypted exchange. Either address may be
        // peer-reflexive (symmetric/carrier NAT): the host learns the client's from authenticated probes,
        // and the client accepts a host address only if the host advertised it or probed from it.
        let own = if host {
            valid_candidate(local_addr)
        } else {
            remote.direct.contains(&peer) || seen.lock().unwrap().contains(&peer)
        };
        let valid = valid_candidate(peer) && own;
        signaling.send(&valid).await?;
        let remote_valid: bool = signaling.recv().await?;
        if !valid || !remote_valid {
            let rtc = RtcLink::connect(socket, carrier, signaling, config, host, relay_only).await?;
            return Ok((Transport::Rtc(rtc), why("A direct address was refused as not the peer's")));
        }
        let raw = RawLink::new(socket, peer, media_key(key), media_key(remote.key), host).await.map(|mut raw| {
            raw.balance_groups(remote.balanced_groups);
            raw
        });
        signaling.send(&raw.is_ok()).await?;
        let remote_ready: bool = signaling.recv().await?;
        if let Ok(raw) = raw
            && remote_ready
        {
            signaling.finish().await?;
            return Ok((Transport::Raw(raw), None));
        }
        socket = bind()?;
        let rtc = RtcLink::connect(socket, carrier, signaling, config, host, relay_only).await?;
        return Ok((Transport::Rtc(rtc), why("The direct link answered but did not start")));
    }
    let rtc = RtcLink::connect(socket, carrier, signaling, config, host, relay_only).await?;
    let step = if host {
        "No direct answer from the viewer within 2.5 s"
    } else {
        "The host got no direct answer from this PC within 2.5 s"
    };
    Ok((Transport::Rtc(rtc), why(step)))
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
    hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, &key),
        b"vmax raw media encryption/1",
    )
    .as_ref()
    .try_into()
    .expect("SHA-256 tag is 32 bytes")
}

fn valid_candidate(addr: SocketAddr) -> bool {
    addr.port() != 0
        && !addr.ip().is_unspecified()
        && !addr.ip().is_multicast()
        && !matches!(addr.ip(), IpAddr::V4(ip) if ip.is_broadcast())
}

async fn probe(
    socket: &UdpSocket,
    local: &Candidates,
    remote: &Candidates,
    host: bool,
    seen: &std::sync::Mutex<Vec<SocketAddr>>,
) -> Result<Option<Direct>> {
    let outgoing = hmac::Key::new(hmac::HMAC_SHA256, &local.key);
    let incoming = hmac::Key::new(hmac::HMAC_SHA256, &remote.key);
    let ipv6 = socket.local_addr()?.is_ipv6();
    const PROBE_DATA: usize = 30;
    let mut buf = [0; PROBE_DATA + 32];
    let mut ticks = interval(Duration::from_millis(25));
    let deadline = tokio::time::sleep(DIRECT_PROBE);
    tokio::pin!(deadline);
    // Prefer IPv6 when both sides have it: an IPv4 answer waits a moment for one.
    let has_ipv6 = |list: &[SocketAddr]| list.iter().any(|addr| is_global(addr.ip()));
    let both_ipv6 = has_ipv6(&local.direct) && has_ipv6(&remote.direct);
    let mut ipv4: Option<Direct> = None;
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
            },
            received = socket.recv_from(&mut buf) => {
                let Ok((size, from)) = received else { continue };
                if size != buf.len() || hmac::verify(&incoming, &buf[..PROBE_DATA], &buf[PROBE_DATA..]).is_err() { continue; }
                let from = canonical_addr(from);
                if buf[0] == 1 {
                    if !host {
                        let mut seen = seen.lock().unwrap();
                        if seen.len() < 8 && !seen.contains(&from) {
                            seen.push(from);
                        }
                    }
                    let msg = probe_packet(&outgoing, 2, buf[1], buf[2..10].try_into()?, Some(from));
                    let _ = socket.send_to(&msg, socket_target(from, ipv6)).await;
                    if host && learned.len() < 4 && valid_candidate(from) && !remote.direct.contains(&from) && !learned.contains(&from) {
                        learned.push(from);
                    }
                } else if host && buf[0] == 2 && buf[2..10] == nonce {
                    if buf[1] != LEARNED && remote.direct.get(usize::from(buf[1])).is_none() { continue; }
                    let ip = std::net::Ipv6Addr::from(<[u8; 16]>::try_from(&buf[10..26])?);
                    let host_addr = canonical_addr(SocketAddr::new(ip.into(), u16::from_be_bytes(buf[26..28].try_into()?)));
                    // The client reports where this host's probe came from. Behind a symmetric NAT that is
                    // not the advertised address, and it is the one the client must send to.
                    if !valid_candidate(host_addr) { continue; }
                    let found = Direct { host: host_addr, client: from };
                    if from.is_ipv6() || !both_ipv6 {
                        return Ok(Some(found));
                    }
                    if ipv4.is_none() {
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

/// A public IPv6 address (2000::/3), not link-local, unique-local or loopback.
fn is_global(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V6(ip) if ip.segments()[0] & 0xe000 == 0x2000)
}

/// Probe index for a peer-reflexive target the host learned; candidate lists hold at most 16.
const LEARNED: u8 = 0xFF;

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
mod relay_reason_tests {
    use super::*;

    #[test]
    fn the_reason_names_what_this_pc_saw() {
        assert!(relay_reason(true, false, true, "x").contains("settings"));
        let step = "The host got no direct answer from this PC within 2.5 s";
        assert!(relay_reason(false, false, false, step).ends_with("found no public address (STUN got no answer)"));
        assert!(relay_reason(false, true, true, step).ends_with("its own port"));
        assert_eq!(relay_reason(false, true, false, step), step);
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
        let host_c = Candidates { direct: vec![host.local_addr().unwrap()], key: [1; 32], relay_only: false, balanced_groups: true };
        let client_c = Candidates { direct, key: [2; 32], relay_only: false, balanced_groups: true };
        let (host_seen, client_seen) = Default::default();
        let selected = tokio::select! {
            selected = probe(&host, &host_c, &client_c, true, &host_seen) => selected.unwrap(),
            _ = probe(&client, &client_c, &host_c, false, &client_seen) => unreachable!(),
        };
        assert_eq!(selected.map(|direct| direct.client), Some(client.local_addr().unwrap()));
    }
}

#[cfg(test)]
mod peer_reflexive_tests {
    use super::*;

    #[tokio::test]
    async fn host_selects_a_client_address_it_only_saw_on_probes() {
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let host_c = Candidates { direct: vec![host.local_addr().unwrap()], key: [1; 32], relay_only: false, balanced_groups: true };
        // The client advertised a wrong port, as a symmetric NAT's STUN answer would give.
        let client_c = Candidates { direct: vec!["127.0.0.1:9".parse().unwrap()], key: [2; 32], relay_only: false, balanced_groups: true };
        let (host_seen, client_seen) = Default::default();
        let started = std::time::Instant::now();
        let selected = tokio::select! {
            found = probe(&host, &host_c, &client_c, true, &host_seen) => found,
            _ = probe(&client, &client_c, &host_c, false, &client_seen) => panic!("the host waited for the whole probe window"),
        };
        assert!(started.elapsed() < DIRECT_PROBE / 2);
        let selected = selected.unwrap().expect("host should pick the learned client address");
        assert_eq!(selected.host, host.local_addr().unwrap());
        assert_eq!(selected.client, client.local_addr().unwrap());
    }

    #[tokio::test]
    async fn a_host_behind_a_symmetric_nat_is_reached_at_the_address_the_client_saw() {
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // The host's STUN answer named a port its NAT does not use toward this client.
        let host_c = Candidates { direct: vec!["127.0.0.1:9".parse().unwrap()], key: [1; 32], relay_only: false, balanced_groups: true };
        let client_c = Candidates { direct: vec![client.local_addr().unwrap()], key: [2; 32], relay_only: false, balanced_groups: true };
        let seen = std::sync::Mutex::new(Vec::new());
        // The host is told the client's address, and the client learns the host's from its probes.
        let host_seen = Default::default();
        let host_probe = probe(&host, &host_c, &client_c, true, &host_seen);
        let client_probe = probe(&client, &client_c, &host_c, false, &seen);
        let selected = tokio::select! {
            found = host_probe => found,
            _ = client_probe => panic!("the host gave up"),
        };
        let selected = selected.unwrap().expect("the host should accept the address the client saw");
        assert_eq!(selected.host, host.local_addr().unwrap());
        assert!(seen.lock().unwrap().contains(&selected.host), "the client would refuse it");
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
