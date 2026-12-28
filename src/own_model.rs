//! What answers a chat that keeps a model of its own.
//!
//! A chat keeps the model it is on, by the name of the engine's provider,
//! with the effort and the temperature it is asked at. The engine's session
//! saves that with the chat. An engine is started for one chat, and this says
//! what it is started with: the chat's own model, or the last pick for a new
//! chat and for one that was saved before chats kept any.
//!
//! A chat whose model the setup no longer has gets no other one by itself.
//! It is opened, what is sent in it is held, and the person says what
//! answers. Everything here is pure, and says nothing about how that looks.

use acton_ai::config::conversation::{ConversationChoice, ConversationSettings, Finds, OpensOn};
use acton_ai::config::{ActonAIConfig, model_name};
use acton_ai::llm::SamplingParams;
use acton_ai::providers::ProviderInfo;
use acton_ai::session::note::Sent;

use crate::account::{Choice, Effort, Further, Remembered};
use crate::models::{self, Leaves, Offer, Place};
use crate::setup::{self, Origin, Setup};

/// What an engine for a chat is started with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Starts {
    /// What answers, and with which effort.
    pub with: Remembered,
    /// The chat's own model, by the engine's name for it, where the setup
    /// does not have it any more. The last pick answers then, and nothing of
    /// the chat may go to it before the person says so.
    pub gone: Option<String>,
}

/// What an engine for a chat is started with. `own` is what the chat keeps,
/// `last` is what the person picked last in any chat, and `setup` is the
/// setup it is started from, if there is a file.
///
/// The effort goes with the model. A chat that keeps a model has the effort
/// it keeps, which is none where the person picked none in it, and only a
/// chat without a model has the last one.
#[must_use]
pub fn starts(own: &ConversationSettings, last: &Remembered, setup: Option<&Setup>) -> Starts {
    let effort = own.sampling().reasoning_effort;
    let own = kept(own);
    let Some(name) = own.provider() else {
        return Starts {
            with: Remembered {
                choice: last.choice.clone(),
                effort: effort.or(last.effort),
            },
            gone: None,
        };
    };
    let setup = setup.map(|setup| (setup.source.origin, &setup.config));
    let choice = found(&own, name, setup);
    Starts {
        gone: choice.is_none().then(|| name.to_owned()),
        with: Remembered {
            choice: choice.unwrap_or_else(|| last.choice.clone()),
            effort,
        },
    }
}

/// The pick that has an engine answer with the model `own` keeps, which it
/// calls `name`: a model of the plan, a provider of the setup, or a further
/// model of one, which can be one that has to join again
/// ([`setup::joins_again`]). `None` when the setup does not have it any more.
///
/// The engine says which of its providers a chat's own is, so a further
/// model that has become its provider's main one since is found as that.
fn found(
    own: &ConversationSettings,
    name: &str,
    setup: Option<(Origin, &ActonAIConfig)>,
) -> Option<Choice> {
    if let Some(model) = models::plan_model(name) {
        return Some(Choice::Plan {
            model: model.to_owned(),
        });
    }
    let (origin, config) = setup?;
    let providers = config.provider_infos();
    let finds = match origin {
        Origin::Shared => Finds::new(&providers),
        // The app writes each model it uses to its own file, so one that is
        // not there was taken out of it.
        Origin::Own | Origin::Folder => Finds::new(&providers).with_every_model_listed(),
    };
    match own.opens_on(&finds) {
        OpensOn::Chosen(name) => {
            let info = providers.iter().find(|info| info.name == name)?;
            let further = (info.service != info.name).then(|| Further {
                provider: info.service.clone(),
                model: info.model.clone(),
            });
            Some(Choice::Provider { name, further })
        }
        OpensOn::ToAdd { provider, model } => Some(Choice::Provider {
            name: model_name(&provider, &model),
            further: Some(Further { provider, model }),
        }),
        _ => None,
    }
}

/// The model that answers with `choice`, for saying where a chat would be
/// sent before an engine is started on it. `None` when the setup leaves open
/// what answers.
#[must_use]
pub fn offer(choice: &Choice, setup: Option<&Setup>) -> Option<Offer> {
    if let Choice::Plan { model } = choice {
        return Some(models::on_plan(model, model));
    }
    let (origin, config) = setup.map(|setup| (setup.source.origin, &setup.config))?;
    of_setup(choice, origin, config)
}

