//! What the page with the agents says.

use std::path::Path;
use std::sync::Arc;

use acton_ai::agents::{AgentChangeError, AgentFile, AgentProblem, AgentSource, FoundAgent};
use acton_ai::agreements::Answer;
use acton_ai::approval::make_safe;
use acton_ai::instructions::Standing;
use acton_ai::providers::ProviderInfo;

use crate::agents::Outcome;
use crate::agents::state::Now;
use crate::models::{Offer, Place};
use crate::trust::shown::one_line;
use crate::ui::format;

/// The most of a line somebody else wrote.
pub const LINE_MAX: usize = 300;

/// The page's name, at its top.
pub const NAME: &str = "Agents";

/// What the way to the page says when the pointer rests on it.
pub const WAY_IN_TIP: &str = "Who a chat can run as, each with a model and tools of its own";

/// The same while something typed there is not saved.
pub const UNSAVED_TIP: &str = "What you typed there is not saved yet";

/// What an agent is, at the top of the list.
pub const ABOUT: &str = "An agent is a role with its own instructions. It can have a model of its \
     own, and be held to some of the tools. Each is a file, which the acton-ai command uses too: \
     acton-ai chat --agent NAME starts a chat as one. Here you choose one under the message box.";

/// What stands in the place of the agents when there are none.
pub const NONE: &str = "There are no agents yet.";

/// What is said while the folders are looked at for the first time.
pub const LOOKING: &str = "Looking for agents…";

/// What the text of a file is for.
pub const AS_TEXT: &str = "The whole file: its settings between the two lines of dashes, and the \
     instructions under them.";

/// What the person is asked before what they typed is dropped.
pub const DROP: &str = "Drop what you changed? The file stays as it is.";

/// The same for an agent that has no file yet.
pub const DROP_NEW: &str = "Drop this new agent? What you typed is lost.";

/// Whose agents these are, over them.
pub const fn group(source: AgentSource) -> &'static str {
    match source {
        AgentSource::Own => "YOURS, IN EVERY PROJECT",
        _ => "THIS PROJECT'S",
    }
}

/// Where a file is, the way the person writes it.
pub fn place_of(path: &Path, home: Option<&Path>) -> String {
    one_line(&format::folder(path, home), LINE_MAX)
}

/// What can answer in the chat's engine.
#[derive(Clone, Debug, Default)]
pub struct Answering {
    /// The models to pick from.
    pub offers: Vec<Offer>,
    /// What the engine says of its providers.
    pub listed: Arc<[ProviderInfo]>,
}

impl Answering {
    /// The model of this name, as it is offered.
    pub fn offer(&self, provider: Option<&str>) -> Option<&Offer> {
        let mut offers = self.offers.iter();
        offers.find(|offer| Some(offer.provider.as_str()) == provider)
    }

    /// The model `agent` names, and where it runs. `None` for one of a
    /// provider that is not set up. A provider that is there has further
    /// models, which are on no list before they are used.
    pub fn runs_on(&self, agent: &AgentFile) -> Option<(String, String)> {
        let name = agent.provider.as_deref()?;
        if let Some(offer) = self.offer(Some(name)) {
            return Some((offer.name.clone(), runs_at(&offer.place)));
        }
        let place = Place::of(&agent.provider_among(&self.listed)?.location);
        let model = name.split_once('/').map_or(name, |(_, model)| model);
        Some((one_line(model, LINE_MAX), runs_at(&place)))
    }
}

/// Where an agent answers. Whether that is as it should be: a provider the
/// person has not set up is not.
pub fn answers_on(agent: &AgentFile, there: &Answering) -> (String, bool) {
    let Some(name) = &agent.provider else {
        return ("Answers on whatever the chat is on".to_owned(), true);
    };
    let effort = agent
        .effort
        .map(|effort| format!(", effort {effort}"))
        .unwrap_or_default();
    there.runs_on(agent).map_or_else(
        || {
            let name = one_line(name, LINE_MAX);
            let says = format!("Answers on {name}, which you have not set up here{effort}");
            (says, false)
        },
        |(model, place)| (format!("Answers on {model}, {place}{effort}"), true),
    )
}

/// Where a model runs, as it follows its name.
pub fn runs_at(place: &Place) -> String {
    match place {
        Place::Here => "on this machine".to_owned(),
        Place::BuiltIn => "in the app".to_owned(),
        Place::Away(_) => format!("at {}", format::whereabouts(place)),
    }
}

/// What an agent may use.
pub fn may_use(agent: &AgentFile) -> String {
    match agent.tools.as_deref() {
        None => "May use every tool the chat has".to_owned(),
        Some([]) => "May use no tools".to_owned(),
        Some(tools) => format!("May use {}", one_line(&tools.join(", "), LINE_MAX)),
    }
}

/// That an agent is held to some of the tools, in a few words for the list.
/// `None` for one that may use them all.
pub fn held_to(agent: &AgentFile) -> Option<String> {
    match agent.tools.as_deref()?.len() {
        0 => Some("no tools".to_owned()),
        1 => Some("held to 1 tool".to_owned()),
        tools => Some(format!("held to {tools} tools")),
    }
}

