//! The saved chats.
//!
//! The engine's own store keeps them, in a file of the app's. This module
//! is the app's side of that: which sessions in the file are chats
//! ([`id`]), where the file is ([`place`]), what is saved, listed and
//! deleted when ([`state`]), and the actor that owns all of it.
//!
//! The library lives as long as the app, beside whichever engine is
//! running, like the sign-in: a chat outlives the engine that answered it.
//!
//! ```text
//! standing            supervisor, restarts the library one for one
//! ├── library         owns the list; the only one that asks for changes
//! memory_store        the engine's store actor, on the app's own file
//! ```

mod actor;
pub mod id;
pub mod place;
pub mod state;
mod store;

use std::sync::Arc;
use std::time::Duration;

use acton_ai::memory::{InitMemoryStore, LoadConversationHistory, MemoryStore};
use acton_ai::messages::Message;
use acton_ai::prelude::ActorHost;
use acton_ai::types::ConversationId;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{oneshot, watch};
use acton_reactive::prelude::*;

pub use actor::{LibraryIntent, TurnEnded};
pub use id::ChatId;
pub use place::{Place, Unsaved};
pub use state::{Keeps, LibraryView, Listed, Notice, Turn};

use actor::{Library, Parts};

/// The root the library runs under. It holds no state: it exists so that
/// a library that fails is started again.
#[acton_actor]
struct Standing;

/// How long the store gets to open its file or to read a chat.
const STORE_WAIT: Duration = Duration::from_secs(20);

/// How long the actors get to stop before the app quits without them.
const STOP_DEADLINE: Duration = Duration::from_secs(3);

/// What the window sends, and the word that the app is closing.
#[derive(Debug)]
enum Inbound {
    Intent(LibraryIntent),
    Closed,
}

/// Where the window sends what the person does about the saved chats.
#[derive(Clone, Debug)]
pub struct LibraryIntents(mpsc::UnboundedSender<Inbound>);

impl LibraryIntents {
    /// Sends an intent. Nothing waits, and a library that has gone drops
    /// it.
    pub fn send(&self, intent: LibraryIntent) {
        let _ = self.0.send(Inbound::Intent(intent));
    }

    fn close(&self) {
        let _ = self.0.send(Inbound::Closed);
    }
}

/// Where the window reads the saved chats from.
#[derive(Clone, Debug)]
pub struct LibraryFeed(watch::Receiver<LibraryView>);

impl LibraryFeed {
    /// The list as it stands, marked as seen.
    #[must_use]
    pub fn latest(&mut self) -> LibraryView {
        self.0.borrow_and_update().clone()
    }

    /// Waits for the next change. `false` once the library has gone.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// Where the library's actors are.
#[derive(Clone, Debug)]
enum Whereabouts {
    Starting,
    Running {
        library: SupervisedChild,
        store: ActorHandle,
    },
    /// There are none, and why.
    Failed(Arc<str>),
}

/// An engine's way to the saved chats: it reports each turn that ends,
/// and reads a saved chat to go on with.
#[derive(Clone, Debug)]
pub struct Shelf(watch::Receiver<Whereabouts>);

impl Shelf {
    async fn found(&self) -> Result<(SupervisedChild, ActorHandle), String> {
        let mut whereabouts = self.0.clone();
        let found = whereabouts
            .wait_for(|found| !matches!(found, Whereabouts::Starting))
            .await
            .map(|found| (*found).clone())
            .map_err(|_| "the saved chats stopped while they were starting".to_owned())?;
        match found {
            Whereabouts::Running { library, store } => Ok((library, store)),
            Whereabouts::Failed(why) => Err(why.to_string()),
            Whereabouts::Starting => Err("the saved chats are still starting".to_owned()),
        }
    }

    /// Tells the library that a turn ended. The library saves it.
    ///
    /// A turn that ends while the library is starting waits for it. One
    /// that ends when there is no library is not saved, and the library's
    /// own notice has already said that nothing is.
    pub async fn turn_ended(&self, turn: Turn) {
        match self.found().await {
            Ok((library, _)) => match library.current() {
                Some(library) => library.send(TurnEnded(turn)).await,
                None => tracing::warn!(chat = %turn.chat, "no library is running to save a turn"),
            },
            Err(why) => tracing::warn!(%why, chat = %turn.chat, "a turn was not saved"),
        }
    }

