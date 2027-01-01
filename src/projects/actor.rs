//! The actor that owns what a window shows of the projects.
//!
//! It asks the engine's keeper of the projects to look and to change a file.
//! A task of the actor's own asks and waits, and sends what came of it back
//! as a message. No handler waits.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::projects::{
    AgreeToChecks, FoundProject, LookAtProjects, ProjectKeeper, ProjectList, ProjectsChanged,
    RemoveProject, SaveProject,
};
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::*;
use anyhow::Context as _;

use super::Bridge;
use super::draft::Typing;
use super::id::ChangeId;
use super::state::{Change, Effect, Event, Outcome, ProjectsView};
use crate::open_chats::child;

/// How long the keeper gets for a look or a change. The files are small and
/// on this machine, so this passes only when something is wrong.
const WITHIN: Duration = Duration::from_secs(10);

/// What is said when the folder could not be looked at.
const NOT_LOOKED: &str = "The engine did not say which projects there are. Open this again.";

/// What the person does with the projects.
#[acton_message]
pub enum Intent {
    /// They are about to see which there are.
    Look,
    /// They change something. What came of it is in the view under this
    /// name ([`ProjectsView::came_of`]).
    Make(ChangeId, Change),
}

/// What travels from the window to the actor.
#[derive(Debug)]
enum Inbound {
    /// Something the person did.
    Intent(Intent),
    /// The engine is stopping. Nothing after this is carried.
    Closed,
}

/// The window's end for saying what the person does. Sending never waits.
#[derive(Clone, Debug)]
pub struct Intents(mpsc::UnboundedSender<Inbound>);

impl Intents {
    /// Sends an intent. Returns at once.
    pub fn send(&self, intent: Intent) {
        self.deliver(Inbound::Intent(intent));
    }

    /// Asks for `change`, and returns the name to find under what came of
    /// it.
    pub fn make(&self, change: Change) -> ChangeId {
        let id = ChangeId::new();
        self.send(Intent::Make(id.clone(), change));
        id
    }

    /// Ends the queue: nothing sent after this is carried to the actor.
    fn close(&self) {
        self.deliver(Inbound::Closed);
    }

    fn deliver(&self, inbound: Inbound) {
        // An error means the actors have already stopped, and then there
        // is nobody left to tell.
        let _ = self.0.send(inbound);
    }
}

/// The actor's end of [`Intents`].
type Inlet = mpsc::UnboundedReceiver<Inbound>;

/// Opens the way from the window to the actor.
fn intents() -> (Intents, Inlet) {
    let (intents, inlet) = mpsc::unbounded_channel();
    (Intents(intents), inlet)
}

/// Carries what the person does from the window's queue to the actor,
/// until the queue is closed. It follows the actor across a restart.
async fn carry(mut inlet: Inlet, projects: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match projects.current() {
            Some(projects) => projects.send(intent).await,
            None => tracing::warn!("nobody is there to look after the projects"),
        }
    }
}

/// The window's end for reading which projects there are.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<ProjectsView>);

impl Feed {
    /// A feed of what `publish` says.
    fn of(publish: &watch::Sender<ProjectsView>) -> Self {
        Self(publish.subscribe())
    }

    /// The projects as they are known now.
    #[must_use]
    pub fn latest(&mut self) -> ProjectsView {
        self.0.borrow_and_update().clone()
    }

    /// Waits until something has changed since it was last read. Returns
    /// `false` once the actor has stopped for good.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// What came of something a task of the actor's asked for.
#[acton_message]
struct Heard(Event);

/// The one owner of what is known of the projects, for the windows of every
/// engine. Cheap to clone.
#[derive(Clone, Debug)]
pub(crate) struct Kept {
    intents: Intents,
    published: watch::Sender<ProjectsView>,
}

impl Kept {
    /// Starts the owner under `workspace`, for the projects in `folder`, whose
    /// tasks are kept in `tasks`. Neither need be there. A project with work
    /// that nobody decided about is not deleted. What the person agrees to is
    /// kept in `answers`.
    pub(crate) async fn start(
        runtime: &mut ActorRuntime,
        workspace: &SupervisorHandle,
        folder: PathBuf,
        tasks: PathBuf,
        answers: Option<PathBuf>,
    ) -> anyhow::Result<Self> {
        let (published, _) = watch::channel(ProjectsView::default());
        let start = Start {
            keeper: ProjectKeeper::spawn(runtime, folder, tasks).await,
            feed: published.clone(),
            answers,
        };
        let config = child("projects", workspace, runtime)?;
        let owner = workspace
            .supervise_with::<Projects, _>(runtime, config, move |actor| configure(actor, &start))
            .await
            .context("nobody looks after the projects")?;
        let (intents, asked) = intents();
        // Tracked, so it is part of the shutdown.
        drop(workspace.tracker().spawn(carry(asked, owner)));
        Ok(Self { intents, published })
    }

    /// A window's ends.
    pub(crate) fn bridge(&self) -> Bridge {
        Bridge {
            intents: self.intents.clone(),
            feed: Feed::of(&self.published),
        }
    }

