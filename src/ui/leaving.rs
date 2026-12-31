//! What the window says before the app is closed while something still runs.
//!
//! Going to another chat stops nothing, in whatever folder that is. Closing
//! the app does. Then every chat is named in which something ends before its
//! time, or is lost before the person saw it.
//!
//! What stopping cuts short is the engine's to say ([`Leaving`]), as for the
//! `acton-ai` command. Here is when that needs a question, and the words.

use acton_ai::session::view::Leaving;
use acton_ai::shell::MARK;

use super::format;
use crate::engines::Questions;
use crate::evals::state::Whole;
use crate::open_chats::{AtStake, Runs, cuts_something_short};
use crate::trust::shown;

/// Another chat that would lose something.
#[derive(Clone, Debug)]
pub(super) struct Other {
    /// What the list calls it, and [where it is](super::others::named).
    pub(super) name: String,
    /// Whether it is saved.
    pub(super) saved: bool,
    /// What stops, and what is lost.
    pub(super) at: AtStake,
}

impl Other {
    /// What becomes of it, in one line.
    fn said(&self) -> String {
        let AtStake { leaving, runs } = &self.at;
        let answer = leaving.turn.as_ref().map(|_| "the answer stops".to_owned());
        let command = command(leaving).map(|command| format!("{command} is stopped"));
        let questions = match leaving.questions {
            0 => None,
            1 => Some("1 question gets no answer".to_owned()),
            open => Some(format!("{open} questions get no answer")),
        };
        let runs = runs.map(|runs| match runs {
            Runs::Out => "the runs of a turn stop".to_owned(),
            Runs::Over => "the result of the runs of a turn is lost".to_owned(),
        });
        let stops = [answer, command, questions, runs].into_iter().flatten();
        let stops: Vec<String> = stops.collect();
        let after = match (self.saved, leaving.turn.is_some()) {
            (true, true) => " What is there by then is saved.",
            (true, false) => "",
            (false, _) => " That chat is not saved.",
        };
        format!("In {} {}.{after}", self.name, stops.join(", and "))
    }
}

/// What is at stake when everything stops.
#[derive(Clone, Debug)]
pub(super) struct Stakes<'a> {
    /// What the engine says leaving would cut short or leave undone.
    pub(super) leaving: Option<&'a Leaving>,
    /// Whether the chat is saved.
    pub(super) saved: bool,
    /// The model that was to take over after the answer.
    pub(super) next: Option<&'a str>,
    /// How many models have a whole result, while several are compared.
    /// The engine answers the questions, but it is no part of the chat.
    pub(super) compared: Option<Whole>,
    /// How the turns of the chat stand that are run again. `None` once the
    /// person has seen what they came to.
    pub(super) runs: Option<Runs>,
    /// The other chats that lose something.
    pub(super) others: Vec<Other>,
    /// The other folders that have something of their kept questions.
    pub(super) kept: Vec<(String, Questions)>,
    /// The agents that something is typed of and not saved, by their names.
    /// One that has none yet is `None`.
    pub(super) agents: Vec<Option<String>>,
    /// The same for the project that something is typed of, if there is one.
    pub(super) project: Option<Option<String>>,
    /// Whether something is typed for an agent of a project and not sent.
    pub(super) to_agents: bool,
    /// How many tasks agents are at. They go on in another engine, and end
    /// only with the app.
    pub(super) tasks: usize,
}

