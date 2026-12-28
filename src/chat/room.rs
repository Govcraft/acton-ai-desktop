//! How full the chat is: the size of its history against what the model has
//! room for.
//!
//! The engine measures it before each request of a turn. What it says is
//! about the model that was asked, so nothing is known once another one is
//! to answer, until that one has been asked.

use acton_ai::messages::TurnLifecycle;
use acton_ai::record::HistoryRoom;
use acton_ai::types::TurnId;

use super::state::Answers;

/// The history of a request and the room there was for it, in tokens as the
/// engine estimates them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    /// The history's size.
    pub used: u64,
    /// The room beside the instructions, the tools and the reply.
    pub available: u64,
}

impl Room {
    /// What the engine measured, and in which turn.
    pub(super) const fn measured(event: &TurnLifecycle) -> Option<(&TurnId, Self)> {
        match event {
            TurnLifecycle::ContextMeasured {
                turn_id,
                history_tokens,
                history_room,
                ..
            } => Some((
                turn_id,
                Self {
                    used: *history_tokens,
                    available: *history_room,
                },
            )),
            _ => None,
        }
    }

    /// How much of the room the history takes, in whole percent. `None` when
    /// it takes all of it or needs more.
    #[must_use]
    pub const fn percent(self) -> Option<u64> {
        if self.used >= self.available {
            return None;
        }
        Some(self.used.saturating_mul(100) / self.available)
    }
}

impl From<HistoryRoom> for Room {
    /// The same of a request that is on record.
    fn from(history: HistoryRoom) -> Self {
        Self {
            used: history.used,
            available: history.available,
        }
    }
}

/// What is known of the room in one open chat.
#[derive(Debug, Default)]
pub(super) struct Gauge {
    room: Option<Room>,
    /// What the next message goes to, by the engine's name and the model's.
    asks: Answers,
    /// The turn that ran when another model was picked. It goes on with the
    /// one before, whose room says nothing any more.
    outdated: Option<TurnId>,
}

impl Gauge {
    /// Of a chat in which `room` was measured last, while `asks` answered.
    pub(super) fn of(room: Option<Room>, asks: Answers) -> Self {
        Self {
            room,
            asks,
            outdated: None,
        }
    }

    /// The next message goes to `asks`, and the turn that runs is `running`.
    pub(super) fn answered_by(&mut self, asks: &Answers, running: Option<&TurnId>) {
        if self.asks.provider != asks.provider || self.asks.model != asks.model {
            self.room = None;
            self.outdated = running.cloned();
        }
        self.asks.clone_from(asks);
    }

    /// The engine measured the history before a request of `turn`, which is
    /// one of the chat's own.
    pub(super) fn measured(&mut self, turn: &TurnId, room: Room) {
        if self.outdated.as_ref() != Some(turn) {
            self.room = Some(room);
        }
    }

    pub(super) const fn room(&self) -> Option<Room> {
        self.room
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use acton_ai::llm::ReasoningEffort;

    const HALF: Room = Room {
        used: 50,
        available: 100,
    };

    fn answers(provider: &str, model: &str) -> Answers {
        Answers {
            provider: provider.into(),
            model: model.into(),
            effort: None,
            temperature: None,
        }
    }

    #[test]
    fn a_history_without_any_room_is_full_and_not_a_division_by_zero() {
        let of = |used, available| Room { used, available }.percent();
        assert_eq!(of(0, 0), None);
        assert_eq!(of(120, 100), None);
        assert_eq!(of(100, 100), None);
        assert_eq!(of(99, 100), Some(99));
        assert_eq!(of(1, 1_000), Some(0));
    }

    #[test]
    fn another_model_has_a_room_of_its_own() {
        for other in [answers("local", "large"), answers("hosted", "small")] {
            let small = answers("local", "small");
            let mut gauge = Gauge::of(Some(HALF), small.clone());
            gauge.answered_by(&small, None);
            assert_eq!(gauge.room(), Some(HALF));

            gauge.answered_by(&other, None);
            assert_eq!(gauge.room(), None);
            gauge.measured(&TurnId::new(), HALF);
            assert_eq!(gauge.room(), Some(HALF));
        }
    }

    #[test]
    fn a_turn_that_goes_on_with_the_model_before_says_nothing_of_the_new_one() {
        let turn = TurnId::new();
        let mut gauge = Gauge::of(None, answers("local", "small"));
        gauge.measured(&turn, HALF);
        gauge.answered_by(&answers("local", "large"), Some(&turn));
        gauge.measured(&turn, HALF);
        assert_eq!(gauge.room(), None);
    }

    #[test]
    fn another_effort_leaves_the_room_as_it_is() {
        let mut gauge = Gauge::of(Some(HALF), answers("local", "small"));
        let harder = Answers {
            effort: Some(ReasoningEffort::High),
            ..answers("local", "small")
        };
        gauge.answered_by(&harder, None);
        assert_eq!(gauge.room(), Some(HALF));
    }
}
