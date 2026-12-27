//! What the library knows and decides, as a pure state machine.
//!
//! The library actor owns one of these. Events come in from the session
//! (a turn ended), from the window (delete this chat) and from the store
//! (what it answered). Effects go out as requests to the store. Nothing
//! here waits, reads a file or knows an actor, so every rule about saving
//! is tested without a database.
//!
//! One rule shapes it: the store is asked for one change at a time. The
//! next one goes out when the last one was answered, so a turn is never
//! saved before the session it belongs to exists, two turns of a chat are
//! saved in the order they ended, and an answer from the store always
//! belongs to the one change that is out.
//!
//! A turn's note says which question of its chat it belongs to. That
//! number is the library's to give, because the library is what knows
//! which turns the store really has: it asks the store how many questions
//! a chat holds when it does not know, counts on only when the store says
//! a turn is saved, and asks again after a turn that was not.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use acton_ai::memory::CompactionRecord;
use acton_ai::messages::Message;
use acton_ai::session::note::{self, Note};
use acton_ai::types::{ConversationId, TurnId};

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

/// A chat that goes on from an earlier message of its own. What it held is
/// kept as a chat of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// The chat. It keeps its name and its title.
    pub chat: ChatId,
    /// The conversation it is saved as until now.
    pub from: ConversationId,
    /// The one it goes on as.
    pub conversation: ConversationId,
    /// How many of its messages it keeps. The one after them is the
    /// message gone back to.
    pub keep: usize,
    /// How many messages it holds until now.
    pub holding: usize,
    /// How many of the messages it keeps read like a question.
    pub questions: usize,
    /// The turns it keeps, for their notes.
    pub notes: Vec<TurnId>,
    /// The chat that what it held is kept as.
    pub aside: ChatId,
    /// The message gone back to.
    pub before: Arc<str>,
}

/// What the window showed of a turn besides what was said, to keep with
/// the turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Noted {
    /// The engine's own name for the turn, when the engine gave one.
    pub engine_turn: Option<Arc<str>>,
    /// The note, with nothing of a sign-in in it and cut to what is kept.
    pub note: Note,
}

/// What one turn leaves behind.
///
/// A turn that was stopped or failed leaves something too: its question
/// with no answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnRecord {
    /// What was sent.
    pub asked: Vec<Message>,
    /// Whether this was another try at a question an earlier turn left
    /// with no answer. `asked` is then that question, and the store has it
    /// already unless that turn could not be saved.
    pub again: bool,
    /// How many messages the person sent while the earlier tries at the
    /// question ran. Each reads like a question, and stands after the one
    /// that is tried again.
    pub earlier: usize,
    /// The summaries the engine made during the turn.
    pub compactions: Vec<CompactionRecord>,
    /// What came back. Empty when nothing did.
    pub answered: Vec<Message>,
    /// What the window showed of the turn besides, cut to what is kept.
    /// `None` when nobody could say.
    pub note: Option<Box<Noted>>,
}

/// One turn of a chat to save.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    /// The chat it belongs to.
    pub chat: ChatId,
    /// The conversation the chat is saved as, for a chat the store does not
    /// know yet. The records of its turns go by the same name.
    pub conversation: ConversationId,
    /// The instructions the chat runs under, for a chat the store does
    /// not know yet.
    pub prompt: Arc<str>,
    /// The folder the chat's tools work in, for a chat the store does not
    /// know yet. The same folder is always written the same way.
    pub folder: Option<Arc<str>>,
    /// What the turn left.
    pub record: TurnRecord,
}

/// Which question of its chat a turn is, counted from 0, when the store
/// holds `count` questions of the chat before the turn is saved.
///
/// A turn that adds a question is the next one. A turn that adds none is
/// another try at the last one that was asked by itself: what the person
/// said while the earlier tries ran is counted too, and stands after it.
fn number(record: &TurnRecord, count: usize) -> Option<usize> {
    if note::questions(&record.asked) == 0 {
        count.checked_sub(1 + record.earlier)
    } else {
        Some(count)
    }
}

/// How many of the messages a turn adds to the store read like a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Adds {
    /// What the turn was sent.
    asked: usize,
    /// What the person said while the model worked on it.
    meanwhile: usize,
}

impl Adds {
    fn of(record: &TurnRecord) -> Self {
        Self {
            asked: note::questions(&record.asked),
            meanwhile: note::questions(&record.answered),
        }
    }
}

/// Something the store said no to, or could not do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The chats cannot be kept at all, and why. Nothing is saved.
    Closed(Arc<str>),
    /// A turn was not saved, and why. The chat on screen has it; the
    /// saved one does not.
    NotSaved(Arc<str>),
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
    /// A turn of a chat ended, however it ended.
    TurnEnded(Turn),
    /// The person wants a chat deleted, and has said so twice. No window
    /// has it open, and none can open it until [`Effect::LetGo`].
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
    /// Somebody wants to know when everything asked for until now is done.
    CatchUpAsked,
    /// The person went back to an earlier message of a chat this app has
    /// open.
    BranchAsked(Branch),
    /// The window wants the list read again.
    Refresh,
    /// The person has read the notice.
    NoticeRead,
    /// The person has read what is left of deleted chats.
    RemainsRead,
    /// The store answered the request for the list.
    Listed(Result<Vec<Listed>, Arc<str>>),
    /// The store answered the request for a session: the conversation it
    /// made for the chat, or why it made none.
    Created(Result<ConversationId, Arc<str>>),
    /// The store answered how many questions a chat holds, or why it
    /// could not say.
    Counted(Result<usize, Arc<str>>),
    /// The store answered the turn, the deletion, the title or the going
    /// back that was out.
    Done(Result<(), Arc<str>>),
    /// These are left of a deleted chat, each with its path and the reason.
    Remains(Vec<Arc<str>>),
}

