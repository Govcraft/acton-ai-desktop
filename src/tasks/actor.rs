//! The actor that owns what a window shows of the tasks.
//!
//! It has the engine's [`ProjectWork`] of each project that the person
//! opened. What the person asks for goes to that one in a task of the
//! actor's own, and comes back as a message. No handler waits.
//!
//! The projects stay open until the app closes: their agents go on working
//! while the person looks at something else.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::agents::AgentKeeper;
use acton_ai::agreements::{Agreements, Answer};
use acton_ai::config::ActonAIConfig;
use acton_ai::instructions::InstructionFilesConfig;
use acton_ai::memory::{InitMemoryStore, MemoryStore, PersistenceConfig};
use acton_ai::prelude::{ActonAI, ActonAIBuilder};
use acton_ai::projects::FoundProject;
use acton_ai::projects::work::coordinator::{
    AnswerStart, CloseCoordinator, OpenCoordinator, StopAll,
};
use acton_ai::projects::work::{
    AnswerCheck, CheckCommand, CheckTask, EnterProject, FitTask, HandOut, LeaveProject,
    LookAtChecks, LookAtTask, LookAtTasks, OpenTask, ProjectView, ProjectWork, PutOffTasks,
    ReadTaskDiff, SetTaskBudget, Settle, SettleTask, StartTask, StopTask, StopTrials,
    SwapTaskVersions, TaskError, TaskNow, TaskRuns, TaskSaid, TaskStage, TryCheck, WatchTasks,
    WorkConfig, chats_of,
};
use acton_ai::safe_defaults::{SafeStart, WorkFolder};
use acton_ai::types::ChangeId;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{CancellationToken, watch};
use acton_reactive::prelude::*;
use anyhow::Context as _;

use super::chat::TaskChat;
use super::id::OrderId;
use super::state::{COORDINATOR, Differs, Done, NotDone, Order, TasksView};
use super::{Bridge, Places};
use crate::agents;
use crate::diff::Rows;
use crate::instructions;
use crate::models::Offer;
use crate::open_chats::child;
use crate::servers::Named;
use crate::trust::{self, Closed, NoFolder};

/// How long the engine gets to take an order. Opening a task copies the
/// project's files and starts what its setup names, which can take long.
const WITHIN: Duration = Duration::from_secs(600);

/// How long a command gets that the person tries. The engine ends it after the
/// time that the project gives a check, an hour at most.
const TRIED_WITHIN: Duration = Duration::from_secs(70 * 60);

/// How long all agents get to let go when the app closes.
const LEFT_WITHIN: Duration = Duration::from_secs(3);

/// How long a task that nobody looks at has to have nothing to do before it
/// is closed. What the person said last reaches its chat on another way than
/// that they left, so it may still be coming.
const RESTS_FOR: Duration = Duration::from_secs(5);

/// What the person does with the tasks.
#[acton_message]
pub enum Intent {
    /// They are about to see the tasks of this project.
    Show(Box<FoundProject>),
    /// They are about to ask for something in this project, and do not come
    /// to work in it: nothing that broke off goes on for that.
    Prepare(Box<FoundProject>),
    /// They ask for something in the project with this key. What came of it
    /// is in the view under this name ([`TasksView::came_of`]).
    Make(OrderId, Arc<str>, Order),
    /// They stop looking at the chat that this order opened or is to open.
    /// Once nobody looks at a task whose agent has nothing to do, it is
    /// closed after a moment. It opens again when they come back.
    Leave(OrderId),
}

/// What travels from the window to the actor.
#[derive(Debug)]
enum Inbound {
    /// Something the person did.
    Intent(Box<Intent>),
    /// The engine is stopping. Nothing after this is carried.
    Closed,
}

/// The window's end for saying what the person does. Sending never waits.
#[derive(Clone, Debug)]
pub struct Intents(mpsc::UnboundedSender<Inbound>);

impl Intents {
    /// Sends an intent. Returns at once.
    pub fn send(&self, intent: Intent) {
        self.deliver(Inbound::Intent(Box::new(intent)));
    }

    /// Asks for `order` in the project `key`, and returns the name to find
    /// under what came of it.
    pub fn make(&self, key: &Arc<str>, order: Order) -> OrderId {
        let id = OrderId::new();
        self.send(Intent::Make(id.clone(), Arc::clone(key), order));
        id
    }

    fn deliver(&self, inbound: Inbound) {
        // An error means the actors have already stopped, and then there
        // is nobody left to tell.
        let _ = self.0.send(inbound);
    }
}

