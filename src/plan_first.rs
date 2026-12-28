//! A plan before anything is changed: the switch for it, and the commands
//! that are offered.
//!
//! The engine holds the chat to it. Until the person has said yes to a plan
//! ([`Guard::PlanFirst`]), its approval desk lets no tool write a file and
//! asks about every command. Under the milder [`Guard::EachChange`] it asks
//! about each change. It also reads what the person types about a plan
//! ([`PlanWords`]). Here is only what the app has
//! beside that. Nothing in here knows how a window looks.

pub use acton_ai::approval::desk::Guard;
use acton_ai::input::PlanWords;

/// The command that asks for a plan first.
pub const PLAN: &str = "plan";

/// The command that agrees to a plan the model wrote as its answer.
pub const GO: &str = "go";

/// The message in `text` for the model: what stands behind [`PLAN`], or all
/// of it.
#[must_use]
pub fn message_in(text: &str) -> &str {
    match PlanWords::read(text) {
        Some(PlanWords::First(message)) => message,
        _ => text,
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
    use super::*;

    #[test]
    fn the_switch_turns_off_what_it_shows() {
        assert_eq!(switched(Guard::Nothing), Guard::PlanFirst);
        assert_eq!(switched(Guard::PlanFirst), Guard::Nothing);
        assert_eq!(switched(Guard::EachChange), Guard::Nothing);
    }

    #[test]
    fn what_stands_behind_the_command_is_the_message() {
        assert_eq!(message_in("/plan tidy up"), "tidy up");
        assert_eq!(message_in("tidy up"), "tidy up");
        assert_eq!(message_in("/deploy now"), "/deploy now");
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
