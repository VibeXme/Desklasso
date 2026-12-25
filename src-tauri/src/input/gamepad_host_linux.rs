//! Virtual Xbox 360 controllers on a Linux host (uinput). Same interface as the Windows one,
//! rumble included: games upload force feedback effects to the virtual pad like to a real one.
use crate::haptics::Rumble;
use crate::protocol::{InputEvent, InputPacket};
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, EventSummary, EventType, FFEffectCode,
    FFEffectKind, InputEvent as Raw, InputId, KeyCode, UInputCode, UinputAbsSetup,
};
use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU8, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Effects a game may keep on the pad at once; the kernel's Xbox driver allows the same.
const MAX_EFFECTS: u32 = 16;
/// How often the pad looks for new effects from the game.
const FF_POLL: Duration = Duration::from_millis(4);

const REPORT_TIMEOUT: Duration = Duration::from_secs(1);

/// XInput button bits and the codes the kernel's own Xbox driver reports.
const BUTTONS: [(u16, KeyCode); 11] = [
    (0x0010, KeyCode::BTN_START),
    (0x0020, KeyCode::BTN_SELECT),
    (0x0040, KeyCode::BTN_THUMBL),
    (0x0080, KeyCode::BTN_THUMBR),
    (0x0100, KeyCode::BTN_TL),
    (0x0200, KeyCode::BTN_TR),
    (0x0400, KeyCode::BTN_MODE),
    (0x1000, KeyCode::BTN_SOUTH),
    (0x2000, KeyCode::BTN_EAST),
    (0x4000, KeyCode::BTN_NORTH), // X: the Xbox driver calls it BTN_X, the same number
    (0x8000, KeyCode::BTN_WEST),  // Y
];

/// buttons, triggers, then left and right stick, in XInput units.
type Report = (u16, [u8; 2], [i16; 4]);

fn events((buttons, triggers, sticks): Report) -> Vec<Raw> {
    let abs = |code: AbsoluteAxisCode, value: i32| Raw::new(EventType::ABSOLUTE.0, code.0, value);
    let hat = |low: u16, high: u16| {
        i32::from(buttons & high != 0) - i32::from(buttons & low != 0)
    };
    let mut out: Vec<Raw> = BUTTONS
        .iter()
        .map(|&(bit, code)| Raw::new(EventType::KEY.0, code.0, i32::from(buttons & bit != 0)))
        .collect();
    out.extend([
        abs(AbsoluteAxisCode::ABS_HAT0X, hat(0x0004, 0x0008)),
        abs(AbsoluteAxisCode::ABS_HAT0Y, hat(0x0001, 0x0002)),
        abs(AbsoluteAxisCode::ABS_Z, i32::from(triggers[0])),
        abs(AbsoluteAxisCode::ABS_RZ, i32::from(triggers[1])),
        // Up is positive in XInput and negative on Linux; `!` also maps -32768 without overflow.
        abs(AbsoluteAxisCode::ABS_X, i32::from(sticks[0])),
        abs(AbsoluteAxisCode::ABS_Y, i32::from(!sticks[1])),
        abs(AbsoluteAxisCode::ABS_RX, i32::from(sticks[2])),
        abs(AbsoluteAxisCode::ABS_RY, i32::from(!sticks[3])),
    ]);
    out
}

/// Player numbers in use, one bit each.
static PORTS: AtomicU8 = AtomicU8::new(0);

struct Target {
    device: Arc<Mutex<VirtualDevice>>,
    port: u8,
    /// Large motor in the low byte, small in the high byte, as the game last set them.
    motors: Arc<AtomicU16>,
}

/// Force feedback a game uploaded and started, reduced to two motor speeds.
#[derive(Default)]
struct Motors {
    /// Effect id: large and small motor strength (0-65535) and how long one play lasts (0 = until stopped).
    effects: HashMap<i16, (u16, u16, Duration)>,
    /// Effect id: when it stops, or `None` while it plays until stopped.
    playing: HashMap<i16, Option<Instant>>,
    /// FF_GAIN, 0-65535.
    gain: u16,
}

impl Motors {
    fn new() -> Self {
        Self { gain: u16::MAX, ..Self::default() }
    }

    fn upload(&mut self, id: i16, kind: FFEffectKind, length_ms: u16) -> bool {
        let (large, small) = match kind {
            FFEffectKind::Rumble { strong_magnitude, weak_magnitude } => (strong_magnitude, weak_magnitude),
            // Sine and similar waves: strength is the magnitude, on both motors.
            FFEffectKind::Periodic { magnitude, .. } => {
                let level = magnitude.unsigned_abs().saturating_mul(2);
                (level, level)
            }
            FFEffectKind::Constant { level, .. } => {
                let level = level.unsigned_abs().saturating_mul(2);
                (level, level)
            }
            _ => return false,
        };
        self.effects.insert(id, (large, small, Duration::from_millis(length_ms.into())));
        true
    }

