//! The answer the person holds to checks.
//!
//! Which turn that is, what a model proposed for it and what became of
//! keeping it. The checks they write are theirs until they keep them, so
//! they are not in here: whoever shows them has them
//! ([`crate::checks::draft`]). Running the turn again is
//! [`Followed`].

use std::path::Path;
use std::sync::Arc;

use acton_ai::again::follow::{Followed, NotPlanned, Planning};
use acton_ai::case::{Expect, Kept, Proposal};
use acton_ai::types::{BatchId, TurnId};

use crate::checks::runs::{CasesFile, Planned};
use crate::checks::{Checker, Not, Turn};

/// Which turn is to be checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Which {
    /// The last one on record.
    Last,
    /// This one.
    Turn(TurnId),
}

impl Which {
    /// Its name, where it is known.
    #[must_use]
    pub fn id(self) -> Option<TurnId> {
        match self {
            Self::Last => None,
            Self::Turn(turn) => Some(turn),
        }
    }
}

/// How asking a model for a check stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Proposing {
    /// Nobody was asked.
    #[default]
    No,
    /// It is being asked.
    Asked,
    /// It proposed this.
    Came(Arc<Proposal>),
    /// It proposed nothing, and why.
    None(Not),
}

/// How keeping the turn stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Keeping {
    /// It was not asked for.
    #[default]
    No,
    /// It is being kept with these checks.
    UnderWay(Expect),
    /// It is kept.
    Done {
        /// The checks it was kept with.
        with: Expect,
        /// What the engine says of the case.
        kept: Arc<Kept>,
    },
    /// It is not, and why.
    Failed(Not),
}

/// A turn, and what was done about checking it.
#[derive(Clone, Debug, PartialEq)]
pub struct Checking {
    /// The file the cases go to.
    pub dataset: Arc<Path>,
    /// Whether a model may be asked for a check.
    pub asks_a_model: bool,
    /// The turn. `None` while none was read.
    pub turn: Option<Arc<Turn>>,
    /// The turn that is being read.
    pub reading: Option<Which>,
    /// Why the turn that was asked for last is not the one that is shown.
    /// The inner `None` is that there is no turn on record.
    pub not_there: Option<Option<Arc<str>>>,
    /// What came of asking a model about the turn.
    pub proposing: Proposing,
    /// What came of keeping it.
    pub keeping: Keeping,
    /// What came of running the turns again.
    pub running: Followed,
    /// How the runs that were planned last find the file with the cases.
    cases: CasesFile,
    /// How often a model was asked.
    asked: u64,
}

/// One time a model is asked about a turn. The answer to it is told from
/// that to an earlier one, which can come late.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Ask {
    /// The turn.
    pub turn: TurnId,
    nth: u64,
}

impl Checking {
    /// For a chat whose turns this checks.
    pub(super) fn with(checker: &Checker) -> Self {
        Self {
            dataset: Arc::clone(checker.dataset()),
            asks_a_model: checker.asks_a_model(),
            turn: None,
            reading: None,
            not_there: None,
            proposing: Proposing::No,
            keeping: Keeping::No,
            running: Followed::default(),
            cases: CasesFile::default(),
            asked: 0,
        }
    }

    /// The same for a front that starts again: what the last one waited for
    /// is not heard any more.
    pub(super) fn without_answers(mut self) -> Self {
        const LOST: &str = "it was interrupted";
        if self.reading.take().is_some() {
            self.not_there = Some(Some(Arc::from(LOST)));
        }
        if self.proposing == Proposing::Asked {
            self.proposing = Proposing::None(Not::Unheard(Arc::from(LOST)));
        }
        if matches!(self.keeping, Keeping::UnderWay(_)) {
            self.keeping = Keeping::Failed(Not::Unheard(Arc::from(LOST)));
        }
        self.running = self.running.without_answers(LOST);
        self
    }

    /// What was answered to the asking `nth` for a plan of runs.
    pub(super) fn planned(&mut self, nth: u64, answer: Result<Planned, NotPlanned>) {
        let (answer, cases) = match answer {
            Ok(Planned { plan, cases }) => (Ok(plan), cases),
            Err(why) => (Err(why), CasesFile::default()),
        };
        let batch = answer.as_ref().ok().map(|plan| plan.batch.clone());
        self.running.planned(nth, answer);
        // An answer that came too late is not taken in.
        if let Planning::There(plan) = &self.running.planning
            && Some(&plan.batch) == batch.as_ref()
        {
            self.cases = cases;
        }
    }

