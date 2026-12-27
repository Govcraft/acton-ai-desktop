//! The calls the engine's approval desk has put to the session, from its
//! side of the matter: whom to answer, and whether anybody still wants to
//! know.
//!
//! The desk decides which call needs a yes and asks about one call at a
//! time. What the window shows of a question is the state machine's.

use acton_ai::approval::desk::{self, Answered, Question};
use acton_reactive::prelude::*;
use runtime::task::JoinHandle;

use super::state::Ruling;
use super::tools::ApprovalId;

/// The engine has given up a call while its question was open, as it does
/// when the turn is stopped.
#[acton_message]
pub(super) struct LetGo {
    /// The question that needs no answer any more.
    pub(super) approval: ApprovalId,
}

/// One question the desk waits to have answered.
#[derive(Debug)]
pub(super) struct OpenCall {
    /// The desk's name for the question.
    ticket: u64,
    /// The way back to the desk.
    desk: OutboundEnvelope,
    watching: Watching,
}

impl OpenCall {
    /// The question the session shows as `approval`. The `session` is told
    /// with [`LetGo`] if the engine gives the call up.
    pub(super) fn new(
        question: &Question,
        desk: OutboundEnvelope,
        approval: ApprovalId,
        session: &ActorHandle,
    ) -> Self {
        let mut leash = question.leash.clone();
        let told = session.clone();
        // Tracked, so no task of a session outlives it. That is why a
        // session that stops has to end the wait.
        let watching = session.tracker().spawn(async move {
            // The leash says nothing by its value, only by closing.
            while leash.changed().await.is_ok() {}
            told.send(LetGo { approval }).await;
        });
        Self {
            ticket: question.ticket,
            desk,
            watching: Watching(watching),
        }
    }

    /// The answer, and the way it goes.
    pub(super) fn answered(self, ruling: Ruling) -> (OutboundEnvelope, Answered) {
        let answer = match &ruling {
            Ruling::Yes => desk::Answer::Yes,
            Ruling::Always => desk::Answer::Always,
            Ruling::No(_) => desk::Answer::No,
        };
        let answered = Answered::new(self.ticket, answer);
        let answered = match ruling {
            Ruling::No(Some(words)) => answered.saying(words.to_string()),
            Ruling::No(None) | Ruling::Yes | Ruling::Always => answered,
        };
        (self.desk, answered)
    }

    /// Waits no longer for the engine to give the call up.
    pub(super) fn stop_watching(&self) {
        self.watching.0.abort();
    }
}

/// The wait for a call to be given up. It ends with the question.
#[derive(Debug)]
struct Watching(JoinHandle<()>);

impl Drop for Watching {
    fn drop(&mut self) {
        self.0.abort();
    }
}
