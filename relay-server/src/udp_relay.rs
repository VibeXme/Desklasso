//! `desklasso-relay udp`: a tiny authenticated UDP relay a host can run on any free VPS.
//!
//! A host proves it knows the shared secret (HMAC token, see `vmax_relay_wire`),
//! gets one UDP port, and receives everything peers send to that port. Only the
//! registered host address may send out of that port, so the relay cannot be
//! abused as an open relay. Payloads are QUIC packets, already end-to-end
//! encrypted between host and guest; the relay never sees plaintext media.
//!
//! With `Limits::open` any host may register. Then a host only reaches peers that wrote to its port
//! first, or the relay could be told to flood a stranger.

use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::{net::UdpSocket, sync::Mutex, task::JoinHandle};

use crate::vmax_relay_wire::{self as wire, Frame};

const MAX_ALLOCATIONS: usize = 64;
/// An allocation with no registration refresh for this long is closed.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_DATAGRAM: usize = 2048;
/// New ports and refused tokens per address and minute; above it the relay stays silent.
const TRIES_PER_MINUTE: u32 = 30;
const MAX_TRACKED_ADDRESSES: usize = 10_000;
/// Peers one host can answer on an open relay.
const MAX_PEERS: usize = 256;

#[derive(Clone, Copy, Default)]
pub struct Limits {
    /// For each host, both ways together. 0 is no limit.
    pub max_mbps: u32,
    pub open: bool,
}

/// What one host may still send and receive: a bucket that fills at its rate and holds a quarter second.
struct Budget {
    bytes_per_second: f64,
    state: std::sync::Mutex<(f64, Instant)>,
}

impl Budget {
    fn new(max_mbps: u32) -> Self {
        let bytes_per_second = f64::from(max_mbps) * 125_000.0;
        Self { bytes_per_second, state: std::sync::Mutex::new((bytes_per_second / 4.0, Instant::now())) }
    }

    /// Whether `bytes` still fit. What does not is dropped, like on a full link.
    fn take(&self, bytes: usize) -> bool {
        if self.bytes_per_second == 0.0 {
            return true;
        }
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        let left = (state.0 + now.duration_since(state.1).as_secs_f64() * self.bytes_per_second).min(self.bytes_per_second / 4.0);
        let fits = left >= bytes as f64;
        *state = (if fits { left - bytes as f64 } else { left }, now);
        fits
    }
}

/// Peers that wrote to a host's port. `None` on a relay with a secret, whose hosts are trusted.
type Peers = Option<Arc<std::sync::Mutex<HashSet<SocketAddr>>>>;

struct Allocation {
    port: Arc<UdpSocket>,
    last_refresh: Instant,
    budget: Arc<Budget>,
    peers: Peers,
    forward: JoinHandle<()>,
}

impl Drop for Allocation {
    fn drop(&mut self) {
        self.forward.abort();
    }
}

type Table = Arc<Mutex<HashMap<SocketAddr, Allocation>>>;

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub async fn run(bind: &str, secret: String, limits: Limits) -> Result<(), Box<dyn std::error::Error>> {
    let control = Arc::new(UdpSocket::bind(bind).await?);
    eprintln!("Desklasso UDP relay listening at {}", control.local_addr()?);
    Ok(serve(control, secret.into_bytes(), limits).await?)
}

pub async fn serve(control: Arc<UdpSocket>, secret: Vec<u8>, limits: Limits) -> Result<(), String> {
    if !limits.open && secret.len() < wire::MIN_SECRET_LEN {
        return Err(format!("the relay secret needs at least {} characters", wire::MIN_SECRET_LEN));
    }
    let table: Table = Arc::default();
    {
        let table = Arc::clone(&table);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(IDLE_TIMEOUT / 4).await;
                table.lock().await.retain(|_, a| a.last_refresh.elapsed() < IDLE_TIMEOUT);
            }
        });
    }
    let mut buf = vec![0u8; MAX_DATAGRAM];
    let mut tries: HashMap<IpAddr, u32> = HashMap::new();
    let mut minute = Instant::now();
    loop {
        let (len, from) = match control.recv_from(&mut buf).await {
            Ok(received) => received,
            Err(error) => {
                // Windows reports ICMP "port unreachable" as a recv error; keep serving.
                tracing::debug!(%error, "relay control receive failed");
                continue;
            }
        };
        match wire::decode(&buf[..len]) {
            Some(Frame::Register { expiry, room, mac }) => {
                // A host that keeps its port open is not a new try.
                if !table.lock().await.contains_key(&from) {
                    if minute.elapsed() >= Duration::from_secs(60) {
                        tries.clear();
                        minute = Instant::now();
                    }
                    if tries.len() >= MAX_TRACKED_ADDRESSES && !tries.contains_key(&from.ip()) {
                        continue;
                    }
                    let count = tries.entry(from.ip()).or_default();
                    *count += 1;
                    if *count > TRIES_PER_MINUTE {
                        continue;
                    }
                }
                let reply = if !limits.open && !wire::verify(&secret, room, expiry, &mac, unix_now()) {
                    tracing::warn!(%from, "relay registration with a bad token");
                    Frame::Rejected.encode()
                } else {
                    match allocate(&table, &control, from, limits).await {
                        Some(port) => Frame::Allocated { port }.encode(),
                        None => Frame::Rejected.encode(),
                    }
                };
                let _ = control.send_to(&reply, from).await;
            }
            Some(Frame::Send { peer, payload }) => {
                // Only a registered host may send out of its port.
                let port = table
                    .lock()
                    .await
                    .get(&from)
                    .filter(|a| a.peers.as_ref().is_none_or(|peers| locked(peers).contains(&peer)) && a.budget.take(payload.len()))
                    .map(|a| Arc::clone(&a.port));
                if let Some(port) = port {
                    let _ = port.send_to(payload, peer).await;
                }
            }
            _ => {}
        }
    }
}

