//! The actor that owns which engines run.
//!
//! It decides, and tasks do what takes long: starting an engine, opening a
//! chat in one and stopping one. What came of it is told to the actor, which
//! goes on from there. The engines themselves are in what it publishes, so
//! one that is started again goes on with them.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use acton_reactive::prelude::*;
use runtime::sync::{CancellationToken, watch};

use super::state::{Effect, Folders};
use super::{Came, EnginesNow, NotHere, Wish};
use crate::engine::{Carried, Next, Opened, Ready};
use crate::evals::state::Stage;
use crate::home::Shared;
use crate::library::OpenChat;
use crate::open_chats::{EngineId, OpenNow};
use crate::own_model::opens_here;
use crate::setup::Problem;
use crate::trust::Folder;

/// How long the actor may take to note that an engine has started.
const NOTED_WITHIN: Duration = Duration::from_secs(60);

/// Open this chat.
#[acton_message]
pub(super) struct Ask(pub(super) Box<Wish>);

/// It is open, or why it is not.
#[acton_message]
pub(super) struct Answer(pub(super) Result<Came, NotHere>);

impl Request for Ask {
    type Response = Answer;
}

/// Stop all engines, and start none any more.
#[acton_message]
pub(super) struct End;

/// They have stopped.
#[acton_message]
pub(super) struct HasEnded;

impl Request for End {
    type Response = HasEnded;
}

/// To itself: what came of starting an engine.
#[acton_message]
struct HasStarted {
    folder: Folder,
    engine: Result<Arc<Opened>, Problem>,
    asker: OutboundEnvelope,
}

/// It is among those that run, or is being stopped.
#[acton_message]
struct IsNoted;

impl Request for HasStarted {
    type Response = IsNoted;
}

/// To itself: whoever wanted a chat in this folder's engine was answered.
#[acton_message]
struct WasAnswered(Folder);

/// To itself: the engine of this folder has stopped.
#[acton_message]
struct HasStopped(Folder);

/// To itself: an engine may have nothing in it any more.
#[acton_message]
struct Look;

/// To itself: go on with the engines that run.
#[acton_message]
struct GoOn;

/// What the actor works with. It outlives an incarnation.
#[derive(Clone, Debug)]
pub(super) struct Start {
    /// The engines that run.
    pub(super) now: watch::Sender<EnginesNow>,
    /// What they share.
    pub(super) shared: Shared,
}

/// Somebody who wants a chat open.
#[derive(Debug)]
struct Wanted {
    wish: Wish,
    asker: OutboundEnvelope,
}

type Todo = Effect<Folder, Arc<Opened>, Wanted>;

/// Owns which engines run.
#[acton_actor(no_default)]
#[derive(Default)]
pub(super) struct Owner {
    /// Always there: `configure` puts it in before the actor starts.
    start: Option<Start>,
    folders: Folders<Folder, Arc<Opened>, Wanted>,
    /// Who waits until all of them have stopped.
    ending: Vec<OutboundEnvelope>,
    /// Says to the tasks of this incarnation that it is stopping.
    stopping: CancellationToken,
}

/// An actor that is cut off never gets to `before_stop`.
impl Drop for Owner {
    fn drop(&mut self) {
        self.stopping.cancel();
    }
}

type Running = ManagedActor<Started, Owner>;

