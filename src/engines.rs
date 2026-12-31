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

use acton_ai::config::conversation::ConversationSettings;
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::sync::watch;

use crate::catalog;
use crate::engine::{Carried, Engine, Next, Opened, Ready, Source, StartsFrom};
use crate::evals::state::Stage;
use crate::home::Home;
use crate::library::{ChatId, Listed, NotOpened, OpenChat, Shelf};
use crate::open_chats::{AtStake, Chat, EngineId, OpenId, OpenNow, Unopened, child};
use crate::program_end::{Guard, ProgramEnd};
use crate::setup::Problem;
use crate::spent::Keeper;
use crate::trust::Folder;

mod actor;
mod state;

use actor::{Anew, Ask, End, Owner, Start};

/// How long a chat may take to be there before whoever wants it is told so.
/// Its engine may have to start first, with the servers that its setup names.
const THERE_WITHIN: Duration = Duration::from_secs(300);

/// How long all engines together may take to stop. They do so side by side.
/// Then the [`Home`] still has its time before a program that ends has to.
const STOP_WITHIN: Duration = Duration::from_millis(3500);

/// How long all of it may take to stop before a program that ends goes on
/// without it.
const CLOSED_WITHIN: Duration = Duration::from_secs(5);

/// A chat that is to be open.
#[derive(Clone, Debug)]
pub enum ToOpen {
    /// One that is new, or as somebody else had it.
    Carried(Box<Carried>),
    /// One as the store has it. Nobody has to have read it, so it can also be
    /// one that is open, or that is just closing.
    Saved(Shelf, Box<Listed>),
}

impl ToOpen {
    /// Which saved chat it is.
    #[must_use]
    pub fn id(&self) -> Option<&ChatId> {
        match self {
            Self::Carried(carried) => carried.saved.as_ref().map(OpenChat::id),
            Self::Saved(_, listed) => Some(&listed.id),
        }
    }
}

impl From<Carried> for ToOpen {
    fn from(carried: Carried) -> Self {
        Self::Carried(Box::new(carried))
    }
}

/// A chat that somebody wants to have open.
#[derive(Clone, Debug)]
pub struct Wish {
    /// What an engine starts from, if one has to start for it.
    pub source: Source,
    /// The folder that the chat's tools work in.
    pub folder: Folder,
    /// The chat.
    pub chat: ToOpen,
}

impl Wish {
    /// What an engine that starts for it starts from.
    fn starts_from(&self) -> Result<StartsFrom, Problem> {
        match &self.chat {
            ToOpen::Carried(carried) => self.source.starts_from(&carried.own),
            ToOpen::Saved(..) => self.source.starts_from(&ConversationSettings::default()),
        }
    }
}

/// Which chat a person goes to.
#[derive(Clone, Debug)]
pub enum GoTo {
    /// One that is open, with what new engines start from.
    Open(OpenId, Source),
    /// One to open in an engine of its folder.
    Wish(Wish),
    /// One to open in a new engine of its folder, in the place of the one
    /// that runs there.
    Anew(Wish),
}

/// A chat that is open, and the engine it is open in.
#[derive(Clone, Debug)]
pub struct Came {
    /// The engine. It is not always one in the folder that was named: a chat
    /// that is open already stays where it is.
    pub opened: Arc<Opened>,
    /// The folder that the engine's tools work in.
    pub folder: Folder,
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
    /// the chat would be answered by. The folder can have another one
    /// [in its place](Way::open_anew).
    NeedsAnotherEngine,
    /// The folder's engine was to make place for another one, and something
    /// is going on in it that would be lost.
    IsAtWork,
    /// The engine that runs in the folder could not open it.
    Unopened(Unopened),
    /// The folder's engine could not be started.
    Refused(Problem),
    /// The engines are being stopped, or nobody looks after them.
    Stopping,
}

