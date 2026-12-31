//! Going to another chat, in whatever folder it works.
//!
//! The chat is opened first, while the window still shows the one the person
//! is in, so one that cannot be opened costs them nothing. Then the window
//! turns to it, with the folder, the settings and the files of the engine it
//! is in, and the other goes on without them until its work is done.
//!
//! An engine that has to start for it takes a while. The person can stay
//! where they are meanwhile, and what they went to is let go of when it
//! comes. Where a chat needs another engine than the one that runs in its
//! folder, that one is replaced only when nothing in it would be lost. Else
//! the window says what is in the way.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::config::conversation::ConversationSettings;
use acton_ai::input::SavedUnsent;
use gpui_kit::prelude::*;
use gpui_kit::{App, AsyncWindowContext, Context, Entity, WeakEntity, Window};

use super::super::put_by::OfTheKept;
use super::super::setup::Elsewhere;
use super::super::window::{TurnedFrom, name_of};
use super::{Brought, Screen, Shell, Unsaid, WrittenIn, behind, chrome, put_by, taken};
use crate::catalog::Wanted;
use crate::engine::Carried;
use crate::engines::{Came, Engines, GoTo, NotHere, ToOpen, Way, Wish};
use crate::library::{ChatId, LibraryIntent, Listed, NotOpened, Reopened};
use crate::models::Place;
use crate::open_chats::{Chats, OpenId, Seen, Stands, Unopened};
use crate::trust::Folder;
use crate::ui::ChatWindow;

/// The chat to go to.
pub(super) enum To {
    /// One with nothing in it, in the folder the window is in.
    New,
    /// One with nothing in it, in this folder or without tools.
    Folder(Folder),
    /// One that is open, as the list of saved ones has it.
    Known(Box<Listed>),
    /// One that is open.
    Open(OpenId),
    /// A saved one that was read, with the folder it works in when that is
    /// another one than the window is in.
    Read(Box<Reopened>, Option<PathBuf>),
    /// The page with the kept questions of this folder, in whatever chat is
    /// open there, or a new one.
    Kept(Folder),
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

impl Awaits {
    /// What a chat waits for that was just opened.
    pub(super) fn of(came: &Came) -> Self {
        Self {
            joins_again: came.joins_again.clone(),
            gone: came.gone.clone(),
            at: None,
        }
    }
}

/// A way to another chat, while the person is still in the one they leave.
#[derive(Clone)]
struct Trip {
    to: GoTo,
    /// The saved chat that was read for it, which is held until it is open.
    read: Option<ChatId>,
    /// Whether it is a chat with nothing in it.
    is_new: bool,
    /// Whether nobody answers in it any more.
    is_over: bool,
    /// Where it was let through for, if it was read and asked about.
    opens_at: Option<Place>,
    /// Whether the page with the kept questions is shown there.
    shows_kept: bool,
}

/// A chat that is open now, and what was written in it.
struct Shows {
    came: Came,
    opens_at: Option<Place>,
    /// Whether it is a saved one the window has just read.
    was_read: bool,
    shows_kept: bool,
    written_in: WrittenIn,
    brought: Brought,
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
    /// Whether the engines have the saved chat `id` in their list, however it
    /// stands. Nobody else may read it then.
    pub(super) fn is_known(&self, id: &ChatId) -> bool {
        let chats = self.engines.as_ref().map(Engines::chats);
        chats.is_some_and(|chats| chats.borrow().saved(id).is_some())
    }

    /// Goes from `chat` to another one.
    pub(super) fn go_beside(
        &mut self,
        chat: &Entity<ChatWindow>,
        to: To,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let way = self.engines.as_ref().map(Engines::way);
        let is_free = !self.picking && self.on_its_way.is_none();
        let way = way.filter(|_| is_free && chat.read(cx).engine().is_some());
        let Some(way) = way else {
            if let To::Read(reopened, _) = to {
                self.let_go(&reopened);
            }
            return;
        };
        let trip = self.trip(&way, to, chat.read(cx).opens_at());
        self.sets_out(chat, way, trip, window, cx);
    }

