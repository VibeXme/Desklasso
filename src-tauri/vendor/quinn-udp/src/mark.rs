//! Added by Desklasso, see VENDORED.md.

/// The DSCP bits (already shifted past ECN) for every packet this crate sends. 0 leaves them unmarked.
#[cfg(not(windows))]
pub static TOS: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// Windows marks by flow, not by packet, so Desklasso has to know each socket and destination.
#[cfg(windows)]
pub struct Hooks {
    /// A new socket, whose number an earlier, closed one may have had.
    pub open: fn(u64),
    /// Called before each send.
    pub send: fn(u64, std::net::SocketAddr),
}

#[cfg(windows)]
pub static HOOKS: std::sync::OnceLock<Hooks> = std::sync::OnceLock::new();
