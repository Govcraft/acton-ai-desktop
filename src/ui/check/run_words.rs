//! What the page says about running a turn again.

use std::path::Path;

use acton_ai::again::follow::{Batch, NotPlanned, Stage};
use acton_ai::again::{
    AgainErrorKind, Compared, Doubt, NeedsYes, NotOnRecord, PassRate, Run, RunEnding, RunPlan,
    Tally, ToolsRun, TurnAsked,
};
use acton_ai::approval::make_safe;
use acton_ai::case::{CheckFailure, Expect};
use acton_ai::providers::ProviderLocation;

use super::beside_words;
use super::words::many;
use crate::checks::draft::Judged;
use crate::models::Place;
use crate::trust::shown::one_line;
use crate::ui::format;

/// The most of an answer's first line that stands in its row.
pub const LINE_MAX: usize = 160;

/// What running it as it was asked answers.
pub const ABOUT: &str = "This asks the question again as this turn asked it, with the messages \
     and the prompt it was sent then, to see how steady the answer is.";

/// `3 runs`.
pub fn runs(number: usize) -> String {
    many(number, "run", "runs")
}

/// What the person asks for: `3 runs`, or `3 runs each way`.
pub fn how_often(number: usize, compare: bool) -> String {
    let each = if compare { " each way" } else { "" };
    format!("{}{each}", runs(number))
}

/// `once`, `3 times`.
pub fn times(number: usize) -> String {
    if number == 1 {
        "once".to_owned()
    } else {
        many(number, "time", "times")
    }
}

/// What the answers of the runs are held to. `None` where a line above is
/// no check yet, so nothing can be said to be held to it.
pub fn held_to(judged: &Judged) -> Option<String> {
    if judged.is_wrong() {
        return None;
    }
    Some(match judged.checks() {
        0 => "There is no check above, so the runs can only show how alike the answers begin."
            .to_owned(),
        1 => "Each answer is held to the check above, whether you kept it or not.".to_owned(),
        checks => {
            format!(
                "Each answer is held to the {checks} checks above, whether you kept them or not."
            )
        }
    })
}

/// Whom the runs ask, and how many at once.
pub fn asks(plan: &RunPlan) -> String {
    let whom = whom(&plan.model, &plan.provider, &plan.location);
    // Where two ways are compared, that is said of all of them.
    let at_once = if plan.compared.is_some() {
        None
    } else {
        at_once(plan)
    };
    let at_once = at_once.map_or_else(String::new, |at_once| format!(", {at_once}"));
    format!("{} of {whom}{at_once}.", runs(plan.times))
}

/// How many of the runs are made at once.
fn at_once(plan: &RunPlan) -> Option<String> {
    match plan.at_once {
        _ if plan.runs() == 1 => None,
        0 | 1 => Some("one after the other".to_owned()),
        more => Some(format!("{more} at once")),
    }
}

/// The same, as a line of its own.
pub fn in_all(plan: &RunPlan) -> Option<String> {
    at_once(plan).map(|at_once| format!("That is {} in all, {at_once}.", runs(plan.runs())))
}

/// A model, and where it answers.
pub fn whom(model: &str, provider: &str, location: &ProviderLocation) -> String {
    format!(
        "{} through {}, {}",
        make_safe(model),
        make_safe(provider),
        place(&Place::of(location)),
    )
}

pub fn place(place: &Place) -> String {
    match place {
        Place::Here => "on this machine".to_owned(),
        _ => format!("sent to {}", make_safe(&format::whereabouts(place))),
    }
}

/// What the turn itself asked, where the runs ask something else.
pub fn asked_before(plan: &RunPlan) -> Option<String> {
    let TurnAsked {
        provider,
        model,
        location,
        ..
    } = &plan.turn_asked;
    let same = model.as_ref() == Some(&plan.model) && location.as_ref() == Some(&plan.location);
    if same {
        return None;
    }
    let model = model
        .as_deref()
        .map_or_else(|| "a model its record does not name".to_owned(), make_safe);
    let provider = provider.as_deref().map_or_else(String::new, |provider| {
        format!(" through {}", make_safe(provider))
    });
    let location = location.as_ref().map_or_else(
        || "Its record does not say where that is.".to_owned(),
        |location| format!("It was {}.", went(&Place::of(location))),
    );
    Some(format!(
        "This turn was answered by {model}{provider}. {location}"
    ))
}

