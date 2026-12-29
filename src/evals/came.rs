//! What came of asking a kept question, as pure rules over what the engine
//! reports.
//!
//! Only a wrong answer makes a question a failed one. A trial that says
//! nothing about its answer, as [`TrialResult::outcome`] tells them apart,
//! stands apart here too.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::eval::{Answers, TrialResult};
use acton_ai::record::RunRecord;
use acton_ai::types::TurnId;

/// That nothing of an answer had come a good while after the model was asked.
/// It can still be thinking, and its answer can come at any time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slow {
    /// How long nothing had come then.
    pub after: Duration,
    /// How long a request to the model may take. Then it is given up.
    pub limit: Duration,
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
    /// That the model takes long, while it answers.
    pub slow: Option<Slow>,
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
    /// Nothing was sent: those before told that nothing would come of it.
    Unsent,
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
    /// What came of the trials that are over.
    pub fn results(&self) -> impl Iterator<Item = &TrialResult> {
        self.trials
            .iter()
            .filter_map(|trial| trial.result.as_deref())
    }

    /// How many of its answers were right, of those that could be judged.
    #[must_use]
    pub fn answers(&self) -> Answers {
        Answers::of(self.results())
    }

    /// How many of its trials were not made, because those before them told
    /// that the provider is down, out of reach or refuses the model.
    #[must_use]
    pub fn not_sent(&self) -> usize {
        self.results().filter(|result| result.not_sent).count()
    }

    /// How it stands.
    #[must_use]
    pub fn stands(&self) -> Stands {
        match self.answers() {
            Answers { right, judged, .. } if judged > right => Stands::Failed,
            Answers {
                judged: 0,
                not_judged: untold @ 1..,
                ..
            } if untold == self.not_sent() => Stands::Unsent,
            Answers {
                not_judged: 1.., ..
            } => Stands::Untold,
            Answers { judged: 1.., .. } => Stands::Passed,
            _ => Stands::Unasked,
        }
    }
}

/// A failure that kept answers back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeptBack<'a> {
    /// What it was, in the engine's words.
    pub why: &'a str,
    /// How often the provider was waited for before it was given up.
    pub waits: usize,
}

/// Why those of these that were not sent were not, each failure once. The
/// ones before the last wait were waited for less often than the ones after
/// it, so the most waits count.
#[must_use]
pub fn why_not_sent<'a>(results: impl IntoIterator<Item = &'a TrialResult>) -> Vec<KeptBack<'a>> {
    let mut said: Vec<KeptBack<'a>> = Vec::new();
    let unsent = results.into_iter().filter(|result| result.not_sent);
    for error in unsent.filter_map(|result| result.error.as_ref()) {
        let (why, waits) = (error.message.as_str(), error.waits);
        match said.iter_mut().find(|known| known.why == why) {
            Some(known) => known.waits = known.waits.max(waits),
            None => said.push(KeptBack { why, waits }),
        }
    }
    said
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
    /// What is known of it, in millionths of a dollar.
    pub microusd: u64,
    /// How many answers may have cost more than is known of them.
    pub unknown: usize,
}

/// What these answers cost together. One that was not sent cost nothing. Of
/// one with a request that broke off, only the rest is known.
#[must_use]
pub fn paid<'a>(results: impl IntoIterator<Item = &'a TrialResult>) -> Paid {
    results
        .into_iter()
        .filter(|result| !result.not_sent)
        .fold(Paid::default(), |paid, result| match result.cost_microusd {
            Some(cost) => Paid {
                microusd: paid.microusd.saturating_add(cost),
                ..paid
            },
            None => Paid {
                microusd: paid
                    .microusd
                    .saturating_add(result.at_least_microusd.unwrap_or_default()),
                unknown: paid.unknown + 1,
            },
        })
}

