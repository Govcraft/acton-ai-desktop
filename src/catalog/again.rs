//! A model that joins again.
//!
//! The command's setup file is never written. So a model that it does not
//! name, and that the person picked in an earlier chat, has to be taken in
//! once more by each engine. The engine starts without it, and until it is
//! there nothing of the chat goes to the model that answers meanwhile.
//!
//! A chat can also keep a model that the setup does not have any more. That
//! one is not asked for again: the person says what answers in its place.
//!
//! This says how that stands. It is pure: a window shows it, sends what it
//! calls for and draws the ways out.

use std::sync::Arc;

use super::Wanted;
use crate::models::{Place, is_new_place};

/// How the model stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stands {
    /// The engine is taking it in.
    Joining,
    /// It did not join, and why. What answers instead would be sent the
    /// chat somewhere it has not been, so the person is asked.
    Asks(Arc<str>),
    /// It did not join, and why. The setup's own model answers.
    FellBack(Arc<str>),
}

impl Stands {
    /// The model is not there, and why. Either the person is asked, or what
    /// answers goes on.
    const fn not_there(asks: bool, why: Arc<str>) -> Self {
        if asks {
            Self::Asks(why)
        } else {
            Self::FellBack(why)
        }
    }
}

/// Which model is not there.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Model {
    /// One the engine can take in.
    Wanted(Wanted),
    /// The chat's own, by the engine's name for its provider. The setup does
    /// not have it any more.
    Gone(Arc<str>),
}

/// The model the chat is to have, while the engine does not have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Again {
    model: Model,
    at: Option<Place>,
    stands: Stands,
    /// Whether the person picked it since the engine started.
    picked: bool,
    /// Whether the chat's own model is gone and nobody has said yet what
    /// answers in its place.
    left: bool,
}

impl Again {
    /// `wanted` is on its way. `at` is where the chat was let through for
    /// before this engine, where it is known.
    #[must_use]
    pub const fn new(wanted: Wanted, at: Option<Place>) -> Self {
        Self {
            model: Model::Wanted(wanted),
            at,
            stands: Stands::Joining,
            picked: false,
            left: false,
        }
    }

    /// The chat's own model `name` is gone. `at` is where the chat was sent
    /// last, `instead` is where the model runs that answers now, and `empty`
    /// says whether nothing was said in the chat yet.
    ///
    /// The person did not pick the one that answers for this chat. So they
    /// are asked wherever it is not on this machine, also where the chat has
    /// been there before.
    #[must_use]
    pub fn gone(
        name: &str,
        why: Arc<str>,
        at: Option<Place>,
        instead: Option<&Place>,
        empty: bool,
    ) -> Self {
        let asks = !empty && !instead.is_some_and(Place::is_here);
        Self {
            model: Model::Gone(Arc::from(name)),
            at,
            stands: Stands::not_there(asks, why),
            picked: false,
            left: true,
        }
    }

    /// The model, where the engine can be asked for it. `None` for one that
    /// is gone.
    #[must_use]
    pub const fn wanted(&self) -> Option<&Wanted> {
        match &self.model {
            Model::Wanted(wanted) => Some(wanted),
            Model::Gone(_) => None,
        }
    }

    /// The name to show for the model.
    #[must_use]
    pub fn name(&self) -> &str {
        match &self.model {
            Model::Wanted(wanted) => &wanted.model,
            Model::Gone(name) => name,
        }
    }

    /// Where the chat may go without a question.
    #[must_use]
    pub const fn at(&self) -> Option<&Place> {
        self.at.as_ref()
    }

    /// How it stands.
    #[must_use]
    pub const fn stands(&self) -> &Stands {
        &self.stands
    }

    /// Whether what the person sends is kept back for now.
    #[must_use]
    pub const fn holds(&self) -> bool {
        matches!(self.stands, Stands::Joining | Stands::Asks(_))
    }

    /// Whether the person picked it since the engine started. One that they
    /// did not pick comes by itself, for the chat that had it, and says
    /// nothing about what new chats start with.
    #[must_use]
    pub const fn is_picked(&self) -> bool {
        self.picked
    }

    /// Whether the chat's own model is gone and nobody has said yet what
    /// answers in its place.
    #[must_use]
    pub const fn is_left(&self) -> bool {
        self.left
    }

    /// The person picked this one in its place.
    #[must_use]
    pub fn asks_for(self, wanted: Wanted) -> Self {
        Self {
            model: Model::Wanted(wanted),
            stands: Stands::Joining,
            picked: true,
            ..self
        }
    }