impl Stakes<'_> {
    /// Whether the person is asked first. What only waits is kept with its
    /// chat, so nothing is lost with it.
    pub(super) fn asks(&self) -> bool {
        self.stops_something() || self.has_typed() || self.tasks > 0
    }

    /// Whether something is typed of an agent or a project and not saved.
    fn has_typed(&self) -> bool {
        !self.agents.is_empty() || self.project.is_some() || self.to_agents
    }

    /// Whether something stops or is lost with an engine. What was typed of
    /// an agent goes along to the next window, and is lost only with the app.
    pub(super) fn stops_something(&self) -> bool {
        self.stops_here() || !self.others.is_empty() || !self.kept.is_empty()
    }

    /// Whether nothing is lost outside the chat that is open.
    fn only_here(&self) -> bool {
        self.others.is_empty() && self.kept.is_empty() && !self.has_typed() && self.tasks == 0
    }

    /// Whether something stops in the chat that is open, or is lost there.
    fn stops_here(&self) -> bool {
        self.leaving.is_some_and(cuts_something_short)
            || self.compared.is_some()
            || self.runs.is_some()
    }

    /// How the chat stands, and then what becomes of each thing in it. The
    /// question can still be there when all of it is over.
    pub(super) fn said(&self) -> Vec<String> {
        let nothing = Leaving::default();
        let leaving = self.leaving.unwrap_or(&nothing);
        let stands = if leaving.turn.is_some() {
            "An answer is still arriving in this chat."
        } else if leaving.command.is_some() {
            "Your command still runs in this chat."
        } else if leaving.questions > 0 {
            "A question is still open in this chat."
        } else if self.compared.is_some() {
            "Models are still being compared in this chat."
        } else if let Some(runs) = self.runs {
            match runs {
                Runs::Out => "A turn of this chat is still being run again.",
                Runs::Over => "The runs of a turn of this chat are over.",
            }
        } else {
            "Nothing runs in this chat any more."
        };
        // The others speak for themselves.
        let stands = (self.stops_here() || self.only_here()).then(|| stands.to_owned());
        let answer = leaving.turn.as_ref().map(|_| {
            if self.saved {
                "The answer stops. What is there by then is saved.".to_owned()
            } else {
                "The answer stops. This chat is not saved.".to_owned()
            }
        });
        let command = command(leaving).map(|command| stopped(&command));
        let next = self
            .next
            .map(|model| format!("{model} does not take over. Pick it again afterwards."));
        [stands, answer]
            .into_iter()
            .chain([calls(leaving), command])
            .chain([questions(leaving.questions), self.compared.map(comparison)])
            .chain([self.runs.map(|runs| runs_go(runs).to_owned())])
            .chain([waiting(leaving.waiting.len()), next])
            .flatten()
            .chain(self.others.iter().map(Other::said))
            .chain(
                self.kept
                    .iter()
                    .map(|(folder, stand)| kept_there(folder, *stand)),
            )
            .chain(tasks(self.tasks))
            .chain(typed_of("agent", &self.agents))
            .chain(typed_of("project", self.project.as_slice()))
            .chain(self.to_agents.then(|| {
                "What you typed for an agent of a project isn't sent. Closing the app drops it."
                    .to_owned()
            }))
            .collect()
    }
}

/// What becomes of what was typed of each of these agents or projects.
fn typed_of(what: &str, names: &[Option<String>]) -> impl Iterator<Item = String> {
    names.iter().map(move |name| {
        let which = name.as_deref().map_or_else(
            || format!("a new {what}"),
            |name| format!("the {what} {}", shown::name(name)),
        );
        format!("What you typed of {which} isn't saved. Closing the app drops it.")
    })
}

/// What becomes of the tasks that agents are at.
fn tasks(at_work: usize) -> Option<String> {
    let after = "What was done by then stays, and you can go on from there later.";
    match at_work {
        0 => None,
        1 => Some(format!(
            "An agent is at work on a task of a project, and stops. {after}"
        )),
        many => Some(format!(
            "Agents are at work on {many} tasks of your projects, and stop. {after}"
        )),
    }
}

/// What becomes of the kept questions of another folder.
fn kept_there(folder: &str, stand: Questions) -> String {
    match stand {
        Questions::Asked => format!("The kept questions of {folder} are not asked any further."),
        Questions::Answered => {
            format!("The result of the kept questions of {folder} can't be shown again.")
        }
    }
}

/// The same for this folder, when its engine starts again.
pub(super) const fn kept_here(stand: Questions) -> &'static str {
    match stand {
        Questions::Asked => "The kept questions are not asked any further.",
        Questions::Answered => {
            "The result of the kept questions goes with that. It can't be shown again."
        }
    }
}

