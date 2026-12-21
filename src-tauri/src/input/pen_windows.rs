//! A guest's pen, with pressure and tilt, as a real pen on this PC (Windows 10 1809 and newer).
use crate::protocol::{InputEvent, PEN_BARREL, PEN_CONTACT, PEN_ERASER, PEN_IN_RANGE};
use std::sync::Mutex;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, HSYNTHETICPOINTERDEVICE, POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP,
    POINTER_FLAG_UPDATE, POINTER_FLAGS, POINTER_INFO, POINTER_PEN_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PEN_FLAG_BARREL, PEN_FLAG_ERASER, PEN_FLAG_INVERTED, PEN_MASK_PRESSURE, PEN_MASK_TILT_X, PEN_MASK_TILT_Y, PT_PEN,
};

struct Pen {
    device: HSYNTHETICPOINTERDEVICE,
    at: POINT,
    contact: bool,
}
// Windows lets any thread of the program use the device; the lock keeps it to one at a time.
unsafe impl Send for Pen {}

/// Made for the first pen event and kept: programs notice a new pen only after a moment.
static PEN: Mutex<Option<Pen>> = Mutex::new(None);

/// What Windows must be told to get from one state of the tip to the next.
fn steps(was_down: bool, state: u8) -> Vec<POINTER_FLAGS> {
    let down = state & PEN_CONTACT != 0;
    let near = down || state & PEN_IN_RANGE != 0;
    let mut steps = Vec::new();
    match (was_down, down) {
        (false, true) => steps.push(POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_DOWN),
        (true, true) => steps.push(POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_UPDATE),
        (true, false) => steps.push(POINTER_FLAG_INRANGE | POINTER_FLAG_UP),
        (false, false) if near => steps.push(POINTER_FLAG_INRANGE | POINTER_FLAG_UPDATE),
        _ => {}
    }
    if !near {
        steps.push(POINTER_FLAG_UPDATE);
    }
    steps
}

pub fn inject(event: &InputEvent, bounds: Option<RECT>) -> bool {
    let InputEvent::Pen { x_norm, y_norm, pressure, tilt_x, tilt_y, state } = *event else { return true };
    let mut slot = PEN.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        match unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_DEFAULT) } {
            Ok(device) => *slot = Some(Pen { device, at: POINT::default(), contact: false }),
            Err(error) => {
                tracing::warn!(%error, "this PC cannot take a pen");
                return false;
            }
        }
    }
    let Some(pen) = slot.as_mut() else { return false };
    // A pen that is lifted because its guest left stays where it was.
    if state != 0 {
        pen.at = super::desktop_point(x_norm, y_norm, bounds);
    }
    let mut buttons = 0;
    if state & PEN_BARREL != 0 {
        buttons |= PEN_FLAG_BARREL;
    }
    if state & PEN_ERASER != 0 {
        buttons |= PEN_FLAG_INVERTED | if state & PEN_CONTACT != 0 { PEN_FLAG_ERASER } else { 0 };
    }
    let mut accepted = true;
    for flags in steps(pen.contact, state) {
        let info = POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: POINTER_TYPE_INFO_0 {
                penInfo: POINTER_PEN_INFO {
                    pointerInfo: POINTER_INFO {
                        pointerType: PT_PEN,
                        pointerFlags: flags,
                        ptPixelLocation: pen.at,
                        ..Default::default()
                    },
                    penFlags: buttons,
                    penMask: PEN_MASK_PRESSURE | PEN_MASK_TILT_X | PEN_MASK_TILT_Y,
                    pressure: u32::from(pressure.min(1024)),
                    tiltX: i32::from(tilt_x).clamp(-90, 90),
                    tiltY: i32::from(tilt_y).clamp(-90, 90),
                    ..Default::default()
                },
            },
        };
        accepted &= unsafe { InjectSyntheticPointerInput(pen.device, &[info]) }.is_ok();
    }
    // A refused step leaves Windows without a tip on the screen: the next one puts it down again.
    pen.contact = accepted && state & PEN_CONTACT != 0;
    accepted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tip_goes_down_once_and_is_lifted_before_it_leaves() {
        assert_eq!(steps(false, PEN_IN_RANGE), [POINTER_FLAG_INRANGE | POINTER_FLAG_UPDATE]);
        assert!(steps(false, PEN_CONTACT)[0].contains(POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE));
        assert!(!steps(true, PEN_CONTACT)[0].contains(POINTER_FLAG_DOWN));
        assert_eq!(steps(true, 0), [POINTER_FLAG_INRANGE | POINTER_FLAG_UP, POINTER_FLAG_UPDATE]);
    }

    #[test]
    #[ignore = "hovers a pen over the middle of the screen for a moment"]
    fn live_windows_takes_the_pen_from_any_thread() {
        let pen = |state| InputEvent::Pen { x_norm: 0.5, y_norm: 0.5, pressure: 0, tilt_x: 10, tilt_y: -10, state };
        assert!(inject(&pen(PEN_IN_RANGE), None));
        assert!(std::thread::spawn(move || inject(&pen(PEN_IN_RANGE), None)).join().unwrap());
        assert!(inject(&pen(0), None));
    }
}
