//! The saved chats.
//!
//! The engine's own store keeps them, in a file of the app's. This module
//! is the app's side of that: which sessions in the file are chats
//! ([`id`]), where the file is ([`place`]), what is saved, listed, given a
//! title and deleted when ([`state`]), which window may write to a chat
//! ([`hold`]), and the actor that owns the list.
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
//! ├── library         owns the list; the only one that asks for changes
//! memory_store        the engine's store actor, on the app's own file
//! records remover     the engine's own: a deleted chat takes the records of
//!                     its turns with it, and the copies of changed files
//! ```
//!
//! The records themselves are written by the engine that answers
//! ([`crate::records`]), in a folder beside the chats, and so are the copies
//! of the files its tools change ([`crate::copies`]).

mod actor;
pub mod hold;
pub mod id;
mod owner;
pub mod place;
pub mod state;
mod store;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::memory::{InitMemoryStore, LoadConversation, LoadConversationHistory, MemoryStore};
use acton_ai::messages::Message;
use acton_ai::prelude::ActorHost;
use acton_ai::record::{RecordsConfig, RecordsRemover};
use acton_ai::types::ConversationId;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{oneshot, watch};
use acton_reactive::prelude::*;

pub use acton_ai::session::note::Kept;
pub use actor::LibraryIntent;
pub use hold::Hold;
pub use id::ChatId;
pub use place::{CopiesPlace, Place, Unsaved};
pub use state::{
    Aside, Entry, Keeps, LibraryView, Listed, Noted, Notice, Shared, Turn, TurnRecord, entries,
};

use actor::{CatchUp, GoBack, Left, Library, Parts, TurnEnded};
use hold::{Claim, Locks};
use state::Branch;
use store::Opening;

/// The root the library runs under. It holds no state: it exists so that
/// a library that fails is started again.
#[acton_actor]
struct Standing;

/// How long the store gets to open its file or to read a chat.
const STORE_WAIT: Duration = Duration::from_secs(20);

/// How long the store gets to list the chats for the clearing of lock
/// files as the library starts. The saved chats wait for that clearing,
/// so a store that is busy for longer keeps its lock files until the
/// next start and holds nobody up.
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

/// A chat this app has open, which makes it the only place the chat is
/// written from. Every engine that goes on with the chat has a copy, and
/// the chat is let go when the last copy is.
#[derive(Clone, Debug)]
pub struct OpenChat {
    id: ChatId,
    /// What the store knows it as, from its first turn on.
    conversation: ConversationId,
    /// The folder the chat's tools work in, as its session carries it.
    folder: Option<Arc<str>>,
    shelf: Shelf,
    /// Never read: it is the claim on the chat. `None` where the chat
    /// could not be locked.
    _hold: Option<Arc<Hold>>,
}

impl OpenChat {
    /// Which chat.
    #[must_use]
    pub const fn id(&self) -> &ChatId {
        &self.id
    }

    /// The conversation it is saved as. The records of its turns are kept
    /// under the same name.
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

    /// Tells the library that a turn of the chat ended, however it ended.
    /// The library saves it.
    ///
    /// `prompt` is the instructions the chat runs under, for a chat the
    /// store does not know yet. `record` is what the turn left, with nothing
    /// of a sign-in in it.
    ///
    /// A turn that ends while the library is starting waits for it. One
    /// that ends when there is no library is not saved, and the library's
    /// own notice has already said that nothing is.
    pub async fn turn_ended(&self, prompt: Arc<str>, record: TurnRecord) {
        let turn = Turn {
            chat: self.id.clone(),
            conversation: self.conversation.clone(),
            prompt,
            folder: self.folder.clone(),
            record,
        };
        match self.shelf.found().await {
            Ok((library, _)) => match library.current() {
                Some(library) => library.send(TurnEnded(turn)).await,
                None => tracing::warn!(chat = %turn.chat, "no library is running to save a turn"),
            },
            Err(why) => tracing::warn!(%why, chat = %turn.chat, "a turn was not saved"),
        }
    }