    /// Whether the runs that were planned last can open the file with the
    /// kept cases. One that was kept since they were planned counts.
    #[must_use]
    pub const fn runs_find_the_cases(&self) -> bool {
        match self.cases {
            CasesFile::There => true,
            CasesFile::NotYet => matches!(self.keeping, Keeping::Done { .. }),
            CasesFile::Elsewhere => false,
        }
    }

    /// The runs of `batch` were not started, because the chat could not say
    /// how it is set now.
    pub(super) fn not_begun(&mut self, batch: &BatchId, why: NotPlanned) {
        if matches!(&self.running.planning, Planning::Starting(plan) if plan.batch == *batch) {
            self.running.planning = Planning::None(why);
        }
    }

    /// The person wants to check `which`. Whether it is to be read: while
    /// a turn is being kept they stay with it, to hear what came of that.
    pub(super) fn go_to(&mut self, which: &Which) -> bool {
        let stays =
            matches!(self.keeping, Keeping::UnderWay(_)) || self.reading.as_ref() == Some(which);
        if !stays {
            self.reading = Some(which.clone());
            self.not_there = None;
        }
        !stays
    }

    /// What the records say of the turn that was asked for. Whether a model
    /// is still being asked about a turn that is not shown any more.
    pub(super) fn read(&mut self, asked: &Which, answer: Result<Option<Turn>, Arc<str>>) -> bool {
        if self.reading.as_ref() != Some(asked) {
            return false;
        }
        self.reading = None;
        let turn = match answer {
            Ok(Some(turn)) => turn,
            Ok(None) => {
                self.not_there = Some(None);
                return false;
            }
            Err(why) => {
                self.not_there = Some(Some(why));
                return false;
            }
        };
        let is_another = !self.is_of(&turn.id);
        self.turn = Some(Arc::new(turn));
        if !is_another {
            return false;
        }
        self.keeping = Keeping::No;
        self.running.go_to_another();
        std::mem::take(&mut self.proposing) == Proposing::Asked
    }

    fn is_of(&self, turn: &TurnId) -> bool {
        self.turn.as_ref().is_some_and(|shown| shown.id == *turn)
    }

    /// What a model is to be asked. `None` when it is not to be.
    pub(super) fn propose(&mut self) -> Option<Ask> {
        let turn = self.turn.as_ref()?;
        let asks = self.asks_a_model && self.proposing != Proposing::Asked;
        asks.then(|| {
            self.proposing = Proposing::Asked;
            self.asked += 1;
            Ask {
                turn: turn.id.clone(),
                nth: self.asked,
            }
        })
    }

    /// The person does not wait for the model any longer. Whether it was
    /// being asked.
    pub(super) fn skip(&mut self) -> bool {
        let asked = self.proposing == Proposing::Asked;
        if asked {
            self.proposing = Proposing::No;
        }
        asked
    }

    /// What a model answered when it was asked `ask`.
    pub(super) fn proposed(&mut self, ask: &Ask, answer: Result<Proposal, Not>) {
        let is_awaited = self.proposing == Proposing::Asked && ask.nth == self.asked;
        if is_awaited && self.is_of(&ask.turn) {
            self.proposing = match answer {
                Ok(proposal) => Proposing::Came(Arc::new(proposal)),
                Err(why) => Proposing::None(why),
            };
        }
    }

    /// The person keeps `turn` with these checks. Whether that is to be
    /// done: once is enough while it is under way.
    pub(super) fn keep(&mut self, turn: &TurnId, with: &Expect) -> bool {
        let keeps = self.is_of(turn) && !matches!(self.keeping, Keeping::UnderWay(_));
        if keeps {
            self.keeping = Keeping::UnderWay(with.clone());
        }
        keeps
    }

