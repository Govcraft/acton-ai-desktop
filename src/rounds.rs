//! The requests the engine's providers are answering right now.
//!
//! An engine that stops hands what it used on to the next one. A request
//! the person stopped is closed by its provider a moment after the turn
//! is, and the provider reports what the request used as it closes it. A
//! count read in that moment would miss the request, and the next engine's
//! cap would start short of it.
//!
//! The engine tells everyone who listens when a provider starts on a
//! request and when the request has ended, and it reports what the request
//! used before it says that it ended. One actor listens and keeps the open
//! requests. It answers [`WhenQuiet`] once none is open, so whoever asked
//! reads a count that has every request in it, once.
//!
//! A request that brought nothing back before it was stopped is counted as
//! nothing by the engine, so one that a provider has not yet started on
//! when the question comes is no loss.

use std::collections::BTreeSet;

use acton_ai::messages::{LLMStreamEnd, LLMStreamStart};
use acton_reactive::prelude::*;

/// The requests that have started and have not ended, by the engine's name
/// for each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Open(BTreeSet<String>);

impl Open {
    /// A provider has started on `request`. One that is tried again starts
    /// again under the same name, and is still one request.
    pub fn started(&mut self, request: &str) {
        self.0.insert(request.to_owned());
    }

    /// `request` has ended, however it ended. One that never started, as
    /// one that was dropped while it waited its turn, changes nothing.
    pub fn ended(&mut self, request: &str) {
        self.0.remove(request);
    }

    /// Whether no request is open.
    #[must_use]
    pub fn is_quiet(&self) -> bool {
        self.0.is_empty()
    }
}

/// Asks to be told when no request is open: at once, or when the last one
/// has ended.
#[acton_message]
pub struct WhenQuiet;

/// The answer to [`WhenQuiet`]: no request is open, and what each one used
/// has been reported.
#[acton_message]
pub struct Quiet;

impl Request for WhenQuiet {
    type Response = Quiet;
}

/// Owns the set of open requests, and the questions that wait for it to
/// be empty.
#[acton_actor]
pub struct Rounds {
    open: Open,
    /// Everyone waiting to hear that no request is open. Each is told once.
    waiting: Vec<OutboundEnvelope>,
}

impl Rounds {
    /// Everyone to tell now: all who wait, once no request is open, and
    /// nobody before that.
    fn take_askers_when_quiet(&mut self) -> Vec<OutboundEnvelope> {
        if self.open.is_quiet() {
            std::mem::take(&mut self.waiting)
        } else {
            Vec::new()
        }
    }
}

/// Tells each of `askers` that no request is open.
async fn tell(askers: Vec<OutboundEnvelope>) {
    for asker in askers {
        asker.send(Quiet).await;
    }
}

/// Starts the actor in `runtime`, listening before any request is sent.
///
/// It is a root actor and not a child of the workspace: the workspace
/// stops before the engine's count is read, and this has to answer after
/// that. It stops with the engine's runtime.
pub async fn start(runtime: &mut ActorRuntime) -> ActorHandle {
    let mut rounds = runtime.new_actor_with_name::<Rounds>("rounds".to_string());
    rounds.mutate_on_sync::<LLMStreamStart>(|actor, ctx| {
        actor
            .model
            .open
            .started(&ctx.message().correlation_id.to_string());
    });
    rounds.mutate_on::<LLMStreamEnd>(|actor, ctx| {
        actor
            .model
            .open
            .ended(&ctx.message().correlation_id.to_string());
        Reply::pending(tell(actor.model.take_askers_when_quiet()))
    });
    rounds.mutate_on::<WhenQuiet>(|actor, ctx| {
        actor.model.waiting.push(ctx.reply_envelope());
        Reply::pending(tell(actor.model.take_askers_when_quiet()))
    });
    // Before it starts, so no provider can start on a request unheard.
    rounds.handle().subscribe::<LLMStreamStart>().await;
    rounds.handle().subscribe::<LLMStreamEnd>().await;
    rounds.start().await
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use acton_ai::types::CorrelationId;

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(5);

    #[test]
    fn a_request_is_open_from_its_start_to_its_end() {
        let mut open = Open::default();
        assert!(open.is_quiet());

        open.started("one");
        open.started("two");
        assert!(!open.is_quiet());
        open.ended("one");
        assert!(!open.is_quiet());
        open.ended("two");
        assert!(open.is_quiet());
    }

    #[test]
    fn a_request_tried_again_is_one_request() {
        let mut open = Open::default();
        open.started("one");
        open.started("one");
        open.ended("one");
        assert!(open.is_quiet());
    }

    #[test]
    fn a_request_that_ended_without_starting_changes_nothing() {
        let mut open = Open::default();
        open.started("one");
        open.ended("dropped while it waited");
        assert!(!open.is_quiet());
    }

    /// The end of a stream as the engine announces it. Only its name for
    /// the request matters here.
    fn end_of(request: &CorrelationId) -> LLMStreamEnd {
        serde_json::from_value(serde_json::json!({
            "correlation_id": request,
            "stop_reason": "end_turn",
            "usage": acton_ai::messages::Usage::default(),
            "model": "a-model",
        }))
        .expect("the end of a stream, as the engine writes it")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_question_is_answered_at_once_when_nothing_is_open() -> anyhow::Result<()> {
        let mut runtime = ActonApp::launch_async().await;
        let rounds = start(&mut runtime).await;

        rounds.ask_with_timeout(WhenQuiet, PATIENCE).await?;
        runtime.shutdown_all().await
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_question_waits_for_the_last_open_request_to_end() -> anyhow::Result<()> {
        let mut runtime = ActonApp::launch_async().await;
        let rounds = start(&mut runtime).await;
        let broker = runtime.broker();
        let (first, second) = (CorrelationId::new(), CorrelationId::new());
        for request in [&first, &second] {
            broker
                .broadcast(LLMStreamStart {
                    correlation_id: request.clone(),
                })
                .await;
        }
        broker.ask_with_timeout(FlushBroadcasts, PATIENCE).await?;

        let asked = {
            let rounds = rounds.clone();
            tokio::spawn(async move { rounds.ask_with_timeout(WhenQuiet, PATIENCE).await })
        };
        // One of the two ends. The actor has handled that once it answers
        // the question behind it in its mailbox, and the first question
        // still waits.
        broker.broadcast(end_of(&first)).await;
        broker.ask_with_timeout(FlushBroadcasts, PATIENCE).await?;
        assert!(
            rounds
                .ask_with_timeout(WhenQuiet, Duration::from_millis(200))
                .await
                .is_err(),
            "one request is still open"
        );
        assert!(!asked.is_finished());

        broker.broadcast(end_of(&second)).await;
        asked.await??;
        runtime.shutdown_all().await
    }
}
