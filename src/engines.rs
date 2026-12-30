//! An engine for each folder that has a chat open.
//!
//! The model's tools work in one folder, so chats in several folders at once
//! take an engine for each. [`Engines`] owns them, with the [`Home`] that
//! holds what they share. A front end says what it wants to have open and
//! where, and is told when that is there, together with the engine it is in.
//!
//! An engine starts when the first chat of its folder is wanted, and stops by
//! itself once no chat is open in it any more. A chat that the person let go
//! of is open until its work is done, so its engine goes on for that long. An
//! engine whose kept questions are being asked goes on too, and so does one
//! that has their results, because nobody else shows them.
//!
//! Nothing here knows of a window.

use std::sync::Arc;
use std::time::Duration;

use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::sync::watch;

use crate::catalog;
use crate::engine::{Carried, Opened, Ready, Source};
use crate::home::Home;
use crate::open_chats::{Chat, EngineId, OpenNow, Unopened, child};
use crate::program_end::{Guard, ProgramEnd};
use crate::setup::Problem;
use crate::spent::Keeper;
use crate::trust::Folder;

mod actor;
mod state;

use actor::{Ask, End, Owner, Start};

/// How long a chat may take to be there before whoever wants it is told so.
/// Its engine may have to start first, with the servers that its setup names.
const THERE_WITHIN: Duration = Duration::from_secs(300);

/// How long all engines together may take to stop. They do so side by side.
/// Then the [`Home`] still has its time before a program that ends has to.
const STOP_WITHIN: Duration = Duration::from_millis(3500);

/// A chat that somebody wants to have open.
#[derive(Clone, Debug)]
pub struct Wish {
    /// What an engine starts from, if one has to start for it.
    pub source: Source,
    /// The folder that the chat's tools work in.
    pub folder: Folder,
    /// The chat.
    pub carried: Carried,
}

/// A chat that is open, and the engine it is open in.
#[derive(Clone, Debug)]
pub struct Came {
    /// The engine. It is not always one in the folder that was named: a chat
    /// that is open already stays where it is.
    pub opened: Arc<Opened>,
    /// The chat.
    pub chat: Chat,
    /// The chat's own model, when the engine does not have it yet. It is
    /// there once it is asked for again.
    pub joins_again: Option<catalog::Wanted>,
    /// The chat's own model, by the engine's name for it, when the setup does
    /// not have it any more.
    pub gone: Option<String>,
}

/// Why a chat is not open.
#[derive(Clone, Debug)]
pub enum NotHere {
    /// The folder has an engine, and that one does not have the model that
    /// the chat would be answered by.
    NeedsAnotherEngine,
    /// The engine that runs in the folder could not open it.
    Unopened(Unopened),
    /// The folder's engine could not be started.
    Refused(Problem),
    /// The engines are being stopped, or nobody looks after them.
    Stopping,
}

impl NotHere {
    /// The same for somebody who has no engine at all.
    fn problem(self) -> Problem {
        let reason = match self {
            Self::Refused(problem) => return problem,
            Self::NeedsAnotherEngine => "the engine does not have the chat's model".to_owned(),
            Self::Unopened(why) => why.to_string(),
            Self::Stopping => "the engine was stopped as it started".to_owned(),
        };
        Problem::Engine { reason }
    }
}

/// The engines that run.
#[derive(Clone, Debug, Default)]
pub struct EnginesNow {
    /// Each with the folder it is in, in the order they were started.
    pub engines: Vec<(Folder, Arc<Opened>)>,
}

impl EnginesNow {
    /// The one with this name.
    #[must_use]
    pub fn of(&self, id: &EngineId) -> Option<&Arc<Opened>> {
        Some(&self.with(id)?.1)
    }

    /// The one that runs in `folder`.
    #[must_use]
    pub fn in_folder(&self, folder: &Folder) -> Option<&Arc<Opened>> {
        let mut engines = self.engines.iter();
        Some(&engines.find(|(here, _)| here == folder)?.1)
    }

    fn with(&self, id: &EngineId) -> Option<&(Folder, Arc<Opened>)> {
        let mut engines = self.engines.iter();
        engines.find(|(_, opened)| opened.engine.id() == id)
    }
}

/// The way to the engines. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Way {
    owner: SupervisedChild,
    now: watch::Receiver<EnginesNow>,
}