/// Carries what the person does from the window's queue to the actor,
/// until the queue is closed. It follows the actor across a restart.
async fn carry(mut inlet: mpsc::UnboundedReceiver<Inbound>, tasks: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match tasks.current() {
            Some(tasks) => tasks.send(*intent).await,
            None => tracing::warn!("nobody is there to look after the tasks"),
        }
    }
}

/// The window's end for reading how the tasks stand.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<TasksView>);

impl Feed {
    /// The tasks as they are known now.
    #[must_use]
    pub fn latest(&mut self) -> TasksView {
        self.0.borrow_and_update().clone()
    }

    /// Waits until something has changed since it was last read. Returns
    /// `false` once the actor has stopped for good.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

type Adds = dyn Fn(ActonAIBuilder) -> ActonAIBuilder + Send + Sync;

/// What the tasks are started with. It is what the engines of the chats are
/// started with too, as far as it is not about one folder.
#[derive(Clone)]
pub struct Setup {
    /// What the engines share.
    pub ai: ActonAI,
    /// Where the tasks are kept.
    pub places: Places,
    /// The models and the rules of the setup.
    pub config: ActonAIConfig,
    /// The same, for saying where each model runs.
    pub offers: Vec<Offer>,
    /// The MCP servers of the setup, and where each is.
    pub named: Vec<Named>,
    /// What each task's engine is given that no configuration can say.
    pub adds: Arc<Adds>,
    /// What an agent is told before it is told who it is.
    pub words: String,
    /// What the tools are kept from.
    pub closed: Closed,
    /// The setup file, which the tools can't change.
    pub file: Option<PathBuf>,
    /// Where the agents are.
    pub agents: agents::Places,
    /// Whether agents are given `AGENTS.md` files.
    pub instructions: instructions::Wanted,
}

impl std::fmt::Debug for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Setup")
            .field("places", &self.places)
            .finish_non_exhaustive()
    }
}

/// A project that is open.
#[derive(Clone, Debug)]
struct Work {
    /// The engine's actor for it.
    actor: ActorHandle,
    /// Its folders, as its file last said.
    folders: Vec<PathBuf>,
}

/// What outlives a restart of the actor.
#[derive(Clone, Debug)]
struct Start {
    setup: Arc<Setup>,
    /// The projects that are open.
    works: watch::Sender<HashMap<Arc<str>, Work>>,
    /// Where the window reads it all from.
    feed: watch::Sender<TasksView>,
    /// The store of the tasks' chats, once a project was opened.
    store: Arc<tokio::sync::OnceCell<ActorHandle>>,
}

/// The one owner of the tasks, for the windows of every engine. Cheap to
/// clone.
#[derive(Clone, Debug)]
pub(crate) struct Kept {
    intents: Intents,
    start: Start,
}

impl Kept {
    /// Starts the owner under `workspace`.
    pub(crate) async fn start(
        runtime: &ActorRuntime,
        workspace: &SupervisorHandle,
        setup: Setup,
    ) -> anyhow::Result<Self> {
        let sandbox = setup.config.sandbox.as_ref();
        let mut view = TasksView::default();
        view.is_unconfined = sandbox.is_some_and(|sandbox| sandbox.enabled == Some(false));
        let start = Start {
            setup: Arc::new(setup),
            works: watch::Sender::new(HashMap::new()),
            feed: watch::Sender::new(view),
            store: Arc::default(),
        };
        let config = child("tasks", workspace, runtime)?;
        let given = start.clone();
        let owner = workspace
            .supervise_with::<Tasks, _>(runtime, config, move |actor| configure(actor, &given))
            .await
            .context("nobody looks after the tasks")?;
        let (intents, asked) = mpsc::unbounded_channel();
        // Tracked, so it is part of the shutdown.
        drop(workspace.tracker().spawn(carry(asked, owner)));
        let intents = Intents(intents);
        Ok(Self { intents, start })
    }

    /// A window's ends.
    pub(crate) fn bridge(&self) -> Bridge {
        Bridge {
            intents: self.intents.clone(),
            feed: Feed(self.start.feed.subscribe()),
        }
    }

