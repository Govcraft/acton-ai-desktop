//! What the page with the kept questions says.

use std::path::{Path, PathBuf};
use std::time::Duration;

use acton_ai::approval::make_safe;
use acton_ai::case::Case;
use acton_ai::eval::{
    AnsweredTrials, Answers, Comparison, DatasetFile, EvalNotice, EvalResults, Summary,
    TrialFailure, TrialOutcome, TrialResult,
};
use acton_ai::types::TurnId;
use gpui_kit::SharedString;

use crate::checks::draft::{self, Kind, Line};
use crate::engines::Questions;
use crate::evals::came::{self, KeptBack, Paid, Question, Slow, Stands, Trial};
use crate::evals::plan::{Asks, Plan, Whom};
use crate::evals::shelf::Earlier;
use crate::evals::state::{Asked, Ending, EvalsView, Found, Over, Stage, Wait};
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

/// What the way to the page says when the pointer rests on it.
pub const WAY_IN_TIP: &str = "Ask the questions you kept again, or compare models on them";

/// The same of the way to the page of another folder.
const WAY_THERE_TIP: &str = "Opens them. What runs here goes on.";

/// What the page is for, where the project keeps no question.
pub const NONE: &str = "This project keeps no questions yet. A question you keep can be asked again \
     here after a change to a prompt or a model, to see whether the answer is still right. Several \
     models can answer the same questions, so you can compare them.";

/// How the first question gets here.
pub const FIRST_ONE: &str = "To keep one, check an answer in this chat: say what a right one must \
     have, then press Keep. /case in the acton-ai command does the same.";

/// The same in a chat that has no answer to check.
pub const NONE_TO_CHECK: &str = "To keep one, ask something in the chat. When the answer is there, \
     press Check this answer under it and say what a right one must have.";

/// What seeing what it would do does not do.
pub const STARTS_NOTHING: &str = "This starts nothing yet.";

/// What goes on while one model answers.
pub const RUNNING: &str = "You can go on with this chat or another one. Closing the app stops \
     the rest.";

/// `4 questions`.
pub(super) fn questions(number: usize) -> String {
    many(number, "question", "questions")
}

/// `12 answers`.
pub(super) fn answers(number: usize) -> String {
    many(number, "answer", "answers")
}

/// `83%`.
fn percent(part: f64) -> String {
    format!("{:.0}%", part * 100.0)
}

/// Where the share that passed most likely is, as the engine works it out:
/// the least and the most.
pub(super) fn likely(summary: &Summary) -> Option<(String, String)> {
    let interval = summary.interval()?;
    Some((percent(interval.low), percent(interval.high)))
}

/// The share that passed of what could be judged, and how far to trust it.
fn share(summary: &Summary) -> Option<String> {
    let share = percent(summary.rate_of_judged()?);
    let Some((low, high)) = likely(summary) else {
        return Some(share);
    };
    let more = if summary.cases == 1 {
        "Asked many more times,"
    } else {
        "With many more questions of the same kind,"
    };
    Some(format!(
        "{share}. {more} it would most likely be between {low} and {high}"
    ))
}

/// The name of the way to the page: the page's own, with how many questions
/// there are, or how far they are while they are asked. It is there before
/// the first question is kept, because the page says how to keep one.
pub fn way_in(view: &EvalsView) -> String {
    match (&view.stage, &view.found) {
        // There is not much room, so a wait takes the place of a word.
        (Stage::Asking { plan, .. }, _) if view.waits() => {
            format!("{NAME}: waiting, {} of {}", view.answered(), plan.trials)
        }
        (Stage::Asking { plan, .. }, _) => {
            format!("{NAME}: {} of {}", view.answered(), answers(plan.trials))
        }
        (_, Found::There(_)) => format!("{NAME}: {}", view.kept()),
        (_, Found::Unreadable(_) | Found::NotYet | Found::Nothing) => NAME.to_owned(),
    }
}

