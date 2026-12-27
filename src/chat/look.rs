//! Which turn's requests the person looks at, and which others they can go
//! to from there.
//!
//! What the last turn sent is known when it ends. What an earlier one sent
//! is in its record ([`crate::records`]), so it is read when the person asks
//! for it, and so is the last turn's in a chat that was opened again.

use std::sync::Arc;

use acton_ai::record::ContextFigures;
use acton_ai::types::TurnId;

use crate::records::{Found, OnRecord};

/// What the model was sent in one turn, and the turns beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct WasSent {
    /// The turn.
    pub turn: TurnId,
    /// What is known of it.
    pub found: Found,
    /// The turn before it that can be looked at.
    pub earlier: Option<TurnId>,
    /// The one after it.
    pub later: Option<TurnId>,
}

impl WasSent {
    /// Of the last turn, while no other is known.
    #[must_use]
    pub fn last(figures: &Arc<ContextFigures>) -> Self {
        Self {
            turn: figures.turn.clone(),
            found: Found::Sent(Arc::clone(figures)),
            earlier: None,
            later: None,
        }
    }
}

/// The turns that can be looked at, and the one that is.
#[derive(Clone, Debug, Default)]
pub(super) struct Look {
    /// What the last turn sent. `None` for one that asked no model.
    last: Option<Arc<ContextFigures>>,
    /// Whether the turns of this chat leave a record.
    kept: bool,
    /// The turns with a record, oldest first. The one that runs can be
    /// among them: its file is written as it goes.
    on_record: Vec<TurnId>,
    /// The one whose record is being read.
    wanted: Option<TurnId>,
    /// The one the person looks at. `None` for the last.
    at: Option<(TurnId, Found)>,
}

impl Look {
    /// Of a chat whose last turn sent `last`, and whose turns leave a
    /// record where `kept` says so.
    pub(super) fn of(last: Option<Arc<ContextFigures>>, kept: bool) -> Self {
        Self {
            last,
            kept,
            ..Self::default()
        }
    }

    /// What the last turn sent.
    pub(super) const fn last(&self) -> Option<&Arc<ContextFigures>> {
        self.last.as_ref()
    }

    /// A turn ended, and this is what it sent. Who looks at an earlier one
    /// goes on looking at it.
    pub(super) fn ended(&mut self, sent: Option<Arc<ContextFigures>>) {
        if let Some(turn) = sent.as_ref().map(|sent| &sent.turn)
            && self.kept
            && !self.on_record.contains(turn)
        {
            self.on_record.push(turn.clone());
        }
        self.last = sent;
    }

    /// The person wants to look at `turn`, or at the last one. Says which
    /// record has to be read for it.
    pub(super) fn go_to(&mut self, turn: Option<TurnId>) -> Option<TurnId> {
        let is_last = |turn: &TurnId| self.last.as_ref().is_some_and(|last| last.turn == *turn);
        self.wanted = turn.filter(|turn| !is_last(turn));
        if self.wanted.is_none() {
            self.at = None;
        }
        self.wanted.clone()
    }

    /// The records were read for `asked`, or for the last turn that has
    /// one. An answer about a turn the person has left meanwhile changes
    /// nothing on the page, and neither does one about the turn that runs:
    /// what that sent is known when it ends.
    pub(super) fn read(
        &mut self,
        asked: Option<TurnId>,
        on_record: OnRecord,
        running: Option<&str>,
    ) {
        let OnRecord { turns, found } = on_record;
        self.on_record = turns;
        match asked {
            // The last turn is known already where one ended in this run.
            None => {
                if let (None, Found::Sent(figures)) = (&self.last, found)
                    && running.is_none_or(|running| figures.turn.to_string() != running)
                {
                    self.last = Some(figures);
                }
            }
            Some(turn) if self.wanted.as_ref() == Some(&turn) => {
                self.wanted = None;
                self.at = Some((turn, found));
            }
            Some(_) => {}
        }
    }

    /// What the page shows. `None` while there is nothing to show. The turn
    /// that runs is not one to go to.
    pub(super) fn shown(&self, running: Option<&str>) -> Option<WasSent> {
        let shown = match &self.at {
            Some((turn, found)) => WasSent {
                turn: turn.clone(),
                found: found.clone(),
                earlier: None,
                later: None,
            },
            None => WasSent::last(self.last.as_ref()?),
        };
        let all = self
            .on_record
            .iter()
            .chain(self.last.as_ref().map(|last| &last.turn));
        let (earlier, later) = beside(&shown.turn, all, running);
        Some(WasSent {
            earlier,
            later,
            ..shown
        })
    }
}

