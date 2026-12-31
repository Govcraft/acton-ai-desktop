//! What the page says where several models answer the kept questions side
//! by side.
//!
//! It names no winner. It says which differences the answers show, which
//! they leave open, and what each model cost, and leaves the weighing to
//! the person.

use std::path::Path;
use std::time::Duration;

use acton_ai::approval::make_safe;
use acton_ai::case::Speaker;
use acton_ai::eval::{
    Answers, CandidateResults, LineupNotice, LineupResults, NotFinished, Pair, Summary, WhyInTurn,
    WhyNotFinished,
};
use acton_ai::session::note::NewPlace;

use super::words::{
    answers, are_in, dollars, dollars_to, ended_early, how_often, in_copies, left_out, likely,
    listed, not_copied, not_written, notice, questions, reason, spent, stand_ins, stops, tools,
    were_not_sent, when, why_not_sent,
};
use crate::account::choice::Effort;
use crate::evals::came::{self, Paid, Question};
use crate::evals::plan::{AskedAs, Asks, Choice, Lacks, Plan, Whom};
use crate::evals::state::{Asked, Ending, EvalsView, Over, Turn};
use crate::models::{self, Offer, Place};
use crate::ui::check::run_words::{place, sentence};
use crate::ui::format;

/// The most pairs that are named one by one where little is to say of them.
const PAIRS_NAMED: usize = 3;

/// Where the models to add are from.
pub const FROM_THE_LIST: &str = "From the list a chat picks from.";

/// What goes on while they answer.
pub const RUNNING: &str = "You can go on with this chat or another one. Closing the app stops the \
     rest. A model that is stopped before its last answer gets no result.";

/// Why no pass rate is there while they answer.
pub const NO_RATES: &str = "How many passed is said when all of them are over, because a part of \
     the answers can't be compared.";

/// What comparing is about, and what not.
pub const PASSING_ONLY: &str = "This is about passing only. What a model costs and how long it \
     takes is for you to weigh.";

/// That no difference shown is not the same as none.
const NOT_EQUAL: &str = "That does not mean that they are equally good.";

/// What every one of the models gets.
pub fn about(asked_as: &AskedAs) -> String {
    match asked_as {
        AskedAs::Chat => "Every model gets the same questions, with this chat's prompt and tools. \
                          The facts of the project memory and the date are not told."
            .to_owned(),
        AskedAs::Job(name) => format!(
            "Every model gets the same questions, with the prompt and the tools of {}, a job in \
             your setup.",
            make_safe(name)
        ),
    }
}

/// What a pick of the effort is called. None leaves it to the job, to the
/// setup file or to the model.
pub fn level(effort: Effort, own: Effort, asked_as: &AskedAs) -> String {
    match (effort, asked_as) {
        (Some(_), _) => format::effort(effort),
        (None, AskedAs::Chat) => format::own_effort(own),
        (None, AskedAs::Job(_)) => "as the job has it".to_owned(),
    }
}

/// What stands under the levels of a model.
pub fn levels_note(offer: Option<&Offer>) -> String {
    match offer {
        Some(offer) if offer.takes_no_effort() => format!(
            "{} takes no reasoning effort, so there is none to pick.",
            make_safe(&offer.name)
        ),
        _ => {
            "If the model refuses a level, its answers fail with the provider's reason.".to_owned()
        }
    }
}

/// Where a picked model runs, and whether it is the chat's own.
pub fn picked_note(offer: &Offer, answering: Option<&str>) -> String {
    let here = if answering == Some(offer.provider.as_str()) {
        " · answers in this chat"
    } else {
        ""
    };
    format!("{}{here}", format::offer_note(offer))
}

/// What to do before anything can be planned.
pub fn lacks(lacks: Lacks, choice: &Choice, offers: &[Offer]) -> String {
    match lacks {
        Lacks::Another => "Add a second model, or the same one with another effort.".to_owned(),
        Lacks::Difference(at) => {
            let provider = choice.models.get(at).map(|pick| &*pick.provider);
            let offer = offers
                .iter()
                .find(|offer| Some(offer.provider.as_str()) == provider);
            let name = offer.map_or_else(|| "A model".to_owned(), |offer| make_safe(&offer.name));
            format!(
                "{name} is on the list twice with the same effort. Pick another for one of them."
            )
        }
    }
}

/// How much there is to do in all.
pub fn total(plan: &Plan) -> String {
    format!(
        "{}: {}, {}, to {} models.",
        answers(plan.trials),
        questions(plan.questions.dataset.cases.len()),
        how_often(plan.times),
        plan.models().len()
    )
}

/// How many answers of a model there are to be, and what they cost as far
/// as anything says.
pub fn cost(asked: &Asks, now: u64) -> String {
    let at = Place::of(&asked.location);
    let is_here = at.is_here();
    let comma = if is_here { "" } else { "," };
    let whole = format!("{}{comma} {}.", answers(asked.trials), place(&at));
    if !asked.priced {
        return if is_here {
            format!("{whole} It has no price in your setup.")
        } else {
            format!("{whole} What they cost can't be said: it has no price in your setup.")
        };
    }
    let before = asked.last.as_ref().and_then(|last| {
        let cost = dollars(came::paid(last.answers()))?;
        let count = last.answers().count();
        Some(format!(
            "The last {count}, {}, cost {cost}.",
            when(last, now)
        ))
    });
    let before = before.unwrap_or_else(|| {
        "What they cost can't be said yet: there is no earlier time to go by.".to_owned()
    });
    format!("{whole} {before}")
}

fn notices(plan: &Plan) -> &[LineupNotice] {
    match &plan.whom {
        Whom::Several { notices, .. } => notices,
        Whom::One { .. } => &[],
    }
}

/// That these questions can show nothing, before anybody is asked.
pub fn too_few(plan: &Plan) -> Option<String> {
    notices(plan).iter().find_map(|notice| match notice {
        LineupNotice::TooFewCases { cases, needed } => {
            Some(shows_nothing(*cases, plan.models().len(), *needed))
        }
        _ => None,
    })
}

fn shows_nothing(cases: usize, models: usize, needed: usize) -> String {
    format!(
        "{} can't show a difference between {models} models, whatever they answer. It takes at \
         least {needed}.",
        questions(cases)
    )
}

/// What to do about that.
pub fn more_questions(cases: usize) -> String {
    let same = if cases == 1 {
        "one".to_owned()
    } else {
        cases.to_string()
    };
    format!(
        "Keep more questions from your chats with \"Check this answer\". Asking the same {same} \
         more often does not help."
    )
}

