//! Virtual Xbox 360 controllers on a Linux host (uinput). Same interface as the Windows one.
// shortcut: no rumble, add force feedback uploads to the virtual device when someone needs it.
use crate::haptics::Rumble;
use crate::protocol::{InputEvent, InputPacket};
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, EventType, InputEvent as Raw, InputId,
    KeyCode, UinputAbsSetup,
};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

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
    device: VirtualDevice,
    port: u8,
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
        let used = PORTS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| Some(used | (used + 1)))
            .unwrap_or_default();
        Ok(Self { device, port: used.trailing_ones() as u8 })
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

/// True when VmaX may create virtual devices.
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
        Rumble::default()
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
            if let Err(error) = target.device.emit(&events(report)) {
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
    for name in ["VmaX keyboard", "VmaX mouse", "VmaX pointer"] {
        assert!(find(name).is_some(), "{name}");
    }
    let packet = |seq, event| InputPacket { seq, client_ts_us: 0, event };
    let mut held = super::HeldRemoteInputs::default();
    held.inject(&packet(1, InputEvent::Key { scan_code: 0x1e, pressed: true, modifiers: 0 }), None);
    assert!(find("VmaX keyboard").unwrap().get_key_state().unwrap().contains(KeyCode::KEY_A));
    drop(held);
    let keys = find("VmaX keyboard").unwrap().get_key_state().unwrap();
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
}