fn locked(peers: &std::sync::Mutex<HashSet<SocketAddr>>) -> std::sync::MutexGuard<'_, HashSet<SocketAddr>> {
    peers.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Opens (or refreshes) the relayed port for `host` and returns its number.
async fn allocate(table: &Table, control: &Arc<UdpSocket>, host: SocketAddr, limits: Limits) -> Option<u16> {
    let mut table = table.lock().await;
    if let Some(existing) = table.get_mut(&host) {
        existing.last_refresh = Instant::now();
        return existing.port.local_addr().ok().map(|a| a.port());
    }
    if table.len() >= MAX_ALLOCATIONS {
        tracing::warn!("relay full: refusing a new host");
        return None;
    }
    let ip = control.local_addr().ok()?.ip();
    let port = Arc::new(UdpSocket::bind(SocketAddr::new(ip, 0)).await.ok()?);
    let number = port.local_addr().ok()?.port();
    let budget = Arc::new(Budget::new(limits.max_mbps));
    let peers: Peers = limits.open.then(Arc::default);
    let forward = {
        let port = Arc::clone(&port);
        let control = Arc::clone(control);
        let (budget, peers) = (Arc::clone(&budget), peers.clone());
        tokio::spawn(async move {
            let mut buf = vec![0u8; MAX_DATAGRAM];
            loop {
                let Ok((len, peer)) = port.recv_from(&mut buf).await else {
                    continue;
                };
                if !budget.take(len) {
                    continue;
                }
                if let Some(peers) = &peers {
                    let mut peers = locked(peers);
                    if peers.len() >= MAX_PEERS && !peers.contains(&peer) {
                        continue;
                    }
                    peers.insert(peer);
                }
                let frame = Frame::Data { peer, payload: &buf[..len] }.encode();
                let _ = control.send_to(&frame, host).await;
            }
        })
    };
    tracing::info!(%host, port = number, "relay port opened");
    table.insert(host, Allocation { port, last_refresh: Instant::now(), budget, peers, forward });
    Some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "test-relay-secret-123";

    async fn start() -> SocketAddr {
        start_with(Limits::default()).await
    }

    async fn start_with(limits: Limits) -> SocketAddr {
        let control = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let addr = control.local_addr().unwrap();
        tokio::spawn(serve(control, SECRET.as_bytes().to_vec(), limits));
        addr
    }

    async fn heard(socket: &UdpSocket) -> Option<usize> {
        let mut buf = [0u8; MAX_DATAGRAM];
        tokio::time::timeout(Duration::from_millis(300), socket.recv_from(&mut buf)).await.ok()?.ok().map(|(len, _)| len)
    }

    #[tokio::test]
    async fn one_host_cannot_use_more_than_its_share() {
        // 1 Mbps holds 31 kB at most, which is 31 of these at once.
        let relay = start_with(Limits { max_mbps: 1, open: false }).await;
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let Frame::Allocated { port } = register(&host, relay, SECRET).await else { panic!("rejected") };
        let guest = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for _ in 0..100 {
            guest.send_to(&[7; 1000], (relay.ip(), port)).await.unwrap();
        }
        let mut arrived = 0;
        while heard(&host).await.is_some() {
            arrived += 1;
        }
        assert!((25..45).contains(&arrived), "{arrived} of 100");
        assert!(Budget::new(0).take(usize::MAX), "0 is no limit");
    }

    #[tokio::test]
    async fn guessing_secrets_gets_no_more_answers_but_a_host_stays_connected() {
        let relay = start().await;
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        assert!(matches!(register(&host, relay, SECRET).await, Frame::Allocated { .. }));
        let stranger = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for _ in 1..TRIES_PER_MINUTE {
            assert_eq!(register(&stranger, relay, "not-the-relay-secret").await, Frame::Rejected);
        }
        let frame = Frame::Register { expiry: 0, room: "room", mac: [0; 32] };
        stranger.send_to(&frame.encode(), relay).await.unwrap();
        assert_eq!(heard(&stranger).await, None);
        assert!(matches!(register(&host, relay, SECRET).await, Frame::Allocated { .. }), "a refresh always works");
    }

    #[tokio::test]
    async fn an_open_relay_never_writes_to_someone_who_did_not_write_first() {
        let relay = start_with(Limits { max_mbps: 0, open: true }).await;
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let Frame::Allocated { port } = register(&host, relay, "any words at all").await else { panic!("rejected") };
        let guest = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let send = Frame::Send { peer: guest.local_addr().unwrap(), payload: b"hello" }.encode();
        host.send_to(&send, relay).await.unwrap();
        assert_eq!(heard(&guest).await, None);
        guest.send_to(b"hi", (relay.ip(), port)).await.unwrap();
        assert!(heard(&host).await.is_some());
        host.send_to(&send, relay).await.unwrap();
        assert_eq!(heard(&guest).await, Some(5));
    }

    async fn register(host: &UdpSocket, relay: SocketAddr, secret: &str) -> Frame<'static> {
        let expiry = unix_now() + 600;
        let frame = Frame::Register { expiry, room: "room", mac: wire::token(secret.as_bytes(), "room", expiry) };
        host.send_to(&frame.encode(), relay).await.unwrap();
        let mut buf = vec![0u8; 64];
        let (len, _) = tokio::time::timeout(Duration::from_secs(2), host.recv_from(&mut buf)).await.unwrap().unwrap();
        match wire::decode(&buf[..len]).unwrap() {
            Frame::Allocated { port } => Frame::Allocated { port },
            Frame::Rejected => Frame::Rejected,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn valid_secret_gets_a_port_and_forwards_both_ways() {
        let relay = start().await;
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let Frame::Allocated { port } = register(&host, relay, SECRET).await else { panic!("rejected") };
        let relayed = SocketAddr::new(relay.ip(), port);

        let guest = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        guest.send_to(b"hello host", relayed).await.unwrap();
        let mut buf = vec![0u8; 256];
        let (len, _) = tokio::time::timeout(Duration::from_secs(2), host.recv_from(&mut buf)).await.unwrap().unwrap();
        let Some(Frame::Data { peer, payload }) = wire::decode(&buf[..len]) else { panic!("no data frame") };
        assert_eq!(payload, b"hello host");
        assert_eq!(peer, guest.local_addr().unwrap());

        host.send_to(&Frame::Send { peer, payload: b"hello guest" }.encode(), relay).await.unwrap();
        let (len, from) = tokio::time::timeout(Duration::from_secs(2), guest.recv_from(&mut buf)).await.unwrap().unwrap();
        assert_eq!(&buf[..len], b"hello guest");
        assert_eq!(from, relayed, "replies leave from the relayed port");
    }

    #[tokio::test]
    async fn wrong_secret_is_rejected_and_unregistered_senders_are_ignored() {
        let relay = start().await;
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        assert_eq!(register(&host, relay, "not-the-relay-secret").await, Frame::Rejected);

        // A stranger cannot make the relay send anywhere.
        let target = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let frame = Frame::Send { peer: target.local_addr().unwrap(), payload: b"spam" }.encode();
        host.send_to(&frame, relay).await.unwrap();
        let mut buf = [0u8; 16];
        assert!(tokio::time::timeout(Duration::from_millis(300), target.recv_from(&mut buf)).await.is_err());
    }

    #[tokio::test]
    async fn the_app_host_conn_carries_traffic_through_the_relay() {
        use webrtc_util::Conn;
        let relay = start().await;
        let conn = crate::vmax_relay_client::VmaxRelayConn::allocate(&relay.to_string(), SECRET).await.unwrap();
        let relayed = conn.local_addr().unwrap();
        let guest = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        guest.send_to(b"ping", relayed).await.unwrap();
        let mut buf = [0u8; 64];
        let (len, from) = tokio::time::timeout(Duration::from_secs(2), conn.recv_from(&mut buf)).await.unwrap().unwrap();
        assert_eq!((&buf[..len], from), (&b"ping"[..], guest.local_addr().unwrap()));
        conn.send_to(b"pong", from).await.unwrap();
        let (len, from) = tokio::time::timeout(Duration::from_secs(2), guest.recv_from(&mut buf)).await.unwrap().unwrap();
        assert_eq!((&buf[..len], from), (&b"pong"[..], relayed));

        let refused = crate::vmax_relay_client::VmaxRelayConn::allocate(&relay.to_string(), "wrong-secret-0000").await;
        assert_eq!(refused.err().map(|e| e.kind()), Some(std::io::ErrorKind::PermissionDenied));
    }

    #[tokio::test]
    async fn short_secrets_are_refused_at_startup() {
        let control = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        assert!(serve(control, b"short".to_vec(), Limits::default()).await.is_err());
    }
}
