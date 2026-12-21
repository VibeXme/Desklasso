//! Saves what a viewer receives: a video as it plays, or one picture.
//!
//! The video goes to disk exactly as it arrived, so recording costs no speed and no quality.
//! shortcut: Matroska (.mkv) only, some editors want MP4; add an MP4 writer if people ask for it.

use crate::commands::AppState;
use crate::matroska::{Matroska, decoder_setup};
use crate::protocol::{AudioCodec, AudioPacket, ReassembledFrame, VideoCodec};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

/// The stream itself needs no keyframes, but jumping around in a recording does.
const KEYFRAME_EVERY: Duration = Duration::from_secs(10);
const ASK_AGAIN: Duration = Duration::from_secs(1);

enum Part {
    Picture(ReassembledFrame, Instant),
    Sound(AudioPacket, Instant),
}

struct Recording {
    parts: SyncSender<Part>,
    keyframe: Option<Instant>,
    asked: Option<Instant>,
}

static RECORDING: Mutex<Option<Recording>> = Mutex::new(None);
static STILL: Mutex<Option<tokio::sync::oneshot::Sender<ReassembledFrame>>> = Mutex::new(None);

fn recording() -> std::sync::MutexGuard<'static, Option<Recording>> {
    RECORDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes a received picture. True when the host should send a whole one.
pub fn picture(frame: &ReassembledFrame) -> bool {
    if frame.is_keyframe
        && let Some(still) = STILL.lock().unwrap_or_else(|e| e.into_inner()).take()
    {
        let _ = still.send(frame.clone());
    }
    let mut now = recording();
    let Some(recording) = now.as_mut() else { return false };
    if frame.is_keyframe {
        recording.keyframe = Some(Instant::now());
    }
    if recording.parts.try_send(Part::Picture(frame.clone(), Instant::now())).is_err() {
        // The disk is seconds behind, or writing failed: the file so far is kept.
        *now = None;
        return false;
    }
    let ask = recording.keyframe.is_none_or(|at| at.elapsed() >= KEYFRAME_EVERY)
        && recording.asked.is_none_or(|at| at.elapsed() >= ASK_AGAIN);
    if ask {
        recording.asked = Some(Instant::now());
    }
    ask
}

pub fn sound(packet: &AudioPacket) {
    if [AudioCodec::Opus as u8, AudioCodec::PcmI16 as u8].contains(&packet.header.codec)
        && let Some(recording) = recording().as_ref()
    {
        let _ = recording.parts.try_send(Part::Sound(packet.clone(), Instant::now()));
    }
}

/// Ends the recording when the stream does, however it does.
pub struct EndWithStream;

impl Drop for EndWithStream {
    fn drop(&mut self) {
        *recording() = None;
        *STILL.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Places a track on the recording's clock. The host counts pictures and sound from different
/// moments, so each track is anchored where its first packet arrived.
#[derive(Default)]
struct Track {
    anchor: Option<(u64, u64)>,
    last: u64,
}

impl Track {
    fn at(&mut self, stamp_us: u64, arrived_ms: u64) -> u64 {
        let from_host = self.anchor.and_then(|(stamp, at)| Some(at + stamp_us.checked_sub(stamp)? / 1_000));
        let at = from_host.filter(|at| at.abs_diff(arrived_ms) < 3_000).unwrap_or_else(|| {
            // The first packet, or the host started counting again.
            self.anchor = Some((stamp_us, arrived_ms));
            arrived_ms
        });
        self.last = self.last.max(at);
        self.last
    }
}

/// 20 ms of stereo at 48 kHz.
const SOUND_FRAME: usize = 960;

/// Home networks carry plain samples; the file holds Opus either way.
#[derive(Default)]
struct Compressor {
    encoder: Option<opus1::OpusEncoder>,
    samples: Vec<f32>,
    next: Option<u32>,
    stamp: u64,
}

impl Compressor {
    /// Compressed sound and when the host took it, once there is enough.
    fn add(&mut self, packet: &AudioPacket) -> Option<(u64, Vec<u8>)> {
        // A lost packet leaves a pause instead of moving what follows.
        if self.next.replace(packet.header.seq.wrapping_add(1)) != Some(packet.header.seq) {
            self.samples.clear();
        }
        if self.samples.is_empty() {
            self.stamp = packet.header.timestamp_us;
        }
        let copies = if packet.header.channels == 1 { 2 } else { 1 };
        self.samples.extend(packet.payload.chunks_exact(2).flat_map(|pair| {
            std::iter::repeat_n(f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32_768.0, copies)
        }));
        if self.samples.len() < SOUND_FRAME * 2 {
            return None;
        }
        if self.encoder.is_none() {
            use opus1::{Application, Bitrate, Channels, OpusEncoder, SampleRate};
            let mut encoder = OpusEncoder::new(SampleRate::Hz48000, Channels::Stereo, Application::Audio).ok()?;
            encoder.set_bitrate(Bitrate::BitsPerSecond(std::num::NonZeroU32::new(160_000)?));
            self.encoder = Some(encoder);
        }
        let mut out = vec![0; 1_500];
        let length = self.encoder.as_mut()?.encode(&self.samples[..SOUND_FRAME * 2], SOUND_FRAME, &mut out);
        // Packets are 5 or 10 ms long, so nothing is left over.
        self.samples.clear();
        out.truncate(length.ok()?);
        Some((self.stamp, out))
    }
}

/// A new file that never replaces another one.
fn new_file(folder: &Path, extension: &str) -> Result<(File, PathBuf), String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("Could not open {}: {e}", folder.display()))?;
    let name = chrono::Local::now().format("Desklasso %Y-%m-%d %H.%M.%S").to_string();
    for copy in 1..100 {
        let copy = if copy == 1 { String::new() } else { format!(" ({copy})") };
        let path = folder.join(format!("{name}{copy}.{extension}"));
        match File::create_new(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(format!("Could not save to {}: {error}", folder.display())),
        }
    }
    Err("Too many files have that name.".into())
}