/// The way to the kept questions of another `folder`, which are being asked
/// or have been: its name, which stands under the way to those of this
/// folder and has little room, and all of it.
pub fn way_there(folder: &str, stand: Questions) -> (SharedString, SharedString) {
    let (name, stands) = match stand {
        Questions::Asked => ("Asking", "being asked"),
        Questions::Answered => ("Result", "a result waits"),
    };
    let all = format!("{NAME} in {folder}: {stands}. {WAY_THERE_TIP}");
    (format!("{name} in {folder}").into(), all.into())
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
pub fn who(asked: &Asks) -> String {
    let model = asked.model.as_deref();
    let whom = whom(
        model.unwrap_or("a model your setup does not name"),
        &asked.provider,
        &asked.location,
    );
    let at_once = match asked.at_once.min(asked.trials) {
        _ if asked.trials == 1 => String::new(),
        0 | 1 => ", one after the other".to_owned(),
        more => format!(", {more} at once"),
    };
    format!("{} of {whom}{at_once}.", answers(asked.trials))
}

/// What it costs, as far as anything says.
pub fn cost(asked: &Asks, now: u64) -> String {
    let here = Place::of(&asked.location).is_here();
    if !asked.priced {
        return if here {
            "The model has no price in your setup. It answers on this machine.".to_owned()
        } else {
            "What they cost can't be said: the model has no price in your setup.".to_owned()
        };
    }
    // Only what the same model cost says anything about it.
    let last = asked.last.as_ref();
    let last = last.filter(|last| last.model() == asked.model.as_deref());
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
pub(super) fn dollars(paid: Paid) -> Option<String> {
    dollars_to(paid, format::decimals(paid.microusd))
}

/// The same with that many decimals, for costs that stand under each other.
pub(super) fn dollars_to(paid: Paid, decimals: usize) -> Option<String> {
    let least = if paid.unknown > 0 { "at least " } else { "" };
    let cost = format::dollars_to(paid.microusd, decimals);
    (paid.microusd > 0).then(|| format!("{least}{cost}"))
}

/// When an earlier asking was.
pub(super) fn when(earlier: &Earlier, now: u64) -> String {
    match format::ago(&earlier.results().started_at, now) {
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

/// Where the tools of one model work and what they may do there.
pub fn tools(plan: &Plan, home: Option<&Path>) -> String {
    let notices = match &plan.whom {
        Whom::One { notices, .. } => notices.as_slice(),
        Whom::Several { .. } => &[],
    };
    let copies = notices.iter().find_map(|notice| match notice {
        EvalNotice::WorksInCopies { each, shared } => Some((*each, *shared)),
        _ => None,
    });
    match (&plan.works_in, copies) {
        (None, _) => "The model has no tools for this.".to_owned(),
        (Some(folder), Some((each, shared))) => in_copies(folder, each, shared, home),
        (Some(folder), None) => format!(
            "Tools work in {} itself, not in a copy. What would need your yes is refused, \
             because nobody is asked.",
            make_safe(&format::folder(folder, home))
        ),
    }
}

/// That every answer gets a copy of `folder`, which takes `each` bytes, and
/// all of them together `shared` bytes for git's history.
pub(super) fn in_copies(folder: &Path, each: u64, shared: u64, home: Option<&Path>) -> String {
    format!(
        "The tools can change files, so every answer gets a fresh copy of {}, which is removed \
         after it. Files that git ignores are not in it. A copy takes {}, and git's history {} \
         once for all of them. What would need your yes is refused, because nobody is asked.",
        make_safe(&format::folder(folder, home)),
        format::megabytes(each),
        format::megabytes(shared),
    )
}

/// What the tools reach that is not in the copies.
pub(super) fn not_copied(servers: &[String], folders: &[PathBuf]) -> Option<String> {
    let servers = servers.iter().map(|name| make_safe(name));
    let folders = folders
        .iter()
        .map(|path| make_safe(&format::as_written(path).to_string_lossy()));
    let all: Vec<String> = servers.chain(folders).collect();
    (!all.is_empty()).then(|| {
        format!(
            "What the tools reach through {} is not copied, so there a model can find what was \
             done for an earlier answer.",
            listed(&all)
        )
    })
}

/// `a`, `a and b`, `a, b and c`.
pub(super) fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => {
            // A name with a comma in it would run into the next one.
            let is_plain = first.iter().all(|name| !name.contains(','));
            let and = match first {
                _ if is_plain => " and ",
                [_] => ", and ",
                _ => "; and ",
            };
            let first = first.join(if is_plain { ", " } else { "; " });
            format!("{first}{and}{last}")
        }
    }
}

/// What else the person ought to know before one model is asked.
pub fn notes(plan: &Plan) -> Vec<String> {
    let notices = match &plan.whom {
        Whom::One { notices, .. } => notices.as_slice(),
        Whom::Several { .. } => &[],
    };
    let notices = notices.iter().filter_map(notice);
    notices.chain(left_out(plan)).collect()
}

/// What is left out, whoever answers.
pub(super) fn left_out(plan: &Plan) -> Vec<String> {
    let left_out = plan.leaves_out_instructions.then(|| {
        "An AGENTS.md is left out, because you have not said yes to it as it is now.".to_owned()
    });
    let not_kept = (!plan.keeps_results).then(|| {
        "The results are not kept on this machine, so the next time has nothing to compare with."
            .to_owned()
    });
    left_out.into_iter().chain(not_kept).collect()
}

pub(super) fn notice(notice: &EvalNotice) -> Option<String> {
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
        EvalNotice::WorksInPlace => Some(
            "The tools can change files, and an answer can find what was done for an earlier one."
                .to_owned(),
        ),
        EvalNotice::NotCopied { servers, folders } => not_copied(servers, folders),
        _ => None,
    }
}

/// An earlier asking to compare with.
pub fn earlier(earlier: &Earlier, now: u64) -> String {
    let share = match earlier.results().answers() {
        Answers { judged: 0, .. } => "none could be judged".to_owned(),
        Answers { right, judged, .. } => format!("{right} of {judged} passed"),
    };
    format!("{} · {share}", when(earlier, now))
}

/// The button that has them asked. It says where that can cost money.
pub fn yes(plan: &Plan) -> String {
    let models = plan.models();
    let here = |asked: &Asks| Place::of(&asked.location).is_here();
    let money = money(
        models.iter().any(|asked| asked.priced),
        models.iter().all(here),
    );
    let whom = match plan.whom {
        Whom::One { .. } => String::new(),
        Whom::Several { .. } => format!("{} models ", models.len()),
    };
    let which = match plan.questions.dataset.cases.len() {
        1 => "the question".to_owned(),
        more => format!("all {more} questions"),
    };
    format!("Yes, ask {whom}{which} {}{money}", times(plan.times))
}

/// That there is no plan, and why.
pub fn not_planned(why: &str) -> String {
    sentence(&format!("They can't be asked now: {why}"))
}

/// How far it is. The flag says that an answer was wrong.
pub fn progress(view: &EvalsView, plan: &Plan, stopping: bool) -> (String, bool) {
    let answers_in = together(view.questions());
    let wrong = answers_in.judged - answers_in.right;
    let so_far = match wrong {
        0 => String::new(),
        wrong => format!(" {wrong} failed."),
    };
    let said = format!("{}{so_far}{}", are_in(view, plan), stops(stopping));
    (said, wrong > 0)
}

/// `5 of 15 answers are in.`
pub(super) fn are_in(view: &EvalsView, plan: &Plan) -> String {
    let are_in = format!("{} of {} are in.", view.answered(), answers(plan.trials));
    match view.not_sent() {
        0 => are_in,
        unsent => format!("{are_in} {}.", were_not_sent(unsent)),
    }
}

/// The most of a reason that is said once for many answers. It names the
/// provider and what to look at, so it has more room than one in a list.
const REASON_MAX: usize = 320;

/// What a failure said that was about more than one answer.
pub(super) fn reason(why: &str) -> String {
    sentence(&one_line(why, REASON_MAX))
}

/// That a provider was waited for in vain, how often it was.
fn waited(waits: usize) -> Option<String> {
    match waits {
        0 => None,
        1 => Some("It still did not answer after a wait.".to_owned()),
        more => Some(format!("It still did not answer after {more} waits.")),
    }
}

/// Why those of these that were not sent were not, each reason once.
pub(super) fn why_not_sent<'a>(
    results: impl IntoIterator<Item = &'a TrialResult>,
) -> Option<String> {
    let reasons: Vec<_> = came::why_not_sent(results)
        .into_iter()
        .flat_map(|KeptBack { why, waits }| [Some(reason(why)), waited(waits)])
        .flatten()
        .collect();
    (!reasons.is_empty()).then(|| reasons.join(" "))
}

