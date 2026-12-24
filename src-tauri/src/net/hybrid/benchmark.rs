//! `--benchmark` and the self-test button: ten seconds of the real thing inside one computer.
//! The screen is captured, encoded, sent over the encrypted direct link between two local
//! sockets, and decoded, each by the code a session uses.

use super::{Incoming, StreamTransport, raw::RawLink};
use crate::{network::OutboundVideoFrame, protocol::{ReassembledFrame, VideoCodec}};
use bytes::Bytes;
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

#[cfg(target_os = "linux")]
use crate::commands::{BenchmarkPlayer as Player, benchmark_film as film};
#[cfg(target_os = "windows")]
use crate::native_client::BenchmarkPlayer as Player;

const SECONDS: u64 = 10;
/// Opening the encoder and the decoder is not what a session feels like, so it is not counted.
const WARM_UP: Duration = Duration::from_millis(1_000);
pub(crate) const FPS: u16 = 60;
pub(crate) const RATE: u32 = 20_000_000;
pub(crate) const SIZE: (u32, u32) = (1920, 1080);

/// One picture at the sending side. `encoded` stays empty when the encoder skipped it.
pub(crate) struct Shot {
    pub id: u32,
    pub start: Instant,
    pub captured: Instant,
    pub encoded: Option<Instant>,
}

pub(crate) struct Encoded {
    pub id: u32,
    pub codec: VideoCodec,
    pub size: (u16, u16),
    pub keyframe: bool,
    pub payload: Bytes,
}

/// What the sending side did: its encoder, where the pictures came from, and each picture.
pub(crate) struct Film {
    pub encoder: String,
    pub source: &'static str,
    pub shots: Vec<Shot>,
}

/// Films the screen until `end`, handing each encoded picture to `send`.
#[cfg(target_os = "windows")]
fn film(codecs: &[VideoCodec], force: &AtomicBool, end: Instant, send: &dyn Fn(Encoded)) -> Result<Film, String> {
    use crate::{
        bitrate::FramePacing,
        capture::{WindowsTimerPeriod, win::DxgiCapturer},
        encoder::{EncoderModePreference, win::create_encoder},
    };
    let _media = crate::native_client::MediaFoundation::start().map_err(|error| error.to_string())?;
    let _timer = WindowsTimerPeriod::new();
    let mut capturer = DxgiCapturer::new(SIZE.0, SIZE.1, None)?;
    let mut encoder = create_encoder(&capturer, EncoderModePreference::Hardware, "", codecs, FPS, RATE, FramePacing::Motion, Default::default())?;
    let size = (capturer.encode_width as u16, capturer.encode_height as u16);
    let (mut shots, mut next) = (Vec::new(), Instant::now());
    for id in 1.. {
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        let start = Instant::now();
        if start >= end {
            break;
        }
        next = (next + Duration::from_secs(1) / u32::from(FPS)).max(start);
        if force.swap(false, Ordering::AcqRel) {
            encoder.force_keyframe();
        }
        // A still screen gives the last picture again, as a session does for a new keyframe.
        capturer.capture_frame(0, true)?;
        let captured = Instant::now();
        let unit = encoder.encode(&mut capturer, u64::from(id) * 1_000)?;
        shots.push(Shot { id, start, captured, encoded: unit.is_some().then(Instant::now) });
        if let Some(unit) = unit {
            send(Encoded { id, codec: encoder.codec(), size, keyframe: unit.is_keyframe, payload: unit.payload.into() });
        }
    }
    Ok(Film { encoder: encoder.pipeline_label().to_string(), source: "this screen", shots })
}

/// Decodes until the link closes. Gives each picture's arrival and the moment it was decoded.
fn show(frames: &std::sync::mpsc::Receiver<(Instant, ReassembledFrame)>, force: &AtomicBool) -> Result<HashMap<u32, (Instant, Instant)>, String> {
    let mut player: Option<Player> = None;
    let (mut arrived, mut shown, mut previous) = (HashMap::new(), HashMap::new(), None);
    while let Ok((at, frame)) = frames.recv() {
        // Without the picture before it, only a keyframe can be decoded.
        if previous.is_none_or(|id: u32| id + 1 != frame.frame_id) && !frame.is_keyframe {
            previous = None;
            force.store(true, Ordering::Release);
            continue;
        }
        previous = Some(frame.frame_id);
        arrived.insert(frame.frame_id, at);
        let player = match &mut player {
            Some(player) => player,
            none => none.insert(Player::new(VideoCodec::from_u8(frame.codec).ok_or("Unknown video codec")?, (frame.meta.width.into(), frame.meta.height.into()))?),
        };
        for id in player.decode(&frame)? {
            if let Some(&at) = arrived.get(&id) {
                shown.insert(id, (at, Instant::now()));
            }
        }
    }
    Ok(shown)
}

