//! What the window does where it does not go by one of the engine's
//! settings.
//!
//! The list of settings is the engine's, and it says what the engine
//! holds. The window has rules of its own for a few things, each the
//! person's own pick or stricter than the file: which model answers is
//! picked under the message box, a change is asked about whatever a file
//! says, and the sandbox is what the system really gives the tools. The
//! app also starts the engine without the `acton-ai` command's own
//! settings ([`crate::setup::chat_only`]), so the engine lists its
//! defaults for those whatever the file says.
//!
//! On each such setting the page says in a sentence what happens here.
//! Without it the list would say something the window does not do.

use super::state::Entry;
use crate::chat::state::Answers;
use crate::trust::{Changes, Tools};

/// What the window does where it does not go by the engine's setting,
/// in a sentence. `None` for a setting the window goes by as listed.
#[must_use]
pub fn here(entry: &Entry, answers: &Answers, tools: &Tools) -> Option<String> {
    let picked = &*answers.provider;
    match &*entry.key {
        "default_provider" => (!picked.is_empty() && *entry.shown != *picked).then(|| {
            format!("This chat is answered by {picked}, which was picked under the message box.")
        }),
        "cli.approval" => Some(asks(tools).to_owned()),
        "sandbox.enabled" => Some(match tools {
            Tools::Off(_) => NO_TOOLS_RUN.to_owned(),
            Tools::On { confinement, .. } => format!("In this chat: {}.", confinement.meaning()),
        }),
        key if key.starts_with("cli.") => Some(OF_THE_COMMAND.to_owned()),
        _ => {
            let effort = answers.effort?;
            let of_the_pick = entry.provider.as_deref() == Some(picked)
                && entry.key.ends_with(".reasoning_effort");
            of_the_pick.then(|| {
                format!("This chat asks for {effort}, which was picked under the message box.")
            })
        }
    }
}

/// What the window does about a tool call that can change something.
const fn asks(tools: &Tools) -> &'static str {
    match tools {
        Tools::Off(_) => "The model has no tools in this chat, so nothing is asked.",
        Tools::On {
            changes: Changes::Ask,
            ..
        } => {
            "In this window you are asked before each change. A setup file that says auto is \
             not followed here."
        }
        Tools::On {
            changes: Changes::Refuse,
            ..
        } => "In this window every change is refused, because the setup file says deny.",
        Tools::On {
            changes: Changes::AsListed,
            ..
        } => {
            "In this window the tools the setup file lists run without a question, and every \
             other change is refused."
        }
    }
}

const NO_TOOLS_RUN: &str = "The model has no tools in this chat, so nothing runs.";

const OF_THE_COMMAND: &str = "A setting of the acton-ai command. This window does not use it.";

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use acton_ai::llm::ReasoningEffort;

    use super::*;
    use crate::account::Effort;
    use crate::trust::{Confinement, NoFolder, Safeguards};

    fn entry(key: &str, shown: &str) -> Entry {
        Entry {
            key: Arc::from(key),
            shown: Arc::from(shown),
            ..Entry::default()
        }
    }

    fn of_provider(provider: &str, key: &str) -> Entry {
        Entry {
            provider: Some(Arc::from(provider)),
            ..entry(key, "the model's own")
        }
    }

    fn answered_by(provider: &str, effort: Effort) -> Answers {
        Answers {
            provider: Arc::from(provider),
            model: Arc::from("a-model"),
            effort,
        }
    }

    fn tools(changes: Changes, confinement: Confinement) -> Tools {
        Tools::On {
            folder: PathBuf::from("/home/dana/work"),
            confinement,
            changes,
            safeguards: Safeguards::default(),
        }
    }

    fn no_tools() -> Tools {
        Tools::Off(NoFolder::Home)
    }

    #[test]
    fn a_setting_the_window_goes_by_has_nothing_added() {
        let answers = answered_by("local", None);
        for key in [
            "providers.local.temperature",
            "providers.local.model",
            "budget.total_usd",
            "budget.provider_tokens.local",
            "context.auto_compact",
        ] {
            assert_eq!(here(&entry(key, "x"), &answers, &no_tools()), None, "{key}");
        }
    }

    #[test]
    fn the_model_picked_under_the_message_box_is_named_when_it_is_another() {
        let listed = entry("default_provider", "local");

        assert_eq!(
            here(&listed, &answered_by("local", None), &no_tools()),
            None
        );
        let said = here(&listed, &answered_by("plan", None), &no_tools()).expect("a sentence");
        assert!(said.starts_with("This chat is answered by plan"), "{said}");
        // Before the session has said what answers, nothing is claimed.
        assert_eq!(here(&listed, &Answers::default(), &no_tools()), None);
    }

    #[test]
    fn an_effort_picked_under_the_message_box_is_named_on_its_providers_line() {
        let own = of_provider("local", "providers.local.reasoning_effort");
        let other = of_provider("other", "providers.other.reasoning_effort");
        let picked = answered_by("local", Some(ReasoningEffort::High));

        let said = here(&own, &picked, &no_tools()).expect("a sentence");
        assert!(said.starts_with("This chat asks for high"), "{said}");
        assert_eq!(here(&other, &picked, &no_tools()), None);
        // No pick leaves the effort to the setting.
        assert_eq!(here(&own, &answered_by("local", None), &no_tools()), None);
        // The pick is about the effort and nothing else of the provider.
        let temperature = of_provider("local", "providers.local.temperature");
        assert_eq!(here(&temperature, &picked, &no_tools()), None);
    }

    #[test]
    fn the_approval_line_says_what_the_window_does() {
        let approval = entry("cli.approval", "runs every tool without asking");
        let answers = Answers::default();
        let said = |tools: &Tools| here(&approval, &answers, tools).expect("a sentence");

        let asks = said(&tools(Changes::Ask, Confinement::Kernel));
        assert!(asks.contains("you are asked before each change"), "{asks}");
        // A file that says auto is shown and plainly not followed.
        assert!(asks.contains("auto is not followed here"), "{asks}");
        assert!(said(&tools(Changes::Refuse, Confinement::Kernel)).contains("refused"));
        assert!(
            said(&tools(Changes::AsListed, Confinement::Kernel)).contains("the setup file lists")
        );
        assert!(said(&no_tools()).contains("no tools"));
    }

    #[test]
    fn the_sandbox_line_says_what_the_tools_really_have() {
        let sandbox = entry("sandbox.enabled", "on");
        let answers = Answers::default();
        let said = |tools: &Tools| here(&sandbox, &answers, tools).expect("a sentence");

        assert!(said(&tools(Changes::Ask, Confinement::Kernel)).contains("sandbox on"));
        // The engine's list can say on where the system gives less.
        assert!(said(&tools(Changes::Ask, Confinement::Apart)).contains("sandbox partial"));
        assert!(said(&tools(Changes::Ask, Confinement::None)).contains("sandbox off"));
        assert!(said(&no_tools()).contains("nothing runs"));
    }

    #[test]
    fn a_setting_of_the_command_is_said_not_to_be_used() {
        let answers = Answers::default();
        let command = here(&entry("cli.agents_md", "read"), &answers, &no_tools());
        assert!(command.is_some_and(|said| said.contains("does not use it")));
        // The tool rounds are given to the engine, and count as listed.
        let rounds = entry("defaults.max_tool_rounds", "10 a turn");
        assert_eq!(here(&rounds, &answers, &no_tools()), None);
    }
}