/// `3 were not sent`
pub(super) fn were_not_sent(number: usize) -> String {
    let were = if number == 1 { "was" } else { "were" };
    format!("{number} {were} not sent")
}

/// What a model waits for with `left` to go, how often it has waited, and
/// what comes after the last time.
pub(super) fn waits(wait: &Wait, left: Duration) -> String {
    // A part of a second counts as one, so that it says 0:00 for no time.
    let left = Duration::from_secs(left.as_millis().div_ceil(1000).try_into().unwrap_or(0));
    let when = if left.is_zero() {
        "now".to_owned()
    } else {
        format!("in {}", format::clock(left))
    };
    let how = if wait.number <= 1 {
        "failed several times in a row"
    } else {
        "still does not answer"
    };
    let last = if wait.number >= wait.of {
        " If it fails again, the rest are not sent."
    } else {
        ""
    };
    format!(
        "{} {how}, so nothing is sent to it for a while. One question tries it again {when}. \
         This is wait {} of {}.{last}",
        make_safe(&wait.provider),
        wait.number,
        wait.of
    )
}

/// What there is to say of each answer that takes long.
pub(super) fn slow(plan: &Plan, asked: &Asked) -> Vec<String> {
    let of_a_question = |(case, trial, slow): (&str, &Trial, Slow)| {
        let mut cases = plan.questions.dataset.cases.iter();
        let name = cases
            .find(|one| one.id == case)
            .map_or_else(|| named(case), |one| named(&titled(one).0));
        let which = if plan.times == 1 {
            "the answer".to_owned()
        } else {
            format!("answer {}", trial.number)
        };
        format!(
            "The model takes long over {which} to \"{name}\": nothing came for {}. It can still be \
             thinking. Each request to it is given up after {}.",
            format::took(slow.after),
            format::took(slow.limit)
        )
    };
    asked.slow().map(of_a_question).collect()
}

/// That the person had it stopped, while it still goes on.
pub(super) const fn stops(stopping: bool) -> &'static str {
    if stopping {
        " The rest are being stopped."
    } else {
        ""
    }
}

/// What the answers to all of these questions come to.
fn together(questions: &[Question]) -> Answers {
    Answers::of(questions.iter().flat_map(Question::results))
}

/// What came of it. The flag says that something is not as it should be.
pub fn headline(view: &EvalsView, plan: &Plan, over: &Over) -> (String, bool) {
    if let Some(early) = ended_early(view, plan, &over.ending) {
        return early;
    }
    let all = view.questions().len();
    let failed = came::standing(view.questions(), Stands::Failed);
    let untold = came::standing(view.questions(), Stands::Untold);
    let unsent = came::standing(view.questions(), Stands::Unsent);
    // Some of the answers to a question can be judged when others are not.
    let in_part =
        |question: &Question| question.stands() == Stands::Untold && question.answers().judged > 0;
    let in_full = if view.questions().iter().any(in_part) {
        " in full"
    } else {
        ""
    };
    let said = match (failed, untold, unsent) {
        (0, 0, 0) if all == 1 => return ("The question passed.".to_owned(), false),
        (0, 0, 0) => return (format!("All {all} questions passed."), false),
        (_, untold, _) if untold == all => {
            return (format!("No question could be judged{in_full}."), true);
        }
        (_, _, unsent) if unsent == all => return ("No question was sent.".to_owned(), true),
        (0, ..) => "No question failed.".to_owned(),
        (failed, ..) => format!("{failed} of {} failed.", questions(all)),
    };
    let untold = (untold > 0).then(|| format!("{untold} could not be judged{in_full}."));
    let unsent = (unsent > 0).then(|| format!("{}.", were_not_sent(unsent)));
    let said: Vec<_> = [Some(said), untold, unsent].into_iter().flatten().collect();
    (said.join(" "), true)
}

