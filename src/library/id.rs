//! The name of a saved chat.

use std::fmt;
use std::str::FromStr;

use mti::prelude::*;

/// Names one chat, in the window and in the store.
///
/// The store knows a session by its name, and a name cannot be changed. So
/// the name is this identifier and never the title a person gives a chat.
/// It also tells the app's own sessions from anything else in the file:
/// only a name that parses as one of these is shown as a chat, and only
/// such a session is ever deleted.
///
/// Example: `chat_01h455vb4pex5vsknk084sn02q`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChatId(MagicTypeId);

impl ChatId {
    /// The TypeID prefix for chats.
    pub const PREFIX: &'static str = "chat";

    /// A fresh, time-sortable identifier.
    #[must_use]
    pub fn new() -> Self {
        Self(Self::PREFIX.create_type_id::<V7>())
    }

    /// The chat a session's name stands for, if the session is one of the
    /// app's chats.
    #[must_use]
    pub fn of_session(name: &str) -> Option<Self> {
        let id = MagicTypeId::from_str(name).ok()?;
        (id.prefix().as_str() == Self::PREFIX).then_some(Self(id))
    }
}

impl Default for ChatId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ChatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_is_found_again_by_the_name_of_its_session() {
        let chat = ChatId::new();
        let name = chat.to_string();

        assert!(name.starts_with("chat_"));
        assert_eq!(ChatId::of_session(&name), Some(chat));
    }

    #[test]
    fn a_session_something_else_made_is_not_a_chat() {
        // A name a person gave a session of the command line tool.
        assert_eq!(ChatId::of_session("main"), None);
        assert_eq!(ChatId::of_session("my-project-2"), None);
        // Another kind of identifier, however well formed.
        assert_eq!(ChatId::of_session("entry_01h455vb4pex5vsknk084sn02q"), None);
        // The prefix alone, or with something that is no identifier.
        assert_eq!(ChatId::of_session("chat"), None);
        assert_eq!(ChatId::of_session("chat_notes"), None);
        assert_eq!(ChatId::of_session(""), None);
    }
}
