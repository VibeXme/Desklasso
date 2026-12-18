//! Voice chat: the microphone as Opus, and one player per person who speaks.
use crate::audio::{AudioCaptureHandle, AudioPlaybackHandle, start_microphone, start_playback};
use crate::protocol::{AudioCodec, AudioPacket, AudioPacketHeader, ChannelId, audio_flags};
use crate::social;
use bytes::{BufMut, Bytes, BytesMut};
use opus1::{Application, Bitrate, Channels, OpusDecoder, OpusEncoder, SampleRate};
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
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

pub struct Voice {
    incoming: SyncSender<(u8, AudioPacket)>,
    muted: Arc<AtomicBool>,
    deafened: Arc<AtomicBool>,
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
        let heard = speaking.clone();
        let _ = std::thread::Builder::new().name("vmax-voice-out".into()).spawn(move || play(&packets, heard));
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (microphone, problem) = match start_microphone(tx) {
            Ok(handle) => {
                let muted = Arc::clone(&muted);
                let _ = std::thread::Builder::new().name("vmax-voice-in".into()).spawn(move || talk(rx, &muted, speaking, send));
                (Some(handle), None)
            }
            Err(error) => (None, Some(error)),
        };
        (Self { incoming, muted, deafened, _microphone: microphone }, problem)
    }

    pub fn set(&self, muted: bool, deafened: bool) {
        self.muted.store(muted || deafened, Ordering::Relaxed);
        self.deafened.store(deafened, Ordering::Relaxed);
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
    let mut told: Option<Instant> = None;
    while let Some(packet) = microphone.blocking_recv() {
        if muted.load(Ordering::Relaxed) {
            samples.clear();
            gate = Gate::default();
            continue;
        }
        samples.extend(packet.payload.chunks_exact(2).map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32_768.0));
        while samples.len() >= FRAME {
            let frame: Vec<f32> = samples.drain(..FRAME).collect();
            let now = Instant::now();
            if !gate.open(&frame, now) {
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

fn play(packets: &Receiver<(u8, AudioPacket)>, speaking: impl Fn(Option<u8>)) {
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
        for sample in &pcm[..len] {
            payload.put_i16_le((sample * 32_767.0).clamp(-32_768.0, 32_767.0) as i16);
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