    /// Stops every agent. What they did stays, and they go on when the
    /// person says so. Nothing that a window says is carried any more.
    pub(crate) async fn leave(&self) {
        self.intents.deliver(Inbound::Closed);
        let works: Vec<Work> = self.start.works.borrow().values().cloned().collect();
        let leaving = works.iter().map(async |work| {
            if let Err(error) = work.actor.ask_with_timeout(LeaveProject, LEFT_WITHIN).await {
                tracing::warn!(%error, "a project's agents did not stop in time");
            }
        });
        futures::future::join_all(leaving).await;
    }
}

/// A project was opened, or why it was not.
#[acton_message]
struct Opened {
    key: Arc<str>,
    work: Result<Work, Arc<str>>,
}

/// How the tasks of a project stand.
#[acton_message]
struct Moved {
    key: Arc<str>,
    now: ProjectView,
}

/// To itself: the commands of this project that check work may be others.
#[acton_message]
struct LookAtTheChecks(Arc<str>);

/// The commands that check the work in a project, as its file is now.
#[acton_message]
struct ChecksAre {
    key: Arc<str>,
    look: u64,
    checks: Arc<[CheckCommand]>,
}

/// What came of an order.
#[acton_message]
struct Came {
    id: OrderId,
    came: Result<Done, NotDone>,
}

/// The chat of a task is there to be shown.
#[acton_message]
struct Shows {
    id: OrderId,
    key: Arc<str>,
    number: u32,
    chat: TaskChat,
}

/// A task had nothing to do for a while, unless its `rest` ended before.
#[acton_message]
struct Rested {
    key: Arc<str>,
    number: u32,
    rest: u64,
}

/// A project that is being opened.
#[derive(Clone, Debug, Default)]
struct Opening {
    /// Whether the person comes to work in it.
    enters: bool,
    /// What is asked for in it.
    orders: Vec<(OrderId, Order)>,
}

/// The tasks of the projects that are open.
#[acton_actor]
struct Tasks {
    start: Option<Start>,
    /// The projects that are being opened, and what is asked for in them
    /// until then.
    opening: HashMap<Arc<str>, Opening>,
    /// Which look at the checks of each project is the last.
    checks_looked: HashMap<Arc<str>, u64>,
    /// The chats that are shown, so that one has a single front however
    /// often the person comes back to it.
    chats: HashMap<(Arc<str>, u32), TaskChat>,
    /// The tasks that are looked at, by the order that opened each: two
    /// windows can show one, for a moment also the old window and the new.
    looks: HashMap<OrderId, (Arc<str>, u32)>,
    /// The tasks that have nothing to do and that nobody looks at, each with
    /// the number of its rest.
    resting: HashMap<(Arc<str>, u32), u64>,
    /// How many rests there were.
    rests: u64,
    /// Says to this incarnation's tasks that it is stopping.
    stopping: CancellationToken,
}

impl Drop for Tasks {
    fn drop(&mut self) {
        self.stopping.cancel();
    }
}

type Running = ManagedActor<Started, Tasks>;

