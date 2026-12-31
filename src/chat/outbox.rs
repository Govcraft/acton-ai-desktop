//! What the person did, on its way to the engine's session.
//!
//! Most of it goes at once. Three things take a moment first. A message can
//! name pictures, and they are read when it is sent. One that calls a skill
//! by its name waits for a look at which skills there are. And the session takes
//! a choice, as of another model, only after it has looked up what the
//! setup allows. The person may do more in that moment. The outbox keeps
//! all of it in the order they did it, so that a short message does not
//! overtake the one with a picture before it, and none goes to the model
//! the person has just left.
//!
//! When the session did not take another model, it holds what waited there.
//! A message that reaches it later goes to the model that is still there,
//! and only the outbox knows which ones the person sent before that was
//! known. They go to the session all the same, and wait there until the
//! person sends them. What would have had something sent by itself goes
//! nowhere.
//!
//! While the chat goes back to an earlier message its session takes nothing,
//! and it may be another one after that. What the person does meanwhile
//! stays here until the chat is open again.

use std::collections::VecDeque;

use acton_ai::config::conversation::ConversationChoice;
use acton_ai::providers::ProviderLocation;
use acton_ai::session::asked::{AnswerCall, AnswerSetting};
use acton_ai::session::chat::Submit;
use acton_ai::session::row::Question;

use super::state::{EntryId, GoOnWith};
use crate::plan_first::Guard;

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
    /// A yes to a plan, with a question before each change of it.
    AnswerAndAsk(AnswerCall),
    Guard(Guard),
    Judge(AnswerSetting),
}

/// What has to be done before the rest can go.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Errand {
    /// Look which skills there are now, for a message that may start one.
    Look(Question),
    /// Read the pictures this message names.
    Read(Question),
    /// Have the session take this choice, which may send all of the chat to
    /// the place the person agreed to, if they were asked.
    Choose(ConversationChoice, Option<ProviderLocation>),
}

/// A place in the outbox.
#[derive(Clone, Debug)]
pub(super) enum Item {
    Ready(Parcel),
    First(Errand),
}

/// What waits to be sent, in order.
#[derive(Clone, Debug, Default)]
pub(super) struct Outbox {
    items: VecDeque<Item>,
    /// Whether the errand at the head is being run.
    running: bool,
    /// Whether another model was not taken, and what is in here was done
    /// before that was known.
    refused: bool,
    /// Whether the session was last told to pause, and not yet to go on.
    paused: bool,
    /// Whether nothing goes now, because the chat goes back.
    held: bool,
}

impl Outbox {
    /// Puts `item` behind the rest.
    pub(super) fn put(&mut self, item: Item) {
        self.items.push_back(item);
    }

    /// Puts `parcel` behind the rest.
    pub(super) fn post(&mut self, parcel: Parcel) {
        self.items.push_back(Item::Ready(parcel));
    }

    /// Puts `errand` behind the rest. Nothing after it goes before it is
    /// done.
    pub(super) fn post_errand(&mut self, errand: Errand) {
        self.items.push_back(Item::First(errand));
    }

    /// Has everything stay, or go again.
    pub(super) const fn hold(&mut self, held: bool) {
        self.held = held;
    }

    /// The chat has another session, which nobody has told anything. It is
    /// to pause where the last one was.
    pub(super) fn begin_anew(&mut self) {
        if std::mem::take(&mut self.paused) {
            self.items.push_front(Item::Ready(Parcel::Pause));
        }
    }

    /// What can go now, in order.
    pub(super) fn ready(&mut self) -> Vec<Parcel> {
        let mut ready = Vec::new();
        if self.held {
            return ready;
        }
        while let Some(item) = self.items.pop_front() {
            match item {
                Item::Ready(submit @ Parcel::Submit(_)) if self.refused => {
                    self.hold_back(submit, &mut ready);
                }
                Item::Ready(Parcel::SendNext | Parcel::TryAgain) if self.refused => {}
                Item::Ready(parcel) => {
                    match parcel {
                        Parcel::Pause => self.paused = true,
                        Parcel::Resume => self.paused = false,
                        _ => {}
                    }
                    ready.push(parcel);
                }
                Item::First(_) => {
                    self.items.push_front(item);
                    return ready;
                }
            }
        }
        // What comes later is done by somebody who can see which model
        // answers.
        self.refused = false;
        ready
    }

    /// Has the session keep a message until the person sends it. It holds
    /// only what waits already, so it is paused until the message does.
    fn hold_back(&self, submit: Parcel, ready: &mut Vec<Parcel>) {
        if self.paused {
            ready.extend([submit, Parcel::Hold]);
        } else {
            ready.extend([Parcel::Pause, submit, Parcel::Hold, Parcel::Resume]);
        }
    }

