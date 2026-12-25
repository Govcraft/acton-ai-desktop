//! Starts and stops everything behind the window.
//!
//! This is wiring only: the engine, the actors and the bridge are connected
//! here and nothing is decided here.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::prelude::{ActonAI, ProviderConfig};
use acton_reactive::prelude::*;
use anyhow::Context as _;

use crate::bridge::{self, Bridge, Inbound, Inlet, Intents};
use crate::chat::session::{self, Session};
use crate::scripted::{self, Pace, ScriptedModel};

/// What the model is told about where its answers appear.
const SYSTEM_PROMPT: &str = "You are a helpful assistant in a desktop app. Your answers are \
shown as formatted Markdown: headings, lists, tables and code blocks.";

/// The root of the app's own actors. It starts each conversation's session
/// and starts it again if it ever ends by accident.
#[acton_actor]
struct Workspace;

/// Everything behind the window.
#[derive(Debug)]
pub struct Engine {
    ai: ActonAI,
    /// For telling the intent carrier that the app is closing.
    intents: Intents,
}

impl Engine {
    /// Starts the engine with the scripted model and one conversation.
    ///
    /// Reads no configuration file and opens no database, so it leaves the
    /// `acton-ai` command's own settings and sessions alone.
    ///
    /// # Errors
    ///
    /// Fails if the engine or one of the actors cannot start.
    pub async fn launch(pace: Pace) -> anyhow::Result<(Self, Bridge)> {
        let ai = ActonAI::builder()
            .app_name("acton-ai-desktop")
            .provider_client(
                scripted::PROVIDER,
                ProviderConfig::custom(scripted::MODEL),
                Arc::new(ScriptedModel::new(pace)),
            )
            .launch()
            .await
            .context("the engine did not start")?;

        let conversation = ai.conversation().system(SYSTEM_PROMPT).build().await;
        let (bridge, inlet, publish) = bridge::open();

        let mut runtime = ai.runtime().clone();
        let workspace = runtime
            .new_supervisor_with_name::<Workspace>(
                "workspace".to_string(),
                SupervisionStrategy::OneForOne,
            )
            .start()
            .await;
        let config = ActorConfig::for_supervised_child(
            "session",
            (*workspace).clone(),
            Some(runtime.broker()),
        )
        .context("the session could not be named")?;
        let session = workspace
            .supervise_with::<Session, _>(&runtime, config, move |session| {
                session::configure(session, &conversation, &publish);
            })
            .await
            .context("the session did not start")?;

        // Tracked by the workspace, so it is part of its shutdown.
        drop(workspace.tracker().spawn(carry_intents(inlet, session)));

        let intents = bridge.intents.clone();
        Ok((Self { ai, intents }, bridge))
    }

    /// Stops the actors and the engine, in that order, and waits for them.
    ///
    /// # Errors
    ///
    /// Fails if something did not stop in time.
    pub async fn shutdown(self) -> anyhow::Result<()> {
        // The carrier waits on the window's queue. Closing the queue ends it,
        // so the workspace that tracks it can stop.
        self.intents.close();
        self.ai
            .shutdown()
            .await
            .context("the engine did not stop cleanly")
    }
}

/// How long the actors get to stop before the app quits without them.
const STOP_DEADLINE: Duration = Duration::from_secs(3);

/// Stops the engine on behalf of the window.
///
/// The window lives on the main thread and the engine on its own workers.
/// This starts the stop where the engine runs and hands back something the
/// window can wait on without blocking.
#[derive(Debug)]
pub struct Shutdown {
    engine: Engine,
    workers: tokio::runtime::Handle,
}

impl Shutdown {
    /// Pairs the engine with the workers it runs on.
    #[must_use]
    pub const fn new(engine: Engine, workers: tokio::runtime::Handle) -> Self {
        Self { engine, workers }
    }

    /// Starts stopping the engine. The returned future ends when the actors
    /// have stopped, or after a few seconds if they have not.
    pub fn begin(self) -> impl Future<Output = ()> + 'static {
        let Self { engine, workers } = self;
        let stopping = workers
            .spawn(async move { tokio::time::timeout(STOP_DEADLINE, engine.shutdown()).await });
        async move {
            match stopping.await {
                Ok(Ok(Ok(()))) => tracing::debug!("the actors stopped"),
                Ok(Ok(Err(error))) => tracing::warn!(%error, "the engine did not stop cleanly"),
                Ok(Err(_)) => tracing::warn!(?STOP_DEADLINE, "the engine was still stopping"),
                Err(error) => tracing::warn!(%error, "stopping the engine was interrupted"),
            }
        }
    }
}

/// Carries what the person did from the window to the session, in order.
///
/// It follows the session across a restart, because a handle names only one
/// incarnation of an actor.
async fn carry_intents(mut inlet: Inlet, session: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match session.current() {
            Some(session) => session.send(intent).await,
            None => tracing::warn!(?intent, "no session is running to take this"),
        }
    }
}
