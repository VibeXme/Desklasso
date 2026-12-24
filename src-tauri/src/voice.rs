//! Voice chat: the microphone as Opus, and one player per person who speaks.
use crate::audio::{AudioCaptureHandle, AudioPlaybackHandle, start_microphone, start_playback, take_levels};
use crate::protocol::{AudioCodec, AudioPacket, AudioPacketHeader, ChannelId, audio_flags};
use crate::social;
use bytes::{BufMut, Bytes, BytesMut};
use opus1::{Application, Bitrate, Channels, OpusDecoder, OpusEncoder, SampleRate};
use std::{
    collections::{HashMap, VecDeque},
    num::NonZeroU32,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FRAME: usize = 960; // 20 ms at 48 kHz
const BITRATE: u32 = 32_000;
/// Noise suppression leaves near silence between words; below this nothing is sent.
const QUIET: f32 = 0.003;
/// Keeps sending this long after the last sound, so word endings are not cut.
const TAIL: Duration = Duration::from_millis(350);
/// Voices cross the internet in 20 ms steps, so they wait a little longer than game sound.
const PREFILL_MS: usize = 40;
/// How often the page hears that someone is speaking.
const SPEAKING_EVERY: Duration = Duration::from_millis(200);

/// Push-to-talk: off, waiting for the key, or the key is down.
static PUSH: AtomicU8 = AtomicU8::new(OPEN);
const OPEN: u8 = 0;
const WAITING: u8 = 1;
const TALKING: u8 = 2;
/// Keeps the end of the last word.
const PUSH_TAIL: Duration = Duration::from_millis(200);

/// With push-to-talk the microphone is only open while the key is down.
#[tauri::command]
pub fn set_push_to_talk(on: bool) {
    PUSH.store(if on { WAITING } else { OPEN }, Ordering::Relaxed);
}

/// The talk key, where the page itself sees it.
#[tauri::command]
pub fn push_to_talk_down(down: bool) {
    talk_key(down);
}

pub fn talk_key(down: bool) {
    let (from, to) = if down { (WAITING, TALKING) } else { (TALKING, WAITING) };
    let _ = PUSH.compare_exchange(from, to, Ordering::Relaxed, Ordering::Relaxed);
}

/// The keys Desklasso hears while a game is in front. False where only the page can listen: on Wayland
/// and phones.
#[tauri::command]
pub async fn set_app_keys(app: tauri::AppHandle, talk: Option<u32>, overlay: bool) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    return crate::input::app_keys::set(&app, talk, overlay).map(|()| true);
    #[cfg(target_os = "linux")]
    return crate::input::app_keys::set(&app, talk, overlay);
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (app, talk, overlay);
        Ok(false)
    }
}

/// How loud each person is here, 1 being as sent. Missing means 1.
type Volumes = Arc<Mutex<HashMap<u8, f32>>>;

/// Voice chats open on this device now, whose sound a host must not send back to its guests.
static CALLS: AtomicU32 = AtomicU32::new(0);

#[cfg(target_os = "linux")]
pub(crate) fn in_call() -> bool {
    CALLS.load(Ordering::Relaxed) > 0
}

