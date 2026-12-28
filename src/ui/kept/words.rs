//! What the page with the kept questions says.

use std::path::Path;
use std::time::Duration;

use acton_ai::approval::make_safe;
use acton_ai::case::Case;
use acton_ai::eval::{
    Answers, Comparison, DatasetFile, EvalNotice, TrialFailure, TrialOutcome, TrialResult,
};
use acton_ai::types::TurnId;

use crate::checks::draft::{self, Kind, Line};
use crate::evals::came::{self, Paid, Question, Stands};
use crate::evals::shelf::Earlier;
use crate::evals::state::{Ending, EvalsView, Found, Over, Plan, Stage};
use crate::models::Place;
use crate::trust::shown::one_line;
use crate::ui::check::run_words::{LINE_MAX, begins, missed, money, sentence, times, whom};
use crate::ui::check::words::many;
use crate::ui::format;

/// The most of a check that stands in the list of questions.
const CHECK_MAX: usize = 60;

/// The page's name, at its top.
pub const NAME: &str = "Kept questions";

/// What asking the questions as a chat means.
pub const AS_CHAT: &str = "Each question goes to the model as this chat is set now, with its \
     prompt and its tools. The facts of the project memory and the date are not told.";

/// What there is to say where the project keeps no question.
pub const NONE: &str = "This project keeps no questions yet. Check an answer in a chat and keep \
     it there, or use /case in the acton-ai command. Its question can then be asked again here.";

/// `4 questions`.
fn questions(number: usize) -> String {
    many(number, "question", "questions")
}

/// `12 answers`.
fn answers(number: usize) -> String {
    many(number, "answer", "answers")
}

/// `83%`.
fn percent(part: f64) -> String {
    format!("{:.0}%", part * 100.0)
}

/// The name of the way to the page, where the project has something to ask.
pub fn way_in(view: &EvalsView) -> Option<String> {
    match (&view.stage, &view.found) {
        (Stage::Asking { plan, .. }, _) => Some(format!(
            "Kept questions: {} of {}",
            view.answered(),
            answers(plan.trials)
        )),
        (_, Found::There(_)) => Some(many(view.kept(), "kept question", "kept questions")),
        (_, Found::Unreadable(_)) => Some("Kept questions".to_owned()),
        (_, Found::NotYet | Found::Nothing) => None,
    }
}

/// Where the questions are, and how many.
pub fn kept_in(file: &DatasetFile, home: Option<&Path>) -> String {
    format!(
        "{} · {}",
        make_safe(&format::folder(Path::new(&file.info.path), home)),
        questions(file.dataset.cases.len())
    )
}

/// A name from a file, as shown.
pub fn named(name: &str) -> String {
    one_line(name, CHECK_MAX)
}

/// What a question is called, and what it asks where the name doesn't say
/// so. One that was kept from an answer has the name of its turn, which
/// tells a person nothing: there the question is the name.
pub fn titled(case: &Case) -> (String, Option<String>) {
    if TurnId::parse(&case.id).is_ok() {
        (asks(case), None)
    } else {
        (named(&case.id), Some(asks(case)))
    }
}

/// That something could not be read, and why.
pub fn unreadable(why: &str) -> String {
    sentence(&format!("It could not be read: {why}"))
}

/// What a case asks, on one line.
pub fn asks(case: &Case) -> String {
    let input = case.input.clone().unwrap_or_else(|| {
        let params = case.params.iter();
        let params: Vec<_> = params
            .map(|(name, value)| format!("{name}: {value}"))
            .collect();
        params.join(", ")
    });
    one_line(&input, LINE_MAX)
}

/// What a right answer must have, and what goes before the question.
pub fn holds(case: &Case) -> String {
    let before = (!case.history.is_empty()).then(|| {
        let messages = many(case.history.len(), "message", "messages");
        format!("goes on from {messages}")
    });
    let checks = draft::lines(&case.expect);
    let checks = checks.iter().map(check);
    before
        .into_iter()
        .chain(checks)
        .collect::<Vec<_>>()
        .join(" · ")
}