    /// What became of keeping `turn`.
    pub(super) fn kept(&mut self, turn: &TurnId, answer: Result<Kept, Not>) {
        if !self.is_of(turn) {
            return;
        }
        if let Keeping::UnderWay(with) = &mut self.keeping {
            self.keeping = match answer {
                Ok(kept) => Keeping::Done {
                    with: std::mem::take(with),
                    kept: Arc::new(kept),
                },
                Err(why) => Keeping::Failed(why),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::case::CasesErrorKind;

    use super::*;
    use crate::checks::TakesAlong;
    use crate::records::tests::asked;

    fn turn(id: &TurnId) -> Turn {
        Turn {
            id: id.clone(),
            message: Some("Why?".to_owned()),
            record: Arc::new(asked(&[("local", "model-a")])),
            earlier: None,
            later: None,
            checks: None,
            takes_along: Ok(TakesAlong::default()),
        }
    }

    fn none() -> Checking {
        Checking {
            dataset: Arc::from(Path::new("cases.jsonl")),
            asks_a_model: true,
            turn: None,
            reading: None,
            not_there: None,
            proposing: Proposing::No,
            keeping: Keeping::No,
            running: Followed::default(),
            cases: CasesFile::default(),
            asked: 0,
        }
    }

    fn at(id: &TurnId) -> Checking {
        let mut checking = none();
        assert!(checking.go_to(&Which::Last));
        assert!(!checking.read(&Which::Last, Ok(Some(turn(id)))));
        checking
    }

    fn because(why: &str) -> Not {
        Not::Unheard(Arc::from(why))
    }

    #[test]
    fn an_answer_counts_for_the_turn_that_was_asked_for_last() {
        let (first, second) = (TurnId::new(), TurnId::new());
        let mut checking = none();
        assert!(checking.go_to(&Which::Last));
        assert!(!checking.go_to(&Which::Last), "it is being read already");
        assert!(checking.go_to(&Which::Turn(first.clone())));

        checking.read(&Which::Last, Ok(Some(turn(&second))));
        assert_eq!(checking.turn, None);
        checking.read(&Which::Turn(first.clone()), Ok(Some(turn(&first))));
        assert!(checking.is_of(&first));
        assert_eq!(checking.reading, None);
    }

    #[test]
    fn a_turn_that_is_not_there_leaves_the_one_that_is() {
        let (first, gone) = (TurnId::new(), TurnId::new());
        let mut checking = at(&first);
        let gone = Which::Turn(gone);
        checking.go_to(&gone);
        checking.read(&gone, Ok(None));
        assert_eq!(checking.not_there, Some(None));
        assert!(checking.is_of(&first));

        checking.go_to(&gone);
        assert_eq!(checking.not_there, None);
    }

    #[test]
    fn what_was_done_about_a_turn_stays_with_it() {
        let (first, second) = (TurnId::new(), TurnId::new());
        let mut checking = at(&first);
        let ask = checking.propose().expect("nothing is asked yet");
        assert_eq!(ask.turn, first);
        assert_eq!(checking.propose(), None, "once is enough");

        // The same turn again changes nothing about it.
        checking.go_to(&Which::Last);
        assert!(!checking.read(&Which::Last, Ok(Some(turn(&first)))));
        assert_eq!(checking.proposing, Proposing::Asked);

        // Another one is not what the model is asked about.
        checking.go_to(&Which::Last);
        assert!(checking.read(&Which::Last, Ok(Some(turn(&second)))));
        assert_eq!(checking.proposing, Proposing::No);
        checking.proposed(&ask, Err(because("late")));
        assert_eq!(checking.proposing, Proposing::No);
    }

    #[test]
    fn a_model_is_asked_only_where_it_may_be() {
        let mut checking = at(&TurnId::new());
        checking.asks_a_model = false;
        assert_eq!(checking.propose(), None);
        assert_eq!(none().propose(), None);
    }

    #[test]
    fn skipping_ends_the_asking_and_a_late_answer_is_not_shown() {
        let first = TurnId::new();
        let mut checking = at(&first);
        assert!(!checking.skip());
        let ask = checking.propose().expect("nothing is asked yet");
        assert!(checking.skip());
        let skipped = || Err(Not::Because(CasesErrorKind::Skipped));
        checking.proposed(&ask, skipped());
        assert_eq!(checking.proposing, Proposing::No);

        // It is not the answer to the next one about the same turn either.
        let next = checking.propose().expect("the last one was skipped");
        checking.proposed(&ask, skipped());
        assert_eq!(checking.proposing, Proposing::Asked);
        checking.proposed(&next, Err(because("no idea")));
        assert_eq!(checking.proposing, Proposing::None(because("no idea")));
    }

    #[test]
    fn a_turn_is_kept_once_and_stays_until_that_is_known() {
        let first = TurnId::new();
        let mut checking = at(&first);
        let mut with = Expect::default();
        with.contains.push("yes".to_owned());
        assert!(!checking.keep(&TurnId::new(), &with));
        assert!(checking.keep(&first, &with));
        assert!(!checking.keep(&first, &with));
        assert!(!checking.go_to(&Which::Last));

        checking.kept(&first, Err(because("no room")));
        assert_eq!(checking.keeping, Keeping::Failed(because("no room")));
        assert!(checking.keep(&first, &with), "it can be tried again");
    }

    #[test]
    fn a_front_that_starts_again_waits_for_nothing() {
        let first = TurnId::new();
        let mut checking = at(&first);
        checking.propose();
        checking.keep(&first, &Expect::default());
        let checking = checking.without_answers();
        assert!(matches!(checking.proposing, Proposing::None(_)));
        assert!(matches!(checking.keeping, Keeping::Failed(_)));
        assert_eq!(checking.not_there, None);
        assert!(checking.is_of(&first));
    }
}
