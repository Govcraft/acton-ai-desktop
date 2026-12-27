//! What the engine that runs can answer with, read from the engine.
//!
//! An engine starts with the models of the setup and the plan, and a
//! person can add more of a provider's models while it runs
//! ([`crate::catalog`]). So what it has is not a list to keep but a
//! question to ask, and [`Roster`] asks it: the engine has the answer at
//! hand, so asking waits for nothing and any actor can do it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use acton_ai::prelude::ActonAI;
use acton_ai::session::note::Sent;

use crate::models::{self, Offer, Origin};

/// Everything the engine can answer with, for asking it again.
#[derive(Clone, Debug)]
pub struct Roster {
    ai: ActonAI,
    /// The main models of the setup, which say what a further model of
    /// one is.
    main: Arc<[Offer]>,
}

/// What a chat has to know about the engine's models, by the name of the
/// provider each one is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Known {
    /// The model each provider serves. A chat can only be handed to one
    /// of these.
    pub models: BTreeMap<String, String>,
    /// Where each one's turns are sent, for what is kept with a saved
    /// turn.
    pub places: BTreeMap<String, Sent>,
    /// How many tokens each one has room for in messages.
    pub rooms: BTreeMap<String, usize>,
    /// The providers whose answers cost money.
    pub paid: Vec<String>,
}

/// The models a window lists for an engine, and which of them can take
/// over a chat at once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grown {
    /// The models that need no sign-in list, each main one before its
    /// further ones.
    pub offers: Arc<[Offer]>,
    /// The names of the providers the engine has.
    pub providers: Arc<BTreeSet<String>>,
}

impl Roster {
    /// The roster of an engine that was started from a setup with these
    /// `main` models.
    #[must_use]
    pub fn of(ai: &ActonAI, main: Vec<Offer>) -> Self {
        Self {
            ai: ai.clone(),
            main: Arc::from(main),
        }
    }

    /// The providers whose services can say which models they have: those
    /// of the setup. A plan says itself which models it has, and the
    /// model in the app is the only one of its kind.
    #[must_use]
    pub fn asks(&self) -> Arc<[Arc<str>]> {
        asks(&self.main)
    }

    /// What a chat has to know, as it is now.
    #[must_use]
    pub fn known(&self) -> Known {
        let listed = self.ai.providers();
        let models: BTreeMap<String, String> = listed
            .iter()
            .map(|info| (info.name.clone(), info.model.clone()))
            .collect();
        let rooms = models
            .keys()
            .filter_map(|name| {
                let window = self.ai.context_window_for(name)?;
                Some((name.clone(), window.available_tokens()))
            })
            .collect();
        let running = models::as_running(self.main.to_vec(), &listed);
        Known {
            paid: models::paid(&running, &models.keys().cloned().collect()),
            places: models::places(self.main.to_vec(), &listed),
            models,
            rooms,
        }
    }

    /// What a window lists, as it is now.
    #[must_use]
    pub fn grown(&self) -> Grown {
        let listed = self.ai.providers();
        Grown {
            offers: Arc::from(models::as_running(self.main.to_vec(), &listed)),
            providers: Arc::new(listed.into_iter().map(|info| info.name).collect()),
        }
    }

    /// The providers of `known` whose answers cost money and that have no
    /// price now.
    #[must_use]
    pub fn unpriced(&self, known: &Known) -> Arc<[String]> {
        known
            .paid
            .iter()
            .filter(|name| !self.ai.is_priced(name))
            .cloned()
            .collect()
    }
}

/// [`Roster::asks`], from the main models of the setup.
fn asks(main: &[Offer]) -> Arc<[Arc<str>]> {
    main.iter()
        .filter(|offer| offer.origin == Origin::Setup && !offer.signed)
        .map(|offer| Arc::from(offer.reached_through()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Place;

    #[test]
    fn only_the_providers_of_the_setup_are_asked() {
        let offer = |provider: &str, origin, signed| Offer {
            provider: provider.to_owned(),
            service: None,
            model: "model".to_owned(),
            name: "model".to_owned(),
            origin,
            place: Place::Here,
            efforts: Vec::new(),
            own_effort: None,
            signed,
        };
        let main = [
            offer("local", Origin::Setup, false),
            offer("chatgpt", Origin::Setup, true),
            offer("plan/big", Origin::Plan, true),
        ];
        assert_eq!(*asks(&main), [Arc::from("local")]);
        assert!(asks(&[models::scripted()]).is_empty());
    }
}
