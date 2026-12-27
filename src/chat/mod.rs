//! One conversation: its state machine and the actors that run it.

mod back;
mod command;
pub mod gate;
mod keys;
mod look;
pub mod noted;
pub mod proposal;
pub mod session;
pub mod state;
pub mod tools;
mod turn;

pub use back::{Back, Did, Done, Going, NotDone, Offer, PutFile, Stands, offer};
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
