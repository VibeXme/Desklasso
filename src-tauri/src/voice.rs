//! Voice chat: the microphone as Opus, and one player per person who speaks.
use crate::audio::{Arrivals, AudioCaptureHandle, AudioPlaybackHandle, start_microphone, start_voice_playback, take_levels};
use crate::protocol::{AudioCodec, AudioPacket, AudioPacketHeader, ChannelId, audio_flags};
use crate::social;
use crate::voice_dsp::{self, BLOCK, MicChain, OPTIONS, Options};
use bytes::{BufMut, Bytes, BytesMut};
use opus1::{Application, Bitrate, Channels, InbandFec, OpusEncoder, SampleRate};
use std::{
    collections::{HashMap, VecDeque},
    num::NonZeroU32,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FRAME: usize = 960; // 20 ms at 48 kHz
/// Keeps sending this long after the last sound, so word endings are not cut.
const TAIL: Duration = Duration::from_millis(350);
/// This many frames from before are sent along when someone starts to speak.
const LEAD_IN: usize = 2;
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
/// How each person's voice arrives.
type Reports = Arc<Mutex<HashMap<u8, Arc<Arrivals>>>>;

/// Percent of packets lost on the way to whoever hears this device worst, and `UNKNOWN` until that is measured.
static LOSS: AtomicU8 = AtomicU8::new(UNKNOWN);
const UNKNOWN: u8 = u8::MAX;

pub fn set_loss(percent: Option<u8>) {
    LOSS.store(percent.unwrap_or(UNKNOWN), Ordering::Relaxed);
}

/// Whether packets carry a rough copy of the one before. That costs clarity: Opus then has to use its
/// narrower mode, which blurs what is above 4 kHz about three times as much at 96 kbps. So only
/// where it helps more than it harms.
/// shortcut: a stream's own voice chat does not measure loss, so it always carries copies; measure it at its host if that is heard.
fn wants_copies(loss: u8, now: bool) -> bool {
    loss >= if now { 2 } else { 4 }
}

/// Voice bytes that left the encoder since the last look.
static SENT: AtomicU64 = AtomicU64::new(0);

pub fn take_sent_bytes() -> u64 {
    SENT.swap(0, Ordering::Relaxed)
}

/// One person's connection as this device hears it, since the last look.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Heard {
    pub jitter_ms: f32,
    pub loss_pct: f32,
}

/// Voice chats open on this device now, whose sound a host must not send back to its guests.
static CALLS: AtomicU32 = AtomicU32::new(0);

#[cfg(target_os = "linux")]
pub(crate) fn in_call() -> bool {
    CALLS.load(Ordering::Relaxed) > 0
}

impl Drop for Voice {
    fn drop(&mut self) {
        let last = CALLS.fetch_sub(1, Ordering::Relaxed) == 1;
        #[cfg(target_os = "android")]
        if last {
            crate::phone::talking(false);
        }
        #[cfg(not(target_os = "android"))]
        let _ = last;
    }
}

pub struct Voice {
    /// A packet of someone's voice, or `None` once they left.
    incoming: SyncSender<(u8, Option<AudioPacket>)>,
    muted: Arc<AtomicBool>,
    deafened: Arc<AtomicBool>,
    volumes: Volumes,
    reports: Reports,
    /// Dropped with this, which ends the sending thread too.
    _microphone: Option<AudioCaptureHandle>,
    _speaker: Option<AudioCaptureHandle>,
}

