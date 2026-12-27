//! What the model remembers about a project from one chat to the next.
//!
//! The engine keeps the facts and has every rule about them: which project
//! a folder belongs to, how many facts fit the model's window, what is news
//! to a chat, and the tools a model saves, corrects and forgets facts with.
//! The app shares them with the `acton-ai` command: a fact saved in one is
//! known in the other. What is here is what the app adds to that. It says
//! which facts a run uses, why a chat has none, and what a window shows.
//!
//! Nothing here draws anything.

mod chat;
pub mod desk;
pub mod facts;

use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::config::ActonAIConfig;
use acton_ai::memory::{
    FactStoreConfig, MEMORY_FORGET_TOOL, MEMORY_UPDATE_TOOL, MemoryNews, MemoryTold,
};
use serde_json::Value;

pub use chat::{ForChat, Remembering, open};

use crate::library::place::Facts;

/// Why a chat has no project memory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Off {
    /// This run was started without it, as the built-in model is.
    #[default]
    ThisRun,
    /// The setup turns it off.
    Setup,
    /// The model works in no folder, so there is no project.
    NoFolder,
    /// The model's window of this many tokens has no room for it.
    SmallWindow(usize),
    /// The facts could not be opened, for the reason given.
    Unopened(Arc<str>),
}

/// Whether a chat uses project memory, and which facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// The facts this names.
    On(FactStoreConfig),
    /// None, because the setup turns it off. Other chats use the facts this
    /// names.
    Barred(FactStoreConfig),
    /// None.
    Off(Off),
}

impl Default for Wanted {
    fn default() -> Self {
        Self::Off(Off::ThisRun)
    }
}

impl Wanted {
    /// The same, unless the setup turns it off.
    #[must_use]
    pub fn allowed_by(self, setup: bool) -> Self {
        match self {
            Self::On(facts) if !setup => Self::Barred(facts),
            wanted => wanted,
        }
    }

    /// Where the facts are, also for a chat that uses none of them: the
    /// person can go through them all the same.
    #[must_use]
    pub const fn kept(&self) -> Option<&FactStoreConfig> {
        match self {
            Self::On(facts) | Self::Barred(facts) => Some(facts),
            Self::Off(_) => None,
        }
    }

    /// The folder the facts are kept in, which no tool may touch. A fact is
    /// read by every later chat about the project, so a model changes one
    /// only through the memory tools, where the person sees what it says.
    /// That holds in a chat that uses none of the facts too.
    ///
    /// `None` for facts that are in no file.
    #[must_use]
    pub fn kept_in(&self) -> Option<PathBuf> {
        let folder = self.kept()?.file()?.parent()?;
        (!folder.as_os_str().is_empty()).then(|| folder.to_path_buf())
    }
}

/// Which facts a run uses.
///
/// `command` reads the `acton-ai` command's own configuration: `Ok(None)`
/// when it has none. The command can be told to keep its facts elsewhere,
/// and the app finds them there. It is asked only where the run shares the
/// command's facts.
#[must_use]
pub fn wanted(
    facts: Facts,
    command: impl FnOnce() -> Result<Option<ActonAIConfig>, Arc<str>>,
) -> Wanted {
    match facts {
        Facts::Shared => match command() {
            Ok(config) => Wanted::On(FactStoreConfig::shared(&config.unwrap_or_default(), None)),
            Err(why) => Wanted::Off(Off::Unopened(why)),
        },
        Facts::File(file) => Wanted::On(FactStoreConfig::at(file)),
        Facts::Unsaved => Wanted::On(FactStoreConfig::in_memory()),
    }
}

/// What a window shows of a chat's memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryView {
    /// The chat has it.
    On(Given),
    /// It has none.
    Off(Off),
}

impl Default for MemoryView {
    fn default() -> Self {
        Self::Off(Off::ThisRun)
    }
}

/// What the model was given when the chat was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Given {
    /// The project's folder. The one the tools work in can be inside it.
    pub project: PathBuf,
    /// How many facts are saved about the project.
    pub saved: usize,
    /// How many of them did not fit.
    pub left_out: usize,
}

impl Given {
    /// What `told` says about the project in `project`.
    #[must_use]
    pub fn of(project: PathBuf, told: &MemoryTold) -> Self {
        Self {
            project,
            saved: told.saved,
            left_out: told.left_out,
        }
    }
}

/// What became of the look at memory before a question went out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// Something changed since the model was last told, and it was told.
    News {
        /// How many facts are new.
        saved: usize,
        /// How many read otherwise now.
        corrected: usize,
        /// How many are gone.
        forgotten: usize,
    },
    /// The model was told that something changed, in these words of the
    /// engine's, which are for the model. How much changed is not known.
    Told(Arc<str>),
    /// It could not be found out, for the reason given. The question went
    /// out all the same.
    Failed(Arc<str>),
}

impl From<&MemoryNews> for Checked {
    fn from(news: &MemoryNews) -> Self {
        Self::News {
            saved: news.saved.len(),
            corrected: news.changed.len(),
            forgotten: news.forgotten.len(),
        }
    }
}

/// What an answer's row says about memory, besides its calls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Beside {
    /// The look at memory before the question, where there is something to
    /// say about it.
    pub checked: Option<Checked>,
    /// The answer speaks of a change to memory, and the turn made none.
    pub unchanged: bool,
}

/// The fact a call would correct or forget, as the store has it. The model
/// names a fact by its ID, which does not tell a person what they agree to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InQuestion {
    /// What it says now.
    pub now: Arc<str>,
    /// What it would say. `None` where the text stays or the fact goes.
    pub becomes: Option<Arc<str>>,
}

