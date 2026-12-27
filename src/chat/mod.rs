//! One conversation: its state machine and the actors that run it.

mod back;
pub(crate) mod command;
pub mod drawing;
pub mod front;
mod keys;
mod look;
pub mod noted;
mod outbox;
pub mod proposal;
mod questions;
pub mod session;
pub mod state;
pub mod tools;
mod turn;

pub use back::{
    Back, Did, Done, Going, Leaving, NotDone, Offer, PutFile, Stands, left_unseen, offer,
};
pub use look::WasSent;
pub use proposal::{About, Proposal, Verdict};
pub use session::Intent;
pub use state::{
    ChatView, Ending, EntryId, LiveView, Receipt, Retry, Role, Row, RunningView, Said, Step,
};
pub use tools::{Answer, ApprovalId, Consent, Progress, Shortened, ToolCall};

/// The messages that wait for their turn, by the engine's rules for them.
/// Each has the name of the row it gets when it goes.
pub type Queue = acton_ai::input::MessageQueue<EntryId>;
