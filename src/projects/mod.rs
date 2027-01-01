//! The projects of the person, for a window to show and change.
//!
//! A project is a file: what it is for, in which folders, who works on it,
//! where its text may be sent, and what everybody is told. The engine finds
//! those files and changes them for the person ([`ProjectKeeper`]). This is
//! the app's part, with no window in it, laid out like the one for the
//! [agents](crate::agents):
//!
//! - [`state`] is what a window is shown. It is a pure function of what
//!   happened.
//! - [`actor`] is the one owner of that state. It asks the engine's keeper
//!   by message, and publishes the view.
//! - [`draft`] is a file that is being changed, as a form or as text.
//!
//! The projects are the same in every folder, so there is one owner of them
//! for all engines ([`crate::home::Home`]).
//!
//! [`ProjectKeeper`]: acton_ai::projects::ProjectKeeper

use std::path::{Path, PathBuf};

pub mod actor;
pub mod checks;
pub mod draft;
mod id;
pub mod limit;
pub mod state;

pub use actor::{Feed, Intent, Intents};
pub use id::ChangeId;
pub use state::{Outcome, ProjectsView};

/// The person's projects, in their home folder.
const OWN: [&str; 2] = [".agents", "projects"];

/// Where a run finds the projects of a person whose home folder is `home`.
#[must_use]
pub fn folder_in(home: &Path) -> PathBuf {
    home.join(OWN[0]).join(OWN[1])
}

/// A window's ends of the projects.
#[derive(Clone, Debug)]
pub struct Bridge {
    /// Where the window says what the person does.
    pub intents: Intents,
    /// Where it reads which projects there are.
    pub feed: Feed,
}
