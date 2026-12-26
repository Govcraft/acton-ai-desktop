//! One turn against the engine, from the question to its outcome.
//!
//! The session actor decides that a turn starts and what its outcome means.
//! The waiting happens here, in a task the session tracks, so the session's
//! mailbox stays free for the pieces of the answer, the clock and a stop.

use acton_ai::conversation::{Conversation, StreamToken};
use acton_ai::messages::Usage;
use acton_ai::stream::CollectedResponse;
use acton_reactive::prelude::*;
use futures::future::{self, Either};
use runtime::sync::oneshot;

use super::state::{EntryId, Outcome};

/// A piece of one turn's answer.
#[acton_message]
pub struct TurnToken {
    /// The answer row the piece belongs to.
    pub answer: EntryId,
    /// The piece.
    pub text: String,
}

/// A turn ended.
#[acton_message]
pub struct TurnFinished {
    /// The answer row the turn was filling.
    pub answer: EntryId,
    /// How it ended.
    pub outcome: Outcome,
}

/// Receives the engine's tokens for one turn and passes them on, marked with
/// the turn they belong to.
///
/// The engine's token message does not say which turn it is from. Each turn
/// therefore gets a relay of its own: a piece that is still on its way when
/// the turn is stopped arrives at a relay that has gone, and never at the
/// next turn.
#[acton_actor]
struct TokenRelay {
    answer: Option<EntryId>,
    session: Option<ActorHandle>,
}

async fn start_relay(
    runtime: &mut ActorRuntime,
    session: &ActorHandle,
    answer: &EntryId,
) -> ActorHandle {
    let mut relay = runtime.new_actor::<TokenRelay>();
    relay.model.answer = Some(answer.clone());
    relay.model.session = Some(session.clone());
    // Mutable, so each piece is handed over before the next one is taken and
    // the answer keeps its order.
    relay.mutate_on::<StreamToken>(|actor, ctx| {
        let (Some(answer), Some(session)) =
            (actor.model.answer.clone(), actor.model.session.clone())
        else {
            return Reply::ready();
        };
        let text = ctx.message().text.clone();
        Reply::pending(async move { session.send(TurnToken { answer, text }).await })
    });
    relay.start().await
}

/// The whole prompt in tokens. The engine counts what a prompt cache
/// served, and what was written into one, apart from the rest of the input,
/// so the three together are what was sent.
const fn sent(usage: &Usage) -> u64 {
    usage
        .input_tokens
        .saturating_add(usage.cache_read_tokens)
        .saturating_add(usage.cache_creation_tokens)
}

fn outcome_of(result: Result<CollectedResponse, acton_ai::error::ActonAIError>) -> Outcome {
    match result {
        Ok(response) => Outcome::Answered {
            text: response.text,
            input_tokens: sent(&response.usage),
            cached_tokens: response.usage.cache_read_tokens,
            output_tokens: response.usage.output_tokens,
            turn: response.turn_id.to_string(),
        },
        Err(error) => Outcome::Failed {
            reason: error.to_string(),
        },
    }
}

/// Runs one turn and reports its outcome to the session.
///
/// Stopping is hanging up: when `stop` fires, or the session that held its
/// other end is gone, the engine's future is dropped and the engine cancels
/// the request.
pub async fn run(
    mut runtime: ActorRuntime,
    conversation: Conversation,
    session: ActorHandle,
    answer: EntryId,
    question: String,
    stop: oneshot::Receiver<()>,
) {
    let relay = start_relay(&mut runtime, &session, &answer).await;
    let outcome = {
        let turn = std::pin::pin!(conversation.send_streaming(question, &relay));
        match future::select(turn, stop).await {
            Either::Left((result, _)) => outcome_of(result),
            Either::Right(_) => Outcome::Stopped,
        }
    };
    // Stopping the relay drains it, so every piece it accepted has reached
    // the session before the outcome does.
    if let Err(error) = relay.stop().await {
        tracing::warn!(%error, %answer, "the token relay did not stop cleanly");
    }
    session.send(TurnFinished { answer, outcome }).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_sent_counts_the_cached_part_of_the_prompt() {
        let usage = Usage {
            input_tokens: 451,
            cache_read_tokens: 21_172,
            cache_creation_tokens: 1_857,
            output_tokens: 602,
            ..Usage::default()
        };

        assert_eq!(sent(&usage), 23_480);
    }

    #[test]
    fn a_provider_that_reports_no_cache_sends_what_it_says() {
        let usage = Usage {
            input_tokens: 14_210,
            ..Usage::default()
        };

        assert_eq!(sent(&usage), 14_210);
    }
}
