//! Acton AI for the desktop: the `acton-ai` engine behind a GPUI window.
//!
//! The crate has two halves and one bridge between them.
//!
//! - Behind the window, [`engine`] starts the `acton-ai` engine and the app's
//!   own actors. The engine's own session ([`acton_ai::session`]) owns each
//!   conversation and is the only thing that changes it. One [`chat::front`]
//!   actor stands between it and the window: it carries what the person does,
//!   in order, and publishes what [`chat::drawing`] makes of the session's
//!   view.
//! - In front, [`ui`] draws exactly what is published and sends back what the
//!   person does.
//! - [`bridge`] is the only connection between the two.
//! - [`settings`] shows what the engine runs on: one actor asks the engine's
//!   configuration keeper, hears each change, and publishes what the window
//!   lists.
//! - [`instructions`] says which `AGENTS.md` files steer the model: the
//!   ones the person was shown and said yes to, and their own.
//! - [`mention`] finds the files of the project for an `@` in a message, and
//!   reads the pictures a message names as it is sent.
//! - [`first_model`] is the choosing of a model where none is set up. The
//!   engine's own actors keep it, look at the machine and write the setup
//!   file. They run only while there is something to choose.
//! - [`evals`] asks a project's kept questions again and says which of the
//!   answers are wrong now.
//! - [`own_command`] knows what the person ran themself by starting a line
//!   with `!`: what it printed, how it ended, and the note a saved chat has
//!   of it.
//! - [`plan_first`] has the switch for a plan before anything is changed,
//!   and the commands about one that do something now.
//! - [`options`] reads the command line.
//! - [`library`] keeps the chats, in the engine's own store on a file of the
//!   app's. It lives as long as the app, beside whichever engine runs.
//!
//! `ARCHITECTURE.md` in the repository has the actor tree and follows one
//! streamed turn from the key press to the receipt.

pub mod account;
pub mod agents;
pub mod between;
pub mod bridge;
pub mod calling;
pub mod caps;
pub mod catalog;
pub mod chat;
pub mod checks;
pub mod console;
pub mod copies;
pub mod diff;
pub mod engine;
pub mod engines;
pub mod evals;
pub mod first_model;
#[cfg(test)]
mod hard_end;
pub mod home;
pub mod instructions;
pub mod library;
pub mod memory;
pub mod mention;
pub mod missing;
pub mod models;
pub mod moving;
pub mod number;
pub mod open_chats;
pub mod opening;
pub mod options;
pub mod own_command;
pub mod own_model;
pub mod plan_first;
pub mod program_end;
pub mod projects;
pub mod records;
pub mod roster;
pub mod scripted;
pub mod servers;
pub mod settings;
pub mod setup;
pub mod skills;
pub mod spent;
pub mod tasks;
pub mod their_path;
pub mod theme;
pub mod trust;
pub mod typed;
pub mod ui;
mod whole_file;
