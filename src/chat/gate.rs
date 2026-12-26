//! The engine's side of "may this call run?".
//!
//! The engine asks before every tool call its own rules admit. This is what
//! it asks: a hook that has to exist before the engine starts, and so before
//! there is a session to ask. It is made first and told about the session
//! once, when the session's supervisor has started it.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use acton_ai::policy::{ApprovalDecision, ToolInvocation};
use acton_reactive::prelude::*;

use super::session::MayRun;
use crate::trust::{self, Changes, Refusal};

/// How long the engine waits for the person: as long as they take.
///
/// A year stands in for "no limit". A call whose turn is stopped does not
/// wait it out: the session drops the question, and the wait ends at once.
const PATIENCE: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// Decides whether a tool call may run. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Gate {
    changes: Changes,
    /// The session, across its restarts. Written once.
    session: Arc<OnceLock<SupervisedChild>>,
}

impl Gate {
    /// A gate that follows `changes`, with nobody to ask yet.
    #[must_use]
    pub fn new(changes: Changes) -> Self {
        Self {
            changes,
            session: Arc::new(OnceLock::new()),
        }
    }

    /// Names the session that puts questions to the person.
    pub fn staff(&self, session: SupervisedChild) {
        // Only the first one counts, and there is only ever one.
        let _ = self.session.set(session);
    }

    /// Decides one call.
    ///
    /// A tool that only reads runs. One that can change something waits for
    /// the person's answer, for as long as that takes. Every way of not
    /// getting an answer is a refusal: no session to ask, a session that
    /// ended, a turn that was stopped, a window that closed.
    pub async fn decide(&self, invocation: ToolInvocation) -> ApprovalDecision {
        let tool = invocation.tool_name.clone();
        if !trust::can_change(&tool) {
            return ApprovalDecision::Approve;
        }
        if self.changes == Changes::Refuse {
            return trust::refuse(&tool, Refusal::NotAllowed);
        }
        // The handle of the incarnation that runs now. One from before a
        // restart would name a session that is gone.
        let Some(session) = self.session.get().and_then(SupervisedChild::current) else {
            tracing::warn!(%tool, "a call was refused: no session is running to ask");
            return trust::refuse(&tool, Refusal::Unanswered);
        };
        match session
            .ask_with_timeout(MayRun { invocation }, PATIENCE)
            .await
        {
            Ok(decision) => decision,
            Err(error) => {
                tracing::info!(%tool, %error, "a call was refused: no answer came");
                trust::refuse(&tool, Refusal::Unanswered)
            }
        }
    }
}
