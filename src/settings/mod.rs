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
//!   the view. A change the person asks for on the page goes through it to
//!   the keeper, in the person's name.
//! - [`held`] is a change the keeper holds until the person has typed a
//!   word, and how the word is kept from every log.
//! - [`mod@here`] says what the window does where it does not go by a
//!   setting, and what the page offers to do about each.

pub mod actor;
pub mod held;
pub mod here;
pub mod state;

pub use actor::{ANSWER_DEADLINE, Feed, Intent, Intents, Start, configure};
pub use held::{ForEyes, Held};
pub use here::{APPROVAL, Offer, Picked, back, here, offer};
pub use state::{
    ASK_AGAIN, Asked, Back, By, Came, Change, Choice, Entry, FileNews, Found, GIVEN_BACK, Group,
    Keep, Kept, Listing, NOT_KNOWN, Next, NotTaken, Price, READ_AT_A_START, SIGN_IN_CAP,
    SettingsState, SettingsView, Standing, Takes, Value, Was, grouped,
};
