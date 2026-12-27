//! The actor that owns the list of saved chats.
//!
//! It is the only thing that asks the store to change anything. A session
//! tells it that a turn ended, the window tells it what the person wants,
//! and the store's answers come back to it as messages. What to do about
//! each is decided in [`super::state`]; this file carries the decisions
//! out.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use acton_ai::memory::{
    ConversationLoaded, OperationCompleted, SessionBranched, SessionCreated, SessionSummaryList,
    SessionTurnSaved,
};
use acton_ai::record::RecordsRemoved;
use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::*;

use super::hold::Hold;
use super::id::ChatId;
use super::state::{Branch, Effect, Event, Keeps, LibraryState, LibraryView, Notice, Shared, Turn};
use super::store;

/// What the person does about the saved chats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryIntent {
    /// Say which chats hold some of the same messages as this one, which
    /// the person thinks of deleting.
    ThinkOfDeleting(ChatId),
    /// Delete this chat. The window has asked whether they are sure.
    Delete(ChatId),
    /// Give this chat a title, or take its title away with `None`.
    Rename {
        /// The chat.
        chat: ChatId,
        /// The title.
        title: Option<Arc<str>>,
    },
    /// Read the list again.
    Refresh,
    /// The notice has been read.
    NoticeRead,
    /// The person has read what is left of deleted chats.
    RemainsRead,
}

/// Delete this chat. No window has it open, and `hold` keeps it that way
/// until the store has answered. `None` where chats cannot be locked.
#[acton_message]
pub(super) struct Delete {
    pub(super) chat: ChatId,
    pub(super) hold: Option<Arc<Hold>>,
}

/// A chat the person wants deleted is open in a window, so it stays.
#[acton_message]
pub(super) struct DeleteRefused;

/// Which chats hold some of the same messages as this one?
#[acton_message]
pub(super) struct Shares(pub(super) ChatId);

/// The store's answer to [`Shares`].
#[acton_message]
struct Found(Shared);

/// Give this chat a title, or take its title away.
#[acton_message]
pub(super) struct Rename {
    pub(super) chat: ChatId,
    pub(super) title: Option<Arc<str>>,
}

/// Read the list again.
#[acton_message]
pub(super) struct Refresh;

/// The notice has been read.
#[acton_message]
pub(super) struct NoticeRead;

/// The person has read what is left of deleted chats.
#[acton_message]
pub(super) struct RemainsRead;

/// A turn of a chat ended, however it ended. Sent by the chat's session.
#[acton_message]
pub struct TurnEnded(pub Turn);

/// Asks for word once everything that was sent before this is saved.
#[acton_message]
pub(super) struct CatchUp;

/// Everything that was sent before the question is saved, or was refused.
#[acton_message]
pub(super) struct CaughtUp;

impl Request for CatchUp {
    type Response = CaughtUp;
}

/// Has a chat go on from an earlier message. Sent by whoever has the chat
/// open, once nothing writes to it any more.
#[acton_message]
pub(super) struct GoBack(pub(super) Branch);

/// What became of a [`GoBack`].
#[acton_message]
pub(super) struct WentBack {
    pub(super) result: Result<(), Arc<str>>,
}

impl Request for GoBack {
    type Response = WentBack;
}

/// The app is closing. Everything the window and the sessions sent is
/// ahead of this in the mailbox.
#[acton_message]
pub(super) struct Closing;

/// How much is still on its way to the store, for whoever waits to close
/// the app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Left {
    /// The changes the store has not answered or not been asked for.
    pub(super) unfinished: usize,
    /// Whether the library has heard that the app is closing. Until then
    /// more may still be in its mailbox.
    pub(super) closing: bool,
}

/// The library's first message to each of its incarnations.
#[acton_message]
struct Up;

