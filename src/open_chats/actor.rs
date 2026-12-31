//! What decides which chats are open.
//!
//! [`OpenChats`] is the one owner of the list. Engines that run side by side,
//! each for a folder of its own, have one list between them, and each chat in
//! it is open in one of them ([`Chat::engine`]). A chat is opened, brought to
//! the front and closed by a message to it, and what it knows is published
//! as an [`OpenNow`]. Opening and closing take their time, so they are done
//! beside the actor, which hears what came of them. So one chat can be opened
//! while another is still being saved.
//!
//! A chat that cannot go on, because its session or its actors failed too
//! often, is noticed here, whether the person is in it or not. It stays in
//! the list as [failed](Stands::Failed), its session is closed, and it can
//! be opened again from the store like any other.
//!
//! A chat the person turns away from is [let go of](Chats::let_go). It goes
//! on [without them](Stands::Behind) and closes once its work is done. What
//! they have not seen of it by then is kept as [`Done`], until they open it
//! again. One task looks after each chat that was let go of. It also takes
//! that back when the person returns, so the two are never told to the
//! session in the wrong order.
//!
//! What came of [running a turn again](crate::checks::runs) is only in the
//! chat that asked for it. One whose runs ended with nobody there to look
//! stays open for as long as that is so.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::again::follow::Batch;
use acton_ai::attention::{Presence, Standing, WorkEnd};
use acton_ai::session::row::RowId;
use acton_ai::session::sessions::Session;
use acton_ai::session::view::Leaving;
use acton_ai::types::{ConversationId, TurnId};
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::sync::{CancellationToken, watch};

use super::{Chat, EngineId, Ground, OpenId, child, cuts_something_short};
use crate::calling::{Here, ended_since};
use crate::chat::{ChatView, NotTaken, Returned};
use crate::engine::Carried;
use crate::library::{ChatId, Listed, NotOpened, OpenChat, Shelf, left_waiting};
use crate::opening;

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
    /// It was let go of. It goes on without the person, and closes by itself
    /// once its work is done.
    Behind,
    /// It is being closed.
    Leaving,
    /// Its session or its actors failed too often, and nobody answers in it
    /// any more. Open it again to go on.
    Failed,
}

/// One chat in the list.
#[derive(Clone, Debug)]
pub struct OpenOne {
    /// The chat.
    pub chat: Chat,
    /// How it stands.
    pub stands: Stands,
    /// How its work stands, for a mark beside its name.
    pub standing: Standing,
    /// Whether its turn waits until other requests have ended. See
    /// [`waits_for_room`](Self::waits_for_room).
    for_room: bool,
    /// How the turns stand that are run again beside it. `None` when there
    /// are none, or the person is in the chat.
    pub runs: Option<Runs>,
    /// What the person had seen of what the chat gave back to them when it
    /// was last let go of.
    pub seen: Seen,
    /// Where the chat was when it was let go of. `None` while it is not.
    left_at: Option<LeftAt>,
}

impl OpenOne {
    const fn with(chat: Chat) -> Self {
        Self {
            chat,
            stands: Stands::Open,
            standing: Standing::Quiet,
            for_room: false,
            runs: None,
            seen: Seen {
                returned: 0,
                not_taken: 0,
                runs: None,
                beside: Vec::new(),
            },
            left_at: None,
        }
    }

    /// How it stands for somebody who looks at a list. What a chat that
    /// failed was at does not go on.
    #[must_use]
    pub fn shows(&self) -> Standing {
        match self.stands {
            Stands::Failed => Standing::Failed,
            Stands::Open | Stands::Behind | Stands::Leaving => with_runs(self.standing, self.runs),
        }
    }

    /// Whether its work stands still until other requests have ended, of
    /// this chat or of others, because together they could cross a cap. It
    /// goes on by itself.
    #[must_use]
    pub fn waits_for_room(&self) -> bool {
        self.for_room && self.shows() == Standing::Working
    }

    /// What would go if it stopped now. `None` when that is nothing.
    #[must_use]
    pub fn at_stake(&self) -> Option<AtStake> {
        let leaving = self.chat.at_work();
        (self.runs.is_some() || leaving.is_some()).then(|| AtStake {
            leaving: leaving.unwrap_or_default(),
            runs: self.runs,
        })
    }

    /// Whether messages wait in it that were not sent.
    fn has_waiting(&self) -> bool {
        let shown = self.chat.bridge.feed.published().borrow();
        !shown.queue.waiting().is_empty()
    }

    /// What the person has not seen of a chat that has closed. `None` when
    /// it is nothing, and for one that nobody let go of.
    fn done(&self) -> Option<Done> {
        let LeftAt { row } = self.left_at.as_ref()?;
        let id = self.chat.saved_as()?.clone();
        let ended = ended_since(&self.chat.session().view().rows, row.as_ref());
        let shown = self.chat.bridge.feed.published().borrow();
        Done::of(id, ended, &shown, &self.seen)
    }
}

/// How the runs of a turn stand that the person was not there to see the end
/// of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runs {
    /// They are being made.
    Out,
    /// They are over, and nobody has looked at what they came to.
    Over,
}

impl Runs {
    /// How the runs in `batch` stand while nobody has looked.
    #[must_use]
    pub const fn of(batch: &Batch) -> Self {
        if batch.is_out() {
            Self::Out
        } else {
            Self::Over
        }
    }
}

/// What would go if a chat stopped: what it is at would end before its time,
/// and the runs of a turn are kept nowhere.
#[derive(Clone, Debug, Default)]
pub struct AtStake {
    /// What its session is at.
    pub leaving: Leaving,
    /// How the turns stand that are run again beside it.
    pub runs: Option<Runs>,
}

impl AtStake {
    /// Whether something still goes on in the chat.
    #[must_use]
    pub fn is_at_work(&self) -> bool {
        self.runs == Some(Runs::Out) || cuts_something_short(&self.leaving)
    }
}

/// How a chat shows whose session stands as `standing`, with what is run
/// again beside it.
const fn with_runs(standing: Standing, runs: Option<Runs>) -> Standing {
    match (standing, runs) {
        (Standing::Quiet | Standing::Finished, Some(Runs::Out)) => Standing::Working,
        (Standing::Quiet, Some(Runs::Over)) => Standing::Finished,
        (standing, _) => standing,
    }
}

/// How much a front end has shown of what a chat gave back to the person,
/// and has said once in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// How many of the messages in [`ChatView::returned`].
    pub returned: usize,
    /// Which choice was the last that was [not taken](NotTaken::nth).
    pub not_taken: usize,
    /// The turn whose runs they have not seen the end of, or not taken note
    /// of it.
    pub runs: Option<TurnId>,
    /// The other chats of which the person was told here that they work in
    /// the same folder.
    pub beside: Vec<ConversationId>,
}