fn went(there: &Place) -> String {
    match there {
        Place::Here => "answered on this machine".to_owned(),
        _ => place(there),
    }
}

/// What the runs cost, as far as anything says.
pub fn cost(plan: &RunPlan) -> String {
    let turn = plan.priced.then_some(plan.turn_cost_microusd);
    costs(plan.times, turn, Place::of(&plan.location).is_here())
}

/// The same from the numbers. `turn` is what the turn cost, if that is
/// known, for a model that has a price.
pub(super) fn costs(times: usize, turn: Option<Option<u64>>, here: bool) -> String {
    match turn {
        Some(Some(turn)) => format!(
            "This turn cost {}, so {} cost about {}.",
            format::dollars(turn),
            runs(times),
            format::dollars(turn.saturating_mul(u64::try_from(times).unwrap_or(u64::MAX)))
        ),
        Some(None) => "What they cost can't be said: the model is paid for by use, and what this \
                       turn cost is not known."
            .to_owned(),
        None if here => {
            "The model has no price in your setup. It answers on this machine.".to_owned()
        }
        None => "What they cost can't be said: the model has no price in your setup.".to_owned(),
    }
}

/// What is left to spend.
pub fn left(plan: &RunPlan) -> Option<String> {
    plan.left_of_cap_microusd.map(|left| {
        format!(
            "{} is left of your spend cap, and the runs count toward it.",
            format::dollars(left)
        )
    })
}

/// Where their tools work and what they may do there.
pub fn tools(plan: &RunPlan, home: Option<&Path>) -> String {
    let folder = make_safe(&format::folder(&plan.workspace, home));
    let place = if plan.copies {
        format!("Each run works on a copy of {folder} of its own, so your files stay as they are.")
    } else {
        // Files are copied with git. A tool the list allows can still write.
        let stays = if plan.tools == ToolsRun::Allowlist {
            " What they change there stays changed."
        } else {
            ""
        };
        format!(
            "{folder} is not in a git repository, so it can't be copied, and the runs work in \
             the folder itself.{stays}"
        )
    };
    let rule = match plan.tools {
        ToolsRun::Unasked => {
            "Tools run without asking you, and the sandbox keeps what they write in the copy."
        }
        ToolsRun::Allowlist => {
            "The list of allowed tools decides what they may do. Nobody is asked."
        }
        ToolsRun::Refused => "A tool call that would change something is refused, as in this chat.",
        ToolsRun::Unproven => {
            "The sandbox was not shown to keep a command's writes in the copy, so a tool call \
             that would change something is refused."
        }
        ToolsRun::NoSandbox => {
            "There is no sandbox, so a tool call that would change something is refused."
        }
        _ => "What their tools may do is something this version of the app can't say.",
    };
    format!("{place} {rule}")
}

/// That a run can read what its answer is held to. `None` where it is held to
/// nothing.
pub fn finds_cases(plan: &RunPlan) -> Option<&'static str> {
    plan.expect.as_ref().map(|_| can_open_cases(plan.copies))
}

const fn can_open_cases(copies: bool) -> &'static str {
    if copies {
        "A run can open cases.jsonl, where the checks you kept are written down, unless git \
         ignores that file."
    } else {
        "A run can open cases.jsonl, where the checks you kept are written down."
    }
}

/// Why the runs can differ from the turn, whatever the model does.
pub fn differs(plan: &RunPlan) -> Vec<String> {
    let names = |tools: &[String]| {
        let names: Vec<_> = tools.iter().map(|name| make_safe(name)).collect();
        names.join(", ")
    };
    let some = |is_so: bool, said: String| is_so.then_some(said);
    let missing = plan.not_on_record.iter().map(|what| {
        match what {
            NotOnRecord::SystemPrompt => {
                "The turn's record does not hold the system prompt, so the runs go without one."
            }
            NotOnRecord::ModelSettings => {
                "The record does not hold the model's settings, so the runs use those of your \
                 setup."
            }
            NotOnRecord::ToolRounds => {
                "The record does not say how often the model could call tools, so the runs use \
                 the limit of your setup."
            }
            _ => "Something the turn was sent is not on record, so the runs may differ from it.",
        }
        .to_owned()
    });
    [
        some(
            !plan.skills.is_empty(),
            format!(
                "The model read a skill for this turn, and the runs can't: {}.{}",
                names(&plan.skills),
                if plan.compared.is_some() {
                    " So this does not show what a change to it does."
                } else {
                    ""
                }
            ),
        ),
        some(
            !plan.live_tools.is_empty(),
            format!(
                "The runs don't have the tools whose answers change from day to day: {}.",
                names(&plan.live_tools)
            ),
        ),
        some(
            !plan.left_out.is_empty(),
            format!(
                "They don't have these tools the turn called either: {}.",
                names(&plan.left_out)
            ),
        ),
        some(
            plan.images > 0,
            format!(
                "The turn was sent {}, which the runs are not.",
                many(plan.images, "picture", "pictures")
            ),
        ),
        some(
            plan.credential_replaced,
            "A password or key in the prompt was taken out of the record, so the runs are sent \
             what stands in its place."
                .to_owned(),
        ),
    ]
    .into_iter()
    .flatten()
    .chain(missing)
    .collect()
}

