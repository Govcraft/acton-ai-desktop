//! What the person wrote in a chat and did not send, while another chat is
//! open.
//!
//! Words belong to the chat they were written in. They are put by when the
//! window leaves it and stand in its message box again when it is back.
//!
//! What is put by here is exactly what was written, for as long as the app
//! runs. The engine keeps the same on the disk as the person writes
//! ([`crate::chat::Intent::Written`]), without the keys in it and without
//! what is too large. That is what a chat has back when nothing is put by
//! for it: after the app was closed.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use acton_ai::input::{self, DroppedPicture, NotWritten, SavedUnsent};
use acton_ai::mention::ReadPaste;
use gpui_kit::Task;

use super::copied::Unsent;
use super::window::Brought;
use crate::library::ChatId;
use crate::trust::shown;

/// How long the person writes on before it is kept again.
const SOON: Duration = Duration::from_millis(300);
/// The same with pictures, which are large.
const LATER: Duration = Duration::from_secs(2);

/// What is said over the message box when words are back in it that were
/// written before the app was closed.
const BACK: &str = "What you had not sent is back in the box.";

/// Which chat something was written in. `None` is the one in which nothing
/// was said yet: it is in no list, and there is one of it.
pub(super) type WrittenIn = Option<ChatId>;

/// What stands in a chat's message box, and what it takes to put it there
/// again.
#[derive(Clone, Debug, Default)]
pub(super) struct Unsaid {
    /// What was typed, and the messages that waited before it.
    pub(super) text: String,
    /// What the person dropped or pasted of the pictures the text names.
    pub(super) dropped: Vec<(Option<usize>, ReadPaste)>,
    /// How the text names those pictures.
    pub(super) mentions: Vec<String>,
    /// The pictures beside the text.
    pub(super) pictures: Vec<Unsent>,
    /// What the text names behind an `@` as it was in another folder.
    pub(super) names: Vec<String>,
    /// The folder the text was written in, where its names are looked for.
    pub(super) folder: Option<PathBuf>,
}

impl Unsaid {
    /// What was brought along for a chat that the window did not get to show,
    /// in `folder`.
    pub(super) fn left(brought: Brought, folder: Option<PathBuf>) -> Self {
        Self {
            text: brought.draft,
            dropped: brought.dropped,
            pictures: brought.pictures,
            names: brought.names,
            mentions: Vec::new(),
            folder,
        }
    }

    pub(super) fn is_nothing(&self) -> bool {
        self.text.trim().is_empty() && self.pictures.is_empty()
    }

    /// The same for the engine to keep. A picture nobody has looked at yet
    /// is not in it: it may not be one that can go.
    pub(super) fn into_kept(self) -> input::Unsent {
        let ready = self.pictures.into_iter().filter_map(|one| match one {
            Unsent::Ready(picture) => Some(picture),
            Unsent::Raw(_) => None,
        });
        let mut keep = input::Unsent::new(self.text).with_pictures(ready);
        let dropped = self.dropped.into_iter();
        keep.dropped = dropped
            .map(|(at, paste)| DroppedPicture::new(at, paste.text))
            .collect();
        keep.names = self.mentions;
        keep.folder = self.folder;
        keep
    }
}

impl From<&input::Unsent> for Unsaid {
    /// What the engine kept. A paste that does not stand where it stood is
    /// only text now.
    fn from(kept: &input::Unsent) -> Self {
        let read = |one: &DroppedPicture| {
            let stands = |at: usize| {
                let rest = kept.text.get(at..);
                rest.is_some_and(|rest| rest.starts_with(&one.pasted))
            };
            let paste = ReadPaste::new(&one.pasted)?;
            one.at.is_none_or(stands).then_some((one.at, paste))
        };
        Self {
            text: kept.text.clone(),
            dropped: kept.dropped.iter().filter_map(read).collect(),
            mentions: kept.names.clone(),
            pictures: kept.pictures.iter().cloned().map(Unsent::Ready).collect(),
            names: Vec::new(),
            folder: kept.folder.clone(),
        }
    }
}

/// Something to say over the message box about words that were kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfTheKept {
    /// The line.
    pub(super) says: String,
    /// Whether something is lost, or will be.
    pub(super) amiss: bool,
}