/// The person's own command that runs, by its first line.
fn command(leaving: &Leaving) -> Option<String> {
    let command = leaving.command.as_deref()?;
    let line = shown::name(&format::chat_title(Some(command)));
    Some(format!("{MARK}{line}"))
}

/// What becomes of the runs of a turn when the engine stops now. They are
/// saved nowhere.
const fn runs_go(runs: Runs) -> &'static str {
    match runs {
        Runs::Out => "The runs stop, and the page about them goes with them.",
        Runs::Over => "Their result is not saved, and you have not opened it yet.",
    }
}

/// What becomes of a comparison of models when it is stopped now. What the
/// person paid for so far counts for the models that are through.
pub(super) fn comparison(Whole { models, of }: Whole) -> String {
    let stands = match models {
        0 => format!("None of the {of} models has a whole result yet, and they get none."),
        all if all == of => format!("All {of} models have a whole result by now."),
        some => {
            let have = if some == 1 { "has" } else { "have" };
            let rest = if of.saturating_sub(some) == 1 {
                "The other one gets none."
            } else {
                "The others get none."
            };
            format!("{some} of {of} models {have} a whole result by now. {rest}")
        }
    };
    format!("The comparison of models stops. {stands}")
}

fn stopped(what: &str) -> String {
    format!("{what} is stopped. What it has done by then stays done.")
}

/// The tool calls that run, each tool by its name once. The server a tool
/// is from chose that name.
fn calls(leaving: &Leaving) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    for call in &*leaving.calls {
        let name = shown::name(&call.name);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    match (leaving.calls.len(), names.as_slice()) {
        (0, _) => None,
        (1, [one]) => Some(stopped(one)),
        (count, names) => Some(format!(
            "{count} tool calls are stopped: {}. What they have done by then stays done.",
            names.join(", ")
        )),
    }
}

fn questions(open: usize) -> Option<String> {
    match open {
        0 => None,
        1 => Some("1 question gets no answer. What it asks about is not done.".to_owned()),
        open => Some(format!(
            "{open} questions get no answer. What they ask about is not done."
        )),
    }
}