/// How the models are asked, and where their tools work.
pub fn how(plan: &Plan, home: Option<&Path>) -> Vec<String> {
    let temperature = match &plan.whom {
        Whom::Several {
            temperature: Some(temperature),
            ..
        } => Some(format!(
            "Every model is asked with this chat's temperature, {temperature}."
        )),
        _ => None,
    };
    let said = notices(plan).iter().filter_map(|notice| told(notice, plan));
    said.chain([tools_work(plan, home)])
        .chain(temperature)
        .chain(left_out(plan))
        .collect()
}

fn told(said: &LineupNotice, plan: &Plan) -> Option<String> {
    match said {
        LineupNotice::Cases(said) => notice(said),
        LineupNotice::InTurn { candidates, why } => Some(in_turn(candidates, why)),
        LineupNotice::OneTrialAtATime { candidates } => Some(one_at_a_time(candidates, plan)),
        LineupNotice::NotCopied { servers, folders } => not_copied(servers, folders),
        LineupNotice::LeftOver { folder } => Some(format!(
            "{} has results of an earlier time that ended while they were put in place. They are \
             not used here.",
            make_safe(&format::as_written(folder).to_string_lossy())
        )),
        _ => None,
    }
}

fn in_turn(names: &[String], why: &[WhyInTurn]) -> String {
    let reasons: Vec<String> = why.iter().filter_map(shared).collect();
    let because = if reasons.is_empty() {
        String::new()
    } else {
        format!(", because {}", listed(&reasons))
    };
    let pays = if why
        .iter()
        .any(|why| matches!(why, WhyInTurn::OneCap { .. }))
    {
        " So what is left pays for whole results."
    } else {
        ""
    };
    format!(
        "{} answer one after another{because}.{pays}",
        subject(names)
    )
}

fn shared(why: &WhyInTurn) -> Option<String> {
    match why {
        WhyInTurn::ThisMachine => Some("they are on this machine".to_owned()),
        WhyInTurn::OneHost { host } => Some(format!("they are all at {}", make_safe(host))),
        WhyInTurn::OneProvider { name } => Some(format!(
            "they are asked through one provider, {}",
            make_safe(name)
        )),
        WhyInTurn::OneCap { .. } => Some("they spend under one cap".to_owned()),
        _ => None,
    }
}

fn one_at_a_time(names: &[String], plan: &Plan) -> String {
    let is_here = |name: &String| {
        let mut models = plan.models().iter();
        let asked = models.find(|asked| *asked.name == **name);
        asked.is_some_and(|asked| Place::of(&asked.location).is_here())
    };
    let (verb, those) = if names.len() == 1 {
        ("answers", "it is")
    } else {
        ("answer", "they are")
    };
    let machine = if names.iter().all(is_here) {
        "on this machine"
    } else {
        "on a machine that does not do more at once"
    };
    format!(
        "{} {verb} one question at a time, because {those} {machine}.",
        subject(names)
    )
}

fn tools_work(plan: &Plan, home: Option<&Path>) -> String {
    let copies = notices(plan).iter().find_map(|notice| match notice {
        LineupNotice::WorkInCopies { each, shared } => Some((*each, *shared)),
        _ => None,
    });
    match (&plan.works_in, copies) {
        (None, _) => "The models have no tools for this.".to_owned(),
        (Some(folder), Some((each, shared))) => in_copies(folder, each, shared, home),
        (Some(_), None) => tools(plan, home),
    }
}

/// Where a place is, as the questions about it name it.
fn whereabouts(at: &NewPlace) -> Option<String> {
    let place = models::place_of(&at.answering.place)?;
    Some(make_safe(&format::whereabouts(&place)))
}

/// What would go to a place the chat or the job doesn't send anything to.
pub fn would_go(plan: &Plan, at: &NewPlace, asked_as: &AskedAs) -> String {
    let names: Vec<String> = plan.at(at).map(|asked| asked.name.to_string()).collect();
    let verb = if names.len() == 1 {
        "answers"
    } else {
        "answer"
    };
    let this = match asked_as {
        AskedAs::Chat => "this chat",
        AskedAs::Job(_) => "this job",
    };
    let from = whereabouts(at).map_or_else(
        || "a place that is not known here".to_owned(),
        |place| format!("{place}, and {this} does not"),
    );
    format!(
        "{} {verb} from {from}. {}",
        subject(&names),
        everything(plan)
    )
}

/// What the questions carry with them.
fn everything(plan: &Plan) -> String {
    let cases = &plan.questions.dataset.cases;
    let goes_on: Vec<_> = cases
        .iter()
        .filter(|case| !case.history.is_empty())
        .collect();
    let mut said = goes_on.iter().flat_map(|case| &case.history);
    let returned = if said.any(|said| matches!(said.role, Speaker::Tool)) {
        " and what its tools returned"
    } else {
        ""
    };
    let all = match cases.len() {
        1 => "The question would go there".to_owned(),
        all => format!("All {all} questions would go there"),
    };
    match goes_on.len() {
        0 => format!("{all}."),
        1 if cases.len() == 1 => format!("{all}, with the chat before it{returned}."),
        some => format!("{all}, {some} of them with the chat before them{returned}."),
    }
}

/// What leaves out the models that would send the questions to a place.
pub fn leave_out(plan: &Plan, at: &NewPlace) -> &'static str {
    if plan.at(at).count() == 1 {
        "Leave this model out"
    } else {
        "Leave these models out"
    }
}

/// Why the yes can't be given yet.
pub fn not_yet(open: &[&NewPlace]) -> Option<String> {
    let there = |at: &&NewPlace| whereabouts(at).unwrap_or_else(|| "that place".to_owned());
    let places: Vec<String> = open.iter().map(there).collect();
    (!places.is_empty()).then(|| {
        format!(
            "You can start once you have said whether the questions may go to {}.",
            listed(&places)
        )
    })
}

/// How far it is.
pub fn progress(view: &EvalsView, plan: &Plan, stopping: bool) -> String {
    format!("{}{}", are_in(view, plan), stops(stopping))
}

/// How far a model is.
pub fn stands(asked: &Asked, asks: &Asks) -> String {
    match asked.turn {
        Turn::Waits => "waits".to_owned(),
        Turn::Answers | Turn::Over => {
            format!("{} of {}", asked.answered(), answers(asks.trials))
        }
    }
}