    /// What is to be opened for a chat to go to. `opens_at` is where the
    /// window let one through for.
    fn trip(&self, way: &Way, to: To, opens_at: Option<Place>) -> Trip {
        let chats = self.engines.as_ref().map(Engines::chats);
        let now = chats.map(|chats| chats.borrow().clone());
        let now = now.unwrap_or_default();
        let here = &self.start.folder;
        let source = self.start.source.clone();
        let to_go = |to: GoTo| Trip {
            to,
            read: None,
            is_new: false,
            is_over: false,
            opens_at: None,
            shows_kept: false,
        };
        match to {
            To::New => Trip {
                is_new: true,
                ..to_go(GoTo::Wish(self.start.first()))
            },
            To::Folder(folder) => Trip {
                is_new: true,
                ..to_go(GoTo::Wish(
                    self.start.new_in(&folder, ConversationSettings::default()),
                ))
            },
            To::Open(id) => to_go(GoTo::Open(id, source)),
            To::Known(listed) => {
                let one = now.saved(&listed.id);
                let engines = way.watch();
                let there = one.and_then(|one| {
                    let engines = engines.borrow();
                    Some(engines.with(one.chat.engine())?.0.clone())
                });
                // Nobody answers in a chat that failed, so what still waited
                // in it is with what was kept of its box.
                let is_over = one.is_some_and(|one| one.stands == Stands::Failed);
                let shelf = self.start.library.shelf.clone();
                Trip {
                    is_over,
                    ..to_go(GoTo::Wish(Wish {
                        source,
                        folder: there.unwrap_or_else(|| here.clone()),
                        chat: ToOpen::Saved(shelf, listed),
                    }))
                }
            }
            To::Read(reopened, elsewhere) => {
                let read = Some(reopened.chat.id().clone());
                let wish = self.goes_on_here(*reopened);
                let folder = elsewhere.map_or_else(|| here.clone(), Ok);
                Trip {
                    read,
                    opens_at,
                    ..to_go(GoTo::Wish(Wish { folder, ..wish }))
                }
            }
            To::Kept(folder) => {
                let there = way.watch().borrow().in_folder(&folder).cloned();
                let engine = there.as_ref().map(|opened| opened.engine.id().clone());
                let mut open = now.chats.iter().rev();
                let open = open.find(|one| {
                    Some(one.chat.engine()) == engine.as_ref() && one.stands != Stands::Failed
                });
                let go = match open {
                    Some(one) => to_go(GoTo::Open(one.chat.id().clone(), source)),
                    // With the model the last chat had there. The engine has
                    // that one for sure, and stays.
                    None => {
                        let last = there.map(|opened| opened.engine.carried().own);
                        Trip {
                            is_new: true,
                            ..to_go(GoTo::Wish(
                                self.start.new_in(&folder, last.unwrap_or_default()),
                            ))
                        }
                    }
                };
                Trip {
                    shows_kept: true,
                    ..go
                }
            }
        }
    }

    /// A saved chat that was read, in the folder the window is in.
    pub(super) fn goes_on_here(&self, reopened: Reopened) -> Wish {
        let id = reopened.chat.id().clone();
        let mut carried = Carried::from(reopened);
        // What it gave back when it closed without the person.
        let chats = self.engines.as_ref().map(Engines::chats);
        let now = chats.as_ref().map(|chats| chats.borrow());
        if let Some(done) = now.as_ref().and_then(|now| now.done(&id)) {
            carried.returned = Arc::clone(&done.returned);
            carried.not_taken = done.not_taken.clone();
        }
        Wish {
            source: self.start.source.clone(),
            folder: self.start.folder.clone(),
            chat: carried.into(),
        }
    }

