//! Opens a viewer's phone keyboard when a tap lands in a text field on a Linux host, as Windows
//! does with UI Automation. Linux desktops tell assistive tools which control has keyboard focus
//! over AT-SPI; Desklasso listens there and asks the focused control whether it takes text.
use crate::protocol::ControlMessage;
use futures_util::StreamExt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use zbus::Connection;
use zbus::OwnedObjectPath;

/// A tap, with where it landed in desktop pixels when the desktop can tell (X11).
pub type Tap = Option<(u32, Option<(i32, i32)>)>;

const EDITABLE: u32 = 7;
const ENABLED: u32 = 8;
const FOCUSED: u32 = 12;
const READ_ONLY: u32 = 42;

#[derive(Clone)]
struct Focus {
    sender: String,
    path: OwnedObjectPath,
    at: Instant,
}

pub fn watch_remote_taps(control: mpsc::Sender<ControlMessage>) -> watch::Sender<Tap> {
    let (sender, mut taps) = watch::channel::<Tap>(None);
    tauri::async_runtime::spawn(async move {
        let bus = match accessibility_bus().await {
            Ok(bus) => bus,
            Err(error) => {
                tracing::info!(%error, "no accessibility bus: the phone keyboard opens only by hand");
                return;
            }
        };
        let focus = Arc::new(Mutex::new(None::<Focus>));
        if let Err(error) = follow_focus(&bus, focus.clone()).await {
            tracing::info!(%error, "focus changes are not reported on this desktop");
            return;
        }
        while taps.changed().await.is_ok() {
            let tapped = Instant::now();
            // The window receiving the click needs time to apply keyboard focus.
            tokio::time::sleep(Duration::from_millis(70)).await;
            let Some((tap_id, point)) = *taps.borrow_and_update() else {
                continue;
            };
            let known = focus.lock().unwrap_or_else(|e| e.into_inner()).clone();
            // A field that had focus before Desklasso started listening never reported it, so look.
            let current = match known {
                Some(known) => Some(known),
                None => find_focus(&bus).await,
            };
            let editable = match current {
                Some(current) => editable_at(&bus, &current, point, tapped).await.unwrap_or(false),
                None => false,
            };
            if matches!(taps.has_changed(), Ok(false)) {
                let _ = control.try_send(ControlMessage::TextFocus { tap_id, editable });
            }
        }
    });
    sender
}

async fn accessibility_bus() -> zbus::Result<Connection> {
    let session = Connection::session().await?;
    let address: String = ask(&session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus", "GetAddress", &()).await?;
    zbus::connection::Builder::address(address.as_str()).build().await
}

/// One call to a program on the bus, given up on quickly so a hung program can't stall taps.
async fn ask<B, R>(bus: &Connection, to: &str, path: &str, interface: &str, method: &str, body: &B) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> serde::Deserialize<'d> + zbus::zvariant::Type,
{
    let reply = tokio::time::timeout(
        Duration::from_millis(300),
        bus.call_method(Some(to), path, Some(interface), method, body),
    )
    .await
    .map_err(|_| zbus::Error::Failure(format!("{to} did not answer {method}")))??;
    reply.body().deserialize()
}

/// Keeps the control that last got keyboard focus.
async fn follow_focus(bus: &Connection, focus: Arc<Mutex<Option<Focus>>>) -> zbus::Result<()> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.a11y.atspi.Event.Object")
        .member("StateChanged")
        .arg(0, "focused")
        .build()?;
    let mut events = zbus::MessageStream::for_match_rule(rule, bus, None).await?;
    // Programs only report focus while someone has asked for it.
    const REGISTRY: (&str, &str, &str) =
        ("org.a11y.atspi.Registry", "/org/a11y/atspi/registry", "org.a11y.atspi.Registry");
    let event = "object:state-changed:focused";
    let registered: zbus::Result<()> = ask(bus, REGISTRY.0, REGISTRY.1, REGISTRY.2, "RegisterEvent", &(event,)).await;
    if registered.is_err() {
        // Some versions of at-spi2-core take the properties wanted and the app as well.
        let _: () = ask(bus, REGISTRY.0, REGISTRY.1, REGISTRY.2, "RegisterEvent", &(event, Vec::<String>::new(), ""))
            .await?;
    }
    tauri::async_runtime::spawn(async move {
        while let Some(Ok(message)) = events.next().await {
            let header = message.header();
            let (Some(sender), Some(path)) = (header.sender(), header.path()) else {
                continue;
            };
            // The body's layout differs between at-spi2-core versions; the second field is 1 for "gained".
            let gained = message
                .body()
                .deserialize::<zbus::Structure>()
                .is_ok_and(|event| matches!(event.fields().get(1), Some(zbus::Variant::I32(1))));
            let mut current = focus.lock().unwrap_or_else(|e| e.into_inner());
            if gained {
                *current = Some(Focus {
                    sender: sender.to_string(),
                    path: path.clone().into(),
                    at: Instant::now(),
                });
            } else if current.as_ref().is_some_and(|c| c.sender == sender.as_str() && c.path.as_str() == path.as_str()) {
                *current = None;
            }
        }
    });
    Ok(())
}

type Objects = Vec<(String, OwnedObjectPath)>;

