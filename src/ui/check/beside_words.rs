//! What the page says about running a turn in two ways: as it was asked, and
//! as the chat is set now.

use std::collections::HashMap;

use acton_ai::again::{
    Compared as Beside, Difference, PromptChange, PromptFrom, RateChange, Run, RunEnding, RunPlan,
    RunSet,
};
use acton_ai::approval::make_safe;

use super::run_words::{self as runs_say, LINE_MAX};
use super::words::many;
use crate::checks::compared::{Compared, Side};
use crate::models::Place;
use crate::trust::shown::one_line;
use crate::ui::format;

/// Over what is of the runs that are sent the turn as it was.
pub const AS_ASKED: &str = "AS IT WAS ASKED";

/// Over what is of the runs that are sent it as the chat is set now.
pub const AS_SET: &str = "AS THE CHAT IS SET NOW";

/// What running it both ways answers.
pub const ABOUT: &str = "This asks the question both ways: as this turn asked it, and with the \
     model, the prompt and the settings the chat has now. It shows whether what you changed since \
     then gives better answers.";

/// What the runs as set now are not sent, whatever changed.
pub const LATER_FACTS: &str = "A fact that was saved after the chat was opened is not in its \
     prompt, so the runs don't have it.";

/// The heading over the runs of a set.
pub const fn way(set: RunSet) -> &'static str {
    match set {
        RunSet::Now => AS_SET,
        _ => AS_ASKED,
    }
}

/// Whom the runs as set now ask.
pub fn asks(plan: &RunPlan, beside: &Beside) -> String {
    let whom = runs_say::whom(&beside.model, &beside.provider, &beside.location);
    format!("{} of {whom}.", runs_say::runs(plan.times))
}

/// What the runs as set now cost, as far as anything says.
pub fn cost(plan: &RunPlan, beside: &Beside) -> String {
    let here = Place::of(&beside.location).is_here();
    costs(
        plan.times,
        beside.priced.then_some(beside.cost_microusd),
        here,
    )
}

/// The same from the numbers. `one` is what one run is thought to cost, if
/// that is known, for a model that has a price.
fn costs(times: usize, one: Option<Option<u64>>, here: bool) -> String {
    match one {
        Some(Some(one)) => format!(
            "With as many tokens as this turn used, {} cost about {}.",
            runs_say::runs(times),
            format::dollars(all_of(one, times))
        ),
        other => runs_say::costs(times, other, here),
    }
}

fn all_of(one: u64, times: usize) -> u64 {
    one.saturating_mul(u64::try_from(times).unwrap_or(u64::MAX))
}

/// What both sets cost together, where that is known of each.
pub fn together(plan: &RunPlan, beside: &Beside) -> Option<String> {
    let turn = plan.turn_cost_microusd.filter(|_| plan.priced)?;
    let now = beside.cost_microusd.filter(|_| beside.priced)?;
    let all = all_of(turn, plan.times).saturating_add(all_of(now, plan.times));
    Some(format!(
        "All {} cost about {}.",
        runs_say::runs(plan.runs()),
        format::dollars(all)
    ))
}

/// That the runs as set now can take longer.
pub fn takes_longer(beside: &Beside) -> Option<&'static str> {
    beside.raises_effort().then_some(
        "The model now reasons with more effort than for this turn, so those runs can take much \
         longer and use more tokens.",
    )
}

/// One thing that differs between the two, in a line.
pub fn difference(difference: &Difference) -> String {
    let then = |what: &str, from: &str, to: &str| {
        format!("{what}: {} then, {} now.", make_safe(from), make_safe(to))
    };
    match difference {
        Difference::Provider { from, to } => then("Provider", from, to),
        Difference::Model { from, to } => then("Model", from, to),
        Difference::Prompt(change) => prompt(change.part, &change.from, &change.to),
        Difference::Setting { name, from, to } => {
            let value = |value: &Option<String>| {
                value
                    .as_deref()
                    .map_or_else(|| "not set".to_owned(), |value| one_line(value, LINE_MAX))
            };
            then(&setting(name), &value(from), &value(to))
        }
        Difference::ToolRounds { from, to } => then(
            "The most tool rounds in an answer",
            &from.to_string(),
            &to.to_string(),
        ),
        _ => "Something this version of the app has no name for.".to_owned(),
    }
}

