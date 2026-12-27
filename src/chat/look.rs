//! Which turn's requests the person looks at.
//!
//! What the last turn sent is known when it ends. What an earlier one sent
//! is in its record ([`crate::records`]), so the engine is asked for it when
//! the person goes there, and for the last turn's in a chat that was opened
//! again. The engine also says which turns are beside it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use acton_ai::record::ContextAt;
use acton_ai::types::TurnId;

use crate::records::OnRecord;

/// What the model was sent in the turn the person looks at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasSent {
    /// The turn, what it sent, and the turns to go to from it.
    pub at: Arc<ContextAt>,
    /// Where the record of the turn is, once that is known. `None` as well
    /// for a turn that has none.
    pub file: Option<Arc<Path>>,
    /// Why the turn the person wanted to go to is not shown. `at` is the
    /// one they came from then.
    pub not_there: Option<Arc<str>>,
}

impl WasSent {
    /// Of the last turn, while no other is known.
    #[must_use]
    pub const fn last(at: Arc<ContextAt>) -> Self {
        Self {
            at,
            file: None,
            not_there: None,
        }
    }
}

/// The turn the person looks at, and the last one.
#[derive(Clone, Debug, Default)]
pub(super) struct Look {
    /// What the last turn sent. `None` while that is not known.
    last: Option<Arc<ContextAt>>,
    /// Whether the turns of this chat leave a record.
    kept: bool,
    /// The turn whose record is being read.
    wanted: Option<TurnId>,
    /// The turn the person looks at. `None` for the last.
    at: Option<Arc<ContextAt>>,
    /// Where the records are of the turns the person looked at and of the
    /// ones that ended meanwhile.
    files: HashMap<TurnId, Arc<Path>>,
    /// Why the turn that was wanted could not be asked for.
    not_there: Option<Arc<str>>,
}

impl Look {
    /// Of a chat whose last turn sent `last`, and whose turns leave a
    /// record where `kept` says so.
    pub(super) fn of(last: Option<Arc<ContextAt>>, kept: bool) -> Self {
        Self {
            last,
            kept,
            ..Self::default()
        }
    }

    /// What the last turn sent.
    pub(super) const fn last(&self) -> Option<&Arc<ContextAt>> {
        self.last.as_ref()
    }

    /// A turn ended, and this is what it sent. Who looks at an earlier one
    /// goes on looking at it.
    pub(super) fn ended(&mut self, sent: Option<Arc<ContextAt>>) {
        let before = std::mem::replace(&mut self.last, sent);
        if let (true, Some(last), Some(before)) = (self.kept, &mut self.last, before) {
            Arc::make_mut(last).earlier = Some(before.turn.clone());
        }
        self.join();
    }

    /// The record of `turn` is in `file`, or there is none.
    pub(super) fn is_in(&mut self, turn: TurnId, file: Option<Arc<Path>>) {
        match file {
            Some(file) => self.files.insert(turn, file),
            None => self.files.remove(&turn),
        };
    }

    /// The person wants to look at `turn`, or at the last one. Says which
    /// record has to be read for it.
    pub(super) fn go_to(&mut self, turn: Option<TurnId>) -> Option<TurnId> {
        let is_last = |turn: &TurnId| self.last.as_ref().is_some_and(|last| last.turn == *turn);
        self.wanted = turn.filter(|turn| !is_last(turn));
        self.not_there = None;
        if self.wanted.is_none() {
            self.at = None;
        }
        self.wanted.clone()
    }

    /// The engine answered about the turn that was `asked` for, or about
    /// the last one on record. An answer about a turn the person has left
    /// meanwhile changes nothing on the page.
    pub(super) fn read(
        &mut self,
        asked: Option<&TurnId>,
        answer: Result<Option<OnRecord>, Arc<str>>,
    ) {
        let answer = answer.map(|on_record| {
            let OnRecord { at, file } = on_record?;
            self.is_in(at.turn.clone(), file);
            Some(at)
        });
        match (asked, answer) {
            (None, Ok(Some(at))) => self.last_on_record(at),
            (None, Ok(None) | Err(_)) => {}
            (Some(turn), _) if self.wanted.as_ref() != Some(turn) => {}
            (Some(_), answer) => {
                self.wanted = None;
                match answer {
                    Ok(Some(at)) => self.at = Some(Arc::new(at)),
                    Ok(None) => {}
                    Err(why) => self.not_there = Some(why),
                }
            }
        }
        self.join();
    }

