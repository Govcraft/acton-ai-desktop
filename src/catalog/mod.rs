//! Every model a provider has, and having one more of them answer.
//!
//! A setup names the models a person uses. The service behind a provider
//! usually has more, and the engine can ask it which, and can take one of
//! them in while it runs. This is the app's part of both, with no window
//! in it:
//!
//! - [`state`] is what a window is shown: what each service said, the
//!   model that is joining, and what came of the last one. It is a pure
//!   function of what the person did and what the engine answered.
//! - [`actor`] is the one owner of that state. It asks the engine by
//!   message, and publishes the view.
//!
//! A service is asked when the person opens the list, and at no other
//! time. A model that joined is written to the app's own setup file once
//! the person has it answer, and never to the file of the `acton-ai`
//! command.

pub mod actor;
pub mod state;

pub use actor::{Feed, Intent, Intents, Start, configure};
pub use state::{Came, Catalog, Joined, Keeping, Service, Told, Wanted};

/// A window's ends of the catalog.
#[derive(Clone, Debug)]
pub struct Bridge {
    /// Where the window says what the person does.
    pub intents: Intents,
    /// Where it reads what there is.
    pub feed: Feed,
}
