//! A model that joins again.
//!
//! The command's setup file is never written. So a model that it does not
//! name, and that the person picked in an earlier chat, has to be taken in
//! once more by each engine. The engine starts without it, and until it is
//! there nothing of the chat goes to the model that answers meanwhile.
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

/// The model that was picked last, while the engine does not have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Again {
    wanted: Wanted,
    at: Option<Place>,
    stands: Stands,
}

impl Again {
    /// `wanted` is on its way. `at` is where the chat was let through for
    /// before this engine, where it is known.
    #[must_use]
    pub const fn new(wanted: Wanted, at: Option<Place>) -> Self {
        Self {
            wanted,
            at,
            stands: Stands::Joining,
        }
    }

    /// The model.
    #[must_use]
    pub const fn wanted(&self) -> &Wanted {
        &self.wanted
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

    /// The person wants this one, or the same one once more.
    #[must_use]
    pub fn asks_for(self, wanted: Wanted) -> Self {
        Self::new(wanted, self.at)
    }

    /// The model did not join. `instead` is where the one that answers
    /// runs, and `empty` says whether nothing was said in the chat yet.
    #[must_use]
    pub fn refused(self, why: Arc<str>, instead: Option<&Place>, empty: bool) -> Self {
        // A model nobody can find in the list is not known to be here.
        let asks = !empty && instead.is_none_or(|instead| is_new_place(self.at.as_ref(), instead));
        Self {
            stands: if asks {
                Stands::Asks(why)
            } else {
                Stands::FellBack(why)
            },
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
        assert_eq!(again.wanted(), &wanted("other"));
        assert_eq!(again.at(), Some(&Place::Here));
    }
}