/// A reason to say yes, as a line of its own.
pub fn reason(why: NeedsYes) -> String {
    sentence(&why.to_string())
}

/// `text` with a capital at its start and a full stop at its end.
pub fn sentence(text: &str) -> String {
    let text = make_safe(text);
    let mut rest = text.chars();
    let first = rest.next().map(char::to_uppercase);
    let stop = if text.ends_with('.') { "" } else { "." };
    first
        .into_iter()
        .flatten()
        .chain(rest)
        .chain(stop.chars())
        .collect()
}

/// `text` as it goes on after a colon.
fn starts_small(text: &str) -> String {
    let mut rest = text.chars();
    let first = rest.next().map(char::to_lowercase);
    first.into_iter().flatten().chain(rest).collect()
}

/// The button that starts them. It says where that can cost money.
pub fn start(plan: &RunPlan) -> String {
    let here = Place::of(&plan.location).is_here();
    let asks = !plan.needs_yes.is_empty();
    starts(&times(plan.times), asks, spends(plan), here)
}

/// Whether the plan is known to cost money.
pub(super) fn spends(plan: &RunPlan) -> bool {
    plan.priced || plan.needs_yes.contains(&NeedsYes::Cost)
}

pub(super) fn starts(times: &str, asks: bool, spends: bool, here: bool) -> String {
    let yes = if asks { "Yes, run it" } else { "Run it" };
    format!("{yes} {times}{}", money(spends, here))
}

/// What a button adds that has a model asked. `spends` says that this is
/// known to cost money, and `here` that the model is on this machine.
pub const fn money(spends: bool, here: bool) -> &'static str {
    match (spends, here) {
        (true, _) => " (this spends money)",
        (false, true) => "",
        (false, false) => " (this can spend money)",
    }
}

/// That there is no plan, and why.
pub fn not_planned(why: &NotPlanned, home: Option<&Path>) -> String {
    let why = match why {
        NotPlanned::Because(AgainErrorKind::NothingDiffers) => {
            return "There is nothing to compare: the chat is set as it was for this turn. You \
                    can run it as it was asked."
                .to_owned();
        }
        NotPlanned::Because(AgainErrorKind::SetupChanged) => {
            return "The chat is set differently since you looked. Look again to see what it \
                    would do now."
                .to_owned();
        }
        NotPlanned::Because(AgainErrorKind::FilesWait { files }) => {
            let files: Vec<_> = files
                .iter()
                .map(|file| make_safe(&format::folder(file, home)))
                .collect();
            return format!(
                "The chat has yet to hear from you whether to use {}. Answer that in the chat \
                 first, then look again.",
                files.join(" and ")
            );
        }
        NotPlanned::Because(why) => why.to_string(),
        NotPlanned::NotSaid(why) => why.to_string(),
        NotPlanned::Unheard(why) => why.to_string(),
        _ => "the app does not know why".to_owned(),
    };
    format!("It can't be run again now: {}.", make_safe(&why))
}

/// How far the runs are, while they are out. `None` once they are over.
pub fn progress(batch: &Batch) -> Option<String> {
    let done = format!("{} of {} done", batch.runs.len(), runs(batch.plan.runs()));
    match batch.stage {
        Stage::Out => Some(format!("{done}.")),
        Stage::Stopping => Some(format!("{done}. The rest are being stopped.")),
        _ => None,
    }
}

