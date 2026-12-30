//! The saved chats.
//!
//! The engine's own store keeps them, in a file of the app's. This module
//! is the app's side of that: which sessions in the file are chats
//! ([`id`]), where the file is ([`place`]), what is listed, given a title
//! and deleted when ([`state`]), and the actor that owns the list. What is
//! said in a chat is saved by the engine's session of it, and the store
//! claims a chat for whoever has it open, so that nobody else writes to it.
//!
//! A file that an older engine wrote is copied beside itself before the
//! store opens it, because opening changes how the chats are kept. A file
//! that a newer engine wrote is not opened, and the list says so in the
//! store's own words.
//!
//! The library lives as long as the app, beside whichever engine is
//! running, like the sign-in: a chat outlives the engine that answered it.
//!
//! ```text
//! standing            supervisor, restarts the library one for one
//! ├── library         owns the list, the titles and the deletions
//! memory_store        the engine's store actor, on the app's own file
//! records remover     the engine's own: a deleted chat takes the records of
//!                     its turns with it, the copies of changed files and
//!                     what was typed in it
//! ```
//!
//! The records themselves are written by the engine that answers
//! ([`crate::records`]), in a folder beside the chats, and so are the copies
//! of the files its tools change ([`crate::copies`]) and what the person
//! types ([`crate::typed`]).

mod actor;
pub mod id;
mod more;
pub(crate) mod owner;
pub mod place;
pub mod state;
mod store;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::config::conversation::ConversationSettings;
use acton_ai::memory::{
    InitMemoryStore, LoadConversation, LoadConversationHistory, LoadTurnNotes, MemoryStore,
    SessionClaim, SessionInfo,
};
use acton_ai::messages::Message;
use acton_ai::prelude::ActorHost;
use acton_ai::record::{RecordsConfig, RecordsRemover};
use acton_ai::session::open::{self as opening, OpenError, OpenErrorKind, OpenedChat};
use acton_ai::session::row::{Row, What};
use acton_ai::types::ConversationId;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{oneshot, watch};
use acton_reactive::prelude::*;

pub use acton_ai::session::note::Kept;
use acton_ai::session::note::{self, Sent};
pub use actor::LibraryIntent;
pub use id::ChatId;
pub use more::{holds_more, left_waiting};
pub use place::{CopiesPlace, Place, Unsaved};
pub use state::{Aside, Findable, Keeps, LibraryView, Listed, Notice, Shared};

use actor::{Left, Library, Parts};
use store::Opening;

/// The root the library runs under. It holds no state: it exists so that
/// a library that fails is started again.
#[acton_actor]
struct Standing;

/// How long the store gets to open its file or to read a chat.
const STORE_WAIT: Duration = Duration::from_secs(20);

/// How long the store gets to list the chats for the clearing of empty ones
/// as the library starts. The saved chats wait for that clearing, so a
/// store that is busy for longer keeps them until the next start and holds
/// nobody up.
const TIDY_WAIT: Duration = Duration::from_secs(3);

/// How long the store gets, when the app closes, to write what is still
/// on its way to it. A change is one local transaction, so this is only
/// reached when something else keeps the file busy.
const SETTLE_DEADLINE: Duration = Duration::from_secs(5);

/// How long the actors get to stop after that, before the app quits
/// without them.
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

/// How often a chat that is not there is made before it is given up. Once
/// is enough, unless another app that is just starting clears the new chat
/// away before it is claimed.
const TRIES: usize = 3;

/// A chat of this app, by its name.
///
/// It says which chat an engine goes on with. It holds nothing: the store
/// claims the chat for the engine that [takes](Self::take) it, until that
/// engine's session closes or somebody [leaves](Self::leave) it.
#[derive(Clone, Debug)]
pub struct OpenChat {
    id: ChatId,
    /// What the store knows it as when it is made. A chat that is there
    /// already may have moved on to another one.
    conversation: ConversationId,
    /// The folder the chat's tools work in, as its session carries it.
    folder: Option<Arc<str>>,
    shelf: Shelf,
}

/// A chat the store has claimed for this app, as it was when it was left.
#[derive(Clone, Debug)]
pub struct Taken {
    /// The chat, open in this app from here on.
    pub opened: OpenedChat,
    /// The store that has it.
    pub store: ActorHandle,
}

