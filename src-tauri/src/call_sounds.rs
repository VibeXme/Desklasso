//! The short sounds of a voice chat. They are made here, so there are no files to ship, and they
//! play on the speaker picked in Desklasso.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU32, Ordering};

/// When it starts and how long it rings in ms, and its pitch in Hz.
type Note = (u32, u32, f32);

const LOUDNESS: f32 = 0.13;
/// Someone who clicks very fast does not get a wall of sound.
const MOST_AT_ONCE: u32 = 4;
static PLAYING: AtomicU32 = AtomicU32::new(0);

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
        // One ring. The page repeats it until someone answers.
        "call" => &[
            (0, 260, 659.26), (150, 260, 987.77), (300, 260, 830.61), (450, 480, 987.77),
            (950, 260, 659.26), (1100, 260, 987.77), (1250, 260, 830.61), (1400, 520, 987.77),
        ],
        _ => return None,
    })
}

/// A soft bell for every note.
fn render(notes: &[Note], rate: u32) -> Vec<f32> {
    let frames = |ms: u32| (u64::from(ms) * u64::from(rate) / 1_000) as usize;
    let mut out = vec![0.0; notes.iter().map(|(at, length, _)| frames(at + length)).max().unwrap_or(0)];
    for &(at, length, pitch) in notes {
        let length_s = length as f32 / 1_000.0;
        for (index, sample) in out[frames(at)..frames(at + length)].iter_mut().enumerate() {
            let t = index as f32 / rate as f32;
            let edges = (t / 0.006).min(1.0) * ((length_s - t) / 0.02).clamp(0.0, 1.0);
            let fade = (-t / (length_s * 0.35)).exp();
            let wave = (TAU * pitch * t).sin() + 0.3 * fade * (TAU * 2.0 * pitch * t).sin();
            *sample += LOUDNESS * edges * fade * wave;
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
        if let Err(error) = crate::audio::play_once(|rate| render(notes, rate)) {
            tracing::debug!(%error, "call sound not played");
        }
        PLAYING.fetch_sub(1, Ordering::AcqRel);
    });
    if started.is_err() {
        PLAYING.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_call_sound_is_short_soft_and_ends_in_silence() {
        for name in ["join", "leave", "mute", "unmute", "deafen", "undeafen", "live", "live-off", "call"] {
            for rate in [16_000, 44_100, 48_000, 192_000] {
                let sound = render(notes(name).unwrap(), rate);
                let peak = sound.iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
                assert!((0.05..0.4).contains(&peak), "{name} at {rate}: {peak}");
                assert!(sound.len() < 2 * rate as usize && sound[0].abs() < 0.001, "{name} at {rate}");
                assert!(sound.last().unwrap().abs() < 0.002, "{name} at {rate} ends with a click");
            }
        }
        assert!(notes("../secret").is_none());
    }
}