/// What came of all of them. The flag says that something went wrong.
pub fn headline(batch: &Batch) -> (String, bool) {
    let over = match &batch.stage {
        Stage::Out | Stage::Stopping => {
            return (progress(batch).unwrap_or_default(), false);
        }
        Stage::Over(over) => over,
        _ => {
            return (
                "Nobody heard how these runs ended. What came in before that is below.".to_owned(),
                true,
            );
        }
    };
    let tally = over.tally();
    let has_checks = batch.plan.expect.is_some();
    if batch.plan.compared.is_some() && tally.answered > 0 {
        return beside_words::headline(over.rate, over.rate_now, over.change, has_checks);
    }
    if let Some(rate) = over.rate {
        let said = format!("{} of {} passed.", rate.passed, runs(rate.of));
        return (said, rate.passed < rate.of);
    }
    match tally.answered {
        // The person did that, so it is no news to them.
        0 if tally.broke == 0 => ("The runs were stopped.".to_owned(), false),
        0 => ("No run answered.".to_owned(), true),
        // Every answer was cut off, or there would be a rate.
        _ if has_checks => ("No run gave a whole answer.".to_owned(), true),
        1 => ("1 run answered.".to_owned(), false),
        answered => (
            format!(
                "{} of {} began the same way.",
                tally.began_alike,
                many(answered, "answer", "answers")
            ),
            false,
        ),
    }
}

/// How little a few runs prove.
pub fn doubt(rate: &PassRate) -> String {
    let percent = |part: f64| format!("{:.0}%", part * 100.0);
    match rate.doubt {
        Doubt::AsLowAs(low) => format!(
            "That is no promise: with {}, one that comes out right only {} of the time can still \
             look like this.",
            runs(rate.of),
            percent(low)
        ),
        Doubt::AsHighAs(high) => format!(
            "That is no proof that it never does: with {}, one that comes out right {} of the \
             time can still look like this.",
            runs(rate.of),
            percent(high)
        ),
        Doubt::StandardError(error) => format!(
            "That is {}, give or take about {:.0} points. More runs would say it better.",
            percent(rate.rate),
            error * 100.0
        ),
        _ => "A few runs say little.".to_owned(),
    }
}

/// The runs that count for nothing, and why.
pub fn left_aside(tally: &Tally) -> Option<String> {
    let broke = (tally.broke > 0).then(|| {
        let ran = many(tally.broke, "run did not finish", "runs did not finish");
        format!("{ran}, and an answer that never came is not a wrong one.")
    });
    // Where none ended before that, the headline says so.
    let some_ended = tally.answered + tally.broke > 0;
    let stopped = (tally.stopped > 0 && some_ended).then(|| {
        format!(
            "{}.",
            many(tally.stopped, "run was stopped", "runs were stopped")
        )
    });
    let said: Vec<_> = broke.into_iter().chain(stopped).collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// The answers that had no room to end. Where there were checks, none of
/// them is in the rate.
pub fn cut_off(tally: &Tally, has_checks: bool) -> Option<String> {
    let (were, they) = match tally.cut_off {
        0 => return None,
        1 => ("1 answer was".to_owned(), "it"),
        more => (format!("{more} answers were"), "they"),
    };
    let so = if has_checks {
        format!(" and did not count, because {they} can miss a check for want of room")
    } else {
        String::new()
    };
    Some(format!(
        "{were} cut off at the token limit (max_tokens){so}."
    ))
}

/// What the runs of a tally took. Those of a set as the chat is set now were
/// priced by another provider than the rest, which is what `now` is for.
pub fn took(tally: &Tally, plan: &RunPlan, now: Option<&Compared>) -> Option<String> {
    let (priced, location) = now.map_or((plan.priced, &plan.location), |now| {
        (now.priced, &now.location)
    });
    used(tally, !priced && Place::of(location).is_here())
}

/// The same. A model that is `free` has no cost to miss.
fn used(tally: &Tally, free: bool) -> Option<String> {
    let usage = &tally.usage;
    if usage.is_empty() {
        return None;
    }
    // What a provider did not report was used all the same.
    let least = if tally.unreported > 0 {
        "at least "
    } else {
        ""
    };
    let sent = usage.input_tokens + usage.cache_read_tokens + usage.cache_creation_tokens;
    let cost = match tally.cost_microusd {
        Some(cost) => format!(" That cost {least}{}.", format::dollars(cost)),
        None if free => String::new(),
        None => " What that cost is not known.".to_owned(),
    };
    Some(format!(
        "The runs sent {least}{} tokens and got {least}{} back.{cost}",
        format::count(sent),
        format::count(usage.output_tokens)
    ))
}

/// How a run went, in a word or two beside its number.
pub const fn ended(ending: &RunEnding) -> &'static str {
    match ending {
        RunEnding::Answered => "Answered",
        RunEnding::Passed => "Passed",
        RunEnding::Failed(_) => "Missed",
        RunEnding::Broke { .. } => "Did not finish",
        RunEnding::Stopped => "Stopped",
        _ => "Ended",
    }
}

