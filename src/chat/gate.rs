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
///
/// The rule about calls that can change something is the session's: the
/// settings page can change it while the engine runs, and the session is
/// who hears of that. So the gate asks the session about every such
/// call, and the session refuses, or puts the question to the person.
#[derive(Clone, Debug)]
pub struct Gate {
    /// The rule the engine started with, for what a refusal says while
    /// there is no session to ask.
    started: Changes,
    /// The session, across its restarts. Written once.
    session: Arc<OnceLock<SupervisedChild>>,
}

impl Gate {
    /// A gate for an engine that starts with `started` as its rule, with
    /// nobody to ask yet.
    #[must_use]
    pub fn new(started: Changes) -> Self {
        Self {
            started,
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
    /// A tool that only reads runs. One that can change something goes to
    /// the session, which refuses it where changes are refused and
    /// otherwise has the person answer, for as long as that takes. Every
    /// way of not getting an answer is a refusal: no session to ask, a
    /// session that ended, a turn that was stopped, a window that closed.
    pub async fn decide(&self, invocation: ToolInvocation) -> ApprovalDecision {
        let tool = invocation.tool_name.clone();
        if !trust::can_change(&tool) {
            return ApprovalDecision::Approve;
        }
        // The handle of the incarnation that runs now. One from before a
        // restart would name a session that is gone.
        let Some(session) = self.session.get().and_then(SupervisedChild::current) else {
            tracing::warn!(%tool, "a call was refused: no session is running to ask");
            let why = match self.started {
                Changes::Refuse => Refusal::NotAllowed,
                Changes::Ask | Changes::AsListed => Refusal::Unanswered,
            };
            return trust::refuse(&tool, why);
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