impl Voice {
    /// Starts listening and talking. The second value says why the microphone is missing.
    /// `speaking` is called with who is heard, `None` being this device.
    pub fn start(
        speaking: impl Fn(Option<u8>) + Send + Clone + 'static,
        send: impl Fn(Bytes) + Send + 'static,
    ) -> (Self, Option<String>) {
        // Before the microphone opens, while the app is certainly in front.
        #[cfg(target_os = "android")]
        crate::phone::talking(true);
        let (incoming, packets) = sync_channel(64);
        let deafened = Arc::<AtomicBool>::default();
        let muted = Arc::<AtomicBool>::default();
        let volumes = Volumes::default();
        let reports = Reports::default();
        let (heard, loudness, told) = (speaking.clone(), Arc::clone(&volumes), Arc::clone(&reports));
        let _ = std::thread::Builder::new().name("vmax-voice-out".into()).spawn(move || play(&packets, &loudness, &told, heard));
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        // Phones cancel the echo themselves, and give nobody their speaker's sound.
        #[cfg(target_os = "android")]
        let (speaker, played) = (None, None);
        #[cfg(not(target_os = "android"))]
        let (speaker, played) = {
            let (tx, rx) = tokio::sync::mpsc::channel(16);
            match crate::audio::start_speaker_reference(tx) {
                Ok(handle) => (Some(handle), Some(rx)),
                Err(error) => {
                    tracing::warn!(%error, "voice chat can't hear this device's own sound");
                    (None, None)
                }
            }
        };
        let (microphone, problem) = match start_microphone(tx) {
            Ok(handle) => {
                let muted = Arc::clone(&muted);
                let _ = std::thread::Builder::new().name("vmax-voice-in".into()).spawn(move || {
                    crate::transport::raise_thread_priority();
                    talk(rx, played, &OPTIONS, &muted, speaking, send);
                });
                (Some(handle), None)
            }
            Err(error) => (None, Some(error)),
        };
        CALLS.fetch_add(1, Ordering::Relaxed);
        (Self { incoming, muted, deafened, volumes, reports, _microphone: microphone, _speaker: speaker }, problem)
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
            && let Some((from, packet)) = decode(bytes)
        {
            let _ = self.incoming.try_send((from, Some(packet)));
        }
    }

    /// Closes the player of someone who left.
    pub fn forget(&self, who: u8) {
        if let Ok(mut volumes) = self.volumes.lock() {
            volumes.remove(&who);
        }
        let _ = self.incoming.try_send((who, None));
    }