    /// Ends what the windows say, before what is behind it stops.
    pub(crate) fn close(&self) {
        self.intents.close();
    }
}

/// What every incarnation of the actor is started with.
#[derive(Clone, Debug)]
struct Start {
    /// The engine's keeper of the projects.
    keeper: ActorHandle,
    /// Where the window reads it all from.
    feed: watch::Sender<ProjectsView>,
    /// The file with what the person agreed to.
    answers: Option<PathBuf>,
}

/// The projects there are, as the engine's keeper last said.
#[acton_actor]
struct Projects {
    view: ProjectsView,
    start: Option<Start>,
}

/// Sets up the actor: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation. One that had to be
/// started again goes on from what the last one published.
fn configure(projects: &mut ManagedActor<Idle, Projects>, start: &Start) {
    projects.model.view = start.feed.borrow().clone();
    projects.model.start = Some(start.clone());

    projects
        .mutate_on_sync::<Intent>(|actor, ctx| {
            let event = match ctx.message().clone() {
                Intent::Look => Event::Opened,
                Intent::Make(id, change) => Event::Asked(id, change),
            };
            advance(actor, event);
        })
        .mutate_on_sync::<Heard>(|actor, ctx| {
            let Heard(event) = ctx.message().clone();
            advance(actor, event);
        })
        .mutate_on_sync::<ProjectsChanged>(|actor, ctx| {
            let now = Arc::clone(&ctx.message().now);
            advance(actor, Event::Looked(Ok(now)));
        });

    projects.after_start(|actor| {
        let handle = actor.handle().clone();
        Reply::pending(async move {
            handle.subscribe::<ProjectsChanged>().await;
            handle.send(Intent::Look).await;
        })
    });
}

/// Feeds one event to the state, publishes the result and starts what the
/// event calls for.
fn advance(actor: &mut ManagedActor<Started, Projects>, event: Event) {
    let effect = actor.model.view.apply(event);
    let Some(start) = &actor.model.start else {
        return;
    };
    start.feed.send_if_modified(|view| {
        let is_new = *view != actor.model.view;
        if is_new {
            view.clone_from(&actor.model.view);
        }
        is_new
    });
    let Some(effect) = effect else { return };
    let (keeper, answers) = (start.keeper.clone(), start.answers.clone());
    let back = actor.handle().clone();
    // Not given up on when the actor stops: the person wants it done, and
    // the keeper answers in a moment.
    drop(actor.handle().tracker().spawn(async move {
        let event = match effect {
            Effect::Look => Event::Looked(look(&keeper).await),
            Effect::Make(id, change) => {
                let outcome = make(&keeper, answers, change).await;
                Event::Came(id, outcome, look(&keeper).await.ok())
            }
        };
        back.send(Heard(event)).await;
    }));
}

async fn look(keeper: &ActorHandle) -> Result<Arc<ProjectList>, Arc<str>> {
    match keeper.ask_with_timeout(LookAtProjects, WITHIN).await {
        Ok(looked) => Ok(looked.now),
        Err(error) => {
            tracing::warn!(%error, "the projects are the ones known so far");
            Err(Arc::from(NOT_LOOKED))
        }
    }
}

/// Has the keeper make `change`, in the person's name: nothing a model does
/// leads here.
async fn make(keeper: &ActorHandle, answers: Option<PathBuf>, change: Change) -> Outcome {
    let not_said = |error: AskError| {
        tracing::warn!(%error, "it is not known whether a project was changed");
        Outcome::Unknown
    };
    match change {
        Change::Save { to, text, agrees } => {
            let text = text.to_string();
            let saved = keeper.ask_with_timeout(SaveProject { to, text }, WITHIN);
            let saved = match saved.await.map(|saved| saved.result) {
                Ok(Ok(saved)) => saved,
                Ok(Err(why)) => return Outcome::NotChanged(why),
                Err(error) => return not_said(error),
            };
            let trouble = agree(keeper, answers, &saved, agrees).await.err();
            Outcome::Saved(Box::new(saved), trouble)
        }
        Change::Remove(shown) => {
            let removed = keeper.ask_with_timeout(RemoveProject { shown }, WITHIN);
            removed.await.map_or_else(not_said, |removed| {
                removed
                    .result
                    .map_or_else(Outcome::NotChanged, |()| Outcome::Removed)
            })
        }
    }
}

/// Notes that the person agreed to the commands that they typed in `saved`.
/// The engine finds out which those are.
async fn agree(
    keeper: &ActorHandle,
    answers: Option<PathBuf>,
    saved: &FoundProject,
    typing: Option<Arc<Typing>>,
) -> Result<(), Arc<str>> {
    // Where nothing is kept, the project's page asks about them.
    let (Some(kept_in), Some(typing), true) = (answers, typing, saved.project.check.is_some())
    else {
        return Ok(());
    };
    let agree = AgreeToChecks {
        file: saved.shown.path.clone(),
        saved: Box::new(saved.project.clone()),
        before: typing.before.clone(),
        home: typing.home.clone(),
        kept_in,
    };
    let agreed = keeper.ask_with_timeout(agree, WITHIN).await;
    let agreed = agreed.map_err(|error| Arc::from(error.to_string()))?;
    agreed.result.map_err(|why| Arc::from(why.to_string()))
}