fn of_setup(choice: &Choice, origin: Origin, config: &ActonAIConfig) -> Option<Offer> {
    let offers = models::of_setup(config);
    let main = |entry: &str| offers.iter().find(|offer| offer.provider == entry).cloned();
    // A further model runs where its provider does.
    let further = |entry: &str, model: &str| {
        main(entry).map(|main| Offer {
            provider: model_name(entry, model),
            service: Some(entry.to_owned()),
            model: model.to_owned(),
            name: model.to_owned(),
            ..main
        })
    };
    if let Some(joins) = setup::joins_again(origin, config, choice) {
        return further(&joins.provider, &joins.model);
    }
    let name = setup::answering(config, choice)?;
    main(&name).or_else(|| {
        config.providers.iter().find_map(|(entry, provider)| {
            setup::further_models(entry, provider)
                .find(|(known, _)| *known == name)
                .and_then(|(_, model)| further(entry, model))
        })
    })
}

/// What the next engine answers a saved chat with, as the setup says it
/// before that engine is started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comes {
    /// The model. `None` when nobody can say which.
    pub offer: Option<Offer>,
    /// The chat's own model, where it is gone.
    pub gone: Option<String>,
}

impl Comes {
    /// The same with the model under the name `known` has for it, which is
    /// asked by the engine's name for its provider. The plan's list shows a
    /// model under another name than a request has.
    #[must_use]
    pub fn named_like(mut self, known: impl FnOnce(&str) -> Option<String>) -> Self {
        if let Some(offer) = &mut self.offer
            && let Some(name) = known(&offer.provider)
        {
            offer.name = name;
        }
        self
    }

    /// Where the chat would be sent that it was not sent before, given where
    /// its latest question went. A chat whose model is gone is sent nowhere
    /// until the person has said what answers.
    #[must_use]
    pub fn leaves(&self, last: Option<&Sent>) -> Option<Leaves> {
        match self.gone {
            Some(_) => None,
            None => models::opens_away(self.offer.as_ref(), last),
        }
    }

    /// Where the chat may be sent without another question once it is open:
    /// where the model runs that was asked about, or where it was sent last
    /// when it has no model.
    #[must_use]
    pub fn lets_to(&self, last: Option<&Sent>) -> Option<Place> {
        match self.gone {
            Some(_) => last.and_then(models::place_of),
            None => self.offer.as_ref().map(|offer| offer.place.clone()),
        }
    }
}

/// What a chat keeps of `own`, without what it was only asked for while it
/// was open.
#[must_use]
pub fn kept(own: &ConversationSettings) -> ConversationSettings {
    ConversationSettings::read(own.written().as_deref())
}

/// The settings a chat is opened with in an engine where `answering`
/// answers, with `effort` for a chat that has no model of its own.
///
/// What starts a chat is kept with it. So a pick in another chat, or
/// another default in the setup, does not move it later.
///
/// With `for_now` that model only stands in for another one, which joins
/// again or is gone. The chat keeps what it has then, and the person's next
/// pick, or the model once it is there, is what it gets.
#[must_use]
pub fn opened_with(
    own: &ConversationSettings,
    answering: &ProviderInfo,
    effort: Effort,
    for_now: bool,
) -> ConversationSettings {
    let own = kept(own);
    let has_one = own.provider().is_some();
    if !for_now {
        return if has_one {
            own
        } else {
            own.starting_on(answering, effort)
        };
    }
    let own = if has_one {
        own
    } else {
        // It has the effort it starts with, and not the model.
        without_a_model(&own.starting_on(answering, effort))
    };
    own.asked_for(Some(answering.name.clone()), SamplingParams::default())
}

