//! What a window is shown of the models a provider has.
//!
//! Pure: the actor feeds it what happened and carries out what it asks
//! for.

use std::collections::BTreeMap;
use std::sync::Arc;

use acton_ai::prelude::ListedModel;

use crate::account::Further;
use crate::roster::Grown;

/// A model of a provider the engine may not have yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    /// The provider, by its name in the setup.
    pub provider: Arc<str>,
    /// The model, as the provider's service calls it.
    pub model: Arc<str>,
}

impl From<&Further> for Wanted {
    fn from(further: &Further) -> Self {
        Self {
            provider: Arc::from(further.provider.as_str()),
            model: Arc::from(further.model.as_str()),
        }
    }
}

/// What one provider's service said about its models.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Service {
    /// The provider, by its name in the setup.
    pub provider: Arc<str>,
    /// Whether it is being asked now.
    pub asking: bool,
    /// The models it last said it has, those the engine has among them.
    pub listed: Arc<[ListedModel]>,
    /// When it said so, in seconds since 1970. `None` when it never has.
    pub at: Option<u64>,
    /// Why there is no newer list, in the engine's words.
    pub why: Option<Arc<str>>,
}

/// What came of asking the engine to take a model in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Came {
    /// The number the window asked under.
    pub ask: u64,
    /// The model.
    pub wanted: Wanted,
    /// The model as the engine has it, or why it is not there, in the
    /// engine's words.
    pub outcome: Result<Joined, Arc<str>>,
}

/// A model the engine took in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    /// Its name among the engine's providers.
    pub name: Arc<str>,
    /// What there is to say about it, in the engine's words.
    pub notices: Arc<[String]>,
    /// Whether it is on the last list its service gave. `Some(false)` may
    /// be a name that was typed wrong. `None` when there is no list.
    pub listed: Option<bool>,
}

/// Whether a model that joined is there at the next start as well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Keeping {
    /// Not until the person has it answer.
    NotYet,
    /// It is being written to the app's own file.
    Writing,
    /// The app's own file has it.
    Written,
    /// It is not, and why where the engine said.
    OnlyNow(Option<Arc<str>>),
}

/// Everything there is to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    /// The providers whose services can be asked, in the setup's order.
    pub services: Vec<Service>,
    /// The model that is joining, and the number it was asked under.
    pub joining: Option<(u64, Wanted)>,
    /// What came of the last one that was to join.
    pub came: Option<Came>,
    /// The models that joined in this run, by the engine's name for each.
    pub joined: BTreeMap<Arc<str>, (Wanted, Keeping)>,
    /// What the engine has now. `None` until that was read.
    pub running: Option<Grown>,
}

/// What a service said, or why it said nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    /// The models and when the service said so, if there is any such list
    /// from this run.
    pub list: Option<(Vec<ListedModel>, u64)>,
    /// Why the list is not a new one.
    pub why: Option<Arc<str>>,
}

/// Something that happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The person opened the list of models.
    Opened,
    /// A service was asked, and this is what came of it.
    Told {
        /// The provider.
        provider: Arc<str>,
        /// What it said.
        told: Told,
    },
    /// The person picked a model the engine does not have.
    Wanted {
        /// The number the window asks under.
        ask: u64,
        /// The model.
        wanted: Wanted,
    },
    /// The engine took a model in, or did not.
    Came(Came),
    /// The engine has these models now.
    Runs(Grown),
    /// The person had this model answer, by the engine's name for it.
    Used(Arc<str>),
    /// What came of writing a model to the app's own file.
    Kept {
        /// The engine's name for it.
        name: Arc<str>,
        /// Why it was not written, where it was not.
        outcome: Result<(), Arc<str>>,
    },
}

/// Something for the actor to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Ask a provider's service which models it has.
    Ask(Arc<str>),
    /// Have the engine take a model in.
    Join(u64, Wanted),
    /// Write a model that joined to the app's own file, so that it is
    /// there at the next start.
    Keep(Arc<str>, Wanted),
}

/// What is said of a model that was joining when the actor stopped.
const INTERRUPTED: &str = "The app lost sight of it while it was joining. Try again.";

/// The view, and what the actor goes by to keep it.
#[derive(Clone, Debug, Default)]
pub struct CatalogState {
    view: Catalog,
    /// Whether there is a file of the app's own to write to.
    writes: bool,
}

