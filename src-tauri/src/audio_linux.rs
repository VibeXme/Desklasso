//! Computer sound on a Linux host: one output, one game, or everything but Discord, as on Windows.
//!
//! PipeWire lets a program record another program's sound stream directly, while it keeps
//! playing. The streams to record are read from `pw-dump`, and checked again every second so a
//! game or Discord that starts later is picked up.
use super::{HostAudioProcessor, RNNOISE_SAMPLE_RATE, bytes_to_f32_vec};
use crate::protocol::AudioPacket;
use gstreamer as gst;
use gstreamer::prelude::*;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tracing::info;

/// Whatever the usual output plays, Desklasso's own sound included.
pub(super) const USUAL_MONITOR: &str = "@DEFAULT_MONITOR@";

/// What to send from this computer.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Choice {
    /// Everything an output plays, or the default output's.
    Output(Option<String>),
    /// One program and the programs it started.
    Game(u32),
    /// Every program but these (and Desklasso itself).
    AllBut { apps: Vec<String>, discord: bool },
}

/// A program's sound stream.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AppStream {
    serial: u64,
    /// The node's id, for PipeWire before 0.3.64, whose GStreamer element takes it as `path`.
    id: u64,
    pid: Option<u32>,
    binary: String,
    name: String,
}

/// An output to share, for the settings list.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Output {
    pub id: String,
    pub name: String,
}

fn dump() -> Result<Vec<Value>, String> {
    let output = std::process::Command::new("pw-dump")
        .arg("--no-colors")
        .output()
        .map_err(|_| "Sharing one app's sound needs PipeWire and its pw-dump tool (Debian and Ubuntu: pipewire-bin; Fedora: pipewire-utils).".to_string())?;
    if !output.status.success() {
        return Err("PipeWire is not running, so one app's sound cannot be shared.".into());
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

fn nodes(objects: &[Value], class: &str) -> impl Iterator<Item = (u64, u64, serde_json::Map<String, Value>)> {
    objects.iter().filter_map(move |object| {
        let props = object.pointer("/info/props")?.as_object()?;
        (props.get("media.class")?.as_str()? == class).then_some(())?;
        let id = object.get("id")?.as_u64()?;
        // Older PipeWire has no serials: the id stands in.
        let serial = props
            .get("object.serial")
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
            .unwrap_or(id);
        Some((serial, id, props.clone()))
    })
}

pub(super) fn streams_in(objects: &[Value]) -> Vec<AppStream> {
    let text = |props: &serde_json::Map<String, Value>, key: &str| {
        props.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
    };
    nodes(objects, "Stream/Output/Audio")
        .map(|(serial, id, props)| AppStream {
            serial,
            id,
            pid: props.get("application.process.id").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())).map(|pid| pid as u32),
            binary: text(&props, "application.process.binary"),
            name: text(&props, "application.name"),
        })
        .collect()
}

pub(super) fn outputs_in(objects: &[Value]) -> Vec<Output> {
    nodes(objects, "Audio/Sink")
        .filter_map(|(_, _, props)| {
            let id = props.get("node.name")?.as_str()?.to_owned();
            let name = props
                .get("node.description")
                .or_else(|| props.get("node.nick"))
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_owned();
            Some(Output { id, name })
        })
        .collect()
}

pub(super) fn list_outputs() -> Result<Vec<Output>, String> {
    Ok(outputs_in(&dump()?))
}

/// The process that started `pid`, from /proc.
fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name in brackets may hold spaces, so fields are counted after its end.
    stat.get(stat.rfind(')')? + 2..)?.split(' ').nth(1)?.parse().ok()
}

fn descends_from(mut pid: u32, root: u32, parent: impl Fn(u32) -> Option<u32>) -> bool {
    for _ in 0..64 {
        if pid == root {
            return true;
        }
        match parent(pid) {
            Some(next) if next != pid && next > 0 => pid = next,
            _ => return false,
        }
    }
    false
}

fn is_discord(stream: &AppStream) -> bool {
    let binary = stream.binary.to_lowercase();
    binary.starts_with("discord")
        || ["vesktop", "webcord", "armcord", "legcord"].contains(&binary.as_str())
        || stream.name.eq_ignore_ascii_case("discord")
}

/// The streams `choice` shares, by serial.
pub(super) fn chosen(
    streams: &[AppStream],
    choice: &Choice,
    own_pid: u32,
    parent: impl Fn(u32) -> Option<u32> + Copy,
) -> Vec<(u64, u64)> {
    let mut serials: Vec<(u64, u64)> = streams
        .iter()
        .filter(|stream| match choice {
            Choice::Output(_) => false,
            Choice::Game(root) => stream.pid.is_some_and(|pid| descends_from(pid, *root, parent)),
            Choice::AllBut { apps, discord } => {
                let named = |app: &String| {
                    let app = app.trim().to_lowercase();
                    !app.is_empty() && (stream.binary.to_lowercase() == app || stream.name.to_lowercase() == app)
                };
                !(*discord && is_discord(stream) || apps.iter().any(named) || stream.pid == Some(own_pid))
            }
        })
        .map(|stream| (stream.serial, stream.id))
        .collect();
    serials.sort_unstable();
    serials
}