/// Whom a model that waits has its turn after.
pub fn after(plan: &Plan, name: &str) -> Option<String> {
    let before = notices(plan).iter().find_map(|notice| match notice {
        LineupNotice::InTurn { candidates, .. } => {
            let at = candidates.iter().position(|other| other == name)?;
            candidates.get(at.checked_sub(1)?)
        }
        _ => None,
    })?;
    Some(format!("Its turn comes after {}.", make_safe(before)))
}

/// What came of all of them. The flag says that something is not as it
/// should be.
pub fn headline(view: &EvalsView, plan: &Plan, over: &Over) -> (String, bool) {
    // What a stop leaves behind can still be worth reading.
    if matches!(over.ending, Ending::Stopped | Ending::BrokeOff)
        && let Some(early) = ended_early(view, plan, &over.ending)
    {
        return early;
    }
    let all = plan.models().len();
    let finished = over.of_several().map_or(&[][..], |over| &over.finished);
    let whole = finished.len();
    let some_missing = finished
        .iter()
        .any(|one| one.summary.answers().not_judged > 0);
    match whole {
        0 => ("No model answered every question.".to_owned(), true),
        // What could not be judged was asked, and was not answered.
        _ if some_missing && whole == all => ("Every model has a result.".to_owned(), true),
        1 if some_missing => (format!("1 of {all} models has a result."), true),
        _ if some_missing => (format!("{whole} of {all} models have a result."), true),
        _ if whole == all => (format!("{all} models answered every question."), false),
        _ => (
            format!("{whole} of {all} models answered every question."),
            true,
        ),
    }
}

/// What was asked, what it cost and where the results are not.
pub fn sums(view: &EvalsView, plan: &Plan, over: &Over) -> Vec<String> {
    let asked = format!(
        "{}, {}.",
        questions(plan.questions.dataset.cases.len()),
        how_often(plan.times)
    );
    let asked = match spent(view, plan) {
        Some(spent) => format!("{asked} {spent}"),
        None => asked,
    };
    let broke_off = (over.ending == Ending::BrokeOff)
        .then(|| "What asked the questions stopped without being told to.".to_owned());
    let not_kept = over.not_written.as_ref().map(|why| {
        if kept_apart(view, over) {
            sentence(&format!(
                "How they compare was not kept, only the results of single models: {why}"
            ))
        } else {
            not_written(why, over.file.is_some())
        }
    });
    [Some(asked), broke_off, not_kept]
        .into_iter()
        .flatten()
        .collect()
}

/// Whether results of models are there while the file that has them side by
/// side is not.
fn kept_apart(view: &EvalsView, over: &Over) -> bool {
    let mut asked = view.asked.iter();
    over.file.is_none() && asked.any(|asked| asked.file.is_some())
}

/// The figures of a model that answered every question.
pub struct Figures {
    /// The share that passed, and where it most likely is.
    pub passed: String,
    /// What its answers cost.
    pub cost: String,
    /// How long the middle one took, of those that could be judged.
    pub took: String,
}

/// How many decimals the costs of these models are given with, since they
/// stand under each other: as many as the one that needs the most.
pub fn decimals<'a>(asked: impl IntoIterator<Item = &'a Asked>) -> usize {
    asked
        .into_iter()
        .map(|asked| format::decimals(paid(asked).microusd))
        .max()
        .unwrap_or_default()
}

/// What the answers of a model cost.
fn paid(asked: &Asked) -> Paid {
    came::paid(asked.questions.iter().flat_map(Question::results))
}

impl Figures {
    /// `decimals` is how many the costs of all the models have.
    pub fn of(results: &CandidateResults, asks: &Asks, asked: &Asked, decimals: usize) -> Self {
        let summary = &results.summary;
        let paid = paid(asked);
        Self {
            passed: share(summary),
            cost: match dollars_to(paid, decimals) {
                Some(cost) => cost.replacen("at least ", "≥ ", 1),
                None if asks.priced && paid.unknown > 0 => "not known".to_owned(),
                None => "no price".to_owned(),
            },
            // One that failed at once would make the model look fast.
            took: summary.time_of_judged().map_or_else(
                || "not known".to_owned(),
                |time| format::took(Duration::from_millis(time.p50)),
            ),
        }
    }

    /// The same on one line, where there is no room for columns.
    pub fn on_one_line(&self) -> String {
        format!(
            "{} passed · {} · {} per answer",
            self.passed, self.cost, self.took
        )
    }
}

/// How much of what a model was asked it got right, of what could be judged.
fn share(summary: &Summary) -> String {
    let Some(rate) = summary.rate_of_judged() else {
        return "none judged".to_owned();
    };
    let share = format!("{:.1}%", rate * 100.0);
    match likely(summary) {
        Some((low, high)) => format!("{share} ({low} to {high})"),
        None => share,
    }
}

/// How many answers could not be judged and how many were not sent. The
/// first number is said as `counted` says it.
fn lacking(untold: usize, unsent: usize, counted: impl Fn(usize) -> String) -> String {
    match (untold, unsent) {
        (untold, 0) => format!("{} could not be judged", counted(untold)),
        (0, unsent) => {
            let were = if unsent == 1 { "was" } else { "were" };
            format!("{} {were} not sent", counted(unsent))
        }
        (untold, unsent) => format!(
            "{} could not be judged and {}",
            counted(untold),
            were_not_sent(unsent)
        ),
    }
}

/// How many answers of a model there is no telling about though they were
/// sent, and how many were not.
fn untold(summary: &Summary) -> (usize, usize) {
    let unsent = summary.not_sent;
    (summary.answers().not_judged.saturating_sub(unsent), unsent)
}

/// That some answers of a model could not be judged or were not sent, so
/// that a provider that was down doesn't read as a worse model.
pub fn not_judged(results: &CandidateResults, asked: &Asked) -> Option<String> {
    let Answers {
        right,
        judged,
        not_judged,
        ..
    } = results.summary.answers();
    let (untold, unsent) = untold(&results.summary);
    let trials = asked.questions.iter().flat_map(Question::results);
    let why = why_not_sent(trials).map_or_else(String::new, |why| format!(" {why}"));
    (not_judged > 0).then(|| {
        format!(
            "{right} of {judged} judged {} passed, {}.{why}",
            if judged == 1 { "answer" } else { "answers" },
            lacking(untold, unsent, |number| number.to_string())
        )
    })
}

/// That others answered in the place of a model, so that its share is not
/// read as being about that model alone. The engine lets no other answer for
/// a model that is compared, and the page trusts the results over that.
pub fn others(results: &CandidateResults, asks: &Asks) -> Option<String> {
    stand_ins(&results.stand_ins(), asks)
}

