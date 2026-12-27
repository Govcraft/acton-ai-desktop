//! What the library knows and decides, as a pure state machine.
//!
//! The library actor owns one of these. Events come in from the window
//! (delete this chat), from a chat that is open (its turn was saved) and
//! from the store (what it answered). Effects go out as requests to the
//! store. Nothing here waits, reads a file or knows an actor, so every rule
//! is tested without a database.
//!
//! What is said in a chat is saved by the engine's own session of it. The
//! library lists the chats, gives them titles and deletes them.
//!
//! One rule shapes it: the store is asked for one change at a time. The
//! next one goes out when the last one was answered, so an answer from the
//! store always belongs to the one change that is out.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use acton_ai::types::ConversationId;

use super::id::ChatId;
use super::place::Unsaved;

/// A saved chat, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The chat.
    pub id: ChatId,
    /// The store's conversation behind it, for opening it again.
    pub conversation: ConversationId,
    /// The title the person gave it, if they gave it one.
    pub title: Option<Arc<str>>,
    /// How its first question begins. `None` for a chat nobody has
    /// written in.
    pub opening: Option<Arc<str>>,
    /// The folder its tools worked in when it was started, if it had one.
    pub folder: Option<Arc<str>>,
    /// When it was started, as the store wrote it.
    pub created: Arc<str>,
    /// When it was last used, as the store wrote it.
    pub last_active: Arc<str>,
    /// How many messages it holds.
    pub messages: usize,
    /// Which chat goes on from an earlier message of this one, if one does.
    pub set_aside: Option<Aside>,
}

/// What says that a chat was set aside: the person went back to an earlier
/// message of it, and another conversation goes on from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aside {
    /// The conversation that goes on.
    pub by: ConversationId,
    /// When, as the store wrote it.
    pub at: Arc<str>,
    /// How the message begins that was gone back to.
    pub before: Arc<str>,
    /// Whether it may be shown under the chat that goes on. Not once it
    /// was used again, and not when that chat is gone.
    pub folded: bool,
}

/// Something the store said no to, or could not do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The chats cannot be kept at all, and why. Nothing is saved.
    Closed(Arc<str>),
    /// A turn was not saved, and why. The chat on screen has it; the
    /// saved one does not.
    NotSaved(Arc<str>),
    /// Another window went on with the chat that is open here. What is on
    /// screen goes on as a chat of its own.
    WentOnElsewhere,
    /// The saved chats could not be listed, and why.
    NotListed(Arc<str>),
    /// A chat was not deleted, and why.
    NotDeleted(Arc<str>),
    /// A chat was not deleted because a window has it open: this one, or
    /// another one of the app on the same chats.
    StillOpen,
    /// A chat was not given its new title, and why.
    NotRenamed(Arc<str>),
    /// An older version of the app wrote the chats. They were copied to
    /// this file before this version changed how they are kept.
    CopiedFirst(Arc<str>),
    /// The library failed and was started again while this many changes
    /// were on their way to the store. Some of them may not be saved.
    Interrupted(usize),
}

/// Whether what the person says here outlives the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keeps {
    /// Each turn is saved when it ends.
    #[default]
    Saved,
    /// Chats last as long as the app runs, and why.
    WhileOpen(Unsaved),
}

/// What the window draws of the library.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryView {
    /// The saved chats, the one used last first.
    pub chats: Arc<[Listed]>,
    /// Whether chats are kept after the app closes.
    pub keeps: Keeps,
    /// What went wrong last, until the person has read it.
    pub notice: Option<Notice>,
    /// What could not be removed of the chats that were deleted, each with
    /// its path and the reason, until the person has read it. The chats are
    /// gone from the list, so nothing else leads there.
    pub remains: Arc<[Arc<str>]>,
    /// Which chats hold some of the same messages as the one the person
    /// thinks of deleting, once the store has said so.
    pub shared: Option<Shared>,
}

/// The chats that hold some of the same messages as another one. They stay
/// when that one is deleted, and the messages with them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shared {
    /// The chat the person thinks of deleting.
    pub chat: ChatId,
    /// The others, the one used last first.
    pub also_in: Vec<ChatId>,
}

/// A chat in the list, with the chats it goes on from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    /// The chat.
    pub chat: &'a Listed,
    /// Under which chat it can be shown: the one that goes on from an
    /// earlier message of it, however many times the person went back
    /// since. `None` for a chat that stands by itself.
    pub under: Option<&'a ChatId>,
}

