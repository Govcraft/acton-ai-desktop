//! The window: everything GPUI draws.
//!
//! Data flows one way. The actors publish the conversation, the window
//! draws exactly that, and what the person does goes back as an
//! intent. The window keeps no copy of the conversation to edit and decides
//! nothing about it.

mod account;
mod agents;
mod alone;
mod back;
mod calling;
mod calls;
mod came;
mod chat_lines;
mod check;
mod choice;
mod chrome;
mod code;
mod copied;
mod copy;
mod drops;
mod enter;
mod escape;
mod facts;
mod first_model;
mod format;
mod found;
mod going;
mod guidance;
mod help;
mod in_the_way;
mod kept;
mod kept_file;
mod leaving;
mod mentions;
mod more;
mod moved;
mod named;
mod others;
mod own_command;
mod page;
mod picker;
mod pictures;
mod plan;
mod press;
mod projects;
mod proposal;
mod put_by;
mod queued;
mod reading;
mod reason;
mod remedy;
mod remembered;
mod reported;
mod reveal;
mod scrolls;
mod searching;
mod sections;
mod sent;
mod settings;
mod setup;
mod shell;
mod sidebar;
mod skills;
mod to_answer;
mod transcript;
mod turns;
mod window;
mod wordmark;

pub use calling::APP_NAME;
pub use setup::SetupNeeded;
pub use shell::{Shell, Start};
pub use window::{ChatWindow, init};
