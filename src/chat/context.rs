//! What the model was sent in a turn, and what it no longer had by then.
//!
//! The engine writes down each request of a turn that is given a recorder,
//! and reads the figures from that record
//! ([`ContextFigures`]). The record is kept in
//! memory for as long as its turn runs, and only the figures outlive it.

use std::sync::Arc;

use acton_ai::conversation::TurnOptions;
use acton_ai::prelude::ActonAI;
use acton_ai::record::{ContextFigures, RunRecorder};
use acton_ai::types::TurnId;

/// An engine that is asked to write down what its turns send.
#[derive(Clone, Debug)]
pub struct Recording {
    ai: ActonAI,
}

impl Recording {
    /// For the turns of this engine.
    #[must_use]
    pub fn of(ai: &ActonAI) -> Self {
        Self { ai: ai.clone() }
    }

    /// Begins the record of one turn.
    pub(super) async fn begin(&self) -> Recorded {
        Recorded {
            turn: TurnId::new(),
            recorder: self.ai.record_run().await,
        }
    }
}

/// The record of one turn, while the turn runs.
pub(super) struct Recorded {
    turn: TurnId,
    recorder: RunRecorder,
}

impl Recorded {
    /// The options of the turn it is the record of.
    pub(super) fn on(&self, options: TurnOptions) -> TurnOptions {
        options.turn_id(self.turn.clone()).record(&self.recorder)
    }

    /// Ends the record. `None` when the turn sent nothing, as one that was
    /// refused or stopped before it asked the model.
    ///
    /// `keeps_tool_work` is whether the chat gives a turn the tool work of
    /// the turns before it. The record does not say, and without it the
    /// engine goes by whether there is any.
    pub(super) async fn figures(self, keeps_tool_work: bool) -> Option<Arc<ContextFigures>> {
        let record = match self.recorder.finish().await {
            Ok(record) => record,
            Err(error) => {
                tracing::warn!(%error, "what the model was sent is not known");
                return None;
            }
        };
        let mut figures = ContextFigures::of(&self.turn, &record)?;
        if keeps_tool_work {
            figures.lost.turns_without_tool_work = 0;
        }
        Some(Arc::new(figures))
    }
}