/// The last row of a chat when it was let go of, if it had any.
#[derive(Clone, Debug)]
struct LeftAt {
    row: Option<RowId>,
}

/// What came of a chat that went on without the person and has closed. It
/// is kept until they open the chat again, and that one takes over what it
/// gave back.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    /// The saved chat.
    pub id: ChatId,
    /// How its work ended. `None` when none ended after the person left, or
    /// they had stopped it themselves.
    pub ended: Option<WorkEnd>,
    /// The messages it did not take, which nobody was there to be told of.
    pub returned: Arc<[Returned]>,
    /// The same of the last model or effort the person had picked.
    pub not_taken: Option<NotTaken>,
}

impl Done {
    /// What `shown` has beyond what was `seen`. `None` when there is nothing
    /// to say.
    fn of(id: ChatId, ended: Option<WorkEnd>, shown: &ChatView, seen: &Seen) -> Option<Self> {
        let ended = ended.filter(|ended| *ended != WorkEnd::Stopped);
        let returned: Arc<[Returned]> =
            shown.returned.iter().skip(seen.returned).cloned().collect();
        let not_taken = shown.not_taken.clone();
        let not_taken = not_taken.filter(|last| last.nth > seen.not_taken);
        let is_news = ended.is_some() || !returned.is_empty() || not_taken.is_some();
        is_news.then_some(Self {
            id,
            ended,
            returned,
            not_taken,
        })
    }
}

/// Which chats are open.
#[derive(Clone, Debug, Default)]
pub struct OpenNow {
    /// The chats, in the order they were opened, whichever engine they are
    /// open in.
    pub chats: Vec<OpenOne>,
    /// The one that is in front, or was last. It may have closed since. See
    /// [`in_front`](Self::in_front).
    front: Option<OpenId>,
    /// The chat of each engine that is in front, or was last while one of
    /// that engine was.
    last: BTreeMap<EngineId, Chat>,
    /// What the person has not seen of the chats that closed without them.
    pub done: Vec<Done>,
    /// Whether messages waited in a chat as it closed.
    waited: HashMap<ChatId, bool>,
}

impl OpenNow {
    /// The chat the person is in. `None` once it was let go of or cannot go
    /// on: nothing is to be sent to it any more.
    #[must_use]
    pub fn in_front(&self) -> Option<&Chat> {
        let one = self.opened(self.front.as_ref()?)?;
        (one.stands == Stands::Open).then_some(&one.chat)
    }

    /// What came of the saved chat `id` when it closed without the person.
    #[must_use]
    pub fn done(&self, id: &ChatId) -> Option<&Done> {
        self.done.iter().find(|done| done.id == *id)
    }

    /// Whether messages wait in the saved chat `id` that were not sent, or
    /// did as it closed. `None` when it has not been open here, so that only
    /// what is kept on the disk says so.
    #[must_use]
    pub fn has_waiting(&self, id: &ChatId) -> Option<bool> {
        let open = self.saved(id).map(OpenOne::has_waiting);
        open.or_else(|| self.waited.get(id).copied())
    }

    /// The chat that was opened as `id`, if it is in the list.
    #[must_use]
    pub fn opened(&self, id: &OpenId) -> Option<&OpenOne> {
        self.chats.iter().find(|one| one.chat.id() == id)
    }

    /// The chat whose session holds `conversation`, if it is in the list.
    #[must_use]
    pub fn holding(&self, conversation: &ConversationId) -> Option<&OpenOne> {
        let mut chats = self.chats.iter();
        chats.find(|one| one.chat.session().conversation() == conversation)
    }

    /// The opening of the saved chat `id`, if it is in the list.
    #[must_use]
    pub fn saved(&self, id: &ChatId) -> Option<&OpenOne> {
        self.chats.iter().find(|one| one.chat.is_of(id))
    }

    /// How each saved chat besides `front` stands, for the marks in a list.
    /// One that has closed is in it for as long as the person has not seen
    /// how it ended.
    #[must_use]
    pub fn others_stand(&self, front: &OpenId) -> HashMap<ChatId, Standing> {
        let done = self.done.iter().filter_map(|done| {
            let standing = match done.ended? {
                WorkEnd::Finished => Standing::Finished,
                WorkEnd::Failed => Standing::Failed,
                _ => return None,
            };
            Some((done.id.clone(), standing))
        });
        let open = self.chats.iter().filter(|one| one.chat.id() != front);
        let open = open.filter_map(|one| Some((one.chat.saved_as()?.clone(), one.shows())));
        done.chain(open).collect()
    }

    /// The chats besides `front` that would lose something if every engine
    /// stopped now, each with what that is.
    #[must_use]
    pub fn at_stake_beside(&self, front: &OpenId) -> Vec<(&OpenOne, AtStake)> {
        let others = self.chats.iter().filter(|one| one.chat.id() != front);
        others
            .filter(|one| one.stands != Stands::Failed)
            .filter_map(|one| Some((one, one.at_stake()?)))
            .collect()
    }

    /// Takes on what came of chats before this list was there, but for those
    /// that are known here.
    fn take_on(&mut self, done: Vec<Done>) {
        for done in done {
            if self.saved(&done.id).is_none() && self.done(&done.id).is_none() {
                self.done.push(done);
            }
        }
    }

    /// Brings `chat` to the front.
    fn show(&mut self, chat: Chat) {
        self.front = Some(chat.id().clone());
        self.last.insert(chat.engine().clone(), chat);
    }

    fn now_stands(&mut self, id: &OpenId, stands: Stands) {
        if let Some(one) = self.one(id) {
            one.stands = stands;
        }
    }

    fn one(&mut self, id: &OpenId) -> Option<&mut OpenOne> {
        self.chats.iter_mut().find(|one| one.chat.id() == id)
    }
}

/// The way to the one list of the chats that are open. Cheap to clone.
#[derive(Clone, Debug)]
pub(crate) struct OpenList {
    actor: SupervisedChild,
    now: watch::Receiver<OpenNow>,
    person: Here,
}

impl OpenList {
    /// Starts a list with no chat in it, whose owner is under `workspace`.
    ///
    /// # Errors
    ///
    /// Fails if the actor that owns it cannot start.
    pub(crate) async fn start(
        runtime: &ActorRuntime,
        workspace: &SupervisorHandle,
    ) -> anyhow::Result<Self> {
        let (published, now) = watch::channel(OpenNow::default());
        let person = Here::default();
        let start = Start {
            now: published,
            person: person.clone(),
        };
        let actor = workspace
            .supervise_with::<OpenChats, _>(
                runtime,
                child("open-chats", workspace, runtime)?,
                move |actor| configure(actor, &start),
            )
            .await
            .context("the list of the open chats did not start")?;
        Ok(Self { actor, now, person })
    }

