//! A model's name that a person types or pastes.
//!
//! Not every service says which models it has, and some serve more than
//! they list. So a name does not have to be on a list: the engine and the
//! service say whether there is such a model. This says only what a typed
//! name stands for, and whether it is on the list or with the engine
//! already.

use std::sync::Arc;

use acton_ai::approval::make_safe;

use super::{Catalog, Service, Wanted};

/// The longest name taken. No model's is as long as what can be on a
/// clipboard.
const LONGEST: usize = 200;

/// What a typed name stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    /// No name, or none that can be told apart from the engine's models
    /// yet.
    Nothing,
    /// A model the engine has, by the engine's name for it.
    Runs(Arc<str>),
    /// A model on the service's list.
    Listed(Wanted),
    /// A model the service did not name.
    Other(Wanted),
}

/// The name in what was typed: without the space around it, and without
/// characters nobody can see, which a paste can bring along.
#[must_use]
pub fn name(typed: &str) -> String {
    let seen: String = typed.chars().filter(|c| is_seen(*c)).collect();
    let cut: String = seen.trim().chars().take(LONGEST).collect();
    cut.trim_end().to_owned()
}

/// Whether the engine shows `c` to a person as it is.
fn is_seen(c: char) -> bool {
    if c.is_control() {
        return false;
    }
    let mut buffer = [0; 4];
    let one = &*c.encode_utf8(&mut buffer);
    make_safe(one) == one
}

impl Catalog {
    /// What `typed` stands for among the models of `service`.
    #[must_use]
    pub fn typed(&self, service: &Service, typed: &str) -> Typed {
        let name = name(typed);
        let Some(running) = self.running.as_ref().filter(|_| !name.is_empty()) else {
            return Typed::Nothing;
        };
        let runs = running
            .offers
            .iter()
            .find(|offer| offer.reached_through() == &*service.provider && offer.model == name);
        if let Some(offer) = runs {
            return Typed::Runs(Arc::from(offer.provider.as_str()));
        }
        let wanted = Wanted {
            provider: Arc::clone(&service.provider),
            model: Arc::from(name.as_str()),
        };
        if service.listed.iter().any(|listed| listed.name == name) {
            Typed::Listed(wanted)
        } else {
            Typed::Other(wanted)
        }
    }
}

impl Typed {
    /// Whether Enter takes the name, with `found` models in the list that
    /// have what was typed. A whole name is meant as it is. One that is on
    /// no list may be the beginning of one that is, so it is taken only
    /// when nothing else fits and the service is not about to say more.
    #[must_use]
    pub const fn is_meant(&self, service: &Service, found: usize) -> bool {
        match self {
            Self::Nothing => false,
            Self::Runs(_) | Self::Listed(_) => true,
            Self::Other(_) => found == 0 && !(service.asking && service.at.is_none()),
        }
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::prelude::ListedModel;

    use super::*;
    use crate::models::{Offer, Origin, Place};
    use crate::roster::Grown;

    fn offer(provider: &str, service: Option<&str>, model: &str) -> Offer {
        Offer {
            provider: provider.to_owned(),
            service: service.map(str::to_owned),
            model: model.to_owned(),
            name: model.to_owned(),
            origin: Origin::Setup,
            place: Place::Here,
            efforts: Vec::new(),
            own_effort: None,
            signed: false,
        }
    }

    fn service(listed: &[&str]) -> Service {
        Service {
            provider: Arc::from("local"),
            listed: listed
                .iter()
                .map(|name| ListedModel::named(*name))
                .collect(),
            at: Some(7),
            ..Service::default()
        }
    }

    fn catalog() -> Catalog {
        Catalog {
            running: Some(Grown {
                offers: Arc::from([
                    offer("local", None, "main"),
                    offer("local/further", Some("local"), "further"),
                    offer("cloud", None, "big"),
                ]),
                providers: Arc::default(),
            }),
            ..Catalog::default()
        }
    }

    fn wanted(model: &str) -> Wanted {
        Wanted {
            provider: Arc::from("local"),
            model: Arc::from(model),
        }
    }

    #[test]
    fn a_name_is_what_can_be_seen_of_it() {
        assert_eq!(name("  vendor/big:2 "), "vendor/big:2");
        assert_eq!(name("big\n"), "big");
        assert_eq!(name("\u{feff}b\u{202e}ig\u{1b}"), "big");
        assert_eq!(name(" \n "), "");
        assert_eq!(name(&"x".repeat(5000)).len(), LONGEST);
    }

    #[test]
    fn a_name_is_a_model_the_engine_has_one_on_the_list_or_another() {
        let catalog = catalog();
        let service = service(&["main", "further", "small"]);
        let typed = |text| catalog.typed(&service, text);

        assert_eq!(typed("  "), Typed::Nothing);
        assert_eq!(typed("main"), Typed::Runs(Arc::from("local")));
        assert_eq!(typed("further "), Typed::Runs(Arc::from("local/further")));
        assert_eq!(typed("small"), Typed::Listed(wanted("small")));
        assert_eq!(typed("smal"), Typed::Other(wanted("smal")));
        // The same name at another provider is another model.
        assert_eq!(typed("big"), Typed::Other(wanted("big")));
        // Services tell names apart by their case.
        assert_eq!(typed("Main"), Typed::Other(wanted("Main")));
    }

    #[test]
    fn nothing_is_asked_for_before_it_is_known_what_the_engine_has() {
        let catalog = Catalog::default();
        assert_eq!(catalog.typed(&service(&[]), "main"), Typed::Nothing);
    }

    #[test]
    fn enter_takes_a_whole_name_and_no_beginning_of_one() {
        let known = service(&["small"]);
        assert!(!Typed::Nothing.is_meant(&known, 0));
        assert!(Typed::Runs(Arc::from("local")).is_meant(&known, 3));
        assert!(Typed::Listed(wanted("small")).is_meant(&known, 2));
        assert!(Typed::Other(wanted("new")).is_meant(&known, 0));
        assert!(!Typed::Other(wanted("sma")).is_meant(&known, 1));

        // The list is on its way for the first time.
        let asked = Service {
            asking: true,
            at: None,
            ..service(&[])
        };
        assert!(!Typed::Other(wanted("sma")).is_meant(&asked, 0));
        // It gave none, so the name is all there is.
        let none = Service {
            at: None,
            ..service(&[])
        };
        assert!(Typed::Other(wanted("new")).is_meant(&none, 0));
    }
}
