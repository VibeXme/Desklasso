//! Remote keyboard and mouse on a Linux host, through kernel virtual devices (uinput).
//! One path covers X11 and Wayland; the desktop sees ordinary hardware.
use super::DesktopArea;
use crate::protocol::{InputEvent, PEN_BARREL, PEN_CONTACT, PEN_ERASER, PEN_IN_RANGE, TouchAction};
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, EventType, InputEvent as Raw, InputId,
    KeyCode, RelativeAxisCode, UinputAbsSetup,
};
use std::sync::Mutex;

/// Range of the absolute pointer, the same one virtual machines use for their tablets.
const ABS_MAX: i32 = 32767;

struct Devices {
    keyboard: VirtualDevice,
    mouse: VirtualDevice,
    /// Separate from `mouse`: a device with both relative and absolute axes is read as a joystick.
    pointer: VirtualDevice,
    /// A drawing tablet, made for the first guest with a pen.
    tablet: Option<VirtualDevice>,
}

static DEVICES: Mutex<Option<Devices>> = Mutex::new(None);

pub const PERMISSION_HELP: &str = "Viewers can watch but not control this PC: Desklasso may not use /dev/uinput. Press \"Install controller driver\" on the Host page, then sign out and back in.";

fn open() -> std::io::Result<Devices> {
    let id = |product| InputId::new(BusType::BUS_VIRTUAL, 0x1209, product, 1);
    let buttons: AttributeSet<KeyCode> = BUTTONS.into_iter().collect();
    let axis = |code| UinputAbsSetup::new(code, AbsInfo::new(0, 0, ABS_MAX, 0, 0, 0));
    Ok(Devices {
        keyboard: VirtualDevice::builder()?
            .name("Desklasso keyboard")
            .input_id(id(1))
            // Every ordinary key; buttons start at 0x100.
            .with_keys(&(1..=248).map(KeyCode).collect::<AttributeSet<KeyCode>>())?
            .build()?,
        mouse: VirtualDevice::builder()?
            .name("Desklasso mouse")
            .input_id(id(2))
            .with_keys(&buttons)?
            .with_relative_axes(
                &[
                    RelativeAxisCode::REL_X,
                    RelativeAxisCode::REL_Y,
                    RelativeAxisCode::REL_WHEEL,
                    RelativeAxisCode::REL_HWHEEL,
                    RelativeAxisCode::REL_WHEEL_HI_RES,
                    RelativeAxisCode::REL_HWHEEL_HI_RES,
                ]
                .into_iter()
                .collect::<AttributeSet<RelativeAxisCode>>(),
            )?
            .build()?,
        pointer: VirtualDevice::builder()?
            .name("Desklasso pointer")
            .input_id(id(3))
            .with_keys(&buttons)?
            .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_X))?
            .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_Y))?
            .build()?,
        tablet: None,
    })
}

fn open_tablet() -> std::io::Result<VirtualDevice> {
    // Without a size in units per millimetre the desktop refuses a tablet.
    let axis = |code, from, to, per_mm| UinputAbsSetup::new(code, AbsInfo::new(0, from, to, 0, 0, per_mm));
    let tools = [KeyCode::BTN_TOOL_PEN, KeyCode::BTN_TOOL_RUBBER, KeyCode::BTN_TOUCH, KeyCode::BTN_STYLUS];
    VirtualDevice::builder()?
        .name("Desklasso pen")
        .input_id(InputId::new(BusType::BUS_VIRTUAL, 0x1209, 4, 1))
        .with_keys(&tools.into_iter().collect::<AttributeSet<KeyCode>>())?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_X, 0, ABS_MAX, 100))?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_Y, 0, ABS_MAX, 100))?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_PRESSURE, 0, 1024, 0))?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_TILT_X, -90, 90, 57))?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_TILT_Y, -90, 90, 57))?
        .build()
}

/// Creates the devices ahead of the first event: the desktop needs a moment to notice them.
pub fn prepare() -> Result<(), String> {
    with_devices(|_| Ok(())).map_err(|error| format!("{PERMISSION_HELP} ({error})"))
}