/// Sets up the actor: its state and its handlers.
///
/// The supervisor calls this for every incarnation. One that had to be
/// started again has the projects that the last one opened.
fn configure(tasks: &mut ManagedActor<Idle, Tasks>, start: &Start) {
    tasks.model.start = Some(start.clone());

    tasks
        .mutate_on_sync::<Intent>(|actor, ctx| match ctx.message().clone() {
            Intent::Show(project) => show(actor, *project, true),
            Intent::Prepare(project) => show(actor, *project, false),
            Intent::Make(id, key, order) => {
                if let Order::Open { number, .. } = order {
                    let task = (Arc::clone(&key), number);
                    actor.model.resting.remove(&task);
                    actor.model.looks.insert(id.clone(), task);
                }
                make(actor, id, key, order);
            }
            Intent::Leave(id) => {
                if let Some((key, _)) = actor.model.looks.remove(&id) {
                    note_the_rests(actor, &key);
                }
            }
        })
        .mutate_on_sync::<Opened>(|actor, ctx| {
            let Opened { key, work } = ctx.message().clone();
            let opening = actor.model.opening.remove(&key).unwrap_or_default();
            let waiting = opening.orders;
            match work {
                Ok(work) => {
                    let Some(start) = &actor.model.start else {
                        return;
                    };
                    start.works.send_modify(|works| {
                        works.insert(Arc::clone(&key), work);
                    });
                    follow(actor, &key);
                    if opening.enters {
                        enter(actor, &key);
                    }
                    look_at_the_checks(actor, &key);
                    for (id, order) in waiting {
                        make(actor, id, Arc::clone(&key), order);
                    }
                }
                Err(why) => {
                    tracing::warn!(%why, "the tasks of a project are not known");
                    for (id, _) in waiting {
                        has_come(actor, id, Err(NotDone::NotShown(Arc::clone(&why))));
                    }
                }
            }
        })
        .mutate_on_sync::<Moved>(|actor, ctx| {
            let Moved { key, now } = ctx.message().clone();
            // A chat goes with the run it is of.
            actor.model.chats.retain(|(of, number), chat| {
                let runs = runs_of(&now, *number);
                *of != key || runs.is_some_and(|runs| chat.is_of(runs))
            });
            let file = |view: &ProjectView| view.project.as_ref().map(|it| it.shown.clone());
            let says = file(&now);
            let mut is_same = true;
            if let Some(start) = &actor.model.start {
                start.feed.send_modify(|view| {
                    let was = view.projects.insert(Arc::clone(&key), now);
                    is_same = was.is_some_and(|was| file(&was) == says);
                });
            }
            if !is_same {
                look_at_the_checks(actor, &key);
            }
            note_the_rests(actor, &key);
        })
        .mutate_on_sync::<LookAtTheChecks>(|actor, ctx| {
            let LookAtTheChecks(key) = ctx.message().clone();
            look_at_the_checks(actor, &key);
        })
        .mutate_on_sync::<ChecksAre>(|actor, ctx| {
            let ChecksAre { key, look, checks } = ctx.message().clone();
            // One that began later knows better.
            if actor.model.checks_looked.get(&key) != Some(&look) {
                return;
            }
            if let Some(start) = &actor.model.start {
                start.feed.send_if_modified(|view| {
                    let was = view.checks.insert(key, Arc::clone(&checks));
                    was.is_none_or(|was| was != checks)
                });
            }
        })
        .mutate_on_sync::<Rested>(|actor, ctx| {
            let Rested { key, number, rest } = ctx.message().clone();
            let task = (Arc::clone(&key), number);
            if actor.model.resting.get(&task) == Some(&rest)
                && at_rest(actor, &key).contains(&number)
            {
                actor.model.resting.remove(&task);
                close(actor, &key, number);
            }
        })
        .mutate_on_sync::<Came>(|actor, ctx| {
            let Came { id, came } = ctx.message().clone();
            if came.is_err() {
                actor.model.looks.remove(&id);
            }
            has_come(actor, id, came);
        })
        .mutate_on_sync::<Shows>(|actor, ctx| {
            let Shows {
                id,
                key,
                number,
                chat,
            } = ctx.message().clone();
            actor.model.chats.insert((key, number), chat.clone());
            has_come(actor, id, Ok(Done::Open(number, Box::new(chat))));
        });

    tasks.after_start(|actor| {
        // An incarnation before this one may have opened some.
        let works = actor.model.start.as_ref().map(|start| start.works.borrow());
        let keys: Vec<_> = works
            .iter()
            .flat_map(|works| works.keys().cloned())
            .collect();
        drop(works);
        for key in keys {
            follow(actor, &key);
        }
        Reply::ready()
    });
    tasks.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
}

/// The chat of a task or of the coordinator, while it is open.
fn runs_of(project: &ProjectView, number: u32) -> Option<&TaskRuns> {
    if number == COORDINATOR {
        return project.coordinator.as_ref()?.runs.as_ref();
    }
    project.task(number)?.runs.as_ref()
}

fn has_come(actor: &Running, id: OrderId, came: Result<Done, NotDone>) {
    if let Some(start) = &actor.model.start {
        start.feed.send_modify(|view| view.has_come(id, came));
    }
}

fn work_of(actor: &Running, key: &str) -> Option<ActorHandle> {
    let start = actor.model.start.as_ref()?;
    let works = start.works.borrow();
    works.get(key).map(|work| work.actor.clone())
}

/// The folders that the agents of a project work in: the first unless
/// somebody says another.
fn folders_of(project: &FoundProject) -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    project.project.folders_at(&home)
}