fn check(line: &Line) -> String {
    let text = one_line(&line.text, CHECK_MAX);
    match line.kind {
        Kind::Contains => format!("contains \"{text}\""),
        Kind::Lacks => format!("does not contain \"{text}\""),
        Kind::Is => format!("is exactly \"{text}\""),
        Kind::Matches => format!("matches {text}"),
        Kind::Json => format!("is JSON with {text}"),
        Kind::Called => format!("calls {text}"),
        Kind::NotCalled => format!("does not call {text}"),
    }
}

/// What a job is, beside its name on a button.
pub fn job(name: &str) -> String {
    format!(
        "{} is a job in your setup. Its own prompt, model and tools are used.",
        make_safe(name)
    )
}

/// `once each`, `3 times each`.
pub fn how_often(number: usize) -> String {
    format!("{} each", times(number))
}

/// Whom it asks, and how many at once.
pub fn who(plan: &Plan) -> String {
    let model = plan.model.as_deref();
    let whom = whom(
        model.unwrap_or("a model your setup does not name"),
        &plan.provider,
        &plan.location,
    );
    let at_once = match plan.at_once.min(plan.trials) {
        _ if plan.trials == 1 => String::new(),
        0 | 1 => ", one after the other".to_owned(),
        more => format!(", {more} at once"),
    };
    format!("{} of {whom}{at_once}.", answers(plan.trials))
}

/// What it costs, as far as anything says.
pub fn cost(plan: &Plan, now: u64) -> String {
    let here = Place::of(&plan.location).is_here();
    if !plan.priced {
        return if here {
            "The model has no price in your setup. It answers on this machine.".to_owned()
        } else {
            "What they cost can't be said: the model has no price in your setup.".to_owned()
        };
    }
    // Only what the same model cost says anything about it.
    let last = plan.last.as_ref();
    let last = last.filter(|last| last.model() == plan.model.as_deref());
    last.and_then(|last| {
        let cost = dollars(came::paid(last.answers()))?;
        Some(format!(
            "The last {}, {}, cost {cost}.",
            answers(last.answers().count()),
            when(last, now),
        ))
    })
    .unwrap_or_else(|| {
        "What they cost can't be said yet: the model is paid for by use, and there is no earlier \
         time to go by."
            .to_owned()
    })
}

/// `$0.0310`, or `at least $0.0310` where some of it is not known. `None`
/// where nothing is.
fn dollars(paid: Paid) -> Option<String> {
    let least = if paid.unknown > 0 { "at least " } else { "" };
    (paid.microusd > 0).then(|| format!("{least}{}", format::dollars(paid.microusd)))
}

/// When an earlier asking was.
fn when(earlier: &Earlier, now: u64) -> String {
    match format::ago(&earlier.results.started_at, now) {
        unknown if unknown.is_empty() => "the last time".to_owned(),
        ago => ago,
    }
}

/// What is left to spend.
pub fn left(plan: &Plan) -> Option<String> {
    let left = format::dollars(plan.left?);
    Some(format!(
        "{left} is left of your spend cap, and the answers count toward it."
    ))
}

/// Where the tools work and what they may do there.
pub fn tools(plan: &Plan, home: Option<&Path>) -> String {
    plan.works_in.as_ref().map_or_else(
        || "The model has no tools for this.".to_owned(),
        |folder| {
            format!(
                "Tools work in {} itself, not in a copy. What would need your yes is refused, \
                 because nobody is asked.",
                make_safe(&format::folder(folder, home))
            )
        },
    )
}

/// What else the person ought to know first.
pub fn notes(plan: &Plan) -> Vec<String> {
    let left_out = plan.leaves_out_instructions.then(|| {
        "An AGENTS.md is left out, because you have not said yes to it as it is now.".to_owned()
    });
    let not_kept = (!plan.keeps_results).then(|| {
        "The results are not kept on this machine, so the next time has nothing to compare with."
            .to_owned()
    });
    let notices = plan.notices.iter().filter_map(notice);
    notices.chain(left_out).chain(not_kept).collect()
}

