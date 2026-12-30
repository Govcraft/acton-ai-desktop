//! What decides which chats are open in an engine.
//!
//! [`OpenChats`] is the one owner of the list. A chat is opened, brought to
//! the front and closed by a message to it, and what it knows is published
//! as an [`OpenNow`]. Opening and closing take their time, so they are done
//! beside the actor, which hears what came of them. So one chat can be opened
//! while another is still being saved.
//!
//! A chat that cannot go on, because its actors failed too often, is noticed
//! here. It stays in the list as [failed](Stands::Failed), its session is
//! closed, and it can be opened again from the store like any other.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use acton_reactive::prelude::*;
use runtime::sync::{CancellationToken, watch};

use super::{Chat, Ground, OpenId};
use crate::engine::Carried;
use crate::library::{ChatId, Listed, NotOpened, OpenChat, Shelf};

/// How long a chat may take to open before whoever asked is told so. The
/// store may have to start first.
const OPENS_WITHIN: Duration = Duration::from_secs(60);

/// How long the chats may take to close. Each of them has a bound of its
/// own for every step, so this is only reached when something hangs.
const CLOSES_WITHIN: Duration = Duration::from_secs(15);

/// How a chat in the list stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// It is open.
    Open,
    /// It is being closed.
    Leaving,
    /// Its actors failed too often, and nobody answers in it any more. Open
    /// it again to go on.
    Failed,
}

/// One chat in the list.
#[derive(Clone, Debug)]
pub struct OpenOne {
    /// The chat.
    pub chat: Chat,
    /// How it stands.
    pub stands: Stands,
}

/// Which chats are open in an engine.
#[derive(Clone, Debug)]
pub struct OpenNow {
    /// The chats, in the order they were opened.
    pub chats: Vec<OpenOne>,
    /// The one that is in front, or was last.
    pub front: Chat,
}

impl OpenNow {
    /// An engine that has just opened its first chat.
    pub(crate) fn with(front: Chat) -> Self {
        Self {
            chats: vec![OpenOne {
                chat: front.clone(),
                stands: Stands::Open,
            }],
            front,
        }
    }

    /// The chat that was opened as `id`, if it is in the list.
    #[must_use]
    pub fn opened(&self, id: &OpenId) -> Option<&OpenOne> {
        self.chats.iter().find(|one| one.chat.id() == id)
    }

    /// The opening of the saved chat `id`, if it is in the list.
    #[must_use]
    pub fn saved(&self, id: &ChatId) -> Option<&OpenOne> {
        self.chats.iter().find(|one| one.chat.is_of(id))
    }

    fn now_stands(&mut self, id: &OpenId, stands: Stands) {
        for one in &mut self.chats {
            if one.chat.id() == id {
                one.stands = stands;
            }
        }
    }
}

/// A front end's way to the chats of an engine. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Chats {
    actor: SupervisedChild,
    now: watch::Receiver<OpenNow>,
}

impl Chats {
    pub(crate) const fn new(actor: SupervisedChild, now: watch::Receiver<OpenNow>) -> Self {
        Self { actor, now }
    }

