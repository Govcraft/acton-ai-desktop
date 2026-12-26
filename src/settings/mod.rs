//! What the engine runs on, as the engine itself lists it.
//!
//! Every engine has a configuration keeper: the actor that holds what the
//! setup said, with every credential taken out, and announces each change
//! to it. The app asks the keeper and draws the answer. It keeps no list
//! of settings of its own, so what the window shows is what the engine
//! holds and not a file that happens to be nearby.
//!
//! - [`state`] is what the window is shown: the keys, the keeper's
//!   revision, and a record of the changes announced in this run. It is a
//!   pure function of what the keeper said.
//! - [`actor`] is the one owner of that state. It asks the keeper by
//!   message, hears each change through the engine's broker, and publishes
//!   the view.

pub mod actor;
pub mod here;
pub mod state;

pub use actor::{Feed, Start, configure};
pub use here::here;
pub use state::{
    By, Change, Entry, Group, Kept, Listing, Next, SettingsState, SettingsView, Was, grouped,
};
