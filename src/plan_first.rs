//! A plan before anything is changed: what the person types for it, and
//! what it means for the questions they are asked.
//!
//! The engine holds the chat to it. Until the person has said yes to a plan
//! ([`Guard::PlanFirst`]), its approval desk lets no tool write a file and
//! asks about every command. Under the milder [`Guard::EachChange`] it asks
//! about each change. Here is only what a front end has to know beside that.
//! Nothing in here knows how a window looks.

use std::collections::BTreeSet;

pub use acton_ai::approval::desk::Guard;
use acton_ai::tools::present_plan::PRESENT_PLAN_TOOL;
use serde_json::Value;

/// The command that asks for a plan first.
pub const PLAN: &str = "plan";

/// The command that agrees to a plan the model wrote as its answer.
pub const GO: &str = "go";

/// What follows [`GO`] to be asked before each change of the plan.
const ASK: &str = "ask";

/// The tool that reads a page of the web, by the engine's name for it. A
/// guard leaves it to the rule of the setup, since it changes nothing.
const READS_THE_WEB: &str = "web_fetch";

/// What the model is told when the person agrees to a plan that stands in
/// its answer.
pub const AGREED: &str = "The plan is fine. Please carry it out.";

/// What the person typed about a plan, when it is for the app and not for
/// the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed<'a> {
    /// `/plan`: a plan first from now on, or no longer.
    Turn,
    /// `/plan` with a message behind it, which is to have a plan first.
    First(&'a str),
    /// `/go`, and `/go ask` with `asks`: the model may begin with the plan
    /// in its answer.
    GoAhead {
        /// Whether the person is asked before each change.
        asks: bool,
    },
    /// `/go` with something else behind it, which means nothing.
    Unclear,
}

/// What `text` says about a plan. `None` for a message like any other.
#[must_use]
pub fn typed(text: &str) -> Option<Typed<'_>> {
    let called = text.trim().strip_prefix('/')?;
    let (name, rest) = called
        .split_once(char::is_whitespace)
        .map_or((called, ""), |(name, rest)| (name, rest.trim()));
    match (name, rest) {
        (PLAN, "") => Some(Typed::Turn),
        (PLAN, message) => Some(Typed::First(message)),
        (GO, "") => Some(Typed::GoAhead { asks: false }),
        (GO, ASK) => Some(Typed::GoAhead { asks: true }),
        (GO, _) => Some(Typed::Unclear),
        _ => None,
    }
}

/// The message in `text` for the model: what stands behind [`PLAN`], or all
/// of it.
#[must_use]
pub fn message_in(text: &str) -> &str {
    match typed(text) {
        Some(Typed::First(message)) => message,
        _ => text,
    }
}

/// What the chat is held to once the person turns a plan first on or off.
#[must_use]
pub fn turned(now: Guard) -> Guard {
    if now == Guard::PlanFirst {
        Guard::Nothing
    } else {
        Guard::PlanFirst
    }
}

/// What the chat is held to once the person presses the one switch that
/// shows it: whatever it says is on goes off.
#[must_use]
pub fn switched(now: Guard) -> Guard {
    if now == Guard::Nothing {
        Guard::PlanFirst
    } else {
        Guard::Nothing
    }
}

/// What the chat is held to once the person agreed to a plan.
#[must_use]
pub const fn after_a_yes(asks: bool) -> Guard {
    if asks {
        Guard::EachChange
    } else {
        Guard::Nothing
    }
}

/// Whether the guard has the person asked about every call of `tool`, so
/// that an "always" does not count, whenever they gave it.
#[must_use]
pub fn asks_each_time(guard: Guard, tool: &str) -> bool {
    guard != Guard::Nothing && tool != READS_THE_WEB
}

/// Whether `tool` is the one the model shows its plan with.
#[must_use]
pub fn shows_a_plan(tool: &str) -> bool {
    tool == PRESENT_PLAN_TOOL
}

/// The plan in a call of `tool`. `None` for every other call, and for one
/// with no plan in it.
#[must_use]
pub fn plan_in<'a>(tool: &str, arguments: &'a Value) -> Option<&'a str> {
    let plan = arguments.get("plan").filter(|_| shows_a_plan(tool))?;
    plan.as_str().map(str::trim).filter(|plan| !plan.is_empty())
}

/// The first line of a plan that says something, without the marks of a
/// heading or a list.
#[must_use]
pub fn first_line(plan: &str) -> &str {
    let marks = |mark: char| mark.is_whitespace() || matches!(mark, '#' | '*' | '-' | '>');
    plan.lines()
        .map(|line| line.trim_start_matches(marks).trim_end_matches(marks))
        .find(|line| !line.is_empty())
        .unwrap_or_default()
}

/// The questions an "always" from before must not answer: those that came
/// up under a guard that has each of them asked. They stay the person's to
/// answer when the guard is taken away while they are open.
///
/// `asked` are the open ones, by name and tool, and `before` the ones that
/// were kept so far.
#[must_use]
pub fn left_to_the_person<'a>(
    guard: Guard,
    asked: impl Iterator<Item = (u64, &'a str)>,
    before: &BTreeSet<u64>,
) -> BTreeSet<u64> {
    asked
        .filter(|(ticket, tool)| before.contains(ticket) || asks_each_time(guard, tool))
        .map(|(ticket, _)| ticket)
        .collect()
}