/// The saved chats, and for each that was set aside the chat it can be
/// shown under. A chat is under another only while that one is in the list
/// and nobody has used the earlier one since.
#[must_use]
pub fn entries(chats: &[Listed]) -> Vec<Entry<'_>> {
    let goes_on: HashMap<&ConversationId, &Listed> = chats
        .iter()
        .map(|chat| (&chat.conversation, chat))
        .collect();
    let next = |chat: &Listed| {
        chat.set_aside
            .as_ref()
            .filter(|aside| aside.folded)
            .and_then(|aside| goes_on.get(&aside.by).copied())
    };
    chats
        .iter()
        .map(|chat| {
            // As many steps as there are chats, so that this ends for chats
            // that go on from each other in a circle too. Those stand by
            // themselves.
            let last = std::iter::successors(next(chat), |later| next(later))
                .take(chats.len())
                .last()
                .filter(|last| next(last).is_none());
            Entry {
                chat,
                under: last.map(|last| &last.id),
            }
        })
        .collect()
}

/// Something that happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The library started. The store is ready.
    Started,
    /// What was said last in an open chat could not be saved, and why.
    NotSaved(Arc<str>),
    /// Another window went on with a chat that is open here.
    WentOnElsewhere,
    /// The person wants a chat deleted, and has said so twice. No window
    /// has it open, and none can open it until it is gone or
    /// [`Effect::LetGo`].
    DeleteAsked(ChatId),
    /// The person wants a chat deleted that a window has open.
    DeleteRefused,
    /// The store said which chats hold some of the same messages as the
    /// one the person thinks of deleting.
    SharedFound(Shared),
    /// The person gave a chat a title, or took its title away.
    RenameAsked {
        /// The chat.
        chat: ChatId,
        /// The title. `None` takes it away.
        title: Option<Arc<str>>,
    },
    /// The list may be another one now: the window wants it read again, or
    /// a turn of an open chat was saved.
    Refresh,
    /// The person has read the notice.
    NoticeRead,
    /// The person has read what is left of deleted chats.
    RemainsRead,
    /// The store answered the request for the list.
    Listed(Result<Vec<Listed>, Arc<str>>),
    /// The store answered the deletion or the title that was out.
    Done(Result<(), Arc<str>>),
    /// These are left of a deleted chat, each with its path and the reason.
    Remains(Vec<Arc<str>>),
}

/// Something the actor has to ask the store for.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// The list of sessions.
    List,
    /// A chat's title, set or taken away.
    Title {
        /// The chat.
        chat: ChatId,
        /// The title. `None` takes it away.
        title: Option<Arc<str>>,
    },
    /// A chat gone, with everything in it.
    Delete(ChatId),
    /// This chat was not deleted, so windows may have it again.
    LetGo(ChatId),
}

/// A change the store has been asked for and has not answered.
#[derive(Clone, Debug, PartialEq)]
enum Out {
    /// This chat is being deleted.
    Deleting(ChatId),
    /// A chat is being given a title.
    Titling,
}

/// A change that waits for the one that is out.
#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    Delete(ChatId),
    Title(ChatId, Option<Arc<str>>),
}

/// The library's whole state.
#[derive(Clone, Debug, Default)]
pub struct LibraryState {
    /// Whether the store can be asked anything yet.
    started: bool,
    keeps: Keeps,
    chats: Arc<[Listed]>,
    out: Option<Out>,
    wanted: VecDeque<Wanted>,
    notice: Option<Notice>,
    remains: Vec<Arc<str>>,
    shared: Option<Shared>,
}

impl LibraryState {
    /// A library whose store is ready to be asked.
    #[must_use]
    pub fn new(keeps: Keeps) -> Self {
        Self {
            keeps,
            ..Self::default()
        }
    }

    /// The same, with something to tell the person about how the store
    /// was opened.
    #[must_use]
    pub fn telling(mut self, notice: Option<Notice>) -> Self {
        self.notice = notice;
        self
    }

    /// A library with no store, and why. It lists nothing and saves
    /// nothing, and says so.
    #[must_use]
    pub fn closed(why: Arc<str>) -> Self {
        Self {
            notice: Some(Notice::Closed(why)),
            ..Self::default()
        }
    }

    /// How many changes the store has not answered or has not been asked
    /// for yet. The app waits for this to reach nothing before it closes.
    #[must_use]
    pub fn unfinished(&self) -> usize {
        usize::from(self.out.is_some()) + self.wanted.len()
    }

