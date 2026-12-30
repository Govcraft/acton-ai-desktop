//! An `Enter` that comes right after another one belongs to it.
//!
//! Many a press of `Enter` moves the keyboard: an answer to a question gives
//! it back to the message box, a new title does too, and "say why" opens a
//! field. A key that is held repeats, and a person may press twice. The
//! second `Enter` then lands in a place the person has not looked at yet,
//! where it would send a message that is only half written. It is dropped.

use std::time::{Duration, Instant};

/// How long after an `Enter` another one still belongs to it. A key that is
/// held repeats for the first time after about 600 ms.
const BELONGS: Duration = Duration::from_millis(700);

/// The longest time between two repeats of a key that is held.
const REPEATS: Duration = Duration::from_millis(200);

/// Where the last `Enter` went, and until when another one belongs to it.
/// `P` is a place that can have the keyboard.
#[derive(Debug)]
pub(super) struct Enters<P> {
    last: Option<(P, Instant)>,
}

impl<P> Default for Enters<P> {
    fn default() -> Self {
        Self { last: None }
    }
}

impl<P: PartialEq> Enters<P> {
    /// `Enter` was pressed with the keyboard at `place`. Says whether it
    /// counts there.
    pub(super) fn counts(&mut self, place: P, now: Instant) -> bool {
        match &mut self.last {
            Some((first, until)) if *first != place && now < *until => {
                *until = (*until).max(now + REPEATS);
                false
            }
            last => {
                *last = Some((place, now + BELONGS));
                true
            }
        }
    }

    /// Another key was pressed, so the person has seen where the keyboard is.
    pub(super) fn went_on(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    enum At {
        Allow,
        Box,
    }

    fn after(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    #[test]
    fn a_second_press_does_not_reach_where_the_first_took_the_keyboard() {
        let start = Instant::now();
        let mut enters = Enters::default();
        assert!(enters.counts(At::Allow, start));
        assert!(!enters.counts(At::Box, after(start, 180)));
        // A press of its own, a moment later.
        assert!(enters.counts(At::Box, after(start, 900)));
    }

    #[test]
    fn a_key_that_is_held_never_gets_there() {
        let start = Instant::now();
        let mut enters = Enters::default();
        assert!(enters.counts(At::Allow, start));
        for repeat in 0..100 {
            assert!(!enters.counts(At::Box, after(start, 600 + repeat * 40)));
        }
        assert!(enters.counts(At::Box, after(start, 600 + 99 * 40 + 300)));
    }

    #[test]
    fn a_key_that_is_held_before_the_keyboard_moves_counts_from_its_last_repeat() {
        let start = Instant::now();
        let mut enters = Enters::default();
        assert!(enters.counts(At::Allow, start));
        assert!(enters.counts(At::Allow, after(start, 1000)));
        assert!(!enters.counts(At::Box, after(start, 1500)));
    }

    #[test]
    fn in_one_place_every_press_counts() {
        let start = Instant::now();
        let mut enters = Enters::default();
        assert!(enters.counts(At::Box, start));
        assert!(enters.counts(At::Box, after(start, 50)));
    }

    #[test]
    fn after_another_key_enter_counts_at_once() {
        let start = Instant::now();
        let mut enters = Enters::default();
        assert!(enters.counts(At::Allow, start));
        enters.went_on();
        assert!(enters.counts(At::Box, after(start, 100)));
    }
}