    /// Has the chat go on from before an earlier message, and gives it back
    /// as it is then. It stays the chat it was, with its name and its
    /// title. What it held is kept as a chat of its own, so nothing is
    /// lost.
    ///
    /// `place` finds the message among everything that is saved of the chat
    /// and the notes of its turns. It is asked only once all turns of the
    /// chat are saved. `before` is what the message says, for naming the
    /// chat that is kept.
    ///
    /// Only for a chat whose engine has stopped: a turn that ended after
    /// this would be saved in the shorter chat.
    ///
    /// # Errors
    ///
    /// [`NotBack::AsItWas`] when nothing has changed: there is no store, not
    /// all of the chat is in it, or it refused. [`NotBack::NotKnown`] when
    /// the store did not say what it did and does not answer after that
    /// either, or cannot read the chat it shortened. Nothing more may be
    /// saved with this [`OpenChat`] then: what is on the screen may not be
    /// what the store has under the chat's name.
    pub async fn go_back(
        &self,
        before: Arc<str>,
        place: impl FnOnce(&[Message], &[Kept]) -> Option<Point> + Send,
    ) -> Result<Reopened, NotBack> {
        let (library, _) = self.shelf.found().await?;
        let library = library
            .current()
            .ok_or_else(|| "the saved chats are not there".to_owned())?;
        caught_up(&library).await?;
        let said = self.shelf.said(&self.conversation).await?;
        let notes = self.shelf.noted(&self.conversation).await?;
        let Point { keep, questions } =
            place(&said, &notes).ok_or_else(|| "not all of this chat is saved".to_owned())?;
        let branch = Branch {
            chat: self.id.clone(),
            from: self.conversation.clone(),
            conversation: ConversationId::new(),
            keep,
            holding: said.len(),
            questions,
            notes: notes
                .into_iter()
                .filter(|kept| kept.question < questions)
                .map(|kept| kept.turn_id)
                .collect(),
            aside: ChatId::new(),
            before,
        };
        let shorter = branch.conversation.clone();
        match library.ask_with_timeout(GoBack(branch), STORE_WAIT).await {
            Ok(answer) => answer.result.map_err(NotBack::AsItWas)?,
            Err(error @ (AskError::Undeliverable | AskError::Cancelled)) => {
                return Err(no_answer(&error).into());
            }
            // It may have been done all the same, and then what is said
            // from here on belongs to the shorter chat.
            Err(error) => {
                tracing::warn!(%error, chat = %self.id, "the saved chats did not say whether a chat went back");
                // The library answers this after what was asked before it,
                // so the store has done it by then or never will.
                caught_up(&library).await.map_err(NotBack::not_known)?;
                let now = self
                    .shelf
                    .named(&self.id)
                    .await
                    .map_err(NotBack::not_known)?;
                if now != Some(shorter.clone()) {
                    return Err(no_answer(&error).into());
                }
            }
        }
        let shortened = Self {
            conversation: shorter,
            ..self.clone()
        };
        let said = self
            .shelf
            .said(&shortened.conversation)
            .await
            .map_err(NotBack::not_known)?;
        self.shelf
            .read(shortened, said)
            .await
            .map_err(NotBack::not_known)
    }

    /// A chat nobody has yet, in the same folder and kept in the same
    /// place.
    pub async fn another(&self) -> Self {
        self.shelf.new_chat(self.folder.clone()).await
    }
}

/// Waits until everything that was asked of the library before this has
/// been done or refused.
async fn caught_up(library: &ActorHandle) -> Result<(), String> {
    library
        .ask_with_timeout(CatchUp, STORE_WAIT)
        .await
        .map(drop)
        .map_err(|error| no_answer(&error))
}

fn no_answer(error: &AskError) -> String {
    format!("the saved chats did not answer: {error}")
}

/// Why a chat did not go back to an earlier message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotBack {
    /// The chat is as it was, and why.
    AsItWas(Arc<str>),
    /// Nobody can say whether it went back, and why not. The chat has to be
    /// opened again by its name before anything is added to it.
    NotKnown(Arc<str>),
}

impl NotBack {
    fn not_known(why: String) -> Self {
        Self::NotKnown(why.into())
    }
}

impl fmt::Display for NotBack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AsItWas(why) => write!(f, "the chat did not go back: {why}"),
            Self::NotKnown(why) => {
                write!(f, "it is not known whether the chat went back: {why}")
            }
        }
    }
}

impl std::error::Error for NotBack {}

impl From<String> for NotBack {
    fn from(why: String) -> Self {
        Self::AsItWas(why.into())
    }
}

/// A place in a saved chat that it can go back to: before a message that
/// the person sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    /// How many messages of the chat come before it.
    pub keep: usize,
    /// How many of those read like a question.
    pub questions: usize,
}

