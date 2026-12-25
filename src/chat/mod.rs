//! One conversation: its state machine and the actors that run it.

pub mod session;
pub mod state;
mod turn;

pub use session::Intent;
pub use state::{ChatView, Ending, EntryId, LiveView, Receipt, Role, Row, Step};