impl Way {
    /// Opens a chat, in an engine of its folder. One is started if none runs
    /// there. A saved chat that is open already is given as it is, in the
    /// engine that has it. It is in front once it is
    /// [shown](crate::open_chats::Chats::show), but for the first chat of an
    /// engine, which is in front at once.
    ///
    /// # Errors
    ///
    /// Says why it is not open. The engines that run go on.
    pub async fn open(&self, wish: Wish) -> Result<Came, NotHere> {
        let owner = self.owner.clone().wait_running().await;
        let owner = owner.map_err(|_| NotHere::Stopping)?;
        let asked = Ask(Box::new(wish));
        match owner.ask_with_timeout(asked, THERE_WITHIN).await {
            Ok(answer) => answer.0,
            Err(why) => {
                tracing::warn!(%why, "it is not known whether a chat opened");
                Err(NotHere::Stopping)
            }
        }
    }

    /// Which engines run, now and each time that changes.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<EnginesNow> {
        self.now.clone()
    }

    /// Stops all engines.
    async fn end(&self) {
        let ended = async {
            let owner = self.owner.clone().wait_running().await.ok()?;
            owner.ask_with_timeout(End, STOP_WITHIN).await.ok()
        };
        let ended = tokio::time::timeout(STOP_WITHIN, ended).await;
        if ended.ok().flatten().is_some() {
            return;
        }
        tracing::warn!("the engines did not all stop in time, or nobody looks after them");
        // Those that nobody has begun to stop.
        let left = self.now.borrow().engines.clone();
        let stopping = left.iter().map(|(_, opened)| opened.engine.stop());
        futures::future::join_all(stopping).await;
    }
}

/// Owns the engines of all folders, and what they share.
#[derive(Debug)]
#[must_use = "the engines go on until they are shut down"]
pub struct Engines {
    home: Home,
    way: Way,
    guard: Option<Guard>,
}

impl Engines {
    /// Starts what all engines share and the first of them, with the chat
    /// that is wished for. `spent` keeps the count of what this run used.
    ///
    /// # Errors
    ///
    /// Returns the [`Problem`] to show. Nothing is left running then.
    pub async fn open(wish: Wish, spent: Option<Keeper>) -> Result<(Self, Came), Problem> {
        let first = wish.clone();
        let ready = Ready::of(first.source, first.folder, Some(first.carried), spent).await?;
        let home = ready.home().await?;
        let way = match started(&home).await {
            Ok(way) => way,
            Err(error) => {
                stop(home).await;
                return Err(Problem::Engine {
                    reason: format!("{error:#}"),
                });
            }
        };
        let engines = Self {
            home,
            way,
            guard: None,
        };
        match engines.way.open(wish).await {
            Ok(came) => Ok((engines, came)),
            Err(why) => {
                engines.shutdown().await;
                Err(why.problem())
            }
        }
    }

    /// Has every open chat saved when the program ends, before the engines
    /// stop.
    pub fn guarded_by(mut self, end: &ProgramEnd, workers: &tokio::runtime::Handle) -> Self {
        self.guard = Some(end.guard(self.chats(), workers));
        self
    }

    /// The way to the engines.
    #[must_use]
    pub fn way(&self) -> Way {
        self.way.clone()
    }

    /// The chats that are open in all of them.
    #[must_use]
    pub fn chats(&self) -> watch::Receiver<OpenNow> {
        self.home.shared().chats().watch()
    }

    /// Closes all chats, stops every engine and then what they shared, which
    /// says what all of them used to where this run's count is kept.
    pub async fn shutdown(self) {
        if let Some(guard) = self.guard {
            guard.saved().await;
        }
        self.way.end().await;
        stop(self.home).await;
    }
}

/// Starts the owner of the engines that will run beside `home`.
async fn started(home: &Home) -> anyhow::Result<Way> {
    let (published, now) = watch::channel(EnginesNow::default());
    let start = Start {
        now: published,
        shared: home.shared(),
    };
    let (runtime, above) = home.root();
    let owner = above
        .supervise_with::<Owner, _>(runtime, child("engines", above, runtime)?, move |actor| {
            actor::configure(actor, &start)
        })
        .await
        .context("what looks after the engines did not start")?;
    Ok(Way { owner, now })
}

async fn stop(home: Home) {
    if let Err(error) = home.shutdown().await {
        tracing::warn!(%error, "what the folders share did not stop cleanly");
    }
}
