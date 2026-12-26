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

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::config::ActonAIConfig;
use acton_ai::memory::{FactInQuestion, FactStoreConfig, MemoryNews, MemoryTold};

pub use chat::{ForChat, Remembering, open};

use crate::library::place::Facts;
use crate::trust::{self, Reach};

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
    /// `None` where the tools work inside that folder: closing it would
    /// leave them nothing to work on.
    #[must_use]
    pub fn closed_to(&self, tools: Option<&Path>) -> Option<PathBuf> {
        let kept = self.kept()?.file()?.parent()?.to_path_buf();
        let inside = trust::reach(tools?, std::slice::from_ref(&kept)) == Reach::Inside;
        (!kept.as_os_str().is_empty() && !inside).then_some(kept)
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

impl From<FactInQuestion> for InQuestion {
    fn from(found: FactInQuestion) -> Self {
        Self {
            now: Arc::from(found.now.content),
            becomes: found.becomes.map(Arc::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(file: &str) -> Wanted {
        Wanted::On(FactStoreConfig::at(file))
    }

    #[test]
    fn a_setup_that_turns_it_off_wins() {
        let facts = FactStoreConfig::at("/data/m.db");
        let barred = at("/data/m.db").allowed_by(false);
        assert_eq!(barred, Wanted::Barred(facts));
        // The tools stay out of the facts all the same.
        assert_eq!(
            barred.closed_to(Some(Path::new("/work"))),
            Some(PathBuf::from("/data"))
        );
        assert_eq!(at("/data/m.db").allowed_by(true), at("/data/m.db"));
        // A run without it says so, whatever the setup has.
        assert_eq!(Wanted::default().allowed_by(false), Wanted::default());
    }

    #[test]
    fn the_folder_of_the_facts_is_closed_to_the_tools() {
        let closed = |tools: Option<&str>| at("/data/m.db").closed_to(tools.map(Path::new));

        assert_eq!(closed(Some("/work")), Some(PathBuf::from("/data")));
        // The facts lie inside the folder the tools work in.
        assert_eq!(closed(Some("/")), Some(PathBuf::from("/data")));
        assert_eq!(closed(Some("/data")), None);
        assert_eq!(closed(Some("/data/project")), None);
        assert_eq!(closed(None), None);
    }

    #[test]
    fn facts_that_are_in_no_file_close_no_folder() {
        let unsaved = Wanted::On(FactStoreConfig::in_memory());

        assert_eq!(unsaved.closed_to(Some(Path::new("/work"))), None);
        assert_eq!(Wanted::default().closed_to(Some(Path::new("/work"))), None);
    }

    #[test]
    fn a_persons_own_run_uses_the_facts_of_the_command() {
        let mut config = ActonAIConfig::default();
        let persistence = config.persistence.get_or_insert_default();
        persistence.memory_path = Some("/elsewhere/facts.db".to_owned());

        let Wanted::On(facts) = wanted(Facts::Shared, || Ok(Some(config))) else {
            panic!("the run has memory");
        };
        assert_eq!(facts.file(), Some(Path::new("/elsewhere/facts.db")));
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