impl Drop for Voice {
    fn drop(&mut self) {
        CALLS.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Voice {
    incoming: SyncSender<(u8, AudioPacket)>,
    muted: Arc<AtomicBool>,
    deafened: Arc<AtomicBool>,
    volumes: Volumes,
    /// Dropped with this, which ends the sending thread too.
    _microphone: Option<AudioCaptureHandle>,
}

impl Voice {
    /// Starts listening and talking. The second value says why the microphone is missing.
    /// `speaking` is called with who is heard, `None` being this device.
    pub fn start(
        speaking: impl Fn(Option<u8>) + Send + Clone + 'static,
        send: impl Fn(Bytes) + Send + 'static,
    ) -> (Self, Option<String>) {
        let (incoming, packets) = sync_channel(64);
        let deafened = Arc::<AtomicBool>::default();
        let muted = Arc::<AtomicBool>::default();
        let volumes = Volumes::default();
        let (heard, loudness) = (speaking.clone(), Arc::clone(&volumes));
        let _ = std::thread::Builder::new().name("vmax-voice-out".into()).spawn(move || play(&packets, &loudness, heard));
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (microphone, problem) = match start_microphone(tx) {
            Ok(handle) => {
                let muted = Arc::clone(&muted);
                let _ = std::thread::Builder::new().name("vmax-voice-in".into()).spawn(move || talk(rx, &muted, speaking, send));
                (Some(handle), None)
            }
            Err(error) => (None, Some(error)),
        };
        CALLS.fetch_add(1, Ordering::Relaxed);
        (Self { incoming, muted, deafened, volumes, _microphone: microphone }, problem)
    }

    pub fn set(&self, muted: bool, deafened: bool) {
        self.muted.store(muted || deafened, Ordering::Relaxed);
        self.deafened.store(deafened, Ordering::Relaxed);
    }

    pub fn set_volume(&self, who: u8, percent: u16) {
        if let Ok(mut volumes) = self.volumes.lock() {
            volumes.insert(who, f32::from(percent.min(200)) / 100.0);
        }
    }

    pub fn receive(&self, bytes: &[u8]) {
        if !self.deafened.load(Ordering::Relaxed)
            && let Some(packet) = decode(bytes)
        {
            let _ = self.incoming.try_send(packet);
        }
    }
}

fn encode(packet: &AudioPacket) -> Bytes {
    let audio = packet.encode();
    let mut bytes = BytesMut::with_capacity(4 + audio.len());
    bytes.put_slice(&[ChannelId::Voice as u8, social::HOST, social::EVERYONE, 0]);
    bytes.put_slice(&audio);
    bytes.freeze()
}

fn decode(bytes: &[u8]) -> Option<(u8, AudioPacket)> {
    let [_, from, _, _, audio @ ..] = bytes else { return None };
    let packet = AudioPacket::decode(audio).ok()?;
    (packet.header.codec == AudioCodec::Opus as u8 && packet.header.channels == 1).then_some((*from, packet))
}

/// Whether a frame is worth sending, counting the tail after speech.
#[derive(Default)]
struct Gate(Option<Instant>);

impl Gate {
    fn open(&mut self, samples: &[f32], now: Instant) -> bool {
        let power = samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len().max(1) as f32;
        if power.sqrt() >= QUIET {
            self.0 = Some(now);
        }
        self.0.is_some_and(|last| now.duration_since(last) < TAIL)
    }
}

/// Tells the speaker's own sound, picked up by the microphone, from a person talking.
///
/// How much of it the microphone hears depends on the device, so that is learned: while
/// something plays, the quiet moments between words show the echo alone. With headphones
/// they show almost nothing, and nobody is held back.
/// shortcut: holds echo back, it does not subtract it; a quiet voice under a loud game is cut.
/// Add a real echo canceller if people without headphones complain.
#[derive(Default)]
struct EchoGuard {
    played: VecDeque<f32>,
    shares: VecDeque<f32>,
}

impl EchoGuard {
    /// Sound reaches the microphone this many 20 ms frames after it was played, at most.
    const DELAY: usize = 12;
    /// 5 s of frames.
    const MEMORY: usize = 250;
    const PLAYING: f32 = 0.005;

    fn is_echo(&mut self, played: f32, heard: f32) -> bool {
        self.played.push_back(played);
        if self.played.len() > Self::DELAY {
            self.played.pop_front();
        }
        let played = self.played.iter().copied().fold(0.0, f32::max);
        if played < Self::PLAYING {
            return false;
        }
        self.shares.push_back(heard / played);
        if self.shares.len() > Self::MEMORY {
            self.shares.pop_front();
        }
        let mut sorted: Vec<f32> = self.shares.iter().copied().collect();
        sorted.sort_by(f32::total_cmp);
        heard < sorted[sorted.len() / 10] * played * 4.0
    }
}

fn talk(
    mut microphone: tokio::sync::mpsc::Receiver<AudioPacket>,
    muted: &AtomicBool,
    speaking: impl Fn(Option<u8>),
    send: impl Fn(Bytes),
) {
    let Ok(mut encoder) = OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip) else { return };
    if let Some(rate) = NonZeroU32::new(BITRATE) {
        encoder.set_bitrate(Bitrate::BitsPerSecond(rate));
    }
    // Counts 20 ms steps since 1970. Someone who leaves and comes back then always continues
    // above their old numbers; lower ones would be dropped as late.
    let mut seq = (SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() / 20) as u32;
    let mut samples: Vec<f32> = Vec::with_capacity(FRAME * 2);
    let mut out = [0u8; 1_000];
    let mut gate = Gate::default();
    let mut echo = EchoGuard::default();
    let mut told: Option<Instant> = None;
    let mut pushed: Option<Instant> = None;
    while let Some(packet) = microphone.blocking_recv() {
        let push = PUSH.load(Ordering::Relaxed);
        if push == TALKING {
            pushed = Some(Instant::now());
        }
        let silent = push == WAITING && pushed.is_none_or(|at| at.elapsed() > PUSH_TAIL);
        if silent || muted.load(Ordering::Relaxed) {
            samples.clear();
            gate = Gate::default();
            continue;
        }
        samples.extend(packet.payload.chunks_exact(2).map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32_768.0));
        while samples.len() >= FRAME {
            let frame: Vec<f32> = samples.drain(..FRAME).collect();
            let now = Instant::now();
            let (played, heard) = take_levels();
            let voice: &[f32] = if echo.is_echo(played, heard) { &[] } else { &frame };
            if !gate.open(voice, now) {
                continue;
            }
            let Ok(len) = encoder.encode(&frame, FRAME, &mut out) else { continue };
            seq = seq.wrapping_add(1);
            send(encode(&AudioPacket {
                header: AudioPacketHeader {
                    codec: AudioCodec::Opus as u8,
                    flags: audio_flags::VOICE_TRACK | audio_flags::DENOISED,
                    channels: 1,
                    seq,
                    timestamp_us: packet.header.timestamp_us,
                },
                payload: Bytes::copy_from_slice(&out[..len]),
            }));
            if told.is_none_or(|at| now.duration_since(at) >= SPEAKING_EVERY) {
                told = Some(now);
                speaking(None);
            }
        }
    }
}

