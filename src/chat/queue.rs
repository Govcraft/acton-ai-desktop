//! The messages that wait for their turn.
//!
//! One thing runs at a time. What the person sends meanwhile waits here,
//! oldest first, and goes when what runs has ended. These are the rules of
//! that, and they are the ones `acton-ai chat` goes by:
//!
//! - An answer that arrived, or one the person stopped, lets the next
//!   message go.
//! - An answer that failed holds all of them. With a provider that is down
//!   each would fail in its turn. The person sends the next one, and the
//!   rest follow when it is answered.
//! - A command of the person's own changes neither.
//! - A message that waits can be taken back, to be changed or dropped.
//!
//! The app adds one. A model that needs another engine takes over between
//! two turns, so the messages pause until it has. They go to that engine
//! with the chat, once whoever moves them knows that all of them are here.
//!
//! Everything in here was written by the person, in this run of the app.
//! Nothing is read back from a saved chat into it, and a command that waits
//! is still a command.

use std::sync::Arc;

use super::EntryId;

/// A message that waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    /// Names it, for whoever takes it back. It becomes the name of the row
    /// the message gets when it goes.
    pub id: EntryId,
    /// What the person wrote.
    pub text: Arc<str>,
}

/// The messages that wait, and what they wait for.
///
/// Cheap to clone: the messages are shared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Queue {
    waiting: Arc<[Waiting]>,
    held: bool,
    paused: bool,
    handed_over: bool,
    taken: Option<Waiting>,
}

impl Queue {
    /// The messages, in the order they will go.
    #[must_use]
    pub fn waiting(&self) -> &[Waiting] {
        &self.waiting
    }

    /// Whether nothing waits.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Whether the messages wait for the person to send the next one, and
    /// not only for something to end.
    #[must_use]
    pub const fn is_held(&self) -> bool {
        self.held
    }

    /// Whether the messages wait for another model to take over.
    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Whether the messages are ready to be moved to another engine:
    /// everything that was sent before the request for it is here.
    #[must_use]
    pub const fn is_handed_over(&self) -> bool {
        self.handed_over
    }

    /// The messages as another engine takes them: they wait there until
    /// they are let go, and one that was taken back stays behind. With no
    /// message there is nothing to keep, and the next one goes at once.
    #[must_use]
    pub fn carried(&self) -> Self {
        Self {
            waiting: Arc::clone(&self.waiting),
            held: self.held,
            paused: !self.is_empty(),
            handed_over: false,
            taken: None,
        }
    }

    /// The message that was taken back last. It stays here so that
    /// whoever asked for it by its name finds it, however late they look.
    #[must_use]
    pub const fn taken(&self) -> Option<&Waiting> {
        self.taken.as_ref()
    }

    /// The same messages, held. For a session that was started again: what
    /// became of the turn before is not known.
    #[must_use]
    pub fn held(self) -> Self {
        Self { held: true, ..self }
    }

    /// Puts a message behind the others.
    pub fn push(&mut self, message: Waiting) {
        self.waiting = self.waiting.iter().cloned().chain([message]).collect();
    }

    /// An answer ended. One that failed holds what waits.
    pub const fn answered(&mut self, failed: bool) {
        self.held = failed;
    }

    /// Keeps the messages until another model has taken over.
    pub const fn pause(&mut self) {
        self.paused = true;
    }

    /// Lets the messages go again. Held ones stay held.
    pub const fn resume(&mut self) {
        self.paused = false;
        self.handed_over = false;
    }

    /// Keeps the messages where they are, to be moved to another engine.
    pub const fn hand_over(&mut self) {
        self.paused = true;
        self.handed_over = true;
    }

    /// Holds the messages until the person sends the next one.
    pub const fn hold(&mut self) {
        self.held = true;
    }

    /// The next message, if one may go now.
    pub fn pop(&mut self) -> Option<Waiting> {
        if self.held || self.paused {
            return None;
        }
        let (next, rest) = self.waiting.split_first()?;
        let next = next.clone();
        self.waiting = Arc::from(rest);
        Some(next)
    }

