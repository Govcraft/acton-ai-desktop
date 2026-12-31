//! The agents of the person and of a project, for a window to show, change
//! and ask about.
//!
//! An agent is a file: who it is, on which model it answers, what it may
//! use and what it is told. The engine finds those files, changes them for
//! the person and keeps what the person said about a project's
//! ([`AgentKeeper`]). This is the app's part, with no window in it:
//!
//! - [`state`] is what a window is shown: the agents, and what came of what
//!   the person did. It is a pure function of both.
//! - [`actor`] is the one owner of that state. It asks the engine's keeper
//!   by message, and publishes the view.
//! - [`draft`] is a file that is being changed, as a form or as text.
//!
//! Nobody watches the folders. They are looked at when the engine starts and
//! when the person opens something that lists the agents.
//!
//! [`AgentKeeper`]: acton_ai::agents::AgentKeeper

use std::path::{Path, PathBuf};

use acton_ai::agents::AgentFolders;

pub mod actor;
pub mod draft;
mod id;
pub mod state;

pub use actor::{Feed, Intent, Intents, Start, configure};
pub use id::ChangeId;
pub use state::{AgentsView, Outcome};

/// The person's own agents, in their home folder.
const OWN: [&str; 2] = [".agents", "agents"];

/// Where the agents are, and what the person said about a project's. By
/// default there are none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// The file with what the person answered about a project's files.
    /// With `None` nothing of a project can be used, so it is not looked
    /// at.
    pub answers: Option<PathBuf>,
    /// The folder of the person's own agents. `None` leaves them out.
    pub own: Option<PathBuf>,
}

impl Places {
    /// The folder the answers are kept in, which no tool may write to.
    #[must_use]
    pub fn kept_in(&self) -> Option<&Path> {
        self.answers.as_deref()?.parent()
    }

    /// The folders the engine looks in for a chat about `folder`.
    pub(crate) fn folders(&self, folder: Option<&Path>) -> AgentFolders {
        let folders = AgentFolders::new(self.answers.clone().unwrap_or_default());
        let folders = match &self.own {
            Some(own) => folders.with_own_in(own),
            None => folders,
        };
        match folder.filter(|_| self.answers.is_some()) {
            Some(folder) => folders.with_project(folder),
            None => folders,
        }
    }
}

/// Where a run finds agents that keeps the person's answers in the file
/// `answers`, for a person whose home folder is `home`.
///
/// Which file that is, [`crate::library::place::answers`] says.
#[must_use]
pub fn wanted(answers: Option<PathBuf>, home: Option<&Path>) -> Places {
    Places {
        answers,
        own: home.map(|home| home.join(OWN[0]).join(OWN[1])),
    }
}

/// A window's ends of the agents.
#[derive(Clone, Debug)]
pub struct Bridge {
    /// Where the window says what the person does.
    pub intents: Intents,
    /// Where it reads which agents there are.
    pub feed: Feed,
}
