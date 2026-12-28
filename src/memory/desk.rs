//! The actor a front end goes through a project's facts with.
//!
//! It never waits in a handler. The engine's store of facts does the
//! reading and the writing, and its watch says when another chat or the
//! `acton-ai` command has changed something. Nothing is read before a front
//! end shows the facts, and nothing after it has stopped.
//!
//! Only what a person does comes here. A model has its own tools for the
//! facts, and the person is asked about what those would change.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::clock::TimeSource;
use acton_ai::memory::persistence::BUSY_WAIT;
use acton_ai::memory::{
    EraseFactHistory, ExportFacts, Fact, FactAuthor, FactChange, FactError, FactEvent, FactStore,
    FactStoreConfig, FactWatch, ForgetFact, ListFactEvents, ListFactProjects, ListFacts, NewFact,
    ProjectMemoryChanged, SaveFact, UpdateFact,
};
use acton_ai::project::Project;
use acton_ai::secrets::SecretSource;
use acton_ai::types::MemoryId;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{CancellationToken, watch};
use acton_reactive::prelude::*;
use anyhow::Context as _;

use super::facts::{
    Change, Effect, Elsewhere, Event, FactsState, FactsView, History, Outcome, ToFile, Why,
};
use crate::setup::APP;
use crate::whole_file;

/// How long the store gets for one answer. It may first have to wait for
/// another program that writes to the same file.
const ANSWER_WAIT: Duration = BUSY_WAIT.saturating_add(Duration::from_secs(5));

/// Why nothing is done before the store is there.
const NOT_OPEN: &str = "the facts are not open yet";

/// What a front end says about the facts.
#[acton_message]
pub enum Intent {
    /// It shows them from now on.
    Open,
    /// It shows them no more.
    Close,
    /// It shows what was done to them too, or no more.
    ShowPast(bool),
    /// The person wants something changed.
    Change(Change),
    /// The person wants the facts and their history in this file, which
    /// they chose. One that is there is written over.
    Save(PathBuf),
}

/// What travels from a front end to the actor.
#[derive(Debug)]
enum Inbound {
    Intent(Intent),
    /// The engine is stopping. Nothing after this is carried.
    Closed,
}

/// A front end's end for saying what the person does about the facts.
/// Sending never waits.
#[derive(Clone, Debug)]
pub struct Intents(mpsc::UnboundedSender<Inbound>);

impl Intents {
    /// Sends an intent. Returns at once.
    pub fn send(&self, intent: Intent) {
        self.deliver(Inbound::Intent(intent));
    }

    /// Ends the queue: nothing sent after this is carried to the actor.
    pub(crate) fn close(&self) {
        self.deliver(Inbound::Closed);
    }

    fn deliver(&self, inbound: Inbound) {
        // An error means nobody listens: the actors have stopped.
        let _ = self.0.send(inbound);
    }
}

/// A front end's end for reading the facts.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<FactsView>);

impl Feed {
    /// The facts as they stand now.
    #[must_use]
    pub fn latest(&mut self) -> FactsView {
        self.0.borrow_and_update().clone()
    }