    /// Opens the first chat of an engine and brings it to the front. With
    /// `for_now` what answers in it only stands in for the model it is to
    /// have.
    ///
    /// # Errors
    ///
    /// Fails if the chat does not open, or is open in another engine already.
    /// Nothing of it is left running here then.
    pub(crate) async fn begin(
        &self,
        ground: Arc<Ground>,
        carried: Carried,
        for_now: bool,
    ) -> anyhow::Result<Chats> {
        let what = What::Carried {
            carried: Box::new(carried),
            for_now,
        };
        let first = match self.want(&ground, what).await {
            Ok(chat) if *chat.engine() == ground.id => Ok(chat),
            Ok(_) => Err(anyhow::anyhow!("the chat is open in another engine")),
            Err(why) => Err(anyhow::anyhow!("{why}")),
        };
        let first = match first {
            Ok(first) => first,
            Err(why) => {
                // It may still open, when it only took too long.
                self.leave_all(&ground.id).await;
                return Err(why);
            }
        };
        // One that failed at once is not in front, and says so in the list.
        self.show(first.id()).await;
        Ok(Chats {
            list: self.clone(),
            ground,
            first,
        })
    }

    async fn want(&self, ground: &Arc<Ground>, what: What) -> Result<Chat, Unopened> {
        let ground = Arc::clone(ground);
        let answer = self.ask(Wanted { ground, what }, OPENS_WITHIN).await;
        answer.map_err(Unopened::Failed)?.chat
    }

    /// Which chats are open, now and each time that changes.
    pub(crate) fn watch(&self) -> watch::Receiver<OpenNow> {
        self.now.clone()
    }

    /// Closes all chats of an engine, also when the actor that knows of them
    /// does not run any more. None is opened in it from then on.
    async fn leave_all(&self, engine: &EngineId) {
        let all = Leave(Which::AllOf(engine.clone()));
        if let Err(why) = self.ask(all, CLOSES_WITHIN).await {
            tracing::warn!(%why, "the chats are closed without the actor that opened them");
            let mut open = self.now.borrow().chats.clone();
            open.retain(|one| one.chat.engine() == engine);
            futures::future::join_all(open.iter().map(|one| one.chat.close())).await;
        }
    }

    async fn show(&self, id: &OpenId) -> bool {
        let shown = self.ask(Show(id.clone()), CLOSES_WITHIN).await;
        shown.is_ok_and(|shown| shown.is_in_front)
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

/// A front end's way to the chats of an engine. Cheap to clone.
///
/// Engines that run side by side have one list, so what is read here tells
/// of the chats of all of them. What is opened here is opened in this one.
#[derive(Clone, Debug)]
pub struct Chats {
    list: OpenList,
    /// What the chats of this engine stand on.
    ground: Arc<Ground>,
    /// The chat this engine was started with.
    first: Chat,
}

impl Chats {
    /// Which engine this is.
    #[must_use]
    pub fn engine(&self) -> &EngineId {
        &self.ground.id
    }

    /// Where a front end says whether the person is there. Each chat is told
    /// what that means for it: they are at the one in front, and elsewhere
    /// for the others.
    #[must_use]
    pub fn person(&self) -> Here {
        self.list.person.clone()
    }

    /// Which chats are open, now and each time that changes.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<OpenNow> {
        self.list.watch()
    }

    /// The chat of this engine that is in front, or was last while one of
    /// them was.
    #[must_use]
    pub fn front(&self) -> Chat {
        let now = self.list.now.borrow();
        now.last.get(self.engine()).unwrap_or(&self.first).clone()
    }

    /// Opens a chat beside those that are open: a new one, or one that is
    /// carried over. A saved one that is open already is given as it is, also
    /// when it was [let go of](Self::let_go), and goes on with the person. It
    /// is in front once it is [shown](Self::show).
    ///
    /// # Errors
    ///
    /// Says why it could not be opened. Nothing of it is left running then,
    /// and the others go on.
    pub async fn open(&self, carried: Carried) -> Result<Chat, Unopened> {
        let what = What::Carried {
            carried: Box::new(carried),
            for_now: false,
        };
        self.list.want(&self.ground, what).await
    }

    /// The same for a chat in the list of saved ones, which goes on as the
    /// store has it. One that is just closing here is opened once it has
    /// closed, and one that failed takes the place it had.
    ///
    /// # Errors
    ///
    /// Says why it could not be opened, as [`open`](Self::open) does.
    pub async fn open_saved(&self, shelf: &Shelf, listed: &Listed) -> Result<Chat, Unopened> {
        let what = What::Saved(shelf.clone(), Box::new(listed.clone()));
        self.list.want(&self.ground, what).await
    }

    /// Brings a chat to the front. Gives whether it is there: one that is
    /// not open cannot be. One that was let go of and has not closed yet goes
    /// on with the person.
    pub async fn show(&self, id: &OpenId) -> bool {
        self.list.show(id).await
    }

    /// Lets a chat go on without the person, who has `seen` so much of what
    /// it gave back to them. Nothing in it is stopped. Once its work is done
    /// it closes by itself, but never over a question that waits for them or
    /// over something that could not be saved.
    ///
    /// Everything they did in it before this still reaches it.
    pub async fn let_go(&self, id: &OpenId, seen: Seen) {
        let id = id.clone();
        if let Err(why) = self.list.ask(LetGo { id, seen }, CLOSES_WITHIN).await {
            tracing::warn!(%why, "a chat was not let go of, and stays open");
        }
    }

    /// Takes on what is still to be told of chats that closed before this list
    /// was there, as [`OpenNow::done`] of the last one had it. What is known
    /// of a chat here already stands.
    pub async fn remember(&self, done: Vec<Done>) {
        if let Err(why) = self.list.ask(Remember(done), CLOSES_WITHIN).await {
            tracing::warn!(%why, "how the chats before this engine ended is not told");
        }
    }

    /// Closes a chat, and returns once it has let go of everything. One that
    /// failed goes from the list.
    pub async fn leave(&self, id: &OpenId) {
        if let Err(why) = self
            .list
            .ask(Leave(Which::One(id.clone())), CLOSES_WITHIN)
            .await
        {
            tracing::warn!(%why, "it is not known whether a chat closed");
        }
    }

    /// Closes all chats of this engine, side by side. None is opened in it any
    /// more. Those of other engines go on.
    ///
    /// They are closed all the same where the actor that knows of them does
    /// not run any more.
    pub(crate) async fn leave_all(&self) {
        self.list.leave_all(self.engine()).await;
    }
}

/// Why a chat was not opened.
#[derive(Clone, Debug)]
pub enum Unopened {
    /// The store does not give it.
    Store(NotOpened),
    /// The engine could not start it, for the reason given.
    Failed(Arc<str>),
}

impl fmt::Display for Unopened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(why) => write!(f, "the store does not give it: {why:?}"),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

/// Open this chat, on this ground.
#[acton_message]
struct Wanted {
    ground: Arc<Ground>,
    what: What,
}

/// What is to be opened.
#[derive(Clone, Debug)]
enum What {
    /// One that is new, or as somebody else had it.
    Carried {
        carried: Box<Carried>,
        /// Whether what answers in it only stands in for its own model.
        for_now: bool,
    },
    /// One as the store has it.
    Saved(Shelf, Box<Listed>),
}

impl Wanted {
    /// Which saved chat it is.
    fn id(&self) -> Option<&ChatId> {
        match &self.what {
            What::Carried { carried, .. } => carried.saved.as_ref().map(OpenChat::id),
            What::Saved(_, listed) => Some(&listed.id),
        }
    }