    /// Which chats are open, now and each time that changes.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<OpenNow> {
        self.now.clone()
    }

    /// The chat that is in front, or was last.
    #[must_use]
    pub fn front(&self) -> Chat {
        self.now.borrow().front.clone()
    }

    /// Opens a chat beside those that are open: a new one, or one that is
    /// carried over. A saved one that is open already is given as it is. It
    /// is in front once it is [shown](Self::show).
    ///
    /// # Errors
    ///
    /// Says why it could not be opened. Nothing of it is left running then,
    /// and the others go on.
    pub async fn open(&self, carried: Carried) -> Result<Chat, Unopened> {
        self.want(Wanted::Carried(Box::new(carried))).await
    }

    /// The same for a chat in the list of saved ones, which goes on as the
    /// store has it. One that is just closing here is opened once it has
    /// closed, and one that failed takes the place it had.
    ///
    /// # Errors
    ///
    /// Says why it could not be opened, as [`open`](Self::open) does.
    pub async fn open_saved(&self, shelf: &Shelf, listed: &Listed) -> Result<Chat, Unopened> {
        self.want(Wanted::Saved(shelf.clone(), Box::new(listed.clone())))
            .await
    }

    async fn want(&self, wanted: Wanted) -> Result<Chat, Unopened> {
        let answer = self.ask(wanted, OPENS_WITHIN).await;
        answer.map_err(Unopened::Failed)?.chat
    }

    /// Brings a chat to the front. Gives whether it is there: one that is
    /// not open cannot be.
    pub async fn show(&self, id: &OpenId) -> bool {
        let shown = self.ask(Show(id.clone()), CLOSES_WITHIN).await;
        shown.is_ok_and(|shown| shown.is_in_front)
    }

    /// Closes a chat, and returns once it has let go of everything. One that
    /// failed goes from the list.
    pub async fn leave(&self, id: &OpenId) {
        if let Err(why) = self.ask(Leave(Some(id.clone())), CLOSES_WITHIN).await {
            tracing::warn!(%why, "it is not known whether a chat closed");
        }
    }

    /// Closes all of them, side by side. None is opened any more.
    ///
    /// `workspace` is the root of their actors, for closing them all the same
    /// where the actor that knows of them does not run any more.
    pub(crate) async fn leave_all(&self, workspace: &ActorHandle) {
        if let Err(why) = self.ask(Leave(None), CLOSES_WITHIN).await {
            tracing::warn!(%why, "the chats are closed without the actor that opened them");
            close_all(&self.now, workspace).await;
        }
    }

    async fn ask<Asked: Request>(
        &self,
        asked: Asked,
        limit: Duration,
    ) -> Result<Asked::Response, Arc<str>> {
        let actor = self.actor.clone().wait_running().await;
        let actor = actor.map_err(|error| error.to_string())?;
        let answer = actor.ask_with_timeout(asked, limit).await;
        Ok(answer.map_err(|error| error.to_string())?)
    }
}

/// Closes the chats in the list, side by side, without the actor.
pub(crate) async fn close_all(now: &watch::Receiver<OpenNow>, workspace: &ActorHandle) {
    let open = now.borrow().chats.clone();
    let closing = open.iter().map(|one| one.chat.close(workspace));
    futures::future::join_all(closing).await;
}

/// Why a chat was not opened.
#[derive(Clone, Debug)]
pub enum Unopened {
    /// The store does not give it.
    Store(NotOpened),
    /// The engine could not start it, for the reason given.
    Failed(Arc<str>),
}

/// Open this chat.
#[acton_message]
enum Wanted {
    /// One that is new, or as somebody else had it.
    Carried(Box<Carried>),
    /// One as the store has it.
    Saved(Shelf, Box<Listed>),
}

impl Wanted {
    /// Which saved chat it is.
    fn id(&self) -> Option<&ChatId> {
        match self {
            Self::Carried(carried) => carried.saved.as_ref().map(OpenChat::id),
            Self::Saved(_, listed) => Some(&listed.id),
        }
    }

    /// Opens it on `ground`.
    async fn open_on(self, ground: &Ground) -> Result<Chat, Unopened> {
        let carried = match self {
            Self::Carried(carried) => *carried,
            Self::Saved(shelf, listed) => {
                let reopened = shelf.open(&listed).await;
                Carried::from(reopened.map_err(Unopened::Store)?)
            }
        };
        let chat = ground.open(carried).await;
        chat.map_err(|error| Unopened::Failed(Arc::from(format!("{error:#}"))))
    }
}

/// What came of it.
#[acton_message]
struct IsOpen {
    chat: Result<Chat, Unopened>,
}

impl Request for Wanted {
    type Response = IsOpen;
}

/// Bring this chat to the front.
#[acton_message]
struct Show(OpenId);

/// Whether it is there.
#[acton_message]
struct Shown {
    is_in_front: bool,
}

impl Request for Show {
    type Response = Shown;
}

/// Close this chat, or all of them for `None`.
#[acton_message]
struct Leave(Option<OpenId>);

/// They have closed.
#[acton_message]
struct HasLeft;

impl Request for Leave {
    type Response = HasLeft;
}

/// To itself: go on with the chats that are open.
#[acton_message]
struct GoOn;

/// To itself: what came of opening a chat.
#[acton_message]
struct Opened {
    /// Which saved chat was wanted.
    wanted: Option<ChatId>,
    chat: Result<Chat, Unopened>,
    asker: OutboundEnvelope,
}

/// To itself: a chat has let go of everything.
#[acton_message]
struct Closed(OpenId);

/// To itself: a chat cannot go on.
#[acton_message]
struct Ended(OpenId);