/// Opens a project, or has its tasks looked at again: another program may
/// have done something with them.
fn show(actor: &mut Running, project: FoundProject, enters: bool) {
    let key: Arc<str> = Arc::from(project.key.as_str());
    if let Some(work) = work_of(actor, &key) {
        if let Some(start) = &actor.model.start {
            start.works.send_modify(|works| {
                if let Some(work) = works.get_mut(&key) {
                    work.folders = folders_of(&project);
                }
            });
        }
        if enters {
            enter(actor, &key);
        }
        look_at_the_checks(actor, &key);
        drop(actor.handle().tracker().spawn(async move {
            if let Err(error) = work.ask_with_timeout(LookAtTasks, WITHIN).await {
                tracing::warn!(%error, "the tasks are the ones known so far");
            }
        }));
        return;
    }
    if let Some(opening) = actor.model.opening.get_mut(&key) {
        opening.enters |= enters;
        return;
    }
    let Some(start) = actor.model.start.clone() else {
        return;
    };
    let orders = Vec::new();
    let opening = Opening { enters, orders };
    actor.model.opening.insert(Arc::clone(&key), opening);
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let folders = folders_of(&project);
        let first = folders.first().map(PathBuf::as_path);
        let work = open(&start, &project, first).await;
        let work = work.map(|actor| Work { actor, folders });
        let work = work.map_err(|error| Arc::from(format!("{error:#}")));
        me.send(Opened { key, work }).await;
    }));
}

/// Finds out which commands check the work in a project, and about which the
/// person has to be asked.
fn look_at_the_checks(actor: &mut Running, key: &Arc<str>) {
    let Some(work) = work_of(actor, key) else {
        return;
    };
    let last = actor.model.checks_looked.entry(Arc::clone(key));
    let last = last.or_default();
    *last += 1;
    let look = *last;
    let (me, key) = (actor.handle().clone(), Arc::clone(key));
    drop(actor.handle().tracker().spawn(async move {
        let looked = work.ask_with_timeout(LookAtChecks, WITHIN).await;
        match looked.map(|looked| looked.result) {
            Ok(Ok(checks)) => {
                let checks = checks.into();
                me.send(ChecksAre { key, look, checks }).await;
            }
            Ok(Err(why)) => tracing::warn!(%why, "a project's checks are not known"),
            Err(error) => tracing::warn!(%error, "a project's checks are not known"),
        }
    }));
}

/// Says to the engine that the person came to work in a project. Tasks whose
/// program died go on then, where that needs nobody's word.
///
/// They start without an order, so the app's own rule about folders is asked
/// first. Where it refuses one of the project's, each task waits for a press.
fn enter(actor: &Running, key: &Arc<str>) {
    let Some(start) = actor.model.start.clone() else {
        return;
    };
    let Some(Work {
        actor: work,
        folders,
    }) = start.works.borrow().get(key).cloned()
    else {
        return;
    };
    drop(actor.handle().tracker().spawn(async move {
        for folder in folders {
            // The engine has its own word for one that isn't there.
            if let Some(NoFolder::HoldsSignIn | NoFolder::SignInUnasked) =
                refused(&start, folder).await
            {
                return;
            }
        }
        if let Err(error) = work.ask_with_timeout(EnterProject, WITHIN).await {
            tracing::warn!(%error, "no task goes on by itself");
        }
    }));
}

/// Has the engine open a project.
async fn open(
    start: &Start,
    project: &FoundProject,
    folder: Option<&Path>,
) -> anyhow::Result<ActorHandle> {
    let Setup {
        ai,
        places,
        config,
        words,
        closed,
        file,
        agents: agents_at,
        instructions,
        adds,
        ..
    } = &*start.setup;
    let mut runtime = ai.runtime().clone();
    let store = start.store.get_or_try_init(|| store(ai, places));
    let store = store.await?;
    let home = dirs::home_dir().unwrap_or_default();
    let agents = agents_at.folders(folder);
    let agents = AgentKeeper::spawn(&mut runtime, agents).await;
    let (closed, file, adds) = (closed.clone(), file.clone(), Arc::clone(adds));
    let mut how = WorkConfig::new(
        ai,
        config.clone(),
        store,
        &agents,
        &places.tasks,
        &places.worktrees,
    )
    .home(home)
    .system(words)
    .starting(move |start| {
        let start = closed.own.iter().fold(start, SafeStart::own_files);
        let start = closed.sign_ins.iter().fold(start, SafeStart::sign_in);
        file.iter().fold(start, SafeStart::settings_file)
    })
    .adding(move |builder| adds(builder));
    if let Some(answers) = &agents_at.answers {
        how = how.agreed_in(answers);
    }
    if let instructions::Wanted::On(places) = instructions {
        let answers = Agreements::spawn(&mut runtime, places.answers.clone()).await;
        let mut files = InstructionFilesConfig::new(answers);
        if let Some(own) = &places.own {
            files = files.with_own_file(own);
        }
        how = how.instructions(files);
    }
    Ok(ProjectWork::start(&how, project).await)
}

