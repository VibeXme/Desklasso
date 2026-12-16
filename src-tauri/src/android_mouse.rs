//! A USB or Bluetooth mouse on an Android viewer, captured by tools/VmaxPointer.kt.
//! Its counts come straight here from Java, skipping the page and its IPC hop.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use jni::JNIEnv;
use jni::objects::JClass;
use jni::sys::{jboolean, jint};
use tokio::sync::mpsc;

use crate::input::now_unix_us;
use crate::network::SessionTx;
use crate::protocol::{InputEvent, InputPacket};

static EVENTS: Mutex<Option<mpsc::UnboundedSender<InputEvent>>> = Mutex::new(None);

/// Starts forwarding captured mouse input to whichever stream is active.
pub fn start(active_tx: Arc<tokio::sync::Mutex<Option<SessionTx>>>, seq: Arc<AtomicU64>) {
    let mut sender = EVENTS.lock().unwrap_or_else(|error| error.into_inner());
    if sender.as_ref().is_some_and(|sender| !sender.is_closed()) {
        return;
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<InputEvent>();
    *sender = Some(tx);
    tauri::async_runtime::spawn(async move {
        while let Some(first) = rx.recv().await {
            let mut batch = vec![first];
            while let Ok(event) = rx.try_recv() {
                batch.push(event);
            }
            let Some(session) = active_tx.lock().await.clone() else {
                continue;
            };
            for event in merge_moves(batch) {
                let packet = InputPacket {
                    seq: seq.fetch_add(1, Ordering::Relaxed),
                    client_ts_us: now_unix_us(),
                    event,
                };
                // Movement adds up, so it waits for room rather than being dropped.
                if session.input_tx.send(packet).await.is_err() {
                    break;
                }
            }
        }
    });
}

/// Movement that queued while the last send waited goes out as one move. Button and
/// wheel events keep their place, so a click lands where the mouse was.
fn merge_moves(batch: Vec<InputEvent>) -> Vec<InputEvent> {
    let mut merged: Vec<InputEvent> = Vec::with_capacity(batch.len());
    for event in batch {
        if let InputEvent::MouseMoveRel { dx, dy } = event
            && let Some(InputEvent::MouseMoveRel { dx: x, dy: y }) = merged.last_mut()
        {
            *x = x.saturating_add(dx);
            *y = y.saturating_add(dy);
            continue;
        }
        merged.push(event);
    }
    merged
}

fn push(event: InputEvent) {
    if let Ok(sender) = EVENTS.lock()
        && let Some(sender) = sender.as_ref()
    {
        let _ = sender.send(event);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vmax_app_VmaxPointer_nativeMove(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    dx: jint,
    dy: jint,
) {
    push(InputEvent::MouseMoveRel { dx, dy });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vmax_app_VmaxPointer_nativeButton(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    button: jint,
    pressed: jboolean,
) {
    if let Ok(button) = u8::try_from(button) {
        push(InputEvent::MouseButton {
            button,
            pressed: pressed != 0,
        });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vmax_app_VmaxPointer_nativeWheel(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    dx: jint,
    dy: jint,
) {
    let clamp = |value: jint| value.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
    push(InputEvent::MouseWheel {
        delta_x: clamp(dx),
        delta_y: clamp(dy),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_moves_merge_around_clicks() {
        let click = InputEvent::MouseButton { button: 0, pressed: true };
        let merged = merge_moves(vec![
            InputEvent::MouseMoveRel { dx: 3, dy: -1 },
            InputEvent::MouseMoveRel { dx: 2, dy: -4 },
            click,
            InputEvent::MouseMoveRel { dx: 1, dy: 1 },
        ]);
        assert_eq!(
            merged,
            vec![
                InputEvent::MouseMoveRel { dx: 5, dy: -5 },
                click,
                InputEvent::MouseMoveRel { dx: 1, dy: 1 },
            ]
        );
    }
}