    /// The errand to run now: the one at the head, unless it is being run
    /// already.
    pub(super) fn begin(&mut self) -> Option<Errand> {
        let Some(Item::First(errand)) = self.items.front().filter(|_| !self.held) else {
            return None;
        };
        (!std::mem::replace(&mut self.running, true)).then(|| errand.clone())
    }

    /// The pictures are read, and this is the message.
    pub(super) fn read(&mut self, message: Parcel) {
        self.looked(Some(Item::Ready(message)));
    }

    /// It is known which skills there are. This stands in the place of the
    /// message that waited for it. `None` when the message does not go.
    pub(super) fn looked(&mut self, instead: Option<Item>) {
        if self.end().is_some()
            && let Some(item) = instead
        {
            self.items.push_front(item);
        }
    }

    /// The session took the choice, or did not. The last model or agent that
    /// was picked is the one that counts, and an effort changes nothing about
    /// whom a message is for. Says what was picked that way.
    pub(super) fn chosen(&mut self, taken: bool) -> Option<GoOnWith> {
        let Some(Item::First(Errand::Choose(choice, _))) = self.end() else {
            return None;
        };
        if matches!(
            choice,
            ConversationChoice::Provider(_) | ConversationChoice::Agent(_)
        ) {
            self.refused = !taken;
        }
        GoOnWith::of(choice)
    }

    /// Takes away the errand that ran. `None` when none did.
    fn end(&mut self) -> Option<Item> {
        std::mem::take(&mut self.running)
            .then(|| self.items.pop_front())
            .flatten()
    }