    /// The same one is asked for once more.
    #[must_use]
    pub fn once_more(self) -> Self {
        Self {
            stands: Stands::Joining,
            ..self
        }
    }

    /// The model did not join. `instead` is where the one that answers
    /// runs, and `empty` says whether nothing was said in the chat yet.
    #[must_use]
    pub fn refused(self, why: Arc<str>, instead: Option<&Place>, empty: bool) -> Self {
        // Nobody picked what answers for a chat that was left, so only this
        // machine needs no question. A model nobody can find in the list is
        // not known to be here.
        let asks = !empty
            && instead.is_none_or(|instead| {
                is_new_place(self.at.as_ref(), instead) || (self.left && !instead.is_here())
            });
        Self {
            stands: Stands::not_there(asks, why),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(model: &str) -> Wanted {
        Wanted {
            provider: Arc::from("local"),
            model: Arc::from(model),
        }
    }

    fn away(host: &str) -> Place {
        Place::Away(host.to_owned())
    }

    fn refused(at: Option<Place>, instead: Option<&Place>, empty: bool) -> Again {
        Again::new(wanted("big"), at).refused(Arc::from("No."), instead, empty)
    }

    #[test]
    fn what_is_sent_is_kept_back_until_the_model_is_there_or_cannot_be() {
        assert!(Again::new(wanted("big"), None).holds());

        let fell = refused(Some(Place::Here), Some(&Place::Here), false);
        assert_eq!(fell.stands(), &Stands::FellBack(Arc::from("No.")));
        assert!(!fell.holds());
    }

    #[test]
    fn a_chat_goes_to_no_new_place_because_its_model_is_missing() {
        let claude = away("api.example.com");
        for (at, instead) in [
            (Some(Place::Here), Some(&claude)),
            (Some(away("elsewhere.example.com")), Some(&claude)),
            // Not known is not a yes.
            (None, Some(&claude)),
            (Some(Place::Here), None),
        ] {
            let asks = refused(at, instead, false);
            assert_eq!(asks.stands(), &Stands::Asks(Arc::from("No.")));
            assert!(asks.holds());
        }
        // It was there before, or nothing leaves the machine.
        assert!(!refused(Some(claude.clone()), Some(&claude), false).holds());
        assert!(!refused(Some(claude.clone()), Some(&Place::Here), false).holds());
        assert!(!refused(None, Some(&Place::BuiltIn), false).holds());
        // With nothing said there is nothing to send.
        assert!(!refused(None, Some(&claude), true).holds());
    }

    #[test]
    fn another_try_leaves_the_chat_where_it_was() {
        let again = refused(Some(Place::Here), Some(&away("api.example.com")), false)
            .asks_for(wanted("other"));

        assert_eq!(again.stands(), &Stands::Joining);
        assert_eq!(again.wanted(), Some(&wanted("other")));
        assert_eq!(again.at(), Some(&Place::Here));
        assert!(again.is_picked());
    }

    #[test]
    fn the_same_model_once_more_is_no_pick() {
        let again = refused(Some(Place::Here), None, false).once_more();

        assert_eq!(again.stands(), &Stands::Joining);
        assert_eq!(again.wanted(), Some(&wanted("big")));
        assert!(!again.is_picked());
        // One that was picked stays one.
        assert!(again.asks_for(wanted("other")).once_more().is_picked());
    }

    fn gone(at: Option<Place>, instead: Option<&Place>, empty: bool) -> Again {
        Again::gone("old", Arc::from("Gone."), at, instead, empty)
    }

    #[test]
    fn a_chat_whose_model_is_gone_leaves_this_machine_only_when_the_person_says_so() {
        let claude = away("api.example.com");
        // Also where it was sent before: that was for the model it had.
        assert!(gone(Some(claude.clone()), Some(&claude), false).holds());
        assert!(gone(Some(Place::Here), Some(&claude), false).holds());
        assert!(gone(None, None, false).holds());

        assert!(!gone(Some(claude.clone()), Some(&Place::Here), false).holds());
        assert!(!gone(None, Some(&claude), true).holds());

        let gone = gone(None, None, false);
        assert_eq!(gone.name(), "old");
        assert_eq!(gone.wanted(), None);
        assert!(gone.is_left());
    }

    #[test]
    fn a_model_that_does_not_come_for_a_gone_one_does_not_settle_what_answers() {
        let claude = away("api.example.com");
        let again = gone(Some(claude.clone()), Some(&claude), false)
            .asks_for(wanted("other"))
            .refused(Arc::from("No."), Some(&claude), false);

        assert_eq!(again.stands(), &Stands::Asks(Arc::from("No.")));
        assert!(again.is_left());
    }
}