/// Opens the store of the tasks' chats.
async fn store(ai: &ActonAI, places: &Places) -> anyhow::Result<ActorHandle> {
    let folder = places.tasks.clone();
    let made = tokio::task::spawn_blocking(move || std::fs::create_dir_all(folder));
    made.await?.context("the tasks have no folder")?;
    let store = MemoryStore::spawn(&mut ai.runtime().clone()).await;
    let config = PersistenceConfig::new(chats_of(&places.tasks).to_string_lossy());
    let ready = store
        .ask_with_timeout(InitMemoryStore { config }, WITHIN)
        .await?;
    ready
        .result
        .context("the tasks' chats could not be opened")?;
    Ok(store)
}

/// Has the view of a project come here each time it changes.
fn follow(actor: &Running, key: &Arc<str>) {
    let Some(work) = work_of(actor, key) else {
        return;
    };
    let (me, key) = (actor.handle().clone(), Arc::clone(key));
    let stopping = actor.model.stopping.clone();
    drop(actor.handle().tracker().spawn(async move {
        let following = async {
            let Ok(watching) = work.ask(WatchTasks).await else {
                return;
            };
            let mut view = watching.view;
            loop {
                let now = view.borrow_and_update().clone();
                let key = Arc::clone(&key);
                me.send(Moved { key, now }).await;
                if view.changed().await.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            biased;
            () = stopping.cancelled() => {}
            () = following => {}
        }
    }));
}

/// The open tasks of a project whose agents have nothing to do and that nobody
/// looks at.
fn at_rest(actor: &Running, key: &Arc<str>) -> Vec<u32> {
    let Some(start) = &actor.model.start else {
        return Vec::new();
    };
    let view = start.feed.borrow();
    let Some(now) = view.project(key) else {
        return Vec::new();
    };
    let own = now.coordinator.as_ref();
    // It has to hear of what goes on in the project.
    let own = own.filter(|own| own.now == TaskNow::Open && !now.is_under_way());
    let tasks = now.tasks.iter();
    tasks
        // One that was told something and has not begun on it is at work.
        .filter(|one| one.now == TaskNow::Open && one.task.stage != TaskStage::Working)
        .map(|one| one.task.number)
        .chain(own.map(|_| COORDINATOR))
        .filter(|number| {
            let task = (Arc::clone(key), *number);
            let is_seen = actor.model.looks.values().any(|seen| *seen == task);
            let chat = actor.model.chats.get(&task);
            // What the person sent there and did not go would be lost.
            !is_seen && chat.is_none_or(TaskChat::holds_nothing)
        })
        .collect()
}

/// Notes which tasks of a project rest from now on, and which don't any more.
/// One that rests for long enough is closed.
fn note_the_rests(actor: &mut Running, key: &Arc<str>) {
    let now = at_rest(actor, key);
    let resting = &mut actor.model.resting;
    resting.retain(|(of, number), _| of != key || now.contains(number));
    for number in now {
        let task = (Arc::clone(key), number);
        if actor.model.resting.contains_key(&task) {
            continue;
        }
        actor.model.rests += 1;
        let rest = actor.model.rests;
        actor.model.resting.insert(task, rest);
        let key = Arc::clone(key);
        let rested = Rested { key, number, rest };
        drop(actor.handle().send_after(rested, RESTS_FOR));
    }
}

/// Closes a task that is open. What was said stays, and so does how far it is.
fn close(actor: &Running, key: &Arc<str>, number: u32) {
    let Some(work) = work_of(actor, key) else {
        return;
    };
    drop(actor.handle().tracker().spawn(async move {
        let closed = if number == COORDINATOR {
            // Refused when something began meanwhile. It rests later then.
            let closed = work.ask_with_timeout(CloseCoordinator, WITHIN).await;
            closed.map(drop)
        } else {
            let closed = work.ask_with_timeout(StopTask { number }, WITHIN).await;
            closed.map(drop)
        };
        if let Err(error) = closed {
            tracing::warn!(%error, "a task's chat may stay open");
        }
    }));
}

/// Has an order carried out, in the person's name: nothing a model does
/// leads here.
fn make(actor: &mut Running, id: OrderId, key: Arc<str>, order: Order) {
    if let Some(waiting) = actor.model.opening.get_mut(&key) {
        waiting.orders.push((id, order));
        return;
    }
    let (Some(work), Some(start)) = (work_of(actor, &key), actor.model.start.clone()) else {
        has_come(actor, id, Err(NotDone::Unknown));
        return;
    };
    let chat = match order {
        Order::Open { number, .. } => {
            let task = (Arc::clone(&key), number);
            actor.model.chats.get(&task).cloned()
        }
        _ => None,
    };
    let me = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        // The rest is about the worktree or about the task alone.
        let of = match &order {
            Order::HandOut {
                folder: Some(folder),
                ..
            } => Some(Where::Folder(folder.clone())),
            Order::HandOut {
                from_task: Some(number),
                ..
            }
            | Order::Start(number)
            | Order::Open { number, .. }
            | Order::Check(number)
            | Order::Fit { number, .. }
            | Order::Swap { number, .. }
            | Order::Settle(number, Settle::Merge { .. }) => Some(Where::Task(*number)),
            Order::Try { folder, .. } => Some(Where::Folder(folder.clone())),
            Order::HandOut { .. } => Some(Where::First),
            _ => None,
        };
        if let Some(of) = of
            && let Err(why) = may_work_in(&start, &key, of).await
        {
            me.send(Came { id, came: Err(why) }).await;
            return;
        }
        let done = match order {
            Order::HandOut {
                agent,
                words,
                writes,
                folder,
                from_task,
                limit,
            } => {
                let order = HandOut {
                    agent: agent.map(|agent| agent.to_string()),
                    words: words.to_string(),
                    title: None,
                    writes,
                    folder,
                    from_task,
                    budget: limit,
                };
                hand_out(&work, order).await
            }
            Order::Start(number) => said(work.ask_with_timeout(StartTask { number }, WITHIN).await),
            Order::Limit(number, budget) => said(
                work.ask_with_timeout(SetTaskBudget { number, budget }, WITHIN)
                    .await,
            ),
            Order::Stop(number) => said(work.ask_with_timeout(StopTask { number }, WITHIN).await),
            Order::Settle(number, how) => {
                let settling = work.ask_with_timeout(SettleTask { number, how }, WITHIN);
                said(settling.await)
            }
            Order::AnswerStart(question, answer) => {
                let id = question;
                let answered = work.ask_with_timeout(AnswerStart { id, answer }, WITHIN);
                // One that was not open any more is gone from the view.
                answered.await.map(|_| Done::Heard).map_err(unknown)
            }
            Order::Check(number) => {
                let checked = work.ask_with_timeout(CheckTask { number }, WITHIN).await;
                heard(checked.map(|checked| checked.result.map(drop)))
            }
            Order::Fit { number, change } => {
                let fit = FitTask {
                    number,
                    change,
                    agreed: false,
                };
                let fitted = work.ask_with_timeout(fit, WITHIN).await;
                heard(fitted.map(|fitted| fitted.result))
            }
            Order::Swap { number, change } => {
                let swap = SwapTaskVersions {
                    number,
                    change,
                    agreed: false,
                };
                let swapped = work.ask_with_timeout(swap, WITHIN).await;
                heard(swapped.map(|swapped| swapped.result))
            }
            Order::AnswerCheck { check, agrees } => {
                let answer = AnswerCheck {
                    folder: check.folder,
                    command: check.command,
                    answer: if agrees {
                        Answer::Use
                    } else {
                        Answer::LeaveOut
                    },
                };
                let answered = work.ask_with_timeout(answer, WITHIN).await;
                me.send(LookAtTheChecks(Arc::clone(&key))).await;
                heard(answered.map(|answered| answered.result))
            }
            Order::Try { folder, command } => {
                let command = command.to_string();
                let tried = work.ask_with_timeout(TryCheck { folder, command }, TRIED_WITHIN);
                let tried = tried.await.map_err(unknown);
                tried.and_then(|tried| Ok(Done::Tried(Box::new(tried.result?))))
            }
            Order::StopTrying => {
                work.send(StopTrials).await;
                Ok(Done::Heard)
            }
            Order::PutOff(tasks) => {
                let put_off = work.ask_with_timeout(PutOffTasks { tasks }, WITHIN).await;
                put_off.map(|_| Done::Heard).map_err(unknown)
            }
            Order::StopAll => {
                let stopped = work.ask_with_timeout(StopAll, WITHIN).await;
                stopped.map(|_| Done::Heard).map_err(unknown)
            }
            Order::Look(number) => looked(&work, number).await,
            Order::Read {
                number,
                change,
                path,
            } => read(&work, number, change, path).await,
            Order::Open { number, agreed } => {
                match opened(&start, &work, number, agreed, chat).await {
                    Ok(chat) => {
                        me.send(Shows {
                            id,
                            key,
                            number,
                            chat,
                        })
                        .await;
                        return;
                    }
                    Err(why) => Err(why),
                }
            }
        };
        me.send(Came { id, came: done }).await;
    }));
}