/// The names the engine's approval desk shows a fact's text under among the
/// arguments of a call: what it says, where the call leaves the text alone
/// or forgets it.
const FACT: &str = "fact";
/// What it says before a correction.
const FACT_WAS: &str = "fact was";
/// What it says after one. The desk shows it in the place of the argument
/// that the model gave the new text in.
const FACT_WILL_BE: &str = "fact will be";
/// That argument.
const NEW_TEXT: &str = "content";

/// Splits what the engine's approval desk shows of a call into the
/// arguments the model gave and the fact the call is about.
///
/// The desk takes arguments of these names out of a call before it adds its
/// own, so what is found here is what the store says and never what a model
/// wrote. That holds for the two tools that change a fact. The arguments of
/// any other call are left as they are, and so are those of a call whose
/// fact the store did not say in time.
#[must_use]
pub fn lifted_fact(tool: &str, mut arguments: Value) -> (Value, Option<InQuestion>) {
    if ![MEMORY_UPDATE_TOOL, MEMORY_FORGET_TOOL].contains(&tool) {
        return (arguments, None);
    }
    let Some(shown) = arguments.as_object_mut() else {
        return (arguments, None);
    };
    let mut taken = |name: &str| match shown.remove(name) {
        Some(Value::String(text)) => Some(text),
        _ => None,
    };
    let (says, was, will_be) = (taken(FACT), taken(FACT_WAS), taken(FACT_WILL_BE));
    let becomes = will_be.as_deref().map(Arc::from);
    if let Some(text) = will_be {
        shown.insert(NEW_TEXT.to_owned(), Value::String(text));
    }
    let fact = was.or(says).map(|now| InQuestion {
        now: Arc::from(now),
        becomes,
    });
    (arguments, fact)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_fact_is_lifted_out_of_what_the_desk_shows() {
        let fact = |becomes: Option<&str>| {
            Some(InQuestion {
                now: Arc::from("It is grey."),
                becomes: becomes.map(Arc::from),
            })
        };
        // A correction: the new text goes back to where the model gave it.
        assert_eq!(
            lifted_fact(
                MEMORY_UPDATE_TOOL,
                json!({ "id": "a", "fact was": "It is grey.", "fact will be": "It is pied." })
            ),
            (
                json!({ "id": "a", "content": "It is pied." }),
                fact(Some("It is pied."))
            )
        );
        // One of the tags alone, and a fact that goes.
        for (tool, given) in [
            (MEMORY_UPDATE_TOOL, json!({ "id": "a", "tags": ["cat"] })),
            (MEMORY_FORGET_TOOL, json!({ "id": "a" })),
        ] {
            let mut shown = given.clone();
            shown["fact"] = json!("It is grey.");
            assert_eq!(lifted_fact(tool, shown), (given, fact(None)), "{tool}");
        }
    }

    #[test]
    fn a_call_with_no_fact_to_show_stays_as_it_is() {
        for (tool, given) in [
            // The store did not answer in time.
            (
                MEMORY_UPDATE_TOOL,
                json!({ "id": "a", "content": "It is pied." }),
            ),
            (MEMORY_FORGET_TOOL, Value::Null),
            // Another tool may have an argument of that name.
            ("add_note", json!({ "fact": "It is grey." })),
        ] {
            assert_eq!(lifted_fact(tool, given.clone()), (given, None), "{tool}");
        }
    }

    fn at(file: &str) -> Wanted {
        Wanted::On(FactStoreConfig::at(file))
    }

    #[test]
    fn a_setup_that_turns_it_off_wins() {
        let facts = FactStoreConfig::at("/data/m.db");
        let barred = at("/data/m.db").allowed_by(false);
        assert_eq!(barred, Wanted::Barred(facts));
        // The tools stay out of the facts all the same.
        assert_eq!(barred.kept_in(), Some(PathBuf::from("/data")));
        assert_eq!(at("/data/m.db").allowed_by(true), at("/data/m.db"));
        // A run without it says so, whatever the setup has.
        assert_eq!(Wanted::default().allowed_by(false), Wanted::default());
    }

    #[test]
    fn facts_that_are_in_no_file_close_no_folder() {
        let unsaved = Wanted::On(FactStoreConfig::in_memory());

        assert_eq!(at("/data/m.db").kept_in(), Some(PathBuf::from("/data")));
        assert_eq!(at("m.db").kept_in(), None);
        assert_eq!(unsaved.kept_in(), None);
        assert_eq!(Wanted::default().kept_in(), None);
    }

    #[test]
    fn a_persons_own_run_uses_the_facts_of_the_command() {
        let mut config = ActonAIConfig::default();
        let persistence = config.persistence.get_or_insert_default();
        persistence.memory_path = Some("/elsewhere/facts.db".to_owned());

        let Wanted::On(facts) = wanted(Facts::Shared, || Ok(Some(config))) else {
            panic!("the run has memory");
        };
        assert_eq!(
            facts.file(),
            Some(std::path::Path::new("/elsewhere/facts.db"))
        );
    }

    #[test]
    fn a_trial_never_asks_where_the_commands_facts_are() {
        let not_asked = || -> Result<Option<ActonAIConfig>, Arc<str>> {
            panic!("a trial has facts of its own");
        };

        assert_eq!(
            wanted(Facts::File(PathBuf::from("/trial/m.db")), not_asked),
            at("/trial/m.db")
        );
        assert_eq!(
            wanted(Facts::Unsaved, not_asked),
            Wanted::On(FactStoreConfig::in_memory())
        );
    }

    #[test]
    fn a_setup_of_the_command_that_cannot_be_read_is_said() {
        let why: Arc<str> = Arc::from("it cannot be read");

        assert_eq!(
            wanted(Facts::Shared, || Err(Arc::clone(&why))),
            Wanted::Off(Off::Unopened(why))
        );
    }
}
