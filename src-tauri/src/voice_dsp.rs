//! What happens to the microphone before it is sent, and how far game sound steps back for a voice.
//!
//! The order matters: rumble goes first, then the echo, then noise, and only what is left is made
//! louder. All of it runs on the voice thread, never in the sound card's own callback.
use nnnoiseless::DenoiseState;
use serde::Deserialize;
use sonora::{
    AudioProcessing, Config, StreamConfig,
    config::{AdaptiveDigital, EchoCanceller, GainController2, HighPassFilter, MaxProcessingRate, Pipeline},
};
use std::{
    sync::{
        LazyLock,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
    },
    time::Instant,
};

/// 10 ms at 48 kHz.
pub const BLOCK: usize = DenoiseState::FRAME_SIZE;
/// RNNoise is this sure that someone speaks.
const SPEECH: f32 = 0.5;
/// Even speech this quiet is somebody in the next room.
const LEAST_SPEECH: f32 = 0.001;

/// The voice settings, read by the voice threads while they run.
pub struct Options {
    pub echo: AtomicBool,
    pub noise: AtomicBool,
    pub gain: AtomicBool,
    /// RMS as `f32` bits; 0 lets Desklasso tell speech from everything else.
    pub threshold: AtomicU32,
    pub bitrate: AtomicU32,
}

impl Options {
    pub const fn new() -> Self {
        Self {
            echo: AtomicBool::new(true),
            noise: AtomicBool::new(true),
            gain: AtomicBool::new(true),
            threshold: AtomicU32::new(0),
            bitrate: AtomicU32::new(64_000),
        }
    }

    /// Whether a block with this chance of speech and this loudness is someone talking.
    pub fn is_speech(&self, chance: f32, loudness: f32) -> bool {
        let threshold = f32::from_bits(self.threshold.load(Ordering::Relaxed));
        if threshold > 0.0 { loudness >= threshold } else { chance >= SPEECH && loudness >= LEAST_SPEECH }
    }
}

pub static OPTIONS: Options = Options::new();
/// How much quieter the stream's sound gets while someone talks, in percent. 0 is off.
static DUCK: AtomicU8 = AtomicU8::new(70);

#[derive(Debug, Deserialize)]
pub struct VoiceOptions {
    echo: bool,
    noise: bool,
    gain: bool,
    /// In dB below full scale; `None` is automatic.
    threshold_db: Option<f32>,
    kbps: u32,
    duck: u8,
}

#[tauri::command]
pub fn set_voice_options(options: VoiceOptions) {
    OPTIONS.echo.store(options.echo, Ordering::Relaxed);
    OPTIONS.noise.store(options.noise, Ordering::Relaxed);
    OPTIONS.gain.store(options.gain, Ordering::Relaxed);
    let threshold = options.threshold_db.filter(|db| db.is_finite()).map_or(0.0, |db| 10f32.powf(db.clamp(-80.0, 0.0) / 20.0));
    OPTIONS.threshold.store(threshold.to_bits(), Ordering::Relaxed);
    OPTIONS.bitrate.store(options.kbps.clamp(16, 128) * 1_000, Ordering::Relaxed);
    DUCK.store(options.duck.min(95), Ordering::Relaxed);
}

/// The microphone's loudness after noise was removed, as RMS `f32` bits, for the level meter.
static LEVEL: AtomicU32 = AtomicU32::new(0);

/// In dB below full scale.
#[tauri::command]
pub fn voice_level() -> f32 {
    20.0 * f32::from_bits(LEVEL.swap(0, Ordering::Relaxed)).max(1e-4).log10()
}

pub struct MicChain {
    /// Rumble and echo.
    clean: AudioProcessing,
    echo: bool,
    denoise: Box<DenoiseState<'static>>,
    /// An even loudness, and a soft limit at the top.
    level: AudioProcessing,
    gain: bool,
}

fn processor(config: Config) -> AudioProcessing {
    let mono = StreamConfig::new(48_000, 1);
    AudioProcessing::builder().config(config).capture_config(mono).render_config(mono).build()
}