/// Sets up the actor. The supervisor calls this for every incarnation.
pub(super) fn configure(owner: &mut ManagedActor<Idle, Owner>, start: &Start) {
    owner.model.start = Some(start.clone());
    owner.model.folders = Folders::with(start.now.borrow().engines.clone());
    owner
        .mutate_on::<GoOn>(|actor, _| {
            for (_, opened) in actor.model.folders.running() {
                look_as_it_is_asked(actor, &opened);
            }
            look_as_chats_close(actor);
            Reply::pending(looked(actor))
        })
        .mutate_on::<Ask>(|actor, ctx| {
            let Ask(wish) = ctx.message().clone();
            let asker = ctx.reply_envelope();
            let folder = where_it_opens(actor, &wish);
            let wanted = Wanted { wish: *wish, asker };
            let todo = actor.model.folders.wanted(folder, wanted);
            Reply::pending(carry_out(actor, todo))
        })
        .mutate_on::<HasStarted>(|actor, ctx| {
            let HasStarted {
                folder,
                engine,
                asker,
            } = ctx.message().clone();
            let noted = ctx.reply_envelope();
            if let Ok(opened) = &engine {
                look_as_it_is_asked(actor, opened);
            }
            let is_over = actor.model.folders.is_over();
            let todo = actor.model.folders.started(&folder, engine.clone().ok());
            let goes_on = carry_out(actor, todo);
            let ended = looked(actor);
            Reply::pending(async move {
                noted.send(IsNoted).await;
                let came = engine.map(|opened| Came {
                    chat: opened.engine.chats().front(),
                    joins_again: opened.joins_again.clone(),
                    gone: opened.gone.clone(),
                    opened,
                });
                let came = match came {
                    // It is stopped again already.
                    Ok(_) if is_over => Err(NotHere::Stopping),
                    came => came.map_err(NotHere::Refused),
                };
                asker.send(Answer(came)).await;
                goes_on.await;
                ended.await;
            })
        })
        .mutate_on::<WasAnswered>(|actor, ctx| {
            let WasAnswered(folder) = ctx.message();
            actor.model.folders.opened(folder);
            Reply::pending(looked(actor))
        })
        .mutate_on::<Look>(|actor, _| Reply::pending(looked(actor)))
        .mutate_on::<HasStopped>(|actor, ctx| {
            let HasStopped(folder) = ctx.message();
            let todo = actor.model.folders.stopped(folder);
            Reply::pending(carry_out(actor, todo))
        })
        .mutate_on::<End>(|actor, ctx| {
            actor.model.ending.push(ctx.reply_envelope());
            let todo = actor.model.folders.end();
            Reply::pending(carry_out(actor, todo))
        });
    owner.after_start(|actor| {
        let me = actor.handle().clone();
        Reply::pending(async move { me.send(GoOn).await })
    });
    owner.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
}

/// The folder whose engine is to have the chat: the one that has it already,
/// or the one that was named.
fn where_it_opens(actor: &Running, wish: &Wish) -> Folder {
    let saved = wish.carried.saved.as_ref().map(OpenChat::id);
    let there = actor.model.start.as_ref().zip(saved);
    let there = there.and_then(|(start, id)| {
        let chats = start.shared.chats().watch();
        let engine = chats.borrow().saved(id)?.chat.engine().clone();
        Some(start.now.borrow().with(&engine)?.0.clone())
    });
    there.unwrap_or_else(|| wish.folder.clone())
}

/// Stops the engines that nobody uses any more.
fn looked(actor: &mut Running) -> impl Future<Output = ()> + Send + 'static {
    let todo = match actor.model.start.as_ref() {
        Some(start) => {
            let used = with_chats(&start.shared.chats().watch().borrow());
            actor
                .model
                .folders
                .stop_idle(|opened| used.contains(opened.engine.id()) || has_questions(opened))
        }
        None => Vec::new(),
    };
    carry_out(actor, todo)
}

/// The engines that a chat is open in, however it stands. One that failed is
/// there for the person to see.
fn with_chats(now: &OpenNow) -> BTreeSet<EngineId> {
    let chats = now.chats.iter();
    chats.map(|one| one.chat.engine().clone()).collect()
}

/// Whether the engine's kept questions are being asked, or it has what came
/// of that.
fn has_questions(opened: &Opened) -> bool {
    let evals = opened.engine.evals();
    evals.is_some_and(|mut evals| holds(&evals.feed.latest().stage))
}

const fn holds(stage: &Stage) -> bool {
    stage.asks() || matches!(stage, Stage::Over { .. })
}

/// Does what is to be done, and publishes which engines run. What it gives
/// answers those who are not to wait any longer.
fn carry_out(
    actor: &mut Running,
    todo: impl IntoIterator<Item = Todo>,
) -> impl Future<Output = ()> + Send + 'static {
    let mut refused = Vec::new();
    for one in todo {
        match one {
            Effect::Start(folder, wanted) => start(actor, folder, wanted),
            Effect::Open(folder, opened, wanted) => open(actor, folder, opened, wanted),
            Effect::Stop(folder, opened) => stop(actor, folder, opened),
            Effect::Refuse(wanted) => refused.push(wanted.asker),
        }
    }
    let engines = actor.model.folders.running();
    if let Some(start) = &actor.model.start {
        start.now.send_if_modified(|now| {
            let has_changed = !ids(&now.engines).eq(ids(&engines));
            now.engines = engines;
            has_changed
        });
    }
    let ended = if actor.model.folders.has_ended() {
        std::mem::take(&mut actor.model.ending)
    } else {
        Vec::new()
    };
    async move {
        for asker in refused {
            asker.send(Answer(Err(NotHere::Stopping))).await;
        }
        for asker in ended {
            asker.send(HasEnded).await;
        }
    }
}

