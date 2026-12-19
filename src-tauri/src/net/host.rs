//! Shared limits and events for viewers joining a hosted session.

use serde::Serialize;

pub(crate) const MAX_PLAYERS: usize = 4;
pub(crate) const HOST_FULL_CODE: u32 = 403;
pub(crate) const HOST_FULL_REASON: &[u8] = b"Host is full (4/4)";

pub(crate) const PLAYER_PRESENCE_EVENT: &str = "vmax://player-presence";

/// What a guest may use on the host. All false means they can only watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Limits {
    pub keyboard: bool,
    pub mouse: bool,
    pub controller: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PlayerPresence {
    pub slot: usize,
    pub joined: bool,
    /// Set by the one-time link this guest came with.
    pub limits: Option<Limits>,
}