    fn erase(&mut self, id: i16) {
        self.effects.remove(&id);
        self.playing.remove(&id);
    }

    /// `count` plays of the effect, or stop it when 0.
    fn play(&mut self, id: i16, count: i32, now: Instant) {
        match self.effects.get(&id) {
            Some(&(_, _, length)) if count > 0 => {
                let until = (!length.is_zero()).then(|| now + length * count.min(1000) as u32);
                self.playing.insert(id, until);
            }
            _ => {
                self.playing.remove(&id);
            }
        }
    }

    /// Strongest of the effects playing now, as 0-255 motor speeds.
    fn now(&mut self, now: Instant) -> Rumble {
        self.playing.retain(|_, until| until.is_none_or(|until| now < until));
        let (mut large, mut small) = (0u16, 0u16);
        for id in self.playing.keys() {
            if let Some(&(l, s, _)) = self.effects.get(id) {
                large = large.max(l);
                small = small.max(s);
            }
        }
        let scale = |v: u16| (u32::from(v) * u32::from(self.gain) / 65535 * 255 / 65535) as u8;
        Rumble { large: scale(large), small: scale(small), pad: 0 }
    }
}

/// Answers the game's effect uploads and plays until the pad is unplugged.
fn serve_force_feedback(device: std::sync::Weak<Mutex<VirtualDevice>>, motors: Arc<AtomicU16>) {
    let mut state = Motors::new();
    while let Some(device) = device.upgrade() {
        {
            let mut device = device.lock().unwrap_or_else(|e| e.into_inner());
            let events: Vec<Raw> = match device.fetch_events() {
                Ok(events) => events.collect(),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Vec::new(),
                Err(_) => return,
            };
            let now = Instant::now();
            for event in events {
                match event.destructure() {
                    EventSummary::UInput(event, UInputCode::UI_FF_UPLOAD, _) => {
                        if let Ok(mut upload) = device.process_ff_upload(event) {
                            let effect = upload.effect();
                            if !state.upload(upload.effect_id(), effect.kind, effect.replay.length) {
                                upload.set_retval(-libc::EINVAL);
                            }
                        }
                    }
                    EventSummary::UInput(event, UInputCode::UI_FF_ERASE, _) => {
                        if let Ok(erase) = device.process_ff_erase(event) {
                            state.erase(erase.effect_id() as i16);
                        }
                    }
                    EventSummary::ForceFeedback(_, FFEffectCode::FF_GAIN, value) => {
                        state.gain = value.clamp(0, 0xffff) as u16;
                    }
                    EventSummary::ForceFeedback(_, FFEffectCode(id), value) => {
                        state.play(id as i16, value, now);
                    }
                    _ => {}
                }
            }
            let rumble = state.now(now);
            motors.store(u16::from_le_bytes([rumble.large, rumble.small]), Ordering::Release);
        }
        std::thread::sleep(FF_POLL);
    }
}

impl Target {
    fn plug_in() -> std::io::Result<Self> {
        let stick = AbsInfo::new(0, -32768, 32767, 16, 128, 0);
        let trigger = AbsInfo::new(0, 0, 255, 0, 0, 0);
        let hat = AbsInfo::new(0, -1, 1, 0, 0, 0);
        let mut builder = VirtualDevice::builder()?
            .name("Microsoft X-Box 360 pad")
            .input_id(InputId::new(BusType::BUS_USB, 0x045e, 0x028e, 0x0110))
            .with_keys(&BUTTONS.iter().map(|&(_, code)| code).collect::<AttributeSet<KeyCode>>())?;
        let effects: AttributeSet<FFEffectCode> = [
            FFEffectCode::FF_RUMBLE,
            FFEffectCode::FF_PERIODIC,
            FFEffectCode::FF_SINE,
            FFEffectCode::FF_SQUARE,
            FFEffectCode::FF_TRIANGLE,
            FFEffectCode::FF_SAW_UP,
            FFEffectCode::FF_SAW_DOWN,
            FFEffectCode::FF_CONSTANT,
            FFEffectCode::FF_GAIN,
        ]
        .into_iter()
        .collect();
        builder = builder.with_ff(&effects)?.with_ff_effects_max(MAX_EFFECTS);
        for (code, info) in [
            (AbsoluteAxisCode::ABS_X, stick),
            (AbsoluteAxisCode::ABS_Y, stick),
            (AbsoluteAxisCode::ABS_RX, stick),
            (AbsoluteAxisCode::ABS_RY, stick),
            (AbsoluteAxisCode::ABS_Z, trigger),
            (AbsoluteAxisCode::ABS_RZ, trigger),
            (AbsoluteAxisCode::ABS_HAT0X, hat),
            (AbsoluteAxisCode::ABS_HAT0Y, hat),
        ] {
            builder = builder.with_absolute_axis(&UinputAbsSetup::new(code, info))?;
        }
        let device = builder.build()?;
        // Effect requests are read between reports, so reading must never wait.
        let fd = device.as_raw_fd();
        // SAFETY: fcntl on a descriptor this device owns, adding only O_NONBLOCK.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        let device = Arc::new(Mutex::new(device));
        let motors = Arc::new(AtomicU16::new(0));
        let (weak, served) = (Arc::downgrade(&device), motors.clone());
        std::thread::Builder::new()
            .name("vmax-pad-rumble".into())
            .spawn(move || serve_force_feedback(weak, served))?;
        let used = PORTS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| Some(used | (used + 1)))
            .unwrap_or_default();
        Ok(Self { device, port: used.trailing_ones() as u8, motors })
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        PORTS.fetch_and(!(1 << self.port), Ordering::AcqRel);
    }
}