    /// Opens it, with what the person has not seen of it, and with what is
    /// [left waiting](left_waiting) of the one that `failed`.
    async fn open(self, done: Option<Done>, failed: Option<Chat>) -> Result<Chat, Unopened> {
        let (mut carried, for_now) = match self.what {
            What::Carried { carried, for_now } => (*carried, for_now),
            What::Saved(shelf, listed) => {
                let reopened = shelf.open(&listed).await;
                let reopened = reopened.map_err(Unopened::Store)?;
                (Carried::from(reopened), false)
            }
        };
        if let Some(done) = done {
            carried.returned = done.returned;
            carried.not_taken = done.not_taken;
        }
        if let Some(failed) = failed.filter(|_| carried.queue.is_empty()) {
            carried.queue = left_waiting(&carried.said, &failed.session().view());
        }
        let chat = self.ground.open(carried, for_now).await;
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

/// Let this chat go on without the person.
#[acton_message]
struct LetGo {
    id: OpenId,
    seen: Seen,
}

/// It does, if it was open.
#[acton_message]
struct IsLetGo;

impl Request for LetGo {
    type Response = IsLetGo;
}

/// Tell this of chats that closed before it was there.
#[acton_message]
struct Remember(Vec<Done>);

/// It is in the list.
#[acton_message]
struct IsRemembered;

impl Request for Remember {
    type Response = IsRemembered;
}

/// To itself: what came of a chat that was let go of.
#[acton_message]
struct CameOfIt {
    id: OpenId,
    /// Whether it stays open, because the person came back in time. One that
    /// does not has closed, or is about to.
    stays: bool,
}

/// To itself: the work of a chat stands differently.
#[acton_message]
struct WorkStands {
    id: OpenId,
    standing: Standing,
    /// Whether it waits until other requests have ended.
    for_room: bool,
}

/// To itself: how the runs of a `turn` stand in a chat that was let go of.
#[acton_message]
struct RunsStand {
    id: OpenId,
    turn: TurnId,
    runs: Runs,
}

/// Close these chats.
#[acton_message]
struct Leave(Which);

/// Which chats are meant.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Which {
    /// This one.
    One(OpenId),
    /// Every one that is open in this engine, which opens none any more.
    AllOf(EngineId),
}

impl Which {
    /// Whether `chat` is one of them.
    fn has(&self, chat: &Chat) -> bool {
        match self {
            Self::One(id) => chat.id() == id,
            Self::AllOf(engine) => chat.engine() == engine,
        }
    }
}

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
    /// What was wanted.
    opening: Opening,
    chat: Result<Chat, Unopened>,
    asker: OutboundEnvelope,
}

/// The chat is in the list, or was closed.
#[acton_message]
struct IsListed;

impl Request for Opened {
    type Response = IsListed;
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
    /// The list. It is kept here, so an actor that is started again goes on
    /// with the chats that are open.
    pub(crate) now: watch::Sender<OpenNow>,
    /// Whether the person is there, as a front end last said.
    pub(crate) person: Here,
}

/// A chat that is being opened.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Opening {
    /// Which saved chat it is.
    saved: Option<ChatId>,
    /// The engine it is opened in.
    engine: EngineId,
}

/// What somebody wants with a chat that is on its way, and who.
#[derive(Clone, Debug)]
enum Wants {
    /// To have it open.
    Open(Wanted, OutboundEnvelope),
    /// To have it in front.
    Shown(OpenId, OutboundEnvelope),
}

