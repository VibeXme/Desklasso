//! The short sounds of a voice chat. They are made here, so there are no files to ship, and they
//! play on the speaker picked in Desklasso.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// When it starts and how long it rings in ms, and its pitch in Hz.
type Note = (u32, u32, f32);

const LOUDNESS: f32 = 0.13;
/// Louder than the rest: it has to reach someone who is not looking.
const RING_LOUDNESS: f32 = 0.24;
/// Nobody answers after this long.
const RING_FOR: Duration = Duration::from_secs(30);
/// Someone who clicks very fast does not get a wall of sound.
const MOST_AT_ONCE: u32 = 4;
static PLAYING: AtomicU32 = AtomicU32::new(0);
/// Counts up with every ring and every stop, so an older ring knows it is over.
static RING: AtomicU32 = AtomicU32::new(0);

fn notes(name: &str) -> Option<&'static [Note]> {
    Some(match name {
        "join" => &[(0, 200, 587.33), (90, 360, 880.0)],
        "leave" => &[(0, 200, 783.99), (90, 360, 523.25)],
        "mute" => &[(0, 110, 440.0), (70, 180, 329.63)],
        "unmute" => &[(0, 110, 329.63), (70, 180, 493.88)],
        "deafen" => &[(0, 110, 523.25), (65, 110, 392.0), (130, 240, 261.63)],
        "undeafen" => &[(0, 110, 261.63), (65, 110, 392.0), (130, 240, 523.25)],
        "live" => &[(0, 160, 659.26), (80, 160, 830.61), (160, 400, 987.77)],
        "live-off" => &[(0, 160, 987.77), (80, 160, 830.61), (160, 400, 659.26)],
        _ => return None,
    })
}

/// One round of a ring and how long it takes with the pause after it, in ms.
fn ring(name: &str) -> Option<(&'static [Note], u32)> {
    Some(match name {
        // Someone calls this device: a rising phrase and its answer, over a low note.
        "incoming" => (&[
            (0, 900, 261.63), (0, 420, 523.25), (180, 420, 659.26), (360, 420, 783.99), (540, 800, 1046.5),
            (1080, 900, 220.0), (1080, 420, 880.0), (1260, 420, 783.99), (1440, 1000, 659.26),
        ], 3_200),
        // This device calls someone: two quiet low tones.
        "outgoing" => (&[(0, 700, 392.0), (0, 700, 493.88), (420, 900, 392.0), (420, 900, 493.88)], 3_000),
        _ => return None,
    })
}

/// A soft bell for every note.
fn render(notes: &[Note], loudness: f32, rate: u32) -> Vec<f32> {
    let frames = |ms: u32| (u64::from(ms) * u64::from(rate) / 1_000) as usize;
    let mut out = vec![0.0; notes.iter().map(|(at, length, _)| frames(at + length)).max().unwrap_or(0)];
    for &(at, length, pitch) in notes {
        let length_s = length as f32 / 1_000.0;
        for (index, sample) in out[frames(at)..frames(at + length)].iter_mut().enumerate() {
            let t = index as f32 / rate as f32;
            let edges = (t / 0.006).min(1.0) * ((length_s - t) / 0.02).clamp(0.0, 1.0);
            let fade = (-t / (length_s * 0.35)).exp();
            let wave = (TAU * pitch * t).sin() + 0.3 * fade * (TAU * 2.0 * pitch * t).sin();
            *sample += loudness * edges * fade * wave;
        }
    }
    out
}

/// Returns at once; the sound plays on a thread of its own.
#[tauri::command]
pub fn play_call_sound(name: &str) {
    let Some(notes) = notes(name) else { return };
    if PLAYING.fetch_add(1, Ordering::AcqRel) >= MOST_AT_ONCE {
        PLAYING.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    let started = std::thread::Builder::new().name("desklasso-call-sound".into()).spawn(move || {
        if let Err(error) = crate::audio::play_sound(|rate| render(notes, LOUDNESS, rate), None) {
            tracing::debug!(%error, "call sound not played");
        }
        PLAYING.fetch_sub(1, Ordering::AcqRel);
    });
    if started.is_err() {
        PLAYING.fetch_sub(1, Ordering::AcqRel);
    }
}

fn render_ring(name: &str, rate: u32) -> Option<Vec<f32>> {
    let (notes, round) = ring(name)?;
    let mut sound = render(notes, if name == "incoming" { RING_LOUDNESS } else { LOUDNESS }, rate);
    sound.resize((u64::from(round) * u64::from(rate) / 1_000) as usize, 0.0);
    Some(sound)
}

/// Rings until this is called again: with another name for another ring, or with none for silence.
#[tauri::command]
pub fn ring_call(name: Option<String>) {
    let mine = RING.fetch_add(1, Ordering::AcqRel) + 1;
    let Some(name) = name.filter(|name| ring(name).is_some()) else { return };
    let started = std::thread::Builder::new().name("desklasso-ring".into()).spawn(move || {
        let until = Instant::now() + RING_FOR;
        let wanted = || RING.load(Ordering::Acquire) == mine && Instant::now() < until;
        if let Err(error) = crate::audio::play_sound(|rate| render_ring(&name, rate).unwrap_or_default(), Some(&wanted)) {
            tracing::warn!(%error, "the call does not ring");
        }
    });
    if let Err(error) = started {
        tracing::warn!(%error, "the call does not ring");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_call_sound_is_short_soft_and_ends_in_silence() {
        for name in ["join", "leave", "mute", "unmute", "deafen", "undeafen", "live", "live-off"] {
            for rate in [16_000, 44_100, 48_000, 192_000] {
                let sound = render(notes(name).unwrap(), LOUDNESS, rate);
                let peak = sound.iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
                assert!((0.05..0.4).contains(&peak), "{name} at {rate}: {peak}");
                assert!(sound.len() < 2 * rate as usize && sound[0].abs() < 0.001, "{name} at {rate}");
                assert!(sound.last().unwrap().abs() < 0.002, "{name} at {rate} ends with a click");
            }
        }
        assert!(notes("../secret").is_none());
    }

    #[test]
    fn a_ring_starts_over_without_a_click_and_the_one_for_the_called_is_louder() {
        let loudest = |name: &str| {
            let sound = render_ring(name, 48_000).unwrap();
            assert!(sound[0].abs() < 0.001 && sound[sound.len() - 4_800..].iter().all(|sample| *sample == 0.0), "{name}");
            let peak = sound.iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
            assert!(peak < 0.95, "{name}: {peak}");
            peak
        };
        assert!(loudest("incoming") > 1.3 * loudest("outgoing"));
        assert!(render_ring("../secret", 48_000).is_none());
    }

    #[test]
    #[ignore = "plays on the speaker for some seconds"]
    fn a_ring_stops_at_once() {
        let started = Instant::now();
        crate::audio::play_sound(|rate| render_ring("incoming", rate).unwrap(), Some(&|| started.elapsed() < Duration::from_secs(4))).unwrap();
        assert!(started.elapsed() < Duration::from_millis(4_600), "{:?}", started.elapsed());
    }
}
