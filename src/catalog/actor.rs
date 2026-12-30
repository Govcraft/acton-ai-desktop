//! The actor that owns what a window shows of a provider's models.
//!
//! It asks the engine's provider registry which models a service has, has
//! it take one in, and has the engine's configuration keeper write the one
//! the person uses. Each of these can take a while, so a task of the
//! actor's own asks and waits, and sends what came of it back as a
//! message. No handler waits. A task that waits for a service ends when
//! the actor stops.
//!
//! What the engine has is read from the engine itself each time it says
//! that its providers changed, whoever added one.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::config::{
    Caller, ChangeSettings, ListSettings, ReadSettings, SettingChange, SettingSource, Settings,
    SettingsList, SettingsOutcome as Saved, WithdrawChange,
};
use acton_ai::prelude::{
    AddModel, LimitsChanged, ListProviderModels, ModelAdded, ModelList, ProviderModels,
    ProvidersChanged,
};
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{CancellationToken, watch};
use acton_reactive::prelude::*;

use super::state::{Came, Catalog, CatalogState, Effect, Event, Joined, Told, Wanted};
use crate::roster::Roster;

/// How long the engine gets to say which models a service has. It gives a
/// service less than this itself, and then says so.
const LIST_WITHIN: Duration = Duration::from_secs(30);

/// How long the engine gets to take a model in. A model on this machine
/// may have to be loaded before its window is known.
const JOIN_WITHIN: Duration = Duration::from_secs(120);

/// How long the keeper gets to write a model down. It answers in a
/// moment, so this passes only when something is wrong with it.
const KEEP_WITHIN: Duration = Duration::from_secs(10);

/// What is said of an answer that a later engine may give.
const NEW_ANSWER: &str = "The engine gave an answer the app does not know.";

/// What the person does with the models a provider has.
#[acton_message]
pub enum Intent {
    /// They opened the list of models, so each service is asked.
    Look,
    /// They picked a model the engine does not have.
    Add {
        /// The number the window asks under, to know the answer by.
        ask: u64,
        /// The model.
        wanted: Wanted,
    },
    /// The chat was handed to this provider. If it is a model that joined
    /// in this run, it is written down for the next start.
    Used {
        /// The engine's name for it.
        name: Arc<str>,
    },
}

/// What travels from the window to the catalog.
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

/// Opens the way from the window to the catalog.
#[must_use]
pub fn intents() -> (Intents, Inlet) {
    let (intents, inlet) = mpsc::unbounded_channel();
    (Intents(intents), inlet)
}

/// Carries what the person does from the window's queue to the actor,
/// until the queue is closed. It follows the actor across a restart.
pub async fn carry(mut inlet: Inlet, catalog: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match catalog.current() {
            Some(catalog) => catalog.send(intent).await,
            None => tracing::warn!("no catalog is running to look for a model"),
        }
    }
}

/// The window's end for reading what there is.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<Catalog>);

impl Feed {
    /// A feed of what `publish` says.
    #[must_use]
    pub fn of(publish: &watch::Sender<Catalog>) -> Self {
        Self(publish.subscribe())
    }