/// The choice of no agent.
pub const NOBODY: &str = "No agent";

/// What a chat is that runs as none.
pub const AS_NOBODY: &str = "Your own instructions and the project's, and every tool the chat has";

/// Said of the agent of a chat when its file says something else by now.
pub const HAS_CHANGED: &str = "Its file has changed since this chat took it";

/// The same where a yes is needed first.
pub const HAS_CHANGED_AND_ASKS: &str =
    "Its file has changed since this chat took it, and waits for your yes";

/// The same where the person has said no.
pub const HAS_CHANGED_AND_IS_LEFT_OUT: &str =
    "Its file has changed since this chat took it, and you left that version out";

/// Whom a chat runs as, beside its model.
pub fn runs_as(agent: Option<&AgentFile>) -> String {
    agent.map_or_else(
        || "no agent".to_owned(),
        |agent| format!("as {}", one_line(&agent.name, LINE_MAX)),
    )
}

/// What has become of the file of the agent a chat runs as.
pub const fn since(now: Now<'_>) -> Option<&'static str> {
    match now {
        Now::Same => None,
        Now::Another(_) => Some("Its file has changed since. This chat keeps it as it was."),
        Now::Asks(_) => Some(
            "Its file has changed since, and waits for your yes. This chat keeps it as it was.",
        ),
        Now::LeftOut(_) => Some(
            "Its file has changed since, and you left that version out. This chat keeps it as it \
             was.",
        ),
        Now::Gone => Some("Its file can't be found any more. This chat keeps it as it was."),
    }
}

/// The tools an agent names and nobody here has.
pub fn does_without(tools: &[String]) -> Option<String> {
    let names = one_line(&tools.join(", "), LINE_MAX);
    (!tools.is_empty()).then(|| format!("Goes without {names}, which this chat does not have."))
}

/// What the person is asked before a chat of so many `turns` goes to `place`
/// because it is to run as `agent`, or as none any more after `was`.
pub fn goes_elsewhere(
    agent: Option<&str>,
    was: Option<&str>,
    place: &Place,
    turns: usize,
) -> String {
    if let Some(agent) = agent {
        return format::leave_question(&one_line(agent, LINE_MAX), place, turns);
    }
    let was = was.map_or_else(|| "an agent".to_owned(), |was| one_line(was, LINE_MAX));
    format!(
        "Without {was}, this chat is answered from {}: {} would go there with your next message.",
        format::whereabouts(place),
        format::its_turns(turns)
    )
}

/// That settings in the file have no effect.
pub fn no_effect(agent: &AgentFile) -> Option<String> {
    let names = one_line(&agent.unknown.join("”, “"), LINE_MAX);
    match agent.unknown.len() {
        0 => None,
        1 => Some(format!("The setting “{names}” means nothing here.")),
        _ => Some(format!("The settings “{names}” mean nothing here.")),
    }
}

/// What the person has said about an agent, where it can't be used yet.
pub fn waits(found: &FoundAgent) -> Option<&'static str> {
    Some(match (found.standing, found.source) {
        (standing, _) if standing.in_force() => return None,
        (Standing::Answered(Answer::LeaveOut), _) => "Left out, as you said.",
        (Standing::Changed { .. }, _) => {
            "It has changed since you answered, so no chat uses it before you agree again."
        }
        (_, AgentSource::Own) => {
            "Others can change this file, so no chat uses it before you agree."
        }
        _ => "It came with the project, so no chat uses it before you agree.",
    })
}

/// What a question says when the file changed while it was open.
pub const IS_ANOTHER: &str =
    "The file changed while you were here. No answer was kept. This is what it says now.";

/// That the person said yes to an agent that came with the project.
pub fn agreed(found: &FoundAgent) -> Option<&'static str> {
    let is_agreed = found.source == AgentSource::Project && found.standing.in_force();
    is_agreed.then_some("You said yes to it as it is.")
}

/// What happens to an agent while nobody has answered, and for how long an
/// answer holds.
pub const CONSEQUENCE: &str = "Until you say yes, no chat runs as it and no model is given its text. \
    In a chat it still asks before a change, and in a project's task it edits a copy of its own \
    without asking. Your answer is kept, also for the acton-ai command, and you are asked again \
    when the file changes.";

/// The same of one that has only some of the tools.
pub const ONLY_THESE: &str = "It has no other tool. In a chat it still asks before a change. In a \
    project's task it edits a copy of its own without asking.";

/// What an agent does before it changes a file.
pub const ASKS: &str = "In a chat it still asks before a change. In a project's task it edits a \
    copy of its own without asking.";