/// The tools whose calls were refused in a run because nobody is asked, each
/// once.
#[must_use]
pub fn refused(record: &RunRecord) -> Arc<[Arc<str>]> {
    let calls = record.tool_calls.iter();
    let unasked = calls
        .filter(|call| call.had_nobody_to_ask())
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
    use acton_ai::approval::refusal;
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

    /// One that was not made, as the engine says it.
    pub(crate) fn not_sent(number: usize) -> TrialResult {
        let mut result = result(number, false, Some("provider"));
        result.not_sent = true;
        result.duration_ms = 0;
        if let Some(error) = &mut result.error {
            error.message = "it is down".to_owned();
            error.waits = 3;
        }
        result
    }

    fn of(results: impl IntoIterator<Item = TrialResult>) -> Question {
        let trials = results.into_iter().map(|result| Trial {
            number: result.trial,
            result: Some(Arc::new(result)),
            ..Trial::default()
        });
        Question {
            case: Arc::from("a"),
            trials: trials.collect(),
        }
    }

    fn question(results: &[(bool, Option<&str>)]) -> Question {
        let results = results.iter().zip(1..);
        of(results.map(|((passed, error), number)| result(number, *passed, *error)))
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
    fn a_question_that_was_never_sent_stands_apart_from_one_nobody_could_judge() {
        let (right, wrong) = (result(1, true, None), result(1, false, None));
        let down = result(1, false, Some("provider"));

        assert_eq!(of([not_sent(1), not_sent(2)]).stands(), Stands::Unsent);
        assert_eq!(of([down, not_sent(2)]).stands(), Stands::Untold);
        assert_eq!(of([right, not_sent(2)]).stands(), Stands::Untold);
        assert_eq!(of([wrong, not_sent(2)]).stands(), Stands::Failed);
    }

    #[test]
    fn what_answers_cost_says_how_many_have_no_known_cost() {
        let mut priced = result(1, true, None);
        priced.cost_microusd = Some(700);
        let free = result(2, true, None);

        let paid = paid([&priced, &free, &priced, &not_sent(3)]);

        assert_eq!((paid.microusd, paid.unknown), (1400, 1));

        // A request of it broke off, and the others are known.
        let mut partly = result(4, true, None);
        (partly.at_least_microusd, partly.unreported) = (Some(300), 1);
        let paid = super::paid([&priced, &partly]);
        assert_eq!((paid.microusd, paid.unknown), (1000, 1));
        assert_eq!(super::paid([]), Paid::default());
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
        let call = |name: &str, decision: &str, told: &str| {
            json!({
                "turn_id": "t", "round": 1, "id": "c", "name": name, "arguments": {},
                "arguments_run": null, "decision": decision, "decided_by": "callback",
                "started_at": "2026-12-28T10:00:00Z", "duration_ms": 1,
                "result": {"error": told},
            })
        };
        let (unasked, by_mode) = (refusal::not_approved, refusal::by_mode);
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
                call("bash", "refused", &unasked("bash")),
                call("bash", "refused", &unasked("bash")),
                call("read_file", "approved", "there is no such file"),
                call("write_file", "refused", &by_mode("write_file")),
                call("edit_file", "refused", &unasked("edit_file")),
            ],
        }))
        .expect("a record as the engine writes it");

        let names: Vec<_> = refused(&record).iter().map(ToString::to_string).collect();
        assert_eq!(names, ["bash", "edit_file"]);
    }

    #[test]
    fn why_answers_were_not_sent_is_said_once() {
        let mut other = not_sent(4);
        if let Some(error) = &mut other.error {
            error.message = "it is gone".to_owned();
            error.waits = 0;
        }
        let mut earlier = not_sent(2);
        if let Some(error) = &mut earlier.error {
            error.waits = 1;
        }
        let down = result(1, false, Some("provider"));
        assert_eq!(why_not_sent([&down]), Vec::new());
        let kept_back = |why, waits| KeptBack { why, waits };
        assert_eq!(
            why_not_sent([&down, &earlier, &not_sent(3), &other]),
            [kept_back("it is down", 3), kept_back("it is gone", 0)]
        );
    }
}