fn full_band() -> Pipeline {
    Pipeline { maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz, ..Pipeline::default() }
}

fn clean_config(echo: bool) -> Config {
    Config {
        pipeline: full_band(),
        high_pass_filter: Some(HighPassFilter::default()),
        echo_canceller: echo.then(EchoCanceller::default),
        ..Config::default()
    }
}

fn level_config(gain: bool) -> Config {
    // Less than the library's own 50 dB, which makes a quiet room loud.
    let adaptive = AdaptiveDigital { max_gain_db: 30.0, initial_gain_db: 6.0, ..AdaptiveDigital::default() };
    Config {
        pipeline: full_band(),
        gain_controller2: Some(GainController2 { adaptive_digital: gain.then_some(adaptive), ..GainController2::default() }),
        ..Config::default()
    }
}

impl MicChain {
    pub fn new(options: &Options) -> Self {
        let (echo, gain) = (options.echo.load(Ordering::Relaxed), options.gain.load(Ordering::Relaxed));
        Self { clean: processor(clean_config(echo)), echo, denoise: DenoiseState::new(), level: processor(level_config(gain)), gain }
    }

    /// 10 ms of what this device plays, which the microphone may hear a moment later.
    pub fn played(&mut self, block: &[f32]) {
        if self.echo && block.len() == BLOCK {
            let mut unused = [0.0; BLOCK];
            let _ = self.clean.process_render_f32(&[block], &mut [&mut unused]);
        }
    }

    /// Cleans 10 ms in place. Returns the chance that it is speech, and its loudness before it
    /// was evened out.
    pub fn process(&mut self, block: &mut [f32; BLOCK], options: &Options) -> (f32, f32) {
        let (echo, gain) = (options.echo.load(Ordering::Relaxed), options.gain.load(Ordering::Relaxed));
        if echo != self.echo {
            self.echo = echo;
            self.clean.apply_config(clean_config(echo));
        }
        if gain != self.gain {
            self.gain = gain;
            self.level.apply_config(level_config(gain));
        }
        let mut cleaned = [0.0; BLOCK];
        if self.clean.process_capture_f32(&[&block[..]], &mut [&mut cleaned]).is_err() {
            cleaned = *block;
        }
        let loud = cleaned.map(|sample| (sample * 32_767.0).clamp(-32_768.0, 32_767.0));
        let mut quiet = [0.0; BLOCK];
        let chance = self.denoise.process_frame(&mut quiet, &loud);
        if options.noise.load(Ordering::Relaxed) {
            cleaned = quiet.map(|sample| (sample / 32_767.0).clamp(-1.0, 1.0));
        }
        let loudness = (cleaned.iter().map(|sample| sample * sample).sum::<f32>() / BLOCK as f32).sqrt();
        LEVEL.fetch_max(loudness.to_bits(), Ordering::Relaxed);
        if self.level.process_capture_f32(&[&cleaned], &mut [&mut block[..]]).is_err() {
            *block = cleaned;
        }
        (chance, loudness)
    }
}

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
/// When someone else was last heard, in ms since [`START`], and 0 before that.
static HEARD_AT: AtomicU64 = AtomicU64::new(0);
/// Between words the game stays quiet this long.
const HOLD_MS: u64 = 300;

fn now_ms() -> u64 {
    START.elapsed().as_millis() as u64 + 1
}

/// Someone else's voice arrived, so game sound steps back.
pub fn heard_someone() {
    HEARD_AT.store(now_ms(), Ordering::Relaxed);
}

pub fn ducking() -> bool {
    let at = HEARD_AT.load(Ordering::Relaxed);
    at != 0 && now_ms().saturating_sub(at) < HOLD_MS && DUCK.load(Ordering::Relaxed) > 0
}

/// Where the stream's loudness is heading, 1 being as sent.
pub fn duck_target() -> f32 {
    if ducking() { 1.0 - f32::from(DUCK.load(Ordering::Relaxed)) / 100.0 } else { 1.0 }
}

/// Moves the stream's loudness without a click: about 35 ms down, 400 ms back up.
pub struct Ducker {
    gain: f32,
    down: f32,
    up: f32,
}

