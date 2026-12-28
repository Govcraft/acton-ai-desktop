//! What came of asking a kept question, as pure rules over what the engine
//! reports.
//!
//! Only a wrong answer makes a question a failed one. A trial that never got
//! as far as an answer, because the provider was down or a sign-in is
//! missing, says nothing about the question, so it stands apart.

use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::error::FailureClass;
use acton_ai::eval::TrialResult;
use acton_ai::record::{RunRecord, ToolDecision};
use acton_ai::types::TurnId;

/// How the engine names whoever decides on a call that needs a yes. Nobody
/// is asked while kept questions run, so a refusal by it is one for want of
/// a person.
const ASKED: &str = "callback";

/// How one finished trial counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counts {
    /// The answer has what a right one must have.
    Right,
    /// It has not, or the model ended without one.
    Wrong,
    /// There is no telling: the trial failed for a reason that is not the
    /// model's.
    Untold,
}

/// How a finished trial counts.
///
/// A model that ran in circles, used up its rounds or said nothing has not
/// answered the question, which is a wrong answer. Whatever else ends a run
/// is not the model's doing.
#[must_use]
pub fn counts(result: &TrialResult) -> Counts {
    let the_models = [
        FailureClass::NoAnswer,
        FailureClass::LimitReached,
        FailureClass::NoProgress,
    ];
    match &result.error {
        _ if result.passed => Counts::Right,
        None => Counts::Wrong,
        Some(error) if the_models.iter().any(|class| class.name() == error.kind) => Counts::Wrong,
        Some(_) => Counts::Untold,
    }
}

/// How many of these answers were right, and how many could be judged.
pub fn passed<'a>(results: impl IntoIterator<Item = &'a TrialResult>) -> (usize, usize) {
    results
        .into_iter()
        .fold((0, 0), |(right, judged), result| match counts(result) {
            Counts::Right => (right + 1, judged + 1),
            Counts::Wrong => (right, judged + 1),
            Counts::Untold => (right, judged),
        })
}

/// One asking of a question.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trial {
    /// Which of its question's this is, counted from 1.
    pub number: usize,
    /// The turn the model answered in, once it was asked.
    pub run: Option<TurnId>,
    /// The file of its record, where one is kept.
    pub record: Option<PathBuf>,
    /// What came of it. `None` while the model answers, and for good when
    /// the evaluation ended first.
    pub result: Option<Arc<TrialResult>>,
    /// The tools it called that were refused because nobody is asked.
    pub refused: Arc<[Arc<str>]>,
}

/// How a question stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stands {
    /// An answer was wrong.
    Failed,
    /// No answer was wrong, and there is no telling about at least one.
    Untold,
    /// Every answer there is was right.
    Passed,
    /// There is no answer yet, or none any more.
    Unasked,
}

/// A kept question with what came of it so far.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// Its name in the file.
    pub case: Arc<str>,
    /// The trials that began, by their number.
    pub trials: Vec<Trial>,
}

impl Question {
    /// How many of its trials count as `wanted`.
    #[must_use]
    pub fn how_many(&self, wanted: Counts) -> usize {
        let results = self.trials.iter().filter_map(|trial| trial.result.as_ref());
        results.filter(|result| counts(result) == wanted).count()
    }

    /// How it stands.
    #[must_use]
    pub fn stands(&self) -> Stands {
        [
            (Counts::Wrong, Stands::Failed),
            (Counts::Untold, Stands::Untold),
            (Counts::Right, Stands::Passed),
        ]
        .into_iter()
        .find(|(wanted, _)| self.how_many(*wanted) > 0)
        .map_or(Stands::Unasked, |(_, stands)| stands)
    }
}

/// How many of the questions stand as `wanted`.
#[must_use]
pub fn standing(questions: &[Question], wanted: Stands) -> usize {
    questions
        .iter()
        .filter(|question| question.stands() == wanted)
        .count()
}

/// What answers cost, as far as the engine knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Paid {
    /// In millionths of a dollar.
    pub microusd: u64,
    /// How many answers have no known cost.
    pub unknown: usize,
}

/// What these answers cost together.
#[must_use]
pub fn paid<'a>(results: impl IntoIterator<Item = &'a TrialResult>) -> Paid {
    results
        .into_iter()
        .fold(Paid::default(), |paid, result| match result.cost_microusd {
            Some(cost) => Paid {
                microusd: paid.microusd.saturating_add(cost),
                ..paid
            },
            None => Paid {
                unknown: paid.unknown + 1,
                ..paid
            },
        })
}

