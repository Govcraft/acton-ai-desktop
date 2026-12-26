//! The engine's side of "may this call run?".
//!
//! The engine asks before every tool call its own rules admit. This is what
//! it asks: a hook that has to exist before the engine starts, and so before
//! there is a session to ask. It is made first and told about the session
//! once, when the session's supervisor has started it.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use acton_ai::approval::{Limits, too_long_to_ask};
use acton_ai::policy::{ApprovalDecision, ToolInvocation};
use acton_reactive::prelude::*;

use super::session::MayRun;
use crate::memory::Remembering;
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
    /// The rule the engine started with: what a refusal says while there
    /// is no session to ask, and whether the setup's list of tools stands
    /// in for the person's yes.
    started: Changes,
    /// The session, across its restarts. Written once.
    session: Arc<OnceLock<SupervisedChild>>,
    /// The project's memory, which says what a call would correct or
    /// forget. Written once, for a chat that has one.
    memory: Arc<OnceLock<Remembering>>,
}

impl Gate {
    /// A gate for an engine that starts with `started` as its rule, with
    /// nobody to ask yet.
    #[must_use]
    pub fn new(started: Changes) -> Self {
        Self {
            started,
            session: Arc::new(OnceLock::new()),
            memory: Arc::new(OnceLock::new()),
        }
    }

    /// Names the session that puts questions to the person.
    pub fn staff(&self, session: SupervisedChild) {
        // Only the first one counts, and there is only ever one.
        let _ = self.session.set(session);
    }

    /// Names the project's memory, for the questions about its tools.
    pub fn remember(&self, memory: Remembering) {
        // As above.
        let _ = self.memory.set(memory);
    }

    /// Decides one call.
    ///
    /// A tool that only reads runs. One that can change something goes to
    /// the session, which refuses it where changes are refused and
    /// otherwise has the person answer, for as long as that takes. Every
    /// way of not getting an answer is a refusal: no session to ask, a
    /// session that ended, a turn that was stopped, a window that closed.
    ///
    /// Two kinds of call never become a question: one that is too long for
    /// anybody to read, and one that would change a fact that is gone or
    /// was changed since. The model is told which. Where the setup lists
    /// the tools that may run there is no question to spare anybody: the
    /// session only says whether the list still counts.
    pub async fn decide(&self, invocation: ToolInvocation) -> ApprovalDecision {
        let tool = invocation.tool_name.clone();
        let by_list = self.started == Changes::AsListed;
        if !trust::can_change(&tool) {
            return if by_list {
                ApprovalDecision::AsListed
            } else {
                ApprovalDecision::Approve
            };
        }
        let arguments = &invocation.arguments;
        let too_long = too_long_to_ask(&tool, arguments, &Limits::default());
        if let Some(why) = too_long.filter(|_| !by_list) {
            return ApprovalDecision::deny(why);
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
        let about = match self.memory.get().filter(|_| !by_list) {
            Some(memory) => match memory.in_question(&invocation).await {
                Ok(about) => about.map(Arc::new),
                Err(why) => return ApprovalDecision::deny(why),
            },
            None => None,
        };
        match session
            .ask_with_timeout(MayRun { invocation, about }, PATIENCE)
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