    /// A saved chat as it was left, to go on with: the engine's history of
    /// it, where each summary stands for the messages it covers.
    ///
    /// This reads and changes nothing, so it asks the store itself.
    ///
    /// # Errors
    ///
    /// Says why when there is no store, it does not answer in time, or it
    /// cannot read the chat.
    pub async fn saved(&self, conversation: &ConversationId) -> Result<Vec<Message>, String> {
        let (_, store) = self.found().await?;
        store
            .ask_with_timeout(
                LoadConversationHistory {
                    conversation_id: conversation.clone(),
                },
                STORE_WAIT,
            )
            .await
            .map_err(|error| format!("the saved chats did not answer: {error}"))?
            .result
            .map_err(|error| error.to_string())
    }
}

/// The window's and the engines' connection to the saved chats.
#[derive(Clone, Debug)]
pub struct LibraryBridge {
    /// Where the window sends intents.
    pub intents: LibraryIntents,
    /// Where the window reads the list.
    pub feed: LibraryFeed,
    /// What each engine is given.
    pub shelf: Shelf,
}

/// Stops the library's actors when the app closes.
#[derive(Debug)]
pub struct Closing {
    intents: LibraryIntents,
    closed: tokio::task::JoinHandle<()>,
}

impl Closing {
    /// Tells the actors to stop, after whatever the window still sent and
    /// whatever is still on its way to the store, and waits for them a
    /// moment.
    pub async fn close(self) {
        self.intents.close();
        if tokio::time::timeout(STOP_DEADLINE, self.closed)
            .await
            .is_err()
        {
            tracing::warn!(?STOP_DEADLINE, "the saved chats were still stopping");
        }
    }
}

/// Starts the library on the workers and returns at once.
///
/// The window reads [`LibraryFeed`] and says what it finds, which is an
/// empty list until the store has been read.
#[must_use]
pub fn begin(place: Place, workers: &tokio::runtime::Handle) -> (LibraryBridge, Closing) {
    let (intents, inlet) = mpsc::unbounded_channel();
    let keeps = match &place {
        Place::File(_) => Keeps::Saved,
        Place::Memory(why) => Keeps::WhileOpen(*why),
    };
    let (publish, feed) = watch::channel(LibraryView {
        keeps,
        ..LibraryView::default()
    });
    let (found, whereabouts) = watch::channel(Whereabouts::Starting);
    let intents = LibraryIntents(intents);
    let closed = workers.spawn(run(place, keeps, publish, found, inlet));
    (
        LibraryBridge {
            intents: intents.clone(),
            feed: LibraryFeed(feed),
            shelf: Shelf(whereabouts),
        },
        Closing { intents, closed },
    )
}

/// The life of the library's actors: from their start until the window
/// has closed.
async fn run(
    place: Place,
    keeps: Keeps,
    publish: watch::Sender<LibraryView>,
    found: watch::Sender<Whereabouts>,
    inlet: mpsc::UnboundedReceiver<Inbound>,
) {
    let (host, mut runtime) = match ActorHost::launch().await {
        Ok(started) => started,
        Err(error) => {
            let why: Arc<str> = Arc::from(format!("their actors did not start: {error}"));
            publish.send_replace(state::LibraryState::closed(Arc::clone(&why)).view());
            found.send_replace(Whereabouts::Failed(why));
            return;
        }
    };
    // With no store there is nothing to own: the reason is all there is
    // to show, and it stays on the feed.
    let started = match open(&place, &mut runtime).await {
        Ok(store) => start(store, keeps, &publish, &mut runtime, inlet)
            .await
            .map_err(Arc::from),
        Err(why) => Err(why),
    };
    match started {
        Ok((library, store, carried)) => {
            found.send_replace(Whereabouts::Running { library, store });
            let _ = carried.await;
        }
        Err(why) => {
            publish.send_replace(state::LibraryState::closed(Arc::clone(&why)).view());
            found.send_replace(Whereabouts::Failed(why));
        }
    }
    // Stopping drains the mailboxes, so a turn that was handed over is
    // saved before the store closes its file.
    if let Err(error) = runtime.shutdown_all().await {
        tracing::warn!(%error, "the saved chats did not stop cleanly");
    }
    drop(host);
}

/// Opens the store on the app's own file. `Err` says why there is none.
async fn open(place: &Place, runtime: &mut ActorRuntime) -> Result<ActorHandle, Arc<str>> {
    if let Place::File(file) = place {
        let file = file.clone();
        // Making a file can wait on the disk.
        tokio::task::spawn_blocking(move || place::prepare(&file))
            .await
            .map_err(|error| Arc::from(format!("making the file was interrupted: {error}")))?
            .map_err(|error| Arc::from(format!("the file could not be made: {error}")))?;
    }
    let store = MemoryStore::spawn(runtime).await;
    // The one question asked while starting: whether the store came up.
    store
        .ask_with_timeout(
            InitMemoryStore {
                config: store::config(place),
            },
            STORE_WAIT,
        )
        .await
        .map_err(|error| Arc::from(format!("the store did not answer: {error}")))?
        .result
        .map_err(|error| store::why(&error))?;
    Ok(store)
}

type Started = (SupervisedChild, ActorHandle, oneshot::Receiver<()>);

async fn start(
    store: ActorHandle,
    keeps: Keeps,
    publish: &watch::Sender<LibraryView>,
    runtime: &mut ActorRuntime,
    inlet: mpsc::UnboundedReceiver<Inbound>,
) -> Result<Started, String> {
    let parts = Parts {
        store: store.clone(),
        keeps,
        feed: publish.clone(),
    };

    let standing = runtime
        .new_supervisor_with_name::<Standing>(
            "standing".to_string(),
            SupervisionStrategy::OneForOne,
        )
        .start()
        .await;
    let config =
        ActorConfig::for_supervised_child("library", (*standing).clone(), Some(runtime.broker()))
            .map_err(|error| format!("the library could not be named: {error}"))?;
    let library = standing
        .supervise_with::<Library, _>(runtime, config, move |library| {
            actor::configure(library, &parts);
        })
        .await
        .map_err(|error| format!("the library did not start: {error}"))?;

    // Tracked by the root, so it is part of the shutdown.
    let (carried, all_carried) = oneshot::channel();
    drop(
        standing
            .tracker()
            .spawn(carry(inlet, library.clone(), carried)),
    );
    Ok((library, store, all_carried))
}

/// Carries what the person did from the window to the library, in order.
/// It follows the actor across a restart, because a handle names only one
/// incarnation. It says so when the app is closing and all of it has been
/// handed over.
async fn carry(
    mut inlet: mpsc::UnboundedReceiver<Inbound>,
    library: SupervisedChild,
    carried: oneshot::Sender<()>,
) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match library.current() {
            Some(library) => library.send(intent).await,
            None => tracing::warn!("no library is running to take an intent"),
        }
    }
    // Nobody waiting means the actors are already stopping.
    let _ = carried.send(());
}
