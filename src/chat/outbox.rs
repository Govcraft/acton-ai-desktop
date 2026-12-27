//! What the person did, on its way to the engine's session.
//!
//! Most of it goes at once. Two things take a moment first. A message can
//! name pictures, and they are read when it is sent. And the session takes
//! a choice, as of another model, only after it has looked up what the
//! setup allows, while a message is taken as it comes. The person may do
//! more in that moment. The outbox keeps all of it in the order they did
//! it, so that a short message does not overtake the one with a picture
//! before it, and none goes to the model the person has just left.

use std::collections::VecDeque;

use acton_ai::config::conversation::ConversationChoice;
use acton_ai::session::asked::{AnswerCall, AnswerSetting};
use acton_ai::session::chat::Submit;

use super::state::EntryId;

/// One message to the session that needs nothing more.
#[derive(Clone, Debug)]
pub(super) enum Parcel {
    Submit(Submit),
    TakeBack(EntryId),
    SendNext,
    Pause,
    Hold,
    Resume,
    TryAgain,
    Stop(EntryId),
    Answer(AnswerCall),
    Judge(AnswerSetting),
}

/// What has to be done before the rest can go.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Errand {
    /// Read the pictures this message names.
    Read(String),
    /// Have the session take this choice.
    Choose(ConversationChoice),
}

/// A place in the outbox.
#[derive(Clone, Debug)]
enum Item {
    Ready(Parcel),
    First(Errand),
}

/// What waits to be sent, in order.
#[derive(Clone, Debug, Default)]
pub(super) struct Outbox {
    items: VecDeque<Item>,
    /// Whether the errand at the head is being run.
    running: bool,
}

impl Outbox {
    /// Puts `parcel` behind the rest.
    pub(super) fn post(&mut self, parcel: Parcel) {
        self.items.push_back(Item::Ready(parcel));
    }

    /// Puts `errand` behind the rest. Nothing after it goes before it is
    /// done.
    pub(super) fn post_errand(&mut self, errand: Errand) {
        self.items.push_back(Item::First(errand));
    }

    /// What can go now, in order.
    pub(super) fn ready(&mut self) -> Vec<Parcel> {
        let mut ready = Vec::new();
        while let Some(item) = self.items.pop_front() {
            match item {
                Item::Ready(parcel) => ready.push(parcel),
                Item::First(_) => {
                    self.items.push_front(item);
                    break;
                }
            }
        }
        ready
    }

    /// The errand to run now: the one at the head, unless it is being run
    /// already.
    pub(super) fn begin(&mut self) -> Option<Errand> {
        let Some(Item::First(errand)) = self.items.front() else {
            return None;
        };
        (!std::mem::replace(&mut self.running, true)).then(|| errand.clone())
    }

    /// The errand that ran is done, and leaves this to send, if anything.
    pub(super) fn done(&mut self, left: Option<Parcel>) {
        if !std::mem::take(&mut self.running) {
            return;
        }
        self.items.pop_front();
        if let Some(parcel) = left {
            self.items.push_front(Item::Ready(parcel));
        }
    }

    /// Whether everything the person did is on its way.
    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::session::row::Question;

    use super::*;

    /// The parcels by what they are.
    fn names(parcels: &[Parcel]) -> Vec<&'static str> {
        parcels
            .iter()
            .map(|parcel| match parcel {
                Parcel::Submit(_) => "submit",
                Parcel::Pause => "pause",
                _ => "other",
            })
            .collect()
    }

    fn read(text: &str) -> Errand {
        Errand::Read(text.to_owned())
    }

    fn message() -> Parcel {
        Parcel::Submit(Submit::new(Question::new("hello")))
    }

    #[test]
    fn what_needs_no_reading_goes_at_once() {
        let mut outbox = Outbox::default();
        outbox.post(message());
        outbox.post(Parcel::Pause);

        assert_eq!(outbox.begin(), None);
        assert_eq!(names(&outbox.ready()), ["submit", "pause"]);
        assert!(outbox.is_empty());
    }

    #[test]
    fn nothing_overtakes_a_message_whose_pictures_are_being_read() {
        let mut outbox = Outbox::default();
        outbox.post_errand(read("look at @one.png"));
        outbox.post_errand(read("and at @two.png"));
        outbox.post(Parcel::Pause);

        assert_eq!(names(&outbox.ready()), [""; 0]);
        assert_eq!(outbox.begin(), Some(read("look at @one.png")));
        // It is read once.
        assert_eq!(outbox.begin(), None);

        outbox.done(Some(message()));
        assert_eq!(names(&outbox.ready()), ["submit"]);
        assert_eq!(outbox.begin(), Some(read("and at @two.png")));
        assert!(!outbox.is_empty());

        outbox.done(Some(message()));
        assert_eq!(names(&outbox.ready()), ["submit", "pause"]);
        assert!(outbox.is_empty());
    }

    #[test]
    fn a_message_waits_for_the_choice_before_it() {
        let choice = Errand::Choose(ConversationChoice::Effort(None));
        let mut outbox = Outbox::default();
        outbox.post(Parcel::Pause);
        outbox.post_errand(choice.clone());
        outbox.post(message());

        assert_eq!(names(&outbox.ready()), ["pause"]);
        assert_eq!(outbox.begin(), Some(choice));
        assert_eq!(names(&outbox.ready()), [""; 0]);
        outbox.done(None);
        assert_eq!(names(&outbox.ready()), ["submit"]);
        assert!(outbox.is_empty());

        // Something that says it is done when nothing ran changes nothing.
        outbox.post(message());
        outbox.done(None);
        assert_eq!(names(&outbox.ready()), ["submit"]);
    }
}