/// Something the actor has to ask the store for.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// The list of sessions.
    List,
    /// A session for a chat the store does not have yet.
    Create {
        /// The chat, which is the session's name.
        chat: ChatId,
        /// The conversation it is saved as.
        conversation: ConversationId,
        /// The instructions it runs under.
        prompt: Arc<str>,
        /// The folder its tools work in.
        folder: Option<Arc<str>>,
    },
    /// A chat's title, set or taken away.
    Title {
        /// The chat.
        chat: ChatId,
        /// The title. `None` takes it away.
        title: Option<Arc<str>>,
    },
    /// How many questions a chat holds, counted over what the store has
    /// of it.
    Count(ConversationId),
    /// One turn, whole or not at all.
    Save {
        /// The store's conversation behind the turn's chat.
        conversation: ConversationId,
        /// The turn.
        turn: Turn,
        /// Which question of the chat it is, counted from 0, for its
        /// note. `None` saves the turn without one.
        question: Option<usize>,
    },
    /// A chat that goes on from an earlier message.
    Branch(Branch),
    /// The store may let go of this chat, which it set aside.
    Release(ChatId),
    /// Whoever asked first for word that everything is done gets it.
    CaughtUp,
    /// Whoever asked for the going back is told what became of it.
    Branched(Result<(), Arc<str>>),
    /// A chat gone, with everything in it.
    Delete(ChatId),
    /// The deletion of this chat was answered, so windows may have the
    /// chat again, if it is still there.
    LetGo {
        /// The chat.
        chat: ChatId,
        /// Whether it was deleted.
        gone: bool,
    },
}

/// A change the store has been asked for and has not answered.
#[derive(Clone, Debug, PartialEq)]
enum Out {
    /// A session is being made for this turn's chat. The turn follows.
    Creating(Turn),
    /// The questions of this turn's chat are being counted, so that its
    /// note can say which one it is. The turn follows.
    Counting(ConversationId, Turn),
    /// A turn of this chat is being saved, which adds these.
    Saving(ChatId, Adds),
    /// This chat is being deleted.
    Deleting(ChatId),
    /// A chat is being given a title.
    Titling,
    /// A chat is being made to go on from an earlier message.
    Branching(Branch),
}

/// A change that waits for the one that is out.
#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    Save(Turn),
    Delete(ChatId),
    Title(ChatId, Option<Arc<str>>),
    Branch(Branch),
    /// Word that everything ahead of it is done.
    Word,
}

