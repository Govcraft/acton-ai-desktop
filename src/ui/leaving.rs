//! What the window says before the person leaves a chat in which something
//! still runs.
//!
//! What leaving cuts short is the engine's to say ([`Leaving`]), as for the
//! `acton-ai` command. Here is when that needs a question, and the words.

use acton_ai::session::view::Leaving;
use acton_ai::shell::MARK;

use super::format;
use crate::evals::state::Whole;
use crate::trust::{Folder, shown};

/// Where the person goes from the chat that is open, when that is no saved
/// chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Going {
    /// To a new chat in the same folder.
    New,
    /// To a new chat with the tools in this folder, or with none.
    Folder(Folder),
}

impl Going {
    /// What the button says that goes there.
    pub(super) const fn yes(&self) -> &'static str {
        match self {
            Self::New | Self::Folder(Err(_)) => "Leave and start a new chat",
            Self::Folder(Ok(_)) => "Leave and use the folder",
        }
    }
}

/// What is at stake when this chat is left.
#[derive(Clone, Copy, Debug)]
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
}

impl Stakes<'_> {
    /// Whether the person is asked before they leave. What only waits comes
    /// along in the message box, so nothing is lost with it.
    pub(super) fn asks(&self) -> bool {
        let is_cut_short = self.leaving.is_some_and(|leaving| {
            leaving.turn.is_some() || leaving.command.is_some() || leaving.questions > 0
        });
        is_cut_short || self.compared.is_some()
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
        } else {
            "Nothing runs in this chat any more."
        };
        let answer = leaving.turn.as_ref().map(|_| {
            if self.saved {
                "The answer stops. What is there by then is saved.".to_owned()
            } else {
                "The answer stops. This chat is not saved.".to_owned()
            }
        });
        let command = leaving
            .command
            .as_deref()
            .map(|command| shown::name(&format::chat_title(Some(command))))
            .map(|command| stopped(&format!("{MARK}{command}")));
        let next = self
            .next
            .map(|model| format!("{model} does not take over. Pick it again in the other chat."));
        [Some(stands.to_owned()), answer]
            .into_iter()
            .chain([calls(leaving), command])
            .chain([questions(leaving.questions), self.compared.map(comparison)])
            .chain([waiting(leaving.waiting.len()), next])
            .flatten()
            .collect()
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

    fn stakes(leaving: &Leaving) -> Stakes<'_> {
        Stakes {
            leaving: Some(leaving),
            saved: true,
            next: None,
            compared: None,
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
    fn only_what_would_be_lost_is_asked_about() {
        let nothing = Stakes {
            leaving: None,
            saved: true,
            next: None,
            compared: None,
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
                "big does not take over. Pick it again in the other chat.",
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
    fn a_question_that_outlived_what_ran_says_so() {
        let over = Stakes {
            leaving: None,
            saved: true,
            next: None,
            compared: None,
        };
        assert_eq!(over.said(), ["Nothing runs in this chat any more."]);
    }
}