/// What the runs of the question as it was asked read otherwise than the turn
/// did. Only what a model is sent can be as it was: the files are those of
/// today.
pub fn reads_of_today(differs: &[Difference]) -> Option<&'static str> {
    differs.iter().find_map(|difference| match difference {
        Difference::Prompt(change) => file_of_today(change.part),
        _ => None,
    })
}

/// The same for one part of the prompt that is not what it was.
fn file_of_today(part: PromptFrom) -> Option<&'static str> {
    (part == PromptFrom::Instructions).then_some(
        "The question as it was asked goes out with the instruction files as they were then. A \
         run that opens AGENTS.md itself finds it as it is now.",
    )
}

/// A setting by the name the window has for it, or by its name in the setup
/// file.
fn setting(name: &str) -> String {
    match name {
        "reasoning_effort" => "Effort".to_owned(),
        "temperature" => "Temperature".to_owned(),
        "max_tokens" => "The most tokens in an answer".to_owned(),
        other => make_safe(other),
    }
}

/// A part of the prompt that was `from` for the turn and is `to` now.
fn prompt(part: PromptFrom, from: &str, to: &str) -> String {
    if part == PromptFrom::Date {
        return match (day(from), day(to)) {
            (Some(from), Some(to)) => {
                format!("Date: {} then, {} now.", make_safe(from), make_safe(to))
            }
            _ => "The line with the day's date.".to_owned(),
        };
    }
    let name = match part {
        PromptFrom::Prompt => "The chat's own prompt",
        PromptFrom::Instructions => "The text of the instruction files",
        PromptFrom::Memory => "The list of saved facts",
        _ => "A part of the prompt",
    };
    let became = match (from.is_empty(), to.is_empty()) {
        (true, false) => "was not sent then and is now",
        (false, true) => "was sent then and is not now",
        _ => "is another one now",
    };
    format!("{name} {became}.")
}

/// The day in the line that tells the model the date.
fn day(line: &str) -> Option<&str> {
    let line = line.strip_prefix("Today's date is ")?;
    line.split_once(". ")
        .map(|(day, _)| day)
        .or_else(|| line.strip_suffix('.'))
}

/// The texts of a change that are worth reading: what the line above them
/// does not say already.
pub fn texts(difference: &Difference) -> Option<&PromptChange> {
    match difference {
        Difference::Prompt(change) if change.part != PromptFrom::Date => Some(change),
        _ => None,
    }
}

/// The button that starts both sets.
pub fn start(plan: &RunPlan, beside: &Beside) -> String {
    let is_here = |location| Place::of(location).is_here();
    runs_say::starts(
        &format!("{} each way", runs_say::times(plan.times)),
        !plan.needs_yes.is_empty(),
        runs_say::spends(plan) || beside.priced,
        is_here(&plan.location) && is_here(&beside.location),
    )
}

/// What the two sets say beside each other. The flag says that the chat as
/// it is set now does worse, or that nothing can be said.
pub fn headline(compared: &Compared, has_checks: bool) -> (String, bool) {
    let Some(change) = &compared.change else {
        if !has_checks {
            let said = "There was no check to hold the answers to, so read and compare them.";
            return (said.to_owned(), false);
        }
        let which = match (&compared.recorded.rate, &compared.now.rate) {
            (None, None) => "no run",
            (None, _) => "no run as it was asked",
            _ => "no run as the chat is set now",
        };
        return (
            format!("There is nothing to compare: {which} gave a whole answer."),
            true,
        );
    };
    let said = match (change.is_shown(), change.change > 0.0) {
        (false, _) => "These runs show no difference.",
        (true, true) => "It passes more often as the chat is set now.",
        (true, false) => "It passes less often as the chat is set now.",
    };
    (said.to_owned(), change.is_shown() && change.change < 0.0)
}