    /// How everyone's voice arrived since the last call.
    pub fn heard(&self) -> HashMap<u8, Heard> {
        let Ok(reports) = self.reports.lock() else { return HashMap::new() };
        reports
            .iter()
            .map(|(who, arrivals)| {
                let (played, lost) = (arrivals.played.swap(0, Ordering::Relaxed), arrivals.lost.swap(0, Ordering::Relaxed));
                let loss_pct = lost as f32 * 100.0 / (played + lost).max(1) as f32;
                (*who, Heard { jitter_ms: arrivals.jitter_us.load(Ordering::Relaxed) as f32 / 1_000.0, loss_pct })
            })
            .collect()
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
    fn open(&mut self, speech: bool, now: Instant) -> bool {
        if speech {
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
/// Only for a device whose own sound can't be recorded, which the echo canceller needs: a phone,
/// or a computer where opening it failed.
/// shortcut: holds echo back, it does not subtract it; a quiet voice under a loud game is cut.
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

fn block_of(packet: &AudioPacket) -> Option<[f32; BLOCK]> {
    let (pairs, rest) = packet.payload.as_chunks::<2>();
    let pairs: &[[u8; 2]; BLOCK] = pairs.try_into().ok()?;
    rest.is_empty().then(|| pairs.map(|pair| f32::from(i16::from_le_bytes(pair)) / 32_768.0))
}

fn talk(
    mut microphone: tokio::sync::mpsc::Receiver<AudioPacket>,
    mut speaker: Option<tokio::sync::mpsc::Receiver<AudioPacket>>,
    options: &Options,
    muted: &AtomicBool,
    speaking: impl Fn(Option<u8>),
    send: impl Fn(Bytes),
) {
    let Ok(mut encoder) = OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip) else { return };
    let mut bitrate = 0;
    // No DTX: it forces the narrower mode too, and the gate below already stops sending.
    let _ = encoder.set_packet_loss_perc(10);
    let mut copies = false;
    // What the microphone heard just before someone counts as speaking: a soft "h" or "s".
    let mut before: VecDeque<Vec<f32>> = VecDeque::with_capacity(LEAD_IN + 1);
    // Counts 20 ms steps since 1970. Someone who leaves and comes back then always continues
    // above their old numbers; lower ones would be dropped as late.
    let mut seq = (SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() / 20) as u32;
    let mut samples: Vec<f32> = Vec::with_capacity(FRAME * 2);
    let mut speech = false;
    let mut out = [0u8; 1_000];
    let mut chain = MicChain::new(options);
    let mut gate = Gate::default();
    let mut echo = EchoGuard::default();
    let mut told: Option<Instant> = None;
    let mut pushed: Option<Instant> = None;
    while let Some(packet) = microphone.blocking_recv() {
        while let Some(played) = speaker.as_mut().and_then(|speaker| speaker.try_recv().ok()) {
            if let Some(block) = block_of(&played) {
                chain.played(&block);
            }
        }
        let push = PUSH.load(Ordering::Relaxed);
        if push == TALKING {
            pushed = Some(Instant::now());
        }
        let silent = push == WAITING && pushed.is_none_or(|at| at.elapsed() > PUSH_TAIL);
        if silent || muted.load(Ordering::Relaxed) {
            samples.clear();
            before.clear();
            speech = false;
            gate = Gate::default();
            continue;
        }
        let Some(mut block) = block_of(&packet) else { continue };
        let (chance, loudness) = chain.process(&mut block, options);
        // Holding the key is already saying so.
        speech |= push != OPEN || options.is_speech(chance, loudness);
        samples.extend(block);
        while samples.len() >= FRAME {
            let frame: Vec<f32> = samples.drain(..FRAME).collect();
            let now = Instant::now();
            let said = std::mem::take(&mut speech);
            let (played, heard) = take_levels();
            let echoes = speaker.is_none() && options.echo.load(Ordering::Relaxed) && echo.is_echo(played, heard);
            before.push_back(frame);
            if !gate.open(said && !echoes, now) {
                if before.len() > LEAD_IN {
                    before.pop_front();
                }
                continue;
            }
            let wanted = wants_copies(LOSS.load(Ordering::Relaxed), copies);
            if wanted != copies {
                copies = wanted;
                encoder.set_inband_fec(if copies { InbandFec::On } else { InbandFec::Off });
            }
            let wanted = options.bitrate.load(Ordering::Relaxed);
            if wanted != bitrate && let Some(rate) = NonZeroU32::new(wanted) {
                bitrate = wanted;
                encoder.set_bitrate(Bitrate::BitsPerSecond(rate));
            }
            while let Some(frame) = before.pop_front() {
                let Ok(len) = encoder.encode(&frame, FRAME, &mut out) else { continue };
                SENT.fetch_add(len as u64, Ordering::Relaxed);
                seq = seq.wrapping_add(1);
                let early = before.len() as u64;
                send(encode(&AudioPacket {
                    header: AudioPacketHeader {
                        codec: AudioCodec::Opus as u8,
                        flags: audio_flags::VOICE_TRACK | audio_flags::DENOISED | if early > 0 { audio_flags::LEAD_IN } else { 0 },
                        channels: 1,
                        seq,
                        timestamp_us: packet.header.timestamp_us.saturating_sub(early * 20_000),
                    },
                    payload: Bytes::copy_from_slice(&out[..len]),
                }));
            }
            if told.is_none_or(|at| now.duration_since(at) >= SPEAKING_EVERY) {
                told = Some(now);
                speaking(None);
            }
        }
    }
}

#[derive(Default)]
struct Speaker {
    /// Opened again by the next packet when the output device went away.
    output: Option<AudioPlaybackHandle>,
    retry: Option<Instant>,
    told: Option<Instant>,
}

fn play(
    packets: &Receiver<(u8, Option<AudioPacket>)>,
    volumes: &Mutex<HashMap<u8, f32>>,
    reports: &Mutex<HashMap<u8, Arc<Arrivals>>>,
    speaking: impl Fn(Option<u8>),
) {
    let mut speakers: HashMap<u8, Speaker> = HashMap::new();
    while let Ok((from, packet)) = packets.recv() {
        let Some(packet) = packet else {
            speakers.remove(&from);
            if let Ok(mut reports) = reports.lock() {
                reports.remove(&from);
            }
            continue;
        };
        let speaker = speakers.entry(from).or_default();
        let now = Instant::now();
        if speaker.output.as_ref().is_some_and(AudioPlaybackHandle::needs_restart) {
            speaker.output = None;
        }
        if speaker.output.is_none() && speaker.retry.is_none_or(|at| now >= at) {
            let arrivals = reports.lock().map(|mut reports| Arc::clone(reports.entry(from).or_default())).unwrap_or_default();
            speaker.output = start_voice_playback(arrivals).inspect_err(|error| tracing::warn!(%error, "no sound output for voice")).ok();
            speaker.retry = Some(now + Duration::from_secs(2));
        }
        let volume = volumes.lock().ok().and_then(|volumes| volumes.get(&from).copied()).unwrap_or(1.0);
        if let Some(output) = &speaker.output {
            output.set_volume(volume);
            output.push_packet(&packet);
            if volume > 0.0 {
                voice_dsp::heard_someone();
            }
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
    use opus1::OpusDecoder;

    #[test]
    fn only_speech_and_its_tail_are_sent() {
        let mut gate = Gate::default();
        let start = Instant::now();
        assert!(!gate.open(false, start));
        assert!(gate.open(true, start));
        assert!(gate.open(false, start + Duration::from_millis(200)));
        assert!(!gate.open(false, start + Duration::from_millis(400)));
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
    fn copies_are_only_sent_where_packets_get_lost() {
        assert!(!wants_copies(0, true) && !wants_copies(3, false));
        assert!(wants_copies(4, false) && wants_copies(3, true));
        assert!(wants_copies(UNKNOWN, false));
    }

    #[test]
    fn the_start_of_a_word_is_sent_too() {
        let (mic, rx) = tokio::sync::mpsc::channel(32);
        // 160 ms too quiet to count, then 40 ms of a tone.
        for block in 0..20u32 {
            let loudness = if block < 16 { 60.0 } else { 12_000.0 };
            let mut payload = BytesMut::new();
            for i in 0..480 {
                let t = (block * 480 + i) as f32 / 48_000.0;
                payload.put_i16_le(((t * 440.0 * std::f32::consts::TAU).sin() * loudness) as i16);
            }
            let header = AudioPacketHeader { codec: AudioCodec::PcmI16 as u8, flags: 0, channels: 1, seq: block, timestamp_us: 1_000_000 + u64::from(block) * 10_000 };
            mic.try_send(AudioPacket { header, payload: payload.freeze() }).unwrap();
        }
        drop(mic);
        let options = Options::new();
        options.noise.store(false, Ordering::Relaxed);
        options.gain.store(false, Ordering::Relaxed);
        options.threshold.store(0.05f32.to_bits(), Ordering::Relaxed);
        let sent = std::sync::Mutex::new(Vec::new());
        talk(rx, None, &options, &AtomicBool::new(false), |_| {}, |bytes| sent.lock().unwrap().push(decode(&bytes).unwrap().1.header));
        let sent = sent.into_inner().unwrap();
        let early: Vec<bool> = sent.iter().map(|header| header.flags & audio_flags::LEAD_IN != 0).collect();
        assert_eq!(early, [true, true, false, false]);
        assert!(sent.windows(2).all(|pair| pair[1].seq == pair[0].seq + 1 && pair[1].timestamp_us == pair[0].timestamp_us + 20_000));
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
        // A tone is no speech, and noise removal takes it away.
        let options = Options::new();
        options.noise.store(false, Ordering::Relaxed);
        options.threshold.store(0.01f32.to_bits(), Ordering::Relaxed);
        talk(rx, None, &options, &AtomicBool::new(false), |_| {}, |bytes| sent.lock().unwrap().push(bytes));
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