/// Owns which chats are open.
#[acton_actor(no_default)]
#[derive(Default)]
pub(crate) struct OpenChats {
    /// Always there: `configure` puts it in before the actor starts.
    start: Option<Start>,
    /// The chats that are being opened.
    opening: Vec<Opening>,
    /// The chats that are being closed, each with its engine.
    closing: BTreeMap<OpenId, EngineId>,
    /// The chats that were let go of, each with what says to its task that
    /// the person has come back.
    behind: BTreeMap<OpenId, CancellationToken>,
    /// Who wants a chat that is just being opened, closed or called back.
    waiting: Vec<Wants>,
    /// Who waits until a chat has closed, or until all of an engine have.
    leaving: Vec<(Which, OutboundEnvelope)>,
    /// The engines that stop, so that no chat is opened in them any more.
    over: BTreeSet<EngineId>,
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
            let told = ctx.reply_envelope();
            Reply::pending(async move {
                told.send(IsListed).await;
                answers.send().await;
            })
        })
        .mutate_on::<Show>(|actor, ctx| {
            let mut answers = Answers::default();
            let Show(id) = ctx.message().clone();
            show(actor, id, ctx.reply_envelope(), &mut answers);
            Reply::pending(answers.send())
        })
        .mutate_on::<LetGo>(|actor, ctx| {
            let LetGo { id, seen } = ctx.message();
            let_go(actor, id, seen.clone());
            let asker = ctx.reply_envelope();
            Reply::pending(async move { asker.send(IsLetGo).await })
        })
        .mutate_on::<Remember>(|actor, ctx| {
            let Remember(done) = ctx.message().clone();
            change(actor, |now| now.take_on(done));
            let asker = ctx.reply_envelope();
            Reply::pending(async move { asker.send(IsRemembered).await })
        })
        .mutate_on::<CameOfIt>(|actor, ctx| {
            let CameOfIt { id, stays } = ctx.message();
            came_of_it(actor, id, *stays);
            let mut answers = Answers::default();
            answer_who_waits(actor, &mut answers);
            Reply::pending(answers.send())
        })
        .mutate_on_sync::<RunsStand>(|actor, ctx| {
            let RunsStand { id, turn, runs } = ctx.message().clone();
            change(actor, |now| {
                let one = now.one(&id).filter(|one| one.stands == Stands::Behind);
                if let Some(one) = one {
                    one.runs = Some(runs);
                    one.seen.runs = Some(turn);
                }
            });
        })
        .mutate_on_sync::<WorkStands>(|actor, ctx| {
            let WorkStands {
                id,
                standing,
                for_room,
            } = ctx.message();
            if let Some(start) = &actor.model.start {
                start.now.send_if_modified(|now| {
                    let Some(one) = now.one(id) else {
                        return false;
                    };
                    let before = (one.standing, one.for_room);
                    (one.standing, one.for_room) = (*standing, *for_room);
                    before != (*standing, *for_room)
                });
            }
        })
        .mutate_on::<Leave>(|actor, ctx| {
            let Leave(which) = ctx.message().clone();
            leave(actor, &which);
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
                let last = now
                    .opened(id)
                    .and_then(|one| Some((one.chat.saved_as()?.clone(), one.has_waiting())));
                now.waited.extend(last);
                if let Some(done) = now.opened(id).and_then(OpenOne::done) {
                    now.done.retain(|before| before.id != done.id);
                    now.done.push(done);
                }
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
            let goes_on = |one: &OpenOne| matches!(one.stands, Stands::Open | Stands::Behind);
            if let Some(one) = ended.filter(goes_on) {
                tracing::error!(chat = %id, "a chat cannot go on: what runs it ended by itself");
                change(actor, |now| now.now_stands(id, Stands::Failed));
                if let Some(returned) = actor.model.behind.remove(id) {
                    // Nothing is left for its task to wait for.
                    returned.cancel();
                }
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
    shown: Vec<(OutboundEnvelope, Shown)>,
    left: Vec<OutboundEnvelope>,
}

impl Answers {
    async fn send(self) {
        for (asker, answer) in self.opened {
            asker.send(answer).await;
        }
        for (asker, answer) in self.shown {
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
    tell_where_the_person_is(actor);
    for one in in_list(actor, |now| Some(now.chats.clone())).unwrap_or_default() {
        match one.stands {
            Stands::Open => watch_over(actor, &one.chat),
            Stands::Behind => {
                watch_over(actor, &one.chat);
                look_after(actor, one.chat);
            }
            Stands::Leaving | Stands::Failed => close(actor, one.chat),
        }
    }
}

/// Tells each chat whether the person is there, as that and the list change.
fn tell_where_the_person_is(actor: &Running) {
    let Some(start) = actor.model.start.clone() else {
        return;
    };
    let stopping = actor.model.stopping.clone();
    drop(actor.handle().tracker().spawn(async move {
        let (mut person, mut now) = (start.person.listen(), start.now.subscribe());
        loop {
            let presence = *person.borrow_and_update();
            {
                let now = now.borrow_and_update();
                let front = now.in_front().map(Chat::id);
                for one in &now.chats {
                    let is_in_front = front == Some(one.chat.id());
                    one.chat.calls.here.is(seen_from(is_in_front, presence));
                }
            }
            // Neither ends before this does: `start` has the other ends.
            tokio::select! {
                () = stopping.cancelled() => break,
                _ = person.changed() => {}
                _ = now.changed() => {}
            }
        }
    }));
}

/// Where a person whose `presence` a front end told is for one chat.
fn seen_from(is_in_front: bool, presence: Presence) -> Presence {
    match presence {
        Presence::Here if !is_in_front => Presence::Elsewhere,
        presence => presence,
    }
}

/// Hears of it when a chat cannot go on: when its session or what a front
/// end talks to is not started again any more, or all of the chat's actors
/// have ended. Any other of them that is given up on leaves a chat that can
/// be used.
fn watch_over(actor: &Running, chat: &Chat) {
    let id = chat.id().clone();
    let of_its_session = its_session_gave_up(chat.standing());
    let (mut actors, mut front) = (chat.actors.clone(), chat.front());
    tell_how_it_stands(actor, chat);
    let stopping = actor.model.stopping.clone();
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let ended = async {
            // An error means that whatever starts it again has ended too.
            tokio::select! {
                _ = actors.wait_for(|status| status.state().is_terminal()) => {}
                _ = front.wait_for(|status| status.state().is_terminal()) => {}
                () = of_its_session => {}
            }
        };
        tokio::select! {
            biased;
            () = stopping.cancelled() => {}
            () = ended => me.send(Ended(id)).await,
        }
    }));
}

/// Waits until the session a chat has failed too often to go on, whichever
/// one that is by then: a chat that went back has another. Never ends for one
/// that closes.
async fn its_session_gave_up(mut chat: watch::Receiver<opening::Standing>) {
    loop {
        let (nth, session) = {
            let open = &chat.borrow_and_update().open;
            (open.nth, open.session.clone())
        };
        if session.gave_up().await {
            return;
        }
        if chat.wait_for(|now| now.open.nth != nth).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Whether the chat drawn on `shown` waits until other requests have ended.
/// One that nobody draws any more waits for none, whatever was drawn last.
fn waits_for_room(shown: &mut watch::Receiver<ChatView>) -> bool {
    let view = shown.borrow_and_update().waits_for_room();
    view && shown.has_changed().is_ok()
}

/// Hears of it when the work of a chat stands differently.
fn tell_how_it_stands(actor: &Running, chat: &Chat) {
    let id = chat.id().clone();
    let mut feed = chat.calls().feed;
    let mut shown = chat.bridge.feed.published().clone();
    let stopping = actor.model.stopping.clone();
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let mut told = None;
        let mut is_drawn = true;
        loop {
            let for_room = waits_for_room(&mut shown);
            let now = (feed.latest().standing, for_room);
            if told != Some(now) {
                told = Some(now);
                let (id, standing) = (id.clone(), now.0);
                me.send(WorkStands {
                    id,
                    standing,
                    for_room,
                })
                .await;
            }
            let more = tokio::select! {
                biased;
                () = stopping.cancelled() => false,
                more = feed.changed() => more,
                // Its work may still come to an end once nobody draws it any
                // more, and that is to be told too.
                more = shown.changed(), if is_drawn => {
                    is_drawn = more.is_ok();
                    true
                }
            };
            if !more {
                break;
            }
        }
    }));
}