    /// Waits until something has changed since the facts were last read
    /// here. Returns `false` once nothing ever will again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// A front end's ends of the facts.
#[derive(Clone, Debug)]
pub struct FactsBridge {
    /// Where it says what the person does.
    pub intents: Intents,
    /// Where it reads what there is.
    pub feed: Feed,
    /// The project's folder.
    pub project: Arc<str>,
}

/// The engine's store of facts.
#[derive(Clone, Debug)]
pub enum Store {
    /// The one the chat uses for its memory.
    Held(ActorHandle),
    /// None yet, because the chat has no memory. This says where the facts
    /// are. They are opened when the person first looks at them.
    At(FactStoreConfig, SecretSource, TimeSource),
}

/// What every incarnation of the actor is started with.
#[derive(Clone, Debug)]
struct Start {
    store: Store,
    project: Arc<str>,
    feed: watch::Sender<FactsView>,
}

/// Whether the store is open, from the task that opens it.
#[acton_message]
struct StoreOpened {
    result: Result<ActorHandle, Arc<str>>,
}

/// The facts, from the task that follows them.
#[acton_message]
struct FactsRead {
    result: Result<Arc<[Fact]>, Arc<str>>,
}

/// The other projects with facts, from the task that follows this one's.
#[acton_message]
struct ElsewhereRead {
    projects: Arc<[Elsewhere]>,
}

/// What was done to the facts, from the task that read it.
#[acton_message]
struct PastRead {
    look: u64,
    result: Result<Arc<[FactEvent]>, Arc<str>>,
}

/// What came of a change, from the task that had it made.
#[acton_message]
struct ChangeSettled {
    outcome: Outcome,
}

/// What came of writing the facts to a file, from the task that did it.
#[acton_message]
struct FileSettled {
    to_file: ToFile,
}

/// The facts of one project, for one front end.
#[acton_actor(no_default)]
struct Desk {
    state: FactsState,
    start: Option<Start>,
    /// The store, once there is one.
    store: Option<ActorHandle>,
    /// Whether it is being opened.
    opening: bool,
    /// Ends the task that follows the facts.
    following: CancellationToken,
    /// Says to this incarnation's tasks that it is stopping.
    stopping: CancellationToken,
}

impl Default for Desk {
    fn default() -> Self {
        let stopping = CancellationToken::new();
        Self {
            state: FactsState::default(),
            start: None,
            store: None,
            opening: false,
            following: stopping.child_token(),
            stopping,
        }
    }
}

/// An actor that is cut off never gets to `before_stop`, and a store that
/// was opened for it would stay open.
impl Drop for Desk {
    fn drop(&mut self) {
        self.stopping.cancel();
    }
}

/// Starts what a front end goes through the facts of the project with that
/// `folder` belongs to.
///
/// # Errors
///
/// Fails if the project cannot be found or the actor does not start.
pub async fn start(
    runtime: &ActorRuntime,
    supervisor: &SupervisorHandle,
    folder: &Path,
    store: Store,
) -> anyhow::Result<FactsBridge> {
    let project = Project::of_folder(folder).context("the project's folder could not be found")?;
    let publish = watch::Sender::new(FactsView::default());
    let feed = Feed(publish.subscribe());
    let project: Arc<str> = Arc::from(project.key());
    let start = Start {
        store,
        project: Arc::clone(&project),
        feed: publish,
    };
    let config =
        ActorConfig::for_supervised_child("facts", (**supervisor).clone(), Some(runtime.broker()))
            .context("the facts could not be named")?;
    let desk = supervisor
        .supervise_with::<Desk, _>(runtime, config, move |actor| configure(actor, &start))
        .await
        .context("the facts did not start")?;
    let (intents, inlet) = mpsc::unbounded_channel();
    // Tracked by the supervisor, so it is part of its shutdown.
    drop(supervisor.tracker().spawn(carry(inlet, desk)));
    Ok(FactsBridge {
        intents: Intents(intents),
        feed,
        project,
    })
}

/// Carries what the person does from the queue to the actor, until the
/// queue is closed. It follows the actor across a restart.
async fn carry(mut inlet: mpsc::UnboundedReceiver<Inbound>, desk: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match desk.current() {
            Some(desk) => desk.send(intent).await,
            None => tracing::warn!("no actor is running to take what was said about a fact"),
        }
    }
}

