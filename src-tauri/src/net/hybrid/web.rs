//! Guests without the app: a page in their browser, joined over WebRTC.
//!
//! The page and the first handshake come through the Cloudflare tunnel (see `internet.rs`); picture,
//! sound and input then go straight between the two computers, encrypted by WebRTC. The page sends
//! the app's own packets, so a browser guest takes a seat, asks the owner, keeps to its permissions
//! and is removed by the same code as every other guest.
use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::watch,
};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

use super::{RtcLink, Room, setup, supported_codecs};
use crate::protocol::{ControlMessage, VideoCodec};

const FILES: [(&str, &str, &str); 3] = [
    ("/", "text/html; charset=utf-8", include_str!("web/index.html")),
    ("/viewer.js", "text/javascript; charset=utf-8", include_str!("web/viewer.js")),
    ("/wire.js", "text/javascript; charset=utf-8", include_str!("web/wire.js")),
];
const HEAD_LIMIT: usize = 16 * 1024;
const OFFER_LIMIT: usize = 64 * 1024;
/// Browsers without `connect-src` for their own WebSocket address (Safari before 15.4) need `wss:`.
const RULES: &str = "X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\n\
    Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; connect-src 'self' wss:; \
    base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n";

type Socket = WebSocketStream<TcpStream>;

#[derive(Deserialize)]
struct Ask {
    key: String,
    viewer: String,
    sdp: String,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Wait(String),
    Answer(String),
    No(String),
}

async fn reply(socket: &mut Socket, reply: &Reply) -> Result<()> {
    Ok(socket.send(Message::text(serde_json::to_string(reply)?)).await?)
}

/// Answers a request for the page, or hands back the WebSocket a guest joins with.
async fn serve(mut stream: TcpStream) -> Result<Option<Socket>> {
    let mut head = vec![0; HEAD_LIMIT];
    // Looked at without taking it, since the WebSocket handshake reads it again.
    let size = loop {
        let seen = stream.peek(&mut head).await?;
        ensure!(seen > 0, "closed");
        if let Some(end) = head[..seen].windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            break end + 4;
        }
        ensure!(seen < HEAD_LIMIT, "The request is too long");
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    let text = String::from_utf8_lossy(&head[..size]).into_owned();
    let path = text.strip_prefix("GET ").and_then(|rest| rest.split([' ', '?']).next()).unwrap_or("");
    let header = |name: &str| {
        text.lines().skip(1).filter_map(|line| line.split_once(':')).find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim())
    };
    if path == "/join" && header("Upgrade").is_some_and(|value| value.eq_ignore_ascii_case("websocket")) {
        // Another website open on this computer must not be able to knock here.
        let origin = header("Origin").and_then(|origin| origin.split_once("://")).map(|(_, host)| host);
        ensure!(origin.is_some() && origin == header("Host"), "The request comes from another website");
        let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(OFFER_LIMIT))
            .max_frame_size(Some(OFFER_LIMIT));
        return Ok(Some(tokio_tungstenite::accept_async_with_config(stream, Some(config)).await?));
    }
    stream.read_exact(&mut head[..size]).await?;
    let (status, kind, body) = match FILES.iter().find(|(name, ..)| *name == path) {
        Some((_, kind, body)) => ("200 OK", *kind, *body),
        None => ("404 Not Found", "text/plain", "Not found"),
    };
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n{RULES}\r\n{body}",
        body.len()
    );
    stream.write_all(answer.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(None)
}

impl Room {
    /// Everything one browser connection does, from the page to the end of its stream.
    pub(super) async fn browser(self, stream: TcpStream, stop: watch::Receiver<bool>) {
        let Ok(Ok(Some(mut socket))) = tokio::time::timeout(Duration::from_secs(10), serve(stream)).await else { return };
        if let Err(error) = self.browser_guest(&mut socket, stop).await {
            tracing::info!(%error, "Browser viewer left");
            let _ = reply(&mut socket, &Reply::No(format!("{error:#}"))).await;
            let _ = socket.close(None).await;
        }
    }