/// That the results of one model are not where they should be.
pub fn not_kept(view: &EvalsView, asked: &Asked, over: &Over) -> Option<String> {
    let is_said = over.not_written.is_some() && !kept_apart(view, over);
    let why = asked.not_written.as_ref().filter(|_| !is_said)?;
    Some(not_written(why, asked.file.is_some()))
}

/// What the figures mean.
pub fn figures_note(results: &LineupResults, plan: &Plan) -> String {
    let mut finished = results.finished.iter();
    let has_brackets = finished.any(|one| likely(&one.summary).is_some());
    let brackets = has_brackets.then(|| {
        let more = match plan.questions.dataset.cases.len() {
            1 => "if this question was asked many more times",
            _ => "with many more questions of the same kind",
        };
        format!("In brackets is where the share would most likely be {more}. ")
    });
    let each = plan.models().first().map_or(0, |asks| asks.trials);
    let some_missing = results
        .finished
        .iter()
        .any(|one| one.summary.answers().not_judged > 0);
    let took = if each == 1 {
        String::new()
    } else if some_missing {
        "\"Per answer\" is the middle one of those that could be judged.".to_owned()
    } else {
        format!("\"Per answer\" is the middle one of the {each}.")
    };
    format!("{}{took}", brackets.unwrap_or_default())
        .trim_end()
        .to_owned()
}

/// What the answers show about the models.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Shows {
    /// That they can show nothing, and what to do about it.
    pub nothing: Option<(String, String)>,
    /// What they show and leave open.
    pub said: Vec<String>,
}

impl Shows {
    /// `None` where there are no two models to compare.
    pub fn of(results: &LineupResults, plan: &Plan) -> Option<Self> {
        let models = results.finished.len();
        if models < 2 {
            return None;
        }
        let cases = plan.questions.dataset.cases.len();
        let needed = LineupResults::cases_needed(models);
        if cases < needed {
            let nothing = (shows_nothing(cases, models, needed), more_questions(cases));
            return Some(Self {
                nothing: Some(nothing),
                said: Vec::new(),
            });
        }
        Some(Self {
            nothing: None,
            said: differences(results, cases),
        })
    }
}

/// What each pair shows, over `cases` questions.
fn differences(results: &LineupResults, cases: usize) -> Vec<String> {
    let pairs = results.pairs.iter();
    let (compared, apart): (Vec<&Pair>, Vec<&Pair>) = pairs.partition(|pair| pair.shared_cases > 0);
    let some = compared.iter().filter(|pair| pair.shared_cases < cases);
    let some: Vec<&Pair> = some.copied().collect();
    let (shown, open): (Vec<&Pair>, Vec<&Pair>) =
        compared.into_iter().partition(|pair| pair.is_shown());
    let (unsettled, open): (Vec<&Pair>, Vec<&Pair>) = open
        .into_iter()
        .partition(|pair| pair.may_be_shown_once_judged());
    let of_them = if open.len() == results.pairs.len() {
        vec![format!(
            "This run shows no difference between these models. {NOT_EQUAL}"
        )]
    } else {
        let better = better(&shown).into_iter();
        let unsettled = not_settled(&unsettled, results);
        better.chain(unsettled).chain(left_open(&open)).collect()
    };
    let apart = not_compared(&apart).into_iter();
    apart.chain(of_them).chain(on_some(&some, cases)).collect()
}

/// Which models pass more often than which.
fn better(shown: &[&Pair]) -> Vec<String> {
    let mut worse: Vec<&str> = Vec::new();
    for pair in shown {
        if !worse.contains(&pair.worse()) {
            worse.push(pair.worse());
        }
    }
    let better = worse.iter().map(|worse| {
        let better = shown.iter().filter(|pair| pair.worse() == *worse);
        let better: Vec<String> = better.map(|pair| pair.better().to_owned()).collect();
        let passes = match better.len() {
            1 => "passes",
            2 => "both pass",
            _ => "all pass",
        };
        let worse = make_safe(worse);
        format!("{} {passes} more often than {worse}.", subject(&better))
    });
    better.collect()
}

/// Both models of a pair, before a verb.
fn both(pair: &Pair) -> String {
    subject(&[pair.one.clone(), pair.other.clone()])
}

/// The pairs that have nothing to go by. Nothing else is said of them.
fn not_compared(pairs: &[&Pair]) -> Option<String> {
    let why = "no question has an answer from both that could be judged";
    match pairs {
        [] => None,
        few if few.len() <= PAIRS_NAMED => {
            let few = few.iter();
            let few = few.map(|pair| format!("{} can't be compared: {why}.", both(pair)));
            Some(few.collect::<Vec<_>>().join(" "))
        }
        more => Some(format!("{} pairs can't be compared: {why}.", more.len())),
    }
}

/// The pairs that may show a difference once every answer is judged.
fn not_settled(pairs: &[&Pair], results: &LineupResults) -> Option<String> {
    let of = |name: &str| {
        let mut finished = results.finished.iter();
        let one = finished.find(|one| one.name == name);
        one.map_or((0, 0), |one| untold(&one.summary))
    };
    let said = match pairs {
        [] => return None,
        few if few.len() <= PAIRS_NAMED => {
            let few = few.iter().map(|pair| {
                let (one, other) = (of(&pair.one), of(&pair.other));
                format!(
                    "{} can't be told apart, because {}.",
                    both(pair),
                    lacking(one.0 + other.0, one.1 + other.1, answers)
                )
            });
            few.collect::<Vec<_>>().join(" ")
        }
        more => format!(
            "{} pairs can't be told apart, because some answers were not judged.",
            more.len()
        ),
    };
    Some(format!("{said} Asking again may settle it."))
}

/// The pairs that are compared on some of the questions only.
fn on_some(pairs: &[&Pair], cases: usize) -> Option<String> {
    let which = "where both have an answer that could be judged";
    match pairs {
        [] => None,
        few if few.len() <= PAIRS_NAMED => {
            let few = few.iter().map(|pair| {
                let (two, shared) = (both(pair), pair.shared_cases);
                let all = questions(cases);
                format!("{two} are compared on {shared} of {all}, {which}.")
            });
            Some(few.collect::<Vec<_>>().join(" "))
        }
        _ => Some(format!(
            "Two models are compared on the questions {which}, which are not all of them here."
        )),
    }
}