/// What to say of words that are back after the app was closed, and of what
/// is missing from them.
pub(super) fn back(saved: &SavedUnsent) -> OfTheKept {
    let NotWritten { keys, pictures, .. } = &saved.lost;
    let mut says = vec![BACK.to_owned()];
    if *keys {
        says.push("A key was taken out of it, so type that again.".to_owned());
    }
    if !pictures.is_empty() {
        let names: Vec<String> = pictures.iter().map(|name| shown::name(name)).collect();
        says.push(format!(
            "Too large to be kept, so add it again: {}.",
            names.join(", ")
        ));
    }
    OfTheKept {
        says: says.join(" "),
        amiss: !saved.lost.is_nothing(),
    }
}

/// Has what stands in the message box kept while the person writes: not with
/// every key, and once more when the window leaves the chat.
#[derive(Debug, Default)]
pub(super) struct KeepWords {
    /// Waits a moment, while there is something new to keep.
    waits: Option<Task<()>>,
    /// Whether something may be kept of this chat. If not, an empty box
    /// needs no word: what could not be read is left where it is.
    any: bool,
}

impl KeepWords {
    /// For a chat of which something may be kept already, if `any`.
    pub(super) const fn new(any: bool) -> Self {
        Self { waits: None, any }
    }

    /// Something changed. Gives how long to wait before it is kept, unless
    /// that is on its way already.
    pub(super) const fn changed(&self, pictures: bool) -> Option<Duration> {
        match (&self.waits, pictures) {
            (Some(_), _) => None,
            (None, true) => Some(LATER),
            (None, false) => Some(SOON),
        }
    }

    /// `task` waits that long.
    pub(super) fn waits(&mut self, task: Task<()>) {
        self.waits = Some(task);
    }

    /// Whether something changed since it was kept last. It is kept now.
    pub(super) fn is_due(&mut self) -> bool {
        self.waits.take().is_some()
    }

    /// Whether the engine has to hear of a box that is `empty` or not.
    pub(super) const fn tells(&mut self, empty: bool) -> bool {
        let tells = self.any || !empty;
        self.any = !empty;
        tells
    }
}

/// What was written in each chat the window has left.
#[derive(Debug, Default)]
pub(super) struct PutBy(HashMap<WrittenIn, Unsaid>);

impl PutBy {
    /// Puts by what was written in a chat. Nothing takes the place of what
    /// was there before, too: the person took it out.
    pub(super) fn put(&mut self, chat: WrittenIn, written: Unsaid) {
        if written.is_nothing() {
            self.0.remove(&chat);
        } else {
            self.0.insert(chat, written);
        }
    }

    /// The window goes from one chat to another, and what was `written` in
    /// the one it leaves is put by. Nothing is where both are the same: a chat
    /// that failed is opened anew. Then what was written is given back, for
    /// the message box it goes to. Nobody else has what was typed after the
    /// chat had failed.
    pub(super) fn turns(
        &mut self,
        from: WrittenIn,
        written: Unsaid,
        to: &WrittenIn,
    ) -> Option<Unsaid> {
        self.take(to);
        if from == *to {
            return Some(written).filter(|written| !written.is_nothing());
        }
        self.put(from, written);
        None
    }

    /// Gives back what was written in a chat, for its message box.
    pub(super) fn take(&mut self, chat: &WrittenIn) -> Unsaid {
        self.0.remove(chat).unwrap_or_default()
    }

    /// What was written in a chat, which stays put by.
    pub(super) fn of(&self, chat: &WrittenIn) -> Option<&Unsaid> {
        self.0.get(chat)
    }

