//! What a chat's move to another model means for the person, as a front end
//! asks about it before anything happens.
//!
//! The engine says what changes between two of its providers
//! ([`ProviderInfo::moving_to`]). A model that no engine has yet, such as one
//! of the ChatGPT plan's before the first chat with it, is described to it as
//! the list of models has it. One thing is added here: whether a chat still
//! fits a smaller model, from what the engine measured last.
//!
//! Where a chat may be sent stays with [`is_new_place`]: a saved chat goes by
//! where it was, not by the model that happens to answer now.
//!
//! Pure functions. A front end draws what they say in its own words.

use acton_ai::config::conversation::{ConversationChoice, ConversationSettings};
use acton_ai::llm::{ProviderConfig, SamplingParams};
use acton_ai::providers::{MoveMeans, ProviderInfo};

use crate::account::Effort;
use crate::chat::Room;
use crate::models::{Offer, Place, Running, is_new_place};
use crate::number::Finite;

/// What a chat sends of itself, whichever model answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Own {
    /// The reasoning effort that was picked for it.
    pub effort: Effort,
    /// The temperature it has for itself.
    pub temperature: Option<Finite>,
}

impl Own {
    fn sampling(self) -> SamplingParams {
        let mut own = SamplingParams::new();
        own.reasoning_effort = self.effort;
        own.temperature = self.temperature.map(Finite::get);
        own
    }

    /// The settings a chat keeps, without these. The chat follows the
    /// configuration in them from then on.
    #[must_use]
    pub fn left_out_of(self, mut settings: ConversationSettings) -> ConversationSettings {
        if self.effort.is_some() {
            settings.follow(ConversationChoice::Effort(None));
        }
        if self.temperature.is_some() {
            settings.follow(ConversationChoice::Temperature(None));
        }
        settings
    }
}

/// The chat that would move.
#[derive(Clone, Copy, Debug)]
pub struct Moves<'a> {
    /// Where it may be sent without a question. `None` where that is not
    /// known, and any place but this machine is new then.
    pub at: Option<&'a Place>,
    /// The engine's name for the model that answers it now. `None` while it
    /// waits for one that is not there.
    pub answering: Option<&'a str>,
    /// Whether it has turns. One without them takes nothing along.
    pub has_turns: bool,
    /// How full it is, as far as that is known.
    pub room: Option<Room>,
    /// What it sends of itself.
    pub own: Own,
}

/// A model that reads less at once than the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LessRoom {
    /// What the model that answers now reads at once, in tokens.
    pub from: usize,
    /// What the other one does.
    pub to: usize,
    /// Whether the chat is known to be longer than what the other one has
    /// room for.
    pub too_long: bool,
}

/// What a person is told before a chat goes to another model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Move {
    /// Whether all of it would go somewhere it was not sent before.
    pub elsewhere: bool,
    /// That the model reads less at once, unless the chat is known to fit.
    pub less_room: Option<LessRoom>,
    /// What the chat sends of itself and the model does not take. The chat
    /// has to give these up to go there.
    pub refused: Own,
}

impl Move {
    /// Whether the person has to say yes first. A smaller model alone is no
    /// question while nothing is known of the chat's length.
    #[must_use]
    pub fn asks(self) -> bool {
        self.elsewhere
            || self.refused != Own::default()
            || self.less_room.is_some_and(|less| less.too_long)
    }
}

/// What it means that the chat goes on with `next`.
#[must_use]
pub fn moving(chat: &Moves<'_>, next: &Offer, running: &Running) -> Move {
    let elsewhere = chat.has_turns && is_new_place(chat.at, &next.place);
    if chat.answering == Some(&next.provider) {
        return Move {
            elsewhere,
            ..Move::default()
        };
    }
    let known = |name: &str| running.listed.iter().find(|info| info.name == name);
    let next = known(&next.provider)
        .cloned()
        .unwrap_or_else(|| as_listed(next));
    // Where nobody can say what answers now, the next model is held against
    // itself, which leaves what it does not take of the chat's own.
    let now = chat.answering.and_then(known).unwrap_or(&next);
    now.moving_to(&next, &chat.own.sampling()).into_iter().fold(
        Move {
            elsewhere,
            ..Move::default()
        },
        |mut so_far, means| {
            match means {
                MoveMeans::LessRoom { from, to } if chat.has_turns => {
                    so_far.less_room = less_room(from, to, chat.room);
                }
                MoveMeans::EffortRefused(effort) => so_far.refused.effort = Some(effort),
                MoveMeans::TemperatureRefused(_) => {
                    so_far.refused.temperature = chat.own.temperature;
                }
                // Where it goes is said above, and a change that a later
                // engine adds has no words here yet.
                _ => {}
            }
            so_far
        },
    )
}

