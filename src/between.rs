//! A chat between two engines: the one it was in has stopped, and the next
//! one takes it over once it has started.
//!
//! A start can fail. What the person agreed to give up for a model is
//! therefore taken from the chat only in what the next engine is given, and
//! the chat that is kept here still has it. If that model doesn't start and
//! another is picked, the chat goes there with its effort and temperature.
//!
//! Pure, and nothing about how a front end shows any of it.

use crate::account::{Choice, Effort};
use crate::engine::Carried;
use crate::library::{ChatId, OpenChat};
use crate::moving::Own;

/// A model the person picked, and what the chat goes there without.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agreed {
    /// The model.
    pub choice: Choice,
    /// What the model does not take, and the person agreed to do without.
    pub gives_up: Own,
}

/// What an engine is started with for a chat that waits for one.
#[derive(Clone, Debug)]
pub struct Goes {
    /// The chat.
    pub chat: Carried,
    /// The effort it is asked with.
    pub effort: Effort,
}

/// The chat that is kept until an engine has started with it.
#[derive(Clone, Debug)]
pub struct Between {
    chat: Carried,
    agreed: Option<Agreed>,
    without: Own,
    /// What the last engine was started with, where a model was picked for
    /// the chat.
    given: Option<Goes>,
}

impl Between {
    /// Keeps a chat, with what the person agreed to for one model.
    #[must_use]
    pub fn new(chat: Carried, agreed: Option<Agreed>) -> Self {
        Self {
            chat,
            agreed,
            without: Own::default(),
            given: None,
        }
    }

    /// Whether there is a chat to speak of: one with something in it.
    #[must_use]
    pub fn has_a_chat(&self) -> bool {
        !self.chat.is_empty()
    }

    /// Which saved chat it is.
    #[must_use]
    pub fn saved(&self) -> Option<&ChatId> {
        self.chat.saved.as_ref().map(OpenChat::id)
    }

    /// What an engine is started with when `choice` is to answer the chat,
    /// which is asked with `effort` now. A yes counts for the model it was
    /// said of and for no other.
    #[must_use]
    pub fn goes_to(&mut self, choice: &Choice, effort: Effort) -> Goes {
        self.without = self
            .agreed
            .as_ref()
            .filter(|agreed| agreed.choice == *choice)
            .map_or_else(Own::default, |agreed| agreed.gives_up);
        let mut chat = self.chat.clone().for_another_model();
        chat.own = self.without.left_out_of(chat.own);
        let goes = Goes {
            chat,
            effort: effort.filter(|_| self.without.effort.is_none()),
        };
        self.given = Some(goes.clone());
        goes
    }

    /// What an engine is started with to try the last start once more. A
    /// chat that was opened with a model of its own still has it. `effort`
    /// is what new chats are asked with.
    #[must_use]
    pub fn goes_again(&self, effort: Effort) -> Goes {
        self.given.clone().unwrap_or_else(|| Goes {
            chat: self.chat.clone(),
            effort,
        })
    }

    /// What the chat went without to the engine it was given to last. It
    /// has given that up once the engine has started.
    #[must_use]
    pub const fn went_without(&self) -> Own {
        self.without
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::config::conversation::ConversationSettings;
    use acton_ai::llm::ReasoningEffort::High;

    use super::*;
    use crate::number::Finite;

    fn plan(model: &str) -> Choice {
        Choice::Plan {
            model: model.to_owned(),
        }
    }

    /// A chat on a model of its own, with an effort and a temperature, that
    /// goes to `picked` without them.
    fn between(picked: &str) -> Between {
        let own = ConversationSettings::read(Some(
            r#"{"provider":"here","reasoning_effort":"high","temperature":0.2}"#,
        ));
        let chat = Carried {
            own,
            ..Carried::default()
        };
        let gives_up = Own {
            effort: Some(High),
            temperature: Finite::new(0.2),
        };
        let choice = plan(picked);
        Between::new(chat, Some(Agreed { choice, gives_up }))
    }

    #[test]
    fn the_model_that_was_agreed_to_gets_the_chat_without_what_it_does_not_take() {
        let mut between = between("small");
        // Picked once more after it did not start, the yes still counts.
        for _ in 0..2 {
            let goes = between.goes_to(&plan("small"), Some(High));
            assert_eq!(goes.effort, None);
            assert_eq!(goes.chat.own.provider(), None);
            assert_eq!(goes.chat.own.sampling().reasoning_effort, None);
            assert_eq!(goes.chat.own.sampling().temperature, None);
            assert_eq!(between.went_without().effort, Some(High));
        }
    }

    #[test]
    fn a_start_that_is_tried_again_is_the_same_start() {
        let mut between = between("small");
        // Opened with a model of its own, nothing was picked for it yet.
        let first = between.goes_again(Some(High));
        assert_eq!(first.chat.own.provider(), Some("here"));
        assert_eq!(first.effort, Some(High));

        let picked = between.goes_to(&plan("small"), Some(High));
        let again = between.goes_again(Some(High));
        assert_eq!(again.effort, picked.effort);
        assert_eq!(again.chat.own, picked.chat.own);
    }

    #[test]
    fn another_model_gets_the_chat_with_all_it_had() {
        let mut between = between("small");
        let _ = between.goes_to(&plan("small"), Some(High));
        let goes = between.goes_to(&plan("large"), Some(High));
        assert_eq!(goes.effort, Some(High));
        assert_eq!(goes.chat.own.provider(), None);
        assert_eq!(goes.chat.own.sampling().reasoning_effort, Some(High));
        assert_eq!(goes.chat.own.sampling().temperature, Some(0.2));
        assert_eq!(between.went_without(), Own::default());
    }

    #[test]
    fn a_model_that_takes_less_costs_only_what_it_does_not_take() {
        let mut between = between("small");
        if let Some(agreed) = &mut between.agreed {
            agreed.gives_up.effort = None;
        }
        let goes = between.goes_to(&plan("small"), Some(High));
        assert_eq!(goes.effort, Some(High));
        assert_eq!(goes.chat.own.sampling().reasoning_effort, Some(High));
        assert_eq!(goes.chat.own.sampling().temperature, None);
    }
}