fn unknown(error: AskError) -> NotDone {
    tracing::warn!(%error, "it is not known what came of an order");
    NotDone::Unknown
}

fn heard(answer: Result<Result<(), TaskError>, AskError>) -> Result<Done, NotDone> {
    answer.map_err(unknown)??;
    Ok(Done::Heard)
}

fn said(answer: Result<TaskSaid, AskError>) -> Result<Done, NotDone> {
    let task = answer.map_err(unknown)?.result?;
    Ok(Done::Task(Box::new(task)))
}

/// Which folder of a project an order is about.
enum Where {
    /// Its first, where its coordinator is at home too.
    First,
    /// This one.
    Folder(PathBuf),
    /// The one that the task with this number works in.
    Task(u32),
}

/// Refuses a folder of the project that no agent may work in: one with the
/// app's own files or a sign-in, or one that isn't there.
async fn may_work_in(start: &Start, key: &str, of: Where) -> Result<(), NotDone> {
    let folder = match of {
        Where::Folder(folder) => Some(folder),
        Where::First => None,
        Where::Task(number) => {
            let view = start.feed.borrow();
            let task = view.project(key).and_then(|view| view.task(number));
            task.map(|view| view.task.folder.clone())
        }
    };
    let folder = folder.or_else(|| {
        let works = start.works.borrow();
        works.get(key)?.folders.first().cloned()
    });
    // The engine says it when there is none.
    let Some(folder) = folder else {
        return Ok(());
    };
    refused(start, folder)
        .await
        .map_or(Ok(()), |why| Err(NotDone::Folder(why)))
}