static GUEST_KEY: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Called before a key goes down for a guest.
pub(super) fn typing_for_a_guest() {
    *GUEST_KEY.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
}

pub(super) fn typed_for_a_guest_within(time: std::time::Duration) -> bool {
    GUEST_KEY.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed() < time)
}

fn with_devices(f: impl FnOnce(&mut Devices) -> std::io::Result<()>) -> std::io::Result<()> {
    let mut slot = DEVICES.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(open()?);
    }
    slot.as_mut().map_or(Ok(()), f)
}

const BUTTONS: [KeyCode; 5] = [
    KeyCode::BTN_LEFT,
    KeyCode::BTN_MIDDLE,
    KeyCode::BTN_RIGHT,
    KeyCode::BTN_SIDE,
    KeyCode::BTN_EXTRA,
];

fn key(code: KeyCode, pressed: bool) -> Raw {
    Raw::new(EventType::KEY.0, code.0, i32::from(pressed))
}

fn rel(code: RelativeAxisCode, value: i32) -> Raw {
    Raw::new(EventType::RELATIVE.0, code.0, value)
}

/// AT set 1 scan code to Linux key code. Plain codes are the same number up to F12.
pub(super) fn key_code(scan: u32) -> Option<KeyCode> {
    let code = match scan {
        0x45 => 119, // Pause, as the Windows viewer sends it
        0x01..=0x53 | 0x56..=0x58 => scan as u16,
        0x70 => 93,   // Katakana/Hiragana
        0x73 => 89,   // Ro
        0x79 => 92,   // Henkan
        0x7b => 94,   // Muhenkan
        0x7d => 124,  // Yen
        0xe010 => 165, // previous track
        0xe019 => 163, // next track
        0xe01c => 96,  // numpad Enter
        0xe01d => 97,  // right Ctrl
        0xe020 => 113, // mute
        0xe022 => 164, // play/pause
        0xe024 => 166, // stop
        0xe02e => 114, // volume down
        0xe030 => 115, // volume up
        0xe035 => 98,  // numpad /
        0xe037 => 99,  // Print Screen
        0xe038 => 100, // right Alt
        0xe045 => 69,  // Num Lock
        0xe047..=0xe049 => (scan - 0xe047) as u16 + 102, // Home, Up, Page Up
        0xe04b => 105, // Left
        0xe04d => 106, // Right
        0xe04f..=0xe053 => (scan - 0xe04f) as u16 + 107, // End, Down, Page Down, Insert, Delete
        0xe05b..=0xe05d => (scan - 0xe05b) as u16 + 125, // Super, right Super, Menu
        _ => return None,
    };
    Some(KeyCode(code))
}

/// Key and Shift state that type `character` on a US layout.
fn typed_key(character: char) -> Option<(KeyCode, bool)> {
    const ROWS: [(&str, &str, u16); 4] = [
        ("1234567890-=", "!@#$%^&*()_+", 2),
        ("qwertyuiop[]", "QWERTYUIOP{}", 16),
        ("asdfghjkl;'`", "ASDFGHJKL:\"~", 30),
        ("\\zxcvbnm,./", "|ZXCVBNM<>?", 43),
    ];
    match character {
        ' ' => return Some((KeyCode::KEY_SPACE, false)),
        '\n' | '\r' => return Some((KeyCode::KEY_ENTER, false)),
        '\t' => return Some((KeyCode::KEY_TAB, false)),
        '\u{8}' => return Some((KeyCode::KEY_BACKSPACE, false)),
        _ => {}
    }
    ROWS.iter().find_map(|(plain, shifted, first)| {
        let find = |row: &str| row.chars().position(|c| c == character);
        find(plain)
            .map(|at| (at, false))
            .or_else(|| find(shifted).map(|at| (at, true)))
            .map(|(at, shift)| (KeyCode(first + at as u16), shift))
    })
}