/// The library's whole state.
#[derive(Clone, Debug, Default)]
pub struct LibraryState {
    /// Whether the store can be asked anything yet.
    started: bool,
    keeps: Keeps,
    chats: Arc<[Listed]>,
    /// The chats the store has a session for, each with the conversation
    /// behind it.
    held: HashMap<ChatId, ConversationId>,
    /// How many questions the store holds of a chat, for the chats where
    /// that is known. The next question of such a chat has that number.
    questions: HashMap<ChatId, usize>,
    /// The chats whose latest question could not be saved, so the store
    /// does not have it.
    lost: HashSet<ChatId>,
    /// The conversations that chats went on from. A list the store made
    /// before that still names them.
    left: HashSet<(ChatId, ConversationId)>,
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
            // Nothing can be asked of a store that is not there. Who waits
            // for an answer still gets one.
            return match event {
                Event::CatchUpAsked => vec![Effect::CaughtUp],
                Event::BranchAsked(_) => {
                    vec![Effect::Branched(Err(Arc::from("no chat is saved here")))]
                }
                _ => Vec::new(),
            };
        }
        match event {
            Event::Started => {
                self.started = true;
                let mut effects = vec![Effect::List];
                effects.extend(self.next());
                effects
            }
            Event::TurnEnded(turn) => self.want(Wanted::Save(turn)),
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
            Event::CatchUpAsked => self.want(Wanted::Word),
            Event::BranchAsked(branch) => self.want(Wanted::Branch(branch)),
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
                for chat in &chats {
                    self.hold(chat);
                }
                self.chats = chats.into();
                Vec::new()
            }
            Event::Listed(Err(why)) => {
                self.notice = Some(Notice::NotListed(why));
                Vec::new()
            }
            Event::Created(result) => self.created(result),
            Event::Counted(result) => self.counted(result),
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

    /// Takes over which conversation a listed chat is saved as.
    fn hold(&mut self, chat: &Listed) {
        let named = (chat.id.clone(), chat.conversation.clone());
        if self.left.contains(&named) {
            return;
        }
        let (id, conversation) = named;
        let before = self.held.insert(id, conversation);
        // Another window went back in it, so it holds other questions now.
        if before.is_some_and(|before| before != chat.conversation) {
            self.questions.remove(&chat.id);
        }
    }

    /// Sends the next change that waits, if none is out, and gives word to
    /// those who wait only for what was ahead of it.
    fn next(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        while self.started && self.out.is_none() {
            let Some(wanted) = self.wanted.pop_front() else {
                break;
            };
            effects.push(self.send(wanted));
        }
        effects
    }

    /// The request for a change. It is out from here on.
    fn send(&mut self, wanted: Wanted) -> Effect {
        let (out, effect) = match wanted {
            Wanted::Word => return Effect::CaughtUp,
            Wanted::Branch(branch) => (Out::Branching(branch.clone()), Effect::Branch(branch)),
            Wanted::Save(turn) => match self.held.get(&turn.chat).cloned() {
                Some(conversation) => self.saving(conversation, turn),
                None => {
                    let effect = Effect::Create {
                        chat: turn.chat.clone(),
                        conversation: turn.conversation.clone(),
                        prompt: Arc::clone(&turn.prompt),
                        folder: turn.folder.clone(),
                    };
                    (Out::Creating(turn), effect)
                }
            },
            Wanted::Delete(chat) => (Out::Deleting(chat.clone()), Effect::Delete(chat)),
            Wanted::Title(chat, title) => (Out::Titling, Effect::Title { chat, title }),
        };
        self.out = Some(out);
        effect
    }

    /// The request that saves `turn`, or the one that has to come first.
    ///
    /// A turn with a note needs the number of its question. Where the
    /// library does not know how many questions the chat holds, the store
    /// is asked first. A turn with no note needs no number.
    ///
    /// Another try at a question the store has does not add the question
    /// a second time. One that the store never got is saved with this try.
    fn saving(&self, conversation: ConversationId, mut turn: Turn) -> (Out, Effect) {
        if turn.record.again && !self.lost.contains(&turn.chat) {
            turn.record.asked.clear();
        }
        let known = self.questions.get(&turn.chat).copied();
        if turn.record.note.is_some() && known.is_none() {
            let effect = Effect::Count(conversation.clone());
            return (Out::Counting(conversation, turn), effect);
        }
        let out = Out::Saving(turn.chat.clone(), Adds::of(&turn.record));
        let question = known
            .filter(|_| turn.record.note.is_some())
            .and_then(|count| number(&turn.record, count));
        (
            out,
            Effect::Save {
                conversation,
                turn,
                question,
            },
        )
    }

    fn counted(&mut self, result: Result<usize, Arc<str>>) -> Vec<Effect> {
        let (conversation, turn) = match self.out.take() {
            Some(Out::Counting(conversation, turn)) => (conversation, turn),
            // No count was asked for, so this answers nothing.
            other => {
                self.out = other;
                return Vec::new();
            }
        };
        // With no count the turn is saved without its note: what was said
        // matters more than what the window showed of it, and a note with
        // a number that is a guess would sit on the wrong turn for good.
        let count = result.ok();
        if let Some(count) = count {
            self.questions.insert(turn.chat.clone(), count);
        }
        let question = count.and_then(|count| number(&turn.record, count));
        let adds = Adds::of(&turn.record);
        self.out = Some(Out::Saving(turn.chat.clone(), adds));
        vec![Effect::Save {
            conversation,
            turn,
            question,
        }]
    }

    fn created(&mut self, result: Result<ConversationId, Arc<str>>) -> Vec<Effect> {
        let turn = match self.out.take() {
            Some(Out::Creating(turn)) => turn,
            // No session was asked for, so this answers nothing.
            other => {
                self.out = other;
                return Vec::new();
            }
        };
        match result {
            Ok(conversation) => {
                // The session is there. Its first turn follows at once,
                // ahead of anything that waits.
                self.held.insert(turn.chat.clone(), conversation.clone());
                // A session that was made just now holds no question.
                self.questions.insert(turn.chat.clone(), 0);
                let (out, effect) = self.saving(conversation, turn);
                self.out = Some(out);
                vec![effect]
            }
            Err(why) => {
                self.lost.insert(turn.chat);
                self.notice = Some(Notice::NotSaved(why));
                self.next()
            }
        }
    }

    fn done(&mut self, result: Result<(), Arc<str>>) -> Vec<Effect> {
        let mut effects = Vec::new();
        match (self.out.take(), result) {
            (Some(Out::Saving(chat, adds)), Ok(())) => {
                // The store has the turn, so the chat's next question is
                // that much further on.
                self.lost.remove(&chat);
                if let Some(count) = self.questions.get_mut(&chat) {
                    *count += adds.asked + adds.meanwhile;
                }
                effects.push(Effect::List);
            }
            (Some(Out::Saving(chat, adds)), Err(why)) => {
                // What the store holds of the chat is not what was
                // counted on any more. It is asked before the next note.
                self.questions.remove(&chat);
                // Another try whose question the store has loses only
                // itself.
                if adds.asked > 0 {
                    self.lost.insert(chat);
                }
                self.notice = Some(Notice::NotSaved(why));
            }
            (Some(Out::Deleting(chat)), Ok(())) => {
                self.held.remove(&chat);
                self.questions.remove(&chat);
                self.lost.remove(&chat);
                effects.push(Effect::LetGo { chat, gone: true });
                effects.push(Effect::List);
            }
            (Some(Out::Deleting(chat)), Err(why)) => {
                self.notice = Some(Notice::NotDeleted(why));
                effects.push(Effect::LetGo { chat, gone: false });
            }
            (Some(Out::Titling), Ok(())) => effects.push(Effect::List),
            (Some(Out::Titling), Err(why)) => self.notice = Some(Notice::NotRenamed(why)),
            // What the store set aside is a chat like any other, which it
            // has claimed until it is told to let go.
            (Some(Out::Branching(branch)), Ok(())) => {
                self.lost.remove(&branch.chat);
                self.questions.insert(branch.chat.clone(), branch.questions);
                self.held.insert(branch.chat.clone(), branch.conversation);
                self.left.insert((branch.chat, branch.from));
                effects.push(Effect::Release(branch.aside));
                effects.push(Effect::Branched(Ok(())));
                effects.push(Effect::List);
            }
            (Some(Out::Branching(_)), Err(why)) => effects.push(Effect::Branched(Err(why))),
            // No such change is out, so this answers nothing.
            (other, _) => {
                self.out = other;
                return Vec::new();
            }
        }
        effects.extend(self.next());
        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROMPT: &str = "Be brief.";
    const FOLDER: &str = "/home/dana/project";

    /// The conversation a chat of these tests is saved as: the same one
    /// each time it is asked for.
    fn conversation_of(chat: &ChatId) -> ConversationId {
        let name = chat.to_string().replacen(ChatId::PREFIX, "conv", 1);
        ConversationId::parse(&name).expect("the name of a conversation")
    }

    fn turn(chat: &ChatId, asked: &str, answered: Option<&str>) -> Turn {
        Turn {
            chat: chat.clone(),
            conversation: conversation_of(chat),
            prompt: Arc::from(PROMPT),
            folder: Some(Arc::from(FOLDER)),
            record: TurnRecord {
                asked: vec![Message::user(asked)],
                answered: answered.map(Message::assistant).into_iter().collect(),
                ..TurnRecord::default()
            },
        }
    }

    /// A turn with what the window showed of it.
    fn noted(chat: &ChatId, asked: &str, answered: Option<&str>) -> Turn {
        let mut turn = turn(chat, asked, answered);
        turn.record.note = Some(Box::new(Noted {
            engine_turn: None,
            note: Note::default(),
        }));
        turn
    }

    /// Another try at `asked`, with what the window showed of it.
    fn again(chat: &ChatId, asked: &str, answered: Option<&str>) -> Turn {
        let mut turn = noted(chat, asked, answered);
        turn.record.again = true;
        turn
    }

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

    /// A library that lists `chat`, and the effect that saves a turn of it.
    fn holding(chat: &ChatId) -> (LibraryState, impl Fn(Turn) -> Effect) {
        let mut state = started();
        let known = listed(chat);
        let conversation = known.conversation.clone();
        state.apply(Event::Listed(Ok(vec![known])));
        (state, move |turn| Effect::Save {
            conversation: conversation.clone(),
            turn,
            question: None,
        })
    }

    fn create(chat: &ChatId) -> Effect {
        Effect::Create {
            chat: chat.clone(),
            conversation: conversation_of(chat),
            prompt: Arc::from(PROMPT),
            folder: Some(Arc::from(FOLDER)),
        }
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
    fn the_first_turn_of_a_chat_makes_its_session_and_then_is_saved() {
        let mut state = started();
        let chat = ChatId::new();
        let first = turn(&chat, "hello", Some("Hi."));

        assert_eq!(
            state.apply(Event::TurnEnded(first.clone())),
            vec![create(&chat)]
        );
        // The session is there: the turn goes into its conversation.
        let conversation = ConversationId::new();
        let save = |turn| Effect::Save {
            conversation: conversation.clone(),
            turn,
            question: None,
        };
        assert_eq!(
            state.apply(Event::Created(Ok(conversation.clone()))),
            vec![save(first)]
        );
        // The turn is saved: the list has something new to show.
        assert_eq!(state.apply(Event::Done(Ok(()))), vec![Effect::List]);

        // Its next turn needs no new session.
        let second = turn(&chat, "and?", Some("That is all."));
        assert_eq!(
            state.apply(Event::TurnEnded(second.clone())),
            vec![save(second)]
        );
    }

    #[test]
    fn a_chat_the_store_lists_needs_no_new_session() {
        let chat = ChatId::new();
        let (mut state, save) = holding(&chat);
        assert_eq!(state.view().chats.len(), 1);

        let next = turn(&chat, "go on", Some("Done."));
        assert_eq!(
            state.apply(Event::TurnEnded(next.clone())),
            vec![save(next)]
        );
    }

    #[test]
    fn the_store_is_asked_for_one_change_at_a_time_in_the_order_they_came() {
        let chat = ChatId::new();
        let other = ChatId::new();
        let (mut state, save) = holding(&chat);
        let first = turn(&chat, "one", Some("1"));
        let second = turn(&chat, "two", None);

        assert_eq!(
            state.apply(Event::TurnEnded(first.clone())),
            vec![save(first)]
        );
        // These wait for the answer to the first.
        assert_eq!(state.apply(Event::TurnEnded(second.clone())), vec![]);
        assert_eq!(state.apply(Event::DeleteAsked(other.clone())), vec![]);

        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            vec![Effect::List, save(second)]
        );
        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            vec![Effect::List, Effect::Delete(other.clone())]
        );
        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            vec![
                Effect::LetGo {
                    chat: other,
                    gone: true
                },
                Effect::List
            ]
        );
        // Nothing is out any more, so a late answer changes nothing.
        assert_eq!(state.apply(Event::Done(Ok(()))), vec![]);
        assert_eq!(
            state.apply(Event::Created(Ok(ConversationId::new()))),
            vec![]
        );
    }

    /// A library that lists `chat`, with its conversation.
    fn listing(chat: &ChatId) -> (LibraryState, ConversationId) {
        let mut state = started();
        let known = listed(chat);
        let conversation = known.conversation.clone();
        state.apply(Event::Listed(Ok(vec![known])));
        (state, conversation)
    }

    fn numbered(conversation: &ConversationId, turn: Turn, question: Option<usize>) -> Effect {
        Effect::Save {
            conversation: conversation.clone(),
            turn,
            question,
        }
    }

    #[test]
    fn a_note_is_numbered_by_the_questions_the_store_holds() {
        let chat = ChatId::new();
        let (mut state, conversation) = listing(&chat);
        let fourth = noted(&chat, "four", Some("4"));
        let fifth = noted(&chat, "five", None);
        let sixth = noted(&chat, "six", Some("6"));

        // The library has not saved a turn of this chat since it started,
        // so it asks the store how many questions the chat holds.
        assert_eq!(
            state.apply(Event::TurnEnded(fourth.clone())),
            vec![Effect::Count(conversation.clone())]
        );
        // Nothing else goes out while it waits for the count.
        assert_eq!(state.apply(Event::TurnEnded(fifth.clone())), vec![]);
        assert_eq!(state.unfinished(), 2);
        assert_eq!(
            state.apply(Event::Counted(Ok(3))),
            vec![numbered(&conversation, fourth, Some(3))]
        );
        // From here it counts on by what the store says it has.
        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            vec![Effect::List, numbered(&conversation, fifth, Some(4))]
        );
        state.apply(Event::Done(Ok(())));
        assert_eq!(
            state.apply(Event::TurnEnded(sixth.clone())),
            vec![numbered(&conversation, sixth, Some(5))]
        );
    }

    #[test]
    fn a_turn_that_was_not_saved_does_not_shift_the_notes_after_it() {
        let chat = ChatId::new();
        let (mut state, conversation) = listing(&chat);
        let lost = noted(&chat, "lost", Some("gone"));
        let next = noted(&chat, "next", Some("kept"));
        let last = noted(&chat, "last", Some("kept too"));

        state.apply(Event::TurnEnded(lost.clone()));
        assert_eq!(
            state.apply(Event::Counted(Ok(3))),
            vec![numbered(&conversation, lost, Some(3))]
        );
        state.apply(Event::TurnEnded(next.clone()));
        // The store refuses the turn. What it holds is no longer what the
        // library counted on, so the library asks again before the next
        // note: the turn after the lost one is the chat's fourth question
        // again, not its fifth.
        assert_eq!(
            state.apply(Event::Done(Err(Arc::from("the disk is full")))),
            vec![Effect::Count(conversation.clone())]
        );
        assert_eq!(
            state.apply(Event::Counted(Ok(3))),
            vec![numbered(&conversation, next, Some(3))]
        );
        assert_eq!(state.apply(Event::Done(Ok(()))), vec![Effect::List]);
        assert_eq!(
            state.apply(Event::TurnEnded(last.clone())),
            vec![numbered(&conversation, last, Some(4))]
        );
    }

    #[test]
    fn a_refused_turn_that_the_store_kept_after_all_is_counted_too() {
        // The answer was lost, not the turn: the count comes from the
        // store, so the next note still names the right question.
        let chat = ChatId::new();
        let (mut state, conversation) = listing(&chat);
        state.apply(Event::TurnEnded(noted(&chat, "one", Some("1"))));
        state.apply(Event::Counted(Ok(0)));
        state.apply(Event::Done(Err(Arc::from("no answer in time"))));

        let next = noted(&chat, "two", Some("2"));
        assert_eq!(
            state.apply(Event::TurnEnded(next.clone())),
            vec![Effect::Count(conversation.clone())]
        );
        assert_eq!(
            state.apply(Event::Counted(Ok(1))),
            vec![numbered(&conversation, next, Some(1))]
        );
    }

    #[test]
    fn a_turn_whose_chat_cannot_be_counted_is_saved_without_its_note() {
        let chat = ChatId::new();
        let (mut state, conversation) = listing(&chat);
        let first = noted(&chat, "one", Some("1"));
        let second = noted(&chat, "two", Some("2"));

        state.apply(Event::TurnEnded(first.clone()));
        // What was said is saved all the same.
        assert_eq!(
            state.apply(Event::Counted(Err(Arc::from("the file is busy")))),
            vec![numbered(&conversation, first, None)]
        );
        state.apply(Event::Done(Ok(())));
        // And the next note is not numbered from a guess.
        assert_eq!(
            state.apply(Event::TurnEnded(second)),
            vec![Effect::Count(conversation)]
        );
    }

    #[test]
    fn another_try_adds_no_question_and_is_numbered_as_the_one_it_answers() {
        let chat = ChatId::new();
        let (mut state, conversation) = listing(&chat);

        // The store is asked how many there are, and holds three.
        let effects = state.apply(Event::TurnEnded(again(&chat, "three", None)));
        assert_eq!(effects, [Effect::Count(conversation.clone())]);
        let mut tried = again(&chat, "three", None);
        tried.record.asked.clear();
        assert_eq!(
            state.apply(Event::Counted(Ok(3))),
            [numbered(&conversation, tried, Some(2))]
        );
        state.apply(Event::Done(Ok(())));

        // The count is known from here on, and did not move.
        let mut answered = again(&chat, "three", Some("3"));
        let effects = state.apply(Event::TurnEnded(answered.clone()));
        answered.record.asked.clear();
        assert_eq!(effects, [numbered(&conversation, answered, Some(2))]);
        state.apply(Event::Done(Ok(())));

        let next = noted(&chat, "four", Some("4"));
        assert_eq!(
            state.apply(Event::TurnEnded(next.clone())),
            [numbered(&conversation, next, Some(3))]
        );
    }

    #[test]
    fn what_was_said_meanwhile_is_counted_and_moves_no_note() {
        let chat = ChatId::new();
        let (mut state, conversation) = listing(&chat);
        state.questions.insert(chat.clone(), 2);
        let took_in = |mut turn: Turn, said: &[&str]| {
            let said = said.iter().map(|text| Message::user(*text));
            turn.record.answered.splice(0..0, said);
            turn
        };

        // The third question took in two messages and was stopped.
        let stopped = took_in(noted(&chat, "three", None), &["also", "and"]);
        assert_eq!(
            state.apply(Event::TurnEnded(stopped.clone())),
            [numbered(&conversation, stopped, Some(2))]
        );
        state.apply(Event::Done(Ok(())));

        // Another try at it took in one more.
        let mut tried = took_in(again(&chat, "three", Some("3")), &["so"]);
        tried.record.earlier = 2;
        let effects = state.apply(Event::TurnEnded(tried.clone()));
        tried.record.asked.clear();
        assert_eq!(effects, [numbered(&conversation, tried, Some(2))]);
        state.apply(Event::Done(Ok(())));

        // All of them read like questions to whoever counts the store.
        let next = noted(&chat, "four", Some("4"));
        assert_eq!(
            state.apply(Event::TurnEnded(next.clone())),
            [numbered(&conversation, next, Some(6))]
        );
    }

    #[test]
    fn another_try_brings_a_question_the_store_never_got() {
        let chat = ChatId::new();
        let (mut state, conversation) = listing(&chat);
        state.questions.insert(chat.clone(), 2);

        state.apply(Event::TurnEnded(noted(&chat, "three", None)));
        state.apply(Event::Done(Err(Arc::from("the disk is full"))));

        let tried = again(&chat, "three", Some("3"));
        state.apply(Event::TurnEnded(tried.clone()));
        assert_eq!(
            state.apply(Event::Counted(Ok(2))),
            [numbered(&conversation, tried, Some(2))]
        );
        state.apply(Event::Done(Ok(())));

        // The store has it now.
        let effects = state.apply(Event::TurnEnded(again(&chat, "three", None)));
        assert!(matches!(
            effects.as_slice(),
            [Effect::Save { turn, question: Some(2), .. }] if turn.record.asked.is_empty()
        ));
    }

    #[test]
    fn another_try_that_is_not_saved_does_not_bring_the_question_again() {
        let chat = ChatId::new();
        let (mut state, conversation) = listing(&chat);
        state.questions.insert(chat.clone(), 2);
        // The question is saved with the turn that was stopped.
        state.apply(Event::TurnEnded(noted(&chat, "three", None)));
        state.apply(Event::Done(Ok(())));
        // The next try is not saved.
        state.apply(Event::TurnEnded(again(&chat, "three", None)));
        state.apply(Event::Done(Err(Arc::from("the disk is full"))));

        // The one after it answers the question the store has.
        let mut tried = again(&chat, "three", Some("3"));
        assert_eq!(
            state.apply(Event::TurnEnded(tried.clone())),
            [Effect::Count(conversation.clone())]
        );
        tried.record.asked.clear();
        assert_eq!(
            state.apply(Event::Counted(Ok(3))),
            [numbered(&conversation, tried, Some(2))]
        );
    }

    /// Going back in `chat`, which is saved as `from`, to before its
    /// second question.
    fn branch(chat: &ChatId, from: &ConversationId) -> Branch {
        Branch {
            chat: chat.clone(),
            from: from.clone(),
            conversation: ConversationId::new(),
            keep: 2,
            holding: 4,
            questions: 1,
            notes: Vec::new(),
            aside: ChatId::new(),
            before: Arc::from("and?"),
        }
    }

    #[test]
    fn a_chat_that_went_back_is_saved_where_it_goes_on() {
        let chat = ChatId::new();
        let (mut state, from) = listing(&chat);
        state.questions.insert(chat.clone(), 2);
        let back = branch(&chat, &from);

        assert_eq!(
            state.apply(Event::BranchAsked(back.clone())),
            [Effect::Branch(back.clone())]
        );
        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            [
                Effect::Release(back.aside.clone()),
                Effect::Branched(Ok(())),
                Effect::List
            ]
        );
        // A list that was on its way still names the chat's old place.
        let mut late = listed(&chat);
        late.conversation = from;
        state.apply(Event::Listed(Ok(vec![late])));

        // Its next question is its second again, and goes to the new place.
        let next = noted(&chat, "what else?", Some("This."));
        assert_eq!(
            state.apply(Event::TurnEnded(next.clone())),
            [numbered(&back.conversation, next, Some(1))]
        );
    }

    #[test]
    fn a_chat_goes_back_only_after_what_was_said_before_is_saved() {
        let chat = ChatId::new();
        let (mut state, from) = listing(&chat);
        let last = turn(&chat, "and?", Some("That is all."));
        let back = branch(&chat, &from);

        state.apply(Event::TurnEnded(last));
        assert_eq!(state.apply(Event::CatchUpAsked), []);
        assert_eq!(state.apply(Event::BranchAsked(back.clone())), []);
        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            [Effect::List, Effect::CaughtUp, Effect::Branch(back)]
        );
        // With nothing ahead of it the word comes at once.
        state.apply(Event::Done(Ok(())));
        assert_eq!(state.apply(Event::CatchUpAsked), [Effect::CaughtUp]);
    }

    #[test]
    fn a_chat_that_could_not_go_back_is_saved_where_it_was() {
        let chat = ChatId::new();
        let (mut state, from) = listing(&chat);
        state.questions.insert(chat.clone(), 2);
        let why: Arc<str> = Arc::from("the disk is full");

        state.apply(Event::BranchAsked(branch(&chat, &from)));
        assert_eq!(
            state.apply(Event::Done(Err(Arc::clone(&why)))),
            [Effect::Branched(Err(why))]
        );
        // Whoever asked says so. It is no notice besides.
        assert_eq!(state.view().notice, None);
        let next = noted(&chat, "three", Some("3"));
        assert_eq!(
            state.apply(Event::TurnEnded(next.clone())),
            [numbered(&from, next, Some(2))]
        );
    }

    #[test]
    fn who_waits_for_a_library_that_has_no_store_is_answered() {
        let mut state = LibraryState::closed(Arc::from("no room"));
        let chat = ChatId::new();
        let back = branch(&chat, &conversation_of(&chat));
        assert_eq!(state.apply(Event::CatchUpAsked), [Effect::CaughtUp]);
        assert!(matches!(
            state.apply(Event::BranchAsked(back)).as_slice(),
            [Effect::Branched(Err(_))]
        ));
    }

    #[test]
    fn a_chat_another_window_went_back_in_is_counted_again() {
        let chat = ChatId::new();
        let (mut state, _) = listing(&chat);
        state.questions.insert(chat.clone(), 5);
        let moved = listed(&chat);
        let conversation = moved.conversation.clone();

        state.apply(Event::Listed(Ok(vec![moved])));
        assert_eq!(
            state.apply(Event::TurnEnded(noted(&chat, "next", None))),
            [Effect::Count(conversation)]
        );
    }

    #[test]
    fn the_first_turn_of_a_new_chat_is_its_first_question() {
        let mut state = started();
        let chat = ChatId::new();
        let first = noted(&chat, "hello", Some("Hi."));
        let second = noted(&chat, "and?", None);

        assert_eq!(
            state.apply(Event::TurnEnded(first.clone())),
            vec![create(&chat)]
        );
        // A session that was made just now holds nothing to count.
        let conversation = ConversationId::new();
        assert_eq!(
            state.apply(Event::Created(Ok(conversation.clone()))),
            vec![numbered(&conversation, first, Some(0))]
        );
        state.apply(Event::Done(Ok(())));
        assert_eq!(
            state.apply(Event::TurnEnded(second.clone())),
            vec![numbered(&conversation, second, Some(1))]
        );
    }

    #[test]
    fn a_turn_without_a_note_is_not_counted_for_but_counts() {
        let chat = ChatId::new();
        let (mut state, conversation) = listing(&chat);
        let plain = turn(&chat, "one", Some("1"));

        // Nobody could say what the window showed of it: no number is
        // needed, and the store is not asked.
        assert_eq!(
            state.apply(Event::TurnEnded(plain.clone())),
            vec![numbered(&conversation, plain, None)]
        );
        state.apply(Event::Done(Ok(())));

        // Where the count is known, such a turn moves it on like any
        // other, and its own save carries no number.
        let first = noted(&chat, "two", Some("2"));
        state.apply(Event::TurnEnded(first));
        state.apply(Event::Counted(Ok(1)));
        state.apply(Event::Done(Ok(())));
        let unnoted = turn(&chat, "three", None);
        assert_eq!(
            state.apply(Event::TurnEnded(unnoted.clone())),
            vec![numbered(&conversation, unnoted, None)]
        );
        state.apply(Event::Done(Ok(())));
        let last = noted(&chat, "four", Some("4"));
        assert_eq!(
            state.apply(Event::TurnEnded(last.clone())),
            vec![numbered(&conversation, last, Some(3))]
        );
    }

    #[test]
    fn a_count_nobody_asked_for_changes_nothing() {
        let chat = ChatId::new();
        let (mut state, save) = holding(&chat);
        assert_eq!(state.apply(Event::Counted(Ok(9))), vec![]);

        // Nor does one that arrives while something else is out.
        let plain = turn(&chat, "one", Some("1"));
        state.apply(Event::TurnEnded(plain));
        assert_eq!(state.apply(Event::Counted(Ok(9))), vec![]);
        let next = turn(&chat, "two", Some("2"));
        state.apply(Event::TurnEnded(next.clone()));
        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            vec![Effect::List, save(next)]
        );
    }

    #[test]
    fn a_turn_that_was_stopped_is_saved_as_a_question_with_no_answer() {
        let chat = ChatId::new();
        let (mut state, _) = holding(&chat);
        let stopped = turn(&chat, "a long one", None);

        let effects = state.apply(Event::TurnEnded(stopped));
        let [Effect::Save { turn: saved, .. }] = effects.as_slice() else {
            panic!("the turn is saved: {effects:?}");
        };
        assert_eq!(saved.record.asked.len(), 1);
        assert!(saved.record.answered.is_empty());
    }

    #[test]
    fn a_turn_that_cannot_be_saved_says_so_and_the_next_one_still_goes() {
        let chat = ChatId::new();
        let (mut state, save) = holding(&chat);
        let first = turn(&chat, "one", Some("1"));
        let second = turn(&chat, "two", Some("2"));
        state.apply(Event::TurnEnded(first));
        state.apply(Event::TurnEnded(second.clone()));

        let why: Arc<str> = Arc::from("the disk is full");
        assert_eq!(
            state.apply(Event::Done(Err(Arc::clone(&why)))),
            vec![save(second)]
        );
        assert_eq!(state.view().notice, Some(Notice::NotSaved(why)));

        // It stays until the person has read it.
        state.apply(Event::Done(Ok(())));
        assert!(state.view().notice.is_some());
        state.apply(Event::NoticeRead);
        assert_eq!(state.view().notice, None);
    }

    #[test]
    fn a_session_that_cannot_be_made_leaves_the_chat_unknown_to_the_store() {
        let mut state = started();
        let chat = ChatId::new();
        state.apply(Event::TurnEnded(turn(&chat, "one", Some("1"))));

        state.apply(Event::Created(Err(Arc::from("the file is locked"))));
        assert!(matches!(state.view().notice, Some(Notice::NotSaved(_))));

        // The next turn tries for a session again.
        assert_eq!(
            state.apply(Event::TurnEnded(turn(&chat, "two", Some("2")))),
            vec![create(&chat)]
        );
    }

    #[test]
    fn a_deleted_chat_would_need_a_new_session() {
        let chat = ChatId::new();
        let (mut state, _) = holding(&chat);

        assert_eq!(
            state.apply(Event::DeleteAsked(chat.clone())),
            vec![Effect::Delete(chat.clone())]
        );
        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            vec![
                Effect::LetGo {
                    chat: chat.clone(),
                    gone: true
                },
                Effect::List
            ]
        );
        state.apply(Event::Listed(Ok(Vec::new())));
        assert!(state.view().chats.is_empty());

        // A turn that ended in it meanwhile is not lost: it makes the chat
        // again.
        assert_eq!(
            state.apply(Event::TurnEnded(turn(&chat, "still here", None))),
            vec![create(&chat)]
        );
    }

    #[test]
    fn a_title_goes_to_the_store_and_the_list_is_read_again() {
        let chat = ChatId::new();
        let (mut state, _) = holding(&chat);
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
    fn a_title_waits_for_the_turn_that_is_being_saved() {
        let chat = ChatId::new();
        let (mut state, save) = holding(&chat);
        let ended = turn(&chat, "hello", Some("Hi."));
        assert_eq!(
            state.apply(Event::TurnEnded(ended.clone())),
            vec![save(ended)]
        );

        let title: Option<Arc<str>> = Some(Arc::from("Greetings"));
        assert_eq!(
            state.apply(Event::RenameAsked {
                chat: chat.clone(),
                title: title.clone(),
            }),
            Vec::new()
        );
        // The turn is saved: the list is read, and the title goes out.
        assert_eq!(
            state.apply(Event::Done(Ok(()))),
            vec![
                Effect::List,
                Effect::Title {
                    chat: chat.clone(),
                    title
                }
            ]
        );
    }

    #[test]
    fn what_is_still_on_its_way_to_the_store_is_counted() {
        let mut state = started();
        let chat = ChatId::new();
        assert_eq!(state.unfinished(), 0);

        // A session being made, with its turn; a second turn and a title
        // behind it.
        state.apply(Event::TurnEnded(turn(&chat, "one", Some("1"))));
        state.apply(Event::TurnEnded(turn(&chat, "two", Some("2"))));
        state.apply(Event::RenameAsked {
            chat,
            title: Some(Arc::from("Counting")),
        });
        assert_eq!(state.unfinished(), 3);

        state.apply(Event::Created(Ok(ConversationId::new())));
        assert_eq!(state.unfinished(), 3);
        state.apply(Event::Done(Ok(())));
        assert_eq!(state.unfinished(), 2);
        state.apply(Event::Done(Ok(())));
        state.apply(Event::Done(Ok(())));
        assert_eq!(state.unfinished(), 0);
        // Reading the list is not a change.
        state.apply(Event::Refresh);
        assert_eq!(state.unfinished(), 0);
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
        let (mut state, _) = holding(&chat);
        state.apply(Event::DeleteAsked(chat.clone()));

        let why: Arc<str> = Arc::from("the file is read-only");
        // Windows may have it again: it is still there.
        assert_eq!(
            state.apply(Event::Done(Err(Arc::clone(&why)))),
            vec![Effect::LetGo { chat, gone: false }]
        );
        assert_eq!(state.view().notice, Some(Notice::NotDeleted(why)));
        assert_eq!(state.view().chats.len(), 1);
    }

    #[test]
    fn a_chat_that_a_window_has_open_is_not_deleted() {
        let chat = ChatId::new();
        let (mut state, _) = holding(&chat);

        assert_eq!(state.apply(Event::DeleteRefused), vec![]);
        assert_eq!(state.view().notice, Some(Notice::StillOpen));
        assert_eq!(state.view().chats.len(), 1);
    }

    #[test]
    fn what_ends_before_the_library_has_started_waits_for_it() {
        let mut state = LibraryState::new(Keeps::Saved);
        let chat = ChatId::new();
        let early = turn(&chat, "early", Some("Yes."));

        assert_eq!(state.apply(Event::TurnEnded(early)), vec![]);
        assert_eq!(state.apply(Event::Refresh), vec![]);
        assert_eq!(
            state.apply(Event::Started),
            vec![Effect::List, create(&chat)]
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
        assert_eq!(
            state.apply(Event::TurnEnded(turn(&chat, "one", Some("1")))),
            vec![]
        );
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
