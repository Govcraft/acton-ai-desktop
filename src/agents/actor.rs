//! The actor that owns what a window shows of the agents.
//!
//! It asks the engine's keeper of the agents to look, to change a file and
//! to keep an answer. A task of the actor's own asks and waits, and sends
//! what came of it back as a message. No handler waits.

use std::sync::Arc;
use std::time::Duration;

use acton_ai::agents::{
    AgentChangeError, AgentList, AgentsChanged, AnswerAboutAgent, LookAtAgents, RemoveAgent,
    SaveAgent,
};
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::*;

use super::id::ChangeId;
use super::state::{AgentsView, Change, Effect, Event, Outcome};

/// How long the keeper gets for a look or a change. The files are small and
/// on this machine, so this passes only when something is wrong.
const WITHIN: Duration = Duration::from_secs(10);

/// What is said when the folders could not be looked at.
const NOT_LOOKED: &str = "The engine did not say which agents there are. Open this again.";

/// What the person does with the agents.
#[acton_message]
pub enum Intent {
    /// They are about to see which there are.
    Look,
    /// They change something. What came of it is in the view under this
    /// name ([`AgentsView::came_of`]).
    Make(ChangeId, Change),
}

/// What travels from the window to the actor.
#[derive(Debug)]
pub enum Inbound {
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
    pub(crate) fn close(&self) {
        self.deliver(Inbound::Closed);
    }

    fn deliver(&self, inbound: Inbound) {
        // An error means the actors have already stopped, and then there
        // is nobody left to tell.
        let _ = self.0.send(inbound);
    }
}

/// The actor's end of [`Intents`].
pub type Inlet = mpsc::UnboundedReceiver<Inbound>;

/// Opens the way from the window to the actor.
#[must_use]
pub fn intents() -> (Intents, Inlet) {
    let (intents, inlet) = mpsc::unbounded_channel();
    (Intents(intents), inlet)
}

/// Carries what the person does from the window's queue to the actor,
/// until the queue is closed. It follows the actor across a restart.
pub async fn carry(mut inlet: Inlet, agents: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match agents.current() {
            Some(agents) => agents.send(intent).await,
            None => tracing::warn!("nobody is there to look after the agents"),
        }
    }
}

/// The window's end for reading which agents there are.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<AgentsView>);

impl Feed {
    /// A feed of what `publish` says.
    #[must_use]
    pub fn of(publish: &watch::Sender<AgentsView>) -> Self {
        Self(publish.subscribe())
    }

    /// The agents as they are known now.
    #[must_use]
    pub fn latest(&mut self) -> AgentsView {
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

/// What every incarnation of the actor is started with.
#[derive(Clone, Debug)]
pub struct Start {
    /// The engine's keeper of the agents.
    pub keeper: ActorHandle,
    /// Where the window reads it all from.
    pub feed: watch::Sender<AgentsView>,
}

/// The agents there are, as the engine's keeper last said.
#[acton_actor]
pub struct Agents {
    view: AgentsView,
    start: Option<Start>,
}

/// Sets up the actor: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation. One that had to be
/// started again goes on from what the last one published.
pub fn configure(agents: &mut ManagedActor<Idle, Agents>, start: &Start) {
    agents.model.view = start.feed.borrow().clone();
    agents.model.start = Some(start.clone());

    agents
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
        .mutate_on_sync::<AgentsChanged>(|actor, ctx| {
            let now = Arc::clone(&ctx.message().now);
            advance(actor, Event::Looked(Ok(now)));
        });

    agents.after_start(|actor| {
        let handle = actor.handle().clone();
        Reply::pending(async move {
            handle.subscribe::<AgentsChanged>().await;
            handle.send(Intent::Look).await;
        })
    });
}

/// Feeds one event to the state, publishes the result and starts what the
/// event calls for.
fn advance(actor: &mut ManagedActor<Started, Agents>, event: Event) {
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
    let keeper = start.keeper.clone();
    let back = actor.handle().clone();
    // Not given up on when the actor stops: the person wants it done, and
    // the keeper answers in a moment.
    drop(actor.handle().tracker().spawn(async move {
        let event = match effect {
            Effect::Look => Event::Looked(look(&keeper).await),
            Effect::Make(id, change) => {
                let outcome = make(&keeper, change).await;
                Event::Came(id, outcome, look(&keeper).await.ok())
            }
        };
        back.send(Heard(event)).await;
    }));
}

async fn look(keeper: &ActorHandle) -> Result<Arc<AgentList>, Arc<str>> {
    match keeper.ask_with_timeout(LookAtAgents, WITHIN).await {
        Ok(looked) => Ok(looked.now),
        Err(error) => {
            tracing::warn!(%error, "the agents are the ones known so far");
            Err(Arc::from(NOT_LOOKED))
        }
    }
}

/// Has the keeper make `change`, in the person's name: nothing a model does
/// leads here.
async fn make(keeper: &ActorHandle, change: Change) -> Outcome {
    let not_said = |error: AskError| {
        tracing::warn!(%error, "it is not known whether an agent was changed");
        Outcome::Unknown
    };
    let not = |why: AgentChangeError| match why {
        AgentChangeError::NoAnswer => Outcome::Unknown,
        why => Outcome::NotChanged(why),
    };
    match change {
        Change::Save { to, text } => {
            let text = text.to_string();
            let saved = keeper.ask_with_timeout(SaveAgent { to, text }, WITHIN);
            saved.await.map_or_else(not_said, |saved| {
                let saved = saved.result.map(Box::new);
                saved.map_or_else(not, Outcome::Saved)
            })
        }
        Change::Remove(shown) => {
            let removed = keeper.ask_with_timeout(RemoveAgent { shown }, WITHIN);
            removed.await.map_or_else(not_said, |removed| {
                removed.result.map_or_else(not, |()| Outcome::Removed)
            })
        }
        Change::Answer(shown, answer) => {
            let taken = keeper.ask_with_timeout(AnswerAboutAgent { shown, answer }, WITHIN);
            taken
                .await
                .map_or_else(not_said, |taken| match taken.result {
                    Ok(()) => Outcome::Answered(answer),
                    Err(why) => Outcome::NotAnswered(Arc::from(why.to_string())),
                })
        }
    }
}