/// Why no agent may work in `folder`, by the app's own rule.
async fn refused(start: &Start, folder: PathBuf) -> Option<NoFolder> {
    let setup = Arc::clone(&start.setup);
    // It may be on a slow disk.
    let looking = tokio::task::spawn_blocking(move || {
        let folder = trust::folder(Some(&folder), None, WorkFolder::of);
        let lists = trust::lists_tools(&setup.config);
        trust::apart_from(folder, &setup.closed, lists)
    });
    looking.await.ok()?.err()
}

async fn looked(work: &ActorHandle, number: u32) -> Result<Done, NotDone> {
    let looked = work.ask_with_timeout(LookAtTask { number }, WITHIN).await;
    Ok(Done::Looked(looked.map_err(unknown)?.result?))
}

async fn read(
    work: &ActorHandle,
    number: u32,
    change: ChangeId,
    path: PathBuf,
) -> Result<Done, NotDone> {
    let asked = ReadTaskDiff {
        number,
        change,
        path,
    };
    let read = work.ask_with_timeout(asked, WITHIN).await;
    let read = read.map_err(unknown)?.result?;
    Ok(Done::Read(Arc::new(Differs {
        rows: Rows::read(&read.text),
        is_cut: read.is_cut,
    })))
}

async fn hand_out(work: &ActorHandle, order: HandOut) -> Result<Done, NotDone> {
    let handed = work.ask_with_timeout(order, WITHIN).await;
    let task = handed.map_err(unknown)?.result?;
    Ok(Done::Task(Box::new(task)))
}

/// Opens a task's chat or the coordinator's, and has it shown by `chat` where that is over the
/// same run of the task.
async fn opened(
    start: &Start,
    work: &ActorHandle,
    number: u32,
    agreed: bool,
    chat: Option<TaskChat>,
) -> Result<TaskChat, NotDone> {
    let runs = if number == COORDINATOR {
        let opened = work.ask_with_timeout(OpenCoordinator { agreed }, WITHIN);
        opened.await.map_err(unknown)?.result?
    } else {
        let opened = work.ask_with_timeout(OpenTask { number, agreed }, WITHIN);
        opened.await.map_err(unknown)?.result?
    };
    if let Some(chat) = chat.filter(|chat| chat.is_of(&runs)) {
        return Ok(chat);
    }
    let Setup { offers, named, .. } = &*start.setup;
    let chat = TaskChat::open(runs, offers.clone(), named).await;
    chat.map_err(|error| NotDone::NotShown(Arc::from(format!("{error:#}"))))
}