impl CatalogState {
    /// The start: nobody has been asked anything. `asks` are the
    /// providers whose services can be asked, and `writes` says whether
    /// the setup is the app's own file.
    #[must_use]
    pub fn of(asks: &[Arc<str>], writes: bool) -> Self {
        let services = asks
            .iter()
            .map(|provider| Service {
                provider: Arc::clone(provider),
                ..Service::default()
            })
            .collect();
        Self {
            view: Catalog {
                services,
                ..Catalog::default()
            },
            writes,
        }
    }

    /// Goes on from what the last incarnation of the actor published.
    /// What it was still waiting for is not coming any more.
    #[must_use]
    pub fn after(mut self, last: &Catalog) -> Self {
        for service in &mut self.view.services {
            if let Some(before) = last.service(&service.provider) {
                *service = Service {
                    asking: false,
                    ..before.clone()
                };
            }
        }
        self.view.came = match &last.joining {
            Some((ask, wanted)) => Some(Came {
                ask: *ask,
                wanted: wanted.clone(),
                outcome: Err(Arc::from(INTERRUPTED)),
            }),
            None => last.came.clone(),
        };
        self.view.joined = last
            .joined
            .iter()
            .map(|(name, (wanted, keeping))| {
                let keeping = match keeping {
                    Keeping::Writing => Keeping::NotYet,
                    other => other.clone(),
                };
                (Arc::clone(name), (wanted.clone(), keeping))
            })
            .collect();
        self.view.running.clone_from(&last.running);
        self
    }

    /// What a window is shown.
    #[must_use]
    pub const fn view(&self) -> &Catalog {
        &self.view
    }

    /// Takes in something that happened. Returns what it calls for.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        let view = &mut self.view;
        match event {
            Event::Opened => view
                .services
                .iter_mut()
                .filter(|service| !service.asking)
                .map(|service| {
                    service.asking = true;
                    Effect::Ask(Arc::clone(&service.provider))
                })
                .collect(),
            Event::Told { provider, told } => {
                let service = view
                    .services
                    .iter_mut()
                    .find(|service| service.provider == provider);
                if let Some(service) = service {
                    service.asking = false;
                    service.why = told.why;
                    if let Some((models, at)) = told.list {
                        service.listed = models.into_iter().filter(readable).collect();
                        service.at = Some(at);
                    }
                }
                Vec::new()
            }
            // One at a time: the window says that one is joining, and has
            // no other to press meanwhile.
            Event::Wanted { .. } if view.joining.is_some() => Vec::new(),
            Event::Wanted { ask, wanted } => {
                view.joining = Some((ask, wanted.clone()));
                vec![Effect::Join(ask, wanted)]
            }
            Event::Came(came) => {
                view.joining = None;
                // A provider's own model has the provider's name. It is the
                // setup's, and there is nothing to write down of it.
                if let Ok(Joined { name, .. }) = &came.outcome
                    && *name != came.wanted.provider
                {
                    let keeping = if self.writes {
                        Keeping::NotYet
                    } else {
                        Keeping::OnlyNow(None)
                    };
                    view.joined
                        .entry(Arc::clone(name))
                        .or_insert_with(|| (came.wanted.clone(), keeping));
                }
                view.came = Some(came);
                Vec::new()
            }
            Event::Runs(running) => {
                view.running = Some(running);
                Vec::new()
            }
            Event::Used(name) => match view.joined.get_mut(&name) {
                Some((wanted, keeping @ Keeping::NotYet)) => {
                    *keeping = Keeping::Writing;
                    vec![Effect::Keep(name, wanted.clone())]
                }
                _ => Vec::new(),
            },
            Event::Kept { name, outcome } => {
                if let Some((_, keeping)) = view.joined.get_mut(&name) {
                    *keeping = match outcome {
                        Ok(()) => Keeping::Written,
                        Err(why) => Keeping::OnlyNow(Some(why)),
                    };
                }
                Vec::new()
            }
        }
    }
}

/// Whether a name a service gave can be shown and asked for as it is. The
/// engine hands names on as the service wrote them.
fn readable(model: &ListedModel) -> bool {
    let plain = |text: &str| !text.chars().any(char::is_control);
    !model.name.is_empty()
        && model.name.trim() == model.name
        && plain(&model.name)
        && model.label.as_deref().is_none_or(plain)
}

