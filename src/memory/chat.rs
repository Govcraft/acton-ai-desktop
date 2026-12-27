//! The engine's actors behind the memory of one chat, and what the app
//! asks them.
//!
//! One keeps the facts and one knows what this chat's model has been told
//! of them. Both are the engine's. Everything here waits for an answer, so
//! it is called by the tasks and hooks around the session and never in an
//! actor's handler.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::clock::TimeSource;
use acton_ai::memory::persistence::BUSY_WAIT;
use acton_ai::memory::{
    ContextWindow, FactStore, FactStoreConfig, LookUpCall, MEMORY_FORGET_TOOL, MEMORY_UPDATE_TOOL,
    MemoryNews, MemoryTold, NewsForTurn, NewsTold, ProjectMemory, ProjectMemoryConfig, WhatWasTold,
};
use acton_ai::policy::ToolInvocation;
use acton_ai::project::Project;
use acton_ai::secrets::SecretSource;
use acton_reactive::prelude::*;

use super::{Given, InQuestion};
use crate::setup::APP;

/// How long the engine's actors get to answer. The store may wait for
/// another program that writes to the same file.
const ANSWER_WAIT: Duration = BUSY_WAIT.saturating_add(Duration::from_secs(5));

/// How long a question waits for the news. News that comes too late is not
/// lost: the engine gives it again until it hears that the model has it.
const NEWS_WAIT: Duration = Duration::from_secs(5);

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

/// The memory of one chat. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Remembering {
    /// The engine's actor that keeps the facts.
    facts: ActorHandle,
    /// The engine's actor that knows what this chat was told.
    chat: ActorHandle,
    /// What the chat was told when it was opened.
    told: Arc<MemoryTold>,
    /// The project's folder.
    project: Arc<Path>,
}

/// Opens the facts of the project `folder` belongs to, for one chat.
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
    chat: ForChat,
) -> Result<Remembering, String> {
    let project = Project::of_folder(folder)
        .map_err(|error| format!("the project's folder could not be found: {error}"))?;
    let store = FactStore::start_with_time_source(runtime, facts, secrets, time)
        .await
        .map_err(|error| error.to_string())?;
    match told(runtime, &store, &project, chat).await {
        Ok((chat, told)) => Ok(Remembering {
            facts: store,
            chat,
            told: Arc::new(told),
            project: Arc::from(project.root()),
        }),
        Err(why) => {
            stop(&store).await;
            Err(why)
        }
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

    /// The engine's actor that the memory tools send their calls to.
    #[must_use]
    pub const fn handle(&self) -> &ActorHandle {
        &self.chat
    }

    /// The engine's actor that keeps the facts.
    #[must_use]
    pub const fn store(&self) -> &ActorHandle {
        &self.facts
    }

    /// What others changed since the model was last told. The same news
    /// comes again until [`Self::has_heard`] says that the model has it.
    ///
    /// # Errors
    ///
    /// Says why it could not be found out.
    pub async fn news(&self) -> Result<Option<MemoryNews>, String> {
        self.chat
            .ask_with_timeout(NewsForTurn, NEWS_WAIT)
            .await
            .map_err(|error| error.to_string())?
            .result
            .map_err(|error| error.to_string())
    }

    /// Says that the model has been given `news`: it is in the
    /// conversation.
    pub async fn has_heard(&self, news: MemoryNews) {
        self.chat.send(NewsTold { news }).await;
    }

    /// The fact a call would correct or forget, for the person who is
    /// asked about it. `None` for any other call, and where the facts do
    /// not say.
    ///
    /// # Errors
    ///
    /// Returns what the model is told when the call cannot go through as it
    /// was made: the fact is gone, or was changed since the model read it.
    /// Nobody needs to be asked about such a call.
    pub async fn in_question(
        &self,
        invocation: &ToolInvocation,
    ) -> Result<Option<InQuestion>, String> {
        if ![MEMORY_UPDATE_TOOL, MEMORY_FORGET_TOOL].contains(&invocation.tool_name.as_str()) {
            return Ok(None);
        }
        let asked = LookUpCall {
            tool: invocation.tool_name.clone(),
            arguments: invocation.arguments.clone(),
        };
        match self.chat.ask_with_timeout(asked, ANSWER_WAIT).await {
            Ok(found) => match found.result {
                Ok(fact) => Ok(fact.map(InQuestion::from)),
                Err(error) if error.refuses_the_call() => Err(error.to_string()),
                Err(error) => {
                    tracing::warn!(%error, "the fact a call is about could not be read");
                    Ok(None)
                }
            },
            Err(error) => {
                tracing::warn!(%error, "the project's memory did not say what a call is about");
                Ok(None)
            }
        }
    }

    /// Stops the actors, the one that asks before the one it asks.
    pub async fn close(&self) {
        stop(&self.chat).await;
        stop(&self.facts).await;
    }
}