/// What the actor works with. It outlives an incarnation.
#[derive(Clone, Debug)]
pub(crate) struct Start {
    pub(crate) ground: Arc<Ground>,
    /// The list. It is kept here, so an actor that is started again goes on
    /// with the chats that are open.
    pub(crate) now: watch::Sender<OpenNow>,
}

/// Owns which chats are open.
#[acton_actor(no_default)]
#[derive(Default)]
pub(crate) struct OpenChats {
    /// Always there: `configure` puts it in before the actor starts.
    start: Option<Start>,
    /// The chats that are being opened, by the saved chat each of them is.
    opening: Vec<Option<ChatId>>,
    /// The chats that are being closed.
    closing: BTreeSet<OpenId>,
    /// Who wants a saved chat that is just being opened or closed.
    waiting: Vec<(Wanted, OutboundEnvelope)>,
    /// Who waits until a chat has closed, or until all of them have.
    leaving: Vec<(Option<OpenId>, OutboundEnvelope)>,
    /// Whether all of them are to close, so that none is opened any more.
    is_over: bool,
    /// Says to the tasks of this incarnation that it is stopping.
    stopping: CancellationToken,
}

/// An actor that is cut off never gets to `before_stop`, and a chat that is
/// opened for nobody would stay taken.
impl Drop for OpenChats {
    fn drop(&mut self) {
        self.stopping.cancel();
    }
}

type Running = ManagedActor<Started, OpenChats>;

/// Sets up the actor. The supervisor calls this for every incarnation.
pub(crate) fn configure(chats: &mut ManagedActor<Idle, OpenChats>, start: &Start) {
    chats.model.start = Some(start.clone());
    chats
        .mutate_on::<GoOn>(|actor, _| {
            go_on(actor);
            Reply::ready()
        })
        .mutate_on::<Wanted>(|actor, ctx| {
            let mut answers = Answers::default();
            open(actor, ctx.message(), ctx.reply_envelope(), &mut answers);
            Reply::pending(answers.send())
        })
        .mutate_on::<Opened>(|actor, ctx| {
            let answers = has_opened(actor, ctx.message().clone());
            Reply::pending(answers.send())
        })
        .mutate_on::<Show>(|actor, ctx| {
            let is_in_front = show(actor, &ctx.message().0);
            let asker = ctx.reply_envelope();
            Reply::pending(async move { asker.send(Shown { is_in_front }).await })
        })
        .mutate_on::<Leave>(|actor, ctx| {
            let Leave(which) = ctx.message().clone();
            leave(actor, which.as_ref());
            actor.model.leaving.push((which, ctx.reply_envelope()));
            let mut answers = Answers::default();
            answer_who_waits(actor, &mut answers);
            Reply::pending(answers.send())
        })
        .mutate_on::<Closed>(|actor, ctx| {
            let Closed(id) = ctx.message();
            actor.model.closing.remove(id);
            // A chat that failed stays in the list for the person to see.
            change(actor, |now| {
                now.chats
                    .retain(|one| one.chat.id() != id || one.stands == Stands::Failed);
            });
            let mut answers = Answers::default();
            answer_who_waits(actor, &mut answers);
            Reply::pending(answers.send())
        })
        .mutate_on_sync::<Ended>(|actor, ctx| {
            let Ended(id) = ctx.message();
            let ended = in_list(actor, |now| now.opened(id).cloned());
            // One that was closed ended with that.
            if let Some(one) = ended.filter(|one| one.stands == Stands::Open) {
                tracing::error!(chat = %id, "a chat cannot go on: its actors ended by themselves");
                change(actor, |now| now.now_stands(id, Stands::Failed));
                // Its session may still be there. It saves what it can and
                // lets go of the chat.
                close(actor, one.chat);
            }
        });
    chats.after_start(|actor| {
        let me = actor.handle().clone();
        Reply::pending(async move { me.send(GoOn).await })
    });
    chats.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
}

/// Answers that are due.
#[derive(Default)]
#[must_use]
struct Answers {
    opened: Vec<(OutboundEnvelope, IsOpen)>,
    left: Vec<OutboundEnvelope>,
}

impl Answers {
    async fn send(self) {
        for (asker, answer) in self.opened {
            asker.send(answer).await;
        }
        for asker in self.left {
            asker.send(HasLeft).await;
        }
    }
}

/// Reads the list.
fn in_list<Read>(actor: &Running, read: impl FnOnce(&OpenNow) -> Option<Read>) -> Option<Read> {
    let start = actor.model.start.as_ref()?;
    read(&start.now.borrow())
}