fn ids(engines: &[(Folder, Arc<Opened>)]) -> impl Iterator<Item = &EngineId> {
    engines.iter().map(|(_, opened)| opened.engine.id())
}

/// Starts an engine for a chat, beside the actor.
fn start(actor: &Running, folder: Folder, wanted: Wanted) {
    let Some(shared) = actor.model.start.as_ref().map(|start| start.shared.clone()) else {
        return;
    };
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let Wanted { wish, asker } = wanted;
        // On the heap: it is more than a thread's stack should hold.
        let engine = Box::pin(launched(wish, &shared)).await.map(Arc::new);
        let started = HasStarted {
            folder,
            engine: engine.clone(),
            asker,
        };
        let is_noted = me.ask_with_timeout(started, NOTED_WITHIN).await.is_ok();
        // An actor that is cut off may never have read of it, and the engine
        // would run with nobody knowing of it.
        if !is_noted && let Ok(opened) = engine {
            tracing::warn!("an engine started that nobody took, so it is stopped");
            stopped(&opened).await;
        }
    }));
}

async fn launched(wish: Wish, shared: &Shared) -> Result<Opened, Problem> {
    let Wish {
        source,
        folder,
        carried,
    } = wish;
    let ready = Ready::of(source, folder, Some(carried), None).await?;
    ready.beside(shared).await.open().await
}

/// Opens a chat in an engine that runs, beside the actor.
fn open(actor: &Running, folder: Folder, opened: Arc<Opened>, wanted: Wanted) {
    let now = actor
        .model
        .start
        .as_ref()
        .map(|start| start.now.subscribe());
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let Wanted { wish, asker } = wanted;
        let came = Box::pin(opened_in(opened, now, wish)).await;
        asker.send(Answer(came)).await;
        me.send(WasAnswered(folder)).await;
    }));
}

async fn opened_in(
    opened: Arc<Opened>,
    now: Option<watch::Receiver<EnginesNow>>,
    wish: Wish,
) -> Result<Came, NotHere> {
    let Wish {
        source, carried, ..
    } = wish;
    let next = Next::of(source, carried.own.clone()).await;
    let listed = opened.engine.listed();
    let opens = opens_here(next.own(), &next.comes, next.effort(), &listed);
    let opens = opens.ok_or(NotHere::NeedsAnotherEngine)?;
    let carried = Carried {
        own: opens.own,
        ..carried
    };
    let chats = opened.engine.chats();
    let chat = chats.open(carried).await.map_err(NotHere::Unopened)?;
    // Somebody may have opened it in another one meanwhile.
    let elsewhere = (chat.engine() != chats.engine())
        .then(|| now?.borrow().of(chat.engine()).cloned())
        .flatten();
    Ok(Came {
        opened: elsewhere.unwrap_or(opened),
        chat,
        joins_again: opens.joins_again,
        gone: opens.gone,
    })
}

/// Stops an engine, beside the actor.
fn stop(actor: &Running, folder: Folder, opened: Arc<Opened>) {
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        stopped(&opened).await;
        me.send(HasStopped(folder)).await;
    }));
}

async fn stopped(opened: &Opened) {
    if let Err(error) = opened.engine.stop().await {
        tracing::warn!(%error, "the engine of a folder did not stop cleanly");
    }
}

/// Looks again as the list of open chats changes, while it has none of an
/// engine that runs.
fn look_as_chats_close(actor: &Running) {
    let Some(start) = &actor.model.start else {
        return;
    };
    let mut chats = start.shared.chats().watch();
    let running = start.now.subscribe();
    let stopping = actor.model.stopping.clone();
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        loop {
            let used = with_chats(&chats.borrow_and_update());
            if ids(&running.borrow().engines).any(|id| !used.contains(id)) {
                me.send(Look).await;
            }
            tokio::select! {
                biased;
                () = stopping.cancelled() => break,
                more = chats.changed() => if more.is_err() { break },
            }
        }
    }));
}

/// Looks again when an engine has nothing to do with its kept questions any
/// more.
fn look_as_it_is_asked(actor: &Running, opened: &Opened) {
    let Some(mut evals) = opened.engine.evals() else {
        return;
    };
    let stopping = actor.model.stopping.clone();
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        loop {
            let is_held = holds(&evals.feed.latest().stage);
            if !is_held {
                me.send(Look).await;
            }
            let more = tokio::select! {
                biased;
                () = stopping.cancelled() => false,
                more = evals.feed.changed() => more,
            };
            if !more {
                break;
            }
        }
    }));
}
