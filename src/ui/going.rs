//! The question before a chat goes on with another model or agent, where
//! that means something the person has to know first.
//!
//! The window asks when somebody picks one that takes the chat to a new
//! place. The chat's session holds to the same rule by itself, and by what
//! it knows of the chat: it refuses what nobody has agreed to. Then the
//! question comes up all the same, so that a yes is one press away.

use std::time::Instant;

use acton_ai::config::conversation::NotChosen;
use acton_ai::providers::ProviderLocation;

use super::agents::choosing::NextAgent;
use crate::chat::{GoOnWith, NotTaken};
use crate::models::{Offer, Place, Running};
use crate::moving::{Move, Own};

/// What the person agreed to for a model, in the questions they were asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Yes {
    /// What the chat gives up for it.
    pub gives_up: Own,
    /// Where all of the chat goes for it.
    pub goes_to: Option<ProviderLocation>,
}

/// A model the person picked, and what they have to know before it answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextModel {
    pub offer: Offer,
    pub means: Move,
    /// Where a yes sends all of the chat.
    pub to: Option<ProviderLocation>,
}

impl NextModel {
    /// What a yes to it agrees to.
    pub fn yes(&self) -> Yes {
        Yes {
            gives_up: self.means.refused,
            goes_to: self.to.clone(),
        }
    }
}

/// What the person picked for the chat that they are asked about first.
pub enum Picked {
    Model(Box<NextModel>),
    Agent(Box<NextAgent>),
}

/// The question, while it stands.
pub struct Going {
    pub picked: Picked,
    /// Whether the chat refused the pick before. What was sent for it waits
    /// there, and goes with a yes.
    pub refused: bool,
    /// From when on it takes an answer. One that comes up by itself takes
    /// none at first: the person may be about to press what was there.
    pub opens: Instant,
}

impl Going {
    /// One that the person's own press brings up.
    pub fn new(picked: Picked) -> Self {
        Self {
            picked,
            refused: false,
            opens: Instant::now(),
        }
    }

    /// Whether it takes an answer by `now`.
    pub fn is_open(&self, now: Instant) -> bool {
        now >= self.opens
    }
}

/// What to ask about a pick the chat did not take because nobody agreed to
/// where it goes. `None` for any other reason, and for a model that is not
/// offered any more.
///
/// `gives_up` is what the chat gave up for the model and has back by now.
/// `was` is whom the chat runs as.
pub fn after_a_refusal(
    last: &NotTaken,
    gives_up: Own,
    was: Option<&str>,
    offers: impl IntoIterator<Item = Offer>,
) -> Option<Picked> {
    let NotChosen::SentElsewhere { to } = &*last.why else {
        return None;
    };
    Some(match last.pick.as_ref()? {
        GoOnWith::Model(provider) => {
            let mut offers = offers.into_iter();
            let mut offer = offers.find(|offer| *offer.provider == **provider)?;
            // The place the chat named is the one a yes counts for. The plan
            // keeps its own name for it.
            if !offer.signed {
                offer.place = Place::of(to);
            }
            Picked::Model(Box::new(NextModel {
                offer,
                means: Move {
                    elsewhere: true,
                    refused: gives_up,
                    ..Move::default()
                },
                to: Some(to.clone()),
            }))
        }
        GoOnWith::Agent(agent) => Picked::Agent(Box::new(NextAgent {
            agent: agent.as_deref().cloned(),
            was: was.map(str::to_owned),
            place: Place::of(to),
            to: to.clone(),
        })),
    })
}

/// Where all of the chat may go for `offer`, by what the person `agreed` to.
/// The model that is part of the app sends nothing anywhere, so it needs no
/// yes. The engine cannot know that: to it the model is a client somebody
/// supplied.
pub fn may_go(
    agreed: Option<ProviderLocation>,
    offer: &Offer,
    running: &Running,
) -> Option<ProviderLocation> {
    let is_part_of_the_app = offer.place == Place::BuiltIn;
    agreed.or_else(|| running.sends_to(offer).filter(|_| is_part_of_the_app))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use acton_ai::agents::AgentFile;

    use super::*;
    use crate::models::{Origin, scripted};

    fn offer(provider: &str, place: Place) -> Offer {
        Offer {
            provider: provider.to_owned(),
            origin: Origin::Setup,
            place,
            ..scripted()
        }
    }

    fn refused(why: NotChosen, pick: GoOnWith) -> NotTaken {
        NotTaken {
            nth: 1,
            why: Arc::new(why),
            pick: Some(pick),
        }
    }

    fn far() -> ProviderLocation {
        ProviderLocation::at("https://api.example.com/v1")
    }

    #[test]
    fn a_model_the_chat_refused_is_asked_about_with_the_place_the_chat_named() {
        let own = Own {
            effort: Some(acton_ai::llm::ReasoningEffort::High),
            ..Own::default()
        };
        let last = refused(
            NotChosen::SentElsewhere { to: far() },
            GoOnWith::Model("cloud".into()),
        );
        // The list may be of before the setup was changed.
        let old = offer("cloud", Place::Here);
        let offers = [offer("local", Place::Here), old];
        let Some(Picked::Model(next)) = after_a_refusal(&last, own, None, offers) else {
            panic!("there is something to ask");
        };
        assert_eq!(next.offer.place, Place::Away("api.example.com".to_owned()));
        assert!(next.means.asks());
        let yes = next.yes();
        assert_eq!(yes.goes_to, Some(far()));
        assert_eq!(yes.gives_up, own, "it gives up what it was given back");
    }

    #[test]
    fn an_agent_the_chat_refused_is_asked_about_too() {
        let why = || NotChosen::SentElsewhere { to: far() };
        let reviewer = Arc::new(AgentFile::new("reviewer", "Looks").into());
        let last = refused(why(), GoOnWith::Agent(Some(reviewer)));
        let ask = |last| after_a_refusal(last, Own::default(), Some("planner"), []);
        let Some(Picked::Agent(next)) = ask(&last) else {
            panic!("there is something to ask");
        };
        assert_eq!(next.to, far());
        assert!(next.question(2).contains("api.example.com"));

        let last = refused(why(), GoOnWith::Agent(None));
        let Some(Picked::Agent(next)) = ask(&last) else {
            panic!("there is something to ask");
        };
        assert!(next.question(2).starts_with("Without planner"));
    }

    #[test]
    fn a_pick_that_no_yes_would_help_is_no_question() {
        let model = || GoOnWith::Model("cloud".into());
        let offers = || [offer("cloud", Place::Here)];
        let last = refused(NotChosen::NotListed, model());
        assert!(after_a_refusal(&last, Own::default(), None, offers()).is_none());
        // One that is offered no more can't be had, whatever they say.
        let last = refused(NotChosen::SentElsewhere { to: far() }, model());
        assert!(after_a_refusal(&last, Own::default(), None, []).is_none());
    }

    #[test]
    fn a_question_that_comes_up_by_itself_takes_no_answer_at_first() {
        let now = Instant::now();
        let wait = std::time::Duration::from_millis(500);
        let going = Going {
            picked: Picked::Agent(Box::new(NextAgent {
                agent: None,
                was: None,
                place: Place::Here,
                to: far(),
            })),
            refused: true,
            opens: now + wait,
        };
        assert!(!going.is_open(now));
        assert!(going.is_open(now + wait));
    }
}
