//! What the person has agents do in their projects.
//!
//! A task is a chat that one agent runs, in a worktree of its own where it
//! changes files. The engine's [`ProjectWork`] has the tasks of one project
//! and says how each stands. This is the app's part, with no window in it:
//!
//! - [`state`] is what a window is shown: the projects that were opened,
//!   each with its tasks, and what came of what the person asked for.
//! - [`actor`] is the one owner of that. It opens a project when the person
//!   does, asks [`ProjectWork`] by message, and publishes the view.
//! - [`chat`] is a task's chat as a window draws it. It is the drawing of
//!   any other chat, over the session that the task has.
//!
//! Tasks go on whichever chat is in front, so there is one owner of them for
//! all engines ([`crate::home::Home`]).
//!
//! [`ProjectWork`]: acton_ai::projects::work::ProjectWork

use std::path::PathBuf;

pub mod actor;
pub mod chat;
mod id;
pub mod state;

pub use actor::{Feed, Intent, Intents, Setup};
pub use chat::TaskChat;
pub use id::OrderId;
pub use state::{COORDINATOR, Differs, Done, NotDone, Order, TasksView};

/// Where a run keeps the tasks of the person's projects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    /// What is known of each task, and their chats.
    pub tasks: PathBuf,
    /// The worktrees they work in.
    pub worktrees: PathBuf,
}

/// A window's ends of the tasks.
#[derive(Clone, Debug)]
pub struct Bridge {
    /// Where the window says what the person does.
    pub intents: Intents,
    /// Where it reads how the tasks stand.
    pub feed: Feed,
}
