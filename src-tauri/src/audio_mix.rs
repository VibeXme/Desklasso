//! Computer sound without some programs (Windows).
//!
//! Windows can leave out one program at most. Desklasso itself is always left out, or guests would
//! hear their own voices back, so any further one means recording the others one by one and
//! adding them up here.
use super::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use wasapi::{AudioCaptureClient, AudioClient, DeviceEnumerator, Direction, SampleType, SessionState, StreamMode, WasapiError, WaveFormat};

const DISCORD: [&str; 4] = ["discord", "discordptb", "discordcanary", "discorddevelopment"];
/// 10 ms of stereo.
const BLOCK: usize = RNNOISE_SAMPLE_RATE as usize / 100 * 2;
/// A program's sound waits this long, so one that arrives late leaves no gap.
const AHEAD: usize = BLOCK * 2;
const MOST: usize = BLOCK * 8;

struct Process {
    pid: u32,
    parent: u32,
    /// Lower case, without ".exe".
    name: String,
}

fn processes() -> Result<Vec<Process>, String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(|err| err.to_string())?;
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut found = Vec::new();
    let mut next = unsafe { Process32FirstW(snapshot, &mut entry) };
    while next.is_ok() {
        let len = entry.szExeFile.iter().position(|&ch| ch == 0).unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
        found.push(Process {
            pid: entry.th32ProcessID,
            parent: entry.th32ParentProcessID,
            name: name.strip_suffix(".exe").unwrap_or(&name).to_owned(),
        });
        next = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    let _ = unsafe { CloseHandle(snapshot) };
    Ok(found)
}

/// True for `root` and everything it started.
fn within(processes: &[Process], mut pid: u32, root: u32) -> bool {
    // Windows reuses numbers, so parents can go round in circles.
    for _ in 0..64 {
        if pid == root {
            return true;
        }
        match processes.iter().find(|process| process.pid == pid) {
            Some(process) if process.parent != 0 => pid = process.parent,
            _ => return false,
        }
    }
    false
}

/// The topmost running programs with one of these names.
fn named(processes: &[Process], names: &[String]) -> Vec<u32> {
    let all: Vec<&Process> = processes.iter().filter(|process| names.contains(&process.name)).collect();
    all.iter().filter(|process| !all.iter().any(|other| other.pid == process.parent)).map(|process| process.pid).collect()
}

/// Which of the programs with sound to record. Each one brings what it started along.
fn to_record(processes: &[Process], with_sound: &[u32], left_out: &[u32]) -> Vec<u32> {
    let wanted: Vec<u32> = with_sound
        .iter()
        .copied()
        .filter(|&pid| pid != 0)
        .filter(|&pid| !left_out.iter().any(|&out| within(processes, pid, out) || within(processes, out, pid)))
        .collect();
    let mut chosen: Vec<u32> =
        wanted.iter().copied().filter(|&pid| !wanted.iter().any(|&other| other != pid && within(processes, pid, other))).collect();
    chosen.sort_unstable();
    chosen.dedup();
    chosen
}

#[derive(Default)]
struct Waiting {
    samples: VecDeque<f32>,
    playing: bool,
}

impl Waiting {
    fn push(&mut self, samples: &[f32]) {
        self.samples.extend(samples);
        if self.samples.len() > MOST {
            self.samples.drain(..self.samples.len() - AHEAD);
        }
    }

    fn add_to(&mut self, block: &mut [f32]) {
        self.playing = self.samples.len() >= if self.playing { block.len() } else { AHEAD };
        if self.playing {
            let due = self.samples.drain(..block.len());
            for (sum, sample) in block.iter_mut().zip(due) {
                *sum += sample;
            }
        }
    }
}

fn programs_with_sound() -> Result<Vec<u32>, WasapiError> {
    let devices = DeviceEnumerator::new()?.get_device_collection(Direction::Render)?;
    let mut pids = vec![];
    for device in &devices {
        let sessions = device?.get_iaudiosessionmanager()?.get_audiosessionenumerator()?;
        for index in 0..sessions.get_count()? {
            let session = sessions.get_session(index)?;
            if session.get_state()? != SessionState::Expired
                && let Ok(pid) = session.get_process_id()
            {
                pids.push(pid);
            }
        }
    }
    Ok(pids)
}

struct Recorder {
    /// Records for as long as it lives.
    _client: AudioClient,
    capture: AudioCaptureClient,
    waiting: Waiting,
}

fn record(pid: u32) -> Result<Recorder, WasapiError> {
    let mut client = AudioClient::new_application_loopback_client(pid, true)?;
    let format = WaveFormat::new(32, 32, SampleType::Float, RNNOISE_SAMPLE_RATE as usize, 2, None);
    client.initialize_client(&format, Direction::Capture, StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: 1_000_000 }, None)?;
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;
    Ok(Recorder { _client: client, capture, waiting: Waiting::default() })
}

/// Names as the user types them, "Teams.exe, zoom", plus Discord's.
pub(super) fn names(apps: &[String], discord: bool) -> Vec<String> {
    let typed = apps.iter().map(|app| app.trim().to_ascii_lowercase()).filter(|app| !app.is_empty());
    typed
        .map(|app| app.strip_suffix(".exe").unwrap_or(&app).to_owned())
        .chain(DISCORD.iter().filter(|_| discord).map(|name| (*name).to_owned()))
        .collect()
}

