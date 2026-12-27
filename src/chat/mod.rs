//! One conversation: its state machine and the actors that run it.

mod back;
pub mod drawing;
pub mod front;
mod intent;
pub(crate) mod keys;
mod look;
pub mod noted;
mod outbox;
pub mod proposal;
pub mod state;
pub mod tools;

pub use back::{Back, Did, Done, Offer, PutFile, Stands, offer};
pub use intent::Intent;
pub use look::WasSent;
pub use proposal::{About, Proposal, Verdict};
pub use state::{
    ChatView, Ending, EntryId, LiveView, NotSent, Receipt, Retry, Returned, Role, Row, RunningView,
    Said, Step,
};
pub use tools::{Answer, ApprovalId, Consent, Progress, Shortened, ToolCall};

/// The messages that wait for their turn, by the engine's rules for them.
/// Each has the name of the row it gets when it goes.
pub type Queue = acton_ai::input::MessageQueue<EntryId>;