/// Changes the list and publishes it.
fn change(actor: &Running, change: impl FnOnce(&mut OpenNow)) {
    if let Some(start) = &actor.model.start {
        start.now.send_modify(change);
    }
}

/// Goes on where the last incarnation was cut off: with the chats that are
/// open, and with those it was closing.
fn go_on(actor: &mut Running) {
    for one in in_list(actor, |now| Some(now.chats.clone())).unwrap_or_default() {
        match one.stands {
            Stands::Open => watch_over(actor, &one.chat),
            Stands::Leaving | Stands::Failed => close(actor, one.chat),
        }
    }
}

/// Hears of it when a chat cannot go on: when what a front end talks to is
/// not started again any more, or all of the chat's actors have ended. Any
/// other of them that is given up on leaves a chat that can be used.
fn watch_over(actor: &Running, chat: &Chat) {
    let id = chat.id().clone();
    let (mut actors, mut front) = (chat.actors.clone(), chat.front());
    let stopping = actor.model.stopping.clone();
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let ended = async {
            // An error means that whatever starts it again has ended too.
            tokio::select! {
                _ = actors.wait_for(|status| status.state().is_terminal()) => {}
                _ = front.wait_for(|status| status.state().is_terminal()) => {}
            }
        };
        tokio::select! {
            biased;
            () = stopping.cancelled() => {}
            () = ended => me.send(Ended(id)).await,
        }
    }));
}

/// Opens a chat, or gives the one that is open already. One that is just
/// being opened or closed is waited for.
fn open(actor: &mut Running, wanted: &Wanted, asker: OutboundEnvelope, answers: &mut Answers) {
    let Some(start) = actor.model.start.clone().filter(|_| !actor.model.is_over) else {
        let chat = Err(over());
        answers.opened.push((asker, IsOpen { chat }));
        return;
    };
    let id = wanted.id().cloned();
    let there = id
        .as_ref()
        .and_then(|id| start.now.borrow().saved(id).cloned());
    let is_open = there.as_ref().filter(|one| one.stands == Stands::Open);
    if let Some(one) = is_open {
        let chat = Ok(one.chat.clone());
        answers.opened.push((asker, IsOpen { chat }));
        return;
    }
    let closes = there.is_some_and(|one| actor.model.closing.contains(one.chat.id()));
    if closes || (id.is_some() && actor.model.opening.contains(&id)) {
        actor.model.waiting.push((wanted.clone(), asker));
        return;
    }
    actor.model.opening.push(id.clone());
    let wanted = wanted.clone();
    let stopping = actor.model.stopping.clone();
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        // On the heap: it is more than a thread's stack should hold for each
        // chat.
        let chat = Box::pin(wanted.open_on(&start.ground)).await;
        if stopping.is_cancelled() {
            // Nobody hears of it any more.
            if let Ok(chat) = chat {
                chat.close(&start.ground.workspace).await;
            }
            return;
        }
        me.send(Opened {
            wanted: id,
            chat,
            asker,
        })
        .await;
    }));
}

/// Why nothing is opened any more.
fn over() -> Unopened {
    Unopened::Failed(Arc::from("the chats are being closed"))
}

/// Puts a chat that has opened in the list.
fn has_opened(actor: &mut Running, opened: Opened) -> Answers {
    let Opened {
        wanted,
        chat,
        asker,
    } = opened;
    let opening = &mut actor.model.opening;
    if let Some(at) = opening.iter().position(|one| *one == wanted) {
        opening.swap_remove(at);
    }
    let chat = chat.and_then(|chat| {
        if actor.model.is_over {
            close(actor, chat);
            return Err(over());
        }
        change(actor, |now| {
            // It takes the place of the one that failed.
            now.chats
                .retain(|one| !wanted.as_ref().is_some_and(|id| one.chat.is_of(id)));
            now.chats.push(OpenOne {
                chat: chat.clone(),
                stands: Stands::Open,
            });
        });
        watch_over(actor, &chat);
        Ok(chat)
    });
    let mut answers = Answers {
        opened: vec![(asker, IsOpen { chat })],
        ..Answers::default()
    };
    answer_who_waits(actor, &mut answers);
    answers
}

/// Brings an open chat to the front. Gives whether it is there.
fn show(actor: &Running, id: &OpenId) -> bool {
    let chat = in_list(actor, |now| {
        let one = now.opened(id)?;
        (one.stands == Stands::Open).then(|| one.chat.clone())
    });
    let Some(chat) = chat else {
        return false;
    };
    change(actor, |now| now.front = chat);
    true
}