/// What a library starts with.
#[derive(Clone, Debug)]
pub(super) struct Parts {
    /// The store, with its file open.
    pub(super) store: ActorHandle,
    /// Whether the chats outlive the app.
    pub(super) keeps: Keeps,
    /// What opening the store did that the person should hear of.
    pub(super) told: Option<Notice>,
    /// Where the window reads the list from.
    pub(super) feed: watch::Sender<LibraryView>,
    /// Where the library says how much is still on its way to the store.
    pub(super) left: watch::Sender<Left>,
}

/// The saved chats and what is on its way to the store.
#[acton_actor(no_default)]
pub(super) struct Library {
    state: LibraryState,
    feed: watch::Sender<LibraryView>,
    left: watch::Sender<Left>,
    /// Whether the app is closing.
    closing: bool,
    store: Option<ActorHandle>,
    /// The chats being deleted, each held so that no window opens one
    /// before the store has answered.
    deleting: HashMap<ChatId, Arc<Hold>>,
    /// Who waits for word that everything is saved, in the order they
    /// asked, which is the order they are answered in.
    catching_up: VecDeque<OutboundEnvelope>,
    /// The same for who asked for a going back.
    going_back: VecDeque<OutboundEnvelope>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            state: LibraryState::default(),
            feed: watch::Sender::new(LibraryView::default()),
            left: watch::Sender::new(Left::default()),
            closing: false,
            store: None,
            deleting: HashMap::new(),
            catching_up: VecDeque::new(),
            going_back: VecDeque::new(),
        }
    }
}

/// A request on its way to the store, with this actor as the place its
/// answer comes back to, or an answer on its way to who asked.
type Asked = (OutboundEnvelope, Effect);