/// A saved chat, taken to go on with.
#[derive(Clone, Debug)]
pub struct Reopened {
    /// The chat, open in this app from here on.
    pub chat: OpenChat,
    /// Everything that was said in it, for showing. The engine's own
    /// summaries are among the messages, as the store keeps them.
    pub said: Vec<Message>,
    /// The engine's history of it, to go on from: each summary stands
    /// for the messages it covers.
    pub history: Vec<Message>,
    /// What the app kept of its turns besides what was said, for the
    /// turns that have a note this version can read. In no order: each
    /// says which question it belongs to.
    pub notes: Vec<Kept>,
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

/// An engine's way to the saved chats: it takes a chat to write to, and
/// reads a saved one to go on with.
#[derive(Clone, Debug)]
pub struct Shelf {
    whereabouts: watch::Receiver<Whereabouts>,
    locks: Locks,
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

    /// A chat nobody has yet, open in this app. The store hears of it
    /// when its first turn ends.
    ///
    /// `folder` is the folder the chat's tools work in, which is kept
    /// with the chat. Write the same folder the same way each time.
    pub async fn new_chat(&self, folder: Option<Arc<str>>) -> OpenChat {
        let id = ChatId::new();
        let hold = match self.locks.claim(&id).await {
            Claim::Held(hold) => Some(Arc::new(hold)),
            // Nobody else knows the name of a chat that was just made.
            Claim::Open => None,
            Claim::Unprotected(why) => {
                tracing::warn!(%why, chat = %id, "a chat could not be locked");
                None
            }
        };
        OpenChat {
            id,
            conversation: ConversationId::new(),
            folder,
            shelf: self.clone(),
            _hold: hold,
        }
    }

    /// Takes a saved chat to go on with. From here on this app is the
    /// only place the chat is written from, until the last copy of the
    /// [`OpenChat`] is let go.
    ///
    /// The chat is claimed first and read second, so what is read is what
    /// the chat holds: nobody else can add to it meanwhile.
    ///
    /// # Errors
    ///
    /// Says why not: a window has it open, it has been deleted since it
    /// was listed, or the store cannot read it. The claim is let go then.
    pub async fn open(&self, listed: &Listed) -> Result<Reopened, NotOpened> {
        let hold = match self.locks.claim(&listed.id).await {
            Claim::Held(hold) => Some(Arc::new(hold)),
            Claim::Open => {
                // The window that holds it may be deleting it, and lets
                // go a moment after the store has. What is left of the
                // chat says which: nothing was ever saved of a chat that
                // is only open.
                return Err(match self.said(&listed.conversation).await {
                    Ok(said) if said.is_empty() => NotOpened::Gone,
                    Ok(_) | Err(_) => NotOpened::Elsewhere,
                });
            }
            Claim::Unprotected(why) => {
                tracing::warn!(%why, chat = %listed.id, "a chat could not be locked");
                None
            }
        };
        // A list can be older than the last time the chat went back to an
        // earlier message, so the chat is looked up by its name.
        let conversation = self
            .named(&listed.id)
            .await
            .map_err(NotOpened::Unread)?
            .ok_or(NotOpened::Gone)?;
        let said = self.said(&conversation).await.map_err(NotOpened::Unread)?;
        if said.is_empty() {
            // A chat is saved with its first turn, so a chat with nothing
            // in it is one that was deleted after this window listed it.
            return Err(NotOpened::Gone);
        }
        let chat = OpenChat {
            id: listed.id.clone(),
            conversation,
            folder: listed.folder.clone(),
            shelf: self.clone(),
            _hold: hold,
        };
        self.read(chat, said).await.map_err(NotOpened::Unread)
    }

    /// The conversation a chat is saved as now. `None` for one the store
    /// does not have.
    async fn named(&self, chat: &ChatId) -> Result<Option<ConversationId>, String> {
        let (_, store) = self.found().await?;
        store
            .ask_with_timeout(store::named(chat), STORE_WAIT)
            .await
            .map_err(|error| no_answer(&error))?
            .result
            .map(|session| session.map(|session| session.conversation_id))
            .map_err(|error| error.to_string())
    }