/// The pairs that show no difference.
fn left_open(open: &[&Pair]) -> Option<String> {
    let said = match open {
        [] => return None,
        few if few.len() <= PAIRS_NAMED => {
            let few = few.iter().map(|pair| {
                let two = both(pair);
                let comma = if two.ends_with(',') { "" } else { "," };
                format!("Between {two}{comma} this run shows no difference.")
            });
            few.collect::<Vec<_>>().join(" ")
        }
        more => format!("The other {} pairs show no difference.", more.len()),
    };
    Some(format!("{said} {NOT_EQUAL}"))
}

/// What became of a model that did not answer every question. `None` for
/// one that did.
pub fn unfinished(asks: &Asks, asked: &Asked, over: &Over) -> Option<String> {
    let results = over.of_several();
    let is_whole = |results: &&LineupResults| {
        let mut finished = results.finished.iter();
        finished.any(|one| one.name == *asks.name)
    };
    if results.as_ref().is_some_and(is_whole) {
        return None;
    }
    let mut left = results
        .into_iter()
        .flat_map(|results| &results.not_finished);
    let left = left.find(|one| one.name == *asks.name);
    let (done, of, why) = left.map_or_else(
        || (asked.answered(), asks.trials, None),
        |NotFinished { done, of, why, .. }| (*done, *of, Some(why)),
    );
    let so_far = format!("{done} of {}", answers(of));
    let never = match of.saturating_sub(done) {
        0 => String::new(),
        1 => " The other one never came.".to_owned(),
        more => format!(" The other {more} never came."),
    };
    Some(match why {
        Some(WhyNotFinished::NothingJudged { why }) => {
            let why = reason(why);
            let of = answers(of);
            match asked.not_sent() {
                0 => format!("None of its {of} could be judged. {why}"),
                unsent if unsent == asked.done() => format!("Nothing was sent to it. {why}"),
                unsent => format!(
                    "None of its {of} could be judged, and {}. {why}",
                    were_not_sent(unsent)
                ),
            }
        }
        Some(WhyNotFinished::Capped { .. }) if done == 0 => {
            "Your spend cap was reached before its first answer.".to_owned()
        }
        Some(WhyNotFinished::Capped { .. }) => {
            format!("{so_far}, then your spend cap was reached.{never}")
        }
        _ if done == 0 => "This was over before its first answer.".to_owned(),
        Some(WhyNotFinished::Stopped) => format!("{so_far}, then it was stopped.{never}"),
        _ => format!("{so_far}, and no result.{never}"),
    })
}

/// Where a cap that ended it can be raised.
pub fn cap_note(over: &Over) -> Option<&'static str> {
    let mut left = over.of_several()?.not_finished.iter();
    left.any(|one| matches!(one.why, WhyNotFinished::Capped { .. }))
        .then_some("The settings page can raise the cap.")
}