/// The focused control in the active window, searched for when no focus change was seen.
async fn find_focus(bus: &Connection) -> Option<Focus> {
    const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
    const ACTIVE: u32 = 1;
    let apps: Objects =
        ask(bus, "org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root", ACCESSIBLE, "GetChildren", &())
            .await
            .ok()?;
    for (app, app_path) in apps {
        let Ok(windows) = ask::<_, Objects>(bus, &app, app_path.as_str(), ACCESSIBLE, "GetChildren", &()).await else {
            continue;
        };
        for (owner, window) in windows {
            let Ok(state) = ask::<_, Vec<u32>>(bus, &owner, window.as_str(), ACCESSIBLE, "GetState", &()).await else {
                continue;
            };
            if !has_state(&state, ACTIVE) {
                continue;
            }
            // Match everything whose states include FOCUSED, searching the whole window.
            const ALL: i32 = 1;
            const CANONICAL: u32 = 1;
            let rule = (
                vec![1i32 << FOCUSED, 0],
                ALL,
                std::collections::HashMap::<String, String>::new(),
                ALL,
                Vec::<i32>::new(),
                ALL,
                Vec::<String>::new(),
                ALL,
                false,
            );
            let found: Objects =
                ask(bus, &owner, window.as_str(), "org.a11y.atspi.Collection", "GetMatches", &(rule, CANONICAL, 1i32, true))
                    .await
                    .ok()?;
            return found.into_iter().next().map(|(sender, path)| Focus { sender, path, at: Instant::now() });
        }
    }
    None
}

fn has_state(state: &[u32], bit: u32) -> bool {
    state.get((bit / 32) as usize).is_some_and(|word| word & (1 << (bit % 32)) != 0)
}

/// Whether the focused control takes text and is where the tap landed.
fn takes_tap(state: &[u32], extents: Option<(i32, i32, i32, i32)>, point: Option<(i32, i32)>, focused_after_tap: bool) -> bool {
    let has = |bit| has_state(state, bit);
    if !has(FOCUSED) || !has(ENABLED) || !has(EDITABLE) || has(READ_ONLY) {
        return false;
    }
    // Screen coordinates are only real on X11. On Wayland, focus that moved after the tap counts.
    match (point, extents) {
        (Some((x, y)), Some((left, top, width, height))) if width > 0 && height > 0 => {
            x >= left && x < left + width && y >= top && y < top + height
        }
        _ => focused_after_tap,
    }
}

async fn editable_at(bus: &Connection, focus: &Focus, point: Option<(i32, i32)>, tapped: Instant) -> zbus::Result<bool> {
    let (to, path) = (focus.sender.as_str(), focus.path.as_str());
    let state: Vec<u32> = ask(bus, to, path, "org.a11y.atspi.Accessible", "GetState", &()).await?;
    let extents = match point {
        Some(_) => ask(bus, to, path, "org.a11y.atspi.Component", "GetExtents", &(0u32,)).await.ok(),
        None => None,
    };
    Ok(takes_tap(&state, extents, point, focus.at >= tapped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_enabled_writable_field_under_the_tap_opens_the_keyboard() {
        let bits = |list: &[u32]| {
            let mut words = vec![0u32; 2];
            for bit in list {
                words[(bit / 32) as usize] |= 1 << (bit % 32);
            }
            words
        };
        let field = bits(&[EDITABLE, ENABLED, FOCUSED]);
        let at = Some((10, 10, 200, 30));
        assert!(takes_tap(&field, at, Some((50, 20)), false));
        assert!(!takes_tap(&field, at, Some((50, 80)), true), "the tap missed the field");
        assert!(!takes_tap(&bits(&[EDITABLE, ENABLED, FOCUSED, READ_ONLY]), at, Some((50, 20)), true));
        assert!(!takes_tap(&bits(&[EDITABLE, FOCUSED]), at, Some((50, 20)), true), "greyed out");
        assert!(!takes_tap(&bits(&[ENABLED, FOCUSED]), at, Some((50, 20)), true), "not text");
        // Wayland: no screen position, so it depends on focus arriving after the tap.
        assert!(takes_tap(&field, None, None, true));
        assert!(!takes_tap(&field, None, None, false));
    }

    /// Needs an X server and a running accessibility bus (`at-spi-bus-launcher`), as CI sets up.
    #[test]
    #[ignore]
    fn real_gtk_tap_on_a_text_field_opens_the_phone_keyboard() {
        use gtk::prelude::*;
        gtk::init().expect("an X server");
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let entry = gtk::Entry::new();
        let label = gtk::Button::with_label("Not text");
        layout.pack_start(&entry, false, false, 0);
        layout.pack_start(&label, false, false, 0);
        window.add(&layout);
        window.move_(0, 0);
        window.show_all();
        let pump = |for_ms: u64| {
            let until = Instant::now() + Duration::from_millis(for_ms);
            while Instant::now() < until {
                gtk::main_iteration_do(false);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        pump(500);
        // Xvfb has no window manager, so ask for keyboard focus once the window is on screen.
        window.present();
        pump(300);

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (control, mut answers) = mpsc::channel(8);
        let taps = runtime.block_on(async { watch_remote_taps(control) });
        pump(1500);
        let centre = |widget: &gtk::Widget| {
            let (_, x, y) = widget.window().unwrap().origin();
            let size = widget.allocation();
            (x + size.x() + size.width() / 2, y + size.y() + size.height() / 2)
        };
        let mut ask = |id: u32, widget: &gtk::Widget| {
            widget.grab_focus();
            pump(50);
            let point = centre(widget);
            taps.send_replace(Some((id, Some(point))));
            let until = Instant::now() + Duration::from_secs(3);
            loop {
                pump(20);
                if let Ok(ControlMessage::TextFocus { tap_id, editable }) = answers.try_recv() {
                    assert_eq!(tap_id, id);
                    return editable;
                }
                assert!(Instant::now() < until, "no answer for tap {id}");
            }
        };
        assert!(ask(1, entry.upcast_ref()), "a text field opens the keyboard");
        assert!(!ask(2, label.upcast_ref()), "a button does not");
        entry.set_editable(false);
        assert!(!ask(3, entry.upcast_ref()), "a read-only field does not");
        drop(runtime);
    }
}
