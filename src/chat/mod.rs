//! One conversation: its state machine and the actors that run it.

mod command;
pub mod gate;
pub mod noted;
pub mod proposal;
pub mod queue;
pub mod session;
pub mod state;
pub mod tools;
mod turn;

pub use proposal::{About, Proposal, Verdict};
pub use queue::{Queue, Waiting};
pub use session::Intent;
pub use state::{
    ChatView, Ending, EntryId, LiveView, Receipt, Retry, Role, Row, RunningView, Step,
};
pub use tools::{Answer, ApprovalId, Consent, Progress, Shortened, ToolCall};