    /// Has the chat opened on the workers, and turns to it when it is.
    fn sets_out(
        &mut self,
        chat: &Entity<ChatWindow>,
        way: Way,
        trip: Trip,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trips += 1;
        let number = self.trips;
        self.on_its_way = Some(number);
        let starts = match &trip.to {
            GoTo::Open(..) => None,
            GoTo::Anew(wish) => Some(&wish.folder),
            GoTo::Wish(wish) => {
                let runs = way.watch().borrow().in_folder(&wish.folder).is_some();
                (!runs).then_some(&wish.folder)
            }
        };
        chat.update(cx, |chat, cx| chat.is_leaving_for(starts, cx));
        // The chat before is let go of first, or it would be taken for one
        // that the person is still in.
        let settling = self.settling.take();
        let to = trip.to.clone();
        let going = self.start.workers.spawn(async move {
            if let Some(settling) = settling {
                let _ = settling.await;
            }
            way.go_to(to).await
        });
        let chat = chat.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let came = going.await.unwrap_or_else(|error| {
                let why = Arc::from(error.to_string().as_str());
                Err(NotHere::Unopened(Unopened::Failed(why)))
            });
            let came = match came {
                Ok(came) => came,
                Err(why) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.stays(&chat, number, trip, why, window, cx);
                    });
                    return;
                }
            };
            let here = came.folder.as_ref().ok().cloned();
            let to = came.chat.saved_as().filter(|_| !trip.is_new).cloned();
            let kept = came.chat.bridge().feed.latest().unsent.here;
            let brought = Self::words_of(&this, &to, kept, trip.is_over, here.as_deref(), cx).await;
            let along = Self::goes_along(&chat, &to, here.as_deref(), cx).await;
            let shows = Shows {
                came,
                opens_at: trip.opens_at,
                was_read: trip.read.is_some(),
                shows_kept: trip.shows_kept,
                written_in: to,
                brought: along.unwrap_or(brought),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.arrives(&chat, number, shows, window, cx);
            });
        })
        .detach();
    }

    /// The person stays in `chat` after all. What they went to opens all the
    /// same, and is let go of then.
    pub(super) fn gives_up(&mut self, chat: &Entity<ChatWindow>, cx: &mut Context<Self>) {
        if self.on_its_way.take().is_some() {
            chat.update(cx, ChatWindow::is_there_already);
        }
    }

    /// What was written in the chat the window leaves, where that goes along
    /// to the chat `to`, as for a chat that nothing was said in. The person
    /// can go on writing while the disk is asked about the names in it.
    async fn goes_along(
        chat: &WeakEntity<ChatWindow>,
        to: &WrittenIn,
        here: Option<&Path>,
        cx: &mut AsyncWindowContext,
    ) -> Option<Brought> {
        loop {
            let written = chat
                .update(cx, |chat, cx| {
                    (chat.written_in() == *to).then(|| chat.in_the_box(cx))
                })
                .ok()
                .flatten()
                .filter(|written| !written.is_nothing())?;
            let text = written.text.clone();
            let brought = words(written, None, here, cx).await;
            let is_same = chat.update(cx, |chat, cx| chat.in_the_box(cx).text == text);
            if is_same.unwrap_or(true) {
                return Some(brought);
            }
        }
    }

    /// What was written in the chat `to`: what the window has put by, or
    /// else what the engine kept.
    async fn words_of(
        this: &WeakEntity<Self>,
        to: &WrittenIn,
        kept: Option<Arc<SavedUnsent>>,
        is_over: bool,
        here: Option<&Path>,
        cx: &mut AsyncWindowContext,
    ) -> Brought {
        let by_hand = this.update(cx, |this, _| this.put_by.of(to).cloned());
        let Ok(by_hand) = by_hand else {
            return Brought::default();
        };
        let kept = kept.filter(|kept| !kept.unsent.is_empty());
        let by_hand = by_hand.filter(|_| !is_over || kept.is_none());
        let (written, back) = match (by_hand, kept) {
            (Some(written), _) => (written, None),
            (None, Some(kept)) => (Unsaid::from(&kept.unsent), Some(put_by::back(&kept))),
            (None, None) => return Brought::default(),
        };
        words(written, back, here, cx).await
    }

    /// The window stays with the chat it has, or replaces the engine that
    /// cannot take the other one.
    fn stays(
        &mut self,
        chat: &WeakEntity<ChatWindow>,
        number: u64,
        trip: Trip,
        why: NotHere,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = chat.upgrade().filter(|_| self.on_its_way == Some(number));
        let Some(chat) = chat else {
            self.lets_go_of_what_was_read(trip.read);
            return;
        };
        self.on_its_way = None;
        if let (NotHere::NeedsAnotherEngine, GoTo::Wish(wish)) = (&why, &trip.to) {
            let wish = wish.clone();
            self.needs_an_engine(&chat, wish, trip, window, cx);
            return;
        }
        self.lets_go_of_what_was_read(trip.read);
        chat.update(cx, |chat, cx| match why {
            NotHere::Unopened(Unopened::Store(why)) => chat.not_opened(&why, window, cx),
            NotHere::Unopened(Unopened::Failed(why)) => {
                chat.not_opened(&NotOpened::Unread(why.to_string()), window, cx);
            }
            NotHere::Refused(problem) => chat.did_not_start(&problem, window, cx),
            NotHere::NeedsAnotherEngine | NotHere::IsAtWork => {
                chat.is_in_the_way(None, window, cx);
            }
            NotHere::Stopping => chat.is_there_already(cx),
        });
    }

    /// The engine of the wished folder cannot have the chat. Another one
    /// takes its place, unless something in it would be lost. Then the
    /// window says what.
    fn needs_an_engine(
        &mut self,
        chat: &Entity<ChatWindow>,
        wish: Wish,
        trip: Trip,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(way) = self.engines.as_ref().map(Engines::way) else {
            self.lets_go_of_what_was_read(trip.read);
            return;
        };
        let loses = way.loses(&wish.folder).unwrap_or_default();
        let is_here = wish.folder == self.start.folder;
        let runs = is_here && chat.read(cx).has_runs();
        if runs || !loses.is_nothing() {
            self.lets_go_of_what_was_read(trip.read);
            chat.update(cx, |chat, cx| {
                chat.is_in_the_way(Some((&wish.folder, &loses)), window, cx);
            });
        } else if is_here {
            self.replaces(chat, wish, trip.read, window, cx);
        } else {
            let to = GoTo::Anew(wish);
            self.sets_out(chat, way, Trip { to, ..trip }, window, cx);
        }
    }

    pub(super) fn lets_go_of_what_was_read(&self, read: Option<ChatId>) {
        if let Some(read) = read {
            self.start.library.intents.send(LibraryIntent::LetGo(read));
        }
    }

    /// Turns the window to a chat that is open now, and lets go of the one
    /// it had.
    fn arrives(
        &mut self,
        chat: &WeakEntity<ChatWindow>,
        number: u64,
        shows: Shows,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chats = shows.came.opened.engine.chats();
        let id = shows.came.chat.id().clone();
        let now = chats.watch().borrow().clone();
        let seen = now
            .opened(&id)
            .map(|one| one.seen.clone())
            .unwrap_or_default();
        if self.on_its_way != Some(number) {
            // The person did not wait for it.
            let current = match &self.screen {
                Screen::Chat(chat) => Some(chat.read(cx).id().clone()),
                Screen::Starting { .. } | Screen::Setup(_) => None,
            };
            if current.as_ref() != Some(&id) {
                let awaits = Awaits::of(&shows.came);
                self.awaited.entry(id.clone()).or_insert(awaits);
                self.lets_go_of(&chats, id, seen, current);
            }
            return;
        }
        self.on_its_way = None;
        let turned = chat.update(cx, |chat, cx| {
            if *chat.id() == id {
                chat.is_there_already(cx);
                if shows.shows_kept {
                    chat.show_the_kept(window, cx);
                }
                return None;
            }
            Some(chat.turn_away(cx))
        });
        let from = match turned {
            Ok(None) => return,
            Ok(Some(Some(from))) => from,
            // The window is closing.
            Ok(Some(None)) | Err(_) => {
                self.lets_go_of(&chats, id, seen, None);
                return;
            }
        };
        let left = from.id.clone();
        let seen_before = from.seen.clone();
        self.awaited.retain(|id, _| now.opened(id).is_some());
        self.turns_to(Some(from), shows, seen, window, cx);
        self.lets_go_of(&chats, left, seen_before, Some(id));
        cx.notify();
    }

    /// Shows a chat in the place of the one the window turned from, if it
    /// had one.
    fn turns_to(
        &mut self,
        from: Option<TurnedFrom>,
        shows: Shows,
        seen: Seen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The window is closing.
        let Some(all) = self.engines.as_ref().map(|engines| engines.way().watch()) else {
            return;
        };
        let Shows {
            came,
            opens_at,
            was_read,
            shows_kept,
            written_in: to,
            brought,
        } = shows;
        let awaits = self.awaited.remove(came.chat.id());
        let awaits = awaits.unwrap_or_else(|| Awaits::of(&came));
        let (mut setting, mut agents, mut project) = (None, Vec::new(), None);
        let mut has = (came.opened.running.clone(), came.opened.tools.clone());
        if let Some(from) = from {
            self.put_by.turns(from.written_in, from.written, &to);
            self.awaited.insert(from.id, from.awaits);
            setting = from.setting;
            agents = from.agents;
            project = from.project;
            // The window knows best what the engine it was in has by now.
            if from.opened.engine.id() == came.opened.engine.id() {
                has = (from.running, from.tools);
            }
        } else {
            self.put_by.take(&to);
        }
        let before = std::mem::replace(&mut self.start.folder, came.folder);
        self.folder = chrome::folder_named(self.start.folder.as_deref().ok());
        let has_moved = was_read && before != self.start.folder;
        self.brought = Brought {
            at: awaits.at.clone().or(opens_at),
            setting,
            agents,
            project,
            from: has_moved.then_some(before),
            ..brought
        };
        let (running, tools) = has;
        let saved = came.chat.saved_as().cloned();
        let behind = behind(&came.chat, came.opened, all, running, tools, awaits, seen);
        self.screen = self.chat_window(behind, saved, window, cx);
        if let Screen::Chat(chat) = &self.screen
            && shows_kept
        {
            chat.update(cx, |chat, cx| chat.show_the_kept(window, cx));
        }
    }

    /// The chats that are open while the window explains why one has no
    /// engine, each with the folder it is in.
    pub(super) fn open_elsewhere(&self, _: &App) -> Vec<Elsewhere> {
        let Some(engines) = &self.engines else {
            return Vec::new();
        };
        let (chats, running) = (engines.chats(), engines.way().watch());
        let (now, running) = (chats.borrow(), running.borrow());
        let saved = self.start.library.feed.clone().latest();
        let open = now.chats.iter();
        open.filter(|one| one.stands != Stands::Failed)
            .filter_map(|one| {
                let (folder, _) = running.with(one.chat.engine())?;
                let id = one.chat.saved_as();
                let mut listed = saved.chats.iter();
                let listed = listed.find(|chat| Some(&chat.id) == id);
                Some(Elsewhere {
                    id: one.chat.id().clone(),
                    name: name_of(&one.chat, listed),
                    listed: listed.cloned(),
                    folder: folder.clone(),
                })
            })
            .collect()
    }

    /// Goes to a chat that is open in another folder, from the window that
    /// explains why there is no engine for this one. The chat that waited
    /// for one stays among the saved ones, with what was written in it.
    pub(super) fn goes_back(
        &mut self,
        other: &Elsewhere,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(way) = self.engines.as_ref().map(Engines::way) else {
            return;
        };
        if self.on_its_way.is_some() {
            return;
        }
        self.trips += 1;
        let number = self.trips;
        self.on_its_way = Some(number);
        let source = self.start.source.clone();
        // It closes when its work is done, and is opened again then.
        let to = match &other.listed {
            Some(listed) => GoTo::Wish(Wish {
                source,
                folder: other.folder.clone(),
                chat: ToOpen::Saved(self.start.library.shelf.clone(), Box::new(listed.clone())),
            }),
            None => GoTo::Open(other.id.clone(), source),
        };
        // As when it sets out: a chat that is still being let go of would come
        // to the front after the one that is gone to.
        let settling = self.settling.take();
        let going = self.start.workers.spawn(async move {
            if let Some(settling) = settling {
                let _ = settling.await;
            }
            way.go_to(to).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let came = going.await.unwrap_or(Err(NotHere::Stopping));
            let Ok(came) = came else {
                let _ = this.update(cx, |this, cx| {
                    if this.on_its_way == Some(number) {
                        this.on_its_way = None;
                        if let Screen::Setup(setup) = &this.screen {
                            let others = this.open_elsewhere(cx);
                            setup.update(cx, |setup, cx| setup.did_not_go(others, cx));
                        }
                    }
                });
                return;
            };
            let here = came.folder.as_ref().ok().cloned();
            let to = came.chat.saved_as().cloned();
            let kept = came.chat.bridge().feed.latest().unsent.here;
            let brought = Self::words_of(&this, &to, kept, false, here.as_deref(), cx).await;
            let shows = Shows {
                came,
                opens_at: None,
                was_read: false,
                shows_kept: false,
                written_in: to,
                brought,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.has_gone_back(number, shows, window, cx);
            });
        })
        .detach();
    }

    fn has_gone_back(
        &mut self,
        number: u64,
        shows: Shows,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chats = shows.came.opened.engine.chats();
        let id = shows.came.chat.id().clone();
        let seen = chats
            .watch()
            .borrow()
            .opened(&id)
            .map(|one| one.seen.clone());
        let seen = seen.unwrap_or_default();
        // The person picked a model meanwhile, and another start is on its
        // way.
        if self.on_its_way != Some(number) {
            self.lets_go_of(&chats, id, seen, None);
            return;
        }
        self.on_its_way = None;
        self.tried_again = false;
        let waited = self.between.take();
        let waited = waited.and_then(|between| between.saved().cloned());
        let written = std::mem::take(&mut self.brought);
        let folder = self.start.folder.as_ref().ok().cloned();
        self.put_by
            .put(waited.clone(), Unsaid::left(written, folder));
        self.lets_go_of_what_was_read(waited);
        self.turns_to(None, shows, seen, window, cx);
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