    async fn browser_guest(&self, socket: &mut Socket, mut stop: watch::Receiver<bool>) -> Result<()> {
        let ask = tokio::time::timeout(Duration::from_secs(10), socket.next()).await.ok().flatten().context("The browser sent nothing")??;
        let ask: Ask = serde_json::from_str(ask.to_text()?).context("The browser's request is damaged")?;
        ensure!(ask.viewer.len() <= 64, "The browser's request is damaged");
        let limits = self.state.use_pass(&ask.key, &ask.viewer)?;
        let invited = limits.is_some() || ask.key == *self.token;
        if !invited || self.state.asks_everyone() {
            let pin = format!("{:06}", rand::rng().random_range(0..1_000_000));
            reply(socket, &Reply::Wait(pin.clone())).await?;
            // The page says nothing while it waits, so anything that comes is its goodbye.
            self.state.ask_to_join(&self.events, Some(pin), socket.next()).await?;
        }
        let codecs = supported_codecs(vec![VideoCodec::H264], false);
        let seat = self.seat(iroh::SecretKey::generate().public(), codecs, limits)?;
        let goodbye = seat.control.clone();
        let udp = setup::bind_media(&self.config)?;
        let (mut link, answer) = RtcLink::answer_browser(udp, &self.config, &ask.sdp).await?;
        reply(socket, &Reply::Answer(answer)).await?;
        link.opened(Duration::from_secs(20)).await.context("No direct way to this browser")?;
        let _ = socket.close(None).await;
        let stream = self.stream(link, seat.slot, seat.control_rx, seat.social_rx, seat.rumble_rx);
        tokio::pin!(stream);
        tokio::select! {
            result = &mut stream => return result,
            _ = stop.changed() => {}
        }
        let _ = goodbye.try_send(ControlMessage::Disconnect { reason: "The host stopped sharing.".into() });
        let _ = tokio::time::timeout(Duration::from_millis(400), stream).await;
        bail!("Hosting ended")
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use str0m::{
        Candidate, Event, Input, Output, Rtc,
        change::{SdpAnswer, SdpPendingOffer},
        channel::{ChannelConfig, ChannelId as DataChannel, Reliability},
        media::{Direction, MediaKind},
        net::{Protocol, Receive},
    };
    use tokio::net::{TcpListener, UdpSocket};

    /// A room with its page on a port of this PC, without the tunnel.
    async fn room(token: &str) -> (Room, std::net::SocketAddr, mpsc::UnboundedReceiver<NetworkEvent>, watch::Sender<Option<OutboundVideoFrame>>, watch::Sender<bool>) {
        let config = NetworkConfig { enable_stun: false, bind_addr: "127.0.0.1:0".parse().unwrap(), ..NetworkConfig::default() };
        let (events, seen) = mpsc::unbounded_channel();
        let (frames, frames_rx) = watch::channel(None);
        let (stop, stopped) = watch::channel(false);
        let room = Room { token: token.into(), state: HostControl::new(&config), config, frames: frames_rx, audio: broadcast::channel(8).0, events, region: None };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let serving = room.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serving.clone().browser(stream, stopped.clone()));
            }
        });
        (room, address, seen, frames, stop)
    }

    /// Stands in for a web browser: the same offer, without the encoder and the page.
    struct Browser {
        rtc: Rtc,
        udp: UdpSocket,
        pending: Option<SdpPendingOffer>,
        offer: String,
        control: DataChannel,
        events: Vec<Event>,
    }

    impl Browser {
        async fn new() -> Self {
            let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let mut rtc = Rtc::builder().clear_codecs().enable_h264(true).enable_opus(true, false).build(Instant::now());
            rtc.add_local_candidate(Candidate::host(udp.local_addr().unwrap(), "udp").unwrap());
            let mut change = rtc.sdp_api();
            change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
            change.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
            let control = change.add_channel("vmax-control".into());
            change.add_channel_with_config(ChannelConfig {
                label: "vmax-motion".into(),
                ordered: false,
                reliability: Reliability::MaxRetransmits { retransmits: 0 },
                ..Default::default()
            });
            let (offer, pending) = change.apply().unwrap();
            // Browsers name their local address instead of giving it.
            let offer = offer.to_sdp_string() + "a=candidate:1 1 udp 2113937151 0a1b2c3d-4e5f.local 50000 typ host\r\n";
            Self { rtc, udp, pending: Some(pending), offer, control, events: Vec::new() }
        }

        async fn ask(&self, address: std::net::SocketAddr, key: &str, viewer: &str) -> tokio_tungstenite::WebSocketStream<TcpStream> {
            use tokio_tungstenite::tungstenite::client::IntoClientRequest;
            let mut request = format!("ws://{address}/join").into_client_request().unwrap();
            request.headers_mut().insert("Origin", format!("http://{address}").parse().unwrap());
            let (mut socket, _) = tokio_tungstenite::client_async(request, TcpStream::connect(address).await.unwrap()).await.unwrap();
            let ask = serde_json::json!({ "key": key, "viewer": viewer, "sdp": self.offer });
            socket.send(Message::text(ask.to_string())).await.unwrap();
            socket
        }

        /// Runs the connection until `done`, at most 10 s.
        async fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
            let end = Instant::now() + Duration::from_secs(10);
            while !done(self) {
                assert!(Instant::now() < end, "no {what}");
                let deadline = loop {
                    match self.rtc.poll_output().unwrap() {
                        Output::Timeout(at) => break at,
                        Output::Event(event) => self.events.push(event),
                        Output::Transmit(packet) => { let _ = self.udp.send_to(&packet.contents, packet.destination).await; }
                    }
                };
                let mut bytes = [0; 2048];
                let soon = deadline.min(Instant::now() + Duration::from_millis(20));
                match tokio::time::timeout_at(soon.into(), self.udp.recv_from(&mut bytes)).await {
                    Ok(Ok((size, source))) => {
                        let destination = self.udp.local_addr().unwrap();
                        if let Ok(receive) = Receive::new(Protocol::Udp, source, destination, &bytes[..size]) {
                            self.rtc.handle_input(Input::Receive(Instant::now(), receive)).unwrap();
                        }
                    }
                    _ => self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
                }
            }
        }
    }

    /// 5 ms of a tone nobody notices.
    fn quiet_tone(n: u32) -> AudioPacket {
        let payload = (0..240).flat_map(|i| {
            let sample = (300.0 * (std::f32::consts::TAU * 400.0 * (n % 200 * 240 + i) as f32 / 48_000.0).sin()) as i16;
            [sample, sample].map(i16::to_le_bytes).concat()
        }).collect::<Vec<u8>>();
        let taken = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as u64;
        AudioPacket {
            header: crate::protocol::AudioPacketHeader { codec: crate::protocol::AudioCodec::PcmI16 as u8, flags: 0, channels: 2, seq: n, timestamp_us: taken },
            payload: payload.into(),
        }
    }

    async fn answer(socket: &mut tokio_tungstenite::WebSocketStream<TcpStream>) -> serde_json::Value {
        let message = tokio::time::timeout(Duration::from_secs(10), socket.next()).await.unwrap().unwrap().unwrap();
        serde_json::from_str(message.to_text().unwrap()).unwrap()
    }

    #[tokio::test]
    async fn the_page_is_served_and_other_websites_can_not_join() {
        let (_room, address, ..) = room("token").await;
        let page = reqwest::get(format!("http://{address}/")).await.unwrap();
        assert!(page.headers()["content-security-policy"].to_str().unwrap().contains("default-src 'none'"));
        assert!(page.text().await.unwrap().contains("viewer.js"));
        for file in ["viewer.js", "wire.js"] {
            assert_eq!(reqwest::get(format!("http://{address}/{file}")).await.unwrap().status(), 200);
        }
        assert_eq!(reqwest::get(format!("http://{address}/../secret")).await.unwrap().status(), 404);
        for origin in [Some("https://evil.example"), None] {
            use tokio_tungstenite::tungstenite::client::IntoClientRequest;
            let mut request = format!("ws://{address}/join").into_client_request().unwrap();
            if let Some(origin) = origin {
                request.headers_mut().insert("Origin", origin.parse().unwrap());
            }
            assert!(tokio_tungstenite::client_async(request, TcpStream::connect(address).await.unwrap()).await.is_err());
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_browser_guest_follows_the_rules_of_every_guest() {
        let (room, address, mut seen, frames, _stop) = room("token").await;
        let limits = Limits { keyboard: true, mouse: false, controller: true };
        let key = room.state.one_time_key(limits, Duration::from_secs(60));
        let mut browser = Browser::new().await;
        let mut socket = browser.ask(address, &key, "ann").await;
        let sdp = answer(&mut socket).await["answer"].as_str().expect("the pass lets this browser in at once").to_owned();
        let pending = browser.pending.take().unwrap();
        browser.rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&sdp).unwrap()).unwrap();
        browser.until("open data channel", |browser| browser.rtc.channel(browser.control).is_some()).await;

        // It sits in a slot with the pass's limits.
        let joined = loop {
            if let NetworkEvent::PlayerPresence(presence) = seen.recv().await.unwrap() { break presence }
        };
        assert!(joined.joined && joined.limits == Some(limits));
        assert_eq!(room.guests().len(), 1);

        // A key press arrives as this guest's own.
        let press = InputPacket { seq: 1, client_ts_us: 0, event: InputEvent::Key { scan_code: 0x1e, pressed: true, modifiers: 0 } };
        browser.rtc.channel(browser.control).unwrap().write(true, &press.encode()).unwrap();
        let mut pressed = false;
        // H.264 goes out as it was encoded, and H.265 does not go out at all.
        let mut id = 0;
        browser.until("picture and key press", |browser| {
            while let Ok(event) = seen.try_recv() {
                pressed |= matches!(event, NetworkEvent::PlayerInput { slot: 0, packet } if packet == press);
            }
            id += 1;
            let codec = if id < 5 { VideoCodec::Hevc } else { VideoCodec::H264 };
            let _ = frames.send(Some(OutboundVideoFrame {
                meta: Default::default(), codec, frame_id: id, timestamp_us: u64::from(id) * 16_667, captured_at: Instant::now(), fps: 60, is_keyframe: true,
                payload: Bytes::from_static(&[0, 0, 0, 1, 0x67, 0x64, 0, 0x1f, 0xac, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65, 0x88, 0x84, 0]),
            }));
            pressed && browser.events.iter().any(|event| matches!(event, Event::MediaData(media) if media.data.contains(&0x65)))
        }).await;

        // Once the page said what it plays, sound goes out on the sound track, and only compressed.
        let ready = ControlMessage::ClientCapabilities { preferred_codecs: vec![VideoCodec::H264], display: None, display_switch: false, name: None, sound: sound::OPUS };
        browser.rtc.channel(browser.control).unwrap().write(true, &ready.encode_datagram().unwrap()).unwrap();
        let mut compressor = sound::Compressor::default();
        let mut n = 0;
        browser.until("sound", |browser| {
            n += 1;
            let plain = quiet_tone(n);
            if let Some(small) = compressor.add(&plain, 128) {
                let _ = room.audio.send(small);
            }
            let _ = room.audio.send(plain);
            browser.events.iter().filter(|event| matches!(event, Event::MediaData(media) if media.params.spec().codec == str0m::format::Codec::Opus)).count() > 5
        }).await;

        // The link was for one person.
        let mut second = Browser::new().await.ask(address, &key, "bob").await;
        assert!(answer(&mut second).await["no"].as_str().unwrap().contains("already used"));

        // Removed, it hears why, and then even the full link asks the owner, who sees the same number.
        assert!(room.state.remove(0));
        browser.until("goodbye", |browser| browser.events.iter().any(|event| matches!(event, Event::ChannelData(data) if String::from_utf8_lossy(&data.data).contains(REMOVED)))).await;
        let mut third = Browser::new().await.ask(address, "token", "carl").await;
        let shown = answer(&mut third).await["wait"].as_str().unwrap().to_owned();
        let pin = loop {
            if let NetworkEvent::JoinRequest { pin } = seen.recv().await.unwrap() { break pin }
        };
        assert_eq!(pin.as_deref(), Some(shown.as_str()));
        assert!(room.state.answer_join(false));
        assert!(answer(&mut third).await["no"].as_str().unwrap().contains("did not allow"));
    }

    /// The page and a guest's handshake through a real public address, with an empty room behind it.
    #[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "opens a Cloudflare address for a minute"]
    async fn the_public_address_leads_to_the_page_and_closes_with_hosting() {
        crate::signaling::ensure_rustls_provider();
        let (room, ..) = room("token").await;
        let mut guests = room.state.0.browsers_rx.lock().unwrap().take().unwrap();
        let (_stop, stopped) = watch::channel(false);
        let serving = room.clone();
        let hosting = tokio::spawn(async move {
            while let Some(stream) = guests.recv().await {
                tokio::spawn(serving.clone().browser(stream, stopped.clone()));
            }
        });
        let shared = crate::internet::SharedDoor::default();
        let directory = std::env::temp_dir().join("desklasso-door-test");
        let address = crate::internet::BrowserDoor::open(&shared, &directory, room.state.browser_door()).await.unwrap();
        println!("{address}");
        let (mut socket, _) = tokio_tungstenite::connect_async({
            use tokio_tungstenite::tungstenite::client::IntoClientRequest;
            let mut request = format!("{}/join", address.replacen("https:", "wss:", 1)).into_client_request().unwrap();
            request.headers_mut().insert("Origin", address.parse().unwrap());
            request
        }).await.unwrap();
        let offer = Browser::new().await.offer;
        socket.send(Message::text(serde_json::json!({ "key": "token", "viewer": "ann", "sdp": offer }).to_string())).await.unwrap();
        let reply = socket.next().await.unwrap().unwrap();
        assert!(reply.to_text().unwrap().starts_with("{\"answer\""), "{reply}");
        hosting.abort();
        let _ = hosting.await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while shared.lock().unwrap().is_some() { tokio::time::sleep(Duration::from_millis(50)).await }
        }).await.expect("the address closes when hosting ends");
    }

    /// Shows this PC's screen to a real browser on this PC, to try the page by hand:
    /// `cargo test --lib real_browser -- --ignored --nocapture`, then open the printed address.
    #[cfg(target_os = "windows")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs a browser; runs for VMAX_BROWSER_SECONDS"]
    async fn a_real_browser_can_watch() {
        use crate::{capture::win::DxgiCapturer, encoder::{EncoderModePreference, win::create_encoder}, bitrate::FramePacing};
        let seconds: u64 = std::env::var("VMAX_BROWSER_SECONDS").ok().and_then(|text| text.parse().ok()).unwrap_or(60);
        let (room, address, mut seen, frames, _stop) = room("token").await;
        println!("open http://{address}/#token");
        if let Ok(file) = std::env::var("VMAX_BROWSER_FILE") {
            std::fs::write(file, format!("http://{address}/#token")).unwrap();
        }
        let wanted = Arc::new(AtomicBool::new(true));
        let (force, end) = (wanted.clone(), Instant::now() + Duration::from_secs(seconds));
        let encoding = std::thread::spawn(move || {
            let mut capturer = DxgiCapturer::new(1920, 1080, None).unwrap();
            let mut encoder = create_encoder(&capturer, EncoderModePreference::Hardware, "", &[VideoCodec::H264], 60, 8_000_000, FramePacing::Motion, Default::default()).unwrap();
            println!("{}", encoder.pipeline_label());
            let (started, mut id) = (Instant::now(), 0);
            while Instant::now() < end {
                if force.swap(false, Ordering::AcqRel) {
                    encoder.force_keyframe();
                }
                let _ = capturer.capture_frame(16, true);
                let stamp = started.elapsed().as_micros() as u64;
                if let Ok(Some(unit)) = encoder.encode(&mut capturer, stamp) {
                    id += 1;
                    let _ = frames.send(Some(OutboundVideoFrame {
                        meta: Default::default(), codec: VideoCodec::H264, frame_id: id, timestamp_us: stamp, captured_at: Instant::now(), fps: 60,
                        is_keyframe: unit.is_keyframe, payload: unit.payload.into(),
                    }));
                }
            }
        });
        let speaker = room.audio.clone();
        let sounding = tokio::spawn(async move {
            let (mut compressor, mut tick) = (sound::Compressor::default(), tokio::time::interval(Duration::from_millis(5)));
            for n in 0.. {
                tick.tick().await;
                if let Some(small) = compressor.add(&quiet_tone(n), 128) { let _ = speaker.send(small); }
            }
        });
        let mut inputs = 0;
        while let Ok(event) = tokio::time::timeout_at(end.into(), seen.recv()).await {
            match event {
                Some(NetworkEvent::KeyframeRequested { .. }) => wanted.store(true, Ordering::Release),
                Some(NetworkEvent::PlayerInput { slot, packet }) => {
                    inputs += 1;
                    if inputs < 200 { println!("slot {slot}: {:?}", packet.event); }
                }
                Some(NetworkEvent::PlayerPresence(presence)) => println!("{presence:?} {:?}", room.guests()),
                // As the app does for guests that watch first, and with a yes to the question.
                Some(NetworkEvent::Social(bytes)) => {
                    use crate::social::{Body, EVERYONE, SocialMessage, decode, message};
                    let Some((from, _, Body::Message(said))) = decode(&bytes) else { continue };
                    println!("{from}: {said:?}");
                    let answer = match said {
                        SocialMessage::Roster { .. } => message(0, &SocialMessage::Control { keyboard: false, mouse: false, controller: false }),
                        SocialMessage::AskControl => message(from, &SocialMessage::Control { keyboard: false, mouse: true, controller: true }),
                        SocialMessage::Chat { text, .. } => message(EVERYONE, &SocialMessage::Chat { text: format!("You said {text}"), id: 1, reply: None }),
                        _ => continue,
                    };
                    room.state.send_social(&answer);
                }
                Some(NetworkEvent::JoinRequest { pin }) => { println!("asked with {pin:?}"); room.state.answer_join(true); }
                None => break,
                _ => {}
            }
        }
        sounding.abort();
        encoding.join().unwrap();
    }
}