/// What the person is asked about an agent that stands as `standing` says.
pub fn question(agent: &AgentFile, standing: Standing) -> String {
    let name = one_line(&agent.name, LINE_MAX);
    match standing {
        Standing::Changed { was: Answer::Use } => {
            format!("The agent {name} has changed since you said yes. Use it as it is now?")
        }
        Standing::Changed {
            was: Answer::LeaveOut,
        } => format!("The agent {name} has changed since you left it out. Use it now?"),
        Standing::Answered(Answer::LeaveOut) => {
            format!("You left out the agent {name}. Use it now?")
        }
        Standing::Unread => {
            format!("What you said about the agent {name} could not be read. Use it?")
        }
        _ => format!("Use the agent {name}?"),
    }
}

/// Why a file is no agent.
pub fn problem(problem: &AgentProblem) -> String {
    sentence(&problem.why.to_string())
}

/// A reason in the engine's words, as a sentence with nothing hidden in it.
pub fn sentence(why: &str) -> String {
    let why = make_safe(why);
    let mut letters = why.chars();
    let first = letters.next().map(|first| first.to_uppercase().to_string());
    let said = format!("{}{}", first.unwrap_or_default(), letters.as_str());
    let said = one_line(&said, LINE_MAX);
    if said.ends_with(['.', '…', '!', '?']) {
        said
    } else {
        format!("{said}.")
    }
}

/// What the person is asked before a file is deleted.
pub fn sure(found: &str, home: Option<&Path>, path: &Path) -> String {
    format!(
        "Delete {found}? Its file {} is gone for good then. Chats that already use it keep it.",
        place_of(path, home)
    )
}

/// Why nothing came of a change, or `None` when it was made.
pub fn went_wrong(outcome: &Outcome) -> Option<String> {
    match outcome {
        Outcome::Saved(_) | Outcome::Removed | Outcome::Answered(_) => None,
        Outcome::NotChanged(AgentChangeError::ChangedSince { .. }) => {
            Some("Not done: the file was changed outside the app in the meantime.".to_owned())
        }
        Outcome::NotChanged(why) => Some(format!(
            "Nothing was changed. {}",
            sentence(&why.to_string())
        )),
        Outcome::NotAnswered(why) => Some(format!("That was not kept. {}", sentence(why))),
        Outcome::Unknown => {
            Some("The engine did not say whether that was done. The list shows it.".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use acton_ai::llm::ProviderConfig;

    use crate::models;

    #[test]
    fn an_agent_says_where_it_answers() {
        let there = Answering {
            offers: vec![models::scripted()],
            ..Answering::default()
        };
        let mut agent = AgentFile::new("reviewer", "Looks");
        assert_eq!(
            answers_on(&agent, &there),
            ("Answers on whatever the chat is on".to_owned(), true)
        );
        agent.provider = Some(there.offers[0].provider.clone());
        let (says, is_there) = answers_on(&agent, &there);
        assert!(is_there && says.ends_with("in the app"), "{says}");
        agent.provider = Some("evil\u{202e}".to_owned());
        let (says, is_there) = answers_on(&agent, &there);
        assert!(!is_there && says.contains("not set up here"));
        assert!(!says.contains('\u{202e}'));
    }

    #[test]
    fn a_further_model_of_a_provider_that_is_there_is_set_up() {
        let hosted = ProviderConfig::openai("k").with_model("gpt-5.5");
        let there = Answering {
            offers: Vec::new(),
            listed: Arc::from([ProviderInfo::of("chatgpt", &hosted)]),
        };
        let mut agent = AgentFile::new("reviewer", "Looks");
        agent.provider = Some("chatgpt/gpt-6-luna".to_owned());
        let (says, is_there) = answers_on(&agent, &there);
        assert!(is_there, "{says}");
        assert!(says.starts_with("Answers on gpt-6-luna, at "), "{says}");
        agent.provider = Some("elsewhere/gpt-6-luna".to_owned());
        assert!(!answers_on(&agent, &there).1);
    }

    #[test]
    fn a_question_says_what_the_person_said_before() {
        let agent = AgentFile::new("porter\u{202e}", "Moves");
        let asks = |standing| question(&agent, standing);
        assert!(!asks(Standing::Unread).contains('\u{202e}'));
        let changed = Standing::Changed { was: Answer::Use };
        assert!(asks(changed).contains("changed since you said yes"));
        let left_out = Standing::Answered(Answer::LeaveOut);
        assert!(asks(left_out).starts_with("You left out"));
    }

    #[test]
    fn no_tools_is_told_apart_from_every_tool() {
        let mut agent = AgentFile::new("reviewer", "Looks");
        assert_eq!(may_use(&agent), "May use every tool the chat has");
        agent.tools = Some(Vec::new());
        assert_eq!(may_use(&agent), "May use no tools");
        assert_eq!(held_to(&agent).as_deref(), Some("no tools"));
        agent.tools = Some(vec!["grep".to_owned(), "glob".to_owned()]);
        assert_eq!(may_use(&agent), "May use grep, glob");
        assert_eq!(held_to(&agent).as_deref(), Some("held to 2 tools"));
        agent.tools = None;
        assert_eq!(held_to(&agent), None);
    }

    #[test]
    fn a_reason_becomes_a_sentence() {
        assert_eq!(sentence("the name is taken"), "The name is taken.");
        assert_eq!(sentence("Really?"), "Really?");
    }
}