/// Sets up the actor. The supervisor calls this for every incarnation.
/// Nothing is carried from one to the next: a front end that still shows
/// the facts reads that nobody follows them, and says so again.
fn configure(desk: &mut ManagedActor<Idle, Desk>, start: &Start) {
    if let Store::Held(store) = &start.store {
        desk.model.store = Some(store.clone());
    }
    // What an incarnation before this one published no longer holds.
    start.feed.send_replace(FactsView::default());
    desk.model.start = Some(start.clone());

    desk.mutate_on::<Intent>(|actor, ctx| {
        let event = match ctx.message().clone() {
            Intent::Open => Event::Opened,
            Intent::Close => Event::Closed,
            Intent::ShowPast(wanted) => Event::PastWanted(wanted),
            Intent::Change(change) => Event::Wanted(change),
            Intent::Save(file) => Event::FileWanted(file),
        };
        advance(actor, event);
        Reply::ready()
    })
    .mutate_on::<StoreOpened>(|actor, ctx| {
        actor.model.opening = false;
        match ctx.message().result.clone() {
            Ok(store) => {
                actor.model.store = Some(store);
                if actor.model.state.view().open {
                    follow(actor);
                }
            }
            Err(why) => advance(actor, Event::Read(Err(why))),
        }
        Reply::ready()
    })
    .mutate_on::<FactsRead>(|actor, ctx| {
        advance(actor, Event::Read(ctx.message().result.clone()));
        Reply::ready()
    })
    .mutate_on::<ElsewhereRead>(|actor, ctx| {
        let projects = Arc::clone(&ctx.message().projects);
        advance(actor, Event::ElsewhereRead(projects));
        Reply::ready()
    })
    .mutate_on::<PastRead>(|actor, ctx| {
        let PastRead { look, result } = ctx.message().clone();
        advance(actor, Event::PastRead(look, result));
        Reply::ready()
    })
    .mutate_on::<ProjectMemoryChanged>(|actor, ctx| {
        let facts = Arc::from(ctx.message().facts.as_slice());
        advance(actor, Event::Read(Ok(facts)));
        Reply::ready()
    })
    .mutate_on::<ChangeSettled>(|actor, ctx| {
        advance(actor, Event::Settled(ctx.message().outcome.clone()));
        Reply::ready()
    })
    .mutate_on::<FileSettled>(|actor, ctx| {
        advance(actor, Event::FileSettled(ctx.message().to_file.clone()));
        Reply::ready()
    });

    desk.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
}

/// Feeds one event to the state, publishes the result and starts what the
/// event calls for.
fn advance(actor: &mut ManagedActor<Started, Desk>, event: Event) {
    let effect = actor.model.state.apply(event);
    if let Some(start) = &actor.model.start {
        start.feed.send_replace(actor.model.state.view());
    }
    match effect {
        Some(Effect::Follow) => follow(actor),
        Some(Effect::LetGo) => actor.model.following.cancel(),
        Some(Effect::ReadPast(look)) => start_looking_back(actor, look),
        Some(Effect::Make(change)) => start_changing(actor, change),
        Some(Effect::Write(file)) => start_writing(actor, file),
        None => {}
    }
}

/// Starts the task that reads the facts and then has them watched, for as
/// long as a front end shows them. Where the store is not open yet, it is
/// opened first, and this is called again.
fn follow(actor: &mut ManagedActor<Started, Desk>) {
    let Some(start) = &actor.model.start else {
        return;
    };
    let Some(store) = actor.model.store.clone() else {
        if let Store::At(facts, secrets, time) = start.store.clone()
            && !actor.model.opening
        {
            actor.model.opening = true;
            open_store(actor, facts, secrets, time);
        }
        return;
    };
    let project = Arc::clone(&start.project);
    // One at a time: a look that is asked for again takes the place of the
    // one before it.
    actor.model.following.cancel();
    actor.model.following = actor.model.stopping.child_token();
    let ended = actor.model.following.clone();
    let mut runtime = actor.runtime().clone();
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        // The watch keeps quiet about a file it cannot read, so the first
        // look is made here, where a reason can be given.
        let result = tokio::select! {
            result = read(&store, &project) => result,
            () = ended.cancelled() => return,
        };
        let readable = result.is_ok();
        back.send(FactsRead { result }).await;
        if !readable {
            return;
        }
        let projects = elsewhere(&store, &project).await;
        back.send(ElsewhereRead { projects }).await;
        let watch = FactWatch::start(&mut runtime, &store, &*project, &back).await;
        ended.cancelled().await;
        stop(&watch).await;
    }));
}