    /// Whether everything the person did is on its way.
    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parcels by what they are.
    fn names(parcels: &[Parcel]) -> Vec<&'static str> {
        parcels
            .iter()
            .map(|parcel| match parcel {
                Parcel::Submit(_) => "submit",
                Parcel::Pause => "pause",
                Parcel::Hold => "hold",
                Parcel::Resume => "resume",
                Parcel::SendNext => "send",
                Parcel::TryAgain => "again",
                _ => "other",
            })
            .collect()
    }

    fn read(text: &str) -> Errand {
        Errand::Read(Question::new(text))
    }

    fn effort() -> Errand {
        Errand::Choose(ConversationChoice::Effort(None), None)
    }

    fn model() -> Errand {
        Errand::Choose(ConversationChoice::Provider(None), None)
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
    fn a_message_that_may_start_a_skill_keeps_its_place_whatever_it_does() {
        let look = |text| Errand::Look(Question::new(text));
        let mut outbox = Outbox::default();
        outbox.post_errand(look("/review @one.png"));
        outbox.post_errand(look("/nightly"));
        outbox.post(Parcel::Pause);

        // It starts a skill, and names a picture as well.
        assert_eq!(outbox.begin(), Some(look("/review @one.png")));
        outbox.looked(Some(Item::First(read("/review @one.png"))));
        assert_eq!(outbox.begin(), Some(read("/review @one.png")));
        outbox.read(message());
        assert_eq!(names(&outbox.ready()), ["submit"]);

        // The person has to be asked about this one first, so it is gone.
        assert_eq!(outbox.begin(), Some(look("/nightly")));
        outbox.looked(None);
        assert_eq!(names(&outbox.ready()), ["pause"]);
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

        outbox.read(message());
        assert_eq!(names(&outbox.ready()), ["submit"]);
        assert_eq!(outbox.begin(), Some(read("and at @two.png")));
        assert!(!outbox.is_empty());

        outbox.read(message());
        assert_eq!(names(&outbox.ready()), ["submit", "pause"]);
        assert!(outbox.is_empty());
    }

    #[test]
    fn a_message_for_an_agent_that_was_not_taken_is_held() {
        let agent = || Errand::Choose(ConversationChoice::Agent(None), None);
        for (taken, goes) in [
            (true, &["submit"][..]),
            (false, &["pause", "submit", "hold", "resume"]),
        ] {
            let mut outbox = Outbox::default();
            outbox.post_errand(agent());
            outbox.post(message());
            assert_eq!(names(&outbox.ready()), [""; 0]);
            assert_eq!(outbox.begin(), Some(agent()));
            outbox.chosen(taken);
            assert_eq!(names(&outbox.ready()), goes);
        }
    }

    #[test]
    fn a_message_waits_for_the_choice_before_it() {
        for choice in [model(), effort()] {
            let mut outbox = Outbox::default();
            outbox.post(Parcel::Pause);
            outbox.post_errand(choice.clone());
            outbox.post(message());

            assert_eq!(names(&outbox.ready()), ["pause"]);
            assert_eq!(outbox.begin(), Some(choice));
            assert_eq!(names(&outbox.ready()), [""; 0]);
            outbox.chosen(true);
            assert_eq!(names(&outbox.ready()), ["submit"]);
            assert!(outbox.is_empty());
        }
    }

    #[test]
    fn a_message_behind_a_model_that_was_not_taken_is_left_with_the_person() {
        let mut outbox = Outbox::default();
        outbox.post_errand(model());
        outbox.post(message());
        outbox.post_errand(read("look at @one.png"));
        assert!(outbox.begin().is_some());
        outbox.chosen(false);
        let held = ["pause", "submit", "hold", "resume"];
        assert_eq!(names(&outbox.ready()), held);

        // So is one whose pictures were still to be read.
        assert!(outbox.begin().is_some());
        outbox.read(message());
        assert_eq!(names(&outbox.ready()), held);

        // The next one is sent by somebody who sees which model answers.
        outbox.post(message());
        assert_eq!(names(&outbox.ready()), ["submit"]);
    }

    #[test]
    fn nothing_is_sent_by_itself_to_a_model_the_person_wanted_to_leave() {
        let mut outbox = Outbox::default();
        let posted = |outbox: &mut Outbox| {
            outbox.post_errand(model());
            outbox.post(Parcel::TryAgain);
            outbox.post(Parcel::SendNext);
            outbox.post(Parcel::Resume);
            assert_eq!(names(&outbox.ready()), [""; 0]);
            assert!(outbox.begin().is_some());
        };
        posted(&mut outbox);
        outbox.chosen(false);
        assert_eq!(names(&outbox.ready()), ["resume"]);

        posted(&mut outbox);
        outbox.chosen(true);
        assert_eq!(names(&outbox.ready()), ["again", "send", "resume"]);
    }

    #[test]
    fn an_effort_that_was_not_taken_holds_nothing() {
        let mut outbox = Outbox::default();
        outbox.post_errand(effort());
        outbox.post(message());
        assert!(outbox.begin().is_some());
        outbox.chosen(false);
        assert_eq!(names(&outbox.ready()), ["submit"]);

        // Nor does it let go what a model holds.
        outbox.post_errand(model());
        outbox.post_errand(effort());
        outbox.post(message());
        for taken in [false, true] {
            assert!(outbox.begin().is_some());
            outbox.chosen(taken);
        }
        let held = ["pause", "submit", "hold", "resume"];
        assert_eq!(names(&outbox.ready()), held);

        // Something that says it is done when nothing ran changes nothing.
        outbox.post(message());
        outbox.chosen(false);
        assert_eq!(names(&outbox.ready()), ["submit"]);
    }

    #[test]
    fn the_last_model_that_was_picked_is_the_one_that_counts() {
        let mut outbox = Outbox::default();
        outbox.post_errand(model());
        outbox.post_errand(model());
        outbox.post(message());
        for taken in [false, true] {
            assert!(outbox.begin().is_some());
            outbox.chosen(taken);
        }
        assert_eq!(names(&outbox.ready()), ["submit"]);
    }

    #[test]
    fn a_chat_that_waits_for_a_model_goes_on_waiting() {
        let mut outbox = Outbox::default();
        outbox.post(Parcel::Pause);
        outbox.post_errand(model());
        outbox.post(message());
        assert_eq!(names(&outbox.ready()), ["pause"]);
        assert!(outbox.begin().is_some());
        outbox.chosen(false);
        assert_eq!(names(&outbox.ready()), ["submit", "hold"]);
    }

    #[test]
    fn nothing_goes_while_the_chat_goes_back() {
        let mut outbox = Outbox::default();
        outbox.hold(true);
        outbox.post_errand(read("look at @one.png"));
        outbox.post(message());
        assert_eq!(outbox.begin(), None);
        assert_eq!(names(&outbox.ready()), [""; 0]);
        assert!(!outbox.is_empty());

        outbox.hold(false);
        assert!(outbox.begin().is_some());
        outbox.read(message());
        assert_eq!(names(&outbox.ready()), ["submit", "submit"]);
    }

    #[test]
    fn another_session_is_paused_where_the_last_one_was() {
        let mut outbox = Outbox::default();
        outbox.post(Parcel::Pause);
        assert_eq!(names(&outbox.ready()), ["pause"]);
        outbox.post(message());
        outbox.begin_anew();
        assert_eq!(names(&outbox.ready()), ["pause", "submit"]);

        outbox.post(Parcel::Resume);
        assert_eq!(names(&outbox.ready()), ["resume"]);
        outbox.begin_anew();
        assert!(outbox.is_empty());
    }
}