fn absolute(x_norm: f32, y_norm: f32, area: Option<DesktopArea>) -> [Raw; 2] {
    let area = area.unwrap_or_default();
    let axis = |code: AbsoluteAxisCode, norm: f32, start: f32, size: f32| {
        let at = start + norm.clamp(0.0, 1.0) * size;
        Raw::new(
            EventType::ABSOLUTE.0,
            code.0,
            (at.clamp(0.0, 1.0) * ABS_MAX as f32).round() as i32,
        )
    };
    [
        axis(AbsoluteAxisCode::ABS_X, x_norm, area.x, area.width),
        axis(AbsoluteAxisCode::ABS_Y, y_norm, area.y, area.height),
    ]
}

/// Remainder of wheel movement smaller than one notch, for programs without smooth scrolling.
static WHEEL: Mutex<[i32; 2]> = Mutex::new([0; 2]);

fn wheel(delta: i32, axis: usize, hi_res: RelativeAxisCode, notch: RelativeAxisCode) -> Vec<Raw> {
    let mut rest = WHEEL.lock().unwrap_or_else(|e| e.into_inner());
    let total = rest[axis] + delta;
    rest[axis] = total % 120;
    vec![rel(hi_res, delta), rel(notch, total / 120)]
}

/// Types `character` on the virtual keyboard, as a US layout would. The last resort for text.
pub(super) fn type_us(character: char) {
    let Some((code, shift)) = typed_key(character) else {
        return;
    };
    let _ = with_devices(|devices| {
        if shift {
            devices.keyboard.emit(&[key(KeyCode::KEY_LEFTSHIFT, true)])?;
        }
        devices.keyboard.emit(&[key(code, true)])?;
        devices.keyboard.emit(&[key(code, false)])?;
        if shift {
            devices.keyboard.emit(&[key(KeyCode::KEY_LEFTSHIFT, false)])?;
        }
        Ok(())
    });
}

