//! Starts and stops everything behind the window.
//!
//! This is wiring only: the engine, the actors and the bridge are connected
//! here and nothing is decided here.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::config::ActonAIConfig;
use acton_ai::prelude::{ActonAI, ProviderConfig};
use acton_reactive::prelude::*;
use anyhow::Context as _;

use crate::bridge::{self, Bridge, Inbound, Inlet, Intents};
use crate::chat::session::{self, Session};
use crate::scripted::{self, Pace, ScriptedModel};
use crate::setup::{self, Candidate, Problem, Setup, Using, Via};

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
    /// The session, across its restarts.
    session: SupervisedChild,
}

/// Which model the engine answers with.
#[derive(Clone, Debug)]
pub enum Model {
    /// The model built into the app, answering at this pace. It reads no
    /// file and uses no network.
    Scripted(Pace),
    /// The providers of a setup that was read from a file.
    Configured(Box<ActonAIConfig>),
}

impl Engine {
    /// Starts the engine with one conversation.
    ///
    /// The engine is given providers and their spend cap and nothing else:
    /// no tools, no MCP servers and no database, so it leaves the `acton-ai`
    /// command's own sessions alone.
    ///
    /// # Errors
    ///
    /// Fails if the engine or one of the actors cannot start.
    pub async fn launch(model: Model) -> anyhow::Result<(Self, Bridge)> {
        let builder = ActonAI::builder().app_name(setup::APP);
        let builder = match model {
            Model::Scripted(pace) => builder.provider_client(
                scripted::PROVIDER,
                ProviderConfig::custom(scripted::MODEL),
                Arc::new(ScriptedModel::new(pace)),
            ),
            Model::Configured(config) => builder
                .apply_config(*config)
                .context("the setup could not be applied")?,
        };
        let ai = builder.launch().await.context("the engine did not start")?;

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
        drop(
            workspace
                .tracker()
                .spawn(carry_intents(inlet, session.clone())),
        );

        let intents = bridge.intents.clone();
        Ok((
            Self {
                ai,
                intents,
                session,
            },
            bridge,
        ))
    }

    /// The provider that answers and the model it serves.
    #[must_use]
    pub fn answering(&self) -> (String, String) {
        let provider = self.ai.default_provider_name();
        let model = self.ai.provider_model(provider).unwrap_or_default();
        (provider.to_owned(), model.to_owned())
    }

    /// The session as its supervisor sees it: whether it runs, and which
    /// incarnation of it. It follows the session across a restart.
    #[must_use]
    pub fn session(&self) -> SupervisedChild {
        self.session.clone()
    }

    /// Whether a spend cap is in force for every request this engine sends.
    #[must_use]
    pub fn enforces_spend_cap(&self) -> bool {
        self.ai.is_budget_enforced()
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

/// A running engine with its window's end of the bridge.
#[derive(Debug)]
pub struct Opened {
    /// Everything behind the window.
    pub engine: Engine,
    /// The window's connection to it.
    pub bridge: Bridge,
    /// What answers, for showing.
    pub using: Using,
}

/// Starts the engine on the scripted model.
///
/// # Errors
///
/// Returns the [`Problem`] to show when the engine or one of the actors
/// cannot start.
pub async fn open_scripted(pace: Pace) -> Result<Opened, Problem> {
    let (engine, bridge) = Engine::launch(Model::Scripted(pace))
        .await
        .map_err(|error| Problem::Engine {
            reason: format!("{error:#}"),
        })?;
    Ok(Opened {
        engine,
        bridge,
        using: Using {
            model: scripted::MODEL.to_owned(),
            via: Via::Script,
        },
    })
}

/// Starts the engine on the model of a setup.
///
/// # Errors
///
/// Returns the [`Problem`] to show when the engine does not accept the setup.
pub async fn open(setup: Setup) -> Result<Opened, Problem> {
    let Setup { source, config } = setup;
    let (engine, bridge) = Engine::launch(Model::Configured(Box::new(config)))
        .await
        .map_err(|error| Problem::Unusable {
            file: source.file.clone(),
            reason: format!("{error:#}"),
        })?;
    let (name, model) = engine.answering();
    Ok(Opened {
        engine,
        bridge,
        using: Using {
            model,
            via: Via::Provider {
                name,
                file: source.file,
            },
        },
    })
}

/// Which model to start the engine on.
#[derive(Clone, Debug)]
pub enum Source {
    /// The model built into the app.
    Script(Pace),
    /// The first setup file of these that exists.
    Files(Vec<Candidate>),
}

/// What a window opens with: an engine on its way, or the reason there is
/// none.
pub enum Opening {
    /// No model can be started, and why. Nothing is running.
    Refused(Problem),
    /// The engine is starting on the workers.
    Starting(Starting),
}

/// An engine that is starting.
pub struct Starting {
    /// The setup file it starts from. `None` for the scripted model.
    pub source: Option<PathBuf>,
    /// The engine, when it has started.
    pub engine: Pending,
    /// The workers it runs on.
    pub workers: tokio::runtime::Handle,
}

/// An engine on its way.
pub struct Pending(tokio::task::JoinHandle<Result<Opened, Problem>>);

impl Pending {
    /// Waits for the engine.
    ///
    /// # Errors
    ///
    /// Returns the [`Problem`] to show when the engine did not start.
    pub async fn opened(self) -> Result<Opened, Problem> {
        self.0.await.unwrap_or_else(|error| {
            Err(Problem::Engine {
                reason: format!("it stopped while starting: {error}"),
            })
        })
    }
}

/// Starts the engine on the workers and returns at once.
///
/// Reading the setup is quick, so it happens here and a missing or refused
/// file is known before any window opens. Starting the engine can take a
/// minute when a server loads its model first, so nothing waits for it: the
/// window opens with [`Opening::Starting`] and says what it is waiting for.
#[must_use]
pub fn begin(source: Source, workers: &tokio::runtime::Handle) -> Opening {
    let (source, engine) = match source {
        Source::Script(pace) => (None, workers.spawn(open_scripted(pace))),
        Source::Files(candidates) => match setup::read(&candidates) {
            Ok(setup) => (Some(setup.source.file.clone()), workers.spawn(open(setup))),
            Err(problem) => return Opening::Refused(problem),
        },
    };
    Opening::Starting(Starting {
        source,
        engine: Pending(engine),
        workers: workers.clone(),
    })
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