impl Ducker {
    pub fn new(rate: u32) -> Self {
        let step = |seconds: f32| 1.0 - (-1.0 / (rate as f32 * seconds)).exp();
        Self { gain: 1.0, down: step(0.012), up: step(0.13) }
    }

    /// The loudness of the next frame.
    pub fn next(&mut self, target: f32) -> f32 {
        self.gain += (target - self.gain) * if target < self.gain { self.down } else { self.up };
        self.gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something like a voice: a buzz whose loudness and pitch move.
    fn voice(n: usize) -> f32 {
        let t = n as f32 / 48_000.0;
        let pitch = 140.0 + 25.0 * (t * 5.0).sin();
        let words = (t * 3.0 * std::f32::consts::TAU).sin().max(0.0);
        (1..12).map(|k| (t * pitch * k as f32 * std::f32::consts::TAU).sin() / k as f32).sum::<f32>() * 0.12 * words
    }

    fn power(samples: &[f32]) -> f32 {
        samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32
    }

    #[test]
    fn the_speakers_own_sound_is_taken_out() {
        let options = Options::new();
        options.noise.store(false, Ordering::Relaxed);
        options.gain.store(false, Ordering::Relaxed);
        let left = |echo: bool| {
            options.echo.store(echo, Ordering::Relaxed);
            let mut chain = MicChain::new(&options);
            let mut kept = Vec::new();
            // The microphone hears the speaker 30 ms later, at a third of its loudness.
            for block in 0..600usize {
                let at = |i: usize| block * BLOCK + i;
                chain.played(&std::array::from_fn::<f32, BLOCK, _>(|i| voice(at(i))));
                let mut heard: [f32; BLOCK] = std::array::from_fn(|i| at(i).checked_sub(1_440).map_or(0.0, voice) * 0.33);
                chain.process(&mut heard, &options);
                if block >= 300 {
                    kept.extend(heard);
                }
            }
            power(&kept)
        };
        let (with, without) = (left(true), left(false));
        assert!(with * 30.0 < without, "echo only fell from {without} to {with}");
    }

    #[test]
    fn a_quiet_voice_gets_louder_and_a_loud_one_never_clips() {
        let options = Options::new();
        options.noise.store(false, Ordering::Relaxed);
        let run = |loudness: f32| {
            let mut chain = MicChain::new(&options);
            let mut last = Vec::new();
            for block in 0..500usize {
                let mut heard: [f32; BLOCK] = std::array::from_fn(|i| (voice(block * BLOCK + i) * loudness).clamp(-1.0, 1.0));
                chain.process(&mut heard, &options);
                if block >= 400 {
                    last.extend(heard);
                }
            }
            last
        };
        let quiet = run(0.1);
        let sent: Vec<f32> = (400 * BLOCK..500 * BLOCK).map(|n| voice(n) * 0.1).collect();
        assert!(power(&quiet) > power(&sent) * 1.5, "{} against {}", power(&quiet), power(&sent));
        assert!(run(8.0).iter().all(|sample| sample.abs() <= 1.0));
    }

    #[test]
    fn speech_is_told_by_chance_or_by_the_chosen_loudness() {
        let options = Options::new();
        assert!(options.is_speech(0.9, 0.05));
        assert!(!options.is_speech(0.1, 0.5), "a loud fan is no speech");
        options.threshold.store(0.1f32.to_bits(), Ordering::Relaxed);
        assert!(options.is_speech(0.1, 0.5));
        assert!(!options.is_speech(0.9, 0.05));
    }

    #[test]
    fn game_sound_steps_back_quickly_and_returns_slowly() {
        let mut duck = Ducker::new(48_000);
        let mut after = |ms: usize, target: f32| (0..48 * ms).map(|_| duck.next(target)).last().unwrap();
        let down = after(40, 0.3);
        assert!(down < 0.34, "{down} after 40 ms");
        assert!(after(50, 1.0) < 0.6, "no jump back");
        assert!(after(550, 1.0) > 0.98);
    }
}