/// Closes a chat, or all of them.
fn leave(actor: &mut Running, which: Option<&OpenId>) {
    actor.model.is_over |= which.is_none();
    let leaves = in_list(actor, |now| {
        let mut chats = now.chats.clone();
        chats.retain(|one| which.is_none_or(|id| one.chat.id() == id));
        Some(chats)
    });
    for one in leaves.unwrap_or_default() {
        let (id, closes) = (one.chat.id().clone(), one.stands != Stands::Leaving);
        change(actor, |now| now.now_stands(&id, Stands::Leaving));
        if closes {
            close(actor, one.chat);
        }
    }
}

/// Closes a chat beside the actor, unless that is being done. Each step of
/// it ends by itself.
fn close(actor: &mut Running, chat: Chat) {
    let id = chat.id().clone();
    let (Some(start), true) = (
        actor.model.start.clone(),
        actor.model.closing.insert(id.clone()),
    ) else {
        return;
    };
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        chat.close(&start.ground.workspace).await;
        me.send(Closed(id)).await;
    }));
}

/// Answers those who waited for a chat that has now closed or opened.
fn answer_who_waits(actor: &mut Running, answers: &mut Answers) {
    for (wanted, asker) in std::mem::take(&mut actor.model.waiting) {
        open(actor, &wanted, asker, answers);
    }
    let model = &mut actor.model;
    let nothing_left = model.opening.is_empty() && model.closing.is_empty();
    let closing = &model.closing;
    let gone = model.leaving.extract_if(.., |(which, _)| match which {
        Some(id) => !closing.contains(id),
        None => nothing_left,
    });
    answers.left.extend(gone.map(|(_, asker)| asker));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Engine, Model};
    use crate::library::{self, LibraryBridge, Place};
    use crate::scripted::Pace;

    /// Long enough for any machine, short enough to fail a hung test.
    const PATIENCE: Duration = Duration::from_secs(20);

    /// An engine on the built-in model with one saved chat beside its first.
    async fn engine(library: &LibraryBridge) -> anyhow::Result<(Engine, OpenChat, Chat)> {
        let (engine, _) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;
        let saved = library.shelf.new_chat(None);
        let chat = opened(&engine.chats(), &saved).await?;
        Ok((engine, saved, chat))
    }

    async fn opened(chats: &Chats, saved: &OpenChat) -> anyhow::Result<Chat> {
        let carried = Carried {
            saved: Some(saved.clone()),
            ..Carried::default()
        };
        let opened = chats.open(carried).await;
        opened.map_err(|why| anyhow::anyhow!("a chat did not open: {why:?}"))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_that_is_started_again_goes_on_with_the_chats() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let place = Place::File(folder.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        let (engine, saved, chat) = engine(&library).await?;
        let chats = engine.chats();
        let mut now = chats.watch();

        let mut actor = chats.actor.clone();
        let next = actor.status().generation().next();
        actor.wait_running().await?.stop().await?;
        tokio::time::timeout(PATIENCE, actor.wait_generation(next)).await??;

        // It knows of both, so the saved one is not opened a second time.
        assert_eq!(now.borrow().chats.len(), 2);
        assert_eq!(opened(&chats, &saved).await?.id(), chat.id());
        // And it hears of one that ends from here on.
        chat.actors.current().expect("it runs").stop().await?;
        let failed = now.wait_for(|now| {
            now.opened(chat.id())
                .is_some_and(|one| one.stands == Stands::Failed)
        });
        tokio::time::timeout(PATIENCE, failed).await??;

        engine.shutdown().await?;
        closing.close().await;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_chats_are_let_go_of_without_it() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let place = Place::File(folder.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        let (gone, saved, _) = engine(&library).await?;

        // It is ended each time it is started again, until nobody does.
        let mut actor = gone.chats().actor;
        while let Ok(running) = tokio::time::timeout(PATIENCE, actor.wait_running()).await? {
            running.stop().await?;
        }
        gone.shutdown().await?;

        // Another engine can have the chat.
        let (engine, _) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;
        let chat = opened(&engine.chats(), &saved).await?;
        assert_eq!(chat.saved_as(), Some(saved.id()));
        engine.shutdown().await?;
        closing.close().await;
        Ok(())
    }
}
