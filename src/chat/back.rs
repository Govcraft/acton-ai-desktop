//! Going back to before a message: which files that would put back, and what
//! became of them.
//!
//! The engine keeps a copy of each file a turn changes ([`crate::copies`])
//! and says what a going back would find. It also works out what the turns
//! from a message on did, from the chat's rows ([`back::points`]). What is
//! here is what the person is shown of that, as data, and the words are the
//! window's.
//!
//! Nothing goes back until the person picks it. What cannot be known is said
//! to be unknown: a turn without copies may have changed files.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::kept_files::{FileChange, FileNow, Restored, TurnChanges, WhyLeft};
use acton_ai::session::back::{self, Work};
use acton_ai::session::note;
use acton_ai::session::row::{self, What};
use acton_ai::types::TurnId;
use serde_json::Value;

use super::state::{EntryId, Role, Row};
use super::tools::{Progress, ToolCall};

/// The message the person thinks of going back to, and how far that is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Back {
    /// The message. Files go back to how they were before it was sent.
    pub at: EntryId,
    /// How it stands.
    pub stands: Stands,
}

/// How far a going back is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stands {
    /// The engine looks at what was changed.
    Looking,
    /// The person can pick. Nothing was done yet.
    Offered(Offer),
    /// The files are being put back.
    Going,
    /// It is done.
    Done(Done),
    /// Nothing was done, and why.
    Failed(Arc<str>),
    /// Nobody said in time which files went back. Some may have, and some
    /// may be on their way.
    Unknown,
}

/// What the person can pick from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// What the model did from the message on.
    pub work: Work,
    /// The engine's name for the last going back, while it can be undone.
    pub undo: Option<TurnId>,
}

impl Offer {
    /// The files that go back without a word more from the person: those
    /// that are as the model or a command of its left them.
    pub fn goes_back(&self) -> impl Iterator<Item = &FileChange> {
        self.work.files.iter().filter(|file| goes(file))
    }

    /// The files that stay unless the person names them, because somebody
    /// else changed or removed them.
    pub fn asks_for(&self) -> impl Iterator<Item = &FileChange> {
        self.work.files.iter().filter(|file| can_be_named(file))
    }

    /// The files that stay whatever the person picks.
    pub fn stays(&self) -> impl Iterator<Item = &FileChange> {
        self.work
            .files
            .iter()
            .filter(|file| !goes(file) && !can_be_named(file))
    }
}

const fn goes(file: &FileChange) -> bool {
    matches!(file.now, FileNow::AsLeft | FileNow::CommandToo)
}

const fn can_be_named(file: &FileChange) -> bool {
    matches!(file.now, FileNow::ChangedSince | FileNow::Gone)
}

/// What a going back is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Did {
    /// The files went back to before a message.
    PutBack,
    /// An earlier going back was undone.
    Undid,
}

/// A file that was put back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PutFile {
    /// The file.
    pub path: PathBuf,
    /// Whether it is there now. One that the model made is gone again.
    pub there: bool,
}

/// What came of a going back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    /// Which it was.
    pub did: Did,
    /// The files that are again as they were.
    pub files: Vec<PutFile>,
    /// The files that stayed as they are, and why.
    pub left: Vec<(PathBuf, WhyLeft)>,
    /// The engine's name for it, by which it can be undone. `None` when
    /// nothing was put back.
    pub undo: Option<TurnId>,
}

impl Done {
    /// What a going back came to, from what the engine says of the files.
    /// `is_there` looks whether a file is there now.
    #[must_use]
    pub fn of(did: Did, restored: Restored, is_there: impl Fn(&Path) -> bool) -> Self {
        Self {
            did,
            files: restored
                .put_back
                .into_iter()
                .map(|file| PutFile {
                    there: is_there(&file.path),
                    path: file.path,
                })
                .collect(),
            left: restored.left,
            undo: restored.undo,
        }
    }
}

/// What going back to before the message `at` would undo, and the going
/// back that can still be undone. `None` when there is no such message.
#[must_use]
pub fn offer(settled: &[Row], changes: &[TurnChanges], at: &EntryId) -> Option<Offer> {
    let nth = settled
        .iter()
        .filter(|row| row.role == Role::User)
        .position(|row| row.id == *at)?;
    let rows: Vec<row::Row> = settled.iter().filter_map(as_the_engine_has_it).collect();
    // One for each message, in the order they were sent.
    let point = back::points(&rows, changes).into_iter().nth(nth)?;
    Some(Offer {
        work: point.since,
        undo: back::undoable(changes).map(|last| last.turn.clone()),
    })
}

/// A row as [`back::points`] reads it: which message it is, or which turn,
/// and the calls that turn made. A command of the person's own is neither.
fn as_the_engine_has_it(row: &Row) -> Option<row::Row> {
    let what = match row.role {
        Role::User => What::Question(row::Question::new(Arc::clone(&row.text))),
        Role::Assistant => {
            let mut answer = row::Answer::default();
            answer.turn.clone_from(&row.turn);
            answer.tools = row.tools.iter().map(call).collect();
            What::Answer(Arc::new(answer))
        }
        Role::Command => return None,
    };
    Some(row::Row::new(what))
}

/// A call without what it was given and what it returned: only which tool
/// it was and whether that worked is asked for.
fn call(tool: &ToolCall) -> note::Tool {
    let mut call = note::Tool::new(
        &*tool.call,
        &*tool.name,
        Value::Null,
        note::Consent::NotAsked,
    );
    if let Progress::Finished { success, .. } = &tool.progress {
        call.result = Some(note::Returned::new(*success, ""));
    }
    call
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_without_copies_is_not_known_and_never_one_that_changed_nothing() {
        let mut named = Row::complete(Role::Assistant, "Written.");
        named.turn = Some(TurnId::new());
        let rows = [
            Row::complete(Role::User, "one"),
            Row::complete(Role::Assistant, "Written."),
            Row::complete(Role::User, "two"),
            named,
        ];

        // Nobody knows the name of the first, and the second is on no list.
        let unknown = |at: usize| {
            let offer = offer(&rows, &[], &rows[at].id).expect("it is a message");
            assert_eq!(offer.work.before, None);
            assert_eq!(offer.undo, None);
            offer.work.unknown
        };
        assert_eq!(unknown(0), 2);
        assert_eq!(unknown(2), 1);
    }

    #[test]
    fn only_a_message_of_the_person_can_be_gone_back_to() {
        let rows = [
            Row::complete(Role::User, "one"),
            Row::complete(Role::Assistant, "first"),
        ];
        assert_eq!(offer(&rows, &[], &rows[1].id), None);
        assert_eq!(offer(&rows, &[], &EntryId::new()), None);
    }

    #[test]
    fn a_command_of_the_person_does_not_shift_the_messages() {
        let rows = [
            Row::complete(Role::User, "one"),
            Row::complete(Role::Assistant, "first"),
            Row::complete(Role::Command, "ls"),
            Row::complete(Role::User, "two"),
            Row::complete(Role::Assistant, "second"),
        ];
        let offer = offer(&rows, &[], &rows[3].id).expect("it is a message");
        assert_eq!(offer.work.unknown, 1);
    }
}