struct Speaker {
    decoder: OpusDecoder,
    /// Opened again by the next packet when the output device went away.
    output: Option<AudioPlaybackHandle>,
    retry: Option<Instant>,
    told: Option<Instant>,
}

fn play(packets: &Receiver<(u8, AudioPacket)>, volumes: &Mutex<HashMap<u8, f32>>, speaking: impl Fn(Option<u8>)) {
    let mut speakers: HashMap<u8, Speaker> = HashMap::new();
    while let Ok((from, mut packet)) = packets.recv() {
        let speaker = match speakers.entry(from) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let Ok(decoder) = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono) else { continue };
                entry.insert(Speaker { decoder, output: None, retry: None, told: None })
            }
        };
        let now = Instant::now();
        if speaker.output.as_ref().is_some_and(AudioPlaybackHandle::needs_restart) {
            speaker.output = None;
        }
        if speaker.output.is_none() && speaker.retry.is_none_or(|at| now >= at) {
            speaker.output = start_playback(PREFILL_MS).inspect_err(|error| tracing::warn!(%error, "no sound output for voice")).ok();
            speaker.retry = Some(now + Duration::from_secs(2));
        }
        let mut pcm = [0f32; FRAME * 6]; // the longest Opus packet, 120 ms
        let Ok(len) = speaker.decoder.decode(&packet.payload, FRAME * 6, &mut pcm) else { continue };
        let mut payload = BytesMut::with_capacity(len * 2);
        let volume = volumes.lock().ok().and_then(|volumes| volumes.get(&from).copied()).unwrap_or(1.0);
        for sample in &pcm[..len] {
            payload.put_i16_le((sample * volume * 32_767.0).clamp(-32_768.0, 32_767.0) as i16);
        }
        packet.header.codec = AudioCodec::PcmI16 as u8;
        packet.payload = payload.freeze();
        if let Some(output) = &speaker.output {
            output.push_packet(&packet);
        }
        if speaker.told.is_none_or(|at| now.duration_since(at) >= SPEAKING_EVERY) {
            speaker.told = Some(now);
            speaking(Some(from));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_speech_and_its_tail_are_sent() {
        let mut gate = Gate::default();
        let start = Instant::now();
        assert!(!gate.open(&[0.0; FRAME], start));
        assert!(gate.open(&[0.1; FRAME], start));
        assert!(gate.open(&[0.0; FRAME], start + Duration::from_millis(200)));
        assert!(!gate.open(&[0.0; FRAME], start + Duration::from_millis(400)));
    }

    #[test]
    fn the_speakers_own_sound_is_held_back_and_a_person_is_not() {
        // `share` is how much of the speaker the microphone hears. Returns how much of the
        // echo alone, and of someone talking over it, is taken for echo.
        let held = |share: f32| {
            let mut guard = EchoGuard::default();
            let (mut quiet, mut talking) = ((0, 0), (0, 0));
            for i in 0..1_500 {
                let played = 0.1 + 0.05 * (i as f32 * 0.7).sin();
                let speaks = i % 100 >= 50 && i % 5 != 0;
                let heard = played * share + 0.001 + if speaks { 0.15 } else { 0.0 };
                let echo = guard.is_echo(played, heard);
                if i > 250 {
                    let count = if speaks { &mut talking } else { &mut quiet };
                    count.0 += u32::from(echo);
                    count.1 += 1;
                }
            }
            (quiet.0 * 100 / quiet.1, talking.0 * 100 / talking.1)
        };
        let (echo, voice) = held(0.2);
        assert!(echo >= 95 && voice <= 5, "speaker: {echo}% of echo and {voice}% of speech held back");
        let (_, voice) = held(0.0);
        assert!(voice == 0, "headphones: {voice}% of speech held back");
        assert!(!EchoGuard::default().is_echo(0.0, 0.1), "nothing plays, so nothing echoes");
    }

    #[test]
    fn a_spoken_tone_reaches_the_other_side() {
        let (mic, rx) = tokio::sync::mpsc::channel(16);
        for block in 0..8 {
            let mut payload = BytesMut::new();
            for i in 0..480 {
                let t = (block * 480 + i) as f32 / 48_000.0;
                payload.put_i16_le(((t * 440.0 * std::f32::consts::TAU).sin() * 12_000.0) as i16);
            }
            let header = AudioPacketHeader { codec: AudioCodec::PcmI16 as u8, flags: 0, channels: 1, seq: block, timestamp_us: 0 };
            mic.try_send(AudioPacket { header, payload: payload.freeze() }).unwrap();
        }
        drop(mic);
        let sent = std::sync::Mutex::new(Vec::new());
        talk(rx, &AtomicBool::new(false), |_| {}, |bytes| sent.lock().unwrap().push(bytes));
        let sent = sent.into_inner().unwrap();
        assert_eq!(sent.len(), 4, "80 ms is four packets");
        let mut decoder = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap();
        let mut loudest = 0f32;
        for bytes in &sent {
            let (from, packet) = decode(&social::stamp(bytes, 3)).unwrap();
            assert_eq!(from, 3);
            let mut pcm = [0f32; FRAME];
            assert_eq!(decoder.decode(&packet.payload, FRAME, &mut pcm).unwrap(), FRAME);
            loudest = pcm.iter().fold(loudest, |max, sample| max.max(sample.abs()));
        }
        assert!(loudest > 0.1, "only {loudest}");
        assert!(decode(b"\x09\x00").is_none());
    }
}