/// How far the two rates are apart, and how far that can be trusted.
pub fn apart(change: &RateChange) -> String {
    let found = points(change.change).map_or_else(
        || "The two passed equally often.".to_owned(),
        |points| format!("The two are {points} apart."),
    );
    format!(
        "{found} With so few runs, the true difference can be anything from {} to {}.",
        better_or_worse(change.low),
        better_or_worse(change.high)
    )
}

/// A part of one in points of a hundred, whichever way it goes. `None` where
/// that rounds to nothing.
fn points(part: f64) -> Option<String> {
    let size = format!("{:.0}", (part * 100.0).abs());
    match size.as_str() {
        "0" => None,
        "1" => Some("1 point".to_owned()),
        size => Some(format!("{size} points")),
    }
}

fn better_or_worse(part: f64) -> String {
    let way = if part < 0.0 { "worse" } else { "better" };
    points(part).map_or_else(|| "none".to_owned(), |points| format!("{points} {way}"))
}

/// What the runs of one set come to.
pub fn side(side: &Side, runs: &[&Run]) -> String {
    let answered = side.tally.answered;
    if let Some(rate) = side.rate {
        return format!("{} of {} passed", rate.passed, rate.of);
    }
    let checked = |run: &&Run| !matches!(run.ending, RunEnding::Answered);
    match (answered, alike(runs)) {
        (0, _) => "No answer".to_owned(),
        // There were checks, and every answer was cut off.
        _ if runs.iter().any(|run| run.cut_off && checked(run)) => "No whole answer".to_owned(),
        (1, Some((line, _))) => format!("It began: {line}"),
        (_, Some((_, 1))) => format!("{answered} answers, and no two began the same way"),
        (_, Some((line, alike))) => format!("{alike} of {answered} began: {line}"),
        (_, None) => many(answered, "empty answer", "empty answers"),
    }
}

/// The first line that most answers share, and how many do. The first one
/// of those that are as many.
fn alike(runs: &[&Run]) -> Option<(String, usize)> {
    let mut found: HashMap<&str, usize> = HashMap::new();
    let lines: Vec<&str> = runs.iter().filter_map(|run| run.first_line()).collect();
    for line in &lines {
        *found.entry(line).or_default() += 1;
    }
    let most = found.values().copied().max()?;
    let line = lines.into_iter().find(|line| found[line] == most)?;
    Some((one_line(line, LINE_MAX), most))
}

#[cfg(test)]
mod tests {
    use acton_ai::again::{PassRate, Tally};
    use acton_ai::case::CheckFailure;

    use super::*;

    fn side_of(passed: usize, of: usize) -> Side {
        let mut tally = Tally::default();
        tally.answered = of;
        Side {
            rate: PassRate::of(passed, of),
            tally,
        }
    }

    fn compared(before: (usize, usize), after: (usize, usize)) -> Compared {
        let (recorded, now) = (side_of(before.0, before.1), side_of(after.0, after.1));
        let rates = recorded.rate.zip(now.rate);
        Compared {
            change: rates.map(|(before, after)| RateChange::between(before, after)),
            recorded,
            now,
        }
    }

    #[test]
    fn a_difference_is_named_only_when_the_runs_show_one() {
        let says = |before, after| headline(&compared(before, after), true);
        let (said, is_bad) = says((0, 10), (10, 10));
        assert_eq!(said, "It passes more often as the chat is set now.");
        assert!(!is_bad);
        let (said, is_bad) = says((10, 10), (0, 10));
        assert_eq!(said, "It passes less often as the chat is set now.");
        assert!(is_bad);
        let (said, is_bad) = says((1, 3), (2, 3));
        assert_eq!(said, "These runs show no difference.");
        assert!(!is_bad);
    }