/// How the turn itself stands to the checks its runs were held to.
pub fn stood(expect: Option<&Expect>, failures: &[CheckFailure]) -> &'static str {
    match (expect, failures.is_empty()) {
        (None, _) => "Answered",
        (Some(_), true) => "Passed",
        (Some(_), false) => "Missed",
    }
}

/// How long a run took and what it cost.
pub fn figures(run: &Run) -> Option<String> {
    if matches!(run.ending, RunEnding::Stopped) {
        return None;
    }
    let least = if run.unreported { "at least " } else { "" };
    let took = format::took(run.took);
    let cost = run
        .cost_microusd
        .map(|cost| format!("{least}{}", format::dollars(cost)));
    let cut_off = run.cut_off.then(|| "cut off at the token limit".to_owned());
    let said: Vec<_> = [Some(took), cost, cut_off].into_iter().flatten().collect();
    Some(said.join(" · "))
}

/// The line under a run's name: what it missed, why it broke, or how its
/// answer begins.
pub fn beneath(ending: &RunEnding, answer: Option<&str>) -> Option<String> {
    match ending {
        RunEnding::Failed(failures) => missed(failures),
        RunEnding::Broke { why } => Some(sentence(&one_line(why, LINE_MAX))),
        RunEnding::Stopped => None,
        _ => begins(answer?),
    }
}

/// What an answer misses.
pub fn missed(failures: &[CheckFailure]) -> Option<String> {
    let first = failures.first()?;
    let first = sentence(&one_line(&first.to_string(), LINE_MAX));
    let more = failures.len() - 1;
    Some(if more == 0 {
        first
    } else {
        format!("{first} And {more} more.")
    })
}

/// The first line of an answer that holds anything.
pub fn begins(answer: &str) -> Option<String> {
    let line = answer
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    Some(one_line(line, LINE_MAX))
}

/// The tools a run called, in order.
pub fn called(run: &Run) -> Option<String> {
    let names: Vec<_> = run.tool_calls.iter().map(|name| make_safe(name)).collect();
    (!names.is_empty()).then(|| format!("Tools it called: {}", names.join(", ")))
}

/// That records of older runs had to go.
pub fn removed(records: usize) -> Option<String> {
    (records > 0).then(|| {
        format!(
            "{} removed to make room.",
            many(
                records,
                "record of an older run was",
                "records of older runs were"
            )
        )
    })
}

