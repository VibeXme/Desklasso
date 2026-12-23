//! Spreads the stream window over several monitors, for one host screen on each.

use std::sync::Mutex;
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};

/// Where the window was before.
static BEFORE: Mutex<Option<(PhysicalPosition<i32>, PhysicalSize<u32>, bool)>> = Mutex::new(None);

type Edges = [i32; 4];

/// The first `count` monitors, main one first and then left to right, and the area around them.
fn choose(mut monitors: Vec<Edges>, count: usize) -> Option<(Edges, Vec<Edges>)> {
    // Windows puts the main monitor at (0, 0).
    monitors.sort_by_key(|&[left, top, ..]| ((left, top) != (0, 0), left, top));
    monitors.truncate(count);
    let around = monitors.iter().copied().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
    (monitors.len() > 1).then_some((around, monitors))
}

/// Covers `count` monitors and returns where each is inside the window, or puts the window
/// back for a count of 0. Empty when there are not two monitors.
#[tauri::command]
pub async fn span_monitors(window: WebviewWindow, count: usize) -> Result<Vec<Edges>, String> {
    let text = |error: tauri::Error| error.to_string();
    if count == 0 {
        let before = BEFORE.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((position, size, maximized)) = before {
            place(&window, position, size).await?;
            if maximized {
                window.maximize().map_err(text)?;
            }
        }
        return Ok(Vec::new());
    }
    let monitors = window.available_monitors().map_err(text)?.iter().map(|monitor| {
        let (at, size) = (monitor.position(), monitor.size());
        [at.x, at.y, at.x + size.width as i32, at.y + size.height as i32]
    }).collect();
    let Some((around, monitors)) = choose(monitors, count) else { return Ok(Vec::new()) };
    let maximized = window.is_maximized().map_err(text)?;
    if maximized {
        window.unmaximize().map_err(text)?;
    }
    let now = (window.inner_position().map_err(text)?, window.inner_size().map_err(text)?, maximized);
    BEFORE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(now);
    let size = PhysicalSize::new((around[2] - around[0]) as u32, (around[3] - around[1]) as u32);
    place(&window, PhysicalPosition::new(around[0], around[1]), size).await?;
    // In front of everything, but not kept there: Alt+Tab still leads to other apps.
    window.set_focus().map_err(text)?;
    Ok(monitors.into_iter().map(|[left, top, right, bottom]| [left - around[0], top - around[1], right - around[0], bottom - around[1]]).collect())
}

async fn place(window: &WebviewWindow, position: PhysicalPosition<i32>, size: PhysicalSize<u32>) -> Result<(), String> {
    // Crossing to a monitor with another scale resizes the window, so once is not enough.
    for _ in 0..3 {
        // The window has an invisible border, and `position` is where its content goes.
        let (outer, inner) = (window.outer_position().map_err(|e| e.to_string())?, window.inner_position().map_err(|e| e.to_string())?);
        window.set_position(PhysicalPosition::new(position.x - (inner.x - outer.x), position.y - (inner.y - outer.y))).map_err(|e| e.to_string())?;
        window.set_size(size).map_err(|e| e.to_string())?;
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        if window.inner_size().is_ok_and(|now| now == size) && window.inner_position().is_ok_and(|now| now == position) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn the_main_monitor_comes_first_and_one_is_not_enough() {
    let (main, left, right) = ([0, 0, 2560, 1440], [-1920, 200, 0, 1280], [2560, 247, 3640, 2167]);
    assert_eq!(choose(vec![right, left, main], 2), Some(([-1920, 0, 2560, 1440], vec![main, left])));
    assert_eq!(choose(vec![right, main], 5), Some(([0, 0, 3640, 2167], vec![main, right])));
    assert_eq!(choose(vec![main], 2), None);
}
