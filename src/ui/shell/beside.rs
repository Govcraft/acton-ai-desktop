//! Going to another chat in the engine that runs.
//!
//! The chat is opened first, while the window still shows the one the person
//! is in, so one that cannot be opened costs them nothing. Then the window
//! turns to it, and the other goes on without them until its work is done.
//! What takes another engine, as a chat from another folder does, is not
//! gone to here. The window asks about that first when something would stop.

use std::path::Path;
use std::sync::Arc;

use acton_ai::config::conversation::ConversationSettings;
use acton_ai::input::SavedUnsent;
use acton_ai::providers::ProviderInfo;
use gpui_kit::prelude::*;
use gpui_kit::{AsyncWindowContext, Context, Entity, WeakEntity, Window};

use super::super::put_by::OfTheKept;
use super::super::window::TurnedFrom;
use super::{Brought, Shell, Unsaid, WrittenIn, behind, put_by, taken};
use crate::catalog::Wanted;
use crate::engine::{Carried, Engine, Next, Source, chat_folder};
use crate::library::{ChatId, LibraryIntent, Listed, NotOpened, OpenChat, Reopened, Shelf};
use crate::models::Place;
use crate::open_chats::{Chat, Chats, OpenId, Seen, Stands, Unopened};
use crate::own_model::{OpensHere, opens_here};
use crate::ui::ChatWindow;

/// The chat to go to.
pub(super) enum To {
    /// One with nothing in it.
    New,
    /// One the engine knows, as the list of saved ones has it.
    Known(Listed),
    /// One that is open in the engine.
    Open(OpenId),
    /// A saved one that was read, and how it is opened here.
    Read(Box<Reopened>, OpensHere),
}

/// What a chat still waits for when the person turns away from it, for the
/// window that shows it next.
#[derive(Clone, Debug, Default)]
pub(in crate::ui) struct Awaits {
    /// The model it had, which is to join the engine.
    pub(in crate::ui) joins_again: Option<Wanted>,
    /// The name of the model it had, which is gone.
    pub(in crate::ui) gone: Option<String>,
    /// Where it was let through for.
    pub(in crate::ui) at: Option<Place>,
}

impl From<OpensHere> for Awaits {
    fn from(opens: OpensHere) -> Self {
        Self {
            joins_again: opens.joins_again,
            gone: opens.gone,
            at: None,
        }
    }
}

/// A chat that is open now, and what its window has to know of it.
struct Came {
    chat: Chat,
    awaits: Awaits,
}

/// A chat that is open, and what was written in it.
struct Shows {
    came: Came,
    /// Where it was let through for, if it was read and asked about.
    opens_at: Option<Place>,
    written_in: WrittenIn,
    brought: Brought,
}

/// Why the window stays where it is.
enum Stays {
    /// The engine that runs cannot take the chat.
    NeedsAnEngine,
    /// It could not be opened.
    Unopened(Unopened),
}

impl From<Unopened> for Stays {
    fn from(why: Unopened) -> Self {
        Self::Unopened(why)
    }
}

/// The way to a chat, for the workers that chats run on.
struct Way {
    chats: Chats,
    shelf: Shelf,
    source: Source,
    listed: Vec<ProviderInfo>,
    /// The new chat, for a person who wants one.
    new: OpenChat,
}

impl Way {
    async fn to(self, to: To) -> Result<Came, Stays> {
        match to {
            To::New => {
                let next = Next::of(self.source, ConversationSettings::default()).await;
                let opens = opens_here(next.own(), &next.comes, next.effort(), &self.listed);
                let opens = opens.ok_or(Stays::NeedsAnEngine)?;
                let carried = Carried {
                    saved: Some(self.new),
                    ..Carried::default()
                };
                open(&self.chats, carried, opens).await
            }
            To::Read(reopened, opens) => open(&self.chats, Carried::from(*reopened), opens).await,
            To::Known(listed) => {
                let chat = self.chats.open_saved(&self.shelf, &listed).await?;
                Ok(self.came(chat).await)
            }
            To::Open(id) => {
                let is_there = self.chats.show(&id).await;
                let now = self.chats.watch().borrow().clone();
                let chat = now.opened(&id).filter(|_| is_there);
                let chat = chat.map(|one| one.chat.clone());
                let chat = chat.ok_or(Unopened::Store(NotOpened::Gone))?;
                Ok(self.came(chat).await)
            }
        }
    }

