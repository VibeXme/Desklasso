//! Exclusive input: one person at a time has the host's keyboard and mouse, and the host's own
//! hands always come first.
use std::time::{Duration, Instant};

/// Someone else may take over this long after the last input.
pub const IDLE: Duration = Duration::from_millis(1_000);

#[derive(Default)]
pub struct InputTurn {
    holder: Option<(usize, Instant)>,
}

impl InputTurn {
    /// Whether this guest's input goes through. `holding` says if the guest whose turn it is
    /// still holds a key or button down; `host` is when the host last used its own devices.
    pub fn admit(&mut self, slot: usize, now: Instant, holding: bool, host: Option<Instant>) -> bool {
        if host_active(now, host) {
            self.holder = None;
            return false;
        }
        if let Some((holder, last)) = self.holder
            && holder != slot
            && (holding || now.saturating_duration_since(last) < IDLE)
        {
            return false;
        }
        self.holder = Some((slot, now));
        true
    }

    /// Who has the keyboard and mouse right now.
    pub fn holder(&self, now: Instant, holding: bool, host: Option<Instant>) -> Option<usize> {
        self.holder
            .filter(|(_, last)| holding || now.saturating_duration_since(*last) < IDLE)
            .map(|(slot, _)| slot)
            .filter(|_| !host_active(now, host))
    }

    /// The last one who had the turn, even if it is over.
    pub fn last(&self) -> Option<usize> {
        self.holder.map(|(slot, _)| slot)
    }

    pub fn leave(&mut self, slot: usize) {
        if self.last() == Some(slot) {
            self.holder = None;
        }
    }
}

pub fn host_active(now: Instant, host: Option<Instant>) -> bool {
    host.is_some_and(|at| now.saturating_duration_since(at) < IDLE)
}

#[cfg(test)]
#[test]
fn one_person_at_a_time_and_the_host_first() {
    let mut turn = InputTurn::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    assert!(turn.admit(1, at(0), false, None));
    assert!(!turn.admit(2, at(500), false, None), "guest 1 is still busy");
    assert!(turn.admit(1, at(900), false, None));
    assert!(!turn.admit(2, at(1_500), false, None), "guest 1 moved at 900");
    assert!(!turn.admit(2, at(5_000), true, None), "guest 1 holds a key down");
    assert_eq!(turn.holder(at(5_000), true, None), Some(1));
    assert!(turn.admit(2, at(5_000), false, None));
    assert_eq!(turn.holder(at(5_100), false, None), Some(2));
    assert!(!turn.admit(2, at(5_200), true, Some(at(5_150))), "the host took over");
    assert_eq!(turn.holder(at(5_200), false, Some(at(5_150))), None);
    assert!(turn.admit(1, at(6_200), false, Some(at(5_150))));
    turn.leave(1);
    assert!(turn.admit(2, at(6_250), false, None));
}