impl Taken {
    /// Whether nothing was said in it. Such a chat is in no list, and is
    /// gone once it is left.
    #[must_use]
    pub const fn says_nothing(&self) -> bool {
        store::says_nothing(&self.opened.session)
    }
}

impl OpenChat {
    /// Which chat.
    #[must_use]
    pub const fn id(&self) -> &ChatId {
        &self.id
    }

    /// The conversation it is made as. What a chat that is there already is
    /// saved as is in what [`take`](Self::take) gives.
    #[must_use]
    pub const fn conversation(&self) -> &ConversationId {
        &self.conversation
    }

    /// Where the records of the chats' turns go, with no limit yet. `None`
    /// where the chats are kept nowhere.
    #[must_use]
    pub fn records(&self) -> Option<RecordsConfig> {
        let files = self.shelf.place.files()?;
        Some(RecordsConfig::new(files.turns))
    }

    /// Where the records of turns that are run again go. `None` where the
    /// chats are kept nowhere.
    #[must_use]
    pub fn runs(&self) -> Option<PathBuf> {
        Some(self.shelf.place.files()?.runs)
    }

    /// Where the answers to the kept questions of the projects go. `None`
    /// where the chats are kept nowhere.
    #[must_use]
    pub fn evals(&self) -> Option<PathBuf> {
        self.shelf.place.evals()
    }

    /// Where what the person types in the chats goes. `None` where the chats
    /// are kept nowhere.
    #[must_use]
    pub fn typed(&self) -> Option<PathBuf> {
        Some(self.shelf.place.files()?.typed)
    }

    /// Where the copies of the files the chats change go. `None` where the
    /// chats are kept nowhere.
    #[must_use]
    pub fn copies(&self) -> Option<CopiesPlace> {
        self.shelf.place.copies()
    }

    /// The folder its tools worked in when it was started, if it had one.
    #[must_use]
    pub fn folder(&self) -> Option<&str> {
        self.folder.as_deref()
    }

    /// The engine's store that has the chat, once it runs. `None` when it
    /// does not start in time or not at all.
    pub async fn store(&self) -> Option<ActorHandle> {
        match runtime::time::timeout(STORE_WAIT, self.shelf.found()).await {
            Ok(Ok((_, store))) => Some(store),
            Ok(Err(why)) => {
                tracing::warn!(%why, "a chat's store is not there");
                None
            }
            Err(_) => {
                tracing::warn!("a chat's store took too long to start");
                None
            }
        }
    }

    /// Takes the chat to write to it, and makes it when it is not there. A
    /// new chat is made as it is opened, because the engine's session
    /// saves into a chat that is there. It is listed once
    /// something was said in it.
    ///
    /// # Errors
    ///
    /// Says why not: it is open somewhere else, or the store cannot read
    /// or make it. It is not claimed then.
    pub async fn take(&self) -> Result<Taken, NotOpened> {
        let (_, store) = self.shelf.found().await.map_err(NotOpened::Unread)?;
        for _ in 0..TRIES {
            let refused = match opened(&store, &self.id).await {
                Ok(opened) => return Ok(Taken { opened, store }),
                Err(refused) => refused,
            };
            match *refused.kind {
                OpenErrorKind::NotFound { .. } => {
                    self.make(&store).await.map_err(NotOpened::Unread)?;
                }
                // This app runs one engine at a time and stops the last one
                // first, and an engine never takes a chat that is open in
                // it. So the claim is one that nobody uses any more: its
                // session was cut off before it could let go.
                OpenErrorKind::Open { here: true, .. } => {
                    store.send(store::release(&self.id)).await;
                }
                _ => return Err(refused.into()),
            }
        }
        Err(NotOpened::Gone)
    }