impl Came {
    /// A chat that an engine has. One that failed, or that was just closing,
    /// was opened anew, and nobody knows yet that its model is missing.
    async fn with(opened: Arc<Opened>, folder: Folder, chat: Chat, source: Source) -> Self {
        let misses = Next::misses(&chat, source, &opened.engine.listed()).await;
        let (joins_again, gone) =
            misses.map_or_else(Default::default, |opens| (opens.joins_again, opens.gone));
        Self {
            opened,
            folder,
            chat,
            joins_again,
            gone,
        }
    }
}

impl NotHere {
    /// The same for somebody who has no engine at all.
    #[must_use]
    pub fn problem(self) -> Problem {
        let reason = match self {
            Self::Refused(problem) => return problem,
            Self::NeedsAnotherEngine => "the engine does not have the chat's model".to_owned(),
            Self::IsAtWork => "the engine before it still has something to do".to_owned(),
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
    /// How the kept questions stand in those that have something of them.
    pub questions: Vec<(EngineId, Questions)>,
}

impl EnginesNow {
    /// The folders besides the one of `engine` that have something of their
    /// kept questions, and how these stand.
    #[must_use]
    pub fn questions_beside(&self, engine: &EngineId) -> Vec<(&Folder, Questions)> {
        let others = self.questions.iter().filter(|(id, _)| id != engine);
        others
            .filter_map(|(id, stand)| Some((&self.with(id)?.0, *stand)))
            .collect()
    }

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

    /// The one with this name and the folder it is in.
    #[must_use]
    pub fn with(&self, id: &EngineId) -> Option<&(Folder, Arc<Opened>)> {
        let mut engines = self.engines.iter();
        engines.find(|(_, opened)| opened.engine.id() == id)
    }
}

/// What would be lost if an engine stopped now.
#[derive(Clone, Debug, Default)]
pub struct Loses {
    /// The chats in it that something is at stake in, and what.
    pub chats: Vec<(Chat, AtStake)>,
    /// Its kept questions, if they are being asked or have been.
    pub questions: Option<Questions>,
}

/// How the kept questions of an engine stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Questions {
    /// They are being asked.
    Asked,
    /// They have been, and what came of it can be shown nowhere else.
    Answered,
}

impl Questions {
    /// Those of an engine, if there is anything of them.
    #[must_use]
    pub fn of(engine: &Engine) -> Option<Self> {
        Self::at(&engine.evals()?.feed.latest().stage)
    }

    const fn at(stage: &Stage) -> Option<Self> {
        if stage.asks() {
            Some(Self::Asked)
        } else if matches!(stage, Stage::Over { .. }) {
            Some(Self::Answered)
        } else {
            None
        }
    }
}

impl Loses {
    /// What `engine` would lose, with these chats open in all of them.
    #[must_use]
    pub fn with(engine: &Engine, now: &OpenNow) -> Self {
        let chats = now.chats.iter();
        let here = chats.filter(|one| one.chat.engine() == engine.id());
        let at_stake = here.filter_map(|one| Some((one.chat.clone(), one.at_stake()?)));
        Self {
            chats: at_stake.collect(),
            questions: Questions::of(engine),
        }
    }

