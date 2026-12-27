use crate::protocol::{AudioCodec, AudioPacket, AudioPacketHeader, audio_flags};
use bytes::Bytes;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use nnnoiseless::DenoiseState;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tracing::debug;
#[cfg(not(target_os = "linux"))]
use tracing::{info, warn};

#[cfg(target_os = "linux")]
#[path = "audio_linux.rs"]
mod linux;
#[cfg(target_os = "windows")]
#[path = "audio_mix.rs"]
mod mix;
#[path = "audio_playout.rs"]
mod playout;

const RNNOISE_SAMPLE_RATE: u32 = 48_000;
const RNNOISE_FRAME_LEN: usize = DenoiseState::FRAME_SIZE; // 480 samples (10 ms @ 48 kHz)
/// 16-bit PCM halves wire bandwidth vs f32 (zero C deps) while staying under 1200B MTU
const PACKET_FRAME_COUNT_MONO: usize = 480; // 10 ms mono i16 = 960 B + 16B hdr = 976 B
const PACKET_FRAME_COUNT_STEREO: usize = 240; // 5 ms stereo i16 = 960 B + 16B hdr = 976 B
/// What the computer's sound is compressed to for guests, as chosen in Settings.
static SOUND_KBPS: AtomicU16 = AtomicU16::new(128);

pub(crate) fn sound_kbps() -> u16 {
    SOUND_KBPS.load(Ordering::Relaxed)
}

/// The loudest this device played and its microphone heard (RMS, as `f32` bits) since last
/// asked, so voice chat can tell a person from the speaker's own sound.
static PLAYED: AtomicU32 = AtomicU32::new(0);
static HEARD: AtomicU32 = AtomicU32::new(0);

/// Bits of positive floats sort like the floats themselves, so `fetch_max` works on them.
fn note_level(level: &AtomicU32, power: f32, samples: usize) {
    level.fetch_max((power / samples.max(1) as f32).sqrt().to_bits(), Ordering::Relaxed);
}

/// What was played and heard since the last call.
pub fn take_levels() -> (f32, f32) {
    let take = |level: &AtomicU32| f32::from_bits(level.swap(0, Ordering::Relaxed));
    (take(&PLAYED), take(&HEARD))
}