    fn is_closed(&self) -> bool {
        matches!(self.notice, Some(Notice::Closed(_)))
    }

    /// What the window draws.
    #[must_use]
    pub fn view(&self) -> LibraryView {
        LibraryView {
            chats: Arc::clone(&self.chats),
            keeps: self.keeps,
            notice: self.notice.clone(),
            remains: Arc::from(self.remains.as_slice()),
            shared: self.shared.clone(),
        }
    }

    /// Takes one event and says what has to happen because of it.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        if self.is_closed() {
            // Nothing can be asked of a store that is not there.
            return Vec::new();
        }
        match event {
            Event::Started => {
                self.started = true;
                let mut effects = vec![Effect::List];
                effects.extend(self.next());
                effects
            }
            Event::NotSaved(why) => {
                self.notice = Some(Notice::NotSaved(why));
                Vec::new()
            }
            Event::WentOnElsewhere => {
                self.notice = Some(Notice::WentOnElsewhere);
                Vec::new()
            }
            Event::DeleteAsked(chat) => self.want(Wanted::Delete(chat)),
            Event::DeleteRefused => {
                self.notice = Some(Notice::StillOpen);
                Vec::new()
            }
            Event::SharedFound(shared) => {
                self.shared = Some(shared);
                Vec::new()
            }
            Event::RenameAsked { chat, title } => self.want(Wanted::Title(chat, title)),
            Event::Refresh if self.started => vec![Effect::List],
            Event::Refresh => Vec::new(),
            Event::NoticeRead => {
                self.notice = None;
                Vec::new()
            }
            Event::RemainsRead => {
                self.remains.clear();
                Vec::new()
            }
            Event::Listed(Ok(chats)) => {
                self.chats = chats.into();
                Vec::new()
            }
            Event::Listed(Err(why)) => {
                self.notice = Some(Notice::NotListed(why));
                Vec::new()
            }
            Event::Done(result) => self.done(result),
            Event::Remains(left) => {
                self.remains.extend(left);
                Vec::new()
            }
        }
    }

    fn want(&mut self, wanted: Wanted) -> Vec<Effect> {
        self.wanted.push_back(wanted);
        self.next()
    }

    /// Sends the next change that waits, if none is out.
    fn next(&mut self) -> Vec<Effect> {
        if !self.started || self.out.is_some() {
            return Vec::new();
        }
        let wanted = self.wanted.pop_front();
        wanted.map(|wanted| self.send(wanted)).into_iter().collect()
    }

    /// The request for a change. It is out from here on.
    fn send(&mut self, wanted: Wanted) -> Effect {
        let (out, effect) = match wanted {
            Wanted::Delete(chat) => (Out::Deleting(chat.clone()), Effect::Delete(chat)),
            Wanted::Title(chat, title) => (Out::Titling, Effect::Title { chat, title }),
        };
        self.out = Some(out);
        effect
    }

    fn done(&mut self, result: Result<(), Arc<str>>) -> Vec<Effect> {
        let mut effects = Vec::new();
        match (self.out.take(), result) {
            (Some(_), Ok(())) => effects.push(Effect::List),
            (Some(Out::Deleting(chat)), Err(why)) => {
                self.notice = Some(Notice::NotDeleted(why));
                effects.push(Effect::LetGo(chat));
            }
            (Some(Out::Titling), Err(why)) => self.notice = Some(Notice::NotRenamed(why)),
            // No change is out, so this answers nothing.
            (None, _) => return Vec::new(),
        }
        effects.extend(self.next());
        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(chat: &ChatId) -> Listed {
        Listed {
            id: chat.clone(),
            conversation: ConversationId::new(),
            title: None,
            opening: None,
            folder: None,
            created: Arc::from("2026-12-25 10:00:00"),
            last_active: Arc::from("2026-12-25 10:05:00"),
            messages: 2,
            set_aside: None,
        }
    }

    /// A chat that was set aside when `by` went on from an earlier message.
    fn set_aside(by: &Listed, folded: bool) -> Listed {
        Listed {
            set_aside: Some(Aside {
                by: by.conversation.clone(),
                at: Arc::from("2026-12-25 10:05:00"),
                before: Arc::from("two"),
                folded,
            }),
            ..listed(&ChatId::new())
        }
    }

    fn under(chats: &[Listed]) -> Vec<Option<ChatId>> {
        entries(chats)
            .into_iter()
            .map(|entry| entry.under.cloned())
            .collect()
    }

    #[test]
    fn every_earlier_version_is_under_the_chat_that_is_used() {
        let now = listed(&ChatId::new());
        let before = set_aside(&now, true);
        let first = set_aside(&before, true);
        let top = Some(now.id.clone());

        assert_eq!(under(&[now, first, before]), [None, top.clone(), top]);
    }

    #[test]
    fn an_earlier_version_somebody_used_or_that_is_alone_stands_by_itself() {
        let now = listed(&ChatId::new());
        let used = set_aside(&now, false);
        let older = set_aside(&used, true);
        let gone = set_aside(&listed(&ChatId::new()), true);
        let its_own = Some(used.id.clone());

        assert_eq!(
            under(&[now, used, older, gone]),
            [None, None, its_own, None]
        );
    }

    #[test]
    fn chats_that_name_each_other_are_all_listed() {
        let mut one = listed(&ChatId::new());
        let other = set_aside(&one, true);
        one.set_aside = set_aside(&other, true).set_aside;

        assert_eq!(under(&[one, other]), [None, None]);
    }

    fn started() -> LibraryState {
        let mut state = LibraryState::new(Keeps::Saved);
        assert_eq!(state.apply(Event::Started), vec![Effect::List]);
        state
    }

    /// A library that lists `chat`.
    fn holding(chat: &ChatId) -> LibraryState {
        let mut state = started();
        state.apply(Event::Listed(Ok(vec![listed(chat)])));
        state
    }

    #[test]
    fn everything_that_is_left_of_deleted_chats_is_said_until_it_is_read() {
        let mut state = started();
        let left = |names: &[&str]| names.iter().copied().map(Arc::from).collect::<Vec<_>>();
        state.apply(Event::Remains(left(&["the turns", "the copies"])));
        state.apply(Event::Remains(Vec::new()));

        // Neither another notice nor another chat takes its place.
        state.apply(Event::DeleteRefused);
        state.apply(Event::Remains(left(&["of another chat"])));
        state.apply(Event::NoticeRead);
        assert_eq!(
            state.view().remains.to_vec(),
            left(&["the turns", "the copies", "of another chat"])
        );

        assert_eq!(state.apply(Event::RemainsRead), vec![]);
        assert!(state.view().remains.is_empty());
    }

    #[test]
    fn the_store_is_asked_for_one_change_at_a_time_in_the_order_they_came() {
        let (chat, other) = (ChatId::new(), ChatId::new());
        let mut state = holding(&chat);
        let title: Option<Arc<str>> = Some(Arc::from("Greetings"));
        let rename = |chat: &ChatId| Event::RenameAsked {
            chat: chat.clone(),
            title: title.clone(),
        };
        let titled = |chat: &ChatId| Effect::Title {
            chat: chat.clone(),
            title: title.clone(),
        };

        assert_eq!(state.apply(rename(&chat)), vec![titled(&chat)]);
        // These wait for the answer to the first.
        assert_eq!(state.apply(Event::DeleteAsked(other.clone())), vec![]);
        assert_eq!(state.apply(rename(&chat)), vec![]);
        assert_eq!(state.unfinished(), 3);

        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            vec![Effect::List, Effect::Delete(other)]
        );
        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            vec![Effect::List, titled(&chat)]
        );
        assert_eq!(state.unfinished(), 1);
        assert_eq!(state.apply(Event::Done(Ok(()))), vec![Effect::List]);
        assert_eq!(state.unfinished(), 0);
        // Nothing is out, so there is nothing this could answer.
        assert_eq!(state.apply(Event::Done(Ok(()))), vec![]);
        // Reading the list is no change.
        assert_eq!(state.apply(Event::Refresh), vec![Effect::List]);
        assert_eq!(state.unfinished(), 0);
    }

    #[test]
    fn what_was_not_saved_is_said_until_it_is_read() {
        let mut state = started();
        let why: Arc<str> = Arc::from("the disk is full");
        assert_eq!(state.apply(Event::NotSaved(Arc::clone(&why))), vec![]);
        assert_eq!(state.view().notice, Some(Notice::NotSaved(why)));
        state.apply(Event::NoticeRead);
        assert_eq!(state.view().notice, None);
    }

    #[test]
    fn a_title_goes_to_the_store_and_the_list_is_read_again() {
        let chat = ChatId::new();
        let mut state = holding(&chat);
        let title: Option<Arc<str>> = Some(Arc::from("Trip to Lisbon"));

        assert_eq!(
            state.apply(Event::RenameAsked {
                chat: chat.clone(),
                title: title.clone(),
            }),
            vec![Effect::Title {
                chat: chat.clone(),
                title,
            }]
        );
        // The list shows the title once the store has it.
        assert_eq!(state.apply(Event::Done(Ok(()))), vec![Effect::List]);

        // Taking the title away is the same request with none.
        assert_eq!(
            state.apply(Event::RenameAsked {
                chat: chat.clone(),
                title: None,
            }),
            vec![Effect::Title { chat, title: None }]
        );
        let why: Arc<str> = Arc::from("no session has that name");
        assert_eq!(state.apply(Event::Done(Err(Arc::clone(&why)))), Vec::new());
        assert_eq!(state.view().notice, Some(Notice::NotRenamed(why)));
    }

    #[test]
    fn what_the_store_did_on_opening_is_told_until_it_is_read() {
        let copy: Arc<str> = Arc::from("/home/dana/chats.before-upgrade-from-9.db");
        let told = Some(Notice::CopiedFirst(Arc::clone(&copy)));
        let mut state = LibraryState::new(Keeps::Saved).telling(told.clone());
        assert_eq!(state.apply(Event::Started), vec![Effect::List]);
        assert_eq!(state.view().notice, told);

        state.apply(Event::NoticeRead);
        assert_eq!(state.view().notice, None);
    }

    #[test]
    fn a_chat_that_was_not_deleted_stays_and_says_why() {
        let chat = ChatId::new();
        let mut state = holding(&chat);
        state.apply(Event::DeleteAsked(chat.clone()));

        let why: Arc<str> = Arc::from("the file is read-only");
        // Windows may have it again: it is still there.
        assert_eq!(
            state.apply(Event::Done(Err(Arc::clone(&why)))),
            vec![Effect::LetGo(chat)]
        );
        assert_eq!(state.view().notice, Some(Notice::NotDeleted(why)));
        assert_eq!(state.view().chats.len(), 1);
    }

    #[test]
    fn a_chat_that_a_window_has_open_is_not_deleted() {
        let chat = ChatId::new();
        let mut state = holding(&chat);

        assert_eq!(state.apply(Event::DeleteRefused), vec![]);
        assert_eq!(state.view().notice, Some(Notice::StillOpen));
        assert_eq!(state.view().chats.len(), 1);
    }

    #[test]
    fn what_is_wanted_before_the_library_has_started_waits_for_it() {
        let mut state = LibraryState::new(Keeps::Saved);
        let chat = ChatId::new();

        assert_eq!(state.apply(Event::DeleteAsked(chat.clone())), vec![]);
        assert_eq!(state.apply(Event::Refresh), vec![]);
        assert_eq!(
            state.apply(Event::Started),
            vec![Effect::List, Effect::Delete(chat)]
        );
    }

    #[test]
    fn a_list_that_cannot_be_read_keeps_the_one_on_screen() {
        let mut state = started();
        let chat = ChatId::new();
        state.apply(Event::Listed(Ok(vec![listed(&chat)])));

        let why: Arc<str> = Arc::from("the store did not answer");
        state.apply(Event::Listed(Err(Arc::clone(&why))));
        let view = state.view();
        assert_eq!(view.chats.len(), 1);
        assert_eq!(view.notice, Some(Notice::NotListed(why)));
    }

    #[test]
    fn a_library_with_no_store_says_so_and_asks_for_nothing() {
        let why: Arc<str> = Arc::from("the file could not be opened");
        let mut state = LibraryState::closed(Arc::clone(&why));
        let chat = ChatId::new();

        assert_eq!(state.apply(Event::Started), vec![]);
        assert_eq!(state.apply(Event::DeleteAsked(chat)), vec![]);
        assert_eq!(state.apply(Event::NotSaved("no store".into())), vec![]);
        // The reason stays: reading it does not make the chats kept.
        assert_eq!(state.apply(Event::NoticeRead), vec![]);
        assert_eq!(state.view().notice, Some(Notice::Closed(why)));
    }

    #[test]
    fn a_run_that_keeps_nothing_says_so_in_its_view() {
        let state = LibraryState::new(Keeps::WhileOpen(Unsaved::Scripted));
        assert_eq!(state.view().keeps, Keeps::WhileOpen(Unsaved::Scripted));
    }
}