    /// Whether that is nothing.
    #[must_use]
    pub const fn is_nothing(&self) -> bool {
        self.chats.is_empty() && self.questions.is_none()
    }
}

/// The way to the engines. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Way {
    owner: SupervisedChild,
    now: watch::Receiver<EnginesNow>,
    chats: watch::Receiver<OpenNow>,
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
        self.ask(Ask(Box::new(wish))).await
    }

    /// Opens a chat in a new engine of its folder. The one that runs there
    /// stops first, and its chats close with it, so nothing may be going on
    /// in it that would be lost: [`Loses`] says what.
    ///
    /// # Errors
    ///
    /// Says why the chat is not open. The folder has no engine then, unless
    /// it is because the one there [has something to do](NotHere::IsAtWork).
    pub async fn open_anew(&self, wish: Wish) -> Result<Came, NotHere> {
        self.anew(wish, None, false).await
    }

    async fn anew(
        &self,
        wish: Wish,
        carried: Option<OpenId>,
        without_questions: bool,
    ) -> Result<Came, NotHere> {
        let wish = Box::new(wish);
        self.ask(Anew {
            wish,
            carried,
            without_questions,
        })
        .await
    }

    /// Has the workers start another engine for a folder, and returns at once:
    /// what [`open_anew`](Self::open_anew) does, for a front end that shows
    /// no chat until then. The person has said by now that what came of the
    /// folder's kept questions may go. `carried` is the open chat that is
    /// wished for, which loses nothing: it goes on in the new engine.
    #[must_use]
    pub fn begin(
        &self,
        wish: Wish,
        carried: Option<OpenId>,
        workers: &tokio::runtime::Handle,
    ) -> Opening {
        let way = self.clone();
        match wish.starts_from() {
            Ok(source) => Opening::Starting(Starting {
                source,
                engine: Pending(workers.spawn(async move {
                    let came = way
                        .anew(wish, carried, true)
                        .await
                        .map_err(NotHere::problem)?;
                    let engines = None;
                    Ok(Began { engines, came })
                })),
            }),
            Err(problem) => Opening::Refused(problem),
        }
    }

    /// Opens a chat, if it is not open yet, and brings it to the front.
    ///
    /// One that goes on without the person closes when its work is done. If
    /// that is just now, it is opened once more.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open) and [`open_anew`](Self::open_anew), and when a
    /// chat that was open has closed.
    pub async fn go_to(&self, chat: GoTo) -> Result<Came, NotHere> {
        let mut to = chat;
        for _ in 0..2 {
            let came = match &to {
                GoTo::Open(id, source) => self.to_open(id, source.clone()).await?,
                GoTo::Wish(wish) => self.open(wish.clone()).await?,
                GoTo::Anew(wish) => {
                    let came = self.open_anew(wish.clone()).await?;
                    to = GoTo::Wish(wish.clone());
                    came
                }
            };
            if came.opened.engine.chats().show(came.chat.id()).await {
                return Ok(came);
            }
        }
        Err(NotHere::Unopened(Unopened::Store(NotOpened::Gone)))
    }

    /// What the engine of `folder` would lose if it stopped now, if one runs
    /// there.
    #[must_use]
    pub fn loses(&self, folder: &Folder) -> Option<Loses> {
        let opened = Arc::clone(self.now.borrow().in_folder(folder)?);
        Some(Loses::with(&opened.engine, &self.chats.borrow()))
    }

    async fn ask(
        &self,
        asked: impl Request<Response = actor::Answer> + Clone,
    ) -> Result<Came, NotHere> {
        let owner = self.owner.clone().wait_running().await;
        let owner = owner.map_err(|_| NotHere::Stopping)?;
        match owner.ask_with_timeout(asked, THERE_WITHIN).await {
            Ok(answer) => answer.0,
            Err(why) => {
                tracing::warn!(%why, "it is not known whether a chat opened");
                Err(NotHere::Stopping)
            }
        }
    }

    /// The chat `id`, which is open already, with the engine it is in.
    /// `source` is what new engines start from, and says what became of the
    /// chat's own model where that is missing.
    ///
    /// # Errors
    ///
    /// Fails if the chat has closed.
    pub async fn to_open(&self, id: &OpenId, source: Source) -> Result<Came, NotHere> {
        let there = {
            let (chats, engines) = (self.chats.borrow(), self.now.borrow());
            let chat = chats.opened(id).map(|one| one.chat.clone());
            chat.and_then(|chat| Some((engines.with(chat.engine())?.clone(), chat)))
        };
        let gone = NotHere::Unopened(Unopened::Store(NotOpened::Gone));
        let ((folder, opened), chat) = there.ok_or(gone)?;
        Ok(Came::with(opened, folder, chat, source).await)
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
        // Another engine with the same chat takes the place of this one's
        // first, which is there only for what all of them share.
        let own = match &wish.chat {
            ToOpen::Carried(carried) => Some((**carried).clone()),
            ToOpen::Saved(..) => None,
        };
        let (source, folder) = (wish.source.clone(), wish.folder.clone());
        let ready = Ready::of(source, folder, own, spent).await?;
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

    /// Whether no engine runs but the one in `folder`. One that is still
    /// starting does not count: no chat is open in it yet, so nothing is lost
    /// when it is stopped with the others.
    #[must_use]
    pub fn has_only(&self, folder: &Folder) -> bool {
        let now = self.way.now.borrow();
        now.engines.iter().all(|(here, _)| here == folder)
    }

    /// Stops everything and starts again with the chat that is wished for.
    /// What all engines share is set up anew then too, which an engine that
    /// [takes the place](Way::open_anew) of another one leaves as it is.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open).
    pub async fn afresh(self, wish: Wish, spent: Option<Keeper>) -> Result<(Self, Came), Problem> {
        self.shutdown().await;
        Self::open(wish, spent).await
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

    /// Has the workers [shut them down](Self::shutdown), from now on. The
    /// future ends when they have, or after a few seconds if they have not,
    /// and nobody has to wait for it.
    pub fn close(
        self,
        workers: &tokio::runtime::Handle,
    ) -> impl Future<Output = ()> + Send + 'static + use<> {
        let stopping =
            workers.spawn(async { tokio::time::timeout(CLOSED_WITHIN, self.shutdown()).await });
        async move {
            match stopping.await {
                Ok(Ok(())) => tracing::debug!("the engines stopped"),
                Ok(Err(_)) => tracing::warn!(?CLOSED_WITHIN, "the engines were still stopping"),
                Err(error) => tracing::warn!(%error, "stopping the engines was interrupted"),
            }
        }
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

/// What a front end that shows no chat yet opens with: an engine on its way,
/// or the reason there is none.
pub enum Opening {
    /// No model can be started, and why.
    Refused(Problem),
    /// The engine is starting on the workers.
    Starting(Starting),
}

/// An engine that is starting.
pub struct Starting {
    /// What it starts from.
    pub source: StartsFrom,
    /// The engine, when it has started.
    pub engine: Pending,
}

/// What a front end waited for.
pub struct Began {
    /// All engines, for somebody who had none.
    pub engines: Option<Engines>,
    /// The chat, and the engine it is in.
    pub came: Came,
}

/// An engine on its way, with a chat.
pub struct Pending(tokio::task::JoinHandle<Result<Began, Problem>>);

impl Pending {
    /// Waits for it, and for the chat that was wished for.
    ///
    /// # Errors
    ///
    /// Returns the [`Problem`] to show when it did not start.
    pub async fn opened(self) -> Result<Began, Problem> {
        self.0.await.unwrap_or_else(|error| {
            Err(Problem::Engine {
                reason: format!("it stopped while starting: {error}"),
            })
        })
    }
}

/// Starts the first engine on the workers and returns at once.
///
/// Reading the setup is quick, so it happens here and a missing or refused
/// file is known before any window opens. Starting an engine can take a
/// minute when a server loads its model first, so nothing waits for it: a
/// front end says what it is waiting for.
///
/// `before` are the engines that it takes the place of. They stop first, also
/// when no model can be started, so that `spent` has the count of all they
/// used when the new one asks for it.
#[must_use]
pub fn begin(
    wish: Wish,
    before: Option<Engines>,
    workers: &tokio::runtime::Handle,
    spent: Option<Keeper>,
) -> Opening {
    match wish.starts_from() {
        Ok(source) => Opening::Starting(Starting {
            source,
            engine: Pending(workers.spawn(async move {
                let (engines, came) = match before {
                    Some(before) => before.afresh(wish, spent).await?,
                    None => Engines::open(wish, spent).await?,
                };
                let engines = Some(engines);
                Ok(Began { engines, came })
            })),
        }),
        Err(problem) => {
            if let Some(before) = before {
                drop(before.close(workers));
            }
            Opening::Refused(problem)
        }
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
    let chats = home.shared().chats().watch();
    Ok(Way { owner, now, chats })
}

async fn stop(home: Home) {
    if let Err(error) = home.shutdown().await {
        tracing::warn!(%error, "what the folders share did not stop cleanly");
    }
}