    /// A chat that the engine has. One that failed, or that was just closing,
    /// has been opened anew, and no window knows that its model is missing.
    /// Where one does, what it [knows](Shell::awaited) counts.
    async fn came(self, chat: Chat) -> Came {
        let misses = Next::misses(&chat, self.source, &self.listed).await;
        let awaits = misses.map(Awaits::from).unwrap_or_default();
        Came { chat, awaits }
    }
}

/// Opens a chat that nobody has open.
async fn open(chats: &Chats, carried: Carried, opens: OpensHere) -> Result<Came, Stays> {
    let own = opens.own.clone();
    let chat = chats.open(Carried { own, ..carried }).await?;
    let awaits = opens.into();
    Ok(Came { chat, awaits })
}

impl From<Unsaid> for Brought {
    /// For a window that works in the folder it was written in.
    fn from(written: Unsaid) -> Self {
        Self {
            draft: written.text,
            dropped: written.dropped,
            pictures: written.pictures,
            names: written.names,
            ..Self::default()
        }
    }
}

/// What was written in a chat, for the window that shows it next.
///
/// What the text names behind an `@` was picked in the folder it was written
/// in. When that is not `here` the disk is asked, and it may be a slow one.
pub(super) async fn words(
    written: Unsaid,
    back: Option<OfTheKept>,
    here: Option<&Path>,
    cx: &mut AsyncWindowContext,
) -> Brought {
    let before = written.folder.clone();
    let looking = (before.is_some() && before.as_deref() != here).then(|| {
        let (text, mentions) = (written.text.clone(), written.mentions.clone());
        cx.background_spawn(async move { taken(&text, &mentions, before.as_deref()) })
    });
    let mut brought = Brought {
        back,
        ..Brought::from(written)
    };
    if let Some(looking) = looking {
        brought.takes(looking.await);
    }
    brought
}

impl Shell {
    /// Whether the engine has the saved chat `id` in its list, however it
    /// stands. Nobody else may read it then.
    pub(super) fn is_known(chat: &ChatWindow, id: &ChatId) -> bool {
        let chats = chat.engine().map(Engine::chats);
        chats.is_some_and(|chats| chats.watch().borrow().saved(id).is_some())
    }