fn waiting(messages: usize) -> Option<String> {
    match messages {
        0 => None,
        1 => Some("1 message that waits stays with this chat, in its message box.".to_owned()),
        messages => Some(format!(
            "{messages} messages that wait stay with this chat, in its message box."
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use acton_ai::input::Waiting;
    use acton_ai::session::note::{Consent, Tool};
    use serde_json::Value;

    use super::*;
    use crate::chat::EntryId;
    use crate::ui::others;

    fn stakes(leaving: &Leaving) -> Stakes<'_> {
        Stakes {
            leaving: Some(leaving),
            saved: true,
            next: None,
            compared: None,
            runs: None,
            others: Vec::new(),
            kept: Vec::new(),
            agents: Vec::new(),
            project: None,
            to_agents: false,
            tasks: 0,
        }
    }

    fn running(tools: &[&str]) -> Leaving {
        let mut leaving = Leaving::default();
        leaving.turn = Some(EntryId::new());
        leaving.calls = tools
            .iter()
            .map(|name| Arc::new(Tool::new(*name, *name, Value::Null, Consent::Allowed)))
            .collect();
        leaving
    }

    #[test]
    fn agents_at_tasks_stop_only_with_the_app() {
        let nothing = Leaving::default();
        let works = Stakes {
            tasks: 2,
            ..stakes(&nothing)
        };
        assert!(works.asks() && !works.stops_something());
        let said = works.said();
        let [said] = said.as_slice() else {
            panic!("{said:?}");
        };
        assert!(said.starts_with("Agents are at work on 2 tasks"), "{said}");
        let typed = Stakes {
            to_agents: true,
            ..stakes(&nothing)
        };
        assert!(typed.asks() && !typed.stops_something());
        assert_eq!(typed.said().len(), 1);
    }

    #[test]
    fn only_what_would_be_lost_is_asked_about() {
        let nothing = Stakes {
            leaving: None,
            saved: true,
            next: None,
            compared: None,
            runs: None,
            others: Vec::new(),
            kept: Vec::new(),
            agents: Vec::new(),
            project: None,
            to_agents: false,
            tasks: 0,
        };
        assert!(!nothing.asks());
        let compares = Stakes {
            compared: Some(Whole { models: 0, of: 2 }),
            ..nothing
        };
        assert!(compares.asks());
        assert!(stakes(&running(&[])).asks());

        let mut waits = Leaving::default();
        waits.waiting = Arc::from([Waiting::new(EntryId::new(), "and then?")]);
        assert!(!stakes(&waits).asks());

        let mut command = Leaving::default();
        command.command = Some("sleep 60".into());
        assert!(stakes(&command).asks());

        let mut question = Leaving::default();
        question.questions = 1;
        assert!(stakes(&question).asks());
    }

    #[test]
    fn everything_that_stops_is_named() {
        let mut leaving = running(&["bash"]);
        leaving.questions = 2;
        leaving.waiting = Arc::from([Waiting::new(EntryId::new(), "and then?")]);
        let said = Stakes {
            next: Some("big"),
            ..stakes(&leaving)
        }
        .said();
        assert_eq!(
            said,
            [
                "An answer is still arriving in this chat.",
                "The answer stops. What is there by then is saved.",
                "bash is stopped. What it has done by then stays done.",
                "2 questions get no answer. What they ask about is not done.",
                "1 message that waits stays with this chat, in its message box.",
                "big does not take over. Pick it again afterwards.",
            ]
        );

        let many = stakes(&running(&["bash", "bash", "write_file"])).said();
        assert_eq!(
            many[2],
            "3 tool calls are stopped: bash, write_file. What they have done by then stays done."
        );
    }

    #[test]
    fn a_comparison_says_how_many_models_are_through() {
        let said = |models| {
            let compares = Stakes {
                leaving: None,
                saved: true,
                next: None,
                compared: Some(Whole { models, of: 4 }),
                runs: None,
                others: Vec::new(),
                kept: Vec::new(),
                agents: Vec::new(),
                project: None,
                to_agents: false,
                tasks: 0,
            };
            compares.said()
        };
        assert_eq!(
            said(1),
            [
                "Models are still being compared in this chat.",
                "The comparison of models stops. 1 of 4 models has a whole result by now. The \
                 others get none.",
            ]
        );
        assert!(
            said(0)[1].ends_with("None of the 4 models has a whole result yet, and they get none.")
        );
        assert!(
            said(2)[1].ends_with("2 of 4 models have a whole result by now. The others get none.")
        );
        assert!(
            said(3)[1]
                .ends_with("3 of 4 models have a whole result by now. The other one gets none.")
        );
        assert!(said(4)[1].ends_with("All 4 models have a whole result by now."));
    }

    #[test]
    fn a_name_cannot_write_over_the_question() {
        let said = stakes(&running(&["fetch\nNothing\u{202e} runs"])).said();
        assert_eq!(
            said[2],
            "fetch Nothing\u{fffd} runs is stopped. What it has done by then stays done."
        );
        let mut leaving = Leaving::default();
        leaving.command = Some("ls\u{202e} x".into());
        assert!(stakes(&leaving).said()[1].starts_with("!ls\u{fffd} x is stopped."));
    }

    #[test]
    fn a_command_is_named_by_its_first_line() {
        let mut leaving = Leaving::default();
        leaving.command = Some("sleep 60\nls".into());
        assert_eq!(
            stakes(&leaving).said(),
            [
                "Your command still runs in this chat.",
                "!sleep 60 is stopped. What it has done by then stays done.",
            ]
        );
    }

    #[test]
    fn a_chat_that_is_not_saved_promises_nothing() {
        let leaving = running(&[]);
        let said = Stakes {
            saved: false,
            ..stakes(&leaving)
        }
        .said();
        assert_eq!(said[1], "The answer stops. This chat is not saved.");
    }

    #[test]
    fn a_turn_that_is_run_again_is_asked_about() {
        let leaving = Leaving::default();
        let runs = Stakes {
            runs: Some(Runs::Out),
            ..stakes(&leaving)
        };
        assert!(runs.asks());
        assert_eq!(
            runs.said(),
            [
                "A turn of this chat is still being run again.",
                "The runs stop, and the page about them goes with them.",
            ]
        );
    }

    #[test]
    fn runs_that_nobody_has_looked_at_are_asked_about() {
        let leaving = Leaving::default();
        let runs = Stakes {
            runs: Some(Runs::Over),
            ..stakes(&leaving)
        };
        assert!(runs.asks());
        assert_eq!(
            runs.said(),
            [
                "The runs of a turn of this chat are over.",
                "Their result is not saved, and you have not opened it yet.",
            ]
        );
    }

    #[test]
    fn a_question_that_outlived_what_ran_says_so() {
        let over = Stakes {
            leaving: None,
            saved: true,
            next: None,
            compared: None,
            runs: None,
            others: Vec::new(),
            kept: Vec::new(),
            agents: Vec::new(),
            project: None,
            to_agents: false,
            tasks: 0,
        };
        assert_eq!(over.said(), ["Nothing runs in this chat any more."]);
    }

    #[test]
    fn a_result_in_another_folder_is_asked_about() {
        let leaving = Leaving::default();
        let result = Stakes {
            kept: vec![("~/site".to_owned(), Questions::Answered)],
            agents: Vec::new(),
            project: None,
            to_agents: false,
            tasks: 0,
            ..stakes(&leaving)
        };
        assert!(result.asks());
        assert_eq!(
            result.said(),
            ["The result of the kept questions of ~/site can't be shown again."]
        );
    }

    #[test]
    fn what_was_typed_of_an_agent_or_a_project_is_asked_about() {
        let nothing = Leaving::default();
        let typed = Stakes {
            agents: vec![Some("reviewer".to_owned()), None],
            project: Some(Some("Shop".to_owned())),
            ..stakes(&nothing)
        };
        assert!(typed.asks());
        assert_eq!(
            typed.said(),
            [
                "What you typed of the agent reviewer isn't saved. Closing the app drops it.",
                "What you typed of a new agent isn't saved. Closing the app drops it.",
                "What you typed of the project Shop isn't saved. Closing the app drops it.",
            ]
        );
    }

    #[test]
    fn each_other_chat_is_named_with_what_stops_in_it() {
        let other = |name: &str, saved: bool, leaving| Other {
            name: others::named(name, (!saved).then_some("~/site")),
            saved,
            at: AtStake {
                leaving,
                runs: match name {
                    "Run it again" => Some(Runs::Out),
                    "Ran it again" => Some(Runs::Over),
                    _ => None,
                },
            },
        };
        let mut asks = running(&["bash"]);
        asks.questions = 1;
        let mut command = Leaving::default();
        command.command = Some("sleep 60\nls".into());
        let others = vec![
            other("Sort the notes", true, asks),
            other("Wait a bit", true, command),
            other("Run it again", true, Leaving::default()),
            other("Ran it again", true, Leaving::default()),
            other("New chat", false, running(&[])),
        ];
        let stops = Stakes {
            leaving: None,
            saved: true,
            next: None,
            compared: None,
            runs: None,
            others,
            kept: vec![("~/site".to_owned(), Questions::Asked)],
            agents: Vec::new(),
            project: None,
            to_agents: false,
            tasks: 0,
        };
        assert!(stops.asks());
        assert_eq!(
            stops.said(),
            [
                "In \"Sort the notes\" the answer stops, and 1 question gets no answer. What is \
                 there by then is saved.",
                "In \"Wait a bit\" !sleep 60 is stopped.",
                "In \"Run it again\" the runs of a turn stop.",
                "In \"Ran it again\" the result of the runs of a turn is lost.",
                "In \"New chat\" (~/site) the answer stops. That chat is not saved.",
                "The kept questions of ~/site are not asked any further.",
            ]
        );
        let here = running(&[]);
        let both = Stakes {
            leaving: Some(&here),
            ..stops
        };
        assert_eq!(both.said()[0], "An answer is still arriving in this chat.");
        assert_eq!(both.said().len(), 8);
    }
}
