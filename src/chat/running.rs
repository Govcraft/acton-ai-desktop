//! The turn the person has run again.
//!
//! What the runs would do, which of them are out, and what came of each.
//! The runs themselves are the engine's ([`crate::checks::runs`]).

use std::sync::Arc;

use acton_ai::again::{
    AgainErrorKind, NeedsYes, PassRate, Run, RunEnding, RunPlan, RunsFinished, Tally,
};
use acton_ai::case::Expect;
use acton_ai::types::{BatchId, TurnId};

use crate::checks::compared::Compared;
use crate::checks::runs::NotPlanned;

/// How planning runs stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Planning {
    /// Nobody asked.
    #[default]
    No,
    /// The engine is finding out what they would do.
    Asked,
    /// They would do this.
    There(Arc<RunPlan>),
    /// The person said yes to this plan, and the engine is about to start.
    Starting(Arc<RunPlan>),
    /// They can't be made, and why.
    None(NotPlanned),
}

/// How a batch of runs stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// They are being made.
    Out,
    /// The person stopped them, and what is under way is ending.
    Stopping,
    /// The last one ended.
    Over(Over),
    /// Nobody heard how they ended.
    Lost,
}

/// What a batch comes to.
#[derive(Clone, Debug, PartialEq)]
pub struct Over {
    /// How many passed the checks. `None` where there were none, or no run
    /// answered.
    pub rate: Option<PassRate>,
    /// What they add up to.
    pub tally: Tally,
    /// What the two ways of asking come to beside each other, where the plan
    /// compares them.
    pub compared: Option<Box<Compared>>,
    /// How many records of older runs had to go.
    pub removed: usize,
}

/// The runs that were started together.
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    /// What the person said yes to.
    pub plan: Arc<RunPlan>,
    /// The runs that ended, in the order of their numbers. Where two ways of
    /// asking are compared, those as recorded come first, and each way has
    /// numbers of its own.
    pub runs: Vec<Run>,
    /// How they stand.
    pub stage: Stage,
}

impl Batch {
    const fn of(plan: Arc<RunPlan>) -> Self {
        Self {
            plan,
            runs: Vec::new(),
            stage: Stage::Out,
        }
    }

    /// Whether some are still being made.
    #[must_use]
    pub const fn is_out(&self) -> bool {
        matches!(self.stage, Stage::Out | Stage::Stopping)
    }

    /// The runs in the order to look at them: by their numbers while some
    /// are still out, so that none moves under the person's hand, and the
    /// ones that went wrong first after that.
    #[must_use]
    pub fn in_order(&self) -> Vec<&Run> {
        let mut runs: Vec<&Run> = self.runs.iter().collect();
        if !self.is_out() {
            runs.sort_by_key(|run| (run.set, rank(&run.ending)));
        }
        runs
    }
}

/// Where a run stands among those of its batch.
const fn rank(ending: &RunEnding) -> u8 {
    match ending {
        RunEnding::Failed(_) => 0,
        RunEnding::Broke { .. } => 1,
        RunEnding::Stopped => 3,
        _ => 2,
    }
}

/// What was done about running the turns of a chat again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Running {
    /// The plan for the turn at hand.
    pub planning: Planning,
    /// The runs that were made, the last ones of each turn.
    batches: Vec<Arc<Batch>>,
    /// How often a plan was asked for.
    asked: u64,
}

impl Running {
    /// The runs of `turn`.
    #[must_use]
    pub fn of(&self, turn: &TurnId) -> Option<&Arc<Batch>> {
        self.batches.iter().find(|batch| batch.plan.turn == *turn)
    }

    /// The runs that are still being made.
    #[must_use]
    pub fn out(&self) -> Option<&Arc<Batch>> {
        self.batches.iter().find(|batch| batch.is_out())
    }

    /// The person wants to know what runs would do. The number of that
    /// asking, and `None` when it is not to be asked: one batch is made at
    /// a time.
    pub(super) fn plan(&mut self) -> Option<u64> {
        let busy = matches!(self.planning, Planning::Asked | Planning::Starting(_))
            || self.out().is_some();
        (!busy).then(|| {
            self.planning = Planning::Asked;
            self.asked += 1;
            self.asked
        })
    }

    /// What the engine answered to the asking with this number.
    pub(super) fn planned(&mut self, nth: u64, answer: Result<RunPlan, NotPlanned>) {
        if self.planning == Planning::Asked && nth == self.asked {
            self.planning = match answer {
                Ok(plan) => Planning::There(Arc::new(plan)),
                Err(why) => Planning::None(why),
            };
        }
    }

    /// Another turn is at hand, so the plan is not for it.
    pub(super) fn go_to_another(&mut self) {
        // One that is starting goes on: the person said yes to it.
        if !matches!(self.planning, Planning::Starting(_)) {
            self.planning = Planning::No;
        }
    }

