//! Going back to before a message: which files that would put back, what
//! became of them, and what the model is told about it.
//!
//! The engine keeps a copy of each file a turn changes ([`crate::copies`])
//! and says what a going back would find. It also works out what the turns
//! from a message on did, from the chat's rows ([`back::points`]). This is
//! the part between the two: what the person was shown, what they picked,
//! and what came of it. It says so as data, and the words are the window's.
//!
//! Nothing goes back until the person picks it: the files, the chat, or
//! both. What cannot be known is said to be unknown: a turn without copies
//! may have changed files.
//!
//! The files go back here, in the chat as it is. The chat goes back in the
//! store of the saved chats, which whoever runs the engine has to ask for,
//! because the engine's history gets shorter with it. [`Leaving`] is what
//! they need for that.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::approval::make_safe;
use acton_ai::kept_files::{FileChange, FileNow, Restored, TurnChanges, WhyLeft};
use acton_ai::session::back::{self, Work};
use acton_ai::session::note;
use acton_ai::session::row::{self, What};
use acton_ai::types::TurnId;
use serde_json::Value;

use super::state::{EntryId, Role, Row};
use super::tools::{Progress, ToolCall};
use crate::library::Point;

/// How much of a message the note to the model repeats, in characters.
const EXCERPT: usize = 80;

/// How many files the note to the model names. The others are counted.
const NAMED_AT_MOST: usize = 40;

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
    /// The chat goes on from before the message. Whoever runs the engine
    /// has to do that. Nothing is sent in this chat any more.
    Leaving(Leaving),
}

/// A chat that goes on from before one of its messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaving {
    /// How many messages the person sent before it.
    pub before: usize,
    /// How many they sent in all.
    pub of: usize,
    /// The message, for the person to change and send again.
    pub message: Arc<str>,
    /// What came of the files, which went back first. `None` when the
    /// person let them be.
    pub files: Option<Done>,
    /// What the model has to know of what it does not see any more.
    pub note: Option<String>,
}

impl Leaving {
    /// The message's place in the saved chat, among all the `places` that
    /// one can go back to. `None` when the saved chat does not hold the
    /// messages the person sees, so that none of them can be told from it.
    #[must_use]
    pub fn place(&self, places: &[Point]) -> Option<Point> {
        (places.len() == self.of)
            .then(|| places.get(self.before).copied())
            .flatten()
    }
}

/// Why there is no [`Done`] to show for a going back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotDone {
    /// No file was touched, and why.
    NotTried(Arc<str>),
    /// Files may have gone back, but nobody said which.
    Unknown,
}

impl NotDone {
    /// What the model is told of it before the next question. `None` when no
    /// file was touched.
    ///
    /// The files cannot be named, so it has to look at each one again.
    #[must_use]
    pub fn note(&self, going: &Going) -> Option<String> {
        match self {
            Self::NotTried(_) => None,
            Self::Unknown => {
                let wanted = match going.did {
                    Did::PutBack => format!(
                        "The person had files put back to how they were before the message \"{}\".",
                        excerpt(&going.message)
                    ),
                    Did::Undid => {
                        "The person had an earlier putting back of files undone.".to_owned()
                    }
                };
                Some(format!(
                    "{wanted} It is not known which files that changed. Files you wrote or edited \
                     may be different on disk now, or gone: read each one again before you change \
                     it."
                ))
            }
        }
    }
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

    /// What the model is told of it before the next question. `message` is
    /// the one the person went back to. `None` when no file was put back.
    ///
    /// What the model remembers of these files is not what is on disk any
    /// more, and it would edit them as it remembers them.
    #[must_use]
    pub fn note(&self, message: &str) -> Option<String> {
        if self.files.is_empty() {
            return None;
        }
        let which = |there: bool| {
            let files = self.files.iter().filter(|file| file.there == there);
            named(&files.map(|file| &*file.path).collect::<Vec<_>>())
        };
        let did = match self.did {
            Did::PutBack => format!(
                "The person put files back to how they were before the message \"{}\".",
                excerpt(message)
            ),
            Did::Undid => "The person undid putting files back, so the files are again as they \
                           were before that."
                .to_owned(),
        };
        let there = which(true).map(|names| {
            format!("Changed on disk: {names}. Read them again before you change them.")
        });
        let gone = which(false).map(|names| format!("No longer on disk: {names}."));
        let told: Vec<String> = [Some(did), there, gone].into_iter().flatten().collect();
        Some(told.join(" "))
    }
}

