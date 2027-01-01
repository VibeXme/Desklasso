//! Quality of Service: marks real-time packets so routers and Wi-Fi send them first. Off unless
//! the user turns it on, because some routers and providers drop marked packets.
//!
//! Who marks what:
//! - Linux and Android: `IP_TOS` / `IPV6_TCLASS`. [`Mark`] sets it on the sockets Desklasso sends
//!   on itself. iroh and quinn give every packet its own value, which replaces the socket's, so
//!   their vendored UDP crates add [`noq_udp::mark::TOS`] to it.
//! - Windows: qWave flows, one for each socket and destination. Microsoft advises against `IP_TOS`,
//!   and older versions ignore it. The vendored crates report every send, as iroh hides its sockets.
//!
//! A socket that carries everything (iroh, the legacy connections) is marked as voice. Relays
//! (TURN, the regional relay, iroh's own) stay unmarked.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use serde::Serialize;
use socket2::SockRef;

/// Expedited Forwarding (DSCP 46): voice, input and control. WMM's voice queue.
const EF: u8 = 46 << 2;
/// Assured Forwarding 41 (DSCP 34): the picture. WMM's video queue.
const AF41: u8 = 34 << 2;

/// Odd while packets are marked. Each change counts up, so a [`Mark`] sees one it slept through.
static EPOCH: AtomicU32 = AtomicU32::new(0);
static STATE: Mutex<State> = Mutex::new(State {
    enabled: false,
    auto_fallback: false,
    fell_back: false,
    warning: false,
    paused_until: None,
    links: None,
});

