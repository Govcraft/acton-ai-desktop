//! Acton AI for the desktop: the `acton-ai` engine behind a GPUI window.
//!
//! The crate has two halves and one bridge between them.
//!
//! - Behind the window, [`engine`] starts the `acton-ai` engine and the app's
//!   own actors. One [`chat::session`] actor owns each conversation and is the
//!   only thing that changes it. What it decides is written as a pure state
//!   machine in [`chat::state`].
//! - In front, [`ui`] draws exactly what the session publishes and sends back
//!   what the person does.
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
//! - [`own_command`] knows what the person ran themself by starting a line
//!   with `!`: what it printed, how it ended, and the note a saved chat has
//!   of it.
//! - [`options`] reads the command line.
//! - [`library`] keeps the chats, in the engine's own store on a file of the
//!   app's. It lives as long as the app, beside whichever engine runs.
//!
//! `ARCHITECTURE.md` in the repository has the actor tree and follows one
//! streamed turn from the key press to the receipt.

pub mod account;
pub mod bridge;
pub mod calling;
pub mod caps;
pub mod catalog;
pub mod chat;
pub mod copies;
pub mod engine;
pub mod first_model;
pub mod instructions;
pub mod library;
pub mod memory;
pub mod mention;
pub mod missing;
pub mod models;
pub mod number;
pub mod options;
pub mod own_command;
pub mod records;
pub mod roster;
pub mod scripted;
pub mod servers;
pub mod settings;
pub mod setup;
pub mod skills;
pub mod spent;
pub mod theme;
pub mod trust;
pub mod ui;