/// Shares everything but Desklasso and the programs in `names` until that takes another way of
/// recording: one of them started or closed.
pub(super) fn capture_without(
    names: &[String],
    sequence: &AtomicU32,
    tx: &mpsc::Sender<AudioPacket>,
    stop: &AtomicBool,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let running = || processes().map(|all| named(&all, names));
    let left_out = running()?;
    let changed = || running().is_ok_and(|now| now != left_out);
    if left_out.is_empty() {
        return capture_process_audio(std::process::id(), false, &changed, sequence, tx, stop, ready);
    }
    wasapi::initialize_mta().ok().map_err(|err| err.to_string())?;
    let result = mix(&left_out, &changed, sequence, tx, stop, ready);
    wasapi::deinitialize();
    result.map_err(|err| format!("Filtered audio unavailable: {err}"))
}

fn mix(
    left_out: &[u32],
    changed: &dyn Fn() -> bool,
    sequence: &AtomicU32,
    tx: &mpsc::Sender<AudioPacket>,
    stop: &AtomicBool,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), WasapiError> {
    let mut silent_ones = left_out.to_vec();
    silent_ones.push(std::process::id());
    let mut recorders: HashMap<u32, Recorder> = HashMap::new();
    let mut processor = HostAudioProcessor::new(RNNOISE_SAMPLE_RATE, 2, 2, true);
    let mut next_look = Instant::now();
    let mut next_block = Instant::now();
    let mut bytes = VecDeque::new();
    let mut started = false;
    while !stop.load(Ordering::Relaxed) {
        if Instant::now() >= next_look {
            if started && changed() {
                break;
            }
            let wanted = to_record(&processes().unwrap_or_default(), &programs_with_sound()?, &silent_ones);
            recorders.retain(|pid, _| wanted.contains(pid));
            for pid in wanted {
                if !recorders.contains_key(&pid) {
                    // A program can close at any moment, and some refuse to be recorded.
                    match record(pid) {
                        Ok(recorder) => drop(recorders.insert(pid, recorder)),
                        Err(err) => debug!(pid, %err, "one program's sound can't be recorded"),
                    }
                }
            }
            if !started {
                started = true;
                let _ = ready.send(Ok(()));
            }
            next_look = Instant::now() + Duration::from_millis(500);
        }
        recorders.retain(|_, recorder| {
            while recorder.capture.get_next_packet_size().is_ok_and(|size| size.unwrap_or(0) > 0) {
                if recorder.capture.read_from_device_to_deque(&mut bytes).is_err() {
                    return false;
                }
                recorder.waiting.push(&bytes_to_f32_vec(bytes.make_contiguous()));
                bytes.clear();
            }
            true
        });
        // After a pause of the whole computer, go on from now.
        if next_block.elapsed() > Duration::from_millis(200) {
            next_block = Instant::now();
        }
        while next_block <= Instant::now() {
            let mut block = [0.0f32; BLOCK];
            for recorder in recorders.values_mut() {
                recorder.waiting.add_to(&mut block);
            }
            for sample in &mut block {
                *sample = sample.clamp(-1.0, 1.0);
            }
            processor.push_and_emit(&block, false, sequence, tx);
            next_block += Duration::from_millis(10);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, name: &str) -> Process {
        Process { pid, parent, name: name.into() }
    }

    #[test]
    fn programs_left_out_take_their_children_along_and_no_sound_counts_twice() {
        let all = [
            process(1, 0, "explorer"),
            process(10, 1, "discord"),
            process(11, 10, "discord"),
            process(20, 1, "game"),
            process(21, 20, "game-audio"),
            process(30, 1, "vmax"),
            process(31, 30, "msedgewebview2"),
            process(40, 1, "teams"),
        ];
        let names = names(&[" Teams.EXE ".into(), String::new()], true);
        assert_eq!(named(&all, &names), [10, 40]);
        // Explorer started Discord, so recording it would bring Discord back.
        assert_eq!(to_record(&all, &[0, 1, 11, 20, 21, 31, 40], &[10, 40, 30]), [20]);
        assert_eq!(to_record(&all, &[21, 21], &[10]), [21]);
        assert!(!within(&[process(5, 6, "a"), process(6, 5, "b")], 5, 7), "parents in a circle");
    }

    #[test]
    fn sounds_add_up_and_a_late_one_waits_until_it_is_steady() {
        let (mut early, mut late) = (Waiting::default(), Waiting::default());
        early.push(&[0.25; AHEAD]);
        late.push(&[0.5; BLOCK]);
        let mut block = [0.0; BLOCK];
        early.add_to(&mut block);
        late.add_to(&mut block);
        assert_eq!(block[0], 0.25);
        late.push(&[0.5; BLOCK]);
        let mut block = [0.0; BLOCK];
        early.add_to(&mut block);
        late.add_to(&mut block);
        assert_eq!(block[BLOCK - 1], 0.75);
        late.push(&[0.1; MOST + BLOCK]);
        assert_eq!(late.samples.len(), AHEAD, "sound that piled up is dropped, not played late");
    }

    /// Reads what this computer plays right now; sends nothing anywhere.
    #[test]
    #[ignore = "needs a sound device; run with --ignored"]
    fn mixing_runs_on_this_computer() {
        wasapi::initialize_mta().ok().unwrap();
        let (tx, mut rx) = mpsc::channel(200);
        let (ready, started) = std::sync::mpsc::channel();
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                wasapi::initialize_mta().ok().unwrap();
                mix(&[], &|| false, &AtomicU32::new(1), &tx, &stop, &ready).unwrap();
            });
            started.recv().unwrap().unwrap();
            std::thread::sleep(Duration::from_secs(1));
            stop.store(true, Ordering::Relaxed);
        });
        let mut packets = 0;
        while rx.try_recv().is_ok() {
            packets += 1;
        }
        assert!(packets >= 40, "{packets} packets in one second");
    }
}