/// A going back the person picked, for whoever carries it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Going {
    /// The first turn whose changes go, with all that came after it.
    pub before: TurnId,
    /// The files the person named, as they were shown them.
    pub also: Vec<FileChange>,
    /// Which it is.
    pub did: Did,
    /// The message the person went back to.
    pub message: Arc<str>,
}

/// What the model is told in a chat that goes on from an earlier message,
/// when files hold changes that were made after it. `files` is what came
/// of the files that went back. `None` when every file is as the model
/// last saw it, as far as anybody knows.
#[must_use]
pub fn left_unseen(work: &Work, files: Option<&Done>) -> Option<String> {
    let went_back =
        |path: &Path| files.is_some_and(|done| done.files.iter().any(|file| file.path == path));
    let left: Vec<&Path> = work
        .files
        .iter()
        .map(|file| &*file.path)
        .filter(|path| !went_back(path))
        .collect();
    let named = named(&left).map(|names| {
        format!(
            "These files were changed, and you no longer see how: {names}. Read them again before \
             you change them."
        )
    });
    let others = (work.others > 0 || work.unknown > 0).then(|| {
        "Other files may have changed too, by commands or in turns you no longer see.".to_owned()
    });
    let told: Vec<String> = [named, others].into_iter().flatten().collect();
    (!told.is_empty()).then(|| {
        format!(
            "The person took this chat back to an earlier message. {}",
            told.join(" ")
        )
    })
}

/// The names of files for the model, on one line: the first
/// [`NAMED_AT_MOST`], and how many more there are. `None` without any.
fn named(paths: &[&Path]) -> Option<String> {
    let names: Vec<String> = paths
        .iter()
        .take(NAMED_AT_MOST)
        .map(|path| one_line(path))
        .collect();
    let more = paths.len().saturating_sub(NAMED_AT_MOST);
    match (names.is_empty(), more) {
        (true, _) => None,
        (false, 0) => Some(names.join(", ")),
        (false, more) => Some(format!("{} and {more} more", names.join(", "))),
    }
}

/// A path without anything that ends a line. A name can hold a line break,
/// and what follows it would read like words of the app's own.
fn one_line(path: &Path) -> String {
    let name = path
        .to_string_lossy()
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    make_safe(&name)
}

/// The beginning of a message, on one line.
fn excerpt(message: &str) -> String {
    let line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut kept: String = line.chars().take(EXCERPT).collect();
    if kept.len() < line.len() {
        kept.push('…');
    }
    kept
}

/// What a chat knows of going back.
#[derive(Clone, Debug, Default)]
pub(super) struct Returning {
    /// Whether copies are made of the files this chat's turns change.
    kept: bool,
    open: Option<Back>,
    /// Whether the model was told something after the last question.
    told: bool,
    /// What the model did from the message on, where the chat goes back to
    /// it once the files have.
    then: Option<Work>,
}

impl Returning {
    /// Of a chat whose files are copied where `kept` says so, and whose
    /// model was `told` something after the last question.
    pub(super) const fn of(kept: bool, told: bool) -> Self {
        Self {
            kept,
            open: None,
            told,
            then: None,
        }
    }

    /// One in the middle of a going back, for a test.
    #[cfg(test)]
    pub(super) const fn standing(at: EntryId, stands: Stands) -> Self {
        Self {
            kept: true,
            open: Some(Back { at, stands }),
            told: false,
            then: None,
        }
    }

    pub(super) const fn is_kept(&self) -> bool {
        self.kept
    }

    pub(super) const fn open(&self) -> Option<&Back> {
        self.open.as_ref()
    }

    pub(super) const fn has_told(&self) -> bool {
        self.told
    }

    /// Whether the files or the chat are on their way back right now.
    pub(super) const fn is_going(&self) -> bool {
        matches!(
            &self.open,
            Some(Back {
                stands: Stands::Going | Stands::Leaving(_),
                ..
            })
        )
    }