fn folder(app: &AppHandle, video: bool) -> Result<PathBuf, String> {
    let paths = app.path();
    let own = if video { paths.video_dir() } else { paths.picture_dir() };
    Ok(own.or_else(|_| paths.download_dir()).map_err(|e| e.to_string())?.join("Desklasso"))
}

/// Where the user finds the file.
fn saved(app: &AppHandle, path: &Path, mime: &str) -> String {
    #[cfg(target_os = "android")]
    if let Ok(phone) = tauri::async_runtime::block_on(crate::phone::Phone::new(app))
        && phone.to_gallery(path, mime)
    {
        return "the gallery".into();
    }
    let _ = (app, mime);
    path.display().to_string()
}

struct Output {
    file: Matroska<BufWriter<File>>,
    path: PathBuf,
    codec: u8,
    setup: Vec<u8>,
    started: Instant,
    pictures: Track,
    sounds: Track,
    compressor: Compressor,
}

impl Output {
    fn arrived(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.started).as_millis() as u64
    }
}

fn write_part(folder: &Path, part: Part, output: &mut Option<Output>, done: &mut Vec<PathBuf>) -> Result<(), String> {
    match part {
        Part::Picture(frame, arrived) => {
            let codec = VideoCodec::from_u8(frame.codec).ok_or("unknown video")?;
            if let Some(setup) = frame.is_keyframe.then(|| decoder_setup(codec, &frame.payload)).flatten()
                && output.as_ref().is_none_or(|now| now.codec != frame.codec || now.setup != setup)
            {
                // A file has one size and one codec: another one starts when they change.
                if let Some(before) = output.take() {
                    done.push(before.path);
                    before.file.finish().map_err(|e| e.to_string())?;
                }
                let (file, path) = new_file(folder, "mkv")?;
                let size = |value: u16, or: u16| if value == 0 { or } else { value };
                let (width, height) = (size(frame.meta.width, 1920), size(frame.meta.height, 1080));
                let file = Matroska::new(BufWriter::with_capacity(1 << 20, file), codec, &setup, width, height)
                    .map_err(|e| e.to_string())?;
                let (pictures, sounds, compressor) = Default::default();
                *output = Some(Output { file, path, codec: frame.codec, setup, started: arrived, pictures, sounds, compressor });
            }
            if let Some(output) = output {
                let arrived = output.arrived(arrived);
                let at = output.pictures.at(frame.timestamp_us, arrived);
                output.file.video(at, frame.is_keyframe, &frame.payload).map_err(|e| e.to_string())?;
            }
        }
        Part::Sound(packet, arrived) => {
            if let Some(output) = output {
                let (stamp, sound) = if packet.header.codec == AudioCodec::PcmI16 as u8 {
                    let Some(sound) = output.compressor.add(&packet) else { return Ok(()) };
                    sound
                } else {
                    (packet.header.timestamp_us, packet.payload.to_vec())
                };
                let arrived = output.arrived(arrived);
                let at = output.sounds.at(stamp, arrived);
                output.file.sound(at, &sound).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

fn write(folder: &Path, parts: &Receiver<Part>) -> (Vec<PathBuf>, Option<String>) {
    let (mut done, mut output) = (Vec::new(), None);
    let mut problem = parts.iter().find_map(|part| write_part(folder, part, &mut output, &mut done).err());
    if let Some(output) = output {
        if let Err(error) = output.file.finish() {
            problem.get_or_insert(error.to_string());
        }
        done.push(output.path);
    }
    (done, problem)
}

#[derive(Clone, serde::Serialize)]
struct Finished {
    /// Where the last file is, or nothing when no picture came.
    saved: Option<String>,
    files: usize,
    error: Option<String>,
}

#[tauri::command]
pub async fn start_recording(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if state.active_tx.lock().await.is_none() {
        return Err("There is no stream to record.".into());
    }
    let folder = folder(&app, true)?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("Could not open {}: {e}", folder.display()))?;
    let mut now = recording();
    if now.is_some() {
        return Ok(());
    }
    // A few seconds of stream, for a disk that pauses.
    let (parts, received) = sync_channel(1_500);
    std::thread::Builder::new()
        .name("vmax-recording".into())
        .spawn(move || {
            let (files, error) = write(&folder, &received);
            // From here on `picture` finds nobody listening and ends the recording.
            drop(received);
            let places: Vec<_> = files.iter().map(|path| saved(&app, path, "video/x-matroska")).collect();
            let _ = app.emit("vmax://recording", Finished { files: places.len(), saved: places.into_iter().next_back(), error });
        })
        .map_err(|e| e.to_string())?;
    *now = Some(Recording { parts, keyframe: None, asked: None });
    Ok(())
}

/// The file is ready when `vmax://recording` says so.
#[tauri::command]
pub fn stop_recording() {
    *recording() = None;
}

/// One whole picture as the host sent it, for the page to decode and save.
#[tauri::command]
pub async fn whole_picture(state: State<'_, AppState>) -> Result<tauri::ipc::Response, String> {
    let (still, taken) = tokio::sync::oneshot::channel();
    *STILL.lock().unwrap_or_else(|e| e.into_inner()) = Some(still);
    crate::commands::request_keyframe(state, Some("screenshot".into()), None).await?;
    let frame = tokio::time::timeout(Duration::from_secs(5), taken)
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or("No picture arrived. Try again.")?;
    Ok(tauri::ipc::Response::new(crate::commands::build_video_ipc_frame(frame.frame_id, 0, frame.codec, true, &frame.payload, 0)))
}

/// Saves a PNG and says where. Base64, because Android takes no plain bytes from a page.
#[tauri::command]
pub async fn save_screenshot(app: AppHandle, png: String) -> Result<String, String> {
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD.decode(png).map_err(|e| e.to_string())?;
    if !png.starts_with(b"\x89PNG") {
        return Err("No picture".into());
    }
    let folder = folder(&app, false)?;
    tauri::async_runtime::spawn_blocking(move || {
        let (mut file, path) = new_file(&folder, "png")?;
        file.write_all(&png).map_err(|e| format!("Could not save the picture: {e}"))?;
        drop(file);
        Ok(saved(&app, &path, "image/png"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_keeps_the_hosts_timing_and_survives_a_restarted_clock() {
        let mut track = Track::default();
        assert_eq!(track.at(5_000_000, 100), 100);
        assert_eq!(track.at(5_016_000, 190), 116, "late packets keep the host's spacing");
        assert_eq!(track.at(10, 400), 400, "the host counts from zero again");
        assert_eq!(track.at(16_010, 401), 416);
        assert_eq!(track.at(15_010, 401), 416, "never backwards");
    }

    #[test]
    fn plain_sound_from_a_home_network_is_compressed() {
        let packet = |seq: u32, channels: u8, samples: usize| AudioPacket {
            header: crate::protocol::AudioPacketHeader {
                codec: AudioCodec::PcmI16 as u8, flags: 0, channels, seq, timestamp_us: u64::from(seq) * 5_000,
            },
            payload: vec![1; samples * usize::from(channels) * 2].into(),
        };
        let mut compressor = Compressor::default();
        let made: Vec<_> = (0..8).filter_map(|seq| compressor.add(&packet(seq, 2, 240))).collect();
        assert_eq!(made.iter().map(|(stamp, _)| *stamp).collect::<Vec<_>>(), [0, 20_000]);
        let mut decoder = opus1::OpusDecoder::new(opus1::SampleRate::Hz48000, opus1::Channels::Stereo).unwrap();
        assert_eq!(decoder.decode(&made[0].1, SOUND_FRAME, &mut [0f32; SOUND_FRAME * 2]).unwrap(), SOUND_FRAME);
        // Packet 8 is lost; mono packets are twice as long.
        assert!(compressor.add(&packet(9, 1, 480)).is_none());
        assert_eq!(compressor.add(&packet(10, 1, 480)).unwrap().0, 45_000);
    }

    #[test]
    fn a_new_size_starts_a_new_file() {
        let folder = std::env::temp_dir().join(format!("desklasso-recording-{}", std::process::id()));
        let frame = |level: u8, keyframe: bool, at: u64| {
            let payload = if keyframe {
                [&[0, 0, 1, 0x67, 77, 0, level, 9][..], &[0, 0, 1, 0x68, 5], &[0, 0, 1, 0x65, 1]].concat()
            } else {
                vec![0, 0, 1, 0x41, 1]
            };
            let frame = ReassembledFrame {
                frame_id: 0,
                codec: VideoCodec::H264 as u8,
                timestamp_us: at,
                is_keyframe: keyframe,
                fec_recovered_shards: 0,
                payload: payload.into(),
                meta: crate::telemetry::FrameTelemetry::full_range_hardware(1, 640, 360),
            };
            Part::Picture(frame, Instant::now())
        };
        let (tx, rx) = sync_channel(10);
        for part in [frame(1, false, 0), frame(40, true, 1), frame(40, false, 2), frame(40, true, 3), frame(41, true, 4)] {
            tx.send(part).unwrap();
        }
        drop(tx);
        let (files, problem) = write(&folder, &rx);
        assert_eq!((files.len(), problem), (2, None));
        assert!(files.iter().all(|file| std::fs::metadata(file).unwrap().len() > 300));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