    /// The rest of a chat whose messages were read already.
    async fn read(&self, chat: OpenChat, said: Vec<Message>) -> Result<Reopened, String> {
        let history = self.saved(&chat.conversation).await?;
        // The chat is opened without its notes sooner than not at all:
        // what was said is all there, and where it went is then asked.
        let notes = self.noted(&chat.conversation).await.unwrap_or_else(|why| {
            tracing::warn!(%why, chat = %chat.id, "a chat's notes could not be read");
            Vec::new()
        });
        Ok(Reopened {
            chat,
            said,
            history,
            notes,
        })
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
            .ask_with_timeout(store::noted(conversation.clone()), STORE_WAIT)
            .await
            .map_err(|error| format!("the saved chats did not answer: {error}"))?
            .result
            .map(store::notes)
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
    let locks = Locks::of(&place);
    let closed = workers.spawn(run(
        place.clone(),
        keeps,
        publish,
        found,
        (inlet, locks.clone()),
    ));
    (
        LibraryBridge {
            intents: intents.clone(),
            feed: LibraryFeed(feed),
            shelf: Shelf {
                whereabouts,
                locks,
                place,
            },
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
    inlet: Inlet,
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
    let locks = inlet.1.clone();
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
            // Before anyone is told where the library is: no turn of this
            // run is saved yet, so the store's list is every chat that
            // can have a lock file and no holder. Told first, a chat could
            // be saved and let go between the list and the clearing, and
            // lose its file to a list that did not know it.
            tidy(&store, &locks).await;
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

/// Clears away the lock files of chats that were never saved, once as
/// the library starts.
///
/// A new chat has a lock file from the moment it is opened, and is saved
/// only with its first turn. So every chat in which nothing was said
/// would leave a file behind. The store is asked which chats it has, here
/// and not in a handler, and the files of the others that nobody holds
/// are removed on the pool for work that blocks.
async fn tidy(store: &ActorHandle, locks: &Locks) {
    let kept = match store.ask_with_timeout(store::list(), TIDY_WAIT).await {
        Ok(answer) => store::chats(&answer),
        Err(error) => {
            tracing::debug!(%error, "the store did not list the chats for tidying");
            None
        }
    };
    // With no list every lock file stays: a chat must not lose its lock
    // because the store was slow.
    let Some(kept) = kept else {
        return;
    };
    let cleared = locks.clear(kept).await;
    if cleared > 0 {
        tracing::debug!(
            cleared,
            "lock files of chats that were never saved are gone"
        );
    }
}

/// Waits, as the app closes, until the store has answered every change
/// the library has for it.
///
/// A change can take several steps: the first turn of a chat needs its
/// session made, the store's answer, and then the turn. Stopping the
/// actors in the middle would leave the rest unsaved, so the library is
/// told that the app is closing, behind everything already in its
/// mailbox, and says when nothing is left. What is not written by the
/// deadline is given up, and counted in the log.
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

/// What the window sends, and where a chat it wants deleted is locked.
type Inlet = (mpsc::UnboundedReceiver<Inbound>, Locks);

async fn start(
    parts: Parts,
    (runtime, host): (&mut ActorRuntime, &ActorHost),
    (inlet, locks): Inlet,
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
        carry(inlet, locks, library.clone(), carried),
        host.runtime().handle(),
    ));
    Ok((library, store, all_carried))
}

/// Carries what the person did from the window to the library, in order.
/// It follows the actor across a restart, because a handle names only one
/// incarnation. It says so when the app is closing and all of it has been
/// handed over.
///
/// A chat to delete is taken here first, so the library hears of a
/// deletion only for a chat no window has open.
async fn carry(
    mut inlet: mpsc::UnboundedReceiver<Inbound>,
    locks: Locks,
    library: SupervisedChild,
    carried: oneshot::Sender<()>,
) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        let Some(library) = library.current() else {
            tracing::warn!("no library is running to take an intent");
            continue;
        };
        match intent {
            LibraryIntent::Refresh => library.send(actor::Refresh).await,
            LibraryIntent::NoticeRead => library.send(actor::NoticeRead).await,
            LibraryIntent::RemainsRead => library.send(actor::RemainsRead).await,
            // A title is not part of what was said, so no window has to
            // let go of the chat for it.
            LibraryIntent::Rename { chat, title } => {
                library.send(actor::Rename { chat, title }).await;
            }
            LibraryIntent::ThinkOfDeleting(chat) => library.send(actor::Shares(chat)).await,
            LibraryIntent::Delete(chat) => match locks.claim(&chat).await {
                Claim::Held(hold) => {
                    let hold = Some(Arc::new(hold));
                    library.send(actor::Delete { chat, hold }).await;
                }
                Claim::Open => library.send(actor::DeleteRefused).await,
                Claim::Unprotected(why) => {
                    tracing::warn!(%why, %chat, "a chat is deleted without its lock");
                    library.send(actor::Delete { chat, hold: None }).await;
                }
            },
        }
    }
    // Nobody waiting means the actors are already stopping.
    let _ = carried.send(());
}