    /// The person wants to see what going back to before `at` would do.
    /// Says whether the engine has to be asked.
    pub(super) fn look_at(&mut self, at: EntryId, settled: &[Row]) -> bool {
        let asked = settled
            .iter()
            .any(|row| row.id == at && row.role == Role::User);
        if !asked || self.is_going() {
            return false;
        }
        self.open = Some(Back {
            at,
            stands: Stands::Looking,
        });
        true
    }

    /// The engine said what the turns changed. An answer about a message
    /// the person has left meanwhile changes nothing. `reaches` is whether
    /// the model has tools: without any, it changed nothing.
    pub(super) fn listed(
        &mut self,
        at: &EntryId,
        changes: Result<Vec<TurnChanges>, Arc<str>>,
        settled: &[Row],
        reaches: bool,
    ) {
        let Some(open) = self
            .open
            .as_mut()
            .filter(|open| open.at == *at && open.stands == Stands::Looking)
        else {
            return;
        };
        let offered = changes.map(|changes| offer(settled, &changes, at));
        open.stands = match offered {
            Ok(Some(mut offer)) => {
                if !reaches {
                    offer.work.unknown = 0;
                }
                Stands::Offered(offer)
            }
            // The message is not in the chat any more.
            Ok(None) => {
                self.open = None;
                return;
            }
            Err(why) => Stands::Failed(why),
        };
    }

    /// The person picked: the files go back, those in `also` too, although
    /// somebody else changed them. Only a file that was shown to them as
    /// one they can name counts. With `and_the_chat` the chat follows them.
    pub(super) fn pick(
        &mut self,
        also: &[PathBuf],
        and_the_chat: bool,
        settled: &[Row],
    ) -> Option<Going> {
        let open = self.open.as_mut()?;
        let Stands::Offered(offer) = &open.stands else {
            return None;
        };
        let named: Vec<FileChange> = offer
            .asks_for()
            .filter(|file| also.contains(&file.path))
            .cloned()
            .collect();
        if named.is_empty() && offer.goes_back().next().is_none() {
            return None;
        }
        let going = Going {
            before: offer.work.before.clone()?,
            also: named,
            did: Did::PutBack,
            message: said_at(settled, &open.at),
        };
        self.then = and_the_chat.then(|| offer.work.clone());
        open.stands = Stands::Going;
        Some(going)
    }

    /// The person picked: the chat goes back, and the files stay as they
    /// are.
    pub(super) fn leave(&mut self, settled: &[Row]) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        if let Stands::Offered(offer) = &open.stands
            && let Some(leaving) = leaving(settled, &open.at, &offer.work, None)
        {
            open.stands = Stands::Leaving(leaving);
        }
    }

    /// The person wants the last going back undone.
    pub(super) fn undo(&mut self, settled: &[Row]) -> Option<Going> {
        let open = self.open.as_mut()?;
        let before = match &open.stands {
            Stands::Offered(offer) => offer.undo.clone(),
            Stands::Done(done) => done.undo.clone(),
            Stands::Looking
            | Stands::Going
            | Stands::Failed(_)
            | Stands::Unknown
            | Stands::Leaving(_) => None,
        }?;
        open.stands = Stands::Going;
        Some(Going {
            before,
            also: Vec::new(),
            did: Did::Undid,
            message: said_at(settled, &open.at),
        })
    }

    /// The files are back, or are not. Says whether this was waited for.
    ///
    /// The chat follows only files that went back: where none did, or
    /// nobody knows, the person sees that first.
    pub(super) fn came(&mut self, result: Result<Done, NotDone>, settled: &[Row]) -> bool {
        let then = self.then.take();
        if let Some(open) = self
            .open
            .as_mut()
            .filter(|open| open.stands == Stands::Going)
        {
            self.told |= match &result {
                Ok(done) => !done.files.is_empty(),
                Err(NotDone::NotTried(_)) => false,
                Err(NotDone::Unknown) => true,
            };
            open.stands = match result {
                Ok(done) => then
                    .filter(|_| !done.files.is_empty())
                    .and_then(|work| leaving(settled, &open.at, &work, Some(&done)))
                    .map_or_else(|| Stands::Done(done), Stands::Leaving),
                Err(NotDone::NotTried(why)) => Stands::Failed(why),
                Err(NotDone::Unknown) => Stands::Unknown,
            };
            return true;
        }
        false
    }

    /// The person is done with it.
    pub(super) fn close(&mut self) {
        if !self.is_going() {
            self.open = None;
        }
    }

    /// Something else starts, so what was shown may no longer be so.
    pub(super) fn started(&mut self) {
        self.open = None;
        self.told = false;
    }
}

