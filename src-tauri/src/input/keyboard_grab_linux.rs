//! Sends Super, Alt+Tab and other desktop shortcuts to the host while the stream window is in
//! front, like the keyboard hook on Windows. The window takes the whole keyboard, so the desktop
//! stops acting on shortcuts and every key reaches the viewer, which forwards it. On X11 that is a
//! keyboard grab; on Wayland GTK asks the compositor to stop handling shortcuts for the window,
//! which some desktops first confirm with the person.
use gtk::glib::SignalHandlerId;
use gtk::prelude::*;
use std::cell::RefCell;

struct Grab {
    id: u32,
    seat: gtk::gdk::Seat,
    window: gtk::ApplicationWindow,
    broken: SignalHandlerId,
}

thread_local! {
    static GRAB: RefCell<Option<Grab>> = const { RefCell::new(None) };
}

/// Takes the keyboard for `window`. Runs on GTK's main thread. `released` is called with the
/// capture id when the desktop takes the keyboard back by itself.
pub fn start(
    id: u32,
    window: gtk::ApplicationWindow,
    released: impl Fn(u32) + 'static,
) -> Result<(), String> {
    stop(0);
    let surface = window.window().ok_or("The stream window is not on screen yet")?;
    let seat = surface.display().default_seat().ok_or("No keyboard was found")?;
    let status = seat.grab(&surface, gtk::gdk::SeatCapabilities::KEYBOARD, false, None, None, None);
    if status != gtk::gdk::GrabStatus::Success {
        return Err(format!("The desktop would not hand over the keyboard ({status:?})"));
    }
    let broken = window.connect_grab_broken_event(move |_, _| {
        if let Some(grab) = GRAB.with(|slot| slot.borrow_mut().take()) {
            grab.window.disconnect(grab.broken);
            released(grab.id);
        }
        gtk::glib::Propagation::Proceed
    });
    GRAB.with(|slot| *slot.borrow_mut() = Some(Grab { id, seat, window, broken }));
    Ok(())
}

/// Gives the keyboard back. `id` 0 releases whatever capture is active.
pub fn stop(id: u32) {
    GRAB.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|grab| id == 0 || grab.id == id)
            && let Some(grab) = slot.take()
        {
            grab.window.disconnect(grab.broken);
            grab.seat.ungrab();
        }
    });
}

pub fn active() -> bool {
    GRAB.with(|slot| slot.borrow().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Needs an X server (`--ignored`, run under xvfb-run in CI).
    #[test]
    #[ignore]
    fn real_gtk_viewer_takes_and_gives_back_the_keyboard() {
        gtk::init().expect("an X server");
        let app = gtk::Application::new(None, Default::default());
        app.register(None::<&gtk::gio::Cancellable>).unwrap();
        let window = gtk::ApplicationWindow::new(&app);
        window.show_all();
        let pump = |for_ms: u64| {
            let until = Instant::now() + Duration::from_millis(for_ms);
            while Instant::now() < until {
                gtk::main_iteration_do(false);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        pump(300);
        let released = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = released.clone();
        start(7, window.clone(), move |id| seen.set(id)).expect("the keyboard is taken");
        assert!(active());

        // Another program can't take the keyboard while the viewer has it.
        use x11rb::connection::Connection as _;
        use x11rb::protocol::xproto::{ConnectionExt, GrabMode, GrabStatus};
        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        let other = conn
            .grab_keyboard(false, root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
            .unwrap()
            .reply()
            .unwrap();
        assert_eq!(other.status, GrabStatus::ALREADY_GRABBED);

        stop(99);
        assert!(active(), "another capture's release leaves this one alone");
        stop(7);
        assert!(!active());
        pump(100);
        let other = conn
            .grab_keyboard(false, root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
            .unwrap()
            .reply()
            .unwrap();
        assert_eq!(other.status, GrabStatus::SUCCESS, "the keyboard is given back");
        assert_eq!(released.get(), 0, "a release we asked for isn't reported as lost");
    }
}