struct State {
    enabled: bool,
    auto_fallback: bool,
    /// The watchdog stopped marking, until the user turns it on again.
    fell_back: bool,
    warning: bool,
    /// A new connection is being measured without marks until then.
    paused_until: Option<Instant>,
    links: Option<HashMap<String, Link>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn marking() -> bool {
    EPOCH.load(Ordering::Acquire) % 2 == 1
}

#[derive(Serialize)]
pub struct QosStatus {
    enabled: bool,
    /// "off", "checking", "ready", "active", "unavailable" or "fallback".
    state: &'static str,
    backend: &'static str,
    /// What voice and input leave with, once known.
    dscp_class: Option<&'static str>,
    /// Why it is unavailable.
    reason: Option<String>,
    /// The connection got worse after marking began.
    warning: bool,
}

/// Takes effect at once, also on open connections.
#[tauri::command(async)]
pub fn set_qos(enabled: bool, auto_fallback: bool) -> QosStatus {
    {
        let mut state = lock(&STATE);
        state.auto_fallback = auto_fallback;
        if state.enabled != enabled {
            state.enabled = enabled;
            (state.fell_back, state.warning, state.paused_until) = (false, false, None);
            stop();
        }
    }
    resume();
    qos_status()
}

#[tauri::command(async)]
pub fn qos_status() -> QosStatus {
    let state = lock(&STATE);
    let (dscp_class, reason) = backend::report();
    QosStatus {
        enabled: state.enabled,
        state: match () {
            _ if !state.enabled => "off",
            _ if state.fell_back => "fallback",
            _ if reason.is_some() => "unavailable",
            _ if !marking() => "checking",
            _ if dscp_class.is_none() => "ready",
            _ => "active",
        },
        backend: backend::NAME,
        dscp_class,
        reason,
        warning: state.warning,
    }
}

/// Starts marking if nothing speaks against it. Windows may take a moment to answer.
fn resume() {
    if !lock(&STATE).enabled || marking() {
        return;
    }
    backend::open();
    let mut state = lock(&STATE);
    if marking() {
        return;
    }
    if !state.enabled || state.fell_back || state.paused_until.is_some_and(|until| Instant::now() < until) {
        return backend::close();
    }
    state.paused_until = None;
    backend::mark_crates(EF);
    EPOCH.fetch_add(1, Ordering::AcqRel);
}

/// Called with `STATE` locked.
fn stop() {
    if marking() {
        EPOCH.fetch_add(1, Ordering::AcqRel);
    }
    backend::mark_crates(0);
    backend::close();
}

/// The marks of one socket that Desklasso sends on itself.
#[derive(Default)]
pub(crate) struct Mark {
    applied: Option<(u32, SocketAddr, u8)>,
    backend: backend::SocketMark,
}

impl Mark {
    /// Call before each send; only a change costs anything.
    pub(crate) fn set(&mut self, socket: SockRef<'_>, to: SocketAddr, video: bool) {
        let epoch = EPOCH.load(Ordering::Acquire);
        let class = match epoch % 2 == 1 {
            false => 0,
            // A flow on Windows has one class, so a socket that sends the picture stays with it.
            true if video || cfg!(windows) && self.applied.is_some_and(|(at, _, class)| at == epoch && class == AF41) => AF41,
            true => EF,
        };
        if self.applied == Some((epoch, to, class)) || self.applied.is_none() && class == 0 {
            return;
        }
        self.backend.apply(&socket, to, class);
        self.applied = Some((epoch, to, class));
    }
}

// The watchdog: compares a connection with how it was before its packets were marked.

/// How long a new connection is measured without marks. The voice chat reports every 2 s.
const MEASURE: Duration = Duration::from_secs(5);
/// Later trouble has other causes.
const WATCH: Duration = Duration::from_secs(30);
/// A short spike is normal.
const BAD_FOR: Duration = Duration::from_secs(3);

struct Link {
    /// RTT in ms and loss in percent without marks, once measured.
    base: Option<(f64, f64)>,
    marked: Option<Instant>,
    bad: Option<Instant>,
    seen: Instant,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Fine,
    /// A new connection: measure it without marks first.
    Measure,
    Trouble,
}

/// `sample` is RTT and loss, or `None` once the connection had to go through a relay.
fn judge(links: &mut HashMap<String, Link>, now: Instant, who: &str, sample: Option<(f64, f64)>, marking: bool) -> Verdict {
    links.retain(|_, link| now.saturating_duration_since(link.seen) < Duration::from_secs(10));
    let Some((rtt, loss)) = sample else {
        let marked = links.remove(who).and_then(|link| link.marked);
        return if marking && marked.is_some_and(|at| now.saturating_duration_since(at) < WATCH) { Verdict::Trouble } else { Verdict::Fine };
    };
    let new = !links.contains_key(who);
    let link = links.entry(who.into()).or_insert(Link { base: None, marked: None, bad: None, seen: now });
    link.seen = now;
    if !marking {
        let (old_rtt, old_loss) = link.base.unwrap_or((rtt, loss));
        link.base = Some((old_rtt + (rtt - old_rtt) * 0.2, old_loss + (loss - old_loss) * 0.2));
        (link.marked, link.bad) = (None, None);
        return Verdict::Fine;
    }
    if new {
        return Verdict::Measure;
    }
    let marked = *link.marked.get_or_insert(now);
    let worse = link.base.is_some_and(|(base_rtt, base_loss)| rtt > base_rtt * 2.0 + 30.0 || loss > base_loss + 5.0);
    if !worse || now.saturating_duration_since(marked) >= WATCH {
        link.bad = None;
        return Verdict::Fine;
    }
    let bad = *link.bad.get_or_insert(now);
    if now.saturating_duration_since(bad) < BAD_FOR { Verdict::Fine } else { Verdict::Trouble }
}

/// Tells the watchdog how a connection does. Also while QoS is off, so turning it on has
/// something to compare with.
pub(crate) fn observe(who: &str, sample: Option<(f64, f64)>) {
    let mut state = lock(&STATE);
    match judge(state.links.get_or_insert_default(), Instant::now(), who, sample, marking()) {
        Verdict::Fine => {}
        Verdict::Measure => {
            state.paused_until = Some(Instant::now() + MEASURE);
            stop();
            std::thread::spawn(|| {
                std::thread::sleep(MEASURE);
                resume();
            });
        }
        Verdict::Trouble if !state.warning => {
            tracing::warn!(fallback = state.auto_fallback, "the connection got worse after QoS marking began");
            state.warning = true;
            if state.auto_fallback {
                state.fell_back = true;
                stop();
            }
        }
        Verdict::Trouble => {}
    }
}

pub(crate) fn observe_stream(now: &crate::network::NetworkTelemetry) {
    if now.phase != crate::network::ConnectionPhase::Connected {
        return;
    }
    if now.relayed {
        // With several guests, one of them on a relay says nothing about the others.
        if now.active_players <= 1 {
            let streams: Vec<_> = lock(&STATE).links.iter().flatten().filter(|(who, _)| who.starts_with("stream ")).map(|(who, _)| who.clone()).collect();
            streams.iter().for_each(|who| observe(who, None));
        }
    } else if let Some(peer) = now.active_peer_addr.filter(|_| now.rtt_ms > 0.0) {
        observe(&format!("stream {peer}"), Some((now.rtt_ms, now.packet_loss_pct)));
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod backend {
    use super::*;
    use std::os::fd::AsRawFd;

    pub const NAME: &str = "IP_TOS";
    static REFUSED: Mutex<Option<i32>> = Mutex::new(None);

    pub fn open() {
        *lock(&REFUSED) = None;
    }
    pub fn close() {}

    pub fn report() -> (Option<&'static str>, Option<String>) {
        (Some("EF"), lock(&REFUSED).map(|code| format!("the system refused it ({code})")))
    }

    pub fn mark_crates(class: u8) {
        noq_udp::mark::TOS.store(class, Ordering::Relaxed);
        quinn_udp::mark::TOS.store(class, Ordering::Relaxed);
    }

    #[derive(Default)]
    pub struct SocketMark;

    impl SocketMark {
        pub fn apply(&mut self, socket: &SockRef<'_>, _to: SocketAddr, class: u8) {
            let set = |level, name, value: libc::c_int| {
                // SAFETY: a live socket, and a value of the size these options take.
                let done = unsafe {
                    libc::setsockopt(socket.as_raw_fd(), level, name, (&raw const value).cast(), size_of::<libc::c_int>() as libc::socklen_t)
                };
                if done == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
            };
            // An IPv6 socket needs both, as it also reaches IPv4 peers.
            let v4 = set(libc::IPPROTO_IP, libc::IP_TOS, class.into());
            let v6 = set(libc::IPPROTO_IPV6, libc::IPV6_TCLASS, class.into());
            // IP_TOS also picks the local queue, and takes AF41 for bulk. So this comes after it.
            let _ = set(libc::SOL_SOCKET, libc::SO_PRIORITY, match class { EF => 6, AF41 => 5, _ => 0 });
            if let (Err(error), Err(_)) = (v4, v6) {
                *lock(&REFUSED) = error.raw_os_error();
            }
        }
    }
}

#[cfg(windows)]
mod backend {
    use super::*;
    use std::{collections::HashSet, ffi::c_void, os::windows::io::AsRawSocket, ptr};
    use windows::{
        Win32::{
            Foundation::GetLastError,
            System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        },
        core::{PCSTR, s, w},
    };

    pub const NAME: &str = "qWave";

    const QOS_TRAFFIC_AUDIO_VIDEO: i32 = 3;
    const QOS_TRAFFIC_VOICE: i32 = 4;
    /// Right for Desklasso: without it qWave sends probes of its own to measure the link, and
    /// expects the app to shape its rate to the answers, which `pacer.rs` already does.
    const QOS_NON_ADAPTIVE_FLOW: u32 = 2;
    const QOS_SET_OUTGOING_DSCP_VALUE: i32 = 2;

    type CreateHandle = unsafe extern "system" fn(*const [u16; 2], *mut *mut c_void) -> i32;
    type CloseHandle = unsafe extern "system" fn(*mut c_void) -> i32;
    type AddSocketToFlow = unsafe extern "system" fn(*mut c_void, usize, *const c_void, i32, u32, *mut u32) -> i32;
    type RemoveSocketFromFlow = unsafe extern "system" fn(*mut c_void, usize, u32, u32) -> i32;
    type SetFlow = unsafe extern "system" fn(*mut c_void, u32, i32, u32, *const c_void, u32, *mut c_void) -> i32;

    /// Loaded when first used: Windows Server comes without it, and Desklasso must still start.
    #[derive(Clone, Copy)]
    struct Library {
        create: CreateHandle,
        close: CloseHandle,
        add: AddSocketToFlow,
        remove: RemoveSocketFromFlow,
        set: SetFlow,
    }

    fn library() -> Option<Library> {
        static LIBRARY: std::sync::OnceLock<Option<Library>> = std::sync::OnceLock::new();
        *LIBRARY.get_or_init(|| {
            // SAFETY: the system's own DLL, which stays loaded, and the signatures in qos2.h.
            unsafe {
                let module = LoadLibraryExW(w!("qwave.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
                let get = |name: PCSTR| GetProcAddress(module, name);
                Some(Library {
                    create: std::mem::transmute::<_, CreateHandle>(get(s!("QOSCreateHandle"))?),
                    close: std::mem::transmute::<_, CloseHandle>(get(s!("QOSCloseHandle"))?),
                    add: std::mem::transmute::<_, AddSocketToFlow>(get(s!("QOSAddSocketToFlow"))?),
                    remove: std::mem::transmute::<_, RemoveSocketFromFlow>(get(s!("QOSRemoveSocketFromFlow"))?),
                    set: std::mem::transmute::<_, SetFlow>(get(s!("QOSSetFlow"))?),
                })
            }
        })
    }

    struct Qwave {
        library: Library,
        handle: *mut c_void,
        /// What iroh and quinn already have a flow for, or can't have one.
        seen: HashSet<(u64, SocketAddr)>,
        dscp: Option<&'static str>,
        refused: Option<u32>,
    }

    // SAFETY: a qWave handle belongs to the process, and QWAVE's lock lets one thread in at a time.
    unsafe impl Send for Qwave {}

    impl Drop for Qwave {
        fn drop(&mut self) {
            // SAFETY: our own handle, closed once. This also removes all its flows.
            unsafe { (self.library.close)(self.handle) };
        }
    }

    static QWAVE: Mutex<Option<Qwave>> = Mutex::new(None);
    static PROBLEM: Mutex<Option<String>> = Mutex::new(None);

    pub fn open() {
        let mut qwave = lock(&QWAVE);
        if qwave.is_some() {
            return;
        }
        *lock(&PROBLEM) = None;
        let Some(library) = library() else {
            *lock(&PROBLEM) = Some("qWave not installed".into());
            return;
        };
        let mut handle = ptr::null_mut();
        // SAFETY: version 1.0, and a place for the handle.
        if unsafe { (library.create)(&[1, 0], &mut handle) } == 0 {
            // SAFETY: reads this thread's last error.
            let code = unsafe { GetLastError() }.0;
            tracing::warn!(code, "qWave is unavailable");
            *lock(&PROBLEM) = Some(match code {
                // ERROR_SERVICE_DISABLED, ERROR_SERVICE_NOT_ACTIVE, ERROR_SERVICE_DEPENDENCY_FAIL
                1058 | 1062 | 1068 => "qWave service stopped".into(),
                code => format!("qWave error {code}"),
            });
            return;
        }
        *qwave = Some(Qwave { library, handle, seen: HashSet::new(), dscp: None, refused: None });
    }

    pub fn close() {
        *lock(&QWAVE) = None;
    }

    pub fn report() -> (Option<&'static str>, Option<String>) {
        let qwave = lock(&QWAVE);
        let (dscp, refused) = qwave.as_ref().map_or((None, None), |qwave| (qwave.dscp, qwave.refused));
        let refused = refused.filter(|_| dscp.is_none()).map(|code| format!("qWave error {code}"));
        (dscp, lock(&PROBLEM).clone().or(refused))
    }

    pub fn mark_crates(_class: u8) {
        let _ = noq_udp::mark::HOOKS.set(noq_udp::mark::Hooks { open: forget, send: sending });
        let _ = quinn_udp::mark::HOOKS.set(quinn_udp::mark::Hooks { open: forget, send: sending });
    }

    fn forget(socket: u64) {
        if let Some(qwave) = lock(&QWAVE).as_mut() {
            qwave.seen.retain(|(known, _)| *known != socket);
        }
    }

    fn sending(socket: u64, to: SocketAddr) {
        if !marking() {
            return;
        }
        // shortcut: adding a flow takes about 2 ms of the sending task, once for each address tried
        // while connecting; move it to a thread if that ever shows.
        if let Some(qwave) = lock(&QWAVE).as_mut()
            && qwave.seen.insert((socket, to))
        {
            // SAFETY: the crate calls this with the socket it is about to send on.
            let socket = unsafe { std::os::windows::io::BorrowedSocket::borrow_raw(socket) };
            qwave.add(&SockRef::from(&socket), to, EF);
        }
    }

    impl Qwave {
        fn add(&mut self, socket: &SockRef<'_>, to: SocketAddr, class: u8) -> Option<u32> {
            let address = socket2::SockAddr::from(to);
            let connected = socket.peer_addr().is_ok();
            // qWave takes no IPv4 address on an IPv6 socket, only a socket that is connected to
            // one. Sunshine gets around it the same way.
            let mapped = !connected && matches!(to, SocketAddr::V6(to) if to.ip().to_ipv4_mapped().is_some());
            if mapped && let Err(error) = socket.connect(&address) {
                self.refused = error.raw_os_error().map(|code| code as u32);
                return None;
            }
            let to = if connected || mapped { ptr::null() } else { address.as_ptr().cast() };
            let kind = if class == AF41 { QOS_TRAFFIC_AUDIO_VIDEO } else { QOS_TRAFFIC_VOICE };
            let mut flow = 0;
            // SAFETY: a live socket and handle, and `address` outlives the call.
            let added = unsafe { (self.library.add)(self.handle, socket.as_raw_socket() as usize, to, kind, QOS_NON_ADAPTIVE_FLOW, &mut flow) } != 0;
            // SAFETY: reads this thread's last error.
            let code = unsafe { GetLastError() }.0;
            if mapped {
                let nobody = SocketAddr::from(([0u16; 8], 0));
                if let Err(error) = socket.connect(&nobody.into()) {
                    tracing::warn!(%error, "a socket stays connected after qWave");
                }
            }
            if !added {
                tracing::debug!(code, "qWave refused a flow");
                self.refused = Some(code);
                return None;
            }
            // Windows' own values are 56 and 40. The exact ones need an administrator.
            let value = u32::from(class >> 2);
            // SAFETY: our flow, and a DWORD as this operation takes.
            let exact = unsafe { (self.library.set)(self.handle, flow, QOS_SET_OUTGOING_DSCP_VALUE, 4, (&raw const value).cast(), 0, ptr::null_mut()) } != 0;
            self.dscp = Some(if exact { "EF" } else { "CS7" });
            Some(flow)
        }
    }

    #[derive(Default)]
    pub struct SocketMark(Option<(u32, u32)>);

    impl SocketMark {
        pub fn apply(&mut self, socket: &SockRef<'_>, to: SocketAddr, class: u8) {
            let epoch = EPOCH.load(Ordering::Acquire);
            let old = self.0.take();
            if let Some(qwave) = lock(&QWAVE).as_mut().filter(|_| class != 0) {
                if let Some((_, flow)) = old.filter(|(at, _)| *at == epoch) {
                    // SAFETY: this socket's own flow on this handle.
                    unsafe { (qwave.library.remove)(qwave.handle, socket.as_raw_socket() as usize, flow, 0) };
                }
                self.0 = qwave.add(socket, to, class).map(|flow| (epoch, flow));
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
mod backend {
    use super::*;
    pub const NAME: &str = "none";
    pub fn open() {}
    pub fn close() {}
    pub fn report() -> (Option<&'static str>, Option<String>) {
        (None, Some("not on this system".into()))
    }
    pub fn mark_crates(_class: u8) {}
    #[derive(Default)]
    pub struct SocketMark;
    impl SocketMark {
        pub fn apply(&mut self, _socket: &SockRef<'_>, _to: SocketAddr, _class: u8) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The switch is the whole app's, so tests that use it take turns.
    static TURN: Mutex<()> = Mutex::new(());

    #[test]
    fn the_watchdog_blames_marks_only_for_what_follows_them() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let good = Some((20.0, 0.5));
        let mut links = HashMap::new();
        for ms in 0..5 {
            assert_eq!(judge(&mut links, at(ms * 200), "a", good, false), Verdict::Fine);
        }
        // A short spike passes, trouble that stays does not.
        assert_eq!(judge(&mut links, at(1_000), "a", good, true), Verdict::Fine);
        assert_eq!(judge(&mut links, at(1_200), "a", Some((20.0, 40.0)), true), Verdict::Fine);
        assert_eq!(judge(&mut links, at(1_400), "a", good, true), Verdict::Fine);
        assert_eq!(judge(&mut links, at(1_600), "a", Some((900.0, 0.0)), true), Verdict::Fine);
        assert_eq!(judge(&mut links, at(4_600), "a", Some((900.0, 0.0)), true), Verdict::Trouble);
        // Long after the marks began it is something else.
        for s in 5..40 {
            judge(&mut links, at(s * 1_000), "a", good, true);
        }
        assert_eq!(judge(&mut links, at(40_000), "a", Some((900.0, 50.0)), true), Verdict::Fine);
        assert_eq!(judge(&mut links, at(44_000), "a", Some((900.0, 50.0)), true), Verdict::Fine);
        assert_eq!(judge(&mut links, at(44_100), "a", None, true), Verdict::Fine);

        // A connection that starts while marking is measured first, and a fall to a relay counts.
        assert_eq!(judge(&mut links, at(45_000), "b", good, true), Verdict::Measure);
        assert_eq!(judge(&mut links, at(46_000), "b", good, false), Verdict::Fine);
        assert_eq!(judge(&mut links, at(50_000), "b", good, true), Verdict::Fine);
        assert_eq!(judge(&mut links, at(52_000), "b", None, true), Verdict::Trouble);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn packets_carry_the_mark_only_while_it_is_on() {
        use std::{net::UdpSocket, os::fd::AsRawFd};
        let _turn = lock(&TURN);

        /// The TOS / traffic class of the next packet.
        fn arrived(socket: &UdpSocket) -> u8 {
            let mut data = [0u8; 64];
            let mut control = [0u64; 16];
            let mut part = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
            // SAFETY: an all-zero msghdr is valid, and its buffers outlive the call.
            unsafe {
                let mut message: libc::msghdr = std::mem::zeroed();
                (message.msg_iov, message.msg_iovlen) = (&mut part, 1);
                (message.msg_control, message.msg_controllen) = (control.as_mut_ptr().cast(), size_of_val(&control) as _);
                assert!(libc::recvmsg(socket.as_raw_fd(), &mut message, 0) > 0, "{}", std::io::Error::last_os_error());
                let header = libc::CMSG_FIRSTHDR(&message);
                assert!(!header.is_null(), "no TOS came with the packet");
                *libc::CMSG_DATA(header)
            }
        }

        for address in ["127.0.0.1:0", "[::1]:0"] {
            let Ok(receiver) = UdpSocket::bind(address) else { continue }; // no IPv6 here
            receiver.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let on: libc::c_int = 1;
            let (level, name) = if address.starts_with('[') { (libc::IPPROTO_IPV6, libc::IPV6_RECVTCLASS) } else { (libc::IPPROTO_IP, libc::IP_RECVTOS) };
            // SAFETY: a live socket and an int option.
            assert_eq!(unsafe { libc::setsockopt(receiver.as_raw_fd(), level, name, (&raw const on).cast(), 4) }, 0);
            let to = receiver.local_addr().unwrap();
            let socket = UdpSocket::bind(address).unwrap();
            let (iroh, quinn) = (UdpSocket::bind(address).unwrap(), UdpSocket::bind(address).unwrap());
            let iroh_state = noq_udp::UdpSocketState::new((&iroh).into()).unwrap();
            let quinn_state = quinn_udp::UdpSocketState::new((&quinn).into()).unwrap();
            let mut mark = Mark::default();
            for enabled in [false, true, false, true, false] {
                set_qos(enabled, false);
                for (video, class) in [(false, EF), (true, AF41), (false, EF)] {
                    mark.set((&socket).into(), to, video);
                    socket.send_to(b"x", to).unwrap();
                    assert_eq!(arrived(&receiver), if enabled { class } else { 0 }, "{address} on={enabled} video={video}");
                }
                let class = if enabled { EF } else { 0 };
                iroh_state.try_send((&iroh).into(), &noq_udp::Transmit { destination: to, ecn: Some(noq_udp::EcnCodepoint::Ect0), contents: b"x", segment_size: None, src_ip: None }).unwrap();
                assert_eq!(arrived(&receiver), class | 0b10, "iroh, {address} on={enabled}");
                quinn_state.try_send((&quinn).into(), &quinn_udp::Transmit { destination: to, ecn: None, contents: b"x", segment_size: None, src_ip: None }).unwrap();
                assert_eq!(arrived(&receiver), class, "quinn, {address} on={enabled}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn probe() {
        use std::net::UdpSocket;
        let Ok(to) = std::env::var("QOS_PROBE") else { return };
        let _turn = lock(&TURN);
        let v4: SocketAddr = to.parse().unwrap();
        let mapped: SocketAddr = format!("[::ffff:{}]:{}", v4.ip(), v4.port()).parse().unwrap();
        let plain = UdpSocket::bind("0.0.0.0:0").unwrap();
        let (dual, dual_video) = (crate::wan_transport::bind_dual_stack(0).unwrap(), crate::wan_transport::bind_dual_stack(0).unwrap());
        let (iroh, quinn) = (UdpSocket::bind("0.0.0.0:0").unwrap(), crate::wan_transport::bind_dual_stack(0).unwrap());
        let iroh_state = noq_udp::UdpSocketState::new((&iroh).into()).unwrap();
        let quinn_state = quinn_udp::UdpSocketState::new((&quinn).into()).unwrap();
        let mut marks = [Mark::default(), Mark::default(), Mark::default()];
        for (round, enabled) in [false, true, false, true, false].into_iter().enumerate() {
            set_qos(enabled, false);
            let on = if enabled { "on" } else { "off" };
            for _ in 0..3 {
                for (index, (socket, to, video, name)) in [(&plain, v4, false, "v4-voice"), (&dual, mapped, false, "dual-voice"), (&dual_video, mapped, true, "dual-video")].into_iter().enumerate() {
                    let began = Instant::now();
                    marks[index].set(socket.into(), to, video);
                    println!("{name} set took {:?}", began.elapsed());
                    socket.send_to(format!("{round}-{on}-{name}").as_bytes(), to).unwrap();
                }
                iroh_state.try_send((&iroh).into(), &noq_udp::Transmit { destination: v4, ecn: None, contents: format!("{round}-{on}-iroh").as_bytes(), segment_size: None, src_ip: None }).unwrap();
                quinn_state.try_send((&quinn).into(), &quinn_udp::Transmit { destination: mapped, ecn: None, contents: format!("{round}-{on}-quinn").as_bytes(), segment_size: None, src_ip: None }).unwrap();
                std::thread::sleep(Duration::from_millis(50));
            }
            println!("{on}: {}", serde_json::to_string(&qos_status()).unwrap());
        }
    }

    /// Adding a flow connects an IPv6 socket to its IPv4 peer for a moment, which must leave no trace.
    #[cfg(windows)]
    #[test]
    fn a_socket_still_hears_everyone_after_qwave() {
        use std::net::UdpSocket;
        let _turn = lock(&TURN);
        let socket = crate::wan_transport::bind_dual_stack(0).unwrap();
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let port = socket.local_addr().unwrap().port();
        let (peer, other) = (UdpSocket::bind("127.0.0.1:0").unwrap(), UdpSocket::bind("127.0.0.1:0").unwrap());
        let to: SocketAddr = format!("[::ffff:127.0.0.1]:{}", peer.local_addr().unwrap().port()).parse().unwrap();
        for enabled in [true, false, true, false] {
            set_qos(enabled, false);
            Mark::default().set((&socket).into(), to, true);
            println!("on={enabled}: {}", serde_json::to_string(&qos_status()).unwrap());
            assert!(socket.peer_addr().is_err(), "the socket stayed connected");
            assert_eq!(socket.local_addr().unwrap().port(), port);
            socket.send_to(b"out", to).unwrap();
            other.send_to(b"in", ("127.0.0.1", port)).unwrap();
            assert_eq!(socket.recv_from(&mut [0; 8]).unwrap().0, 2);
        }
    }
}