/// The tools whose calls were refused in a run because nobody is asked, each
/// once.
#[must_use]
pub fn refused(record: &RunRecord) -> Arc<[Arc<str>]> {
    let calls = record.tool_calls.iter();
    let unasked = calls
        .filter(|call| call.decision == ToolDecision::Refused && call.decided_by == ASKED)
        .map(|call| call.name.as_str());
    let mut names: Vec<&str> = Vec::new();
    for name in unasked {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.into_iter().map(Arc::from).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    /// A finished trial, with an error of this kind if one is given.
    pub(crate) fn result(number: usize, passed: bool, error: Option<&str>) -> TrialResult {
        let error = error.map(|kind| json!({"kind": kind, "message": "it says why"}));
        serde_json::from_value(json!({
            "trial": number,
            "passed": passed,
            "error": error,
            "duration_ms": 1200,
            "input_tokens": 10,
            "output_tokens": 5,
            "cost_microusd": null,
        }))
        .expect("a result as the engine writes it")
    }

    fn question(results: &[(bool, Option<&str>)]) -> Question {
        let trials = results
            .iter()
            .zip(1..)
            .map(|((passed, error), number)| Trial {
                number,
                result: Some(Arc::new(result(number, *passed, *error))),
                ..Trial::default()
            });
        Question {
            case: Arc::from("a"),
            trials: trials.collect(),
        }
    }

    #[test]
    fn only_a_wrong_answer_makes_a_question_a_failed_one() {
        let right = (true, None);
        let wrong = (false, None);
        let down = (false, Some("provider"));

        assert_eq!(question(&[right, right]).stands(), Stands::Passed);
        assert_eq!(question(&[right, wrong]).stands(), Stands::Failed);
        assert_eq!(question(&[right, down]).stands(), Stands::Untold);
        assert_eq!(question(&[down, wrong]).stands(), Stands::Failed);
        assert_eq!(question(&[]).stands(), Stands::Unasked);
    }

    #[test]
    fn a_share_leaves_out_the_answers_that_could_not_be_judged() {
        let right = result(1, true, None);
        let wrong = result(2, false, None);
        let down = result(3, false, Some("provider"));

        assert_eq!(passed([&right, &wrong, &down, &right]), (2, 3));
        assert_eq!(passed([&down]), (0, 0));
    }

    #[test]
    fn what_answers_cost_says_how_many_have_no_known_cost() {
        let mut priced = result(1, true, None);
        priced.cost_microusd = Some(700);
        let free = result(2, true, None);

        let paid = paid([&priced, &free, &priced]);

        assert_eq!((paid.microusd, paid.unknown), (1400, 1));
        assert_eq!(super::paid([]), Paid::default());
    }

    #[test]
    fn a_trial_that_failed_counts_by_whose_doing_it_was() {
        for of_the_model in ["no_answer", "limit_reached", "no_progress"] {
            let failed = result(1, false, Some(of_the_model));
            assert_eq!(counts(&failed), Counts::Wrong, "{of_the_model}");
        }
        for of_another in ["provider", "sign_in_required", "runtime", "a new kind"] {
            let failed = result(1, false, Some(of_another));
            assert_eq!(counts(&failed), Counts::Untold, "{of_another}");
        }
    }

    #[test]
    fn a_question_whose_trials_were_cut_short_has_no_answer() {
        let cut_short = Question {
            case: Arc::from("a"),
            trials: vec![Trial {
                number: 1,
                ..Trial::default()
            }],
        };

        assert_eq!(cut_short.stands(), Stands::Unasked);
        assert_eq!(standing(&[cut_short], Stands::Unasked), 1);
    }

    #[test]
    fn a_call_is_named_once_and_only_when_nobody_was_asked() {
        let call = |name: &str, decision: &str, by: &str| {
            json!({
                "turn_id": "t", "round": 1, "id": "c", "name": name, "arguments": {},
                "arguments_run": null, "decision": decision, "decided_by": by,
                "started_at": "2026-12-28T10:00:00Z", "duration_ms": 1,
                "result": {"error": "refused"},
            })
        };
        let record: RunRecord = serde_json::from_value(json!({
            "schemaVersion": 1,
            "started_at": "2026-12-28T10:00:00Z",
            "finished_at": "2026-12-28T10:00:01Z",
            "duration_ms": 1000,
            "usage": {
                "input_tokens": 0, "output_tokens": 0,
                "cache_read_tokens": 0, "cache_creation_tokens": 0,
            },
            "cost": null,
            "tools": [],
            "messages": [],
            "rounds": [],
            "tool_calls": [
                call("bash", "refused", ASKED),
                call("bash", "refused", ASKED),
                call("read_file", "approved", "policy"),
                call("write_file", "refused", "denylist"),
                call("edit_file", "refused", ASKED),
            ],
        }))
        .expect("a record as the engine writes it");

        let names: Vec<_> = refused(&record).iter().map(ToString::to_string).collect();
        assert_eq!(names, ["bash", "edit_file"]);
    }
}