    /// What the last record says. What a turn of this run sent is known
    /// better than that, and has the turn on record before it.
    fn last_on_record(&mut self, at: ContextAt) {
        let Some(last) = &mut self.last else {
            self.last = Some(Arc::new(at));
            return;
        };
        if last.turn == at.turn {
            Arc::make_mut(last).earlier = at.earlier;
        } else if last.earlier.is_none() && began_before(&at.turn, &last.turn) {
            Arc::make_mut(last).earlier = Some(at.turn);
        }
    }

    /// The last turn comes after the one on the page, where the engine
    /// knew of none when it was asked.
    fn join(&mut self) {
        if let (Some(at), Some(last)) = (&mut self.at, &self.last)
            && at.later.is_none()
            && began_before(&at.turn, &last.turn)
        {
            Arc::make_mut(at).later = Some(last.turn.clone());
        }
    }

    /// What the page shows. `None` while there is nothing to show.
    pub(super) fn shown(&self) -> Option<WasSent> {
        let at = self.at.as_ref().or(self.last.as_ref())?;
        Some(WasSent {
            at: Arc::clone(at),
            file: self.files.get(&at.turn).cloned(),
            not_there: self.not_there.clone(),
        })
    }
}

/// The engine's names for turns sort by when the turns began.
fn began_before(one: &TurnId, other: &TurnId) -> bool {
    one.to_string() < other.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names in the order the turns began.
    fn turns<const N: usize>() -> [TurnId; N] {
        let mut turns = std::array::from_fn(|_| TurnId::new());
        turns.sort_by_key(ToString::to_string);
        turns
    }

    /// What a turn sent, as it is known when the turn ends.
    fn sent(turn: &TurnId) -> Arc<ContextAt> {
        crate::records::tests::sent_in(turn)
    }

    /// The engine's answer about a turn between two others.
    fn read(turn: &TurnId, earlier: Option<&TurnId>, later: Option<&TurnId>) -> OnRecord {
        let mut at = Arc::unwrap_or_clone(sent(turn));
        at.earlier = earlier.cloned();
        at.later = later.cloned();
        let file = Some(file_of(turn));
        OnRecord { at, file }
    }

    fn file_of(turn: &TurnId) -> Arc<Path> {
        Arc::from(Path::new("/turns").join(format!("{turn}.json")))
    }

    /// The turn on the page, and the ones beside it.
    fn page(look: &Look) -> Option<(TurnId, Option<TurnId>, Option<TurnId>)> {
        look.shown().map(|shown| {
            let ContextAt {
                turn,
                earlier,
                later,
                ..
            } = Arc::unwrap_or_clone(shown.at);
            (turn, earlier, later)
        })
    }

    #[test]
    fn a_chat_that_is_opened_again_has_its_last_turn_from_the_record() {
        let [one, two] = turns();
        let mut look = Look::of(None, true);
        look.read(None, Ok(None));
        assert_eq!(page(&look), None);

        look.read(None, Ok(Some(read(&two, Some(&one), None))));
        assert_eq!(page(&look), Some((two, Some(one), None)));
    }

    #[test]
    fn what_a_turn_of_this_run_sent_is_not_replaced_by_an_older_record() {
        let [one, two, three] = turns();
        let mut look = Look::of(Some(sent(&three)), true);
        // The last record is the second turn's: the third's was not kept.
        look.read(None, Ok(Some(read(&two, Some(&one), None))));
        assert_eq!(page(&look), Some((three, Some(two), None)));
    }

    #[test]
    fn the_person_goes_from_turn_to_turn_and_back_to_the_last() {
        let [one, two, three] = turns();
        let mut look = Look::of(Some(sent(&three)), true);
        look.read(None, Ok(Some(read(&three, Some(&two), None))));

        // The page stays as it is until the record is read.
        assert_eq!(look.go_to(Some(two.clone())), Some(two.clone()));
        assert_eq!(page(&look).map(|page| page.0), Some(three.clone()));
        look.read(Some(&two), Ok(Some(read(&two, Some(&one), Some(&three)))));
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
        look.read(Some(&one), Ok(Some(read(&one, None, Some(&two)))));
        assert_eq!(page(&look), Some((three, Some(two), None)));
    }

    #[test]
    fn records_that_do_not_answer_leave_the_page_and_say_why() {
        let [one, two] = turns();
        let mut look = Look::of(Some(sent(&two)), true);
        look.go_to(Some(one.clone()));
        look.read(Some(&one), Err("no answer".into()));

        let shown = look.shown().expect("the turn the person came from");
        assert_eq!(shown.at.turn, two);
        assert_eq!(shown.not_there.as_deref(), Some("no answer"));

        // It is said until the person goes somewhere.
        look.go_to(None);
        assert_eq!(look.shown().and_then(|shown| shown.not_there), None);
    }

    #[test]
    fn a_turn_that_ends_does_not_take_the_page_away() {
        let [one, two, three] = turns();
        let mut look = Look::of(None, true);
        look.ended(Some(sent(&one)));
        look.ended(Some(sent(&two)));
        assert_eq!(page(&look), Some((two.clone(), Some(one.clone()), None)));

        // The third runs while the person goes to the second, which was the
        // last one that ended.
        look.go_to(Some(one.clone()));
        look.read(Some(&one), Ok(Some(read(&one, None, Some(&two)))));
        look.ended(Some(sent(&three)));
        assert_eq!(page(&look), Some((one, None, Some(two.clone()))));
        look.go_to(None);
        assert_eq!(page(&look), Some((three, Some(two), None)));
    }

    #[test]
    fn a_turn_that_ends_comes_after_the_one_on_the_page() {
        let [one, two] = turns();
        let mut look = Look::of(None, true);
        look.go_to(Some(one.clone()));
        // The second still ran when the engine was asked.
        look.read(Some(&one), Ok(Some(read(&one, None, None))));
        assert_eq!(page(&look), Some((one.clone(), None, None)));
        look.ended(Some(sent(&two)));
        assert_eq!(page(&look), Some((one, None, Some(two))));
    }

    #[test]
    fn the_page_says_where_the_record_of_its_turn_is() {
        let [one, two] = turns();
        let mut look = Look::of(None, true);
        let file = |look: &Look| look.shown().and_then(|shown| shown.file);

        // Not before it is written, which is after the turn has ended.
        look.ended(Some(sent(&two)));
        assert_eq!(file(&look), None);
        look.is_in(two.clone(), Some(file_of(&two)));
        assert_eq!(file(&look), Some(file_of(&two)));

        look.go_to(Some(one.clone()));
        look.read(Some(&one), Ok(Some(read(&one, None, Some(&two)))));
        assert_eq!(file(&look), Some(file_of(&one)));

        // The record was removed since.
        look.go_to(Some(one.clone()));
        let gone = OnRecord {
            file: None,
            ..read(&one, None, Some(&two))
        };
        look.read(Some(&one), Ok(Some(gone)));
        assert_eq!(file(&look), None);
        look.go_to(None);
        assert_eq!(file(&look), Some(file_of(&two)));
    }

    #[test]
    fn a_chat_without_records_has_only_its_last_turn() {
        let [one, two] = turns();
        let mut look = Look::of(None, false);
        look.ended(Some(sent(&one)));
        look.ended(Some(sent(&two)));
        assert_eq!(page(&look), Some((two, None, None)));

        // Nothing is said of a turn nobody wrote down.
        look.ended(None);
        assert_eq!(page(&look), None);
    }
}