    /// The person starts the runs of the plan `batch`. The plan, when that is
    /// to be done.
    pub(super) fn start(&mut self, batch: &BatchId) -> Option<Arc<RunPlan>> {
        let plan = match &self.planning {
            Planning::There(plan) if plan.batch == *batch && self.out().is_none() => {
                Arc::clone(plan)
            }
            _ => return None,
        };
        self.planning = Planning::Starting(Arc::clone(&plan));
        Some(plan)
    }

    /// What the engine answered to that. Whether these runs are wanted: some
    /// that started and are not, have to be stopped.
    pub(super) fn started(&mut self, batch: &BatchId, result: Result<(), NotPlanned>) -> bool {
        let plan = match &self.planning {
            Planning::Starting(plan) if plan.batch == *batch => Arc::clone(plan),
            _ => return false,
        };
        self.planning = match result {
            Ok(()) => {
                self.batches.retain(|other| other.plan.turn != plan.turn);
                self.batches.push(Arc::new(Batch::of(plan)));
                Planning::No
            }
            // Something asks for a yes that did not when it was planned.
            // The plan still stands, and the person sees that too.
            Err(NotPlanned::Because(AgainErrorKind::NotAgreed { missing })) => {
                Planning::There(Arc::new(asking_for(&plan, missing)))
            }
            Err(why) => Planning::None(why),
        };
        true
    }

    fn named(&mut self, batch: &BatchId) -> Option<&mut Batch> {
        let found = self
            .batches
            .iter_mut()
            .find(|other| other.plan.batch == *batch)?;
        found.is_out().then(|| Arc::make_mut(found))
    }

    /// A run of `batch` ended.
    pub(super) fn came_in(&mut self, batch: &BatchId, run: &Run) {
        if let Some(batch) = self.named(batch) {
            let place = |run: &Run| (run.set, run.number);
            batch.runs.retain(|other| place(other) != place(run));
            let at = batch
                .runs
                .partition_point(|other| place(other) < place(run));
            batch.runs.insert(at, run.clone());
        }
    }

    /// The last run of a batch ended.
    pub(super) fn finished(&mut self, finished: &RunsFinished) {
        if let Some(batch) = self.named(&finished.batch) {
            // There are none when the engine went down under them. What
            // came in before that is still so.
            if finished.runs.is_empty() {
                batch.stage = Stage::Lost;
                return;
            }
            batch.runs.clone_from(&finished.runs);
            batch.stage = Stage::Over(Over {
                rate: finished.rate,
                tally: finished.tally(),
                compared: batch
                    .plan
                    .compared
                    .is_some()
                    .then(|| Box::new(Compared::of(finished))),
                removed: finished.removed,
            });
        }
    }

    /// The person stops the runs that are out. Which ones, when there are
    /// any that were not stopped yet.
    pub(super) fn stop(&mut self) -> Option<BatchId> {
        let out = self
            .batches
            .iter_mut()
            .find(|batch| batch.stage == Stage::Out)?;
        Arc::make_mut(out).stage = Stage::Stopping;
        Some(out.plan.batch.clone())
    }

    /// The runs nobody listens to any more once this is gone.
    pub(super) fn left_out(&self) -> Option<BatchId> {
        let starting = match &self.planning {
            Planning::Starting(plan) => Some(plan),
            _ => None,
        };
        let plan = self.out().map(|batch| &batch.plan).or(starting)?;
        Some(plan.batch.clone())
    }

    /// The same for a front that starts again: the runs report to the last
    /// one.
    pub(super) fn without_answers(mut self, lost: &str) -> Self {
        if matches!(self.planning, Planning::Asked | Planning::Starting(_)) {
            self.planning = Planning::None(NotPlanned::Unheard(Arc::from(lost)));
        }
        for batch in self.batches.iter_mut().filter(|batch| batch.is_out()) {
            Arc::make_mut(batch).stage = Stage::Lost;
        }
        self
    }
}

/// The plan, asking for a yes to `missing` as well.
fn asking_for(plan: &RunPlan, missing: Vec<NeedsYes>) -> RunPlan {
    let mut plan = plan.clone();
    for reason in missing {
        if !plan.needs_yes.contains(&reason) {
            plan.needs_yes.push(reason);
        }
    }
    plan
}

/// Whether `plan` is what the person has on the page: so many runs, compared
/// with the chat as it is set now or not, and with these checks. A plan that
/// was made with others is not theirs any more.
#[must_use]
pub fn fits(plan: &RunPlan, times: usize, compare: bool, expect: Option<&Expect>) -> bool {
    plan.times == times && plan.compared.is_some() == compare && plan.expect.as_ref() == expect
}
