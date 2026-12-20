//! Thread priority on Linux, to match what Windows gives Desklasso's streaming threads.
//!
//! A program may lower its own priority but not raise it. Desktops run RealtimeKit for this,
//! the same service PipeWire and PulseAudio ask for their audio threads, so that is asked when
//! the kernel says no. It never gives realtime scheduling: a game or the desktop can't starve.
use std::time::Duration;

/// Windows' "highest" thread priority: capture and encode.
pub const HIGHEST: i32 = -10;
/// Windows' "above normal" thread priority: receiving packets.
pub const ABOVE_NORMAL: i32 = -5;

/// Raises the calling thread to `nice` (negative is sooner). Best effort.
pub fn raise_current_thread(nice: i32) -> bool {
    // SAFETY: gettid takes no arguments and cannot fail.
    let thread = unsafe { libc::syscall(libc::SYS_gettid) } as libc::id_t;
    // On Linux a thread id names one thread for setpriority.
    // SAFETY: plain integer arguments.
    if unsafe { libc::setpriority(libc::PRIO_PROCESS, thread, nice) } == 0 {
        return true;
    }
    let granted = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
        runtime
            .block_on(tokio::time::timeout(Duration::from_secs(2), ask_realtime_kit(thread.into(), nice)))
            .ok()?
            .inspect_err(|error| tracing::debug!(%error, "RealtimeKit did not raise priority"))
            .ok()
    })
    .join()
    .ok()
    .flatten()
    .is_some();
    granted && current_nice() == Some(nice)
}

async fn ask_realtime_kit(thread: u64, nice: i32) -> zbus::Result<()> {
    let bus = zbus::Connection::system().await?;
    bus.call_method(
        Some("org.freedesktop.RealtimeKit1"),
        "/org/freedesktop/RealtimeKit1",
        Some("org.freedesktop.RealtimeKit1"),
        "MakeThreadHighPriority",
        &(thread, nice),
    )
    .await?;
    Ok(())
}

fn current_nice() -> Option<i32> {
    // SAFETY: as above.
    let thread = unsafe { libc::syscall(libc::SYS_gettid) } as libc::id_t;
    // SAFETY: errno is read right after; -1 is also a valid nice value.
    unsafe {
        *libc::__errno_location() = 0;
        let nice = libc::getpriority(libc::PRIO_PROCESS, thread);
        (*libc::__errno_location() == 0).then_some(nice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowering_is_always_allowed_and_only_touches_this_thread() {
        let before = current_nice().unwrap();
        let lowered = std::thread::spawn(|| (raise_current_thread(5), current_nice())).join().unwrap();
        assert_eq!(lowered, (true, Some(5)));
        assert_eq!(current_nice(), Some(before));
    }

    /// Needs root or a running RealtimeKit; the CI runner has root.
    #[test]
    #[ignore]
    fn real_linux_streaming_threads_get_windows_priority() {
        let raised = std::thread::spawn(|| (raise_current_thread(HIGHEST), current_nice())).join().unwrap();
        assert_eq!(raised, (true, Some(HIGHEST)));
    }
}