impl Catalog {
    /// What the service of `provider` said.
    #[must_use]
    pub fn service(&self, provider: &str) -> Option<&Service> {
        self.services
            .iter()
            .find(|service| &*service.provider == provider)
    }

    /// The models of `service` that the engine does not have, in the
    /// order the service gave them. The others are picked by the name
    /// they have in the list already.
    pub fn more<'a>(&'a self, service: &'a Service) -> impl Iterator<Item = &'a ListedModel> {
        let has = self.running.as_ref().map(|running| &running.offers);
        service.listed.iter().filter(move |listed| {
            !has.is_some_and(|offers| {
                offers.iter().any(|offer| {
                    offer.reached_through() == &*service.provider && offer.model == listed.name
                })
            })
        })
    }
}

/// Whether `model` is one the person looks for by what they `typed`: each
/// word of it is in the model's name or its label, however it is written.
#[must_use]
pub fn fits(model: &ListedModel, typed: &str) -> bool {
    let name = model.name.to_lowercase();
    let label = model.label.as_deref().unwrap_or_default().to_lowercase();
    typed
        .to_lowercase()
        .split_whitespace()
        .all(|word| name.contains(word) || label.contains(word))
}

#[cfg(test)]
mod tests {
    use acton_ai::llm::ReasoningEffort;

    use super::*;
    use crate::models::{Offer, Origin, Place};

    fn wanted(model: &str) -> Wanted {
        Wanted {
            provider: Arc::from("local"),
            model: Arc::from(model),
        }
    }

    fn state(writes: bool) -> CatalogState {
        CatalogState::of(&[Arc::from("local"), Arc::from("cloud")], writes)
    }

    fn told(names: &[&str]) -> Event {
        Event::Told {
            provider: Arc::from("local"),
            told: Told {
                list: Some((
                    names.iter().map(|name| ListedModel::named(*name)).collect(),
                    7,
                )),
                why: None,
            },
        }
    }

    fn came(ask: u64, model: &str) -> Event {
        Event::Came(Came {
            ask,
            wanted: wanted(model),
            outcome: Ok(Joined {
                name: Arc::from(format!("local/{model}")),
                notices: Arc::default(),
                listed: Some(true),
            }),
        })
    }

    fn offer(provider: &str, service: Option<&str>, model: &str) -> Offer {
        Offer {
            provider: provider.to_owned(),
            service: service.map(str::to_owned),
            model: model.to_owned(),
            name: model.to_owned(),
            origin: Origin::Setup,
            place: Place::Here,
            efforts: vec![ReasoningEffort::Low],
            own_effort: None,
            signed: false,
        }
    }

    fn names(state: &CatalogState) -> Vec<&str> {
        let view = state.view();
        view.more(&view.services[0])
            .map(|model| model.name.as_str())
            .collect()
    }

    #[test]
    fn a_service_is_asked_when_the_list_opens_and_not_twice_at_once() {
        let mut state = state(true);
        assert_eq!(
            state.apply(Event::Opened),
            [
                Effect::Ask(Arc::from("local")),
                Effect::Ask(Arc::from("cloud"))
            ]
        );
        assert!(state.apply(Event::Opened).is_empty());
        state.apply(told(&["big"]));
        assert_eq!(
            state.apply(Event::Opened),
            [Effect::Ask(Arc::from("local"))]
        );
        // What it said before stays while it is asked again.
        assert_eq!(names(&state), ["big"]);
    }

    #[test]
    fn only_what_the_engine_does_not_have_is_more() {
        let mut state = state(true);
        state.apply(told(&["main", "further", "big", "other"]));
        state.apply(Event::Runs(Grown {
            offers: Arc::from([
                offer("local", None, "main"),
                offer("local/further", Some("local"), "further"),
                // The same model at another provider is another model.
                offer("cloud", None, "big"),
            ]),
            providers: Arc::default(),
            windows: Arc::default(),
            listed: Arc::default(),
        }));
        assert_eq!(names(&state), ["big", "other"]);
    }

    #[test]
    fn a_service_that_does_not_answer_keeps_its_last_list() {
        let mut state = state(true);
        state.apply(told(&["big"]));
        state.apply(Event::Told {
            provider: Arc::from("local"),
            told: Told {
                list: None,
                why: Some(Arc::from("It did not answer.")),
            },
        });
        assert_eq!(names(&state), ["big"]);
        let service = &state.view().services[0];
        assert_eq!(service.at, Some(7));
        assert_eq!(service.why.as_deref(), Some("It did not answer."));
    }