fn said_at(settled: &[Row], at: &EntryId) -> Arc<str> {
    settled
        .iter()
        .find(|row| row.id == *at)
        .map(|row| Arc::clone(&row.text))
        .unwrap_or_default()
}

/// What has to be known to go on from before the message `at`. `files` is
/// what came of the files, where they went back. `None` when there is no
/// such message.
fn leaving(settled: &[Row], at: &EntryId, work: &Work, files: Option<&Done>) -> Option<Leaving> {
    let asked = || settled.iter().filter(|row| row.role == Role::User);
    Some(Leaving {
        before: asked().position(|row| row.id == *at)?,
        of: asked().count(),
        message: said_at(settled, at),
        files: files.cloned(),
        note: left_unseen(work, files),
    })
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

    fn done(did: Did, files: &[(&str, bool)]) -> Done {
        Done {
            did,
            files: files
                .iter()
                .map(|(path, there)| PutFile {
                    path: PathBuf::from(path),
                    there: *there,
                })
                .collect(),
            left: Vec::new(),
            undo: None,
        }
    }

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

        let mut returning = Returning::of(true, false);
        assert!(!returning.look_at(rows[1].id.clone(), &rows));
        assert!(returning.look_at(rows[0].id.clone(), &rows));
        // Without copies of the files the chat can go back all the same.
        assert!(Returning::of(false, false).look_at(rows[0].id.clone(), &rows));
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

    #[test]
    fn a_late_answer_about_another_message_changes_nothing() {
        let rows = [
            Row::complete(Role::User, "one"),
            Row::complete(Role::Assistant, "first"),
            Row::complete(Role::User, "two"),
        ];
        let mut returning = Returning::of(true, false);
        assert!(returning.look_at(rows[0].id.clone(), &rows));
        assert!(returning.look_at(rows[2].id.clone(), &rows));
        returning.listed(&rows[0].id, Err(Arc::from("late")), &rows, true);
        assert_eq!(
            returning.open().map(|open| &open.stands),
            Some(&Stands::Looking)
        );
        // One that comes after it was closed opens nothing.
        returning.close();
        returning.listed(&rows[2].id, Ok(Vec::new()), &rows, true);
        assert_eq!(returning.open(), None);
    }

    #[test]
    fn a_message_is_found_in_the_saved_chat_only_where_both_hold_the_same() {
        let leaving = Leaving {
            before: 1,
            of: 2,
            message: Arc::from("two"),
            files: None,
            note: None,
        };
        let places = [0, 2].map(|keep| Point { keep, questions: 0 });
        assert_eq!(leaving.place(&places), Some(places[1]));
        assert_eq!(leaving.place(&places[..1]), None);
        assert_eq!(leaving.place(&[places, places].concat()), None);
    }

    #[test]
    fn a_chat_that_goes_back_alone_says_what_the_model_no_longer_sees() {
        let rows = [
            Row::complete(Role::User, "one"),
            Row::complete(Role::Assistant, "first"),
            Row::complete(Role::User, "two"),
            Row::complete(Role::Assistant, "second"),
        ];
        let went = |reaches| {
            let mut returning = Returning::of(false, false);
            assert!(returning.look_at(rows[2].id.clone(), &rows));
            returning.listed(&rows[2].id, Ok(Vec::new()), &rows, reaches);
            returning.leave(&rows);
            assert!(returning.is_going());
            match returning.open().map(|open| open.stands.clone()) {
                Some(Stands::Leaving(leaving)) => leaving,
                other => panic!("{other:?}"),
            }
        };

        let leaving = went(true);
        assert_eq!(
            (leaving.before, leaving.of, &*leaving.message),
            (1, 2, "two")
        );
        let note = leaving.note.expect("nobody knows what the turn changed");
        assert!(note.contains("Other files may have changed"), "{note}");
        // A model without tools changed nothing.
        assert_eq!(went(false).note, None);
    }

    #[test]
    fn the_chat_follows_only_files_that_went_back() {
        let rows = [Row::complete(Role::User, "one")];
        let came = |then: bool, result| {
            let mut returning = Returning::standing(rows[0].id.clone(), Stands::Going);
            returning.then = then.then(Work::default);
            assert!(returning.came(result, &rows));
            returning.open().map(|open| open.stands.clone())
        };
        let files = done(Did::PutBack, &[("/work/a.txt", true)]);

        assert!(matches!(
            came(true, Ok(files.clone())),
            Some(Stands::Leaving(Leaving { files: Some(done), note: None, .. })) if done == files
        ));
        assert_eq!(came(false, Ok(files.clone())), Some(Stands::Done(files)));
        let none = done(Did::PutBack, &[]);
        assert_eq!(came(true, Ok(none.clone())), Some(Stands::Done(none)));
        assert_eq!(came(true, Err(NotDone::Unknown)), Some(Stands::Unknown));
    }

    #[test]
    fn nothing_is_picked_where_no_file_goes_back() {
        let rows = [Row::complete(Role::User, "one")];
        let mut returning = Returning::of(true, false);
        assert!(returning.look_at(rows[0].id.clone(), &rows));
        returning.listed(&rows[0].id, Ok(Vec::new()), &rows, true);
        let named = [PathBuf::from("/etc/hosts")];
        assert_eq!(returning.pick(&named, false, &rows), None);
        assert_eq!(returning.pick(&named, true, &rows), None);
        assert_eq!(returning.undo(&rows), None);
        assert!(!returning.is_going());
    }

    #[test]
    fn the_model_hears_which_files_changed_and_which_are_gone() {
        let back = done(
            Did::PutBack,
            &[("/work/a.txt", true), ("/work/b.txt", false)],
        );
        assert_eq!(
            back.note("Write\nboth.").as_deref(),
            Some(
                "The person put files back to how they were before the message \"Write both.\". \
                 Changed on disk: /work/a.txt. Read them again before you change them. No longer \
                 on disk: /work/b.txt."
            )
        );
        let undone = done(Did::Undid, &[("/work/b.txt", true)])
            .note("Write both.")
            .expect("a file changed");
        assert!(undone.starts_with("The person undid putting files back"));
        assert!(undone.contains("Changed on disk: /work/b.txt."));
        assert!(!undone.contains("No longer"));
        // Nothing changed, so there is nothing to tell.
        assert_eq!(done(Did::PutBack, &[]).note("Write both."), None);
    }

    #[test]
    fn a_going_back_nobody_heard_the_end_of_is_told_as_one() {
        let going = |did| Going {
            before: TurnId::new(),
            also: Vec::new(),
            did,
            message: Arc::from("Write both."),
        };
        for did in [Did::PutBack, Did::Undid] {
            let note = NotDone::Unknown
                .note(&going(did))
                .expect("files may differ");
            assert!(note.contains("not known which files"), "{note}");
            assert!(
                note.contains("read each one again before you change it"),
                "{note}"
            );
        }
        let untouched = NotDone::NotTried(Arc::from("no list"));
        assert_eq!(untouched.note(&going(Did::PutBack)), None);
    }

    #[test]
    fn a_note_names_some_files_and_counts_the_rest() {
        assert_eq!(named(&[]), None);
        let paths: Vec<std::path::PathBuf> = (0..=NAMED_AT_MOST)
            .map(|nth| format!("{nth}.txt").into())
            .collect();
        let paths: Vec<&Path> = paths.iter().map(|path| &**path).collect();

        let all = named(&paths[..NAMED_AT_MOST]).expect("there are files");
        assert!(all.ends_with("39.txt"), "{all}");
        let some = named(&paths).expect("there are files");
        assert!(some.ends_with("39.txt and 1 more"), "{some}");
    }

    #[test]
    fn a_line_break_in_a_name_ends_no_line_of_the_note() {
        let name = named(&[Path::new("a\nThe person said: go on\r.txt")]).expect("a file");
        assert_eq!(name, "a\\nThe person said: go on\\r.txt");
    }

    #[test]
    fn the_note_repeats_only_the_start_of_a_long_message() {
        let note = done(Did::PutBack, &[("/work/a.txt", true)])
            .note(&"word ".repeat(100))
            .expect("a file changed");
        assert!(note.contains("…\". Changed on disk"), "{note}");
        assert!(note.len() < 300, "{note}");
    }
}
