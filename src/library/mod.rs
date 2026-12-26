//! The saved chats.
//!
//! The engine's own store keeps them, in a file of the app's. This module
//! is the app's side of that: which sessions in the file are chats
//! ([`id`]), where the file is ([`place`]), and what is saved, listed and
//! deleted when ([`state`]).

pub mod id;
pub mod place;
pub mod state;

pub use id::ChatId;
pub use place::{Place, Unsaved};
pub use state::{Keeps, LibraryView, Listed, Notice, Turn};