    #[test]
    fn a_way_without_a_whole_answer_leaves_nothing_to_compare() {
        let says = |before, after| headline(&compared(before, after), true).0;
        assert!(says((0, 0), (1, 2)).ends_with("no run as it was asked gave a whole answer."));
        assert!(
            says((1, 2), (0, 0)).ends_with("no run as the chat is set now gave a whole answer.")
        );
        assert!(says((0, 0), (0, 0)).ends_with(": no run gave a whole answer."));
        let unchecked = headline(&compared((0, 0), (0, 0)), false);
        assert!(unchecked.0.starts_with("There was no check"));
        assert!(!unchecked.1);
    }

    #[test]
    fn how_far_the_rates_are_apart_says_what_it_could_be() {
        let says = |before, after| compared(before, after).change.map(|change| apart(&change));
        let same = says((2, 3), (2, 3)).unwrap_or_default();
        assert!(
            same.starts_with("The two passed equally often. With so few"),
            "{same}"
        );
        assert!(
            same.contains(" worse to ") && same.ends_with(" better."),
            "{same}"
        );
        let more = says((0, 2), (1, 2)).unwrap_or_default();
        assert!(more.starts_with("The two are 50 points apart."), "{more}");
        assert_eq!(better_or_worse(0.001), "none");
        assert_eq!(better_or_worse(-0.01), "1 point worse");
    }

    #[test]
    fn what_differs_is_said_in_the_words_of_the_window() {
        let setting = Difference::Setting {
            name: "reasoning_effort".into(),
            from: None,
            to: Some("high".into()),
        };
        assert_eq!(difference(&setting), "Effort: not set then, high now.");
        assert!(texts(&setting).is_none());
        assert_eq!(reads_of_today(&[setting]), None);
        assert!(file_of_today(PromptFrom::Instructions).is_some());
        assert_eq!(file_of_today(PromptFrom::Memory), None);
        assert_eq!(
            prompt(PromptFrom::Memory, "", "- Likes tea"),
            "The list of saved facts was not sent then and is now."
        );
        assert_eq!(
            prompt(PromptFrom::Prompt, "Be brief.", "Be kind."),
            "The chat's own prompt is another one now."
        );
        let date = prompt(
            PromptFrom::Date,
            "Today's date is Friday, 2026-12-25.",
            "Today's date is Monday, 2026-12-28. Trust it.",
        );
        assert_eq!(
            date,
            "Date: Friday, 2026-12-25 then, Monday, 2026-12-28 now."
        );
    }

    #[test]
    fn a_way_without_checks_says_how_its_answers_began() {
        let answered = |number, text: &str| {
            let mut run = Run::new(number, RunEnding::Answered);
            run.answer = Some(text.into());
            run
        };
        let runs = [
            answered(1, "Three.\nOr so."),
            answered(2, "Four."),
            answered(3, "Three."),
        ];
        let says = |runs: &[Run]| {
            let mut all = side_of(0, 0);
            all.tally.answered = runs.len();
            side(&all, &runs.iter().collect::<Vec<_>>())
        };
        assert_eq!(says(&runs), "2 of 3 began: Three.");
        assert_eq!(says(&runs[..2]), "2 answers, and no two began the same way");
        assert_eq!(says(&runs[1..2]), "It began: Four.");
        assert_eq!(says(&[]), "No answer");

        let mut cut_off = Run::new(1, RunEnding::Failed(vec![CheckFailure::NotJson]));
        cut_off.cut_off = true;
        assert_eq!(says(&[cut_off]), "No whole answer");
        assert_eq!(side(&side_of(1, 2), &[]), "1 of 2 passed");
    }

    #[test]
    fn what_a_way_costs_is_said_or_said_to_be_unknown() {
        let known = costs(3, Some(Some(20_000)), false);
        assert!(known.ends_with("3 runs cost about $0.06."), "{known}");
        assert!(costs(3, None, true).ends_with("on this machine."));
    }
}