/// The line over the message box: how far the runs are, or what they came
/// to.
pub fn over_the_box(batch: &Batch, number: Option<usize>) -> String {
    let turn = number.map_or_else(|| "A turn".to_owned(), |number| format!("Turn {number}"));
    let (says, _) = headline(batch);
    let tense = if batch.is_out() { "is being" } else { "was" };
    format!("{turn} {tense} run again: {}", starts_small(&says))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cost_is_said_or_said_to_be_unknown() {
        let known = costs(3, Some(Some(20_000)), false);
        assert_eq!(known, "This turn cost $0.02, so 3 runs cost about $0.06.");
        assert!(costs(3, Some(None), false).starts_with("What they cost can't be said"));
        assert!(costs(3, None, false).starts_with("What they cost can't be said"));
        assert!(costs(3, None, true).ends_with("on this machine."));
    }

    #[test]
    fn the_button_that_starts_them_says_where_it_spends_money() {
        assert_eq!(starts("once", false, false, true), "Run it once");
        assert_eq!(
            starts("3 times", true, true, false),
            "Yes, run it 3 times (this spends money)"
        );
        assert_eq!(
            starts("3 times", false, false, false),
            "Run it 3 times (this can spend money)"
        );
    }

    #[test]
    fn a_few_runs_are_not_said_to_prove_anything() {
        let says = |passed, of| PassRate::of(passed, of).map(|rate| doubt(&rate));
        let all = says(3, 3).unwrap_or_default();
        assert!(all.starts_with("That is no promise: with 3 runs"), "{all}");
        let none = says(0, 3).unwrap_or_default();
        assert!(none.starts_with("That is no proof"), "{none}");
        let some = says(2, 3).unwrap_or_default();
        assert!(some.starts_with("That is 67%, give or take"), "{some}");
    }

    #[test]
    fn a_run_says_what_it_missed_or_how_it_begins() {
        let missing = CheckFailure::Missing("Three".to_owned());
        let failed = RunEnding::Failed(vec![missing.clone(), CheckFailure::NotJson]);
        assert_eq!(
            beneath(&failed, Some("Four.")).as_deref(),
            Some("The answer does not contain \"Three\". And 1 more.")
        );
        assert_eq!(
            missed(&[missing]).as_deref(),
            Some("The answer does not contain \"Three\".")
        );
        assert_eq!(
            beneath(&RunEnding::Passed, Some("\n  Three.\nOr so.")).as_deref(),
            Some("Three.")
        );
        assert_eq!(beneath(&RunEnding::Answered, Some(" \n")), None);
        assert_eq!(beneath(&RunEnding::Stopped, None), None);
        let broke = RunEnding::Broke {
            why: "the provider went away".to_owned(),
        };
        assert_eq!(
            beneath(&broke, None).as_deref(),
            Some("The provider went away.")
        );
    }

    #[test]
    fn a_run_that_did_not_finish_is_not_called_a_wrong_one() {
        let mut tally = Tally::default();
        assert_eq!(left_aside(&tally), None);
        assert_eq!(used(&tally, false), None);
        tally.stopped = 3;
        assert_eq!(left_aside(&tally), None);
        assert_eq!(starts_small("No run answered."), "no run answered.");
        tally.broke = 1;
        tally.stopped = 2;
        assert_eq!(
            left_aside(&tally).as_deref(),
            Some(
                "1 run did not finish, and an answer that never came is not a wrong one. \
                 2 runs were stopped."
            )
        );
    }

    #[test]
    fn a_sentence_has_one_full_stop() {
        assert_eq!(sentence("it costs money"), "It costs money.");
        assert_eq!(sentence("It does."), "It does.");
        assert_eq!(sentence(""), ".");
    }

    #[test]
    fn what_was_used_is_a_least_where_a_run_did_not_say() {
        let mut tally = Tally::default();
        tally.cost_microusd = Some(20_000);
        assert_eq!(used(&tally, false), None);
        tally.usage.input_tokens = 300;
        tally.usage.output_tokens = 20;
        assert_eq!(
            used(&tally, false).as_deref(),
            Some("The runs sent 300 tokens and got 20 back. That cost $0.02.")
        );
        tally.unreported = 1;
        assert_eq!(
            used(&tally, false).as_deref(),
            Some(
                "The runs sent at least 300 tokens and got at least 20 back. That cost at least \
                 $0.02."
            )
        );
    }

    #[test]
    fn an_answer_that_was_cut_off_is_named_with_what_that_means() {
        let mut tally = Tally::default();
        assert_eq!(cut_off(&tally, true), None);
        tally.cut_off = 1;
        let says = |tally: &Tally, has_checks| cut_off(tally, has_checks).unwrap_or_default();
        assert_eq!(
            says(&tally, true),
            "1 answer was cut off at the token limit (max_tokens) and did not count, because it \
             can miss a check for want of room."
        );
        assert!(says(&tally, false).ends_with("(max_tokens)."));
        tally.cut_off = 2;
        assert!(says(&tally, true).contains("and did not count, because they can miss"));
    }

    #[test]
    fn a_plan_that_was_refused_says_what_to_do_instead() {
        let says = |why| not_planned(&why, None);
        let nothing = says(NotPlanned::Because(AgainErrorKind::NothingDiffers));
        assert!(
            nothing.ends_with("You can run it as it was asked."),
            "{nothing}"
        );
        let unheard = says(NotPlanned::Unheard("the chat is busy".into()));
        assert_eq!(unheard, "It can't be run again now: the chat is busy.");
    }
}