/// Lets an open chat go on without the person.
fn let_go(actor: &mut Running, id: &OpenId, seen: Seen) {
    let chat = in_list(actor, |now| {
        let one = now.opened(id)?;
        (one.stands == Stands::Open).then(|| one.chat.clone())
    });
    let Some(chat) = chat else {
        return;
    };
    let row = chat.session().view().rows.last().map(|row| row.id.clone());
    change(actor, |now| {
        if let Some(one) = now.one(id) {
            one.stands = Stands::Behind;
            one.seen = seen;
            one.left_at = Some(LeftAt { row });
        }
    });
    look_after(actor, chat);
}

/// Has a chat that was let go of close once its work is done, unless the
/// person comes back before that.
fn look_after(actor: &mut Running, chat: Chat) {
    let returned = CancellationToken::new();
    let unseen = in_list(actor, |now| now.opened(chat.id())?.seen.runs.clone());
    let behind = &mut actor.model.behind;
    behind.insert(chat.id().clone(), returned.clone());
    let stopping = actor.model.stopping.clone();
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let stays = tokio::select! {
            biased;
            // The next incarnation starts over.
            () = stopping.cancelled() => return,
            stays = stays_open(&me, &chat, unseen, &returned) => stays,
        };
        let id = chat.id().clone();
        me.send(CameOfIt { id, stays }).await;
    }));
}

/// Lets `chat` close once its work is done. Gives `false` when it does, and
/// `true` when the person `returned` before that. They have not seen the end
/// of the runs of the turn `unseen`. How those stand is told to `me`.
async fn stays_open(
    me: &ActorHandle,
    chat: &Chat,
    unseen: Option<TurnId>,
    returned: &CancellationToken,
) -> bool {
    let all_there = async {
        chat.has_heard().await;
        // Their last word may have started some.
        let again = chat.runs_again();
        let is_out = again.is_some();
        let turn = again.or(unseen);
        let tell = |runs| {
            let turn = turn.clone();
            async move {
                if let (Some(turn), Some(runs)) = (turn, runs) {
                    let id = chat.id().clone();
                    me.send(RunsStand { id, turn, runs }).await;
                }
            }
        };
        let runs = turn.as_ref().and_then(|turn| chat.runs_of(turn));
        tell(if is_out { Some(Runs::Out) } else { runs }).await;
        let session = chat.all_there().await;
        let runs = turn.as_ref().and_then(|turn| chat.runs_of(turn));
        tell(runs).await;
        (session, runs.is_some())
    };
    let (session, has_runs) = tokio::select! {
        biased;
        // It was not told anything yet. What they did last is in what the
        // chat shows before they see it again.
        () = returned.cancelled() => {
            chat.has_heard().await;
            return true;
        }
        there = all_there => there,
    };
    if has_runs {
        // Nobody else has what they came to.
        returned.cancelled().await;
        return true;
    }
    tokio::select! {
        biased;
        () = returned.cancelled() => {}
        () = closes_when_done(&session) => return false,
    }
    session.stay_open().await
}

/// Tells a session to close once its work is done, and waits until it has.
/// Never ends for one that cannot go on. The chat's [watch](watch_over) hears
/// of that.
async fn closes_when_done(session: &Session) {
    if let Some(why) = session.close_when_done().await {
        tracing::debug!(?why, "a chat goes on without the person");
    }
    if session.gave_up().await {
        std::future::pending::<()>().await;
    }
}

/// Takes in what came of a chat that was let go of. Whoever wants it is
/// answered after this, or once it has closed.
fn came_of_it(actor: &mut Running, id: &OpenId, stays: bool) {
    actor.model.behind.remove(id);
    // It may have failed or been closed meanwhile.
    let one = in_list(actor, |now| now.opened(id).cloned());
    let Some(one) = one.filter(|one| one.stands == Stands::Behind) else {
        return;
    };
    if stays {
        change(actor, |now| {
            if let Some(one) = now.one(id) {
                one.stands = Stands::Open;
                one.left_at = None;
                one.runs = None;
            }
        });
    } else {
        // Its actors end with this, and that is no failure.
        change(actor, |now| now.now_stands(id, Stands::Leaving));
        close(actor, one.chat);
    }
}

/// Opens a chat, or gives the one that is open already. One that is just
/// being opened or closed is waited for, and one that was let go of is
/// called back.
fn open(actor: &mut Running, wanted: &Wanted, asker: OutboundEnvelope, answers: &mut Answers) {
    let engine = &wanted.ground.id;
    let is_over = actor.model.over.contains(engine);
    let Some(start) = actor.model.start.clone().filter(|_| !is_over) else {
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
    let is_on_its_way = there.as_ref().is_some_and(|one| is_on_its_way(actor, one));
    let mut opening = actor.model.opening.iter();
    if is_on_its_way || (id.is_some() && opening.any(|one| one.saved == id)) {
        actor.model.waiting.push(Wants::Open(wanted.clone(), asker));
        return;
    }
    let done = id
        .as_ref()
        .and_then(|id| start.now.borrow().done(id).cloned());
    let failed = there.filter(|one| one.stands == Stands::Failed);
    let failed = failed.map(|one| one.chat);
    let opening = Opening {
        saved: id,
        engine: engine.clone(),
    };
    actor.model.opening.push(opening.clone());
    let wanted = wanted.clone();
    let stopping = actor.model.stopping.clone();
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        // On the heap: it is more than a thread's stack should hold for each
        // chat.
        let chat = Box::pin(wanted.open(done, failed)).await;
        if stopping.is_cancelled() {
            // Nobody hears of it any more.
            if let Ok(chat) = chat {
                chat.close().await;
            }
            return;
        }
        let opened = Opened {
            opening,
            chat,
            asker,
        };
        hand_over(&me, &start, opened).await;
    }));
}

/// Tells the actor `me` what came of opening a chat. The chat is closed if
/// nobody takes it: an actor that is cut off may never have read of it, and
/// the chat would run with nobody knowing of it and keep the store's claim.
async fn hand_over(me: &ActorHandle, start: &Start, opened: Opened) {
    let chat = opened.chat.clone().ok();
    let is_listed = me.ask_with_timeout(opened, OPENS_WITHIN).await.is_ok();
    if let Some(chat) = chat.filter(|_| !is_listed)
        && start.now.borrow().opened(chat.id()).is_none()
    {
        tracing::warn!(chat = %chat.id(), "a chat opened that nobody took, so it is closed");
        chat.close().await;
    }
}

