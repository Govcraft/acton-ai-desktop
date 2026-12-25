//! The window: everything GPUI draws.
//!
//! Data flows one way. The session actor publishes the conversation, the
//! window draws exactly that, and what the person does goes back as an
//! intent. The window keeps no copy of the conversation to edit and decides
//! nothing about it.

mod format;
mod transcript;
mod turns;
mod window;
mod wordmark;

pub use format::folder;
pub use window::{ChatWindow, init};
