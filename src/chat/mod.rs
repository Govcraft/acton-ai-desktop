//! One conversation: its state machine and the actors that run it.

mod back;
mod checking;
pub mod drawing;
pub mod front;
mod intent;
mod look;
pub mod noted;
mod outbox;
pub mod proposal;
mod room;
mod running;
pub mod state;
pub mod tools;

pub use back::{Back, Came, Offer, Stands, Went};
pub use checking::{Checking, Keeping, Proposing, Which};
pub use intent::Intent;
pub use look::WasSent;
pub use proposal::{About, Proposal, Verdict};
pub use room::Room;
pub use running::{Batch, Over, Planning, Running, Stage, fits};
pub use state::{
    ChatView, Ending, EntryId, LiveView, NotSent, NotTaken, Receipt, Retry, Returned, Role, Row,
    RunningView, Said, Step, WentWithout,
};
pub use tools::{Answer, ApprovalId, Consent, Progress, Shortened, ToolCall};

/// The messages that wait for their turn, by the engine's rules for them.
/// Each has the name of the row it gets when it goes.
pub type Queue = acton_ai::input::MessageQueue<EntryId>;