/// The same chat without its model, for one the person just picked another
/// for. It keeps its effort and its temperature.
#[must_use]
pub fn without_a_model(own: &ConversationSettings) -> ConversationSettings {
    let mut own = kept(own);
    own.follow(ConversationChoice::Provider(None));
    own
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use acton_ai::llm::{ProviderConfig, ReasoningEffort};
    use serde_json::{Value, json};

    use super::*;
    use crate::setup::Candidate;

    const TWO: &str = r#"
        default_provider = "here"

        [providers.here]
        type = "ollama"
        model = "gemma"
        base_url = "http://127.0.0.1:11434"

        [providers.here.models.big]

        [providers.far]
        type = "openai"
        model = "large"
        base_url = "https://api.example.com/v1"
        "#;

    fn setup(origin: Origin) -> Setup {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("own.toml");
        std::fs::write(&file, TWO).expect("a file");
        let read = setup::read(&[Candidate { origin, file }]).expect("a setup");
        Setup {
            source: Candidate {
                origin,
                file: PathBuf::from("own.toml"),
            },
            ..read
        }
    }

    fn own(kept: &Value) -> ConversationSettings {
        ConversationSettings::read(Some(&kept.to_string()))
    }

    fn picked(name: &str, further: Option<(&str, &str)>) -> Choice {
        Choice::Provider {
            name: name.to_owned(),
            further: further.map(|(provider, model)| Further {
                provider: provider.to_owned(),
                model: model.to_owned(),
            }),
        }
    }

    fn last() -> Remembered {
        Remembered {
            choice: picked("far", None),
            effort: Some(ReasoningEffort::Low),
        }
    }

    fn answering(name: &str) -> ProviderInfo {
        ProviderInfo::of(name, &ProviderConfig::ollama("gemma"))
    }

    /// The provider, the effort and the temperature a chat keeps.
    fn holds(own: &ConversationSettings) -> (Option<String>, Effort, Option<f64>) {
        let kept = kept(own);
        let sampling = kept.sampling();
        (
            kept.provider().map(str::to_owned),
            sampling.reasoning_effort,
            sampling.temperature,
        )
    }

    #[test]
    fn a_chat_with_no_model_of_its_own_starts_with_the_last_pick() {
        let setup = setup(Origin::Own);
        let new = starts(&ConversationSettings::default(), &last(), Some(&setup));
        assert_eq!(
            new,
            Starts {
                with: last(),
                gone: None
            }
        );

        // An effort it has already stays.
        let high = own(&json!({ "reasoning_effort": "high" }));
        let with = starts(&high, &last(), Some(&setup)).with;
        assert_eq!(with.effort, Some(ReasoningEffort::High));
        assert_eq!(with.choice, last().choice);
    }

    #[test]
    fn a_chats_own_model_comes_before_the_last_pick_and_brings_its_effort() {
        let setup = setup(Origin::Own);
        let here = starts(&own(&json!({ "provider": "here" })), &last(), Some(&setup));
        // No effort was picked in it, so the last one is not its own either.
        assert_eq!(here.with, picked("here", None).into());
        assert_eq!(here.gone, None);

        let kept = own(&json!({ "provider": "here/big", "reasoning_effort": "high" }));
        let big = starts(&kept, &last(), Some(&setup));
        assert_eq!(big.with.choice, picked("here/big", Some(("here", "big"))));
        assert_eq!(big.with.effort, Some(ReasoningEffort::High));

        // A model of the plan is in no setup file.
        let plan = own(&json!({ "provider": models::plan_provider("gpt-x") }));
        let model = "gpt-x".to_owned();
        assert_eq!(
            starts(&plan, &last(), None).with.choice,
            Choice::Plan { model }
        );
    }

    #[test]
    fn a_model_the_setup_does_not_have_is_gone_and_the_last_pick_stands_in() {
        let kept = own(&json!({ "provider": "old", "reasoning_effort": "high" }));
        for setup in [Some(setup(Origin::Own)), None] {
            let starts = starts(&kept, &last(), setup.as_ref());
            assert_eq!(starts.gone.as_deref(), Some("old"));
            assert_eq!(starts.with.choice, last().choice);
            assert_eq!(starts.with.effort, Some(ReasoningEffort::High));
        }
        // One the app's own file does not name was taken out of it. The
        // command's file cannot say so, and there it joins again.
        let kept = own(&json!({ "provider": "here/new" }));
        let gone = |origin| starts(&kept, &last(), Some(&setup(origin))).gone;
        assert_eq!(gone(Origin::Own).as_deref(), Some("here/new"));
        assert_eq!(gone(Origin::Shared), None);
    }

    #[test]
    fn a_name_a_chat_keeps_is_found_in_the_setup_again() -> Result<(), Box<dyn std::error::Error>> {
        let config = acton_ai::config::from_str(&format!(
            "{TWO}\n[providers.here.models.\"in/file\"]\n\n\
             [providers.\"here/second\"]\ntype = \"ollama\"\nmodel = \"other\"\n"
        ))?;
        let find = |origin, name: &str| {
            let own = own(&json!({ "provider": name }));
            found(&own, name, Some((origin, &config)))
        };
        for (origin, name, choice) in [
            (Origin::Own, "here", picked("here", None)),
            // A provider whose name looks like another's further model.
            (Origin::Own, "here/second", picked("here/second", None)),
            (
                Origin::Own,
                "here/in/file",
                picked("here/in/file", Some(("here", "in/file"))),
            ),
            (
                Origin::Shared,
                "here/new",
                picked("here/new", Some(("here", "new"))),
            ),
            (
                Origin::Shared,
                "here/second/new",
                picked("here/second/new", Some(("here/second", "new"))),
            ),
            // A further model once, and its provider's main one now.
            (Origin::Own, "here/gemma", picked("here", None)),
            (Origin::Shared, "far/large", picked("far", None)),
        ] {
            assert_eq!(find(origin, name), Some(choice), "{name}");
        }
        // Only the command's file can lack a model that is to join again.
        assert_eq!(find(Origin::Own, "here/new"), None);
        for nothing in ["gone", "gone/new", "here/"] {
            assert_eq!(find(Origin::Shared, nothing), None, "{nothing}");
        }
        Ok(())
    }

    #[test]
    fn where_a_chat_would_be_sent_is_known_before_an_engine_runs() {
        let place = |choice: &Choice, origin| {
            offer(choice, Some(&setup(origin))).map(|offer| (offer.name, offer.place))
        };
        let far = Place::Away("api.example.com".to_owned());
        assert_eq!(
            place(&picked("far", None), Origin::Own),
            Some(("large".to_owned(), far.clone()))
        );
        assert_eq!(
            place(&picked("here/big", Some(("here", "big"))), Origin::Own),
            Some(("big".to_owned(), Place::Here))
        );
        // One that joins again runs where its provider does.
        let joins = picked("far/new", Some(("far", "new")));
        assert_eq!(place(&joins, Origin::Shared), Some(("new".to_owned(), far)));
        // Nothing picked: the setup's own.
        assert_eq!(
            place(&Choice::Setup, Origin::Own),
            Some(("gemma".to_owned(), Place::Here))
        );
        assert_eq!(offer(&Choice::Setup, None), None);
        let plan = Choice::Plan {
            model: "gpt-x".to_owned(),
        };
        assert!(offer(&plan, None).is_some_and(|offer| !offer.place.is_here()));
    }

    #[test]
    fn a_chat_is_asked_about_only_where_its_own_model_would_send_it() {
        let setup = setup(Origin::Own);
        let comes = |name: &str| Comes {
            offer: offer(&picked(name, None), Some(&setup)),
            gone: None,
        };
        let there = Sent::Host("api.example.com".to_owned());
        assert_eq!(comes("here").leaves(None), None);
        assert_eq!(comes("far").leaves(Some(&there)), None);
        let leaves = comes("far").leaves(Some(&Sent::Here)).expect("a new place");
        assert_eq!(leaves.model.as_deref(), Some("large"));

        // It is sent nowhere while its model is gone, and the place it was
        // sent to is the only one it may go to.
        let gone = Comes {
            gone: Some("old".to_owned()),
            ..comes("far")
        };
        assert_eq!(gone.leaves(Some(&Sent::Here)), None);
        assert_eq!(gone.lets_to(Some(&Sent::Here)), Some(Place::Here));
        assert_eq!(gone.lets_to(None), None);
        assert_eq!(comes("here").lets_to(Some(&there)), Some(Place::Here));

        // Nobody can say what answers: that is not known to be here.
        assert!(Comes::default().leaves(None).is_some());
    }

    #[test]
    fn a_model_is_named_as_the_list_names_it() {
        let comes = Comes {
            offer: offer(&picked("far", None), Some(&setup(Origin::Own))),
            gone: None,
        };
        let name = |comes: Comes| comes.offer.map(|offer| offer.name);
        let known = |provider: &str| (provider == "far").then(|| "Large One".to_owned());
        assert_eq!(
            name(comes.clone().named_like(known)).as_deref(),
            Some("Large One")
        );
        assert_eq!(name(comes.named_like(|_| None)).as_deref(), Some("large"));
    }

    #[test]
    fn a_new_chat_keeps_what_it_starts_with() {
        let new = ConversationSettings::default();
        let effort = Some(ReasoningEffort::Low);
        let opened = opened_with(&new, &answering("here"), effort, false);
        assert_eq!(holds(&opened), (Some("here".to_owned()), effort, None));

        // A model that only stands in for another is not the chat's.
        let opened = opened_with(&new, &answering("here"), effort, true);
        assert_eq!(opened.provider(), Some("here"));
        assert_eq!(holds(&opened), (None, effort, None));
    }

    #[test]
    fn a_chat_with_a_model_opens_as_it_was_kept() {
        let kept = own(&json!({ "provider": "far", "temperature": 0.25 }));
        let low = Some(ReasoningEffort::Low);
        let opened = opened_with(&kept, &answering("far"), low, false);
        assert_eq!(opened, kept);

        let opened = opened_with(&kept, &answering("here"), low, true);
        assert_eq!(opened.provider(), Some("here"));
        assert_eq!(holds(&opened), (Some("far".to_owned()), None, Some(0.25)));
    }

    #[test]
    fn a_new_pick_takes_the_place_of_the_model_and_of_nothing_else() {
        let kept = own(&json!({
            "provider": "far", "reasoning_effort": "high", "temperature": 0.25
        }));
        let without = without_a_model(&kept);
        let high = Some(ReasoningEffort::High);
        assert_eq!(holds(&without), (None, high, Some(0.25)));

        // The next engine has it keep the model that was picked.
        let opened = opened_with(&without, &answering("here"), high, false);
        assert_eq!(holds(&opened), (Some("here".to_owned()), high, Some(0.25)));
    }
}