/// A command of the app's own about a plan, for the list of what can be
/// started by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    /// Its name, without the `/`.
    pub name: &'static str,
    /// What it does.
    pub does: &'static str,
}

/// The commands that do something now. `held_to` is what the chat is held
/// to, or `None` where it cannot be, and `to_agree` whether the last answer
/// may have a plan in it.
#[must_use]
pub fn commands(held_to: Option<Guard>, to_agree: bool) -> Vec<Command> {
    let Some(guard) = held_to else {
        return Vec::new();
    };
    let plan = if guard == Guard::PlanFirst {
        "No plan first any more. With a message behind it: the plan for that."
    } else {
        "A plan first, before anything is changed. You can write the message behind it."
    };
    let go = to_agree.then_some(Command {
        name: GO,
        does: "Goes ahead with the plan in the answer. /go ask also asks before each change.",
    });
    let plan = Command {
        name: PLAN,
        does: plan,
    };
    go.into_iter().chain([plan]).collect()
}

#[cfg(test)]
mod tests {
    use acton_ai::approval::needs_approval;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_plan_is_asked_for_and_agreed_to_by_name() {
        assert_eq!(typed(" /plan "), Some(Typed::Turn));
        assert_eq!(
            typed("/plan tidy the notes\nand the list"),
            Some(Typed::First("tidy the notes\nand the list"))
        );
        assert_eq!(
            typed("/plan\n\ntidy up"),
            Some(Typed::First("tidy up")),
            "a message may start on the next line"
        );
        assert_eq!(typed("/go"), Some(Typed::GoAhead { asks: false }));
        assert_eq!(typed("/go  ask"), Some(Typed::GoAhead { asks: true }));
        assert_eq!(typed("/go away"), Some(Typed::Unclear));
        assert_eq!(message_in("/plan /tidy notes"), "/tidy notes");
        assert_eq!(message_in("/tidy notes"), "/tidy notes");
    }

    #[test]
    fn everything_else_is_a_message() {
        for text in [
            "",
            "plan",
            "/",
            "/planner",
            "/plans now",
            "/going",
            "go",
            "! /plan",
        ] {
            assert_eq!(typed(text), None, "{text}");
        }
    }

    #[test]
    fn turning_it_on_twice_turns_it_off() {
        assert_eq!(turned(Guard::Nothing), Guard::PlanFirst);
        assert_eq!(turned(Guard::EachChange), Guard::PlanFirst);
        assert_eq!(turned(Guard::PlanFirst), Guard::Nothing);
    }

    #[test]
    fn the_switch_turns_off_what_it_shows() {
        assert_eq!(switched(Guard::Nothing), Guard::PlanFirst);
        assert_eq!(switched(Guard::PlanFirst), Guard::Nothing);
        assert_eq!(switched(Guard::EachChange), Guard::Nothing);
    }

    #[test]
    fn a_guard_has_every_change_asked_about_and_leaves_the_web_alone() {
        for guard in [Guard::PlanFirst, Guard::EachChange] {
            assert!(asks_each_time(guard, "bash"));
            assert!(asks_each_time(guard, "a_server__tool"));
            assert!(!asks_each_time(guard, READS_THE_WEB));
        }
        assert!(!asks_each_time(Guard::Nothing, "bash"));
        // The engine knows the tool by this name.
        assert!(needs_approval(READS_THE_WEB));
    }

    #[test]
    fn a_question_from_under_a_guard_stays_the_persons() {
        let none = BTreeSet::new();
        let open = [(1, "bash"), (2, READS_THE_WEB)];
        let kept = left_to_the_person(Guard::EachChange, open.into_iter(), &none);
        assert_eq!(kept, BTreeSet::from([1]));

        // The guard goes while it is open, and another comes up.
        let open = [(1, "bash"), (3, "bash")];
        let kept = left_to_the_person(Guard::Nothing, open.into_iter(), &kept);
        assert_eq!(kept, BTreeSet::from([1]));

        let kept = left_to_the_person(Guard::Nothing, std::iter::empty(), &kept);
        assert_eq!(kept, none);
    }

    #[test]
    fn a_plan_is_read_from_the_call_that_shows_one() {
        let plan = json!({ "plan": " 1. Look.\n2. Write. " });
        assert_eq!(
            plan_in(PRESENT_PLAN_TOOL, &plan),
            Some("1. Look.\n2. Write.")
        );
        assert_eq!(plan_in("bash", &plan), None);
        for empty in [json!({}), json!({ "plan": " " }), json!({ "plan": 3 })] {
            assert_eq!(plan_in(PRESENT_PLAN_TOOL, &empty), None);
        }
    }

    #[test]
    fn a_plan_is_named_by_its_first_line() {
        assert_eq!(first_line("\n## Tidy up\n\n1. Look"), "Tidy up");
        assert_eq!(first_line("**The plan**\n- one"), "The plan");
        assert_eq!(first_line("1. Look at a.txt"), "1. Look at a.txt");
        assert_eq!(first_line("---\n"), "");
    }

    #[test]
    fn only_what_does_something_now_is_offered() {
        let names = |held_to, to_agree| -> Vec<&str> {
            let commands = commands(held_to, to_agree);
            commands.iter().map(|command| command.name).collect()
        };
        assert_eq!(names(None, true), [""; 0]);
        assert_eq!(names(Some(Guard::Nothing), false), [PLAN]);
        assert_eq!(names(Some(Guard::PlanFirst), true), [GO, PLAN]);
    }
}