    async fn make(&self, store: &ActorHandle) -> Result<(), String> {
        let asked = store::create(&self.id, self.conversation.clone(), self.folder());
        store
            .ask_with_timeout(asked, STORE_WAIT)
            .await
            .map_err(|error| no_answer(&error))?
            .result
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Lets go of a chat that was taken and that no session goes on with.
    /// One in which nothing was ever said is gone then.
    pub async fn leave(&self) {
        let Ok((_, store)) = self.shelf.found().await else {
            return;
        };
        clear(&store, &self.id, Holding::Ours).await;
    }

    /// The same for a chat whose session has closed. The session let go of
    /// it, so somebody else may have it by now, and then it stays.
    pub async fn left(&self) {
        let Ok((_, store)) = self.shelf.found().await else {
            return;
        };
        clear(&store, &self.id, Holding::Nobodys).await;
    }

    /// Says that something of the chat was saved, so that the list is read
    /// again.
    pub async fn was_saved(&self) {
        if let Some(library) = self.library().await {
            library.send(actor::Refresh).await;
        }
    }

    /// Says that something of the chat could not be saved, and why.
    pub async fn was_not_saved(&self, why: Arc<str>) {
        if let Some(library) = self.library().await {
            library.send(actor::NotSaved(why)).await;
        }
    }

    /// Says that another window went on with the chat, and that this one
    /// goes on as a chat of its own.
    pub async fn went_on_elsewhere(&self) {
        if let Some(library) = self.library().await {
            library.send(actor::WentOn).await;
        }
    }

    async fn library(&self) -> Option<ActorHandle> {
        let current = match self.shelf.found().await {
            Ok((library, _)) => library.current(),
            Err(_) => None,
        };
        if current.is_none() {
            tracing::warn!(chat = %self.id, "no library is running to hear of a chat");
        }
        current
    }

    /// A chat nobody has yet, in the same folder and kept in the same
    /// place.
    #[must_use]
    pub fn another(&self) -> Self {
        self.shelf.new_chat(self.folder.clone())
    }
}

/// Opens a chat at the store by its name: claims it and reads it.
async fn opened(store: &ActorHandle, chat: &ChatId) -> Result<OpenedChat, OpenError> {
    let opened = opening::OpenChat::named(chat.to_string())
        .ask(store)
        .await?;
    if let Some(why) = &opened.unprotected {
        tracing::warn!(%why, %chat, "a chat is not protected from a second writer");
    }
    Ok(opened)
}

/// Who has a chat claimed that is to be cleared away if it is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holding {
    /// This app, for whoever asks.
    Ours,
    /// Nobody that is known of, so it has to be claimed first.
    Nobodys,
}

/// Deletes a chat in which nothing was ever said, and lets go of any
/// other. A chat that somebody else has open is left alone.
async fn clear(store: &ActorHandle, chat: &ChatId, holding: Holding) {
    if holding == Holding::Nobodys {
        // One that nothing can protect may be open in another window, and
        // an empty chat in the store harms nobody.
        match claimed(store, chat).await {
            Ok(SessionClaim::Held) => {}
            Ok(_) => return,
            Err(why) => {
                tracing::debug!(%why, %chat, "a chat was not looked at for clearing");
                return;
            }
        }
    }
    let empty = match resolved(store, chat).await {
        Ok(Some(session)) => store::says_nothing(&session),
        Ok(None) => false,
        Err(why) => {
            tracing::debug!(%why, %chat, "it is not known whether a chat is empty");
            false
        }
    };
    if empty {
        match store
            .ask_with_timeout(store::delete(chat), STORE_WAIT)
            .await
        {
            // The claim went with it.
            Ok(done) if done.result.is_ok() => return,
            _ => tracing::debug!(%chat, "an empty chat stays in the store"),
        }
    }
    // Another window may wait for the chat, so this ends once it is free.
    let released = store.ask_with_timeout(store::release(chat), STORE_WAIT);
    if let Err(error) = released.await {
        tracing::warn!(%error, %chat, "it is not known whether a chat was let go of");
    }
}

/// Claims a chat at the store, and says who has it now.
async fn claimed(store: &ActorHandle, chat: &ChatId) -> Result<SessionClaim, String> {
    store
        .ask_with_timeout(store::claim(chat), STORE_WAIT)
        .await
        .map_err(|error| no_answer(&error))?
        .result
        .map_err(|error| error.to_string())
}

/// A chat's session. `None` for one the store does not have.
async fn resolved(store: &ActorHandle, chat: &ChatId) -> Result<Option<SessionInfo>, String> {
    store
        .ask_with_timeout(store::named(chat), STORE_WAIT)
        .await
        .map_err(|error| no_answer(&error))?
        .result
        .map_err(|error| error.to_string())
}