/// Starts the task that opens the store and stops it with this actor.
fn open_store(
    actor: &ManagedActor<Started, Desk>,
    facts: FactStoreConfig,
    secrets: SecretSource,
    time: TimeSource,
) {
    let stopping = actor.model.stopping.clone();
    let mut runtime = actor.runtime().clone();
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        match FactStore::start_with_time_source(&mut runtime, &facts, secrets, time).await {
            Ok(store) => {
                back.send(StoreOpened {
                    result: Ok(store.clone()),
                })
                .await;
                stopping.cancelled().await;
                stop(&store).await;
            }
            Err(error) => {
                back.send(StoreOpened {
                    result: Err(Arc::from(error.to_string())),
                })
                .await;
            }
        }
    }));
}

async fn stop(actor: &ActorHandle) {
    if let Err(error) = actor.stop().await {
        tracing::warn!(%error, "an actor of the project's facts did not stop cleanly");
    }
}

async fn read(store: &ActorHandle, project: &str) -> Result<Arc<[Fact]>, Arc<str>> {
    let request = ListFacts {
        project: project.to_owned(),
    };
    let listed = ask(store, request).await.and_then(|listed| listed.result);
    listed
        .map(Arc::from)
        .map_err(|error| Arc::from(error.to_string()))
}

/// The projects that have facts, without `project`. They stand beside the
/// facts and never in their way, so a list that cannot be read is empty.
async fn elsewhere(store: &ActorHandle, project: &str) -> Arc<[Elsewhere]> {
    let listed = ask(store, ListFactProjects).await;
    match listed.and_then(|listed| listed.result) {
        Ok(projects) => projects
            .into_iter()
            .filter(|(other, _)| other != project)
            .map(|(other, facts)| Elsewhere {
                project: Arc::from(other),
                facts,
            })
            .collect(),
        Err(error) => {
            tracing::warn!(%error, "the other projects with facts could not be read");
            Arc::from([])
        }
    }
}

/// Starts the task that reads what was done to the facts.
fn start_looking_back(actor: &ManagedActor<Started, Desk>, look: u64) {
    let (Some(store), Some(start)) = (actor.model.store.clone(), &actor.model.start) else {
        return;
    };
    let request = ListFactEvents {
        project: start.project.as_ref().to_owned(),
    };
    let ended = actor.model.following.clone();
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let listed = tokio::select! {
            listed = ask(&store, request) => listed.and_then(|listed| listed.result),
            () = ended.cancelled() => return,
        };
        let result = listed
            .map(Arc::from)
            .map_err(|error| Arc::from(error.to_string()));
        back.send(PastRead { look, result }).await;
    }));
}

/// Starts the task that has a change made and says what came of it. The
/// actor waits for it when it stops: the person asked for the change.
fn start_changing(actor: &ManagedActor<Started, Desk>, change: Change) {
    let back = actor.handle().clone();
    let ends = ends(&actor.model);
    drop(actor.handle().tracker().spawn(async move {
        let outcome = match ends {
            Some((store, project)) => make(&store, &project, change)
                .await
                .unwrap_or_else(|error| Outcome::NotDone(Why::from(error))),
            None => Outcome::NotDone(Why::Said(Arc::from(NOT_OPEN))),
        };
        back.send(ChangeSettled { outcome }).await;
    }));
}

/// The store, once there is one, and the project whose facts are wanted.
fn ends(desk: &Desk) -> Option<(ActorHandle, Arc<str>)> {
    let project = &desk.start.as_ref()?.project;
    desk.store.clone().zip(Some(Arc::clone(project)))
}

/// Starts the task that writes the facts and their history to `file` and
/// says what came of it. The actor waits for it when it stops, so that no
/// half of a file is left.
fn start_writing(actor: &ManagedActor<Started, Desk>, file: PathBuf) {
    let back = actor.handle().clone();
    let ends = ends(&actor.model);
    drop(actor.handle().tracker().spawn(async move {
        let written = match ends {
            Some((store, project)) => written(&store, &project, file).await,
            None => Err(anyhow::anyhow!(NOT_OPEN)),
        };
        let to_file = written.unwrap_or_else(|why| ToFile::NotWritten(Arc::from(why.to_string())));
        back.send(FileSettled { to_file }).await;
    }));
}

