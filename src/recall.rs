//! Going back through the messages the person sent earlier.
//!
//! It is the list a shell has behind its Up key: the message before, the
//! one before that, and with Down the way back to what was being written.
//! Nothing here knows about a key or a text box. Whoever has the box asks
//! for the next text, and says when the person changed what stands in it.

use std::sync::Arc;

/// Where the person is among their earlier messages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recall {
    /// The message that stands in the box, by its place from the oldest,
    /// and what was being written before the first of them came back.
    shown: Option<(usize, String)>,
}

impl Recall {
    /// The message before the one that stands in the box, and from a box
    /// with something new in it the last one. `None` at the oldest.
    ///
    /// `written` is what is in the box now. It comes back at the end of
    /// the way down.
    pub fn older<'a>(&mut self, sent: &'a [Arc<str>], written: &str) -> Option<&'a str> {
        let at = self.shown.as_ref().map_or(sent.len(), |(at, _)| *at);
        let before = at.checked_sub(1)?;
        let text = sent.get(before)?;
        let draft = self
            .shown
            .take()
            .map_or_else(|| written.to_owned(), |(_, draft)| draft);
        self.shown = Some((before, draft));
        Some(text)
    }

    /// The message after the one that stands in the box, and after the
    /// last one what was being written. `None` when none of the earlier
    /// ones stands there.
    pub fn newer(&mut self, sent: &[Arc<str>]) -> Option<String> {
        let (at, draft) = self.shown.take()?;
        let after = at + 1;
        let Some(text) = sent.get(after) else {
            return Some(draft);
        };
        self.shown = Some((after, draft));
        Some(text.to_string())
    }

    /// The person changed what stands in the box, or sent it: it is
    /// something new now.
    pub fn forget(&mut self) {
        self.shown = None;
    }
}

/// Messages in the order they were sent, as the list to go back through:
/// one that was sent several times in a row is there once.
#[must_use]
pub fn list(sent: impl IntoIterator<Item = Arc<str>>) -> Vec<Arc<str>> {
    let mut list: Vec<Arc<str>> = sent.into_iter().collect();
    list.dedup();
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(texts: &[&str]) -> Vec<Arc<str>> {
        list(texts.iter().map(|text| Arc::from(*text)))
    }

    #[test]
    fn the_way_up_and_back_down_ends_at_the_draft() {
        let sent = sent(&["one", "two"]);
        let mut recall = Recall::default();

        assert_eq!(recall.older(&sent, "a draft"), Some("two"));
        assert_eq!(recall.older(&sent, "two"), Some("one"));
        assert_eq!(recall.older(&sent, "one"), None);
        assert_eq!(recall.newer(&sent).as_deref(), Some("two"));
        assert_eq!(recall.newer(&sent).as_deref(), Some("a draft"));
        assert_eq!(recall.newer(&sent), None);
    }

    #[test]
    fn a_message_that_was_changed_is_a_new_draft() {
        let sent = sent(&["one", "two"]);
        let mut recall = Recall::default();
        recall.older(&sent, "");
        recall.older(&sent, "two");
        recall.forget();

        assert_eq!(recall.newer(&sent), None);
        assert_eq!(recall.older(&sent, "one more"), Some("two"));
        assert_eq!(recall.newer(&sent).as_deref(), Some("one more"));
    }

    #[test]
    fn a_message_sent_meanwhile_comes_after_the_one_shown() {
        let before = sent(&["one", "two"]);
        let mut recall = Recall::default();
        recall.older(&before, "");
        let after = sent(&["one", "two", "three"]);

        assert_eq!(recall.newer(&after).as_deref(), Some("three"));
    }

    #[test]
    fn nothing_was_sent_yet() {
        let mut recall = Recall::default();

        assert_eq!(recall.older(&[], "a draft"), None);
        assert_eq!(recall.newer(&[]), None);
    }

    #[test]
    fn the_same_message_in_a_row_is_there_once() {
        let all = sent(&["ls", "ls", "pwd", "ls"]);
        let all: Vec<&str> = all.iter().map(|text| &**text).collect();

        assert_eq!(all, ["ls", "pwd", "ls"]);
    }
}