    /// The models as they are known now.
    #[must_use]
    pub fn latest(&mut self) -> Catalog {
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
    /// The engine's provider registry.
    pub registry: ActorHandle,
    /// The engine's configuration keeper.
    pub keeper: ActorHandle,
    /// What the engine can answer with, for asking it again.
    pub roster: Roster,
    /// The providers whose services can be asked.
    pub asks: Arc<[Arc<str>]>,
    /// Whether the setup is the app's own file, which is the only one a
    /// model is ever written to.
    pub writes: bool,
    /// Where the window reads it all from.
    pub feed: watch::Sender<Catalog>,
}

/// Every model a provider has, as its service last said.
#[acton_actor(no_default)]
pub struct Models {
    state: CatalogState,
    feed: watch::Sender<Catalog>,
    start: Option<Start>,
    /// Says to this incarnation's tasks that it is stopping.
    stopping: CancellationToken,
}

impl Default for Models {
    fn default() -> Self {
        Self {
            state: CatalogState::default(),
            feed: watch::Sender::new(Catalog::default()),
            start: None,
            stopping: CancellationToken::new(),
        }
    }
}

/// Sets up the actor: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation. One that had to be
/// started again goes on from what the last one published.
pub fn configure(models: &mut ManagedActor<Idle, Models>, start: &Start) {
    models.model.state = CatalogState::of(&start.asks, start.writes).after(&start.feed.borrow());
    models.model.feed = start.feed.clone();
    models.model.start = Some(start.clone());

    models
        .mutate_on_sync::<Intent>(|actor, ctx| {
            let event = match ctx.message().clone() {
                Intent::Look => Event::Opened,
                Intent::Add { ask, wanted } => Event::Wanted { ask, wanted },
                Intent::Used { name } => Event::Used(name),
            };
            advance(actor, event);
        })
        .mutate_on_sync::<Heard>(|actor, ctx| {
            let Heard(event) = ctx.message().clone();
            // The engine has a model before it says so. Its list is read
            // first, so that a window that is told finds the model there.
            if matches!(&event, Event::Came(came) if came.outcome.is_ok()) {
                read_the_roster(actor);
            }
            advance(actor, event);
        })
        .mutate_on_sync::<ProvidersChanged>(|actor, _| read_the_roster(actor))
        .mutate_on_sync::<LimitsChanged>(|actor, ctx| {
            // A price or a limit on rounds is nothing the list says.
            if !ctx.message().windows.is_empty() {
                read_the_roster(actor);
            }
        });

    models.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
    models.after_start(|actor| {
        let handle = actor.handle().clone();
        let feed = actor.model.feed.clone();
        let view = actor.model.state.view().clone();
        let roster = actor.model.start.as_ref().map(|start| start.roster.clone());
        Reply::pending(async move {
            feed.send_replace(view);
            // Subscribed to before the engine is read, so no change falls
            // between the two.
            handle.subscribe::<ProvidersChanged>().await;
            handle.subscribe::<LimitsChanged>().await;
            if let Some(roster) = roster {
                handle.send(Heard(Event::Runs(roster.grown()))).await;
            }
        })
    });
}

fn read_the_roster(actor: &mut ManagedActor<Started, Models>) {
    let grown = actor.model.start.as_ref().map(|start| start.roster.grown());
    if let Some(grown) = grown {
        advance(actor, Event::Runs(grown));
    }
}

/// Feeds one event to the state, publishes the result and starts what the
/// event calls for.
fn advance(actor: &mut ManagedActor<Started, Models>, event: Event) {
    let effects = actor.model.state.apply(event);
    actor
        .model
        .feed
        .send_replace(actor.model.state.view().clone());
    let Some(start) = actor.model.start.as_ref() else {
        return;
    };
    for effect in effects {
        match effect {
            Effect::Ask(provider) => {
                let registry = start.registry.clone();
                until_it_stops(actor, async move { ask(&registry, provider).await });
            }
            Effect::Join(number, wanted) => {
                let registry = start.registry.clone();
                until_it_stops(actor, async move { join(&registry, number, wanted).await });
            }
            Effect::Keep(name, wanted) => {
                // Not given up on when the actor stops: the person used
                // the model, and the keeper answers in a moment.
                let keeper = start.keeper.clone();
                let back = actor.handle().clone();
                drop(actor.handle().tracker().spawn(async move {
                    let event = keep(&keeper, name, &wanted).await;
                    back.send(Heard(event)).await;
                }));
            }
        }
    }
}

/// Has a task of the actor's do `work` and send what came of it back. The
/// work is dropped when the actor stops.
fn until_it_stops(
    actor: &ManagedActor<Started, Models>,
    work: impl Future<Output = Event> + Send + 'static,
) {
    let stopping = actor.model.stopping.clone();
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let event = tokio::select! {
            biased;
            () = stopping.cancelled() => return,
            event = work => event,
        };
        back.send(Heard(event)).await;
    }));
}

/// Asks the engine which models the service of `provider` has.
async fn ask(registry: &ActorHandle, provider: Arc<str>) -> Event {
    let question = ListProviderModels::new(&*provider);
    let told = match registry.ask_with_timeout(question, LIST_WITHIN).await {
        Ok(ProviderModels {
            listed: Ok(list), ..
        }) => Told {
            list: Some(dated(list)),
            why: None,
        },
        Ok(ProviderModels {
            listed: Err(not), ..
        }) => Told {
            list: not.last.map(dated),
            why: Some(Arc::from(not.why)),
        },
        Err(error) => {
            tracing::warn!(%error, "the engine did not say which models a provider has");
            Told {
                list: None,
                why: Some(Arc::from("The engine did not answer. Open the list again.")),
            }
        }
    };
    Event::Told { provider, told }
}