    /// The chats something waits in.
    pub(super) fn chats(&self) -> HashSet<WrittenIn> {
        self.0.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Unsaid {
        Unsaid {
            text: text.to_owned(),
            ..Unsaid::default()
        }
    }

    #[test]
    fn each_chat_has_its_own_words_back() {
        let (one, other) = (Some(ChatId::new()), Some(ChatId::new()));
        let mut put_by = PutBy::default();
        put_by.put(one.clone(), words("for the one"));
        put_by.put(None, words("for a new chat"));
        assert_eq!(put_by.chats(), HashSet::from([one.clone(), None]));

        assert_eq!(put_by.take(&other).text, "");
        let there = put_by.of(&one).map(|written| written.text.as_str());
        assert_eq!(there, Some("for the one"));
        assert_eq!(put_by.take(&one).text, "for the one");
        // They are in the message box now, and nowhere else.
        assert_eq!(put_by.take(&one).text, "");
        assert_eq!(put_by.take(&None).text, "for a new chat");
        assert!(put_by.chats().is_empty());
    }

    #[test]
    fn words_go_along_to_the_same_chat_when_it_is_opened_anew() {
        let (one, other) = (Some(ChatId::new()), Some(ChatId::new()));
        let mut put_by = PutBy::default();
        put_by.put(other.clone(), words("before"));
        let along = put_by.turns(one.clone(), words("for the one"), &other);
        assert!(along.is_none());
        assert_eq!(put_by.chats(), HashSet::from([one.clone()]));

        for same in [one, None] {
            let along = put_by.turns(same.clone(), words("and more"), &same);
            assert_eq!(
                along.map(|written| written.text).as_deref(),
                Some("and more")
            );
            assert!(put_by.chats().is_empty());
            // What was kept of it counts then.
            assert!(put_by.turns(same.clone(), words(" "), &same).is_none());
        }
    }

    #[test]
    fn a_box_that_was_emptied_leaves_nothing_behind() {
        let chat = Some(ChatId::new());
        let mut put_by = PutBy::default();
        put_by.put(chat.clone(), words("one"));
        put_by.put(chat.clone(), words(" \n"));
        assert!(put_by.chats().is_empty());
        assert_eq!(put_by.take(&chat).text, "");
    }

    #[test]
    fn what_the_engine_keeps_is_the_same_when_it_is_back() {
        let paste = |text: &str| ReadPaste::new(text).expect("a path");
        let picture = acton_ai::messages::Image::from_base64("image/png", "aGVsbG8=");
        let written = Unsaid {
            text: "See @a.png and /x/b.png".to_owned(),
            dropped: vec![(None, paste("/x/a.png")), (Some(15), paste("/x/b.png"))],
            mentions: vec!["@a.png".to_owned()],
            pictures: vec![Unsent::Ready(picture.clone())],
            names: Vec::new(),
            folder: Some(PathBuf::from("/x")),
        };
        let mut kept = written.clone().into_kept();
        let again = Unsaid::from(&kept);
        assert_eq!(again.text, written.text);
        assert_eq!(again.dropped, written.dropped);
        assert_eq!(again.mentions, written.mentions);
        assert_eq!(again.folder, written.folder);
        assert!(matches!(&again.pictures[..], [Unsent::Ready(one)] if *one == picture));

        // Something was taken out before it, so it stands elsewhere.
        kept.text = "@a.png and /x/b.png".to_owned();
        assert_eq!(Unsaid::from(&kept).dropped, written.dropped[..1]);
        // That is no place between two letters.
        kept.text = "éééééééééé".to_owned();
        assert_eq!(Unsaid::from(&kept).dropped, written.dropped[..1]);
    }

    #[test]
    fn the_person_hears_what_is_missing() {
        let saved = |lost| SavedUnsent::new(input::Unsent::new("one"), lost);
        let all = back(&saved(NotWritten::default()));
        assert!(all.says == BACK && !all.amiss);
        let names = vec!["big.png".to_owned(), "huge.png".to_owned()];
        let OfTheKept { says, amiss } = back(&saved(NotWritten::new(true, names)));
        assert!(amiss);
        assert!(says.starts_with(BACK) && says.contains("key"), "{says}");
        assert!(says.ends_with("add it again: big.png, huge.png."), "{says}");
    }

    #[test]
    fn an_empty_box_is_told_only_where_something_was_kept() {
        let mut keep = KeepWords::new(false);
        assert!(!keep.is_due() && !keep.tells(true));
        assert!(keep.tells(false) && keep.tells(true) && !keep.tells(true));
        assert!(KeepWords::new(true).tells(true));
        assert!(keep.changed(true) > keep.changed(false));
    }
}