fn notice(notice: &EvalNotice) -> Option<String> {
    let names = |tools: &[String]| {
        let names: Vec<_> = tools.iter().map(|name| make_safe(name)).collect();
        names.join(", ")
    };
    match notice {
        EvalNotice::LiveToolsMissing { cases, tools } => Some(format!(
            "{} from a turn that called tools whose answers change from day to day, and {} asked \
             without them: {}.",
            many(*cases, "question comes", "questions come"),
            if *cases == 1 { "is" } else { "are" },
            names(tools)
        )),
        EvalNotice::EarlierToolsMissing { cases, tools } => Some(format!(
            "{} on from earlier calls of tools that are not there now: {}. The model reads what \
             they returned and can't call them again.",
            many(*cases, "question goes", "questions go"),
            names(tools)
        )),
        _ => None,
    }
}

/// An earlier asking to compare with.
pub fn earlier(earlier: &Earlier, now: u64) -> String {
    let share = match earlier.results.answers() {
        Answers { judged: 0, .. } => "none could be judged".to_owned(),
        Answers { right, judged, .. } => format!("{right} of {judged} passed"),
    };
    format!("{} · {share}", when(earlier, now))
}

/// The button that has them asked. It says where that can cost money.
pub fn yes(plan: &Plan) -> String {
    let which = match plan.questions.dataset.cases.len() {
        1 => "the question".to_owned(),
        more => format!("all {more} questions"),
    };
    let here = Place::of(&plan.location).is_here();
    let money = money(plan.priced, here);
    format!("Yes, ask {which} {}{money}", times(plan.times))
}

/// That there is no plan, and why.
pub fn not_planned(why: &str) -> String {
    sentence(&format!("They can't be asked now: {why}"))
}

/// How far it is. The flag says that an answer was wrong.
pub fn progress(view: &EvalsView, plan: &Plan, stopping: bool) -> (String, bool) {
    let answers_in = together(&view.questions);
    let wrong = answers_in.judged - answers_in.right;
    let so_far = match wrong {
        0 => String::new(),
        wrong => format!(" {wrong} failed."),
    };
    let stops = if stopping {
        " The rest are being stopped."
    } else {
        ""
    };
    let said = format!(
        "{} of {} are in.{so_far}{stops}",
        view.answered(),
        answers(plan.trials)
    );
    (said, wrong > 0)
}

/// What the answers to all of these questions come to.
fn together(questions: &[Question]) -> Answers {
    Answers::of(questions.iter().flat_map(Question::results))
}

/// What came of it. The flag says that something is not as it should be.
pub fn headline(view: &EvalsView, plan: &Plan, over: &Over) -> (String, bool) {
    let ended = |by: &str| {
        format!(
            "{by} after {} of {}.",
            view.answered(),
            answers(plan.trials)
        )
    };
    match &over.ending {
        Ending::Stopped => return (ended("This was stopped"), false),
        Ending::Capped(_) => return (ended("Your cap ended this"), true),
        Ending::BrokeOff => return (ended("This broke off"), true),
        Ending::Finished => {}
    }
    let all = view.questions.len();
    let failed = came::standing(&view.questions, Stands::Failed);
    let untold = came::standing(&view.questions, Stands::Untold);
    let not_judged = format!("{untold} could not be judged.");
    match (failed, untold) {
        (0, 0) if all == 1 => ("The question passed.".to_owned(), false),
        (0, 0) => (format!("All {all} questions passed."), false),
        (0, untold) if untold == all => ("No question could be judged.".to_owned(), true),
        (0, _) => (format!("No question failed. {not_judged}"), true),
        (failed, 0) => (format!("{failed} of {} failed.", questions(all)), true),
        (failed, _) => (
            format!("{failed} of {} failed. {not_judged}", questions(all)),
            true,
        ),
    }
}

