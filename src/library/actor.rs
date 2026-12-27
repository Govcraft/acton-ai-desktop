//! The actor that owns the list of saved chats.
//!
//! It lists the chats, gives them titles and deletes them. What is said in
//! a chat is saved by the engine's own session of it, which goes to the
//! store itself: this actor hears that something was saved and reads the
//! list again. The window tells it what the person wants, and the store's
//! answers come back to it as messages. What to do about each is decided in
//! [`super::state`]; this file carries the decisions out.

use std::sync::Arc;

use acton_ai::memory::{OperationCompleted, SessionSummaryList};
use acton_ai::record::RecordsRemoved;
use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::*;

use super::id::ChatId;
use super::state::{Effect, Event, Keeps, LibraryState, LibraryView, Notice, Shared};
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
    /// Let go of this chat, which was read to go on with it: nobody does.
    LetGo(ChatId),
    /// Read the list again.
    Refresh,
    /// The notice has been read.
    NoticeRead,
    /// The person has read what is left of deleted chats.
    RemainsRead,
}

/// Delete this chat. The store has claimed it for this, so no window has it
/// open and none can open it until the store has answered.
#[acton_message]
pub(super) struct Delete(pub(super) ChatId);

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

/// Something that was said in an open chat could not be saved, and why.
#[acton_message]
pub(super) struct NotSaved(pub(super) Arc<str>);

/// Another window went on with a chat that is open here, which goes on as
/// one of its own.
#[acton_message]
pub(super) struct WentOn;

/// The app is closing. Everything the window sent is ahead of this in the
/// mailbox.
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
}

impl Default for Library {
    fn default() -> Self {
        Self {
            state: LibraryState::default(),
            feed: watch::Sender::new(LibraryView::default()),
            left: watch::Sender::new(Left::default()),
            closing: false,
            store: None,
        }
    }
}

/// A request on its way to the store, with this actor as the place its
/// answer comes back to.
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
        .mutate_on::<NotSaved>(|actor, ctx| {
            let NotSaved(why) = ctx.message().clone();
            Reply::pending(deliver(advance(actor, Event::NotSaved(why))))
        })
        .mutate_on::<WentOn>(|actor, _| {
            Reply::pending(deliver(advance(actor, Event::WentOnElsewhere)))
        })
        .mutate_on::<Delete>(|actor, ctx| {
            let Delete(chat) = ctx.message().clone();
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
        .map(|effect| {
            // The answer comes back to this actor's own mailbox.
            let envelope = actor.handle().create_envelope(Some(store.reply_address()));
            (envelope, effect)
        })
        .collect()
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
            Effect::Title { chat, title } => {
                envelope.send(store::title(&chat, title.as_deref())).await;
            }
            Effect::Delete(chat) => envelope.send(store::delete(&chat)).await,
            Effect::LetGo(chat) => envelope.send(store::release(&chat)).await,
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