/// Whether somebody who wants this chat has to wait: it closes, or it was let
/// go of and is called back now.
fn is_on_its_way(actor: &Running, one: &OpenOne) -> bool {
    let id = one.chat.id();
    if actor.model.closing.contains_key(id) {
        return true;
    }
    if let Some(returned) = actor.model.behind.get(id) {
        returned.cancel();
    }
    one.stands == Stands::Behind
}

/// Why nothing is opened any more.
fn over() -> Unopened {
    Unopened::Failed(Arc::from("the chats are being closed"))
}

/// Puts a chat that has opened in the list.
fn has_opened(actor: &mut Running, opened: Opened) -> Answers {
    let Opened {
        opening,
        chat,
        asker,
    } = opened;
    let on_their_way = &mut actor.model.opening;
    if let Some(at) = on_their_way.iter().position(|one| *one == opening) {
        on_their_way.swap_remove(at);
    }
    let wanted = opening.saved;
    let chat = chat.and_then(|chat| {
        if actor.model.over.contains(chat.engine()) {
            close(actor, chat);
            return Err(over());
        }
        change(actor, |now| {
            // It takes the place of the one that failed.
            now.chats
                .retain(|one| !wanted.as_ref().is_some_and(|id| one.chat.is_of(id)));
            now.chats.push(OpenOne::with(chat.clone()));
            // It has taken over what the person has not seen of it.
            now.done
                .retain(|done| wanted.as_ref().is_none_or(|id| done.id != *id));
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

/// Brings an open chat to the front, and answers whether it is there. One
/// that was let go of is called back.
fn show(actor: &mut Running, id: OpenId, asker: OutboundEnvelope, answers: &mut Answers) {
    let one = in_list(actor, |now| now.opened(&id).cloned());
    if one.as_ref().is_some_and(|one| is_on_its_way(actor, one)) {
        actor.model.waiting.push(Wants::Shown(id, asker));
        return;
    }
    let open = one.filter(|one| one.stands == Stands::Open);
    let is_in_front = open.is_some();
    if let Some(one) = open {
        change(actor, |now| now.show(one.chat));
    }
    answers.shown.push((asker, Shown { is_in_front }));
}

/// Closes a chat, or all of an engine.
fn leave(actor: &mut Running, which: &Which) {
    if let Which::AllOf(engine) = which {
        actor.model.over.insert(engine.clone());
        change(actor, |now| drop(now.last.remove(engine)));
    }
    let leaves = in_list(actor, |now| {
        let mut chats = now.chats.clone();
        chats.retain(|one| which.has(&one.chat));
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
    let engine = chat.engine().clone();
    if actor.model.closing.insert(id.clone(), engine).is_some() {
        return;
    }
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        chat.close().await;
        me.send(Closed(id)).await;
    }));
}

/// Answers those who waited for a chat that has now closed, opened or come
/// back.
fn answer_who_waits(actor: &mut Running, answers: &mut Answers) {
    for wants in std::mem::take(&mut actor.model.waiting) {
        match wants {
            Wants::Open(wanted, asker) => open(actor, &wanted, asker, answers),
            Wants::Shown(id, asker) => show(actor, id, asker, answers),
        }
    }
    let model = &mut actor.model;
    let (opening, closing) = (&model.opening, &model.closing);
    let gone = model.leaving.extract_if(.., |(which, _)| match which {
        Which::One(id) => !closing.contains_key(id),
        Which::AllOf(engine) => {
            let opens = opening.iter().any(|one| one.engine == *engine);
            !opens && !closing.values().any(|one| one == engine)
        }
    });
    answers.left.extend(gone.map(|(_, asker)| asker));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{Intent, LiveView, Step};
    use crate::engine::{Engine, Model};
    use crate::library::{self, LibraryBridge, Place};
    use crate::scripted::Pace;
    use acton_ai::config::conversation::NotChosen;

    /// Long enough for any machine, short enough to fail a hung test.
    const PATIENCE: Duration = Duration::from_secs(60);

    /// An engine on the built-in model with one saved chat beside its first.
    async fn engine(library: &LibraryBridge) -> anyhow::Result<(Engine, OpenChat, Chat)> {
        let (engine, _) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;
        let saved = library.shelf.new_chat(None);
        let chat = opened(&engine.chats(), &saved).await?;
        Ok((engine, saved, chat))
    }

    fn saved_as(saved: &OpenChat) -> Carried {
        Carried {
            saved: Some(saved.clone()),
            ..Carried::default()
        }
    }

    async fn opened(chats: &Chats, saved: &OpenChat) -> anyhow::Result<Chat> {
        let opened = chats.open(saved_as(saved)).await;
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

        let mut actor = chats.list.actor.clone();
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
    async fn an_engine_does_not_begin_with_a_chat_of_another() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let place = Place::File(folder.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        let (engine, saved, chat) = engine(&library).await?;
        let chats = engine.chats();
        assert!(chats.show(chat.id()).await);

        let other = Arc::new(crate::open_chats::tests::ground().await?);
        let ai = other.ai.clone();
        let begun = chats
            .list
            .begin(Arc::clone(&other), saved_as(&saved), false);
        assert!(begun.await.is_err());
        // Nor with any after that: it is not to go on.
        let late = chats.list.begin(other, Carried::default(), false).await;
        assert!(late.is_err());

        // The chat goes on where it is, and the person is still in it.
        let now = chats.watch().borrow().clone();
        assert_eq!(now.chats.len(), 2);
        assert_eq!(now.in_front().map(Chat::id), Some(chat.id()));

        ai.shutdown().await?;
        engine.shutdown().await?;
        closing.close().await;
        Ok(())
    }

    /// Waits until the list is as `wanted`.
    async fn until(
        chats: &Chats,
        wanted: impl FnMut(&OpenNow) -> bool + Send,
    ) -> anyhow::Result<OpenNow> {
        let mut now = chats.watch();
        let now = tokio::time::timeout(PATIENCE, now.wait_for(wanted)).await??;
        Ok(now.clone())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_that_is_started_again_still_closes_what_was_let_go_of() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let place = Place::File(folder.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        // A model that never comes to an answer.
        let stuck = Pace {
            first: Duration::from_secs(600),
            between: Duration::ZERO,
        };
        let (engine, _) = Engine::launch(Model::Scripted(stuck)).await?;
        let chats = engine.chats();
        let saved = library.shelf.new_chat(None);
        let chat = opened(&chats, &saved).await?;
        let intents = chat.bridge().intents;
        intents.send(Intent::Submit {
            text: "one".to_owned(),
        });
        chats.let_go(chat.id(), Seen::default()).await;
        let works = |now: &OpenNow| {
            now.opened(chat.id()).is_some_and(|one| {
                one.stands == Stands::Behind && one.standing == Standing::Working
            })
        };
        until(&chats, works).await?;

        let mut actor = chats.list.actor.clone();
        let next = actor.status().generation().next();
        actor.wait_running().await?.stop().await?;
        tokio::time::timeout(PATIENCE, actor.wait_generation(next)).await??;

        // The person can still come back to it, and leave it again.
        assert!(chats.show(chat.id()).await);
        assert_eq!(opened(&chats, &saved).await?.id(), chat.id());
        chats.let_go(chat.id(), Seen::default()).await;
        assert!(works(&chats.watch().borrow()));
        intents.send(Intent::Stop);
        let now = until(&chats, |now| now.opened(chat.id()).is_none()).await?;
        // They stopped it themselves, so there is nothing to tell.
        assert_eq!(now.done, []);
        assert!(now.in_front().is_none(), "the chat in front has closed");

        engine.shutdown().await?;
        closing.close().await;
        Ok(())
    }

    #[test]
    fn a_chat_that_nobody_draws_any_more_waits_for_no_room() {
        let view = ChatView {
            live: Some(LiveView {
                step: Step::WaitingForRoom,
                proposal: None,
                ..crate::calling::tests::asking()
            }),
            ..ChatView::default()
        };
        let (draws, mut shown) = watch::channel(ChatView::default());
        assert!(!waits_for_room(&mut shown));
        draws.send_replace(view);
        assert!(waits_for_room(&mut shown));
        // It has closed, with that as the last thing that was drawn.
        drop(draws);
        assert!(!waits_for_room(&mut shown));
    }

    #[test]
    fn runs_are_work_and_are_done_once_somebody_should_look() {
        let out = |standing| with_runs(standing, Some(Runs::Out));
        assert_eq!(out(Standing::Quiet), Standing::Working);
        assert_eq!(out(Standing::Finished), Standing::Working);
        assert_eq!(out(Standing::NeedsAnswer), Standing::NeedsAnswer);
        assert_eq!(out(Standing::Failed), Standing::Failed);
        let over = |standing| with_runs(standing, Some(Runs::Over));
        assert_eq!(over(Standing::Quiet), Standing::Finished);
        assert_eq!(over(Standing::Working), Standing::Working);
        assert_eq!(with_runs(Standing::Quiet, None), Standing::Quiet);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_that_opens_for_an_actor_that_is_gone_is_closed() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let place = Place::File(folder.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        let ground = crate::open_chats::tests::ground().await?;
        let start = Start {
            now: watch::Sender::new(OpenNow::default()),
            person: Here::default(),
        };
        // One that stops with the message still in its mailbox reads as
        // little of it as this one.
        let gone = ground
            .ai
            .runtime()
            .clone()
            .new_actor::<OpenChats>()
            .start()
            .await;
        gone.stop().await?;

        let saved = library.shelf.new_chat(None);
        let chat = ground.open(saved_as(&saved), false).await?;
        let told = Opened {
            opening: Opening {
                saved: Some(saved.id().clone()),
                engine: ground.id.clone(),
            },
            chat: Ok(chat.clone()),
            asker: OutboundEnvelope::new(gone.reply_address(), CancellationToken::new()),
        };
        tokio::time::timeout(PATIENCE, hand_over(&gone, &start, told)).await?;

        assert!(chat.session().handle().is_none(), "it has closed");
        assert!(start.now.borrow().opened(chat.id()).is_none());
        // So it can be opened again.
        let again = ground.open(saved_as(&saved), false).await?;
        assert!(again.session().handle().is_some());
        again.close().await;
        ground.ai.clone().shutdown().await?;
        closing.close().await;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_came_of_a_chat_is_told_in_the_next_engine_too() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let place = Place::File(folder.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        let (engine, open, _) = engine(&library).await?;
        let chats = engine.chats();
        let ended = |id: &ChatId, ended| Done {
            id: id.clone(),
            ended: Some(ended),
            returned: Arc::default(),
            not_taken: None,
        };
        let other = ChatId::new();
        let failed = ended(&other, WorkEnd::Failed);
        chats
            .remember(vec![failed.clone(), ended(open.id(), WorkEnd::Finished)])
            .await;
        // The one that is open here is told of by itself.
        assert_eq!(chats.watch().borrow().done, std::slice::from_ref(&failed));
        chats.remember(vec![ended(&other, WorkEnd::Finished)]).await;
        assert_eq!(chats.watch().borrow().done, [failed]);

        engine.shutdown().await?;
        closing.close().await;
        Ok(())
    }

    #[test]
    fn only_what_nobody_was_told_is_kept_of_a_chat_that_closed() {
        let id = ChatId::new();
        let returned = |text: &str| Returned {
            id: crate::chat::EntryId::new(),
            text: Arc::from(text),
            pictures: Vec::new(),
            why: crate::chat::NotSent::Closed,
        };
        let shown = ChatView {
            returned: [returned("seen"), returned("not seen")].into(),
            not_taken: Some(NotTaken {
                nth: 2,
                why: Arc::new(NotChosen::NoAnswer),
                pick: None,
            }),
            ..ChatView::default()
        };
        let done = |ended, returned, not_taken| {
            let seen = Seen {
                returned,
                not_taken,
                runs: None,
                ..Seen::default()
            };
            Done::of(id.clone(), ended, &shown, &seen)
        };
        assert_eq!(done(None, 2, 2), None);
        assert_eq!(done(Some(WorkEnd::Stopped), 2, 2), None);
        let failed = done(Some(WorkEnd::Failed), 2, 2).expect("it failed");
        assert_eq!(failed.ended, Some(WorkEnd::Failed));
        assert!(failed.returned.is_empty() && failed.not_taken.is_none());
        let news = done(Some(WorkEnd::Stopped), 1, 1).expect("two things were not told");
        assert_eq!(news.ended, None);
        assert_eq!(news.returned[..], shown.returned[1..]);
        assert_eq!(news.not_taken, shown.not_taken);
    }

    #[test]
    fn the_person_is_at_one_chat_only() {
        use Presence::{Away, Elsewhere, Here, Unknown};
        for (told, in_front, behind) in [
            (Here, Here, Elsewhere),
            (Elsewhere, Elsewhere, Elsewhere),
            (Away, Away, Away),
            (Unknown, Unknown, Unknown),
        ] {
            assert_eq!(seen_from(true, told), in_front);
            assert_eq!(seen_from(false, told), behind);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_chats_are_let_go_of_without_it() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let place = Place::File(folder.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        let (gone, saved, _) = engine(&library).await?;

        // It is ended each time it is started again, until nobody does.
        let mut actor = gone.chats().list.actor;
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