    /// Goes from `chat` to another one in the engine that runs.
    pub(super) fn go_beside(
        &mut self,
        chat: &Entity<ChatWindow>,
        to: To,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = chat.read(cx).engine().filter(|_| !self.picking);
        let Some(engine) = engine else {
            if let To::Read(reopened, _) = to {
                self.let_go(&reopened);
            }
            return;
        };
        let chats = engine.chats();
        let read = match &to {
            To::Read(reopened, _) => Some(reopened.chat.id().clone()),
            _ => None,
        };
        // Nobody answers in a chat that failed, so what still waited in it is
        // with what was kept of its box.
        let is_over = {
            let now = chats.watch();
            let now = now.borrow();
            let one = match &to {
                To::Known(listed) => now.saved(&listed.id),
                _ => None,
            };
            one.is_some_and(|one| one.stands == Stands::Failed)
        };
        let is_new = matches!(to, To::New);
        // No other chat was looked at, and what the window says here can be
        // about one that did not open.
        let opens_at = read.as_ref().and_then(|_| chat.read(cx).opens_at());
        let shelf = self.start.library.shelf.clone();
        let way = Way {
            chats: chats.clone(),
            source: self.start.source.clone(),
            listed: engine.listed(),
            new: shelf.new_chat(chat_folder(&self.start.folder)),
            shelf,
        };
        self.picking = true;
        // The chat before is let go of first, or it would be taken for one
        // that the person is still in.
        let settling = self.settling.take();
        let going = self.start.workers.spawn(async move {
            if let Some(settling) = settling {
                let _ = settling.await;
            }
            way.to(to).await
        });
        let chat = chat.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let came = going.await.unwrap_or_else(|error| {
                Err(Unopened::Failed(Arc::from(error.to_string().as_str())).into())
            });
            let came = match came {
                Ok(came) => came,
                Err(why) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.stays(&chat, read, &why, window, cx);
                    });
                    return;
                }
            };
            let to = came.chat.saved_as().filter(|_| !is_new).cloned();
            let kept = came.chat.bridge().feed.latest().unsent.here;
            let brought = Self::words_of(&this, &to, kept, is_over, cx).await;
            let shows = Shows {
                came,
                opens_at,
                written_in: to,
                brought,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.arrives(&chat, &chats, shows, window, cx);
            });
        })
        .detach();
    }

    /// What was written in the chat `to`: what the window has put by, or
    /// else what the engine kept.
    async fn words_of(
        this: &WeakEntity<Self>,
        to: &WrittenIn,
        kept: Option<Arc<SavedUnsent>>,
        is_over: bool,
        cx: &mut AsyncWindowContext,
    ) -> Brought {
        let known = this.update(cx, |this, _| {
            let folder = this.start.folder.as_ref().ok().cloned();
            (this.put_by.of(to).cloned(), folder)
        });
        let Ok((by_hand, here)) = known else {
            return Brought::default();
        };
        let kept = kept.filter(|kept| !kept.unsent.is_empty());
        let by_hand = by_hand.filter(|_| !is_over || kept.is_none());
        let (written, back) = match (by_hand, kept) {
            (Some(written), _) => (written, None),
            (None, Some(kept)) => (Unsaid::from(&kept.unsent), Some(put_by::back(&kept))),
            (None, None) => return Brought::default(),
        };
        words(written, back, here.as_deref(), cx).await
    }

    /// The window stays with the chat it has.
    fn stays(
        &mut self,
        chat: &WeakEntity<ChatWindow>,
        read: Option<ChatId>,
        why: &Stays,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picking = false;
        if let Some(read) = read {
            self.start.library.intents.send(LibraryIntent::LetGo(read));
        }
        let _ = chat.update(cx, |chat, cx| match why {
            Stays::NeedsAnEngine => chat.needs_an_engine(cx),
            Stays::Unopened(Unopened::Store(why)) => chat.not_opened(why, window, cx),
            Stays::Unopened(Unopened::Failed(why)) => {
                chat.not_opened(&NotOpened::Unread(why.to_string()), window, cx);
            }
        });
    }

    /// Turns the window to a chat that is open now, and lets go of the one
    /// it had.
    fn arrives(
        &mut self,
        chat: &WeakEntity<ChatWindow>,
        chats: &Chats,
        shows: Shows,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picking = false;
        let Shows {
            came: Came { chat: next, awaits },
            opens_at,
            written_in: to,
            brought,
        } = shows;
        let id = next.id().clone();
        let now = chats.watch().borrow().clone();
        let seen = now
            .opened(&id)
            .map(|one| one.seen.clone())
            .unwrap_or_default();
        let turned = chat.update(cx, |chat, cx| {
            if *chat.id() == id {
                chat.is_there_already(cx);
                return None;
            }
            Some(chat.turn_away(cx))
        });
        let from = match turned {
            Ok(None) => return,
            Ok(Some(Some(from))) => from,
            // The window is closing, or the engine stops for another one.
            Ok(Some(None)) | Err(_) => {
                self.lets_go_of(chats, id, seen, None);
                return;
            }
        };
        let TurnedFrom {
            shutdown,
            id: left,
            seen: seen_before,
            running,
            tools,
            awaits: before,
            setting,
            written_in,
            written,
        } = from;
        let along = self.put_by.turns(written_in, written, &to);
        let brought = along.map_or(brought, Brought::from);
        self.awaited.retain(|id, _| now.opened(id).is_some());
        let awaits = self.awaited.remove(&id).unwrap_or(awaits);
        self.awaited.insert(left.clone(), before);
        self.brought = Brought {
            at: awaits.at.clone().or(opens_at),
            setting,
            ..brought
        };
        let saved = next.saved_as().cloned();
        let behind = behind(&next, shutdown, running, tools, awaits, seen);
        self.screen = self.chat_window(behind, saved, window, cx);
        self.lets_go_of(chats, left, seen_before, Some(id));
        cx.notify();
    }

    /// Lets the chat `left` go on without the person, who is in `now`.
    fn lets_go_of(&mut self, chats: &Chats, left: OpenId, seen: Seen, now: Option<OpenId>) {
        let chats = chats.clone();
        let before = self.settling.take();
        self.settling = Some(self.start.workers.spawn(async move {
            if let Some(before) = before {
                let _ = before.await;
            }
            if let Some(now) = now {
                chats.show(&now).await;
            }
            chats.let_go(&left, seen).await;
        }));
    }
}