/// Sets up a library: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation. One that had to be
/// started again reads the list afresh. A change the last one was waiting
/// for is not asked for twice: the store has it or said why not, and the
/// list shows which. Changes that had not gone out yet went with the last
/// incarnation, and the person is told how many.
pub(super) fn configure(library: &mut ManagedActor<Idle, Library>, parts: &Parts) {
    // What the incarnation before this one last said was on its way.
    let interrupted = parts.left.borrow().unfinished;
    let told = told_at_start(interrupted, parts.told.clone());
    library.model.feed = parts.feed.clone();
    library.model.left = parts.left.clone();
    library.model.state = LibraryState::new(parts.keeps).telling(told);
    library.model.store = Some(parts.store.clone());

    // Every handler changes the state, so every one takes its turn. What
    // it waits for is handing its requests to the store's mailbox, never
    // an answer.
    library
        .mutate_on::<Up>(|actor, _| Reply::pending(deliver(advance(actor, Event::Started))))
        .mutate_on::<TurnEnded>(|actor, ctx| {
            let TurnEnded(turn) = ctx.message().clone();
            Reply::pending(deliver(advance(actor, Event::TurnEnded(turn))))
        })
        .mutate_on::<Delete>(|actor, ctx| {
            let Delete { chat, hold } = ctx.message().clone();
            if let Some(hold) = hold {
                actor.model.deleting.insert(chat.clone(), hold);
            }
            Reply::pending(deliver(advance(actor, Event::DeleteAsked(chat))))
        })
        .mutate_on::<DeleteRefused>(|actor, _| {
            Reply::pending(deliver(advance(actor, Event::DeleteRefused)))
        })
        // The answer does not say which chat it is about, so a tracked task
        // of its own waits for it.
        .act_on::<Shares>(|actor, ctx| {
            let Some(store) = actor.model.store.clone() else {
                return Reply::ready();
            };
            let Shares(chat) = ctx.message().clone();
            let library = actor.handle().clone();
            drop(actor.handle().tracker().spawn(async move {
                match store::shared(&store, chat).await {
                    Ok(shared) => library.send(Found(shared)).await,
                    Err(why) => tracing::warn!(%why, "it is not known which chats share messages"),
                }
            }));
            Reply::ready()
        })
        .mutate_on::<Found>(|actor, ctx| {
            let Found(shared) = ctx.message().clone();
            Reply::pending(deliver(advance(actor, Event::SharedFound(shared))))
        })
        .mutate_on::<Rename>(|actor, ctx| {
            let Rename { chat, title } = ctx.message().clone();
            Reply::pending(deliver(advance(actor, Event::RenameAsked { chat, title })))
        })
        .mutate_on::<Refresh>(|actor, _| Reply::pending(deliver(advance(actor, Event::Refresh))))
        .mutate_on::<CatchUp>(|actor, ctx| {
            actor.model.catching_up.push_back(ctx.reply_envelope());
            Reply::pending(deliver(advance(actor, Event::CatchUpAsked)))
        })
        .mutate_on::<GoBack>(|actor, ctx| {
            let GoBack(branch) = ctx.message().clone();
            actor.model.going_back.push_back(ctx.reply_envelope());
            Reply::pending(deliver(advance(actor, Event::BranchAsked(branch))))
        })
        .mutate_on::<SessionBranched>(|actor, ctx| {
            let branched = match &ctx.message().result {
                Ok(_) => Ok(()),
                Err(error) => Err(store::why(error)),
            };
            Reply::pending(deliver(advance(actor, Event::Done(branched))))
        })
        .mutate_on::<Closing>(|actor, _| {
            actor.model.closing = true;
            tell_left(actor);
            Reply::ready()
        })
        .mutate_on::<NoticeRead>(|actor, _| {
            Reply::pending(deliver(advance(actor, Event::NoticeRead)))
        })
        .mutate_on::<RemainsRead>(|actor, _| {
            Reply::pending(deliver(advance(actor, Event::RemainsRead)))
        })
        .mutate_on::<SessionSummaryList>(|actor, ctx| {
            let listed = ctx
                .message()
                .result
                .clone()
                .map(|sessions| sessions.into_iter().filter_map(store::listed).collect())
                .map_err(|error| store::why(&error));
            Reply::pending(deliver(advance(actor, Event::Listed(listed))))
        })
        .mutate_on::<SessionCreated>(|actor, ctx| {
            let created = ctx
                .message()
                .result
                .clone()
                .map_err(|error| store::why(&error));
            Reply::pending(deliver(advance(actor, Event::Created(created))))
        })
        // Only the library's own count comes back here. A window that
        // reads a chat asks the store itself and gets its own answer.
        .mutate_on::<ConversationLoaded>(|actor, ctx| {
            let counted = store::questions(ctx.message());
            Reply::pending(deliver(advance(actor, Event::Counted(counted))))
        })
        .mutate_on::<SessionTurnSaved>(|actor, ctx| {
            let saved = ctx
                .message()
                .result
                .clone()
                .map(drop)
                .map_err(|error| store::why(&error));
            Reply::pending(deliver(advance(actor, Event::Done(saved))))
        })
        // The store answers a deletion and a title with this. One change
        // is out at a time, so the answer is always that one's.
        .mutate_on::<OperationCompleted>(|actor, ctx| {
            let done = ctx
                .message()
                .result
                .clone()
                .map_err(|error| store::why(&error));
            Reply::pending(deliver(advance(actor, Event::Done(done))))
        })
        // Told to everyone once a chat is deleted: what became of all that
        // was kept beside it. Only what is left is worth a word.
        .mutate_on::<RecordsRemoved>(|actor, ctx| {
            let left = &ctx.message().left;
            if left.is_empty() {
                return Reply::ready();
            }
            let left = left
                .iter()
                .map(|error| Arc::from(error.to_string()))
                .collect();
            Reply::pending(deliver(advance(actor, Event::Remains(left))))
        });

    // The window may already be open, so say at once what is known, and
    // then read the list. No chat is deleted before that, so nothing that
    // is told about one is missed.
    library.after_start(|actor| {
        actor.model.feed.send_replace(actor.model.state.view());
        tell_left(actor);
        let handle = actor.handle().clone();
        Reply::pending(async move {
            handle.subscribe::<RecordsRemoved>().await;
            handle.send(Up).await;
        })
    });
}

/// What a library says first. One that takes over from an incarnation
/// that failed with changes on their way says how many: that matters more
/// than how the store was opened.
fn told_at_start(interrupted: usize, opened: Option<Notice>) -> Option<Notice> {
    if interrupted > 0 {
        Some(Notice::Interrupted(interrupted))
    } else {
        opened
    }
}