/// How it ended before every answer was in, where it did. The flag says that
/// something is not as it should be.
pub(super) fn ended_early(
    view: &EvalsView,
    plan: &Plan,
    ending: &Ending,
) -> Option<(String, bool)> {
    let (by, warns) = match ending {
        Ending::Finished => return None,
        Ending::Stopped => ("This was stopped", false),
        Ending::Capped(_) => ("Your cap ended this", true),
        Ending::BrokeOff => ("This broke off", true),
    };
    let said = format!(
        "{by} after {} of {}.",
        view.answered(),
        answers(plan.trials)
    );
    Some((said, warns))
}

/// What the answers of one model come to together.
pub fn sums(view: &EvalsView, plan: &Plan, over: &Over, now: u64) -> Vec<String> {
    let (model, compares) = match &plan.whom {
        Whom::One {
            model, compares, ..
        } => (model, *compares),
        Whom::Several { .. } => return Vec::new(),
    };
    let Answers {
        right,
        judged,
        not_judged: untold,
        ..
    } = together(view.questions());
    // A part of the answers has no share: the rest could change it.
    let whole = over.of_one().filter(|_| over.ending == Ending::Finished);
    let share = whole.and_then(|results| share(&results.summary));
    let passed = match (judged, untold, share) {
        (0, ..) => None,
        (_, 0, Some(share)) => Some(format!("{right} of {} passed: {share}.", answers(judged))),
        (1, 0, None) => {
            let what = if right == 1 { "passed" } else { "failed" };
            Some(format!("The one that came {what}."))
        }
        (_, 0, None) => Some(format!("{right} of the {} passed.", answers(judged))),
        (_, _, share) => {
            let share = share.map(|share| format!(": {share}"));
            Some(format!(
                "{right} of the {} that could be judged passed{}.",
                answers(judged),
                share.unwrap_or_default()
            ))
        }
    };
    let last = model.last.as_deref().filter(|_| compares);
    let kept = over
        .not_written
        .as_ref()
        .map(|why| not_written(why, over.file.is_some()));
    let others = over.of_one().map(EvalResults::stand_ins);
    [
        passed,
        others.and_then(|others| stand_ins(&others, model)),
        not_sent(view, plan),
        rest(view, plan, over),
        last.and_then(|last| compared(model, last, over, now)),
        spent(view, plan),
        kept,
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Which answers `others` gave, and whether that is all there are:
/// `small through backup gave 2 of 4 answers (1 only in part)`.
fn gave(others: &[AnsweredTrials]) -> Option<(String, bool)> {
    let all = others.first()?.of;
    let whole: usize = others
        .iter()
        .map(|other| other.trials.saturating_sub(other.in_part))
        .sum();
    let each: Vec<_> = others
        .iter()
        .enumerate()
        .map(|(at, other)| {
            let which = match (at, other.trials) {
                (0, 1) if all == 1 => "the only answer".to_owned(),
                (0, theirs) if theirs == all => format!("all {}", answers(all)),
                (0, theirs) => format!("{theirs} of {}", answers(all)),
                (_, theirs) => theirs.to_string(),
            };
            let in_part = match other.in_part {
                0 => String::new(),
                part => format!(" ({part} only in part)"),
            };
            let by = format::through(&other.by.model, &other.by.provider);
            format!("{by} gave {which}{in_part}")
        })
        .collect();
    Some((listed(&each), whole == all))
}

/// That others answered in the place of the model that was asked, so that
/// what came of it is not read as being about that model alone.
pub(super) fn stand_ins(others: &[AnsweredTrials], asked: &Asks) -> Option<String> {
    let (gave, all) = gave(others)?;
    let asked = asked.model.as_deref().map_or_else(
        || one_line(&asked.provider, CHECK_MAX),
        |model| format::through(model, &asked.provider),
    );
    let about = if all {
        "so this says nothing about that model"
    } else {
        "so this is not about that model alone"
    };
    Some(format!("{gave} in place of {asked}, {about}."))
}

/// How many answers nothing was sent for, and why.
fn not_sent(view: &EvalsView, plan: &Plan) -> Option<String> {
    let unsent = view.not_sent();
    (unsent > 0).then(|| {
        let said = format!(
            "Nothing was sent for {unsent} of {}, which counts neither as passed nor as failed.",
            answers(plan.trials)
        );
        let results = view.questions().iter().flat_map(Question::results);
        let why = why_not_sent(results);
        [Some(said), why]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// What all of the answers cost, as far as that is known.
pub(super) fn spent(view: &EvalsView, plan: &Plan) -> Option<String> {
    let questions = view.asked.iter().flat_map(|asked| &asked.questions);
    let paid = came::paid(questions.flat_map(Question::results));
    match dollars(paid) {
        Some(cost) => Some(format!("That cost {cost}.")),
        None if plan.models().iter().any(|asked| asked.priced) && paid.unknown > 0 => {
            Some("What that cost is not known.".to_owned())
        }
        None => None,
    }
}

/// That the results are not where they should be. `kept` says that they are
/// in another place, beside those of an earlier time.
pub(super) fn not_written(why: &str, kept: bool) -> String {
    if kept {
        // The engine's own words say what did not take whose place.
        return format!("{} Both are kept.", sentence(why));
    }
    sentence(&format!("The results were not kept: {why}"))
}

/// What became of the answers that never came, where it ended early.
fn rest(view: &EvalsView, plan: &Plan, over: &Over) -> Option<String> {
    let theirs = match plan.trials.saturating_sub(view.done()) {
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
fn compared(model: &Asks, last: &Earlier, over: &Over, now: u64) -> Option<String> {
    if over.ending != Ending::Finished {
        return None;
    }
    let results = over.of_one()?;
    let comparison = results.comparison.as_ref()?;
    // The engine has a change of 0 then, which is no change that was seen.
    if comparison.compared_cases() == 0 {
        return Some(
            "Nothing is compared with the time before, because no question could be judged both \
             times."
                .to_owned(),
        );
    }
    let when = when(last, now);
    let shares = shares(comparison, &when, results.cases.len());
    let model = last
        .model()
        .filter(|then| Some(*then) != model.model.as_deref())
        .map(|then| format!("{} was asked then.", one_line(then, CHECK_MAX)));
    let others = gave(&comparison.baseline_stand_ins)
        .map(|(gave, _)| format!("That time, {gave} in place of the model that was asked."));
    let changed = comparison
        .dataset_changed
        .then(|| "The file changed since, so a question may ask something else now.".to_owned());
    let said: Vec<_> = [
        Some(shares),
        Some(shown(comparison)),
        model,
        others,
        changed,
    ]
    .into_iter()
    .flatten()
    .collect();
    Some(said.join(" "))
}

/// Both shares, over the questions that could be judged both times.
fn shares(comparison: &Comparison, when: &str, all: usize) -> String {
    let then = percent(comparison.baseline_pass_rate);
    let over = comparison.compared_cases();
    if over == all {
        return if all == 1 {
            format!("It was {then} {when}, for the same question.")
        } else {
            format!("It was {then} {when}, over the same {all} questions.")
        };
    }
    let which = if over < comparison.shared_cases {
        "could be judged both times"
    } else {
        "both times have"
    };
    format!(
        "Over the {} that {which}, it was {then} {when} and is {} now.",
        questions(over),
        percent(comparison.pass_rate)
    )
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
    let unsent = question.not_sent();
    if judged + untold == 0 {
        return match (asks, question.trials.is_empty()) {
            (true, true) => "waits",
            (true, false) => "answering",
            (false, _) => "no answer",
        }
        .to_owned();
    }
    let passed = (judged > 0).then(|| format!("{right} of {judged} passed"));
    let untold = (untold > unsent).then(|| format!("{} not judged", untold - unsent));
    let unsent = (unsent > 0).then(|| format!("{unsent} not sent"));
    let missing = (missing > 0 && !asks).then(|| format!("{missing} never came"));
    let said: Vec<_> = [passed, untold, unsent, missing]
        .into_iter()
        .flatten()
        .collect();
    said.join(" · ")
}

/// How the question stood the time before, where one model's answers are
/// compared with those.
pub fn stood(plan: &Plan, case: &str) -> Option<String> {
    let Whom::One {
        model,
        compares: true,
        ..
    } = &plan.whom
    else {
        return None;
    };
    let then = model.last.as_ref()?.of_case(case)?;
    Some(format!("was {} of {}", then.right, then.judged))
}

/// What came of a trial, in a word.
pub fn ended(result: Option<&TrialResult>, asks: bool) -> &'static str {
    match (result.map(TrialResult::outcome), asks) {
        _ if result.is_some_and(|result| result.not_sent) => "Not sent",
        (Some(TrialOutcome::Right), _) => "Passed",
        (Some(TrialOutcome::Wrong), _) => "Failed",
        (Some(_), _) => "Not judged",
        (None, true) => "Answering",
        (None, false) => "Never came",
    }
}

/// Who had a part in an answer without being the model that was asked.
fn answered_by_others(result: &TrialResult, asked: &Asks) -> Option<String> {
    let others: Vec<_> = result
        .answered_by
        .iter()
        .filter(|by| {
            let model = asked.model.as_deref();
            by.provider != *asked.provider || model.is_some_and(|model| by.model != model)
        })
        .map(|by| format::through(&by.model, &by.provider))
        .collect();
    let part = if others.len() < result.answered_by.len() {
        "partly "
    } else {
        ""
    };
    (!others.is_empty()).then(|| format!("{part}answered by {}", listed(&others)))
}

/// How long a trial took, what it cost, and who answered when that was not
/// the model that was `asked`. One that was not sent has none of it.
pub fn figures(result: &TrialResult, asked: Option<&Asks>) -> Option<String> {
    if result.not_sent {
        return None;
    }
    let took = format::took(Duration::from_millis(result.duration_ms));
    let is_priced = asked.is_some_and(|asked| asked.priced);
    let cost = result
        .cost_microusd
        .map(format::dollars)
        .or_else(|| dollars(came::paid([result])))
        .or_else(|| (is_priced && result.unreported > 0).then(|| "cost not known".to_owned()));
    let cut_off = result
        .cut_off
        .then(|| "cut off at the token limit".to_owned());
    let by = asked.and_then(|asked| answered_by_others(result, asked));
    let said: Vec<_> = [Some(took), cost, cut_off, by]
        .into_iter()
        .flatten()
        .collect();
    Some(said.join(" · "))
}

/// What was wrong with an answer, a line for each. Of one that was not sent
/// there is nothing to say: why is said once for all of them.
pub fn misses(result: &TrialResult) -> Vec<String> {
    if result.not_sent {
        return Vec::new();
    }
    let error = result.error.as_ref().map(|error| {
        let why = [
            Some(sentence(&one_line(&error.message, LINE_MAX))),
            waited(error.waits),
        ];
        let why = why.into_iter().flatten().collect::<Vec<_>>().join(" ");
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
    use std::sync::Arc;

    use acton_ai::eval::EvalResults;
    use acton_ai::types::EvalId;
    use serde_json::{Value, json};

    use super::*;
    use crate::evals::came::Trial;
    use crate::evals::came::tests::{not_sent, result};
    use crate::evals::shelf::tests::{earlier as earlier_with, results};
    use crate::evals::state::{self, Asked, Results, Turn};

    const NOW: u64 = 1_798_466_400;

    fn read(results: Value) -> EvalResults {
        serde_json::from_value(results).expect("results as the engine writes them")
    }

    fn plan(cases: &[&str], change: impl FnOnce(&mut Plan)) -> Plan {
        let mut plan = Arc::into_inner(state::tests::plan(cases)).expect("the only one");
        change(&mut plan);
        plan
    }

    /// The same with something else about the model that answers.
    fn plan_of(cases: &[&str], change: impl FnOnce(&mut Asks)) -> Plan {
        plan(cases, |plan| {
            if let Whom::One { model, .. } = &mut plan.whom {
                change(model);
            }
        })
    }

    fn of_one(results: Value) -> Option<Results> {
        Some(Results::One(Box::new(read(results))))
    }

    /// The last time the questions `a` and `b` were asked, once each.
    fn last() -> Arc<Earlier> {
        Arc::new(earlier_with(&results("chat", &["a", "b"])))
    }

    fn over(ending: Ending) -> Over {
        Over {
            ending,
            results: of_one(results("chat", &["a", "b"])),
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
        let asked = Asked {
            id: EvalId::new(),
            turn: Turn::Answers,
            wait: None,
            questions: questions.collect(),
            file: None,
            not_written: None,
        };
        EvalsView {
            asked: Arc::from([asked]),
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
    fn the_way_in_has_the_name_of_the_page_and_says_how_many_there_are() {
        let plan = Arc::new(plan(&["a", "b"], |_| {}));
        let mut view = view(&[("a", &[result(1, true, None)])]);
        assert_eq!(way_in(&view), "Kept questions");

        view.found = Found::There(Arc::clone(&plan.questions));
        assert_eq!(way_in(&view), "Kept questions: 2");

        view.stage = Stage::Asking {
            plan,
            stopping: false,
        };
        assert_eq!(way_in(&view), "Kept questions: 1 of 6 answers");
    }

    fn wait(number: usize) -> Wait {
        Wait {
            provider: Arc::from("local"),
            until: std::time::Instant::now(),
            number,
            of: 3,
        }
    }

    #[test]
    fn a_wait_says_for_whom_how_long_and_which_it_is() {
        assert_eq!(
            waits(&wait(1), Duration::from_millis(29_200)),
            "local failed several times in a row, so nothing is sent to it for a while. One \
             question tries it again in 0:30. This is wait 1 of 3."
        );
        let last = waits(&wait(3), Duration::ZERO);
        assert!(last.starts_with("local still does not answer, so nothing is sent to it"));
        assert!(last.contains("tries it again now. This is wait 3 of 3."));
        assert!(last.ends_with("If it fails again, the rest are not sent."));
    }

    #[test]
    fn an_answer_that_takes_long_is_named_with_when_it_is_given_up() {
        let once = Plan {
            times: 1,
            ..plan(&["a", "b"], |_| {})
        };
        let mut asked = view(&[("a", &[]), ("b", &[])]).asked[0].clone();
        assert!(slow(&once, &asked).is_empty());
        asked.questions[1].trials.push(Trial {
            number: 1,
            slow: Some(Slow {
                after: Duration::from_secs(60),
                limit: Duration::from_secs(300),
            }),
            ..Trial::default()
        });
        assert_eq!(
            slow(&once, &asked),
            [
                "The model takes long over the answer to \"b\": nothing came for 1m 00s. It can \
                 still be thinking. Each request to it is given up after 5m 00s."
            ]
        );
        let thrice = slow(&plan(&["a", "b"], |_| {}), &asked);
        assert!(thrice[0].contains(" over answer 1 to \"b\":"));
    }

    #[test]
    fn the_way_in_says_that_it_waits() {
        let mut view = view(&[("a", &[result(1, true, None)])]);
        let mut asked = view.asked.to_vec();
        asked[0].wait = Some(wait(1));
        view.asked = Arc::from(asked);
        view.stage = Stage::Asking {
            plan: Arc::new(plan(&["a", "b"], |_| {})),
            stopping: false,
        };
        assert_eq!(way_in(&view), "Kept questions: waiting, 1 of 6");
    }

    #[test]
    fn what_was_never_sent_is_not_said_to_have_failed() {
        let plan = plan(&["a", "b"], |_| {});
        let over = over(Ending::Finished);
        let first = [result(1, true, None), not_sent(2), not_sent(3)];
        let none = [not_sent(1), not_sent(2), not_sent(3)];
        let view = view(&[("a", &first), ("b", &none)]);

        assert_eq!(
            are_in(&view, &plan),
            "1 of 6 answers are in. 5 were not sent."
        );
        assert_eq!(
            headline(&view, &plan, &over),
            (
                "No question failed. 1 could not be judged in full. 1 was not sent.".to_owned(),
                true
            )
        );
        assert_eq!(
            sums(&view, &plan, &over, NOW)[1],
            "Nothing was sent for 5 of 6 answers, which counts neither as passed nor as failed. \
             It is down. It still did not answer after 3 waits."
        );
        let [one, other] = view.questions() else {
            panic!("two questions");
        };
        assert_eq!(stands(one, 3, false), "1 of 1 passed · 2 not sent");
        assert_eq!(stands(other, 3, false), "3 not sent");

        let unsent = not_sent(1);
        assert_eq!(ended(Some(&unsent), false), "Not sent");
        assert_eq!(figures(&unsent, None), None);
        // Why is said above, once for all of them.
        assert_eq!(beneath(&unsent), None);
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
            who(&plan.models()[0]),
            "6 answers of model-a through local, on this machine, one after the other."
        );
        assert_eq!(yes(&plan), "Yes, ask all 2 questions 3 times");
        assert_eq!(
            cost(&plan.models()[0], NOW),
            "The model has no price in your setup. It answers on this machine."
        );
        assert_eq!(left(&plan), None);
    }

    #[test]
    fn a_priced_model_says_what_the_last_time_cost_and_what_is_left() {
        let mut priced = plan_of(&["a", "b"], |model| {
            model.priced = true;
            model.last = Some(last());
        });
        priced.left = Some(4_120_000);
        let said = cost(&priced.models()[0], NOW);

        assert!(yes(&priced).ends_with("(this spends money)"));
        assert!(said.starts_with("The last 2 answers, "));
        assert!(said.ends_with(&format!("cost {}.", format::dollars(2_000))));
        assert_eq!(
            left(&priced).as_deref(),
            Some("$4.12 is left of your spend cap, and the answers count toward it.")
        );

        let another = plan_of(&["a", "b"], |model| {
            model.priced = true;
            model.model = Some(Arc::from("model-b"));
            model.last = Some(last());
        });
        assert!(cost(&another.models()[0], NOW).starts_with("What they cost can't be said yet"));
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
            not_written(
                "the results did not take the place of the earlier ones: access was denied",
                true
            ),
            "The results did not take the place of the earlier ones: access was denied. Both are \
             kept."
        );
    }

    #[test]
    fn an_outage_does_not_lower_the_share() {
        let said = |cases: &[&str], down: bool| {
            let mut all = results("chat", cases);
            if down {
                all["cases"][0]["passed"] = json!(0);
                all["cases"][0]["trials"][0]["passed"] = json!(false);
                all["cases"][0]["trials"][0]["error"] =
                    json!({"kind": "provider", "message": "it is down"});
                all["summary"]["passed"] = json!(cases.len() - 1);
                all["summary"]["not_judged"] = json!(1);
                all["summary"]["pass_rate"] = json!(0.5);
                all["summary"]["judged_rate"] = json!(1.0);
                all["summary"]["judged_cases"] = json!(cases.len() - 1);
            }
            let right = [result(1, true, None)];
            let first = [result(1, !down, down.then_some("provider"))];
            let questions: Vec<_> = cases
                .iter()
                .enumerate()
                .map(|(at, id)| (*id, if at == 0 { &first[..] } else { &right[..] }))
                .collect();
            let over = Over {
                results: of_one(all),
                ..over(Ending::Finished)
            };
            sums(&view(&questions), &plan(cases, |_| {}), &over, NOW)[0].clone()
        };
        assert_eq!(
            said(&["a", "b"], false),
            "2 of 2 answers passed: 100%. With many more questions of the same kind, it would \
             most likely be between 34% and 100%."
        );
        assert_eq!(
            said(&["a", "b"], true),
            "1 of the 1 answer that could be judged passed: 100%. With many more questions of \
             the same kind, it would most likely be between 21% and 100%."
        );
        assert!(said(&["a"], false).contains("Asked many more times, it would most likely be"));
    }

    /// Who really answered, as the engine writes it.
    fn answered(model: &str, provider: &str, trials: usize, in_part: usize, of: usize) -> Value {
        json!({
            "model": model, "provider": provider, "trials": trials, "in_part": in_part, "of": of,
        })
    }

    #[test]
    fn a_share_that_others_answered_for_is_not_said_of_the_model_alone() {
        let plan = plan(&["a", "b", "c", "d"], |_| {});
        let said = |by: Value| {
            let mut all = results("chat", &["a", "b", "c", "d"]);
            all["summary"]["answered_by"] = by;
            stand_ins(&read(all).stand_ins(), &plan.models()[0])
        };
        let asked = answered("model-a", "local", 2, 0, 4);

        assert_eq!(said(json!([answered("model-a", "local", 4, 0, 4)])), None);
        assert_eq!(
            said(json!([asked, answered("small", "backup", 2, 0, 4)])).as_deref(),
            Some(
                "small through backup gave 2 of 4 answers in place of model-a through local, so \
                 this is not about that model alone."
            )
        );
        assert_eq!(
            said(json!([answered("small", "backup", 4, 0, 4)])).as_deref(),
            Some(
                "small through backup gave all 4 answers in place of model-a through local, so \
                 this says nothing about that model."
            )
        );
        assert_eq!(
            said(json!([
                asked,
                answered("small", "backup", 2, 1, 4),
                answered("model-b", "local", 1, 0, 4),
            ]))
            .as_deref(),
            Some(
                "small through backup gave 2 of 4 answers (1 only in part) and model-b through \
                 local gave 1 in place of model-a through local, so this is not about that model \
                 alone."
            )
        );
        assert_eq!(
            said(json!([answered("small", "backup", 1, 0, 1)])).as_deref(),
            Some(
                "small through backup gave the only answer in place of model-a through local, so \
                 this says nothing about that model."
            )
        );
    }

    /// A request that broke off may be charged for.
    #[test]
    fn a_cost_that_is_not_known_whole_is_never_a_plain_figure() {
        let mut priced = plan(&["a"], |_| {}).models()[0].clone();
        let mut broke_off = result(1, true, None);
        broke_off.unreported = 1;
        assert_eq!(figures(&broke_off, Some(&priced)).as_deref(), Some("1.2s"));
        priced.priced = true;
        assert_eq!(
            figures(&broke_off, Some(&priced)).as_deref(),
            Some("1.2s · cost not known")
        );
        broke_off.at_least_microusd = Some(20_000);
        assert_eq!(
            figures(&broke_off, Some(&priced)).as_deref(),
            Some("1.2s · at least $0.02")
        );
        let mut whole = result(2, true, None);
        whole.cost_microusd = Some(10_000);
        assert_eq!(
            dollars(came::paid([&whole, &broke_off])).as_deref(),
            Some("at least $0.03")
        );
    }

    #[test]
    fn an_answer_of_another_model_names_it() {
        let plan = plan(&["a"], |_| {});
        let asked = plan.models().first();
        let of = |by: Value| {
            let mut result = result(1, true, None);
            result.answered_by = serde_json::from_value(by).expect("who answered");
            figures(&result, asked).expect("it was sent")
        };
        let (own, other) = (
            json!({"model": "model-a", "provider": "local"}),
            json!({"model": "small", "provider": "backup"}),
        );
        assert!(!of(json!([own])).contains("answered by"));
        assert!(of(json!([other])).ends_with(" · answered by small through backup"));
        assert!(of(json!([own, other])).ends_with(" · partly answered by small through backup"));
    }

    /// What is said of a comparison with this in it.
    fn against(change: impl FnOnce(&mut Value)) -> String {
        let plan = plan(&["a", "b"], |_| {});
        let mut now = results("chat", &["a", "b"]);
        now["comparison"] = json!({
            "baseline": "results.json", "shared_cases": 2, "baseline_pass_rate": 1.0,
            "pass_rate": 0.5, "change": -0.5, "change_stderr": null,
            "change_interval_95": null, "regressed": [], "improved": [],
            "only_in_baseline": [], "only_in_this_run": [], "dataset_changed": false,
        });
        change(&mut now["comparison"]);
        let over = Over {
            results: of_one(now),
            ..over(Ending::Finished)
        };
        compared(&plan.models()[0], &last(), &over, NOW).expect("a comparison")
    }

    #[test]
    fn a_change_is_only_called_one_when_the_engine_shows_it() {
        let unshown = against(|_| {});
        assert!(unshown.starts_with("It was 100% "), "{unshown}");
        assert!(unshown.ends_with(
            "over the same 2 questions. That does not show whether anything really changed."
        ));

        let shown = against(|comparison| comparison["change_by_chance"] = json!(0.01));
        assert!(shown.ends_with("That is worse, by more than chance explains."));

        let others = against(|comparison| {
            comparison["baseline_stand_ins"] = json!([answered("small", "backup", 1, 0, 2)]);
        });
        assert!(
            others.ends_with(
                "That time, small through backup gave 1 of 2 answers in place of the model that \
                 was asked."
            ),
            "{others}"
        );

        let first = against(|comparison| comparison["trials_compared"] = json!(1));
        assert!(
            first
                .ends_with("That goes by the first answer to each question, as one time had more.")
        );
    }

    #[test]
    fn the_shares_are_over_what_could_be_judged_both_times() {
        let some = against(|comparison| comparison["judged_cases"] = json!(1));
        assert!(
            some.starts_with("Over the 1 question that could be judged both times, it was 100% "),
            "{some}"
        );
        assert!(some.contains(" and is 50% now. "), "{some}");

        let fewer = against(|comparison| comparison["shared_cases"] = json!(1));
        assert!(
            fewer.starts_with("Over the 1 question that both times have, it was 100% "),
            "{fewer}"
        );

        let none = against(|comparison| {
            comparison["judged_cases"] = json!(0);
            comparison["dataset_changed"] = json!(true);
        });
        assert_eq!(
            none,
            "Nothing is compared with the time before, because no question could be judged both \
             times."
        );
    }

    #[test]
    fn a_question_says_how_its_answers_stand() {
        let of = |results: &[TrialResult]| {
            let view = view(&[("a", results)]);
            view.questions()[0].clone()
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

    #[test]
    fn one_model_says_where_its_tools_work() {
        let with = |said: Vec<EvalNotice>| {
            plan(&["a"], |plan| {
                plan.works_in = Some(PathBuf::from("/work/garden"));
                if let Whom::One { notices, .. } = &mut plan.whom {
                    *notices = said;
                }
            })
        };

        let reads = with(Vec::new());
        assert_eq!(reads.in_copies(), None);
        assert!(tools(&reads, None).starts_with("Tools work in /work/garden itself"));

        let in_place = with(vec![EvalNotice::WorksInPlace]);
        assert_eq!(in_place.in_copies(), Some(false));
        assert!(notes(&in_place)[0].starts_with("The tools can change files"));

        let copied = with(vec![
            EvalNotice::WorksInCopies {
                each: 3 * 1024 * 1024,
                shared: 200 * 1024 * 1024,
            },
            EvalNotice::NotCopied {
                servers: vec!["notes".to_owned()],
                folders: vec![PathBuf::from("/work/shared")],
            },
        ]);
        assert_eq!(copied.in_copies(), Some(true));
        let said = tools(&copied, None);
        assert!(said.contains("every answer gets a fresh copy of /work/garden"));
        assert!(said.contains("A copy takes 3 MB, and git's history 200 MB once"));
        let notes = notes(&copied);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].starts_with("What the tools reach through notes and /work/shared"));
    }
}
