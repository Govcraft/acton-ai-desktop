//! The conversation grouped the way the window shows it: by turn.
//!
//! The session publishes a flat list of rows. On screen, a question and its
//! answer are one numbered turn. This grouping is a pure function of the
//! published view, so the window holds no conversation state of its own.

use acton_ai::types::ProposalId;

use crate::chat::{ChatView, Ending, LiveView, Retry, Role, Row, Step, ToolCall};

/// The answer half of a turn.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Arriving now.
    Live(LiveView),
    /// Finished, stopped or failed.
    Settled(Row),
    /// Nothing yet, and nothing on its way.
    Missing,
}

/// One question and what came of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    /// Counted from 1, in the order asked.
    pub number: usize,
    /// What the person asked. An answer with no question before it, which a
    /// restored conversation can start with, has none.
    pub question: Option<Row>,
    /// What earlier tries at the question left, oldest first.
    pub earlier: Vec<Row>,
    /// The answer.
    pub answer: Answer,
    /// How the question can be put to the model again. Only the last turn
    /// offers that, and only when nothing runs.
    pub retry: Option<Retry>,
}

impl Turn {
    fn asked(number: usize, question: Row) -> Self {
        Self {
            number,
            question: Some(question),
            earlier: Vec::new(),
            answer: Answer::Missing,
            retry: None,
        }
    }

    const fn unasked(number: usize, answer: Answer) -> Self {
        Self {
            number,
            question: None,
            earlier: Vec::new(),
            answer,
            retry: None,
        }
    }

    /// Puts `answer` in the turn. One that is there already is from an
    /// earlier try at the question.
    fn answer(&mut self, answer: Answer) {
        if let Answer::Settled(before) = std::mem::replace(&mut self.answer, answer) {
            self.earlier.push(before);
        }
    }

    /// Whether this turn's answer is arriving now.
    #[must_use]
    pub const fn is_live(&self) -> bool {
        matches!(self.answer, Answer::Live(_))
    }
}

impl Turn {
    /// What is happening in this turn, for the status row.
    #[must_use]
    pub fn status(&self) -> String {
        self.progress()
            .map_or_else(idle_hint, |progress| format!("{progress} · Esc stops"))
    }

    /// Whether this turn waits for the person's yes or no, to a call or to
    /// a change of a setting. The
    /// work stands still until they answer.
    #[must_use]
    pub fn asks(&self) -> bool {
        matches!(&self.answer, Answer::Live(live) if live.step == Step::Asking)
    }

    /// What this turn is doing and for how long, while its answer is
    /// arriving. `None` for a turn that has ended.
    #[must_use]
    pub fn progress(&self) -> Option<String> {
        match &self.answer {
            Answer::Live(live) => Some(format!(
                "{} · {}",
                live.step.label(),
                super::format::clock(live.elapsed)
            )),
            Answer::Settled(_) | Answer::Missing => None,
        }
    }

    /// What decides how tall the turn is drawn: how its answer stands, how
    /// much text it has, how each of its tool calls stands, which proposal
    /// is in front of the person, how many tries came before, and whether
    /// it offers another.
    fn shape(&self) -> Shape<'_> {
        let calls = |tools: &[ToolCall]| tools.iter().map(super::calls::shape).collect();
        let (stands, text, calls, proposal) = match &self.answer {
            Answer::Missing => (0, 0, Vec::new(), None),
            Answer::Live(live) => (
                1,
                live.text.len(),
                calls(&live.tools),
                live.proposal.as_ref().map(|proposal| &proposal.id),
            ),
            Answer::Settled(row) => (2, row.text.len(), calls(&row.tools), None),
        };
        Shape {
            stands,
            text,
            calls,
            proposal,
            earlier: self.earlier.len(),
            offers: self.retry.is_some(),
        }
    }
}

/// What a turn's height follows from. See [`Turn::shape`].
#[derive(PartialEq, Eq)]
struct Shape<'a> {
    stands: u8,
    text: usize,
    calls: Vec<u8>,
    proposal: Option<&'a ProposalId>,
    earlier: usize,
    offers: bool,
}