fn description(choice: &Choice, serials: &[(u64, u64)]) -> String {
    const OUT: &str = "audio/x-raw,format=F32LE,layout=interleaved,channels=2";
    let tail = format!(
        "audioconvert ! audioresample ! {OUT},rate={RNNOISE_SAMPLE_RATE} ! appsink name=out sync=false max-buffers=8 drop=true"
    );
    if let Choice::Output(output) = choice {
        let device = match output.as_deref() {
            None | Some(USUAL_MONITOR) => USUAL_MONITOR.to_owned(),
            Some(id) => format!("{id}.monitor"),
        };
        return format!("pulsesrc device=\"{device}\" buffer-time=40000 latency-time=10000 ! {tail}");
    }
    // Silence keeps the stream going while no chosen program plays.
    let mut description = format!(
        "audiomixer name=mix latency=10000000 ! {tail} \
         audiotestsrc is-live=true wave=silence samplesperbuffer=480 ! {OUT},rate={RNNOISE_SAMPLE_RATE} ! mix. "
    );
    for (serial, _) in serials {
        description.push_str(&format!(
            "pipewiresrc name=app{serial} do-timestamp=true ! audioconvert ! audioresample \
             ! {OUT},rate={RNNOISE_SAMPLE_RATE} ! queue max-size-time=60000000 leaky=downstream ! mix. "
        ));
    }
    description
}

