//! One conversation: its state machine and the actors that run it.

pub mod gate;
pub mod noted;
pub mod session;
pub mod state;
pub mod tools;
mod turn;

pub use session::Intent;
pub use state::{ChatView, Ending, EntryId, LiveView, Receipt, Role, Row, Step};
pub use tools::{Answer, ApprovalId, Consent, Progress, Shortened, ToolCall};
