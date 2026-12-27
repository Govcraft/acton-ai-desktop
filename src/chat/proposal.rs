//! A model's proposal to change one of its own settings.
//!
//! The engine gives the model a tool to look up its settings and to ask
//! for another reasoning effort or temperature. Nothing changes unless the
//! person says yes. The engine holds the rules for what may be asked and
//! how often. Its session of the chat holds the question while the person
//! reads it, and makes the change.
//!
//! What is here says nothing about how the question looks. A front end
//! gets a [`Proposal`] with the turn in flight and sends back a
//! [`Verdict`].

use std::sync::Arc;

use acton_ai::config::tool::{Proposable, ProposeSetting};
use acton_ai::llm::ReasoningEffort;
use acton_ai::types::ProposalId;

/// What a proposal is about, and so who carries out a yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// How much the model reasons. A yes becomes the chat's own pick, as
    /// if the person had picked it, so the session makes the change.
    Effort(ReasoningEffort),
    /// How varied the model's wording is. The engine keeps it with the
    /// provider's settings and makes the change.
    Temperature,
}

/// A change the model proposed, waiting for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    /// Names it in the answer.
    pub id: ProposalId,
    /// The setting, and for an effort the one that was proposed.
    pub about: About,
    /// The engine's name for the provider whose setting it is.
    pub provider: Option<Arc<str>>,
    /// The value in force, as the engine words it.
    pub now: Arc<str>,
    /// The value proposed, as the engine words it.
    pub to: Arc<str>,
    /// Why, in the model's words: one line, which can be long. Never to
    /// be shown as part of the question.
    pub reason: Arc<str>,
    /// Whether a yes can also be written to the app's own file.
    pub can_save: bool,
    /// Whether an answer is taken yet. A question that has only just
    /// appeared takes none.
    pub open: bool,
}

impl Proposal {
    /// The engine's question as its session holds it. `None` for one this
    /// app has no way to carry out, which is never put to the person.
    #[must_use]
    pub fn of(asked: &ProposeSetting) -> Option<Self> {
        let about = match asked.setting {
            Proposable::Effort => About::Effort(asked.value.clone().try_into().ok()?),
            // The chat never holds a temperature of its own. If it ever
            // did, the engine would refuse to change it.
            Proposable::Temperature if !asked.conversations_own => About::Temperature,
            _ => return None,
        };
        Some(Self {
            id: asked.id.clone(),
            about,
            provider: asked.provider.as_deref().map(Arc::from),
            now: Arc::from(asked.shown_now.as_str()),
            to: Arc::from(asked.shown.as_str()),
            reason: Arc::from(asked.reason.as_str()),
            // An effort is picked for a chat, and never saved from one.
            can_save: asked.can_save && about == About::Temperature,
            open: false,
        })
    }
}

/// What the person says to a proposal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Leave the setting as it is.
    No,
    /// Leave it, with what the person wrote to go with that. The model gets
    /// it as their next message, in the turn that asked.
    NoSaying(Arc<str>),
    /// Change it, and write nothing to a file.
    ForNow,
    /// Change it and write it to the app's own file. For a proposal that
    /// cannot be saved this is a yes for now.
    Save,
}

impl Verdict {
    /// A no with what the person wrote to go with it. Nothing written is a
    /// no and no more. It takes as many words as a no to a call does.
    #[must_use]
    pub fn no_saying(words: &str) -> Self {
        let words = words.trim();
        if words.is_empty() {
            Self::No
        } else {
            Self::NoSaying(Arc::from(words))
        }
    }
}