/// Runs the whole test, about 12 seconds, and gives the text to print.
pub(crate) async fn run() -> Result<String, String> {
    let (host, viewer) = RawLink::local_pair().await.map_err(|error| format!("{error:#}"))?;
    let force = AtomicBool::new(true);
    // The order a session uses, without what this computer can't play back.
    let codecs = tokio::task::spawn_blocking(|| {
        [VideoCodec::Av1, VideoCodec::Hevc, VideoCodec::H264].into_iter().filter(|codec| Player::new(*codec, SIZE).is_ok()).collect::<Vec<_>>()
    })
    .await
    .map_err(|error| error.to_string())?;
    if codecs.is_empty() {
        return Err("No video decoder here can play the stream.".into());
    }
    let begun = Instant::now();
    let end = begun + WARM_UP + Duration::from_secs(SECONDS);
    let (to_link, from_encoder) = mpsc::unbounded_channel();
    let (to_player, from_link) = std::sync::mpsc::channel();
    let force = std::sync::Arc::new(force);
    let (film_force, show_force) = (force.clone(), force.clone());
    let filming = tokio::task::spawn_blocking(move || film(&codecs, &film_force, end, &|frame| { let _ = to_link.send(frame); }));
    let showing = tokio::task::spawn_blocking(move || show(&from_link, &show_force));
    let (bytes, lost) = carry(host, viewer, from_encoder, to_player, &force).await.map_err(|error| format!("{error:#}"))?;
    let film = filming.await.map_err(|error| error.to_string())??;
    let shown = showing.await.map_err(|error| error.to_string())??;
    Ok(summary(&film, &shown, begun + WARM_UP, bytes, lost))
}

/// Sends the pictures from one end of the link to the other. Gives the bytes sent and packets lost.
async fn carry(
    mut host: RawLink,
    mut viewer: RawLink,
    mut frames: mpsc::UnboundedReceiver<Encoded>,
    player: std::sync::mpsc::Sender<(Instant, ReassembledFrame)>,
    force: &AtomicBool,
) -> anyhow::Result<(usize, u64)> {
    let sending = async {
        let mut bytes = 0;
        loop {
            tokio::select! {
                frame = frames.recv() => {
                    let Some(Encoded { id, codec, size, keyframe, payload }) = frame else { break };
                    bytes += payload.len();
                    let sent = host.video(OutboundVideoFrame {
                        meta: crate::telemetry::FrameTelemetry::full_range_hardware(codec as u8, size.0, size.1),
                        codec, frame_id: id, timestamp_us: u64::from(id) * 1_000, captured_at: Instant::now(), fps: FPS,
                        is_keyframe: keyframe, payload,
                    }, RATE).await?;
                    if !sent {
                        force.store(true, Ordering::Release);
                    }
                }
                event = host.next() => if matches!(event?, Incoming::Keyframe) {
                    force.store(true, Ordering::Release);
                }
            }
        }
        // The last pictures are still on their way.
        let _ = tokio::time::timeout(Duration::from_millis(300), async { while host.next().await.is_ok() {} }).await;
        anyhow::Ok(bytes)
    };
    let receiving = async {
        loop {
            match viewer.next().await? {
                Incoming::Video(frame) => { let _ = player.send((Instant::now(), *frame)); }
                Incoming::Keyframe => force.store(true, Ordering::Release),
                _ => {}
            }
        }
        #[allow(unreachable_code)]
        anyhow::Ok(())
    };
    let bytes = tokio::select! {
        bytes = sending => bytes?,
        ended = receiving => { ended?; 0 }
    };
    Ok((bytes, viewer.take_receive_drops().1))
}