#[derive(Default)]
pub struct HostGamepad {
    target: Option<Target>,
    retry_after: Option<Instant>,
    last_seq: Option<u64>,
    last_report_at: Option<Instant>,
    report: Report,
}

/// True when Desklasso may create virtual devices.
pub fn driver_ready() -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).open("/dev/uinput").map(|_| ())
}

impl HostGamepad {
    pub fn reconnect(&mut self) {
        *self = Self { last_seq: self.last_seq, ..Self::default() };
    }

    /// Player number shown to the viewer.
    pub fn windows_port(&mut self) -> Option<u8> {
        self.target.as_ref().map(|target| target.port + 1)
    }

    pub async fn receive(&mut self, packet: &InputPacket) -> Result<(), String> {
        let InputEvent::GamepadState {
            index: 0,
            buttons,
            left_trigger,
            right_trigger,
            left_x,
            left_y,
            right_x,
            right_y,
        } = packet.event
        else {
            return Ok(());
        };
        // Raw UDP can deliver older reports after a newer release.
        if self.retry_after.is_some_and(|time| Instant::now() < time)
            || self.last_seq.is_some_and(|seq| packet.seq <= seq)
        {
            return Ok(());
        }
        if self.target.is_none() {
            match Target::plug_in() {
                Ok(target) => {
                    self.target = Some(target);
                    self.report = Report::default();
                    self.retry_after = None;
                }
                Err(error) => {
                    self.retry_after = Some(Instant::now() + Duration::from_secs(5));
                    return Err(format!(
                        "Virtual controller unavailable. {} ({error})",
                        super::host_linux::PERMISSION_HELP
                    ));
                }
            }
        }
        self.last_seq = Some(packet.seq);
        self.last_report_at = Some(Instant::now());
        self.update((buttons, [left_trigger, right_trigger], [left_x, left_y, right_x, right_y]))
    }

    pub fn rumble(&self) -> Rumble {
        let Some(target) = self.target.as_ref() else {
            return Rumble::default();
        };
        if !self.last_report_at.is_some_and(|time| time.elapsed() < REPORT_TIMEOUT) {
            return Rumble::default();
        }
        let [large, small] = target.motors.load(Ordering::Acquire).to_le_bytes();
        Rumble { large, small, pad: 0 }
    }

    pub fn expire(&mut self) -> Result<(), String> {
        if self.last_report_at.is_some_and(|time| time.elapsed() >= REPORT_TIMEOUT) {
            self.neutralize()?;
        }
        Ok(())
    }

    pub fn neutralize(&mut self) -> Result<(), String> {
        self.last_report_at = None;
        self.update(Report::default())
    }