fn no_answer(error: &AskError) -> String {
    format!("the saved chats did not answer: {error}")
}

/// A saved chat, taken to go on with.
#[derive(Clone, Debug)]
pub struct Reopened {
    /// Which chat.
    pub chat: OpenChat,
    /// The chat as the store has it, claimed for this app.
    pub taken: Taken,
    /// Everything that was said in it, for showing.
    pub rows: Arc<[Row]>,
}

impl Reopened {
    /// Where its latest question was answered, if the chat's own record says.
    /// All of the chat was sent there.
    #[must_use]
    pub fn last_sent(&self) -> Option<Sent> {
        last_sent(&self.rows)
    }

    /// The model, the effort and the temperature the chat keeps.
    #[must_use]
    pub fn own(&self) -> &ConversationSettings {
        &self.taken.opened.settings
    }
}

/// Where the last question among `rows` was answered. `None` where it got no
/// answer, and where its note does not say.
fn last_sent(rows: &[Row]) -> Option<Sent> {
    let answer = rows.iter().rev().find_map(|row| match &row.what {
        What::Answer(answer) => Some(Some(answer)),
        What::Question(_) => Some(None),
        _ => None,
    })??;
    let place = crate::models::went_to(answer.answered_by.as_ref()?);
    (!matches!(place, Sent::Unknown)).then_some(place)
}

/// A saved chat that is held open while the person is asked about it. It is
/// let go when this goes, unless somebody [goes on](Self::go_on) with it.
#[derive(Debug)]
pub struct Held {
    reopened: Option<Reopened>,
    library: LibraryIntents,
}

impl Held {
    /// Holds a chat that was just opened.
    #[must_use]
    pub const fn new(reopened: Reopened, library: LibraryIntents) -> Self {
        Self {
            reopened: Some(reopened),
            library,
        }
    }

    /// The chat, for whoever goes on with it. They let go of it from here
    /// on.
    #[must_use]
    pub fn go_on(mut self) -> Option<Reopened> {
        self.reopened.take()
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(reopened) = self.reopened.take() {
            let chat = reopened.chat.id().clone();
            self.library.send(LibraryIntent::LetGo(chat));
        }
    }
}

/// Why a saved chat was not opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotOpened {
    /// A window has it open: another one of the app on the same chats.
    Elsewhere,
    /// The store has nothing of it any more. Another window deleted it.
    Gone,
    /// It could not be read, and why.
    Unread(String),
}

impl From<OpenError> for NotOpened {
    fn from(error: OpenError) -> Self {
        match *error.kind {
            OpenErrorKind::Open { .. } => Self::Elsewhere,
            OpenErrorKind::NotFound { .. } => Self::Gone,
            _ => Self::Unread(error.to_string()),
        }
    }
}

/// An engine's way to the saved chats: it takes a chat to write to, and
/// reads a saved one to go on with.
#[derive(Clone, Debug)]
pub struct Shelf {
    whereabouts: watch::Receiver<Whereabouts>,
    /// Where the chats are kept, and what belongs to them beside them.
    place: Place,
}