    /// The person sends the next message although it was held.
    pub fn send_next(&mut self) -> Option<Waiting> {
        if self.is_empty() || self.paused {
            return None;
        }
        self.held = false;
        self.pop()
    }

    /// Takes the message named `id` back. Does nothing when it has gone.
    pub fn take_back(&mut self, id: &EntryId) {
        let Some(found) = self.waiting.iter().find(|message| &message.id == id) else {
            return;
        };
        self.taken = Some(found.clone());
        self.waiting = self
            .waiting
            .iter()
            .filter(|message| &message.id != id)
            .cloned()
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> Waiting {
        Waiting {
            id: EntryId::new(),
            text: Arc::from(text),
        }
    }

    fn queue(texts: &[&str]) -> Queue {
        let mut queue = Queue::default();
        for text in texts {
            queue.push(message(text));
        }
        queue
    }

    fn texts(queue: &Queue) -> Vec<&str> {
        queue.waiting().iter().map(|one| &*one.text).collect()
    }

    fn goes(message: Option<Waiting>) -> Option<String> {
        message.map(|message| message.text.to_string())
    }

    #[test]
    fn messages_go_in_the_order_they_were_written() {
        let mut queue = queue(&["one", "two"]);

        assert_eq!(goes(queue.pop()).as_deref(), Some("one"));
        assert_eq!(texts(&queue), ["two"]);
        assert_eq!(goes(queue.pop()).as_deref(), Some("two"));
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn a_failed_answer_holds_them_until_the_person_sends_the_next() {
        let mut queue = queue(&["one", "two"]);
        queue.answered(true);

        assert!(queue.is_held());
        assert_eq!(queue.pop(), None);
        assert_eq!(goes(queue.send_next()).as_deref(), Some("one"));
        // The rest follow when that one is answered, and not when it fails
        // too.
        queue.answered(true);
        assert_eq!(queue.pop(), None);
        queue.answered(false);
        assert_eq!(goes(queue.pop()).as_deref(), Some("two"));
    }

    #[test]
    fn sending_the_next_of_none_leaves_the_hold() {
        let mut queue = Queue::default().held();

        assert_eq!(queue.send_next(), None);
        assert!(queue.is_held());
    }

    #[test]
    fn a_pause_keeps_them_whatever_else_happens() {
        let mut queue = queue(&["one"]);
        queue.pause();
        queue.answered(false);

        assert_eq!(queue.pop(), None);
        assert_eq!(queue.send_next(), None);
        queue.resume();
        assert_eq!(goes(queue.pop()).as_deref(), Some("one"));
    }

    #[test]
    fn a_pause_that_ends_does_not_send_what_is_held() {
        let mut queue = queue(&["one"]);
        queue.pause();
        queue.hold();
        queue.resume();

        assert_eq!(queue.pop(), None);
        assert_eq!(texts(&queue), ["one"]);
    }

    #[test]
    fn messages_that_were_handed_over_wait_for_the_next_engine() {
        let mut queue = queue(&["one", "two"]);
        queue.take_back(&queue.waiting()[1].id.clone());
        queue.hand_over();
        assert!(queue.is_handed_over());

        let mut carried = queue.carried();
        assert!(!carried.is_handed_over());
        assert_eq!(carried.taken(), None);
        assert_eq!(carried.pop(), None);
        carried.resume();
        assert_eq!(goes(carried.pop()).as_deref(), Some("one"));
    }

    #[test]
    fn a_chat_that_moves_with_nothing_waiting_is_not_kept() {
        let mut queue = Queue::default();
        queue.hand_over();

        assert_eq!(queue.carried(), Queue::default());
    }

    #[test]
    fn a_message_is_taken_back_by_its_name() {
        let mut queue = queue(&["one", "two", "three"]);
        let two = queue.waiting()[1].clone();
        queue.take_back(&two.id);

        assert_eq!(texts(&queue), ["one", "three"]);
        assert_eq!(queue.taken(), Some(&two));
    }

    #[test]
    fn a_message_that_has_gone_is_not_taken_back() {
        let mut queue = queue(&["one"]);
        let gone = queue.pop().expect("one goes");
        queue.take_back(&gone.id);

        assert_eq!(queue.taken(), None);
    }
}
