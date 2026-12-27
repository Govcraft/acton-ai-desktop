//! What the page says about running a turn again.

use std::path::Path;

use acton_ai::again::{
    Doubt, NeedsYes, NotOnRecord, PassRate, Run, RunEnding, RunPlan, Tally, ToolsRun, TurnAsked,
};
use acton_ai::approval::make_safe;
use acton_ai::case::{CheckFailure, Expect};

use super::words::many;
use crate::chat::{Batch, Stage};
use crate::checks::draft::Judged;
use crate::checks::runs::NotPlanned;
use crate::models::Place;
use crate::trust::shown::one_line;
use crate::ui::format;

/// The most of an answer's first line that stands in its row.
const LINE_MAX: usize = 160;

/// What the runs answer, and how to ask the other question.
pub const ABOUT: &str = "This asks the question again as this turn asked it, with the messages \
     and the prompt it was sent then, to see how steady the answer is. To see what the chat would \
     answer as it is set now, keep the question above and run it with the acton-ai command.";

/// `3 runs`.
pub fn runs(number: usize) -> String {
    many(number, "run", "runs")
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
    let at_once = match plan.at_once {
        _ if plan.times == 1 => String::new(),
        0 | 1 => ", one after the other".to_owned(),
        more => format!(", {more} at once"),
    };
    format!(
        "{} of {} through {}, {}{at_once}.",
        runs(plan.times),
        make_safe(&plan.model),
        make_safe(&plan.provider),
        place(&Place::of(&plan.location)),
    )
}

fn place(place: &Place) -> String {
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
fn costs(times: usize, turn: Option<Option<u64>>, here: bool) -> String {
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
fn sentence(text: &str) -> String {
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
    let spends = plan.priced || plan.needs_yes.contains(&NeedsYes::Cost);
    let here = Place::of(&plan.location).is_here();
    starts(plan.times, !plan.needs_yes.is_empty(), spends, here)
}

fn starts(number: usize, asks: bool, spends: bool, here: bool) -> String {
    let yes = if asks { "Yes, run it" } else { "Run it" };
    let money = match (spends, here) {
        (true, _) => " (this spends money)",
        (false, true) => "",
        (false, false) => " (this can spend money)",
    };
    format!("{yes} {}{money}", times(number))
}

/// That there is no plan, and why.
pub fn not_planned(why: &NotPlanned) -> String {
    let why = match why {
        NotPlanned::Because(why) => why.to_string(),
        NotPlanned::Unheard(why) => why.to_string(),
    };
    format!("It can't be run again now: {}.", make_safe(&why))
}

/// How far the runs are, while they are out. `None` once they are over.
pub fn progress(batch: &Batch) -> Option<String> {
    let done = format!("{} of {} done", batch.runs.len(), runs(batch.plan.times));
    match batch.stage {
        Stage::Out => Some(format!("{done}.")),
        Stage::Stopping => Some(format!("{done}. The rest are being stopped.")),
        Stage::Over(_) | Stage::Lost => None,
    }
}

/// What came of all of them. The flag says that something went wrong.
pub fn headline(batch: &Batch) -> (String, bool) {
    let over = match &batch.stage {
        Stage::Out | Stage::Stopping => {
            return (progress(batch).unwrap_or_default(), false);
        }
        Stage::Lost => {
            return (
                "Nobody heard how these runs ended. What came in before that is below.".to_owned(),
                true,
            );
        }
        Stage::Over(over) => over,
    };
    if let Some(rate) = over.rate {
        let said = format!("{} of {} passed.", rate.passed, runs(rate.of));
        return (said, rate.passed < rate.of);
    }
    match over.tally.answered {
        // The person did that, so it is no news to them.
        0 if over.tally.broke == 0 => ("The runs were stopped.".to_owned(), false),
        0 => ("No run answered.".to_owned(), true),
        1 => ("1 run answered.".to_owned(), false),
        answered => (
            format!(
                "{} of {} began the same way.",
                over.tally.began_alike,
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

/// What the runs took.
pub fn took(tally: &Tally, plan: &RunPlan) -> Option<String> {
    let free = !plan.priced && Place::of(&plan.location).is_here();
    used(tally, free)
}

/// The same. A model that is `free` has no cost to miss.
fn used(tally: &Tally, free: bool) -> Option<String> {
    let usage = &tally.usage;
    if tally.answered == 0 || usage.is_empty() {
        return None;
    }
    let sent = usage.input_tokens + usage.cache_read_tokens + usage.cache_creation_tokens;
    let cost = match tally.cost_microusd {
        Some(cost) => format!(" That cost {}.", format::dollars(cost)),
        None if free => String::new(),
        None => " What that cost is not known.".to_owned(),
    };
    Some(format!(
        "The runs that answered sent {} tokens and got {} back.{cost}",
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
    let took = format::took(run.took);
    Some(match run.cost_microusd {
        Some(cost) => format!("{took} · {}", format::dollars(cost)),
        None => took,
    })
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
        assert_eq!(starts(1, false, false, true), "Run it once");
        assert_eq!(
            starts(3, true, true, false),
            "Yes, run it 3 times (this spends money)"
        );
        assert_eq!(
            starts(3, false, false, false),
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
}