/// Whom a sentence is about, before its verb: a name that has a comma in it
/// is closed with one.
fn subject(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|name| make_safe(name)).collect();
    let said = listed(&names);
    let last = names.last();
    if last.is_some_and(|name| name.contains(',')) {
        format!("{said},")
    } else {
        said
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use acton_ai::eval::{EvalNotice, EvalResults, LineupEntry, TrialResult};
    use acton_ai::llm::ReasoningEffort;
    use serde_json::{Value, json};

    use super::*;
    use crate::evals::came::Trial;
    use crate::evals::came::tests::{not_sent, result};
    use crate::evals::plan::tests::{asks, away};
    use crate::evals::shelf::tests::{earlier, results};
    use crate::evals::state::Results;
    use crate::evals::state::tests::beside;

    const NOW: u64 = 1_798_466_400;
    const EIGHT: [&str; 8] = ["a", "b", "c", "d", "e", "f", "g", "h"];

    fn read(results: Value) -> EvalResults {
        serde_json::from_value(results).expect("results as the engine writes them")
    }

    /// Results in which the first `right` of the questions passed.
    fn passed(cases: &[&str], right: usize) -> EvalResults {
        let mut all = results("chat", cases);
        for case in all["cases"]
            .as_array_mut()
            .expect("cases")
            .iter_mut()
            .skip(right)
        {
            case["passed"] = json!(0);
            case["pass_rate"] = json!(0.0);
            case["trials"][0]["passed"] = json!(false);
        }
        read(all)
    }

    /// Results in which the provider failed at the questions `down`, and the
    /// others came out as `right` says.
    fn with_an_outage(
        cases: &[&str],
        right: impl Fn(usize) -> bool,
        down: &[usize],
    ) -> EvalResults {
        let mut all = results("chat", cases);
        let each = all["cases"].as_array_mut().expect("cases").iter_mut();
        let mut passed = 0;
        for (at, case) in each.enumerate() {
            let is_down = down.contains(&at);
            let is_right = right(at) && !is_down;
            passed += usize::from(is_right);
            case["passed"] = json!(usize::from(is_right));
            case["pass_rate"] = json!(if is_right { 1.0 } else { 0.0 });
            case["trials"][0]["passed"] = json!(is_right);
            if is_down {
                let error = json!({"kind": "provider", "message": "it is down"});
                case["trials"][0]["error"] = error;
            }
        }
        all["summary"]["passed"] = json!(passed);
        all["summary"]["not_judged"] = json!(down.len());
        all["summary"]["errors"] = json!(down.len());
        read(all)
    }

    fn lineup(cases: &[&str], models: &[(&str, usize)]) -> LineupResults {
        let entries = models
            .iter()
            .map(|(name, right)| LineupEntry::new(*name, passed(cases, *right)));
        LineupResults::of(entries).expect("they answered the same questions")
    }

    fn with(plan: &Plan, said: Vec<LineupNotice>) -> Plan {
        let mut plan = plan.clone();
        if let Whom::Several { notices, .. } = &mut plan.whom {
            *notices = said;
        }
        plan
    }

    fn over(results: LineupResults) -> Over {
        Over {
            ending: Ending::Finished,
            results: Some(Results::Several(Box::new(results))),
            file: None,
            not_written: None,
        }
    }

    fn asked(asks: &Asks, turn: Turn) -> Asked {
        Asked {
            id: asks.id.clone(),
            turn,
            wait: None,
            questions: Vec::new(),
            file: None,
            not_written: None,
        }
    }

    #[test]
    fn what_a_model_costs_is_said_as_far_as_it_is_known() {
        let mut priced = away("far", 3, "api.example.com");
        assert_eq!(
            cost(&asks("near", 3), NOW),
            "3 answers on this machine. It has no price in your setup."
        );
        assert_eq!(
            cost(&priced, NOW),
            "3 answers, sent to api.example.com. What they cost can't be said: it has no price in \
             your setup."
        );
        priced.priced = true;
        assert!(
            cost(&priced, NOW)
                .ends_with("What they cost can't be said yet: there is no earlier time to go by.")
        );
        priced.last = Some(Arc::new(earlier(&results("chat", &["a", "b"]))));
        let said = cost(&priced, NOW);
        assert!(said.contains("The last 2, "), "{said}");
        assert!(said.ends_with("cost $0.002."), "{said}");
    }

    #[test]
    fn an_answer_of_another_is_not_counted_silently_for_a_compared_model() {
        let said = |by: Value| {
            let mut all = results("chat", &["a", "b"]);
            all["summary"]["answered_by"] = by;
            let results = LineupResults::of([LineupEntry::new("near", read(all))]);
            others(&results.expect("one entry").finished[0], &asks("near", 2))
        };
        assert_eq!(said(json!([])), None);
        let by = json!({
            "model": "small", "provider": "backup", "trials": 1, "in_part": 0, "of": 2,
        });
        let said = said(json!([by])).expect("another answered");
        assert!(
            said.starts_with("small through backup gave 1 of 2 answers"),
            "{said}"
        );
    }

    #[test]
    fn everything_the_engine_notices_is_said_in_words() {
        let plan = beside(
            &["a"],
            vec![asks("near", 3), asks("other", 3), asks("far", 3)],
        );
        assert_eq!(
            total(&plan),
            "9 answers: 1 question, 3 times each, to 3 models."
        );
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        let plan = with(
            &plan,
            vec![
                LineupNotice::TooFewCases {
                    cases: 1,
                    needed: 7,
                },
                LineupNotice::InTurn {
                    candidates: names(&["near", "far, effort high"]),
                    why: vec![
                        WhyInTurn::ThisMachine,
                        WhyInTurn::OneCap {
                            setting: vec!["budget".to_owned()],
                        },
                    ],
                },
                LineupNotice::OneTrialAtATime {
                    candidates: names(&["near"]),
                },
                LineupNotice::NotCopied {
                    servers: names(&["notes"]),
                    folders: vec![PathBuf::from("/data/shared")],
                },
            ],
        );
        assert_eq!(
            too_few(&plan).as_deref(),
            Some(
                "1 question can't show a difference between 3 models, whatever they answer. It \
                 takes at least 7."
            )
        );
        let said = how(&plan, None);
        assert_eq!(
            said[..3],
            [
                "near and far, effort high, answer one after another, because they are on this \
                 machine and they spend under one cap. So what is left pays for whole results.",
                "near answers one question at a time, because it is on this machine.",
                "What the tools reach through notes and /data/shared is not copied, so there a \
                 model can find what was done for an earlier answer.",
            ]
        );
        // The turn of a model is after the one before it, and the first
        // waits for nobody.
        assert_eq!(
            after(&plan, "far, effort high").as_deref(),
            Some("Its turn comes after near.")
        );
        assert_eq!(after(&plan, "near"), None);
        assert_eq!(after(&plan, "other"), None);
    }

    #[test]
    fn copies_are_named_where_the_tools_can_change_files() {
        let plan = beside(&["a"], vec![asks("near", 1), asks("other", 1)]);
        let copies = LineupNotice::WorkInCopies {
            each: 3 * 1024 * 1024,
            shared: 200 * 1024 * 1024,
        };
        let left_over = LineupNotice::LeftOver {
            folder: PathBuf::from("/results/unfinished"),
        };
        let mut plan = with(&plan, vec![copies, left_over]);
        plan.works_in = Some(PathBuf::from("/work/garden"));
        let said = how(&plan, None);
        assert!(said[0].starts_with("/results/unfinished has results of an earlier time"));
        assert!(said[1].starts_with(
            "The tools can change files, so every answer gets a fresh copy of /work/garden, which \
             is removed after it."
        ));
        assert!(said[1].contains("A copy takes 3 MB, and git's history 200 MB once"));
        plan.works_in = None;
        assert_eq!(how(&plan, None)[1], "The models have no tools for this.");
        let missing = LineupNotice::Cases(EvalNotice::LiveToolsMissing {
            cases: 1,
            tools: vec!["search".to_owned()],
        });
        assert!(how(&with(&plan, vec![missing]), None)[0].contains("search"));
    }

    #[test]
    fn a_new_place_is_asked_about_with_what_would_go_there() {
        let far = away("far", 1, "api.example.com");
        let same = away("farther", 1, "api.example.com");
        let at = far.new.clone().expect("it is new");
        let one = beside(&["a", "b"], vec![asks("near", 2), far.clone()]);
        assert_eq!(
            would_go(&one, &at, &AskedAs::Chat),
            "far answers from api.example.com, and this chat does not. All 2 questions would go \
             there."
        );
        assert_eq!(leave_out(&one, &at), "Leave this model out");
        assert_eq!(
            not_yet(&one.unsettled(&[])).as_deref(),
            Some(
                "You can start once you have said whether the questions may go to api.example.com."
            )
        );
        assert_eq!(not_yet(&one.unsettled(std::slice::from_ref(&at))), None);
        let two = beside(&["a"], vec![far, same]);
        let job = AskedAs::Job(Arc::from("triage"));
        assert!(would_go(&two, &at, &job).starts_with(
            "far and farther answer from api.example.com, and this job does not. The question \
             would go there."
        ));
        assert_eq!(leave_out(&two, &at), "Leave these models out");
    }

    #[test]
    fn only_a_difference_that_is_shown_is_said() {
        let models = [("good", 8), ("fine", 8), ("poor", 0)];
        let plan = beside(&EIGHT, models.map(|(name, _)| asks(name, 8)).to_vec());
        let shows = Shows::of(&lineup(&EIGHT, &models), &plan).expect("three to compare");
        assert_eq!(shows.nothing, None);
        assert_eq!(
            shows.said,
            [
                "good and fine both pass more often than poor.",
                "Between good and fine, this run shows no difference. That does not mean that \
                 they are equally good.",
            ]
        );

        let near = lineup(&EIGHT, &[("good", 8), ("fine", 7)]);
        let shows = Shows::of(&near, &plan).expect("two to compare");
        assert_eq!(
            shows.said,
            [
                "This run shows no difference between these models. That does not mean that they \
                 are equally good."
            ]
        );
    }

    #[test]
    fn what_could_not_be_judged_is_why_a_wide_gap_shows_nothing() {
        let cases = &EIGHT[..7];
        let models = [("good", &[true; 7]), ("poor", &[false; 7])];
        let down = [6];
        let entries = models.map(|(name, right)| {
            LineupEntry::new(name, with_an_outage(cases, |at| right[at], &down))
        });
        let results = LineupResults::of(entries).expect("they answered the same questions");
        let plan = beside(cases, vec![asks("good", 7), asks("poor", 7)]);
        let shows = Shows::of(&results, &plan).expect("two to compare");
        assert_eq!(
            shows.said,
            [
                "good and poor can't be told apart, because 2 answers could not be judged. Asking \
                 again may settle it.",
                "good and poor are compared on 6 of 7 questions, where both have an answer that \
                 could be judged.",
            ]
        );
    }

    #[test]
    fn models_with_no_question_in_common_are_not_compared() {
        let entries = [
            ("first", &[4, 5, 6, 7][..]),
            ("second", &[0, 1, 2, 3][..]),
            ("whole", &[][..]),
        ];
        let plan = beside(&EIGHT, entries.map(|(name, _)| asks(name, 8)).to_vec());
        let entries = entries
            .map(|(name, down)| LineupEntry::new(name, with_an_outage(&EIGHT, |_| true, down)));
        let results = LineupResults::of(entries).expect("they answered the same questions");
        let shows = Shows::of(&results, &plan).expect("three to compare");
        assert_eq!(
            shows.said[0],
            "first and second can't be compared: no question has an answer from both that could \
             be judged."
        );
        assert_eq!(
            shows.said[1],
            format!(
                "Between first and whole, this run shows no difference. Between second and whole, \
                 this run shows no difference. {NOT_EQUAL}"
            )
        );
        assert!(shows.said[2].starts_with("first and whole are compared on 4 of 8 questions"));
        assert_eq!(shows.said.len(), 3);
    }

    #[test]
    fn too_few_questions_show_nothing_whatever_came() {
        let models = [("good", 2), ("poor", 0)];
        let plan = beside(&["a", "b"], models.map(|(name, _)| asks(name, 2)).to_vec());
        let shows = Shows::of(&lineup(&["a", "b"], &models), &plan).expect("two to compare");
        let (nothing, remedy) = shows.nothing.expect("it says so");
        assert!(nothing.starts_with("2 questions can't show a difference between 2 models"));
        assert!(remedy.ends_with("Asking the same 2 more often does not help."));
        assert!(shows.said.is_empty());

        let alone = lineup(&["a", "b"], &[("good", 2)]);
        assert_eq!(Shows::of(&alone, &plan), None);
    }

    #[test]
    fn answers_that_could_not_be_judged_are_no_worse_model() {
        let down = with_an_outage(&["a", "b"], |_| true, &[1]);
        let results = LineupResults::of([
            LineupEntry::new("good", passed(&["a", "b"], 2)),
            LineupEntry::new("down", down),
        ])
        .expect("they answered the same questions");
        assert_eq!(
            not_judged(&results.finished[0], &asked(&asks("good", 2), Turn::Over)),
            None
        );
        // An outage lowers no share. It widens where the share may be.
        assert_eq!(share(&results.finished[0].summary), "100.0% (34% to 100%)");
        assert_eq!(share(&results.finished[1].summary), "100.0% (21% to 100%)");
        let plan = beside(&["a", "b"], vec![asks("good", 2), asks("down", 2)]);
        assert!(figures_note(&results, &plan).starts_with(
            "In brackets is where the share would most likely be with many more questions of \
                 the same kind."
        ));
        assert_eq!(
            headline(&EvalsView::default(), &plan, &over(results.clone())),
            ("Every model has a result.".to_owned(), true)
        );
        assert_eq!(
            not_judged(&results.finished[1], &asked(&asks("down", 2), Turn::Over)).as_deref(),
            Some("1 of 1 judged answer passed, 1 could not be judged.")
        );
    }

    /// A trial that ended with `result`.
    fn of(result: TrialResult) -> Trial {
        Trial {
            number: result.trial,
            result: Some(Arc::new(result)),
            ..Trial::default()
        }
    }

    /// Results in which nothing was sent for the last `unsent` questions, and
    /// the one before them failed at once.
    fn given_up_on(cases: &[&str], unsent: usize) -> CandidateResults {
        let sent = cases.len() - unsent;
        let down: Vec<usize> = (sent - 1..cases.len()).collect();
        let results = with_an_outage(cases, |_| true, &down);
        let mut all = serde_json::to_value(results).expect("results");
        for (at, case) in all["cases"]
            .as_array_mut()
            .expect("cases")
            .iter_mut()
            .enumerate()
        {
            let (is_judged, is_sent) = (at < sent - 1, at < sent);
            case["trials"][0]["duration_ms"] = json!(if is_judged { 4_000 } else { 0 });
            case["trials"][0]["not_sent"] = json!(!is_sent);
        }
        all["summary"]["not_sent"] = json!(unsent);
        let results = LineupResults::of([LineupEntry::new("down", read(all))]);
        let results = results.expect("one model");
        results.finished.into_iter().next().expect("it is there")
    }

    #[test]
    fn answers_that_were_not_sent_are_named_apart_and_make_no_model_fast() {
        let results = given_up_on(&EIGHT, 5);
        let asks = asks("down", 8);
        let mut asked = asked(&asks, Turn::Over);
        asked.questions = vec![Question {
            case: Arc::from("a"),
            trials: (1..=5).map(|number| of(not_sent(number))).collect(),
        }];
        assert_eq!(
            not_judged(&results, &asked).as_deref(),
            Some(
                "2 of 2 judged answers passed, 1 could not be judged and 5 were not sent. It is \
                 down. It still did not answer after 3 waits."
            )
        );
        let figures = Figures::of(&results, &asks, &asked, 2);
        assert_eq!(figures.took, "4.0s");

        let plan = beside(&EIGHT, vec![asks]);
        let results = LineupResults::of([LineupEntry::new(
            "down",
            with_an_outage(&EIGHT, |_| true, &[7]),
        )]);
        assert!(
            figures_note(&results.expect("one model"), &plan)
                .ends_with("is the middle one of those that could be judged.")
        );
    }

    #[test]
    fn the_costs_of_all_models_have_the_same_number_of_decimals() {
        let (large, small) = (away("large", 1, "a.test"), away("small", 1, "a.test"));
        let cost = |asks: &Asks, micros: u64| {
            let mut result = result(1, true, None);
            result.cost_microusd = Some(micros);
            let mut asked = asked(asks, Turn::Over);
            asked.questions = vec![Question {
                case: Arc::from("a"),
                trials: vec![of(result)],
            }];
            asked
        };
        let both = [cost(&large, 151_300), cost(&small, 15_000)];
        let results = given_up_on(&EIGHT, 5);
        let shown = |asked| Figures::of(&results, &large, asked, decimals(&both)).cost;
        assert_eq!(both.each_ref().map(shown), ["$0.1513", "$0.0150"]);
    }

    #[test]
    fn what_is_lacking_is_counted_for_each_reason() {
        let said = |untold, unsent| lacking(untold, unsent, answers);
        assert_eq!(said(2, 0), "2 answers could not be judged");
        assert_eq!(said(0, 1), "1 answer was not sent");
        assert_eq!(said(0, 3), "3 answers were not sent");
        assert_eq!(
            said(1, 3),
            "1 answer could not be judged and 3 were not sent"
        );
    }

    #[test]
    fn a_model_without_a_whole_result_is_apart_and_says_why() {
        let models = vec![asks("good", 2), asks("cut", 2)];
        let plan = beside(&["a", "b"], models);
        let results = lineup(&["a", "b"], &[("good", 2)]);
        let left = |done: usize, why: Value| {
            let mut all = serde_json::to_value(&results).expect("the line-up");
            all["not_finished"] = json!([{
                "name": "cut", "provider": {}, "done": done, "of": 2, "why": why,
            }]);
            over(serde_json::from_value(all).expect("the line-up"))
        };
        let said = |over: &Over, at: usize| {
            let asks = &plan.models()[at];
            unfinished(asks, &asked(asks, Turn::Over), over)
        };
        let stopped = left(1, json!({"kind": "stopped"}));
        assert_eq!(said(&stopped, 0), None);
        assert_eq!(
            said(&stopped, 1).as_deref(),
            Some("1 of 2 answers, then it was stopped. The other one never came.")
        );
        assert_eq!(cap_note(&stopped), None);
        let judged = left(2, json!({"kind": "nothing_judged", "why": "it is down"}));
        assert_eq!(
            said(&judged, 1).as_deref(),
            Some("None of its 2 answers could be judged. It is down.")
        );
        let came = |results: [TrialResult; 2]| {
            let cut = &plan.models()[1];
            let trials = results.into_iter().map(of);
            let question = Question {
                case: Arc::from("a"),
                trials: trials.collect(),
            };
            let asked = Asked {
                questions: vec![question],
                ..asked(cut, Turn::Over)
            };
            unfinished(cut, &asked, &judged).expect("it is not finished")
        };
        assert_eq!(
            came([not_sent(1), not_sent(2)]),
            "Nothing was sent to it. It is down."
        );
        assert_eq!(
            came([result(1, false, Some("provider")), not_sent(2)]),
            "None of its 2 answers could be judged, and 1 was not sent. It is down."
        );
        assert_eq!(
            headline(&EvalsView::default(), &plan, &judged),
            ("1 of 2 models answered every question.".to_owned(), true)
        );
        // Where it broke off, nothing says what came of any of them.
        let broke_off = Over {
            ending: Ending::BrokeOff,
            results: None,
            file: None,
            not_written: None,
        };
        assert_eq!(
            said(&broke_off, 0).as_deref(),
            Some("This was over before its first answer.")
        );
    }

    #[test]
    fn results_that_could_not_take_the_earlier_ones_place_are_both_kept() {
        let plan = beside(&["a"], vec![asks("good", 1), asks("fine", 1)]);
        let results = lineup(&["a"], &[("good", 1), ("fine", 1)]);
        let not_written = Over {
            file: Some(PathBuf::from("unfinished/lineup.json")),
            not_written: Some(Arc::from("the folder can't be written to")),
            ..over(results)
        };
        let said = sums(&EvalsView::default(), &plan, &not_written);
        assert!(said[1].contains("Both are kept"), "{}", said[1]);
        // It is said once, and not for each model again.
        let mut one = asked(&plan.models()[0], Turn::Over);
        one.not_written = Some(Arc::from("the folder can't be written to"));
        assert_eq!(not_kept(&EvalsView::default(), &one, &not_written), None);
    }

    #[test]
    fn a_comparison_that_was_not_kept_says_that_the_models_results_are() {
        let plan = beside(&["a"], vec![asks("good", 1), asks("fine", 1)]);
        let results = lineup(&["a"], &[("good", 1), ("fine", 1)]);
        let over = Over {
            not_written: Some(Arc::from("the disk is full")),
            ..over(results)
        };
        let mut there = asked(&plan.models()[0], Turn::Over);
        there.file = Some(PathBuf::from("good/results.json"));
        let mut missing = asked(&plan.models()[1], Turn::Over);
        missing.not_written = over.not_written.clone();
        let view = EvalsView {
            asked: Arc::from([there, missing.clone()]),
            ..EvalsView::default()
        };
        assert_eq!(
            sums(&view, &plan, &over)[1],
            "How they compare was not kept, only the results of single models: the disk is full."
        );
        let of_one = not_kept(&view, &missing, &over).expect("it is said");
        assert_eq!(of_one, "The results were not kept: the disk is full.");
        // Where nothing was kept, that is said once.
        let nothing = EvalsView::default();
        assert_eq!(
            sums(&nothing, &plan, &over)[1],
            "The results were not kept: the disk is full."
        );
        assert_eq!(not_kept(&nothing, &missing, &over), None);
    }

    #[test]
    fn an_effort_left_alone_is_called_by_what_decides_it() {
        let high = Some(ReasoningEffort::High);
        let job = AskedAs::Job(Arc::from("triage"));
        assert_eq!(level(None, None, &AskedAs::Chat), "the model's own");
        assert_eq!(level(None, high, &AskedAs::Chat), "the setup file's: high");
        assert_eq!(level(None, high, &job), "as the job has it");
        assert_eq!(level(high, None, &job), "high");
    }

    #[test]
    fn names_run_on_as_a_person_would_write_them() {
        let names = |names: &[&str]| {
            names
                .iter()
                .map(|&name| name.to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(subject(&names(&["a"])), "a");
        assert_eq!(subject(&names(&["a", "b", "c"])), "a, b and c");
        assert_eq!(
            subject(&names(&["a, effort high", "b"])),
            "a, effort high, and b"
        );
        assert_eq!(
            subject(&names(&["a", "b, effort low"])),
            "a and b, effort low,"
        );
    }
}