/// Why the last answer failed, if it did.
///
/// A provider that refuses a request says so here, in its own words: an
/// effort the model does not take, for one. The next answer that is not a
/// failure clears it.
#[must_use]
pub fn last_failure(turns: &[Turn]) -> Option<&str> {
    match &turns.last()?.answer {
        Answer::Settled(Row {
            ending: Ending::Failed(why),
            ..
        }) => Some(why),
        Answer::Settled(_) | Answer::Live(_) | Answer::Missing => None,
    }
}

/// What the status row says when nothing is running.
#[must_use]
pub fn idle_hint() -> String {
    "Enter sends · Shift Enter for a new line".to_owned()
}

/// How the list of turns changed between two published views, in the terms
/// the transcript's scroller needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Turns were added at the end, an existing one changed height, both,
    /// or neither.
    Grew {
        /// How many turns were added.
        added: usize,
        /// The turn that was last before, if its height may have changed.
        resized: Option<usize>,
    },
    /// The list is a different one. It has `count` turns.
    Replaced {
        /// How many turns there are now.
        count: usize,
    },
}

impl Change {
    /// Compares the turns shown with the turns to show.
    #[must_use]
    pub fn between(shown: &[Turn], next: &[Turn]) -> Self {
        if next.len() < shown.len() {
            return Self::Replaced { count: next.len() };
        }
        // Only the last turn shown can still change: every turn before it
        // has ended.
        let resized = shown
            .len()
            .checked_sub(1)
            .filter(|last| shown[*last].shape() != next[*last].shape());
        Self::Grew {
            added: next.len() - shown.len(),
            resized,
        }
    }
}