/// What the answers come to together.
pub fn sums(view: &EvalsView, plan: &Plan, over: &Over, now: u64) -> Vec<String> {
    let Answers {
        right,
        judged,
        not_judged: untold,
        ..
    } = together(&view.questions);
    let passed = match (judged, untold) {
        (0, _) => None,
        (_, 0) => Some(match &over.results {
            Some(results) if over.ending == Ending::Finished => format!(
                "{right} of {} passed: {}.",
                answers(judged),
                percent(results.summary.pass_rate)
            ),
            _ if judged == 1 => {
                let what = if right == 1 { "passed" } else { "failed" };
                format!("The one that came {what}.")
            }
            _ => format!("{right} of the {} passed.", answers(judged)),
        }),
        _ => Some(format!(
            "{right} of the {} that could be judged passed.",
            answers(judged)
        )),
    };
    let paid = came::paid(view.questions.iter().flat_map(Question::results));
    let cost = match dollars(paid) {
        Some(cost) => Some(format!("That cost {cost}.")),
        None if plan.priced && paid.unknown > 0 => Some("What that cost is not known.".to_owned()),
        None => None,
    };
    let kept = over
        .not_written
        .as_ref()
        .map(|why| not_written(why, over.file.is_some()));
    [
        passed,
        rest(view, plan, over),
        compared(plan, over, untold, now),
        cost,
        kept,
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// That the results are not where they should be. `kept` says that they are
/// in another place, beside those of an earlier time.
fn not_written(why: &str, kept: bool) -> String {
    let what = if kept {
        "The results could not take the place of the earlier ones. Both are kept"
    } else {
        "The results were not kept"
    };
    sentence(&format!("{what}: {why}"))
}

/// What became of the answers that never came, where it ended early.
fn rest(view: &EvalsView, plan: &Plan, over: &Over) -> Option<String> {
    let theirs = match plan.trials.saturating_sub(view.answered()) {
        0 => None,
        1 => Some("The other one never came, so it is not counted as failed.".to_owned()),
        more => Some(format!(
            "The other {more} never came, so they are not counted as failed."
        )),
    };
    let not_kept = Some("This is not kept to compare with.".to_owned());
    let (before, after) = match &over.ending {
        Ending::Finished => return None,
        Ending::Stopped => (None, None),
        Ending::BrokeOff => (
            Some("What asked the questions stopped without being told to.".to_owned()),
            None,
        ),
        Ending::Capped(cap) => (
            Some(sentence(cap)),
            Some("The settings page can raise the cap too.".to_owned()),
        ),
    };
    let said: Vec<String> = [before, theirs, not_kept, after]
        .into_iter()
        .flatten()
        .collect();
    Some(said.join(" "))
}

/// How it stands to the time before.
fn compared(plan: &Plan, over: &Over, untold: usize, now: u64) -> Option<String> {
    let last = plan.last.as_ref().filter(|_| plan.compares)?;
    if over.ending != Ending::Finished {
        return None;
    }
    let results = over.results.as_ref()?;
    let comparison = results.comparison.as_ref()?;
    let untold_then = last.results.answers().not_judged > 0;
    let when = when(last, now);
    let shares = if untold > 0 || untold_then {
        format!(
            "Its share is not set beside that of {when}, because some answers could not be judged."
        )
    } else {
        shares(comparison, &when, results.cases.len())
    };
    let model = last
        .model()
        .filter(|then| Some(*then) != plan.model.as_deref())
        .map(|then| format!("{} answered then.", one_line(then, CHECK_MAX)));
    let changed = comparison
        .dataset_changed
        .then(|| "The file changed since, so a question may ask something else now.".to_owned());
    let said: Vec<_> = [Some(shares), Some(shown(comparison)), model, changed]
        .into_iter()
        .flatten()
        .collect();
    Some(said.join(" "))
}

/// Both shares, over the questions that both times have.
fn shares(comparison: &Comparison, when: &str, all: usize) -> String {
    let then = percent(comparison.baseline_pass_rate);
    match comparison.shared_cases {
        1 if all == 1 => format!("It was {then} {when}, for the same question."),
        shared if shared == all => format!("It was {then} {when}, over the same {all} questions."),
        shared => format!(
            "Over the {} that both times have, it was {then} {when} and is {} now.",
            questions(shared),
            percent(comparison.pass_rate)
        ),
    }
}

/// Whether the change is more than chance, as the engine works it out.
fn shown(comparison: &Comparison) -> String {
    let verdict = match (comparison.is_shown(), comparison.change < 0.0) {
        (true, true) => "That is worse, by more than chance explains.",
        (true, false) => "That is better, by more than chance explains.",
        (false, _) => "That does not show whether anything really changed.",
    };
    comparison.trials_compared.map_or_else(
        || verdict.to_owned(),
        |first| {
            let first = if first == 1 {
                "the first answer".to_owned()
            } else {
                format!("the first {first} answers")
            };
            format!("{verdict} That goes by {first} to each question, as one time had more.")
        },
    )
}

/// How a question stands, in a few words. `asks` says that answers are
/// still to come.
pub fn stands(question: &Question, times: usize, asks: bool) -> String {
    let Answers {
        right,
        judged,
        not_judged: untold,
        ..
    } = question.answers();
    let missing = times.saturating_sub(judged + untold);
    if judged + untold == 0 {
        return match (asks, question.trials.is_empty()) {
            (true, true) => "waits",
            (true, false) => "answering",
            (false, _) => "no answer",
        }
        .to_owned();
    }
    let passed = (judged > 0).then(|| format!("{right} of {judged} passed"));
    let untold = (untold > 0).then(|| format!("{untold} not judged"));
    let missing = (missing > 0 && !asks).then(|| format!("{missing} never came"));
    let said: Vec<_> = [passed, untold, missing].into_iter().flatten().collect();
    said.join(" · ")
}

/// How the question stood the time before.
pub fn stood(plan: &Plan, case: &str) -> Option<String> {
    let last = plan.last.as_ref().filter(|_| plan.compares)?;
    let then = last.of_case(case)?;
    Some(format!("was {} of {}", then.right, then.judged))
}

/// What came of a trial, in a word.
pub const fn ended(outcome: Option<TrialOutcome>, asks: bool) -> &'static str {
    match (outcome, asks) {
        (Some(TrialOutcome::Right), _) => "Passed",
        (Some(TrialOutcome::Wrong), _) => "Failed",
        (Some(_), _) => "Not judged",
        (None, true) => "Answering",
        (None, false) => "Never came",
    }
}

/// How long a trial took and what it cost.
pub fn figures(result: &TrialResult) -> String {
    let took = format::took(Duration::from_millis(result.duration_ms));
    let cost = result.cost_microusd.map(format::dollars);
    let cut_off = result
        .cut_off
        .then(|| "cut off at the token limit".to_owned());
    let said: Vec<_> = [Some(took), cost, cut_off].into_iter().flatten().collect();
    said.join(" · ")
}

/// What was wrong with an answer, a line for each.
pub fn misses(result: &TrialResult) -> Vec<String> {
    let error = result.error.as_ref().map(|error| {
        let why = sentence(&one_line(&error.message, LINE_MAX));
        match result.outcome() {
            TrialOutcome::Right | TrialOutcome::Wrong => why,
            _ => format!("{why} This says nothing about the answer."),
        }
    });
    let failures = result.failures.iter().filter_map(|failure| match failure {
        TrialFailure::Check(failure) => missed(std::slice::from_ref(failure)),
        other => Some(sentence(&one_line(&other.to_string(), LINE_MAX))),
    });
    error.into_iter().chain(failures).collect()
}

/// The line under a trial: what was wrong, or how its answer begins.
pub fn beneath(result: &TrialResult) -> Option<String> {
    let first = misses(result).into_iter().next();
    first.or_else(|| result.answer.as_deref().and_then(begins))
}

/// That tools were refused, so that nobody looks for the fault in the model.
pub fn refused(tools: &[impl AsRef<str>]) -> Option<String> {
    let names: Vec<_> = tools.iter().map(|name| make_safe(name.as_ref())).collect();
    (!names.is_empty()).then(|| {
        format!(
            "It asked to use {}, which needs your yes. Nobody is asked here, so that was refused.",
            names.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use acton_ai::eval::EvalResults;
    use serde_json::{Value, json};

    use super::*;
    use crate::evals::came::Trial;
    use crate::evals::came::tests::result;
    use crate::evals::shelf::tests::results;
    use crate::evals::state;

    const NOW: u64 = 1_798_466_400;

    fn read(results: Value) -> EvalResults {
        serde_json::from_value(results).expect("results as the engine writes them")
    }

    fn plan(cases: &[&str], change: impl FnOnce(&mut Plan)) -> Plan {
        let mut plan = Arc::into_inner(state::tests::plan(cases)).expect("the only one");
        change(&mut plan);
        plan
    }

    /// The last time the questions `a` and `b` were asked, once each.
    fn last() -> Arc<Earlier> {
        Arc::new(Earlier {
            results: read(results("chat", &["a", "b"])),
            file: PathBuf::from("results.json"),
        })
    }

    fn over(ending: Ending) -> Over {
        Over {
            ending,
            results: Some(read(results("chat", &["a", "b"]))),
            file: None,
            not_written: None,
        }
    }

    /// The questions with what came of each of their trials.
    fn view(questions: &[(&str, &[TrialResult])]) -> EvalsView {
        let questions = questions.iter().map(|(case, results)| Question {
            case: Arc::from(*case),
            trials: results
                .iter()
                .map(|result| Trial {
                    number: result.trial,
                    result: Some(Arc::new(result.clone())),
                    ..Trial::default()
                })
                .collect(),
        });
        EvalsView {
            questions: questions.collect(),
            ..EvalsView::default()
        }
    }

    fn case(line: &Value) -> Case {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("cases.jsonl");
        std::fs::write(&path, line.to_string()).expect("the file");
        let file = DatasetFile::read(&path).expect("a kept question");
        file.dataset.cases.into_iter().next().expect("a case")
    }

    #[test]
    fn a_question_kept_from_an_answer_is_called_by_what_it_asks() {
        let id = TurnId::new().to_string();
        let expect = json!({"contains": "three"});
        let kept = case(&json!({"id": id, "input": "How many?", "expect": expect}));
        let own = case(&json!({"id": "birds", "input": "How many?", "expect": expect}));

        assert_eq!(titled(&kept), ("How many?".to_owned(), None));
        assert_eq!(
            titled(&own),
            ("birds".to_owned(), Some("How many?".to_owned()))
        );
    }

    #[test]
    fn the_way_in_is_there_when_there_is_something_to_ask() {
        let plan = Arc::new(plan(&["a", "b"], |_| {}));
        let mut view = view(&[("a", &[result(1, true, None)])]);
        assert_eq!(way_in(&view), None);

        view.found = Found::There(Arc::clone(&plan.questions));
        assert_eq!(way_in(&view).as_deref(), Some("2 kept questions"));

        view.stage = Stage::Asking {
            plan,
            stopping: false,
        };
        assert_eq!(
            way_in(&view).as_deref(),
            Some("Kept questions: 1 of 6 answers")
        );
    }

    #[test]
    fn a_question_is_shown_with_what_a_right_answer_must_have() {
        let case = case(&json!({
            "id": "a",
            "input": "Which one\nis it?",
            "history": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": "hello"},
            ],
            "expect": {"contains": ["cancelled"], "tools_called": ["read_file"]},
        }));

        assert_eq!(asks(&case), "Which one is it?");
        assert_eq!(
            holds(&case),
            "goes on from 2 messages · contains \"cancelled\" · calls read_file"
        );
    }

    #[test]
    fn a_free_model_on_this_machine_does_not_speak_of_money() {
        let plan = plan(&["a", "b"], |_| {});

        assert_eq!(
            who(&plan),
            "6 answers of model-a through local, on this machine, one after the other."
        );
        assert_eq!(yes(&plan), "Yes, ask all 2 questions 3 times");
        assert_eq!(
            cost(&plan, NOW),
            "The model has no price in your setup. It answers on this machine."
        );
        assert_eq!(left(&plan), None);
    }

    #[test]
    fn a_priced_model_says_what_the_last_time_cost_and_what_is_left() {
        let priced = plan(&["a", "b"], |plan| {
            plan.priced = true;
            plan.left = Some(4_120_000);
            plan.last = Some(last());
        });

        assert!(yes(&priced).ends_with("(this spends money)"));
        assert!(cost(&priced, NOW).starts_with("The last 2 answers, "));
        assert!(cost(&priced, NOW).ends_with(&format!("cost {}.", format::dollars(2_000))));
        assert_eq!(
            left(&priced).as_deref(),
            Some("$4.12 is left of your spend cap, and the answers count toward it.")
        );

        let another = plan(&["a", "b"], |plan| {
            plan.priced = true;
            plan.model = Some(Arc::from("model-b"));
            plan.last = Some(last());
        });
        assert!(cost(&another, NOW).starts_with("What they cost can't be said yet"));
    }

    #[test]
    fn questions_nobody_could_judge_are_no_failed_ones() {
        let plan = plan(&["a", "b"], |_| {});
        let over = over(Ending::Finished);
        let right = || result(1, true, None);
        let wrong = || result(1, false, None);
        let down = || result(1, false, Some("provider"));
        let says = |first: TrialResult, second: TrialResult| {
            let view = view(&[("a", &[first]), ("b", &[second])]);
            headline(&view, &plan, &over)
        };

        let said = |text: &str, warns| (text.to_owned(), warns);
        assert_eq!(
            says(right(), right()),
            said("All 2 questions passed.", false)
        );
        assert_eq!(
            says(right(), wrong()),
            said("1 of 2 questions failed.", true)
        );
        assert_eq!(
            says(right(), down()),
            said("No question failed. 1 could not be judged.", true)
        );
        assert_eq!(
            says(wrong(), down()),
            said("1 of 2 questions failed. 1 could not be judged.", true)
        );
        assert_eq!(
            says(down(), down()),
            said("No question could be judged.", true)
        );
    }

    #[test]
    fn a_cap_says_that_the_rest_never_came() {
        let plan = plan(&["a", "b"], |_| {});
        let over = over(Ending::Capped(Arc::from(
            "the total cap of $1.00 is reached",
        )));
        let view = view(&[("a", &[result(1, true, None), result(2, false, None)])]);

        assert_eq!(
            headline(&view, &plan, &over).0,
            "Your cap ended this after 2 of 6 answers."
        );
        let sums = sums(&view, &plan, &over, NOW);
        assert_eq!(sums[0], "1 of the 2 answers passed.");
        assert_eq!(
            sums[1],
            "The total cap of $1.00 is reached. The other 4 never came, so they are not counted \
             as failed. This is not kept to compare with. The settings page can raise the \
             cap too."
        );
    }

    #[test]
    fn an_asking_that_broke_off_says_so_and_counts_what_came() {
        let plan = plan(&["a", "b"], |_| {});
        let view = view(&[("a", &[result(1, true, None)])]);
        let over = Over {
            results: None,
            ..over(Ending::BrokeOff)
        };

        assert_eq!(
            headline(&view, &plan, &over),
            ("This broke off after 1 of 6 answers.".to_owned(), true)
        );
        let sums = sums(&view, &plan, &over, NOW);
        assert_eq!(sums[0], "The one that came passed.");
        assert_eq!(
            sums[1],
            "What asked the questions stopped without being told to. The other 5 never came, so \
             they are not counted as failed. This is not kept to compare with."
        );
    }

    #[test]
    fn nothing_is_said_of_a_rest_when_every_answer_came() {
        let plan = plan(&["a"], |_| {});
        let answers: Vec<_> = (1..=3).map(|n| result(n, true, None)).collect();
        let view = view(&[("a", &answers)]);
        let said = |ending| rest(&view, &plan, &over(ending));

        assert_eq!(
            said(Ending::BrokeOff).as_deref(),
            Some(
                "What asked the questions stopped without being told to. \
                 This is not kept to compare with."
            )
        );
        assert_eq!(
            said(Ending::Stopped).as_deref(),
            Some("This is not kept to compare with.")
        );
    }

    #[test]
    fn results_in_another_place_are_not_said_to_be_lost() {
        assert_eq!(
            not_written("the disk is full", false),
            "The results were not kept: the disk is full."
        );
        assert_eq!(
            not_written("access was denied", true),
            "The results could not take the place of the earlier ones. Both are kept: access was \
             denied."
        );
    }

    /// What is said of a comparison with this in it.
    fn against(change: impl FnOnce(&mut Value), judged: bool) -> String {
        let plan = plan(&["a", "b"], |plan| plan.last = Some(last()));
        let mut now = results("chat", &["a", "b"]);
        now["comparison"] = json!({
            "baseline": "results.json", "shared_cases": 2, "baseline_pass_rate": 1.0,
            "pass_rate": 0.5, "change": -0.5, "change_stderr": null,
            "change_interval_95": null, "regressed": [], "improved": [],
            "only_in_baseline": [], "only_in_this_run": [], "dataset_changed": false,
        });
        change(&mut now["comparison"]);
        let over = Over {
            results: Some(read(now)),
            ..over(Ending::Finished)
        };
        compared(&plan, &over, usize::from(!judged), NOW).expect("a comparison")
    }

    #[test]
    fn a_change_is_only_called_one_when_the_engine_shows_it() {
        let unshown = against(|_| {}, true);
        assert!(unshown.starts_with("It was 100% "), "{unshown}");
        assert!(unshown.ends_with(
            "over the same 2 questions. That does not show whether anything really changed."
        ));

        let shown = against(
            |comparison| comparison["change_by_chance"] = json!(0.01),
            true,
        );
        assert!(shown.ends_with("That is worse, by more than chance explains."));

        let first = against(|comparison| comparison["trials_compared"] = json!(1), true);
        assert!(
            first
                .ends_with("That goes by the first answer to each question, as one time had more.")
        );

        let outage = against(|_| {}, false);
        assert!(
            outage.starts_with("Its share is not set beside that of "),
            "{outage}"
        );
    }

    #[test]
    fn a_question_says_how_its_answers_stand() {
        let of = |results: &[TrialResult]| {
            let view = view(&[("a", results)]);
            view.questions[0].clone()
        };
        let mixed = of(&[result(1, true, None), result(2, false, Some("provider"))]);

        assert_eq!(stands(&of(&[]), 3, true), "waits");
        assert_eq!(stands(&of(&[]), 3, false), "no answer");
        assert_eq!(stands(&mixed, 3, true), "1 of 1 passed · 1 not judged");
        assert_eq!(
            stands(&mixed, 3, false),
            "1 of 1 passed · 1 not judged · 1 never came"
        );
    }

    #[test]
    fn a_provider_that_failed_says_nothing_about_the_answer() {
        assert_eq!(
            misses(&result(1, false, Some("provider"))),
            ["It says why. This says nothing about the answer."]
        );
        assert_eq!(
            misses(&result(1, false, Some("no_answer"))),
            ["It says why."]
        );
        assert_eq!(beneath(&result(1, true, None)), None);
    }

    #[test]
    fn a_refused_tool_is_told() {
        assert_eq!(refused(&[] as &[&str]), None);
        assert_eq!(
            refused(&["bash", "write_file"]).as_deref(),
            Some(
                "It asked to use bash, write_file, which needs your yes. Nobody is asked here, so that \
                 was refused."
            )
        );
    }

    #[test]
    fn notes_say_what_is_left_out() {
        let plan = plan(&["a"], |plan| {
            plan.leaves_out_instructions = true;
            plan.keeps_results = false;
        });

        let notes = notes(&plan);

        assert_eq!(notes.len(), 2);
        assert!(notes[0].starts_with("An AGENTS.md is left out"));
        assert!(tools(&plan, None).starts_with("The model has no tools"));
    }
}