    fn update(&mut self, report: Report) -> Result<(), String> {
        if report != self.report
            && let Some(target) = self.target.as_mut()
        {
            let sent = target.device.lock().unwrap_or_else(|e| e.into_inner()).emit(&events(report));
            if let Err(error) = sent {
                self.target = None;
                self.retry_after = Some(Instant::now() + Duration::from_secs(5));
                return Err(format!("Virtual controller update failed ({error})."));
            }
            self.report = report;
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn xinput_reports_become_linux_events() {
    let find = |report, kind: EventType, code: u16| {
        events(report).iter().find(|e| e.event_type() == kind && e.code() == code).map(|e| e.value())
    };
    let report = (0x1000 | 0x0001, [255, 0], [32767, 32767, 0, i16::MIN]);
    assert_eq!(find(report, EventType::KEY, KeyCode::BTN_SOUTH.0), Some(1));
    assert_eq!(find(report, EventType::KEY, KeyCode::BTN_EAST.0), Some(0));
    assert_eq!(find(report, EventType::ABSOLUTE, AbsoluteAxisCode::ABS_HAT0Y.0), Some(-1));
    assert_eq!(find(report, EventType::ABSOLUTE, AbsoluteAxisCode::ABS_Z.0), Some(255));
    assert_eq!(find(report, EventType::ABSOLUTE, AbsoluteAxisCode::ABS_Y.0), Some(-32768));
    assert_eq!(find(report, EventType::ABSOLUTE, AbsoluteAxisCode::ABS_RY.0), Some(32767));
}

#[cfg(test)]
#[test]
fn game_effects_become_motor_speeds() {
    let start = Instant::now();
    let mut motors = Motors::new();
    let rumble = |strong, weak| FFEffectKind::Rumble { strong_magnitude: strong, weak_magnitude: weak };
    assert!(motors.upload(0, rumble(0xffff, 0x8000), 200));
    assert!(motors.upload(1, rumble(0x4000, 0xffff), 0));
    assert_eq!(motors.now(start), Rumble::default(), "uploaded but not started");
    motors.play(0, 1, start);
    assert_eq!(motors.now(start), Rumble { large: 255, small: 127, pad: 0 });
    motors.play(1, 1, start);
    assert_eq!(motors.now(start), Rumble { large: 255, small: 255, pad: 0 }, "the strongest of both");
    // The timed one ends by itself, the other plays until stopped.
    assert_eq!(motors.now(start + Duration::from_millis(250)), Rumble { large: 63, small: 255, pad: 0 });
    motors.gain = 0x8000;
    assert_eq!(motors.now(start + Duration::from_millis(250)), Rumble { large: 31, small: 127, pad: 0 });
    motors.play(1, 0, start);
    assert_eq!(motors.now(start), Rumble::default());
    motors.play(0, 1, start);
    motors.erase(0);
    assert_eq!(motors.now(start), Rumble::default(), "an erased effect stops");
    assert!(!motors.upload(2, FFEffectKind::Damper, 0), "effects a pad has no motor for are refused");
}

/// Needs access to /dev/uinput (`--ignored`).
#[cfg(test)]
#[test]
#[ignore]
fn real_linux_devices_receive_input() {
    let find = |name: &str| {
        std::thread::sleep(Duration::from_millis(500));
        evdev::enumerate().map(|(_, device)| device).find(|d| d.name() == Some(name))
    };
    super::host_linux::prepare().unwrap();
    for name in ["Desklasso keyboard", "Desklasso mouse", "Desklasso pointer"] {
        assert!(find(name).is_some(), "{name}");
    }
    let packet = |seq, event| InputPacket { seq, client_ts_us: 0, event };
    let mut held = super::HeldRemoteInputs::default();
    held.inject(&packet(1, InputEvent::Key { scan_code: 0x1e, pressed: true, modifiers: 0 }), None);
    assert!(find("Desklasso keyboard").unwrap().get_key_state().unwrap().contains(KeyCode::KEY_A));
    drop(held);
    let keys = find("Desklasso keyboard").unwrap().get_key_state().unwrap();
    assert!(!keys.contains(KeyCode::KEY_A), "a lost viewer must not leave keys pressed");

    let mut pad = HostGamepad::default();
    let state = InputEvent::GamepadState {
        index: 0, buttons: 0x1000, left_trigger: 255, right_trigger: 0,
        left_x: 32767, left_y: 0, right_x: 0, right_y: 0,
    };
    tokio::runtime::Runtime::new().unwrap().block_on(pad.receive(&packet(2, state))).unwrap();
    assert_eq!(pad.windows_port(), Some(1));
    let device = find("Microsoft X-Box 360 pad").unwrap();
    assert!(device.get_key_state().unwrap().contains(KeyCode::BTN_SOUTH));
    assert_eq!(device.get_abs_state().unwrap()[AbsoluteAxisCode::ABS_Z.0 as usize].value, 255);

    // A game makes the pad rumble, and the viewer is told.
    let path = evdev::enumerate()
        .find(|(_, d)| d.name() == Some("Microsoft X-Box 360 pad"))
        .unwrap()
        .0;
    let mut game = evdev::Device::open(path).unwrap();
    let mut effect = game
        .upload_ff_effect(evdev::FFEffectData {
            direction: 0,
            trigger: evdev::FFTrigger::default(),
            replay: evdev::FFReplay { length: 2000, delay: 0 },
            kind: FFEffectKind::Rumble { strong_magnitude: 0xffff, weak_magnitude: 0x8000 },
        })
        .unwrap();
    effect.play(1).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(pad.rumble(), Rumble { large: 255, small: 127, pad: 0 });
    effect.stop().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(pad.rumble(), Rumble::default());
}