/// Groups the rows of a conversation into turns.
///
/// An answer belongs to the question before it. A question that was tried
/// more than once has several, and they are all in its turn.
#[must_use]
pub fn turns(view: &ChatView) -> Vec<Turn> {
    let mut turns = view.settled.iter().fold(Vec::new(), |mut turns, row| {
        let number = turns.len() + 1;
        match (row.role, turns.last_mut()) {
            (Role::User, _) => turns.push(Turn::asked(number, row.clone())),
            (Role::Assistant, Some(turn)) => turn.answer(Answer::Settled(row.clone())),
            (Role::Assistant, None) => {
                turns.push(Turn::unasked(number, Answer::Settled(row.clone())));
            }
        }
        turns
    });
    if let Some(live) = &view.live {
        let answer = Answer::Live(live.clone());
        match turns.last_mut() {
            Some(turn) => turn.answer(answer),
            None => turns.push(Turn::unasked(1, answer)),
        }
    }
    if let Some(last) = turns.last_mut() {
        last.retry = view.retry();
    }
    turns
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::chat::EntryId;

    fn view(rows: &[(Role, &str)], live: Option<&str>) -> ChatView {
        ChatView {
            caps: Arc::default(),
            spend: None,
            changes: None,
            settled: rows
                .iter()
                .map(|(role, text)| Row::complete(*role, text))
                .collect(),
            live: live.map(|text| LiveView {
                id: EntryId::new(),
                text: Arc::from(text),
                tools: Arc::default(),
                proposal: None,
                step: Step::Answering,
                elapsed: Duration::from_secs(1),
            }),
            answers: crate::chat::state::Answers::default(),
        }
    }

    fn question(turn: &Turn) -> Option<&str> {
        turn.question.as_ref().map(|row| row.text.as_ref())
    }

    #[test]
    fn a_turn_says_when_it_waits_for_the_persons_answer() {
        let rows = [(Role::User, "write notes.txt")];
        let mut running = view(&rows, Some(""));
        let writing = turns(&running);
        let last = writing.last().expect("a turn");
        assert!(!last.asks());
        assert_eq!(
            last.progress().as_deref(),
            Some("Writing the answer · 0:01")
        );
        assert_eq!(last.status(), "Writing the answer · 0:01 · Esc stops");

        if let Some(live) = running.live.as_mut() {
            live.step = Step::Asking;
        }
        let asking = turns(&running);
        let last = asking.last().expect("a turn");
        assert!(last.asks());
        assert_eq!(last.progress().as_deref(), Some("Waiting on you · 0:01"));

        // A turn that has ended is doing nothing and asks nothing.
        let ended = turns(&view(
            &[(Role::User, "one"), (Role::Assistant, "first")],
            None,
        ));
        let last = ended.last().expect("a turn");
        assert!(!last.asks());
        assert_eq!(last.progress(), None);
    }

    #[test]
    fn a_new_question_adds_a_turn() {
        let shown = turns(&view(
            &[(Role::User, "one"), (Role::Assistant, "first")],
            None,
        ));
        let next = turns(&view(
            &[
                (Role::User, "one"),
                (Role::Assistant, "first"),
                (Role::User, "two"),
            ],
            Some(""),
        ));

        assert_eq!(
            Change::between(&shown, &next),
            Change::Grew {
                added: 1,
                // It no longer offers another try.
                resized: Some(0)
            }
        );
    }

    #[test]
    fn every_try_at_a_question_is_in_its_turn() {
        let rows = [
            (Role::User, "one"),
            (Role::Assistant, "half"),
            (Role::Assistant, "whole"),
        ];
        let tried = turns(&view(&rows, None));
        assert_eq!(tried.len(), 1);
        assert_eq!(question(&tried[0]), Some("one"));
        assert_eq!(tried[0].earlier.len(), 1);
        assert_eq!(&*tried[0].earlier[0].text, "half");
        assert!(matches!(&tried[0].answer, Answer::Settled(row) if &*row.text == "whole"));

        // The try that runs is the answer, and the turn gets taller.
        let stopped = turns(&view(&rows[..2], None));
        let trying = turns(&view(&rows[..2], Some("")));
        assert_eq!(trying.len(), 1);
        assert!(trying[0].is_live());
        assert_eq!(trying[0].earlier.len(), 1);
        assert_eq!(
            Change::between(&stopped, &trying),
            Change::Grew {
                added: 0,
                resized: Some(0)
            }
        );
    }

    #[test]
    fn only_the_last_turn_offers_another_try_and_not_while_one_runs() {
        let rows = [
            (Role::User, "one"),
            (Role::Assistant, "first"),
            (Role::User, "two"),
            (Role::Assistant, "second"),
        ];
        let offers = |turns: &[Turn]| turns.iter().map(|turn| turn.retry).collect::<Vec<_>>();
        assert_eq!(
            offers(&turns(&view(&rows, None))),
            [None, Some(Retry::AskAgain)]
        );
        assert_eq!(offers(&turns(&view(&rows[..3], Some("")))), [None, None]);
        assert_eq!(turns(&view(&[], None)), []);
    }

    #[test]
    fn a_growing_answer_resizes_only_its_own_turn() {
        let shown = turns(&view(&[(Role::User, "one")], Some("fir")));
        let next = turns(&view(&[(Role::User, "one")], Some("first")));

        assert_eq!(
            Change::between(&shown, &next),
            Change::Grew {
                added: 0,
                resized: Some(0)
            }
        );
    }

    #[test]
    fn a_tick_of_the_clock_resizes_nothing() {
        let shown = turns(&view(&[(Role::User, "one")], Some("first")));
        let mut later = view(&[(Role::User, "one")], Some("first"));
        if let Some(live) = later.live.as_mut() {
            live.elapsed = Duration::from_secs(9);
        }

        assert_eq!(
            Change::between(&shown, &turns(&later)),
            Change::Grew {
                added: 0,
                resized: None
            }
        );
    }

    #[test]
    fn a_proposal_that_comes_or_goes_resizes_its_turn() {
        use crate::chat::{About, Proposal};
        let shown = turns(&view(&[(Role::User, "one")], Some("first")));
        let mut asking = view(&[(Role::User, "one")], Some("first"));
        if let Some(live) = asking.live.as_mut() {
            live.proposal = Some(Proposal {
                id: ProposalId::new(),
                about: About::Temperature,
                provider: None,
                now: Arc::from("0.7"),
                to: Arc::from("0.2"),
                reason: Arc::default(),
                can_save: false,
                open: false,
            });
        }
        let asked = turns(&asking);
        let resized = Change::Grew {
            added: 0,
            resized: Some(0),
        };

        assert_eq!(Change::between(&shown, &asked), resized);
        assert_eq!(Change::between(&asked, &shown), resized);

        // Its buttons begin to take an answer: nothing changes height.
        if let Some(proposal) = asking.live.as_mut().and_then(|live| live.proposal.as_mut()) {
            proposal.open = true;
        }
        assert_eq!(
            Change::between(&asked, &turns(&asking)),
            Change::Grew {
                added: 0,
                resized: None
            }
        );
    }

    #[test]
    fn a_finished_answer_resizes_its_turn_for_the_receipt() {
        let shown = turns(&view(&[(Role::User, "one")], Some("first")));
        let next = turns(&view(
            &[(Role::User, "one"), (Role::Assistant, "first")],
            None,
        ));

        assert_eq!(
            Change::between(&shown, &next),
            Change::Grew {
                added: 0,
                resized: Some(0)
            }
        );
    }

    #[test]
    fn a_shorter_list_is_a_different_conversation() {
        let shown = turns(&view(&[(Role::User, "one"), (Role::User, "two")], None));

        assert_eq!(Change::between(&shown, &[]), Change::Replaced { count: 0 });
    }

    #[test]
    fn the_status_row_names_the_step_and_the_time() {
        let turns = turns(&view(&[(Role::User, "one")], Some("fir")));

        assert_eq!(turns[0].status(), "Writing the answer · 0:01 · Esc stops");
    }

    #[test]
    fn only_the_last_answer_says_why_it_failed() {
        let refused = Row {
            ending: Ending::Failed(Arc::from("this model does not take the effort \"none\"")),
            ..Row::complete(Role::Assistant, "")
        };
        let mut said = view(&[(Role::User, "one")], None);
        said.settled = said.settled.iter().cloned().chain([refused]).collect();

        assert_eq!(
            last_failure(&turns(&said)),
            Some("this model does not take the effort \"none\"")
        );

        // An answer after it clears it, and so does one that is arriving.
        said.settled = said
            .settled
            .iter()
            .cloned()
            .chain([
                Row::complete(Role::User, "two"),
                Row::complete(Role::Assistant, "fine"),
            ])
            .collect();
        assert_eq!(last_failure(&turns(&said)), None);
        assert_eq!(last_failure(&[]), None);
    }

    #[test]
    fn an_empty_conversation_has_no_turns() {
        assert!(turns(&ChatView::default()).is_empty());
    }

    #[test]
    fn a_question_and_its_answer_are_one_turn() {
        let turns = turns(&view(
            &[
                (Role::User, "one"),
                (Role::Assistant, "first"),
                (Role::User, "two"),
                (Role::Assistant, "second"),
            ],
            None,
        ));

        assert_eq!(turns.len(), 2);
        assert_eq!(question(&turns[0]), Some("one"));
        assert_eq!(turns[1].number, 2);
        assert!(matches!(&turns[1].answer, Answer::Settled(row) if row.text.as_ref() == "second"));
    }

    #[test]
    fn the_answer_in_flight_belongs_to_the_last_question() {
        let turns = turns(&view(
            &[
                (Role::User, "one"),
                (Role::Assistant, "first"),
                (Role::User, "two"),
            ],
            Some("sec"),
        ));

        assert_eq!(turns.len(), 2);
        assert!(!turns[0].is_live());
        assert!(turns[1].is_live());
        assert_eq!(question(&turns[1]), Some("two"));
    }

    #[test]
    fn a_question_with_no_answer_yet_is_still_a_turn() {
        let turns = turns(&view(&[(Role::User, "one")], None));

        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].answer, Answer::Missing);
    }

    #[test]
    fn an_answer_with_no_question_gets_its_own_turn() {
        let turns = turns(&view(
            &[(Role::Assistant, "hello"), (Role::User, "one")],
            None,
        ));

        assert_eq!(turns.len(), 2);
        assert_eq!(question(&turns[0]), None);
        assert_eq!(question(&turns[1]), Some("one"));
    }
}