pub struct AudioCaptureHandle {
    stop_flag: Arc<AtomicBool>,
    rnnoise_flag: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AudioCaptureHandle {
    pub fn set_rnnoise_enabled(&self, enabled: bool) {
        self.rnnoise_flag.store(enabled, Ordering::Relaxed);
    }

    pub fn stop(mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AudioCaptureHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

pub struct AudioPlaybackHandle {
    stop_flag: Arc<AtomicBool>,
    /// The output device went away (headphones plugged in, Bluetooth switched).
    failed: Arc<AtomicBool>,
    /// Packets and when they arrived. The sound card's thread takes them, so nothing it waits for
    /// is ever held by a thread the game can starve.
    packets: std::sync::mpsc::SyncSender<(AudioPacket, Instant)>,
    /// As `f32` bits, 1 being as sent.
    volume: Arc<AtomicU32>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AudioPlaybackHandle {
    /// True once per device loss: the caller opens a new playback handle.
    pub fn needs_restart(&self) -> bool {
        self.failed.swap(false, Ordering::Relaxed)
    }

    pub fn retry_restart(&self) {
        self.failed.store(true, Ordering::Relaxed);
    }

    pub fn push_packet(&self, pkt: &AudioPacket) {
        let _ = self.packets.try_send((pkt.clone(), Instant::now()));
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume.store(volume.to_bits(), Ordering::Relaxed);
    }

    pub fn stop(mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AudioPlaybackHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn now_unix_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

fn samples_f32(bytes: &[u8]) -> impl Iterator<Item = f32> {
    bytes.as_chunks::<4>().0.iter().map(|chunk| f32::from_le_bytes(*chunk))
}

fn samples_i16(bytes: &[u8]) -> impl Iterator<Item = f32> {
    bytes.as_chunks::<2>().0.iter().map(|chunk| f32::from(i16::from_le_bytes(*chunk)) / 32768.0)
}

fn bytes_to_f32_vec(bytes: &[u8]) -> Vec<f32> {
    samples_f32(bytes).collect()
}

fn f32_slice_to_i16_bytes(samples: &[f32]) -> Bytes {
    let mut buf = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let clamped = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        buf.extend_from_slice(&clamped.to_le_bytes());
    }
    Bytes::from(buf)
}

/// Replaces what is in `out`, whose memory is used again: this runs on the sound card's thread.
fn remix_channels(input: &[f32], src_ch: usize, dst_ch: usize, out: &mut Vec<f32>) {
    out.clear();
    if src_ch == dst_ch {
        out.extend_from_slice(input);
        return;
    }
    let frames = input.len() / src_ch.max(1);
    for f in 0..frames {
        let base = f * src_ch;
        if dst_ch == 1 {
            let sum: f32 = input[base..base + src_ch].iter().copied().sum();
            out.push(sum / src_ch as f32);
        } else {
            let mono_or_l = input[base];
            let r = if src_ch > 1 {
                input[base + 1]
            } else {
                mono_or_l
            };
            for c in 0..dst_ch {
                out.push(if c % 2 == 0 { mono_or_l } else { r });
            }
        }
    }
}

/// 4-point Catmull-Rom cubic interpolator: avoids the metallic aliasing distortion
/// produced by linear interpolation when converting 44.1 kHz <-> 48 kHz audio.
/// Keeps its phase and the last input frames across calls: resampling each 5 ms packet
/// on its own put a phase step at every boundary and rounded 220.5 output frames up to 221.
#[derive(Default)]
struct CubicResampler {
    pos: f64,
    tail: Vec<f32>,
}

impl CubicResampler {
    /// Replaces what is in `out`.
    fn process(&mut self, input: &[f32], src_rate: u32, dst_rate: u32, channels: usize, out: &mut Vec<f32>) {
        out.clear();
        if src_rate == dst_rate || dst_rate == 0 || channels == 0 {
            out.extend_from_slice(input);
            return;
        }
        self.tail.extend_from_slice(input);
        let frames = self.tail.len() / channels;
        let step = f64::from(src_rate) / f64::from(dst_rate);
        let mut pos = self.pos;
        while (pos as usize) + 2 < frames {
            let idx = pos as usize;
            let t = (pos - idx as f64) as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let i0 = idx.saturating_sub(1);
            for ch in 0..channels {
                let p0 = self.tail[i0 * channels + ch];
                let p1 = self.tail[idx * channels + ch];
                let p2 = self.tail[(idx + 1) * channels + ch];
                let p3 = self.tail[(idx + 2) * channels + ch];

                let sample = 0.5
                    * ((2.0 * p1)
                        + (-p0 + p2) * t
                        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
                out.push(sample.clamp(-1.0, 1.0));
            }
            pos += step;
        }
        // Keep one frame before the read position as the next call's p0.
        let consumed = (pos as usize).saturating_sub(1).min(frames);
        self.tail.drain(..consumed * channels);
        self.pos = pos - consumed as f64;
    }
}

#[derive(Serialize)]
pub struct AudioOutput {
    id: String,
    name: String,
}

/// The microphone and the speaker picked in Desklasso; `None` follows the system.
static CHOSEN: Mutex<(Option<String>, Option<String>)> = Mutex::new((None, None));
/// Counts changes to [`CHOSEN`], so open streams move to the new device.
static CHOSEN_VERSION: AtomicU32 = AtomicU32::new(0);

/// Everything the system can record from or play on.
pub fn sound_devices() -> (Vec<AudioOutput>, Vec<AudioOutput>) {
    fn named(devices: impl Iterator<Item = cpal::Device>) -> Vec<AudioOutput> {
        devices
            .filter_map(|device| {
                Some(AudioOutput { id: device.id().ok()?.to_string(), name: device.description().ok()?.name().to_owned() })
            })
            .collect()
    }
    let host = cpal::default_host();
    (
        host.input_devices().map(named).unwrap_or_default(),
        host.output_devices().map(named).unwrap_or_default(),
    )
}

pub fn choose_sound_devices(input: Option<String>, output: Option<String>) {
    if let Ok(mut chosen) = CHOSEN.lock()
        && *chosen != (input.clone(), output.clone())
    {
        *chosen = (input, output);
        CHOSEN_VERSION.fetch_add(1, Ordering::Relaxed);
    }
}

/// The chosen device while it is there, else the system's.
fn pick(
    chosen: Option<String>,
    devices: impl FnOnce() -> Option<Vec<cpal::Device>>,
    usual: impl FnOnce() -> Option<cpal::Device>,
) -> Option<cpal::Device> {
    chosen
        .and_then(|id| devices()?.into_iter().find(|device| device.id().is_ok_and(|found| found.to_string() == id)))
        .or_else(usual)
}

#[cfg(not(target_os = "android"))]
fn chosen_input() -> Option<cpal::Device> {
    let host = cpal::default_host();
    let chosen = CHOSEN.lock().ok().and_then(|chosen| chosen.0.clone());
    pick(chosen, || Some(host.input_devices().ok()?.collect()), || host.default_input_device())
}

fn chosen_output() -> Option<cpal::Device> {
    let host = cpal::default_host();
    let chosen = CHOSEN.lock().ok().and_then(|chosen| chosen.1.clone());
    pick(chosen, || Some(host.output_devices().ok()?.collect()), || host.default_output_device())
}

pub fn list_audio_outputs() -> Result<Vec<AudioOutput>, String> {
    #[cfg(target_os = "linux")]
    return linux::list_outputs()
        .map(|outputs| outputs.into_iter().map(|o| AudioOutput { id: o.id, name: o.name }).collect());
    #[cfg(not(target_os = "linux"))]
    cpal::default_host()
        .output_devices()
        .map_err(|err| err.to_string())
        .map(|devices| {
            devices
                .filter_map(|device| {
                    let id = device.id().ok()?.to_string();
                    let name = device.description().ok()?.name().to_owned();
                    Some(AudioOutput { id, name })
                })
                .collect()
        })
}

pub fn start_host_audio_capture(
    audio_tx: mpsc::Sender<AudioPacket>,
    audio_bitrate_kbps: u16,
    rnnoise_enabled: bool,
    output_id: Option<String>,
    process_id: Option<u32>,
    exclude_discord: bool,
    exclude_apps: Vec<String>,
) -> Result<AudioCaptureHandle, String> {
    SOUND_KBPS.store(audio_bitrate_kbps, Ordering::Relaxed);
    let stop_flag = Arc::new(AtomicBool::new(false));
    let rnnoise_flag = Arc::new(AtomicBool::new(rnnoise_enabled));
    let stop_worker = Arc::clone(&stop_flag);
    let rnnoise_worker = Arc::clone(&rnnoise_flag);

    let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(), String>>();

    let thread = std::thread::Builder::new()
        .name("vmax-audio-capture".to_string())
        .spawn(move || {
            crate::transport::raise_thread_priority();
            // Viewers drop packets whose number goes back, so it has to survive a restart.
            let sequence = Arc::new(AtomicU32::new(1));
            // Windows records one whole device or everything but one program. The usual device is what
            // that second way hears, so picking it by name must not add Desklasso's voice chat.
            // shortcut: another device picked by hand still carries it, if voice chat plays there.
            #[cfg(target_os = "windows")]
            let output_id = output_id.filter(|id| {
                cpal::default_host().default_output_device().and_then(|device| device.id().ok()).is_none_or(|usual| usual.to_string() != *id)
            });
            #[cfg(target_os = "windows")]
            if exclude_discord || !exclude_apps.is_empty() || process_id.is_some() || output_id.is_none() {
                keep_capturing(&stop_worker, &init_tx, || {
                    if let Some(pid) = process_id {
                        capture_process_audio(pid, true, &|| false, &sequence, &audio_tx, &stop_worker, &init_tx)
                    } else {
                        let names = mix::names(&exclude_apps, exclude_discord);
                        mix::capture_without(&names, &sequence, &audio_tx, &stop_worker, &init_tx)
                    }
                });
                return;
            }
            #[cfg(target_os = "linux")]
            {
                let channels = if audio_bitrate_kbps >= 96 { 2 } else { 1 };
                let leave_out = exclude_discord || !exclude_apps.is_empty();
                let choice = match process_id {
                    _ if leave_out => linux::Choice::AllBut { apps: exclude_apps, discord: exclude_discord },
                    Some(pid) => linux::Choice::Game(pid),
                    None => linux::Choice::Output(output_id),
                };
                keep_capturing(&stop_worker, &init_tx, || {
                    linux::capture(&choice, channels, &sequence, &audio_tx, &stop_worker, &rnnoise_worker, &init_tx)
                });
            }
            #[cfg(not(any(target_os = "windows", target_os = "linux")))]
            let _ = (process_id, exclude_discord, exclude_apps);
            #[cfg(not(target_os = "linux"))]
            keep_capturing(&stop_worker, &init_tx, || {
            let host = cpal::default_host();

            let mut candidates: Vec<(cpal::Device, cpal::SupportedStreamConfig, bool)> = Vec::new();
            let device = match output_id.as_deref() {
                Some(id) => host.output_devices().ok().and_then(|mut outputs| {
                    outputs.find(|device| device.id().is_ok_and(|candidate| candidate.to_string() == id))
                }),
                None => host.default_output_device(),
            };
            if let Some(out_dev) = device
                && let Ok(cfg) = out_dev.default_output_config()
            {
                candidates.push((out_dev, cfg, true));
            }
            if candidates.is_empty() {
                return Err(
                    "The selected playback device is unavailable. Choose another host audio output.".to_string(),
                );
            }

            let lost = Arc::new(AtomicBool::new(false));
            let mut opened: Option<(Stream, u32, usize, bool)> = None;
            let mut last_err = String::from("unable to open audio capture device");

            for (device, config, is_loopback) in candidates {
                let src_rate = config.sample_rate();
                let src_channels = config.channels() as usize;
                let sample_format = config.sample_format();
                let stream_cfg: StreamConfig = config.into();
                let desired_channels: usize = if audio_bitrate_kbps >= 96 { 2 } else { 1 };
                let processor = Arc::new(Mutex::new(HostAudioProcessor::new(
                    src_rate,
                    src_channels,
                    desired_channels,
                    is_loopback,
                )));

                let tx_cb = audio_tx.clone();
                let seq_cb = Arc::clone(&sequence);
                let proc_cb = Arc::clone(&processor);
                let rnn_cb = Arc::clone(&rnnoise_worker);
                let lost_cb = Arc::clone(&lost);
                let err_cb = move |err: cpal::Error| {
                    warn!(error = %err, "host audio capture stream error");
                    if matches!(
                        err.kind(),
                        cpal::ErrorKind::DeviceNotAvailable
                            | cpal::ErrorKind::StreamInvalidated
                            | cpal::ErrorKind::HostUnavailable
                    ) {
                        lost_cb.store(true, Ordering::Relaxed);
                    }
                };

                let build_res: Result<Stream, String> = match sample_format {
                    SampleFormat::F32 => device
                        .build_input_stream(
                            stream_cfg,
                            move |data: &[f32], _| {
                                if let Ok(mut guard) = proc_cb.lock() {
                                    guard.push_and_emit(
                                        data,
                                        rnn_cb.load(Ordering::Relaxed),
                                        &seq_cb,
                                        &tx_cb,
                                    );
                                }
                            },
                            err_cb,
                            None,
                        )
                        .map_err(|e| format!("failed to build f32 capture stream: {e}")),
                    SampleFormat::I16 => device
                        .build_input_stream(
                            stream_cfg,
                            move |data: &[i16], _| {
                                let converted: Vec<f32> =
                                    data.iter().map(|&s| s as f32 / 32768.0).collect();
                                if let Ok(mut guard) = proc_cb.lock() {
                                    guard.push_and_emit(
                                        &converted,
                                        rnn_cb.load(Ordering::Relaxed),
                                        &seq_cb,
                                        &tx_cb,
                                    );
                                }
                            },
                            err_cb,
                            None,
                        )
                        .map_err(|e| format!("failed to build i16 capture stream: {e}")),
                    SampleFormat::U16 => device
                        .build_input_stream(
                            stream_cfg,
                            move |data: &[u16], _| {
                                let converted: Vec<f32> = data
                                    .iter()
                                    .map(|&s| (s as f32 - 32768.0) / 32768.0)
                                    .collect();
                                if let Ok(mut guard) = proc_cb.lock() {
                                    guard.push_and_emit(
                                        &converted,
                                        rnn_cb.load(Ordering::Relaxed),
                                        &seq_cb,
                                        &tx_cb,
                                    );
                                }
                            },
                            err_cb,
                            None,
                        )
                        .map_err(|e| format!("failed to build u16 capture stream: {e}")),
                    other => Err(format!("unsupported host audio sample format: {other:?}")),
                };

                match build_res {
                    Ok(s) => {
                        opened = Some((s, src_rate, src_channels, is_loopback));
                        break;
                    }
                    Err(e) => {
                        last_err = e;
                    }
                }
            }

            let Some((stream, src_rate, src_channels, source_is_loopback)) = opened else {
                return Err(last_err);
            };
            let desired_channels: usize = if audio_bitrate_kbps >= 96 { 2 } else { 1 };

            if let Err(e) = stream.play() {
                return Err(format!("failed to start audio capture stream: {e}"));
            }

            info!(
                src_rate,
                src_channels, desired_channels, source_is_loopback, "host audio capture active"
            );
            let _ = init_tx.send(Ok(()));

            while !stop_worker.load(Ordering::Relaxed) {
                if lost.load(Ordering::Relaxed) {
                    return Err("the playback device disconnected".to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Ok(())
            });
        })
        .map_err(|e| format!("failed to spawn audio capture thread: {e}"))?;

    match init_rx.recv() {
        Ok(Ok(())) => Ok(AudioCaptureHandle {
            stop_flag,
            rnnoise_flag,
            thread: Some(thread),
        }),
        Ok(Err(e)) => {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = thread.join();
            Err("audio capture thread exited unexpectedly".to_string())
        }
    }
}

/// Runs `capture` again after it ends, because a device can come back. The host is only told
/// about a failure before the first start; after that `ready` has no receiver.
fn keep_capturing(
    stop: &AtomicBool,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
    mut capture: impl FnMut() -> Result<(), String>,
) {
    while !stop.load(Ordering::Relaxed) {
        if let Err(err) = capture() {
            debug!(%err, "computer sound capture stopped");
            if ready.send(Err(err)).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
}

#[test]
fn audio_capture_restarts_after_a_lost_device_but_not_after_a_failed_start() {
    let stop = AtomicBool::new(false);
    let (ready, started) = std::sync::mpsc::channel();
    let mut runs = 0;
    keep_capturing(&stop, &ready, || {
        runs += 1;
        Err("no device".into())
    });
    assert_eq!(runs, 1);
    assert!(started.recv().unwrap().is_err());
    drop(started);
    keep_capturing(&stop, &ready, || {
        runs += 1;
        if runs == 3 {
            stop.store(true, Ordering::Relaxed);
            return Ok(());
        }
        Err("device lost".into())
    });
    assert_eq!(runs, 3);
}

#[cfg(target_os = "windows")]
fn capture_process_audio(
    pid: u32,
    include: bool,
    changed: &dyn Fn() -> bool,
    sequence: &AtomicU32,
    tx: &mpsc::Sender<AudioPacket>,
    stop: &AtomicBool,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    use wasapi::{AudioClient, Direction, SampleType, StreamMode, WaveFormat};

    wasapi::initialize_mta()
        .ok()
        .map_err(|err| err.to_string())?;
    let result = (|| -> Result<(), wasapi::WasapiError> {
        let mut client = AudioClient::new_application_loopback_client(pid, include)?;
        let format = WaveFormat::new(
            32,
            32,
            SampleType::Float,
            RNNOISE_SAMPLE_RATE as usize,
            2,
            None,
        );
        let mode = StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: 0,
        };
        client.initialize_client(&format, Direction::Capture, mode, None)?;
        let event = client.set_get_eventhandle()?;
        let capture = client.get_audiocaptureclient()?;
        let mut bytes = VecDeque::new();
        let mut processor = HostAudioProcessor::new(RNNOISE_SAMPLE_RATE, 2, 2, true);
        client.start_stream()?;
        let _ = ready.send(Ok(()));
        let mut next_check = std::time::Instant::now();
        while !stop.load(Ordering::Relaxed) {
            if std::time::Instant::now() >= next_check {
                // A program to leave out started or closed: look again at what to record.
                if changed() {
                    break;
                }
                next_check = std::time::Instant::now() + std::time::Duration::from_millis(500);
            }
            while !stop.load(Ordering::Relaxed) && capture.get_next_packet_size()?.unwrap_or(0) > 0
            {
                capture.read_from_device_to_deque(&mut bytes)?;
                processor.push_and_emit(
                    bytes_to_f32_vec(bytes.make_contiguous()).as_slice(),
                    false,
                    sequence,
                    tx,
                );
                bytes.clear();
            }
            let _ = event.wait_for_event(25);
        }
        client.stop_stream()
    })();
    wasapi::deinitialize();
    result.map_err(|err| format!("Filtered audio unavailable for PID {pid}: {err}"))
}

/// The microphone as it is, in 10 ms mono blocks. Voice chat cleans it on its own thread.
pub fn start_microphone(audio_tx: mpsc::Sender<AudioPacket>) -> Result<AudioCaptureHandle, String> {
    start_listening(false, audio_tx)
}

/// Everything this device plays, in the same blocks, so voice chat can take it out of the microphone.
#[cfg(not(target_os = "android"))]
pub fn start_speaker_reference(audio_tx: mpsc::Sender<AudioPacket>) -> Result<AudioCaptureHandle, String> {
    start_listening(true, audio_tx)
}

/// Windows only hands over what a speaker plays while something plays, so silence does.
#[cfg(target_os = "windows")]
fn keep_playing(device: &cpal::Device, config: &cpal::SupportedStreamConfig) -> Option<Stream> {
    let silence = device
        .build_output_stream_raw(config.clone().into(), config.sample_format(), |out: &mut cpal::Data, _| out.bytes_mut().fill(0), |_| {}, None)
        .ok()?;
    silence.play().ok()?;
    Some(silence)
}

fn start_listening(speaker: bool, audio_tx: mpsc::Sender<AudioPacket>) -> Result<AudioCaptureHandle, String> {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let rnnoise_flag = Arc::new(AtomicBool::new(true));
    let stop_worker = Arc::clone(&stop_flag);
    let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let thread = std::thread::Builder::new()
        .name(if speaker { "vmax-echo" } else { "vmax-microphone" }.to_string())
        .spawn(move || {
            crate::transport::raise_thread_priority();
            let sequence = Arc::new(AtomicU32::new(1));
            #[cfg(target_os = "linux")]
            if speaker {
                let monitor = linux::Choice::Output(Some(linux::USUAL_MONITOR.into()));
                let denoise = AtomicBool::new(false);
                keep_capturing(&stop_worker, &init_tx, || linux::capture(&monitor, 1, &sequence, &audio_tx, &stop_worker, &denoise, &init_tx));
                return;
            }
            #[cfg(target_os = "android")]
            keep_capturing(&stop_worker, &init_tx, || {
                let mut processor = HostAudioProcessor::new(RNNOISE_SAMPLE_RATE, 1, 1, false);
                crate::android_jni::record_voice(
                    &stop_worker,
                    || { let _ = init_tx.send(Ok(())); },
                    |samples| processor.push_and_emit(samples, false, &sequence, &audio_tx),
                )
            });
            #[cfg(not(target_os = "android"))]
            keep_capturing(&stop_worker, &init_tx, || {
                let version = CHOSEN_VERSION.load(Ordering::Relaxed);
                let device = if speaker { chosen_output() } else { chosen_input() }.ok_or("No microphone was found.")?;
                // Listening to a speaker is recording from it.
                let config = if speaker { device.default_output_config() } else { device.default_input_config() }
                    .map_err(|e| format!("The microphone can't be opened: {e}"))?;
                let format = config.sample_format();
                let stream_cfg: StreamConfig = config.clone().into();
                let mut processor =
                    HostAudioProcessor::new(config.sample_rate(), usize::from(config.channels()), 1, speaker);
                #[cfg(target_os = "windows")]
                let _silence = speaker.then(|| keep_playing(&device, &config));
                let lost = Arc::new(AtomicBool::new(false));
                let lost_cb = Arc::clone(&lost);
                let on_error = move |err: cpal::Error| {
                    debug!(error = %err, "microphone stream error");
                    if matches!(
                        err.kind(),
                        cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated
                    ) {
                        lost_cb.store(true, Ordering::Relaxed);
                    }
                };
                let (tx, seq) = (audio_tx.clone(), Arc::clone(&sequence));
                macro_rules! input_stream {
                    ($sample:ty) => {
                        device.build_input_stream(
                            stream_cfg,
                            move |data: &[$sample], _| {
                                let samples: Vec<f32> =
                                    data.iter().map(|s| cpal::Sample::to_sample::<f32>(*s)).collect();
                                processor.push_and_emit(&samples, false, &seq, &tx);
                            },
                            on_error,
                            None,
                        )
                    };
                }
                let stream = match format {
                    SampleFormat::F32 => input_stream!(f32),
                    SampleFormat::I16 => input_stream!(i16),
                    SampleFormat::U16 => input_stream!(u16),
                    SampleFormat::I32 => input_stream!(i32),
                    other => return Err(format!("This microphone's format is not supported: {other:?}")),
                }
                .map_err(|e| format!("The microphone can't be opened: {e}"))?;
                stream.play().map_err(|e| format!("The microphone can't start: {e}"))?;
                let _ = init_tx.send(Ok(()));
                while !stop_worker.load(Ordering::Relaxed) {
                    if lost.load(Ordering::Relaxed) {
                        return Err("the microphone disconnected".to_string());
                    }
                    if CHOSEN_VERSION.load(Ordering::Relaxed) != version {
                        return Ok(()); // opens the newly chosen one
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Ok(())
            });
        })
        .map_err(|e| e.to_string())?;
    let handle = AudioCaptureHandle { stop_flag, rnnoise_flag, thread: Some(thread) };
    match init_rx.recv() {
        Ok(Ok(())) => Ok(handle),
        Ok(Err(error)) => Err(error),
        Err(_) => Err("The microphone can't start.".to_string()),
    }
}

/// Plays a sound made for the speaker's rate, and returns when it is over. With `wanted` it starts
/// again and again, and fades out as soon as that says no.
pub fn play_sound(make: impl FnOnce(u32) -> Vec<f32>, wanted: Option<&dyn Fn() -> bool>) -> Result<(), String> {
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    use std::time::Duration;
    const FADE: Duration = Duration::from_millis(40);
    fn open<T: cpal::SizedSample + cpal::FromSample<f32>>(device: &cpal::Device, config: StreamConfig, sound: Vec<f32>, ending: Option<Arc<AtomicBool>>) -> Result<Stream, cpal::Error> {
        let channels = usize::from(config.channels).max(1);
        let step = 1.0 / (FADE.as_secs_f32() * config.sample_rate as f32);
        let (mut at, mut volume) = (0, 1.0f32);
        device.build_output_stream(
            config,
            move |out: &mut [T], _| {
                let fading = ending.as_ref().is_some_and(|ending| ending.load(Ordering::Acquire));
                for frame in out.chunks_mut(channels) {
                    if ending.is_some() && at == sound.len() {
                        at = 0;
                    }
                    if fading {
                        volume = (volume - step).max(0.0);
                    }
                    frame.fill(T::from_sample(volume * sound.get(at).copied().unwrap_or(0.0)));
                    at += 1;
                }
            },
            |error| debug!(%error, "short sound stopped"),
            None,
        )
    }
    let device = chosen_output().ok_or("no audio output device found")?;
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    let sound = make(config.sample_rate());
    let length = Duration::from_secs_f64(sound.len() as f64 / f64::from(config.sample_rate()));
    let format = config.sample_format();
    let config: StreamConfig = config.into();
    let ending = wanted.map(|_| Arc::new(AtomicBool::new(false)));
    let end = ending.clone();
    let stream = match format {
        SampleFormat::F32 => open::<f32>(&device, config, sound, end),
        SampleFormat::I16 => open::<i16>(&device, config, sound, end),
        SampleFormat::U16 => open::<u16>(&device, config, sound, end),
        SampleFormat::I32 => open::<i32>(&device, config, sound, end),
        other => return Err(format!("unsupported playback sample format: {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    if let (Some(wanted), Some(ending)) = (wanted, ending) {
        while wanted() {
            std::thread::sleep(Duration::from_millis(30));
        }
        ending.store(true, Ordering::Release);
        std::thread::sleep(FADE + Duration::from_millis(120));
        return Ok(());
    }
    // The speaker is a moment behind.
    std::thread::sleep(length + Duration::from_millis(250));
    Ok(())
}

/// How one person's voice arrives, counted since it was last asked for.
#[derive(Default)]
pub struct Arrivals {
    pub jitter_us: AtomicU32,
    pub played: AtomicU32,
    pub lost: AtomicU32,
}

/// Plays the stream's sound, which steps back while someone talks.
/// How loud the watched stream is here, 1 being as sent. It outlives a change of speakers.
static STREAM_VOLUME: AtomicU32 = AtomicU32::new(1f32.to_bits());

/// The loudness of the watched stream, 0 to 200%.
#[tauri::command]
pub fn set_stream_volume(percent: u16) {
    STREAM_VOLUME.store((f32::from(percent.min(200)) / 100.0).to_bits(), Ordering::Relaxed);
}

pub fn start_client_audio_playback() -> Result<AudioPlaybackHandle, String> {
    start_playback(true, Arc::default())
}

pub fn start_voice_playback(arrivals: Arc<Arrivals>) -> Result<AudioPlaybackHandle, String> {
    start_playback(false, arrivals)
}

fn start_playback(steps_back: bool, arrivals: Arc<Arrivals>) -> Result<AudioPlaybackHandle, String> {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let (packets, arrived) = std::sync::mpsc::sync_channel::<(AudioPacket, Instant)>(256);
    let volume = Arc::new(AtomicU32::new(1f32.to_bits()));
    let stop_worker = Arc::clone(&stop_flag);
    let volume_worker = Arc::clone(&volume);
    let failed = Arc::new(AtomicBool::new(false));
    let failed_worker = Arc::clone(&failed);

    let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(), String>>();

    let thread = std::thread::Builder::new()
        .name("vmax-audio-playback".to_string())
        .spawn(move || {
            let version = CHOSEN_VERSION.load(Ordering::Relaxed);
            let Some(device) = chosen_output() else {
                let _ = init_tx.send(Err("no audio output device found".to_string()));
                return;
            };
            let cfg = match device.default_output_config() {
                Ok(c) => c,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("default output config failed: {e}")));
                    return;
                }
            };

            let mut playout = playout::Playout::new(cfg.sample_rate(), cfg.channels());
            playout.arrivals = arrivals;
            playout.duck = steps_back.then(|| crate::voice_dsp::Ducker::new(cfg.sample_rate()));
            let sample_format = cfg.sample_format();
            let stream_cfg: StreamConfig = cfg.into();

            let moved = Arc::clone(&failed_worker);
            let err_cb = move |err: cpal::Error| {
                debug!(error = %err, "client audio playback stream error");
                if matches!(err.kind(), cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated) {
                    failed_worker.store(true, Ordering::Relaxed);
                }
            };

            macro_rules! output_stream {
                ($sample:ty) => {
                    device
                        .build_output_stream(
                            stream_cfg,
                            move |out: &mut [$sample], _| {
                                while let Ok((packet, at)) = arrived.try_recv() {
                                    playout.push(packet, at);
                                }
                                let stream = if steps_back { f32::from_bits(STREAM_VOLUME.load(Ordering::Relaxed)) } else { 1.0 };
                                playout.render(out, stream * f32::from_bits(volume_worker.load(Ordering::Relaxed)));
                            },
                            err_cb,
                            None,
                        )
                        .map_err(|e| format!("failed to open {sample_format:?} audio output: {e}"))
                };
            }
            let build_res: Result<Stream, String> = match sample_format {
                SampleFormat::F32 => output_stream!(f32),
                SampleFormat::I16 => output_stream!(i16),
                SampleFormat::U16 => output_stream!(u16),
                SampleFormat::I32 => output_stream!(i32),
                other => Err(format!("unsupported playback sample format: {other:?}")),
            };

            let stream = match build_res {
                Ok(s) => s,
                Err(e) => {
                    let _ = init_tx.send(Err(e));
                    return;
                }
            };

            if let Err(e) = stream.play() {
                let _ = init_tx.send(Err(format!("failed to start audio playback: {e}")));
                return;
            }

            let _ = init_tx.send(Ok(()));

            while !stop_worker.load(Ordering::Relaxed) {
                if CHOSEN_VERSION.load(Ordering::Relaxed) != version {
                    moved.store(true, Ordering::Relaxed); // opened again on the chosen one
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            drop(stream);
        })
        .map_err(|e| format!("failed to spawn audio playback thread: {e}"))?;

    match init_rx.recv() {
        Ok(Ok(())) => Ok(AudioPlaybackHandle {
            stop_flag,
            failed,
            packets,
            volume,
            thread: Some(thread),
        }),
        Ok(Err(e)) => {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = thread.join();
            Err("audio playback thread exited unexpectedly".to_string())
        }
    }
}

struct HostAudioProcessor {
    src_rate: u32,
    src_channels: usize,
    dst_channels: usize,
    source_is_loopback: bool,
    denoisers: Vec<Box<DenoiseState<'static>>>,
    denoised_first: Vec<bool>,
    channel_queues: Vec<VecDeque<f32>>,
    in_scratch: Vec<f32>,
    out_scratch: Vec<f32>,
    resampler: CubicResampler,
    remixed: Vec<f32>,
    at_48k: Vec<f32>,
}

impl HostAudioProcessor {
    fn new(
        src_rate: u32,
        src_channels: usize,
        dst_channels: usize,
        source_is_loopback: bool,
    ) -> Self {
        let ch = dst_channels.max(1);
        Self {
            src_rate,
            src_channels: src_channels.max(1),
            dst_channels: ch,
            source_is_loopback,
            denoisers: (0..ch).map(|_| DenoiseState::new()).collect(),
            denoised_first: vec![true; ch],
            channel_queues: (0..ch).map(|_| VecDeque::with_capacity(4096)).collect(),
            in_scratch: vec![0.0; RNNOISE_FRAME_LEN],
            out_scratch: vec![0.0; RNNOISE_FRAME_LEN],
            resampler: CubicResampler::default(),
            remixed: Vec::new(),
            at_48k: Vec::new(),
        }
    }

    fn push_and_emit(
        &mut self,
        interleaved: &[f32],
        rnnoise_enabled: bool,
        seq_counter: &AtomicU32,
        audio_tx: &mpsc::Sender<AudioPacket>,
    ) {
        let power = interleaved.iter().map(|sample| sample * sample).sum();
        note_level(if self.source_is_loopback { &PLAYED } else { &HEARD }, power, interleaved.len());
        remix_channels(interleaved, self.src_channels, self.dst_channels, &mut self.remixed);
        self.resampler.process(&self.remixed, self.src_rate, RNNOISE_SAMPLE_RATE, self.dst_channels, &mut self.at_48k);
        for frame in self.at_48k.chunks_exact(self.dst_channels) {
            for (queue, sample) in self.channel_queues.iter_mut().zip(frame) {
                queue.push_back(*sample);
            }
        }

        let pkt_frames = if self.dst_channels == 1 {
            PACKET_FRAME_COUNT_MONO
        } else {
            PACKET_FRAME_COUNT_STEREO
        };

        let apply_rnnoise = rnnoise_enabled && !self.source_is_loopback;

        while self
            .channel_queues
            .iter()
            .all(|q| q.len() >= RNNOISE_FRAME_LEN)
        {
            let mut denoised_channels: Vec<Vec<f32>> =
                vec![Vec::with_capacity(RNNOISE_FRAME_LEN); self.dst_channels];

            for (ch, channel_out) in denoised_channels
                .iter_mut()
                .enumerate()
                .take(self.dst_channels)
            {
                for sample_slot in &mut self.in_scratch[..RNNOISE_FRAME_LEN] {
                    let s = self.channel_queues[ch].pop_front().unwrap_or(0.0);
                    *sample_slot = (s * 32767.0).clamp(-32768.0, 32767.0);
                }
                if apply_rnnoise {
                    self.denoisers[ch].process_frame(&mut self.out_scratch, &self.in_scratch);
                    if self.denoised_first[ch] {
                        self.denoised_first[ch] = false;
                        channel_out.resize(RNNOISE_FRAME_LEN, 0.0);
                    } else {
                        for &s in &self.out_scratch {
                            channel_out.push((s / 32767.0).clamp(-1.0, 1.0));
                        }
                    }
                } else {
                    for &s in &self.in_scratch {
                        channel_out.push((s / 32767.0).clamp(-1.0, 1.0));
                    }
                }
            }

            let mut offset = 0;
            while offset + pkt_frames <= RNNOISE_FRAME_LEN {
                let mut interleaved_out = Vec::with_capacity(pkt_frames * self.dst_channels);
                for i in offset..offset + pkt_frames {
                    for ch_vec in &denoised_channels {
                        interleaved_out.push(ch_vec[i]);
                    }
                }
                let mut flags = if self.source_is_loopback {
                    audio_flags::SYSTEM_TRACK
                } else {
                    audio_flags::VOICE_TRACK
                };
                if apply_rnnoise {
                    flags |= audio_flags::DENOISED;
                }
                let seq = seq_counter.fetch_add(1, Ordering::Relaxed);
                let pkt = AudioPacket {
                    header: AudioPacketHeader {
                        codec: AudioCodec::PcmI16 as u8,
                        flags,
                        channels: self.dst_channels as u8,
                        seq,
                        timestamp_us: now_unix_us(),
                    },
                    payload: f32_slice_to_i16_bytes(&interleaved_out),
                };
                let _ = audio_tx.try_send(pkt);
                offset += pkt_frames;
            }
        }
    }
}

/// Takes packets and plays them now and then, for tests elsewhere.
#[cfg(test)]
pub(crate) fn playout_for_test() -> impl FnMut(AudioPacket, u32) {
    let (mut playout, mut block) = (playout::Playout::new(48_000, 2), [0f32; 960]);
    move |packet, turn| {
        playout.push(packet, std::time::Instant::now());
        if turn % 8 == 0 {
            playout.render(&mut block, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packetwise_resampling_is_continuous_and_rate_exact() {
        let mut resampler = CubicResampler::default();
        let tone = |n: f64| (2.0 * std::f64::consts::PI * 1_000.0 * n / 48_000.0).sin() as f32;
        let mut out = Vec::new();
        for packet in 0..200usize {
            let input: Vec<f32> = (0..240)
                .flat_map(|i| [tone((packet * 240 + i) as f64); 2])
                .collect();
            let mut made = Vec::new();
            resampler.process(&input, 48_000, 44_100, 2, &mut made);
            out.extend(made);
        }
        let frames = out.len() / 2;
        // 1 s of input is 44_100 output frames, minus the two held back for the next call.
        assert!((44_096..=44_100).contains(&frames), "got {frames}");
        let step = 48_000.0 / 44_100.0;
        for (k, frame) in out.chunks_exact(2).enumerate() {
            let expected = tone(k as f64 * step);
            assert!((frame[0] - expected).abs() < 0.002, "frame {k}: {} vs {expected}", frame[0]);
        }
    }

}

/// Needs PulseAudio or PipeWire with a tone playing (`--ignored`).
#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore]
fn real_linux_sound_is_captured() {
    use std::time::{Duration, Instant};
    let (tx, mut rx) = mpsc::channel(64);
    let capture = start_host_audio_capture(tx, 128, false, None, None, false, Vec::new()).unwrap();
    let started = Instant::now();
    let (mut first, mut frames, mut peak) = (None, 0, 0);
    // An idle output may need a moment to wake up; after that sound must keep up with time.
    while first.is_none_or(|at: Instant| at.elapsed() < Duration::from_secs(3)) {
        assert!(started.elapsed() < Duration::from_secs(10), "no sound arrived");
        let Ok(packet) = rx.try_recv() else {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        };
        first.get_or_insert_with(Instant::now);
        for sample in packet.payload.chunks_exact(2) {
            peak = peak.max(i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs());
        }
        frames += packet.payload.len() / 4;
    }
    capture.stop();
    println!("first sound after {:?}, {frames} frames in 3 s, peak {peak}", first.unwrap() - started);
    assert!((130_000..160_000).contains(&frames), "{frames} frames in 3 s, expected 144000");
    assert!(peak > 1000, "the tone was not heard");
}
