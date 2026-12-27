//! The keys and tokens the engine knows, for keeping them out of what the
//! model is told and of what is saved.
//!
//! The engine finds them and takes them out ([`Secrets`]). This only knows
//! which engine to ask. The tokens of a sign-in are replaced as they are
//! renewed, so the engine is asked each time. What it says is used at once
//! and dropped, never kept.

use acton_ai::prelude::ActonAI;
use acton_ai::secrets::Secrets;

/// An engine that is asked for the keys and tokens it knows.
///
/// That takes a look at the disk, so it is a task that asks, and never a
/// handler.
#[derive(Clone, Debug)]
pub struct Keys {
    ai: ActonAI,
}

impl Keys {
    /// Those of this engine.
    #[must_use]
    pub fn of(ai: &ActonAI) -> Self {
        Self { ai: ai.clone() }
    }

    /// The keys and tokens as they are now. None for a session that was
    /// given no engine to ask.
    pub(super) async fn known(keys: Option<&Self>) -> Secrets {
        match keys {
            Some(keys) => keys.ai.secrets().await,
            None => Secrets::default(),
        }
    }
}