    #[test]
    fn a_name_that_cannot_be_shown_as_it_is_is_left_out() {
        let mut state = state(true);
        state.apply(told(&[
            "",
            " padded",
            "two\nlines",
            "\u{1b}[31mred",
            "fine",
        ]));
        assert_eq!(names(&state), ["fine"]);
    }

    #[test]
    fn a_model_joins_and_is_written_once_it_is_used() {
        let mut state = state(true);
        let ask = Event::Wanted {
            ask: 3,
            wanted: wanted("big"),
        };
        assert_eq!(state.apply(ask), [Effect::Join(3, wanted("big"))]);
        // Another press meanwhile changes nothing.
        let other = Event::Wanted {
            ask: 4,
            wanted: wanted("other"),
        };
        assert!(state.apply(other).is_empty());
        assert!(state.apply(came(3, "big")).is_empty());
        assert!(state.view().joining.is_none());

        let name: Arc<str> = Arc::from("local/big");
        assert_eq!(state.view().joined[&name].1, Keeping::NotYet);
        assert_eq!(
            state.apply(Event::Used(Arc::clone(&name))),
            [Effect::Keep(Arc::clone(&name), wanted("big"))]
        );
        assert!(state.apply(Event::Used(Arc::clone(&name))).is_empty());
        state.apply(Event::Kept {
            name: Arc::clone(&name),
            outcome: Ok(()),
        });
        assert_eq!(state.view().joined[&name].1, Keeping::Written);
        assert!(state.apply(Event::Used(name)).is_empty());
    }

    #[test]
    fn a_model_of_the_setup_is_never_written() {
        let mut state = state(true);
        assert!(state.apply(Event::Used(Arc::from("local"))).is_empty());
    }

    #[test]
    fn without_a_file_of_the_apps_own_nothing_is_written() {
        let mut state = state(false);
        state.apply(came(1, "big"));
        let name: Arc<str> = Arc::from("local/big");
        assert_eq!(state.view().joined[&name].1, Keeping::OnlyNow(None));
        assert!(state.apply(Event::Used(name)).is_empty());
    }

    #[test]
    fn a_providers_own_model_did_not_join() {
        let mut state = state(true);
        state.apply(Event::Came(Came {
            ask: 1,
            wanted: wanted("main"),
            outcome: Ok(Joined {
                name: Arc::from("local"),
                notices: Arc::default(),
                listed: None,
            }),
        }));
        assert!(state.view().came.is_some());
        assert!(state.view().joined.is_empty());
        assert!(state.apply(Event::Used(Arc::from("local"))).is_empty());
    }

    #[test]
    fn a_refused_model_is_not_among_those_that_joined() {
        let mut state = state(true);
        state.apply(Event::Came(Came {
            ask: 1,
            wanted: wanted("big"),
            outcome: Err(Arc::from("It has no price.")),
        }));
        assert!(state.view().joined.is_empty());
        assert!(state.view().came.is_some());
    }

    #[test]
    fn an_actor_that_starts_again_waits_for_nothing_the_last_one_asked() {
        let mut before = state(true);
        before.apply(Event::Opened);
        before.apply(told(&["big"]));
        before.apply(came(1, "small"));
        before.apply(Event::Used(Arc::from("local/small")));
        before.apply(Event::Wanted {
            ask: 2,
            wanted: wanted("big"),
        });
        let after = state(true).after(before.view());
        let view = after.view();
        assert!(view.services.iter().all(|service| !service.asking));
        assert_eq!(names(&after), ["big"]);
        assert!(view.joining.is_none());
        let came = view.came.as_ref().expect("the window is told");
        assert_eq!((came.ask, came.outcome.is_err()), (2, true));
        assert_eq!(view.joined["local/small"].1, Keeping::NotYet);
    }

    #[test]
    fn a_model_is_found_by_the_words_of_its_name_or_label() {
        let model = ListedModel::named("vendor/Large-3").with_label("The Big One");
        for typed in ["", "large", "VENDOR 3", "big one", "large big"] {
            assert!(fits(&model, typed), "{typed}");
        }
        assert!(!fits(&model, "large small"));
    }
}