/// The models of `list` and when it was made, in seconds since 1970.
fn dated(list: ModelList) -> (Vec<acton_ai::prelude::ListedModel>, u64) {
    let at = u64::try_from(list.at.as_utc().timestamp()).unwrap_or_default();
    (list.models, at)
}

/// Has the engine take `wanted` in, in the person's name: the list is
/// where a person picks, and nothing else sends this.
async fn join(registry: &ActorHandle, number: u64, wanted: Wanted) -> Event {
    let add = AddModel::new(&*wanted.provider, &*wanted.model, Caller::Person);
    let outcome = match registry.ask_with_timeout(add, JOIN_WITHIN).await {
        Ok(ModelAdded::Added {
            name,
            notices,
            listed,
        }) => Ok(Joined {
            name: Arc::from(name),
            notices: Arc::from(notices),
            listed,
        }),
        Ok(ModelAdded::Refused { why }) => Err(Arc::from(why)),
        Ok(_) => Err(Arc::from(NEW_ANSWER)),
        Err(error) => {
            tracing::warn!(%error, "the engine did not say whether a model joined");
            Err(Arc::from(
                "The engine did not answer in time. If the model shows up in the list, \
                 it can be used.",
            ))
        }
    };
    Event::Came(Came {
        ask: number,
        wanted,
        outcome,
    })
}

/// The change that has a further model in the setup file: an empty table
/// under its provider, which leaves everything about it as the provider
/// has it.
#[must_use]
pub fn written(wanted: &Wanted) -> ChangeSettings {
    let key = ["providers", &wanted.provider, "models", &wanted.model].map(String::from);
    let nothing = BTreeMap::<String, String>::new();
    ChangeSettings::saved([SettingChange::set(key, nothing)], Caller::Person)
}

/// Whether the setup file has an entry for `wanted` with settings of its
/// own. `set` is what the configuration sets, which leaves out what a model
/// has from its provider, and `list` knows what of that is in the file.
fn is_written(set: &Settings, list: &SettingsList, wanted: &Wanted) -> bool {
    let table = ["providers", &wanted.provider, "models", &wanted.model];
    list.entries
        .iter()
        .filter(|entry| entry.key.len() > table.len())
        .filter(|entry| entry.key.iter().zip(table).all(|(part, of)| part == of))
        .filter(|entry| set.get(&entry.key.join(".")).is_some())
        .any(|entry| {
            let next = entry.next.as_ref().map(|next| &next.source);
            matches!(next.unwrap_or(&entry.source), SettingSource::File)
        })
}

/// Asks the keeper whether the setup file has `wanted` already.
async fn has_it(keeper: &ActorHandle, wanted: &Wanted) -> bool {
    let set = keeper.ask_with_timeout(ReadSettings, KEEP_WITHIN).await;
    let list = keeper.ask_with_timeout(ListSettings, KEEP_WITHIN).await;
    match (set, list) {
        (Ok(set), Ok(list)) => is_written(&set, &list, wanted),
        // The write that follows says what is wrong with the keeper.
        _ => false,
    }
}

/// Has the keeper write `wanted` to the app's own file.
///
/// The file can have the model already, by hand or because it joined in
/// another folder. The keeper takes no empty table for one that holds
/// settings, and there is nothing to write then.
async fn keep(keeper: &ActorHandle, name: Arc<str>, wanted: &Wanted) -> Event {
    if has_it(keeper, wanted).await {
        let outcome = Ok(());
        return Event::Kept { name, outcome };
    }
    let outcome = match keeper.ask_with_timeout(written(wanted), KEEP_WITHIN).await {
        Ok(Saved::Changed { .. }) => Ok(()),
        Ok(Saved::Refused { why }) => Err(Arc::from(why)),
        // The keeper would have the person type a word for it. The list
        // has no place for one, so the change is given back.
        Ok(Saved::Held { ticket, .. }) => {
            keeper.send(WithdrawChange { ticket }).await;
            Err(Arc::from("The engine wants to be asked twice for this."))
        }
        Ok(_) => Err(Arc::from(NEW_ANSWER)),
        Err(error) => {
            tracing::warn!(%error, "the keeper did not say whether a model was written down");
            Err(Arc::from("The engine did not say that it was saved."))
        }
    };
    Event::Kept { name, outcome }
}