/// A model that no engine has yet, in the engine's own terms, as the list of
/// models has it. How much it reads at once is not known.
fn as_listed(next: &Offer) -> ProviderInfo {
    let plan = ProviderConfig::chatgpt_plan(&next.model);
    let mut info = ProviderInfo::of(&next.provider, &plan);
    info.uses_chatgpt_plan = next.signed;
    info.reasoning_efforts.clone_from(&next.efforts);
    info
}

/// What is said of a model that reads `to` at once and not `from`. `None`
/// for a chat that fits in it.
///
/// What a request carries beside the chat is taken to stay the same: the
/// instructions, the tools and the room kept for the answer.
fn less_room(from: usize, to: usize, room: Option<Room>) -> Option<LessRoom> {
    let too_long = room.map(|room| {
        let size = |tokens: usize| u64::try_from(tokens).unwrap_or(u64::MAX);
        let beside = size(from).saturating_sub(room.available);
        room.used > size(to).saturating_sub(beside)
    });
    (too_long != Some(false)).then_some(LessRoom {
        from,
        to,
        too_long: too_long.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use acton_ai::llm::ReasoningEffort;

    use super::*;

    fn offer(provider: &str, place: Place) -> Offer {
        Offer {
            provider: provider.to_owned(),
            model: provider.to_owned(),
            name: provider.to_owned(),
            place,
            efforts: vec![ReasoningEffort::Low, ReasoningEffort::High],
            ..crate::models::scripted()
        }
    }

    fn chat<'a>(at: &'a Place, own: Own) -> Moves<'a> {
        Moves {
            at: Some(at),
            answering: Some("now"),
            has_turns: true,
            room: None,
            own,
        }
    }

    #[test]
    fn a_smaller_model_is_named_unless_the_chat_fits_in_it() {
        let room = |used| {
            Some(Room {
                used,
                available: 90,
            })
        };
        let less = |too_long| {
            Some(LessRoom {
                from: 100,
                to: 40,
                too_long,
            })
        };
        // Ten of the hundred are taken by what goes beside the chat, which
        // leaves thirty of the forty.
        assert_eq!(less_room(100, 40, room(30)), None);
        assert_eq!(less_room(100, 40, room(31)), less(true));
        assert_eq!(less_room(100, 40, None), less(false));
        // What goes beside it is more than the smaller one has at all.
        assert!(less_room(100, 5, room(1)).is_some_and(|less| less.too_long));
    }

    #[test]
    fn only_a_chat_known_to_be_too_long_is_asked_about_for_its_length() {
        let with = |too_long| Move {
            less_room: Some(LessRoom {
                from: 100,
                to: 40,
                too_long,
            }),
            ..Move::default()
        };
        assert!(with(true).asks());
        assert!(!with(false).asks());
        assert!(!Move::default().asks());
    }

    #[test]
    fn a_model_no_engine_has_yet_is_checked_by_its_entry_in_the_list() {
        let running = Running::default();
        let own = |effort| Own {
            effort: Some(effort),
            temperature: Finite::new(0.2),
        };
        let here = Place::Here;
        let next = offer("next", Place::Here);
        let fits = moving(&chat(&here, own(ReasoningEffort::High)), &next, &running);
        assert_eq!(fits, Move::default());

        let lacks = moving(&chat(&here, own(ReasoningEffort::Medium)), &next, &running);
        assert_eq!(lacks.refused.effort, Some(ReasoningEffort::Medium));
        assert_eq!(lacks.refused.temperature, None);
        assert!(lacks.asks());

        // One that takes none at all takes this one neither. There is
        // nothing to turn off, so no reasoning fits it.
        let none = Offer {
            efforts: Vec::new(),
            signed: true,
            ..next
        };
        let plan = moving(&chat(&here, own(ReasoningEffort::High)), &none, &running);
        assert_eq!(plan.refused, own(ReasoningEffort::High));
        let off = moving(&chat(&here, own(ReasoningEffort::None)), &none, &running);
        assert_eq!(off.refused.effort, None);
    }

    #[test]
    fn a_chat_without_turns_takes_nothing_anywhere() {
        let running = Running::default();
        let here = Place::Here;
        let next = offer("next", Place::Away("api.example.com".to_owned()));
        let with_turns = chat(&here, Own::default());
        assert!(moving(&with_turns, &next, &running).elsewhere);
        let empty = Moves {
            has_turns: false,
            ..with_turns
        };
        assert!(!moving(&empty, &next, &running).asks());
    }

    #[test]
    fn the_model_that_answers_already_changes_nothing() {
        let running = Running::default();
        let here = Place::Here;
        let own = Own {
            effort: Some(ReasoningEffort::Medium),
            temperature: None,
        };
        let now = offer("now", Place::Here);
        assert_eq!(moving(&chat(&here, own), &now, &running), Move::default());
    }
}