impl Shelf {
    async fn found(&self) -> Result<(SupervisedChild, ActorHandle), String> {
        let mut whereabouts = self.whereabouts.clone();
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

    /// A chat nobody has yet. The store hears of it when an engine
    /// [takes](OpenChat::take) it.
    ///
    /// `folder` is the folder the chat's tools work in, which is kept
    /// with the chat. Write the same folder the same way each time.
    #[must_use]
    pub fn new_chat(&self, folder: Option<Arc<str>>) -> OpenChat {
        OpenChat {
            id: ChatId::new(),
            conversation: ConversationId::new(),
            folder,
            shelf: self.clone(),
        }
    }

    /// Takes a saved chat to go on with. From here on this app is the
    /// only place the chat is written from. Whoever asked either starts an
    /// engine on it or [leaves](OpenChat::leave) it.
    ///
    /// The chat is claimed first and read second, so what is read is what
    /// the chat holds: nobody else can add to it meanwhile. It is looked up
    /// by its name, because a list can be older than the last time the chat
    /// went back to an earlier message.
    ///
    /// # Errors
    ///
    /// Says why not: a window has it open, it has been deleted since it
    /// was listed, or the store cannot read it. The claim is let go then.
    pub async fn open(&self, listed: &Listed) -> Result<Reopened, NotOpened> {
        let (_, store) = self.found().await.map_err(NotOpened::Unread)?;
        let opened = opened(&store, &listed.id).await?;
        let chat = OpenChat {
            id: listed.id.clone(),
            conversation: opened.session.conversation_id.clone(),
            folder: listed.folder.clone(),
            shelf: self.clone(),
        };
        match opened.rows(&store).await {
            Ok(rows) => Ok(Reopened {
                chat,
                taken: Taken { opened, store },
                rows,
            }),
            Err(error) => {
                chat.leave().await;
                Err(NotOpened::Unread(error.to_string()))
            }
        }
    }

    /// What the app kept of a saved chat's turns besides what was said:
    /// the notes this version can read.
    ///
    /// # Errors
    ///
    /// Says why when there is no store, it does not answer in time, or it
    /// cannot read the notes.
    pub async fn noted(&self, conversation: &ConversationId) -> Result<Vec<Kept>, String> {
        let (_, store) = self.found().await?;
        store
            .ask_with_timeout(
                LoadTurnNotes {
                    conversation_id: conversation.clone(),
                },
                STORE_WAIT,
            )
            .await
            .map_err(|error| format!("the saved chats did not answer: {error}"))?
            .result
            .map(|stored| stored.iter().filter_map(note::read).collect())
            .map_err(|error| error.to_string())
    }

    /// Everything that was said in a saved chat, oldest first.
    ///
    /// # Errors
    ///
    /// Says why when there is no store, it does not answer in time, or it
    /// cannot read the chat.
    pub async fn said(&self, conversation: &ConversationId) -> Result<Vec<Message>, String> {
        let (_, store) = self.found().await?;
        store
            .ask_with_timeout(
                LoadConversation {
                    conversation_id: conversation.clone(),
                },
                STORE_WAIT,
            )
            .await
            .map_err(|error| format!("the saved chats did not answer: {error}"))?
            .result
            .map_err(|error| error.to_string())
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
    /// whatever is still on its way to the store, and waits for them: as
    /// long as the store may take to write the rest, and then as long as
    /// the actors may take to stop.
    pub async fn close(self) {
        self.intents.close();
        let patience = SETTLE_DEADLINE + STOP_DEADLINE;
        if tokio::time::timeout(patience, self.closed).await.is_err() {
            tracing::warn!(?patience, "the saved chats were still stopping");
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
    let closed = workers.spawn(run(place.clone(), keeps, publish, found, inlet));
    (
        LibraryBridge {
            intents: intents.clone(),
            feed: LibraryFeed(feed),
            shelf: Shelf { whereabouts, place },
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
    let left = watch::Sender::new(Left::default());
    // With no store there is nothing to own: the reason is all there is
    // to show, and it stays on the feed.
    let started = match open(&place, &mut runtime).await {
        Ok((store, told)) => {
            if let Some(files) = place.files() {
                // What is kept of a chat is written in the runtime of the
                // engine that answers, which hears of no deletion.
                RecordsRemover::start(&runtime, files.to_remove()).await;
            }
            let parts = Parts {
                store,
                keeps,
                told,
                feed: publish.clone(),
                left: left.clone(),
            };
            start(parts, (&mut runtime, &host), inlet)
                .await
                .map_err(Arc::from)
        }
        Err(why) => Err(why),
    };
    match started {
        Ok((library, store, carried)) => {
            // Before anyone is told where the library is, so that a chat
            // this run is about to make is not among those it clears away.
            tidy(&store).await;
            found.send_replace(Whereabouts::Running {
                library: library.clone(),
                store: store.clone(),
            });
            let _ = carried.await;
            settle(&library, left.subscribe()).await;
        }
        Err(why) => {
            publish.send_replace(state::LibraryState::closed(Arc::clone(&why)).view());
            found.send_replace(Whereabouts::Failed(why));
        }
    }
    if let Err(error) = runtime.shutdown_all().await {
        tracing::warn!(%error, "the saved chats did not stop cleanly");
    }
    drop(host);
}

/// Deletes the chats in which nothing was ever said and that nobody has
/// open, once as the library starts.
///
/// Such a chat is gone when it is left. An app that did not close in order
/// leaves it behind.
async fn tidy(store: &ActorHandle) {
    let empty = match store.ask_with_timeout(store::sessions(), TIDY_WAIT).await {
        Ok(answer) => store::empty(&answer),
        Err(error) => {
            tracing::debug!(%error, "the store did not list the chats for tidying");
            return;
        }
    };
    for chat in &empty {
        clear(store, chat, Holding::Nobodys).await;
    }
}

/// Waits, as the app closes, until the store has answered every change
/// the library has for it.
///
/// Stopping the actors in the middle would leave a title or a deletion
/// undone, so the library is told that the app is closing, behind
/// everything already in its mailbox, and says when nothing is left. What
/// is not written by the deadline is given up, and counted in the log.
async fn settle(library: &SupervisedChild, mut left: watch::Receiver<Left>) {
    let Some(current) = library.current() else {
        tracing::warn!("no library was running to finish saving as the app closed");
        return;
    };
    current.send(actor::Closing).await;
    let settled = tokio::time::timeout(
        SETTLE_DEADLINE,
        left.wait_for(|left| left.closing && left.unfinished == 0),
    )
    .await;
    if !matches!(settled, Ok(Ok(_))) {
        let given_up = left.borrow().unfinished;
        tracing::warn!(
            given_up,
            ?SETTLE_DEADLINE,
            "the app closed before every change to the saved chats was written"
        );
    }
}

/// Opens the store on the app's own file, and says what the person should
/// hear about how it went. `Err` says why there is no store.
///
/// A file an older engine wrote is copied before the store opens it,
/// because opening changes it for good. With no copy there is no store.
async fn open(
    place: &Place,
    runtime: &mut ActorRuntime,
) -> Result<(ActorHandle, Option<Notice>), Arc<str>> {
    let mut told = None;
    if let Place::File(file) = place {
        let made = file.clone();
        // Making a file can wait on the disk.
        tokio::task::spawn_blocking(move || place::prepare(&made))
            .await
            .map_err(|error| Arc::from(format!("making the file was interrupted: {error}")))?
            .map_err(|error| Arc::from(format!("the file could not be made: {error}")))?;
        told = copied_first(file).await?;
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
    Ok((store, told))
}

/// Copies the chats beside their file when opening the file would change
/// how they are kept, and says where the copy is. `None` for a file that
/// opening leaves as it is.
///
/// # Errors
///
/// When the file cannot be looked at or the copy cannot be made. The file
/// is then left unopened and unchanged.
async fn copied_first(file: &std::path::Path) -> Result<Option<Notice>, Arc<str>> {
    let found = match store::opening(file).await {
        Ok(Opening::AsItIs) => return Ok(None),
        Ok(Opening::Changes(found)) => found,
        Err(why) => return Err(Arc::from(format!("the chats could not be read: {why}"))),
    };
    let not_copied = |why: &dyn std::fmt::Display| -> Arc<str> {
        Arc::from(format!(
            "an older version of the app wrote the chats, and they could not be copied before \
             this version changes how they are kept ({why}). Nothing was changed"
        ))
    };
    let beside = file.to_owned();
    let copy = tokio::task::spawn_blocking(move || place::new_copy(&beside, found))
        .await
        .map_err(|error| not_copied(&error))?
        .map_err(|error| not_copied(&error))?;
    if let Err(why) = store::copy(file, &copy).await {
        // An empty file with the copy's name would pass for one.
        let empty = copy.clone();
        let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(empty)).await;
        return Err(not_copied(&why));
    }
    tracing::info!(
        found,
        "the chats were copied before their file was upgraded"
    );
    Ok(Some(Notice::CopiedFirst(Arc::from(
        copy.to_string_lossy().as_ref(),
    ))))
}

type Started = (SupervisedChild, ActorHandle, oneshot::Receiver<()>);

async fn start(
    parts: Parts,
    (runtime, host): (&mut ActorRuntime, &ActorHost),
    inlet: mpsc::UnboundedReceiver<Inbound>,
) -> Result<Started, String> {
    let store = parts.store.clone();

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

    // Tracked by the root, so it is part of the shutdown. Put on the
    // host's workers by name: this is called from a Tokio worker, and a
    // plain `spawn` from there lands on acton's shared runtime instead.
    let (carried, all_carried) = oneshot::channel();
    drop(standing.tracker().spawn_on(
        carry(inlet, store.clone(), library.clone(), carried),
        host.runtime().handle(),
    ));
    Ok((library, store, all_carried))
}

/// Carries what the person did from the window to the library, in order.
/// It follows the actor across a restart, because a handle names only one
/// incarnation. It says so when the app is closing and all of it has been
/// handed over.
///
/// A chat to delete is claimed here first, so the library hears of a
/// deletion only for a chat no window has open.
async fn carry(
    mut inlet: mpsc::UnboundedReceiver<Inbound>,
    store: ActorHandle,
    library: SupervisedChild,
    carried: oneshot::Sender<()>,
) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        let Some(library) = library.current() else {
            tracing::warn!("no library is running to take an intent");
            continue;
        };
        match intent {
            // The store's own business: the list stays as it is.
            LibraryIntent::LetGo(chat) => store.send(store::release(&chat)).await,
            LibraryIntent::Refresh => library.send(actor::Refresh).await,
            LibraryIntent::NoticeRead => library.send(actor::NoticeRead).await,
            LibraryIntent::RemainsRead => library.send(actor::RemainsRead).await,
            // A title is not part of what was said, so no window has to
            // let go of the chat for it.
            LibraryIntent::Rename { chat, title } => {
                library.send(actor::Rename { chat, title }).await;
            }
            LibraryIntent::ThinkOfDeleting(chat) => library.send(actor::Shares(chat)).await,
            LibraryIntent::Delete(chat) => match claimed(&store, &chat).await {
                Ok(SessionClaim::Held) => library.send(actor::Delete(chat)).await,
                Ok(SessionClaim::Unprotected { why }) => {
                    tracing::warn!(%why, %chat, "a chat is deleted without being protected");
                    library.send(actor::Delete(chat)).await;
                }
                Ok(_) => library.send(actor::DeleteRefused).await,
                // The library asks for the deletion all the same: the store
                // refuses one for a chat that is open elsewhere, and what it
                // says is what the person reads.
                Err(why) => {
                    tracing::warn!(%why, %chat, "a chat to delete could not be claimed");
                    library.send(actor::Delete(chat)).await;
                }
            },
        }
    }
    // Nobody waiting means the actors are already stopping.
    let _ = carried.send(());
}

#[cfg(test)]
mod tests {
    use acton_ai::session::note::AnsweredBy;
    use acton_ai::session::row::{Answer, Question};

    use super::*;

    fn asked() -> Row {
        Row::new(What::Question(Question::new("hello")))
    }

    fn answered(by: Option<(&str, Sent)>) -> Row {
        let mut answer = Answer::default();
        answer.answered_by =
            by.map(|(provider, place)| Arc::new(AnsweredBy::new(provider, "model", place)));
        Row::new(What::Answer(Arc::new(answer)))
    }

    #[test]
    fn a_chat_was_sent_where_its_last_question_was_answered() {
        let host = Sent::Host("models.example".to_owned());
        let away = answered(Some(("home", host.clone())));
        let here = answered(Some(("local", Sent::Here)));
        let own = answered(Some((crate::scripted::PROVIDER, Sent::Unknown)));
        let unknown = answered(Some(("local", Sent::Unknown)));

        assert_eq!(last_sent(&[]), None);
        assert_eq!(
            last_sent(&[asked(), here, asked(), away.clone()]),
            Some(host)
        );
        assert_eq!(last_sent(&[asked(), own]), Some(Sent::BuiltIn));
        // Nothing is said of a place that is not on record, also when an
        // earlier question went to one that is.
        assert_eq!(last_sent(&[asked(), away.clone(), asked()]), None);
        assert_eq!(last_sent(&[asked(), away.clone(), asked(), unknown]), None);
        assert_eq!(last_sent(&[asked(), away, asked(), answered(None)]), None);
    }
}