pub(super) fn inject(event: &InputEvent, area: Option<DesktopArea>) -> bool {
    with_devices(|devices| match *event {
        InputEvent::Pen { x_norm, y_norm, pressure, tilt_x, tilt_y, state } => {
            if devices.tablet.is_none() {
                devices.tablet = Some(open_tablet()?);
            }
            let Some(tablet) = devices.tablet.as_mut() else { return Ok(()) };
            let near = state & (PEN_IN_RANGE | PEN_CONTACT) != 0;
            let down = state & PEN_CONTACT != 0;
            let rubber = state & PEN_ERASER != 0;
            let axis = |code: AbsoluteAxisCode, value: i32| Raw::new(EventType::ABSOLUTE.0, code.0, value);
            // A pen that is lifted because its guest left stays where it was.
            let mut events = if near { absolute(x_norm, y_norm, area).to_vec() } else { Vec::new() };
            events.extend([
                axis(AbsoluteAxisCode::ABS_PRESSURE, if down { i32::from(pressure.clamp(1, 1024)) } else { 0 }),
                axis(AbsoluteAxisCode::ABS_TILT_X, i32::from(tilt_x).clamp(-90, 90)),
                axis(AbsoluteAxisCode::ABS_TILT_Y, i32::from(tilt_y).clamp(-90, 90)),
                key(KeyCode::BTN_TOOL_PEN, near && !rubber),
                key(KeyCode::BTN_TOOL_RUBBER, near && rubber),
                key(KeyCode::BTN_TOUCH, down),
                key(KeyCode::BTN_STYLUS, state & PEN_BARREL != 0),
            ]);
            tablet.emit(&events)
        }
        InputEvent::MouseMoveRel { dx, dy } => devices.mouse.emit(&[
            rel(RelativeAxisCode::REL_X, dx),
            rel(RelativeAxisCode::REL_Y, dy),
        ]),
        InputEvent::MouseMoveAbs { x_norm, y_norm } => {
            devices.pointer.emit(&absolute(x_norm, y_norm, area))
        }
        InputEvent::TouchPointer { x_norm, y_norm, action, .. } => {
            devices.pointer.emit(&absolute(x_norm, y_norm, area))?;
            let (button, states): (_, &[bool]) = match action {
                TouchAction::Tap => (KeyCode::BTN_LEFT, &[true, false]),
                TouchAction::Down => (KeyCode::BTN_LEFT, &[true]),
                TouchAction::Up => (KeyCode::BTN_LEFT, &[false]),
                TouchAction::Context => (KeyCode::BTN_RIGHT, &[true, false]),
                TouchAction::Drag => return Ok(()),
            };
            for &pressed in states {
                devices.mouse.emit(&[key(button, pressed)])?;
            }
            Ok(())
        }
        InputEvent::MouseButton { button, pressed } => match BUTTONS.get(usize::from(button)) {
            Some(&code) => devices.mouse.emit(&[key(code, pressed)]),
            None => Ok(()),
        },
        InputEvent::MouseWheel { delta_x, delta_y } => {
            let mut events = Vec::new();
            if delta_y != 0 {
                events.extend(wheel(-i32::from(delta_y), 0, RelativeAxisCode::REL_WHEEL_HI_RES, RelativeAxisCode::REL_WHEEL));
            }
            if delta_x != 0 {
                events.extend(wheel(i32::from(delta_x), 1, RelativeAxisCode::REL_HWHEEL_HI_RES, RelativeAxisCode::REL_HWHEEL));
            }
            devices.mouse.emit(&events)
        }
        InputEvent::Key { scan_code, pressed, .. } => match key_code(scan_code) {
            Some(code) => {
                if pressed {
                    typing_for_a_guest();
                }
                devices.keyboard.emit(&[key(code, pressed)])
            }
            None => Ok(()),
        },
        InputEvent::Unicode { codepoint } => {
            if let Some(character) = char::from_u32(codepoint) {
                super::type_linux::type_char(character);
            }
            Ok(())
        }
        InputEvent::GamepadState { .. } => Ok(()),
    })
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_codes_and_typed_text_reach_the_right_keys() {
        for (scan, code) in [
            (0x01, KeyCode::KEY_ESC),
            (0x1e, KeyCode::KEY_A),
            (0x58, KeyCode::KEY_F12),
            (0xe048, KeyCode::KEY_UP),
            (0xe050, KeyCode::KEY_DOWN),
            (0xe051, KeyCode::KEY_PAGEDOWN),
            (0xe053, KeyCode::KEY_DELETE),
            (0xe05b, KeyCode::KEY_LEFTMETA),
            (0xe05d, KeyCode::KEY_COMPOSE),
        ] {
            assert_eq!(key_code(scan), Some(code), "{scan:#x}");
        }
        assert_eq!(key_code(0), None);
        for (character, code, shift) in [
            ('a', KeyCode::KEY_A, false),
            ('Z', KeyCode::KEY_Z, true),
            ('0', KeyCode::KEY_0, false),
            ('@', KeyCode::KEY_2, true),
            ('`', KeyCode::KEY_GRAVE, false),
            ('|', KeyCode::KEY_BACKSLASH, true),
            ('?', KeyCode::KEY_SLASH, true),
        ] {
            assert_eq!(typed_key(character), Some((code, shift)), "{character}");
        }
        assert_eq!(typed_key('é'), None);
    }

    #[test]
    fn positions_stay_on_the_shared_monitor() {
        // The right one of two equal monitors.
        let right = DesktopArea { x: 0.5, y: 0.0, width: 0.5, height: 1.0 };
        let at = |x, y| absolute(x, y, Some(right)).map(|event| event.value());
        assert_eq!(at(0.0, 0.0), [16384, 0]);
        assert_eq!(at(1.0, 1.0), [ABS_MAX, ABS_MAX]);
        assert_eq!(absolute(1.0, 0.0, None).map(|e| e.value()), [ABS_MAX, 0]);
    }

    #[test]
    fn small_wheel_steps_add_up_to_notches() {
        let notches = |delta| wheel(delta, 0, RelativeAxisCode::REL_WHEEL_HI_RES, RelativeAxisCode::REL_WHEEL)[1].value();
        assert_eq!([notches(60), notches(60), notches(-120)], [0, 1, -1]);
    }
}