/// The values below which half, 95 % and 99 % of `times` lie, in ms.
fn percentiles(mut times: Vec<Duration>) -> [f64; 3] {
    times.sort_unstable();
    [0.50, 0.95, 0.99].map(|part| {
        let rank = (part * times.len() as f64).ceil() as usize;
        times.get(rank.max(1) - 1).map_or(0.0, |time| time.as_secs_f64() * 1_000.0)
    })
}

fn summary(film: &Film, shown: &HashMap<u32, (Instant, Instant)>, from: Instant, bytes: usize, lost: u64) -> String {
    let counted: Vec<&Shot> = film.shots.iter().filter(|shot| shot.start >= from).collect();
    let whole: Vec<_> = counted.iter().filter_map(|shot| Some((*shot, shot.encoded?, shown.get(&shot.id)?))).collect();
    let filmed = film.shots.last().zip(film.shots.first()).map_or(0.0, |(last, first)| (last.start - first.start).as_secs_f64()).max(0.001);
    let row = |name: &str, time: &dyn Fn(&Shot, Instant, &(Instant, Instant)) -> Duration| {
        let [p50, p95, p99] = percentiles(whole.iter().map(|(shot, encoded, seen)| time(shot, *encoded, seen)).collect());
        format!("{name:<10}{p50:>8.2}{p95:>8.2}{p99:>8.2}\n")
    };
    let mut text = format!(
        "Desklasso {} benchmark, {SECONDS} s\n\nencoder   {}\npicture   {}, {FPS} FPS asked, {:.1} shown, {:.1} Mbps\ndropped   {} of {} frames, {lost} packets lost\n\n{:<10}{:>8}{:>8}{:>8}  ms\n",
        env!("CARGO_PKG_VERSION"),
        film.encoder,
        film.source,
        whole.len() as f64 / SECONDS as f64,
        bytes as f64 * 8.0 / filmed / 1_000_000.0,
        counted.len() - whole.len(),
        counted.len(),
        "", "p50", "p95", "p99",
    );
    text += &row("capture", &|shot, _, _| shot.captured - shot.start);
    text += &row("encode", &|shot, encoded, _| encoded - shot.captured);
    text += &row("transport", &|_, encoded, seen| seen.0.saturating_duration_since(encoded));
    text += &row("decode", &|_, _, seen| seen.1 - seen.0);
    text += &row("total", &|shot, _, seen| seen.1 - shot.start);
    text + "\nBoth ends ran on this computer: a real session adds half the ping, and the wait for each screen's refresh."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_counts_what_was_lost_and_leaves_the_warm_up_out() {
        let zero = Instant::now();
        let ms = |ms: u64| zero + Duration::from_millis(ms);
        // Frame 1 is warm-up. Of the 100 after it, one was never encoded and one never arrived.
        let shots = (1..=101u32)
            .map(|id| {
                let at = u64::from(id) * 100;
                Shot { id, start: ms(at), captured: ms(at + 1), encoded: (id != 50).then(|| ms(at + 4)) }
            })
            .collect();
        let shown = (1..=101u32).filter(|id| ![50, 60].contains(id)).map(|id| {
            let at = u64::from(id) * 100;
            (id, (ms(at + 5), ms(at + if id == 101 { 40 } else { 7 })))
        }).collect();
        let film = Film { encoder: "test".into(), source: "a test", shots };
        let text = summary(&film, &shown, ms(150), 2_500_000, 3);
        assert!(text.contains("dropped   2 of 100 frames, 3 packets lost"), "{text}");
        assert!(text.contains("2.0 Mbps"), "{text}");
        assert!(text.contains("encode        3.00    3.00    3.00"), "{text}");
        assert!(text.contains("total         7.00    7.00   40.00"), "{text}");
    }

    #[test]
    fn percentiles_of_nothing_are_zero() {
        assert_eq!(percentiles(vec![]), [0.0; 3]);
        let times = (1..=100).map(Duration::from_millis).collect();
        assert_eq!(percentiles(times), [50.0, 95.0, 99.0]);
    }

    /// Films this screen for eleven seconds.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore]
    async fn this_computer_runs_the_whole_chain() {
        let text = run().await.unwrap();
        println!("{text}");
        let dropped: usize = text.split("dropped   ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        assert!(dropped < 30, "{dropped} frames dropped");
    }
}
