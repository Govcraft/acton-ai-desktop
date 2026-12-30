//! The engine's actors behind the memory of its chats, and what the app
//! asks them.
//!
//! One keeps the facts of the project ([`ProjectFacts`]), for every chat
//! about it. Each chat has one of its own that knows what its model has been
//! told of them ([`Remembering`]). Everything here waits for an answer, so it
//! is called as an engine or a chat starts and stops, and never in an actor's
//! handler.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::clock::TimeSource;
use acton_ai::memory::persistence::BUSY_WAIT;
use acton_ai::memory::{
    ContextWindow, FactStore, FactStoreConfig, MemoryTold, ProjectMemory, ProjectMemoryConfig,
    WhatWasTold,
};
use acton_ai::project::Project;
use acton_ai::secrets::SecretSource;
use acton_reactive::prelude::*;

use super::Given;
use crate::setup::APP;

/// How long the engine's actors get to answer. The store may wait for
/// another program that writes to the same file.
const ANSWER_WAIT: Duration = BUSY_WAIT.saturating_add(Duration::from_secs(5));

/// The chat that memory is opened for.
#[derive(Clone, Debug, Default)]
pub struct ForChat {
    /// The name the chat is saved under, for each fact to say where it came
    /// from. `None` for a chat that is not saved.
    pub session: Option<String>,
    /// The store that has the chat, which counts its turns.
    pub sessions: Option<ActorHandle>,
    /// The window of the model that answers. It decides how many of the
    /// facts the model is given.
    pub window: Option<ContextWindow>,
}

/// The facts of one project, for every chat about it. Cheap to clone.
#[derive(Clone, Debug)]
pub struct ProjectFacts {
    /// The engine's actor that keeps them.
    store: ActorHandle,
    project: Project,
}

/// The memory of one chat. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Remembering {
    /// The engine's actor that knows what this chat was told.
    chat: ActorHandle,
    /// What the chat was told when it was opened.
    told: Arc<MemoryTold>,
    /// The project's folder.
    project: Arc<Path>,
}

/// Opens the facts of the project `folder` belongs to.
///
/// # Errors
///
/// Says why the facts cannot be read. Nothing is left running then.
pub async fn open(
    runtime: &mut ActorRuntime,
    facts: &FactStoreConfig,
    secrets: SecretSource,
    time: TimeSource,
    folder: &Path,
) -> Result<ProjectFacts, String> {
    let project = Project::of_folder(folder)
        .map_err(|error| format!("the project's folder could not be found: {error}"))?;
    let store = FactStore::start_with_time_source(runtime, facts, secrets, time)
        .await
        .map_err(|error| error.to_string())?;
    Ok(ProjectFacts { store, project })
}

impl ProjectFacts {
    /// The memory of one chat about the project, which is told of the facts
    /// here.
    ///
    /// # Errors
    ///
    /// Says why the chat cannot be told of them. Nothing of the chat's is
    /// left running then.
    pub async fn told_to(
        &self,
        runtime: &mut ActorRuntime,
        chat: ForChat,
    ) -> Result<Remembering, String> {
        let (chat, told) = told(runtime, &self.store, &self.project, chat).await?;
        Ok(Remembering {
            chat,
            told: Arc::new(told),
            project: Arc::from(self.project.root()),
        })
    }

    /// The engine's actor that keeps the facts.
    #[must_use]
    pub const fn store(&self) -> &ActorHandle {
        &self.store
    }

    /// Stops the actor. The chats that ask it have to be closed first.
    pub async fn close(&self) {
        stop(&self.store).await;
    }
}

/// Starts the actor that knows what the chat was told, and asks it what
/// that is.
async fn told(
    runtime: &mut ActorRuntime,
    store: &ActorHandle,
    project: &Project,
    chat: ForChat,
) -> Result<(ActorHandle, MemoryTold), String> {
    let config = ProjectMemoryConfig::new(store.clone(), project.key())
        .in_app(APP)
        .within(chat.window);
    let config = match chat.session {
        Some(session) => config.for_session(session),
        None => config,
    };
    let config = match chat.sessions {
        Some(sessions) => config.counting_turns_in(sessions),
        None => config,
    };
    let memory = ProjectMemory::start(runtime, config)
        .await
        .map_err(|error| error.to_string())?;
    match memory.ask_with_timeout(WhatWasTold, ANSWER_WAIT).await {
        Ok(told) => Ok((memory, told)),
        Err(error) => {
            stop(&memory).await;
            Err(error.to_string())
        }
    }
}

async fn stop(actor: &ActorHandle) {
    if let Err(error) = actor.stop().await {
        tracing::warn!(%error, "an actor of the project's memory did not stop cleanly");
    }
}

impl Remembering {
    /// What the model was told when the chat was opened.
    #[must_use]
    pub fn told(&self) -> &MemoryTold {
        &self.told
    }

    /// The same, as a window shows it.
    #[must_use]
    pub fn given(&self) -> Given {
        Given::of(PathBuf::from(&*self.project), &self.told)
    }

    /// The engine's actor that the memory tools send their calls to, and
    /// that the session asks for what others changed.
    #[must_use]
    pub const fn handle(&self) -> &ActorHandle {
        &self.chat
    }

    /// Stops the actor of the chat. The facts stay open for the others.
    pub async fn close(&self) {
        stop(&self.chat).await;
    }
}