/// Writes what the engine gives out about a project's facts to `file`.
async fn written(store: &ActorHandle, project: &str, file: PathBuf) -> anyhow::Result<ToFile> {
    let request = ExportFacts {
        project: project.to_owned(),
    };
    let export = ask(store, request).await?.result?;
    let text = export.to_json()?;
    let file = tokio::task::spawn_blocking(move || whole_file::put(&file, &text).map(|()| file));
    Ok(ToFile::Written {
        file: file.await??,
        facts: export.facts.len(),
        history: export.history.len(),
    })
}

/// The person, in this app and outside any chat.
fn person() -> FactAuthor {
    FactAuthor::person().in_app(APP)
}

/// Asks the store one thing.
async fn ask<M>(store: &ActorHandle, request: M) -> Result<M::Response, FactError>
where
    M: Request + ActonMessage + 'static,
{
    store
        .ask_with_timeout(request, ANSWER_WAIT)
        .await
        .map_err(|error| FactError::Unanswered {
            reason: error.to_string(),
        })
}

async fn make(store: &ActorHandle, project: &str, change: Change) -> Result<Outcome, FactError> {
    let project = project.to_owned();
    match change {
        Change::Add { content, tags } => {
            let request = SaveFact {
                fact: NewFact {
                    project,
                    content: content.clone(),
                    tags,
                    author: person(),
                },
                // A person who words a fact means that wording.
                refuse_nearly_the_same: false,
            };
            let saved = ask(store, request).await?.result?;
            let (created, fact) = (saved.created, saved.fact);
            let lost_a_secret = fact.lost_a_secret_of(&content);
            Ok(if created {
                Outcome::Saved {
                    fact,
                    lost_a_secret,
                }
            } else {
                Outcome::AlreadySaved {
                    fact,
                    lost_a_secret,
                }
            })
        }
        Change::Correct {
            fact,
            revision,
            content,
            tags,
        } => {
            let request = UpdateFact {
                project,
                reference: fact.to_string(),
                change: FactChange {
                    content: Some(content.clone()),
                    tags: Some(tags),
                },
                expected_revision: Some(revision),
                author: person(),
            };
            let fact = ask(store, request).await?.result?;
            Ok(Outcome::Corrected {
                lost_a_secret: fact.lost_a_secret_of(&content),
                fact,
            })
        }
        Change::Forget {
            fact,
            revision,
            erase,
        } => {
            let request = ForgetFact {
                project: project.clone(),
                reference: fact.to_string(),
                expected_revision: Some(revision),
                author: person(),
            };
            let gone = ask(store, request).await?.result?;
            let history = if erase {
                erased(store, project, &gone.id)
                    .await
                    .unwrap_or_else(|error| History::NotErased(Arc::from(error.to_string())))
            } else {
                History::Kept
            };
            Ok(Outcome::Forgotten {
                fact: gone.id,
                history,
            })
        }
        Change::Erase { fact } => erased(store, project, &fact).await.map(Outcome::Erased),
    }
}

/// Erases what a fact that is gone said from its history.
async fn erased(
    store: &ActorHandle,
    project: String,
    fact: &MemoryId,
) -> Result<History, FactError> {
    let request = EraseFactHistory {
        project,
        reference: fact.to_string(),
        author: person(),
    };
    let erased = ask(store, request).await?.result?;
    Ok(match erased.copies_left.len() {
        0 => History::Erased,
        copies => History::CopiesLeft(copies),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hard_end::cut_off;

    #[tokio::test(flavor = "multi_thread")]
    async fn the_store_and_the_look_at_it_end_when_the_desk_is_cut_off() -> anyhow::Result<()> {
        let mut app = ActonApp::launch_async().await;
        let (mut store, mut look) = (CancellationToken::new(), CancellationToken::new());

        cut_off::<Desk>(&mut app, |desk| {
            store = desk.stopping.clone();
            look = desk.following.clone();
        })
        .await?;

        assert!(store.is_cancelled() && look.is_cancelled());
        app.shutdown_all().await
    }
}
