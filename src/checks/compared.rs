//! What two sets of runs say beside each other: a turn as it was asked, and
//! the same turn as the chat is set now.
//!
//! An answer that the token limit cut off can miss a check for want of room.
//! It says nothing of which way of asking is better, so it is left out of
//! both rates and counted apart.

use acton_ai::again::follow::{Batch, Stage};
use acton_ai::again::{PassRate, RateChange, Run, RunEnding, RunSet, RunsFinished, Tally};

/// The runs in the order to look at them, each set for itself: the engine
/// puts the ones that went wrong first, whichever set they are of.
#[must_use]
pub fn in_order(batch: &Batch) -> Vec<&Run> {
    let mut runs = batch.in_order();
    runs.sort_by_key(|run| run.set);
    runs
}

/// What the runs of one set come to.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    /// How many of the whole answers passed the checks. `None` where there
    /// were no checks or no whole answers.
    pub rate: Option<PassRate>,
    /// What they add up to, the ones that were cut off among them.
    pub tally: Tally,
}

/// What the two sets come to.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    /// The runs that were asked as the turn was.
    pub recorded: Side,
    /// The runs that were asked as the chat is set now.
    pub now: Side,
    /// How far the second rate is from the first. `None` where one of them
    /// has none.
    pub change: Option<RateChange>,
}

impl Compared {
    /// Reads it from the runs that ended.
    #[must_use]
    pub fn of(finished: &RunsFinished) -> Self {
        let side = |set| Side {
            rate: whole(finished.runs.iter().filter(|run| run.set == set)),
            tally: finished.tally_in(set),
        };
        let (recorded, now) = (side(RunSet::Recorded), side(RunSet::Now));
        let change = recorded
            .rate
            .zip(now.rate)
            .map(|(before, after)| RateChange::between(before, after));
        Self {
            recorded,
            now,
            change,
        }
    }

    /// The same of a batch that is over. `None` where its plan compares
    /// nothing, and while runs of it are out.
    #[must_use]
    pub fn in_batch(batch: &Batch) -> Option<Self> {
        batch.plan.compared.as_ref()?;
        match &batch.stage {
            Stage::Over(finished) => Some(Self::of(finished)),
            _ => None,
        }
    }

    /// How many answers were left out of the rates.
    #[must_use]
    pub const fn cut_off(&self) -> usize {
        self.recorded.tally.cut_off + self.now.tally.cut_off
    }
}

/// How many of the runs whose answer is whole passed.
fn whole<'a>(runs: impl Iterator<Item = &'a Run>) -> Option<PassRate> {
    let (mut passed, mut of) = (0, 0);
    for run in runs.filter(|run| !run.cut_off) {
        match run.ending {
            RunEnding::Passed => {
                passed += 1;
                of += 1;
            }
            RunEnding::Failed(_) => of += 1,
            _ => {}
        }
    }
    PassRate::of(passed, of)
}

#[cfg(test)]
mod tests {
    use acton_ai::case::CheckFailure;

    use super::*;

    fn run(number: usize, passes: bool, cut_off: bool) -> Run {
        let ending = if passes {
            RunEnding::Passed
        } else {
            RunEnding::Failed(vec![CheckFailure::NotJson])
        };
        let mut run = Run::new(number, ending);
        run.cut_off = cut_off;
        run
    }

    fn counted(runs: &[Run]) -> Option<(usize, usize)> {
        whole(runs.iter()).map(|rate| (rate.passed, rate.of))
    }

    #[test]
    fn an_answer_that_was_cut_off_counts_neither_way() {
        let runs = [
            run(1, true, false),
            run(2, false, false),
            run(3, false, true),
            run(4, true, true),
        ];
        assert_eq!(counted(&runs), Some((1, 2)));
        assert_eq!(counted(&runs[2..]), None);
    }

    #[test]
    fn a_run_without_an_answer_or_a_check_counts_neither_way() {
        let broke = RunEnding::Broke {
            why: "it went away".to_owned(),
        };
        let runs = [
            Run::new(1, broke),
            Run::new(2, RunEnding::Stopped),
            Run::new(3, RunEnding::Answered),
        ];
        assert_eq!(counted(&runs), None);
        assert_eq!(counted(&[]), None);
    }
}