/// Shares `choice` until `stop`, rebuilding when the programs that play change.
pub(super) fn capture(
    choice: &Choice,
    channels: usize,
    sequence: &AtomicU32,
    tx: &mpsc::Sender<AudioPacket>,
    stop: &AtomicBool,
    denoise: &AtomicBool,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    gst::init().map_err(|e| e.to_string())?;
    let own_pid = std::process::id();
    // An output's monitor holds Desklasso's voice chat too, which guests must not hear back. During
    // a call each program is recorded on its own; outside one the monitor misses no short sound.
    // shortcut: an output picked by hand keeps its monitor, since streams don't say where they play.
    let separate = gst::ElementFactory::find("pipewiresrc").is_some() && dump().is_ok();
    let but_us = Choice::AllBut { apps: vec![], discord: false };
    let effective = || match choice {
        Choice::Output(None) if separate && crate::voice::in_call() => &but_us,
        _ => choice,
    };
    let current = || -> Result<Vec<(u64, u64)>, String> {
        match effective() {
            Choice::Output(_) => Ok(Vec::new()),
            choice => Ok(chosen(&streams_in(&dump()?), choice, own_pid, parent)),
        }
    };
    let mut processor = HostAudioProcessor::new(RNNOISE_SAMPLE_RATE, 2, channels, true);
    let mut announced = false;
    loop {
        let choice = effective();
        let serials = current()?;
        let pipeline = gst::parse_launch(&description(choice, &serials))
            .map_err(|e| format!("{e}. Install the GStreamer \"good\" plugins and gstreamer1.0-pipewire."))?
            .downcast::<gst::Pipeline>()
            .map_err(|_| "unexpected audio pipeline")?;
        for (serial, id) in &serials {
            let Some(source) = pipeline.by_name(&format!("app{serial}")) else { continue };
            if source.find_property("target-object").is_some() {
                source.set_property("target-object", serial.to_string());
            } else {
                source.set_property("path", id.to_string());
            }
        }
        let sink = pipeline
            .by_name("out")
            .and_then(|e| e.downcast::<gstreamer_app::AppSink>().ok())
            .ok_or("no audio output")?;
        let bus = pipeline.bus().ok_or("no audio bus")?;
        let failure = || {
            bus.pop_filtered(&[gst::MessageType::Error]).and_then(|message| match message.view() {
                gst::MessageView::Error(error) => Some(error.error().to_string()),
                _ => None,
            })
        };
        let result = (|| {
            pipeline
                .set_state(gst::State::Playing)
                .map_err(|e| failure().unwrap_or_else(|| e.to_string()))?;
            if !announced {
                announced = true;
                let _ = ready.send(Ok(()));
                info!(channels, ?choice, "computer sound capture active");
            }
            let mut next_check = Instant::now() + Duration::from_secs(1);
            while !stop.load(Ordering::Relaxed) {
                if let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(25)) {
                    if let Some(data) = sample.buffer().and_then(|buffer| buffer.map_readable().ok()) {
                        let samples = bytes_to_f32_vec(data.as_slice());
                        processor.push_and_emit(&samples, denoise.load(Ordering::Relaxed), sequence, tx);
                    }
                } else if let Some(error) = failure() {
                    // A program that closes takes its stream along: look again.
                    if matches!(choice, Choice::Output(_)) {
                        return Err(error);
                    }
                    return Ok(true);
                }
                if Instant::now() >= next_check {
                    next_check = Instant::now() + Duration::from_secs(1);
                    if effective() != choice || current().is_ok_and(|now| now != serials) {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        })();
        let _ = pipeline.set_state(gst::State::Null);
        match result {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(serial: u64, class: &str, pid: Option<u32>, binary: &str, name: &str) -> Value {
        let id = serial - 10;
        let mut props = json!({ "media.class": class, "object.serial": serial, "application.process.binary": binary, "application.name": name, "node.name": format!("node{serial}"), "node.description": format!("Output {serial}") });
        if let Some(pid) = pid {
            props["application.process.id"] = json!(pid.to_string());
        }
        json!({ "type": "PipeWire:Interface:Node", "id": id, "info": { "props": props } })
    }

    #[test]
    fn a_game_discord_and_vmax_are_told_apart() {
        let objects = [
            node(40, "Audio/Sink", None, "", ""),
            node(50, "Stream/Output/Audio", Some(100), "game", "Game"),
            node(51, "Stream/Output/Audio", Some(101), "game-helper", "Game"), // started by the game
            node(52, "Stream/Output/Audio", Some(200), "Discord", "WEBRTC VoiceEngine"),
            node(53, "Stream/Output/Audio", Some(300), "vmax", "VmaX"),
            node(54, "Stream/Output/Audio", Some(400), "firefox", "Firefox"),
            node(55, "Stream/Input/Audio", Some(100), "game", "Game"),
        ];
        let streams = streams_in(&objects);
        assert_eq!(streams.len(), 5);
        let parent = |pid| match pid {
            101 => Some(100),
            _ => Some(1),
        };
        let serials = |choice| chosen(&streams, &choice, 300, parent).into_iter().map(|(serial, _)| serial).collect::<Vec<_>>();
        assert_eq!(serials(Choice::Game(100)), [50, 51]);
        assert_eq!(serials(Choice::AllBut { apps: vec![], discord: true }), [50, 51, 54]);
        assert_eq!(serials(Choice::AllBut { apps: vec![" Firefox".into()], discord: false }), [50, 51, 52]);
        assert_eq!(serials(Choice::Output(None)), [] as [u64; 0]);
        assert_eq!(chosen(&streams, &Choice::Game(100), 300, parent)[0], (50, 40));
        assert_eq!(outputs_in(&objects), [Output { id: "node40".into(), name: "Output 40".into() }]);
    }

    #[test]
    fn parents_come_from_proc() {
        let me = std::process::id();
        let child = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        assert!(descends_from(child.id(), me, parent));
        assert!(!descends_from(me, child.id(), parent));
        let mut child = child;
        let _ = child.kill();
        let _ = child.wait();
    }

    /// Needs PipeWire with its pulse server and WirePlumber running.
    #[test]
    #[ignore]
    fn pipewire_shares_one_game_and_leaves_discord_out() {
        use std::process::{Child, Command};
        gst::init().unwrap();
        // Two "programs": a loud game and a quiet Discord.
        let play = |name: &str, volume: &str| -> Child {
            Command::new("gst-launch-1.0")
                .args(["-q", "audiotestsrc", "freq=440", &format!("volume={volume}"), "!", "pulsesink", &format!("client-name={name}")])
                .spawn()
                .unwrap()
        };
        let mut game = play("game", "0.8");
        let mut discord = play("Discord", "0.05");
        std::thread::sleep(Duration::from_secs(2));
        let loudest = |choice: Choice| {
            let (tx, mut rx) = mpsc::channel(4096);
            let stop = AtomicBool::new(false);
            let (ready, _) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                let worker = scope.spawn(|| capture(&choice, 2, &AtomicU32::new(1), &tx, &stop, &AtomicBool::new(false), &ready));
                std::thread::sleep(Duration::from_secs(2));
                stop.store(true, Ordering::Relaxed);
                worker.join().unwrap().unwrap();
            });
            let mut loudest = 0.0f32;
            while let Ok(packet) = rx.try_recv() {
                for pair in packet.payload.chunks_exact(2) {
                    loudest = loudest.max((f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0).abs());
                }
            }
            loudest
        };
        let game_pid = game.id();
        let streams = streams_in(&dump().unwrap());
        let binary_of = |pid| streams.iter().find(|s| s.pid == Some(pid)).map(|s| s.binary.clone());
        assert_eq!(binary_of(game_pid).as_deref(), Some("gst-launch-1.0"));
        let only_game = loudest(Choice::Game(game_pid));
        let both = loudest(Choice::AllBut { apps: vec![], discord: true });
        let _ = game.kill();
        let _ = game.wait();
        std::thread::sleep(Duration::from_secs(1));
        let only_discord = loudest(Choice::Game(discord.id()));
        let without_discord = loudest(Choice::AllBut { apps: vec![], discord: true });
        let _ = discord.kill();
        let _ = discord.wait();
        assert!(only_game > 0.5, "the game is heard: {only_game}");
        assert!(both > 0.5, "the game is heard beside Discord: {both}");
        assert!(only_discord > 0.01 && only_discord < 0.2, "Discord alone, when picked: {only_discord}");
        assert!(without_discord < 0.005, "Discord is left out: {without_discord}");
    }
}