/// Says how much is still on its way to the store.
fn tell_left(actor: &ManagedActor<Started, Library>) {
    actor.model.left.send_replace(Left {
        unfinished: actor.model.state.unfinished(),
        closing: actor.model.closing,
    });
}

/// Feeds one event to the state machine and publishes the result. Returns
/// what there is to ask the store.
fn advance(actor: &mut ManagedActor<Started, Library>, event: Event) -> Vec<Asked> {
    let effects = actor.model.state.apply(event);
    actor.model.feed.send_replace(actor.model.state.view());
    tell_left(actor);
    let Some(store) = actor.model.store.clone() else {
        return Vec::new();
    };
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::LetGo { chat, gone } => {
                let_go(actor, &chat, gone);
                None
            }
            // An answer goes to whoever asked first.
            effect @ Effect::CaughtUp => {
                let asked = actor.model.catching_up.pop_front()?;
                Some((asked, effect))
            }
            effect @ Effect::Branched(_) => {
                let asked = actor.model.going_back.pop_front()?;
                Some((asked, effect))
            }
            effect => {
                // The answer comes back to this actor's own mailbox.
                let envelope = actor.handle().create_envelope(Some(store.reply_address()));
                Some((envelope, effect))
            }
        })
        .collect()
}

/// Lets go of a chat whose deletion was answered. One that is gone takes
/// its lock file with it, which is work on the disk: a tracked task does
/// it, while the chat is still held, so nobody takes the chat in between.
fn let_go(actor: &mut ManagedActor<Started, Library>, chat: &ChatId, gone: bool) {
    let Some(hold) = actor.model.deleting.remove(chat) else {
        return;
    };
    if !gone {
        return;
    }
    let Ok(hold) = Arc::try_unwrap(hold) else {
        return;
    };
    drop(actor.handle().tracker().spawn(async move {
        if let Err(error) = runtime::task::spawn_blocking(move || hold.retire()).await {
            tracing::debug!(?error, "a deleted chat's lock file stays");
        }
    }));
}

/// Hands the store its requests, in order.
///
/// The one thing a handler of this actor waits for: room in the store's
/// mailbox. One change is out at a time, so neither mailbox is ever near
/// full, and this never waits for an answer.
async fn deliver(asked: Vec<Asked>) {
    for (envelope, effect) in asked {
        match effect {
            Effect::List => envelope.send(store::list()).await,
            Effect::Create {
                chat,
                conversation,
                prompt,
                folder,
            } => {
                envelope
                    .send(store::create(
                        &chat,
                        conversation,
                        &prompt,
                        folder.as_deref(),
                    ))
                    .await;
            }
            Effect::Title { chat, title } => {
                envelope.send(store::title(&chat, title.as_deref())).await;
            }
            Effect::Count(conversation) => envelope.send(store::said(conversation)).await,
            Effect::Save {
                conversation,
                turn,
                question,
            } => {
                envelope
                    .send(store::save(conversation, turn, question))
                    .await;
            }
            Effect::Branch(branch) => envelope.send(store::branch(branch)).await,
            Effect::Release(chat) => envelope.send(store::release(&chat)).await,
            Effect::CaughtUp => envelope.send(CaughtUp).await,
            Effect::Branched(result) => envelope.send(WentBack { result }).await,
            Effect::Delete(chat) => envelope.send(store::delete(&chat)).await,
            // Carried out before anything was handed over.
            Effect::LetGo { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_that_takes_over_says_what_the_last_one_left_unfinished() {
        let copied = Some(Notice::CopiedFirst(Arc::from("/home/dana/chats.copy.db")));
        // The first library has nothing behind it.
        assert_eq!(told_at_start(0, None), None);
        assert_eq!(told_at_start(0, copied.clone()), copied);
        // One started again after a failure does.
        assert_eq!(told_at_start(2, copied), Some(Notice::Interrupted(2)));
    }
}
