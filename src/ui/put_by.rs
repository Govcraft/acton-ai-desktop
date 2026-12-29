//! What the person wrote in a chat and did not send, while another chat is
//! open.
//!
//! Words belong to the chat they were written in. They are put by when the
//! window leaves it and stand in its message box again when it is back.
//! They are kept for as long as the app runs.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use acton_ai::mention::ReadPaste;

use super::copied::Unsent;
use crate::library::ChatId;

/// Which chat something was written in. `None` is the one in which nothing
/// was said yet: it is in no list, and there is one of it.
pub(super) type WrittenIn = Option<ChatId>;

/// What stands in a chat's message box, and what it takes to put it there
/// again.
#[derive(Clone, Debug, Default)]
pub(super) struct Unsaid {
    /// What was typed, and the messages that waited before it.
    pub(super) text: String,
    /// What the person dropped or pasted of the pictures the text names.
    pub(super) dropped: Vec<(Option<usize>, ReadPaste)>,
    /// How the text names those pictures.
    pub(super) mentions: Vec<String>,
    /// The pictures beside the text.
    pub(super) pictures: Vec<Unsent>,
    /// What the text names behind an `@` as it was in another folder.
    pub(super) names: Vec<String>,
    /// The folder the text was written in, where its names are looked for.
    pub(super) folder: Option<PathBuf>,
}

impl Unsaid {
    fn is_nothing(&self) -> bool {
        self.text.trim().is_empty() && self.pictures.is_empty()
    }
}

/// What was written in each chat the window has left.
#[derive(Debug, Default)]
pub(super) struct PutBy(HashMap<WrittenIn, Unsaid>);

impl PutBy {
    /// Puts by what was written in a chat. Nothing takes the place of what
    /// was there before, too: the person took it out.
    pub(super) fn put(&mut self, chat: WrittenIn, written: Unsaid) {
        if written.is_nothing() {
            self.0.remove(&chat);
        } else {
            self.0.insert(chat, written);
        }
    }

    /// Gives back what was written in a chat, for its message box.
    pub(super) fn take(&mut self, chat: &WrittenIn) -> Unsaid {
        self.0.remove(chat).unwrap_or_default()
    }

    /// The chats something waits in.
    pub(super) fn chats(&self) -> HashSet<WrittenIn> {
        self.0.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Unsaid {
        Unsaid {
            text: text.to_owned(),
            ..Unsaid::default()
        }
    }

    #[test]
    fn each_chat_has_its_own_words_back() {
        let (one, other) = (Some(ChatId::new()), Some(ChatId::new()));
        let mut put_by = PutBy::default();
        put_by.put(one.clone(), words("for the one"));
        put_by.put(None, words("for a new chat"));
        assert_eq!(put_by.chats(), HashSet::from([one.clone(), None]));

        assert_eq!(put_by.take(&other).text, "");
        assert_eq!(put_by.take(&one).text, "for the one");
        // They are in the message box now, and nowhere else.
        assert_eq!(put_by.take(&one).text, "");
        assert_eq!(put_by.take(&None).text, "for a new chat");
        assert!(put_by.chats().is_empty());
    }

    #[test]
    fn a_box_that_was_emptied_leaves_nothing_behind() {
        let chat = Some(ChatId::new());
        let mut put_by = PutBy::default();
        put_by.put(chat.clone(), words("one"));
        put_by.put(chat.clone(), words(" \n"));
        assert!(put_by.chats().is_empty());
        assert_eq!(put_by.take(&chat).text, "");
    }
}