/// The turns right before and right after `turn` among `all`. `turn` need
/// not be one of them: its record can be gone. The engine's names for turns
/// sort by when the turns began.
fn beside<'a>(
    turn: &TurnId,
    all: impl Iterator<Item = &'a TurnId>,
    running: Option<&str>,
) -> (Option<TurnId>, Option<TurnId>) {
    let here = turn.to_string();
    let mut earlier: Option<(String, &TurnId)> = None;
    let mut later: Option<(String, &TurnId)> = None;
    for other in all {
        let name = other.to_string();
        if running == Some(&*name) {
            continue;
        }
        if name < here && earlier.as_ref().is_none_or(|(nearest, _)| name > *nearest) {
            earlier = Some((name, other));
        } else if name > here && later.as_ref().is_none_or(|(nearest, _)| name < *nearest) {
            later = Some((name, other));
        }
    }
    let turn_of = |found: Option<(String, &TurnId)>| found.map(|(_, turn)| turn.clone());
    (turn_of(earlier), turn_of(later))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn figures(turn: &TurnId) -> Arc<ContextFigures> {
        crate::records::tests::figures_of(turn)
    }

    /// Names in the order the turns began.
    fn turns<const N: usize>() -> [TurnId; N] {
        let mut turns = std::array::from_fn(|_| TurnId::new());
        turns.sort_by_key(ToString::to_string);
        turns
    }

    fn sent(turn: &TurnId) -> Found {
        Found::Sent(figures(turn))
    }

    /// The turn on the page, and the ones beside it.
    fn page(look: &Look) -> Option<(TurnId, Option<TurnId>, Option<TurnId>)> {
        look.shown(None)
            .map(|shown| (shown.turn, shown.earlier, shown.later))
    }

    #[test]
    fn a_chat_that_is_opened_again_has_its_last_turn_from_the_record() {
        let [one, two] = turns();
        let mut look = Look::of(None, true);
        assert_eq!(page(&look), None);

        look.read(
            None,
            OnRecord {
                turns: vec![one.clone(), two.clone()],
                found: sent(&two),
            },
            None,
        );
        assert_eq!(page(&look), Some((two, Some(one), None)));
    }

    #[test]
    fn what_a_turn_of_this_run_sent_is_not_replaced_by_an_older_record() {
        let [one, two] = turns();
        let mut look = Look::of(Some(figures(&two)), true);
        // The last record is the first turn's: the second's was not kept.
        look.read(
            None,
            OnRecord {
                turns: vec![one.clone()],
                found: sent(&one),
            },
            None,
        );
        assert_eq!(page(&look), Some((two, Some(one), None)));
    }

    #[test]
    fn the_person_goes_from_turn_to_turn_and_back_to_the_last() {
        let [one, two, three] = turns();
        let all = vec![one.clone(), two.clone(), three.clone()];
        let on_record = |found| OnRecord {
            turns: all.clone(),
            found,
        };
        let mut look = Look::of(Some(figures(&three)), true);
        look.read(None, on_record(sent(&three)), None);

        // The page stays as it is until the record is read.
        assert_eq!(look.go_to(Some(two.clone())), Some(two.clone()));
        assert_eq!(page(&look).map(|page| page.0), Some(three.clone()));
        look.read(Some(two.clone()), on_record(sent(&two)), None);
        assert_eq!(
            page(&look),
            Some((two.clone(), Some(one.clone()), Some(three.clone())))
        );

        // The last one is known, so nothing has to be read for it.
        assert_eq!(look.go_to(Some(three.clone())), None);
        assert_eq!(page(&look), Some((three.clone(), Some(two.clone()), None)));

        // An answer that comes after the person has gone on is not shown.
        look.go_to(Some(one.clone()));
        look.go_to(None);
        look.read(Some(one), on_record(Found::Gone), None);
        assert_eq!(page(&look), Some((three, Some(two), None)));
    }

    #[test]
    fn a_record_that_is_gone_still_has_turns_beside_it() {
        let [one, two, three] = turns();
        let mut look = Look::of(Some(figures(&three)), true);
        look.go_to(Some(two.clone()));
        look.read(
            Some(two.clone()),
            OnRecord {
                turns: vec![one.clone(), three.clone()],
                found: Found::Gone,
            },
            None,
        );
        assert_eq!(page(&look), Some((two, Some(one), Some(three))));
    }

    #[test]
    fn a_turn_that_ends_does_not_take_the_page_away() {
        let [one, two, three] = turns();
        let mut look = Look::of(None, true);
        look.ended(Some(figures(&one)));
        look.ended(Some(figures(&two)));
        assert_eq!(page(&look), Some((two.clone(), Some(one.clone()), None)));

        look.go_to(Some(one.clone()));
        look.read(
            Some(one.clone()),
            OnRecord {
                turns: vec![one.clone(), two.clone()],
                found: sent(&one),
            },
            None,
        );
        look.ended(Some(figures(&three)));
        assert_eq!(page(&look), Some((one, None, Some(two))));
    }

    #[test]
    fn a_chat_without_records_has_only_its_last_turn() {
        let [one, two] = turns();
        let mut look = Look::of(None, false);
        look.ended(Some(figures(&one)));
        look.ended(Some(figures(&two)));
        assert_eq!(page(&look), Some((two, None, None)));

        // A turn that asked no model has nothing to look at.
        look.ended(None);
        assert_eq!(page(&look), None);
    }

    #[test]
    fn the_turn_that_runs_is_not_one_to_look_at() {
        let [one, two, three] = turns();
        let running = three.to_string();
        let all = vec![one.clone(), two.clone(), three.clone()];

        // The last record is the running turn's, and only half of it.
        let mut look = Look::of(None, true);
        let on_record = OnRecord {
            turns: all.clone(),
            found: sent(&three),
        };
        look.read(None, on_record, Some(&running));
        assert_eq!(look.shown(Some(&running)), None);

        let mut look = Look::of(Some(figures(&two)), true);
        let on_record = OnRecord {
            turns: all,
            found: sent(&two),
        };
        look.read(None, on_record, Some(&running));
        let shown = look.shown(Some(&running)).expect("the turn before it");
        assert_eq!((shown.earlier, shown.later), (Some(one), None));
    }
}
