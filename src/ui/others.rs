//! What the window says of the chats that go on without the person.
//!
//! They have their marks in the list. A question in one of them waits, and
//! is answered only there, so a line over the message box leads to it. When
//! the window is not in use, the system tells the person instead.
//!
//! They can work in other folders, and a line that names one says so. Where
//! several work in one folder, nothing keeps two of them from changing the
//! same file. So a question says who else is at work there, and the chat says
//! it once by itself, for calls that nobody is asked about.

use std::collections::HashMap;
use std::sync::Arc;

use acton_ai::attention::{About, Standing};
use acton_ai::types::ConversationId;

use crate::library::ChatId;

/// What stands over the message box of a chat that cannot go on.
pub(super) const FAILED: &str =
    "This chat can't go on, because what runs it failed too often. What was saved of it is there.";

/// A chat by its name in the list, and the folder it works in when that is
/// another one than the person is in.
pub(super) fn named(name: &str, folder: Option<&str>) -> String {
    folder.map_or_else(
        || format!("\"{name}\""),
        |folder| format!("\"{name}\" ({folder})"),
    )
}

/// What is said while the chats [`named`] in `asking` wait for an answer of the
/// person. `None` when none does.
pub(super) fn ask(asking: &[&str]) -> Option<String> {
    match asking {
        [] => None,
        [one] => Some(format!("{one} needs an answer.")),
        [one, other] => Some(format!("{one} and {other} need an answer.")),
        [one, rest @ ..] => Some(format!(
            "{one} and {} other chats need an answer.",
            rest.len()
        )),
    }
}

/// That the chats named `working` work in the folder of this one, where a
/// call is allowed that can change something in it. `None` when none does.
pub(super) fn in_this_folder(working: &[String]) -> Option<String> {
    match working {
        [] => None,
        [one] => Some(format!(
            "Another chat, \"{one}\", is working in this folder too."
        )),
        [one, other] => Some(format!(
            "Two other chats, \"{one}\" and \"{other}\", are working in this folder too."
        )),
        [one, rest @ ..] => Some(format!(
            "\"{one}\" and {} other chats are working in this folder too.",
            rest.len()
        )),
    }
}

/// The same over the message box, with what it means.
pub(super) fn same_files(working: &[String]) -> Option<String> {
    let says = in_this_folder(working)?;
    let who = if working.len() == 1 { "It" } else { "They" };
    Some(format!(
        "{says} {who} can change the same files as this one."
    ))
}

/// The other chats at work in the folder of this one, and of which of them
/// the person was told.
///
/// They are told of each once, when it works at the same time as this chat.
/// It stands there until they put it away or that chat is done. Then it is
/// not said again of that chat, however often it goes to work.
#[derive(Debug, Default)]
pub(super) struct WorkBeside {
    now: Arc<[ConversationId]>,
    /// The ones that are being told of.
    said: Vec<ConversationId>,
    /// The ones the person was told of before.
    told: Vec<ConversationId>,
}

impl WorkBeside {
    /// For a chat in which the person was `told` of some already.
    pub(super) fn after(told: Vec<ConversationId>) -> Self {
        Self {
            told,
            ..Self::default()
        }
    }

    /// The others at work are the ones in `now`, and this chat `works` or
    /// does not. Says whether they are others than before.
    pub(super) fn follow(&mut self, now: &Arc<[ConversationId]>, works: bool) -> bool {
        let (said, done) = std::mem::take(&mut self.said)
            .into_iter()
            .partition(|chat| now.contains(chat));
        self.said = said;
        self.told.extend::<Vec<_>>(done);
        if works {
            let new = now
                .iter()
                .filter(|chat| !self.told.contains(chat) && !self.said.contains(chat));
            let new: Vec<_> = new.cloned().collect();
            self.said.extend(new);
        }
        let changed = self.now != *now;
        self.now = Arc::clone(now);
        changed
    }

    /// The others at work, the one that began first in front.
    pub(super) fn now(&self) -> &[ConversationId] {
        &self.now
    }

    /// The ones to tell the person of.
    pub(super) fn to_say(&self) -> &[ConversationId] {
        &self.said
    }

    /// The person has read of the ones in `read`.
    pub(super) fn put_away(&mut self, read: &[ConversationId]) {
        let (read, said) = std::mem::take(&mut self.said)
            .into_iter()
            .partition(|chat| read.contains(chat));
        self.said = said;
        self.told.extend::<Vec<_>>(read);
    }

    /// Of which the person was told, for the window that shows the chat
    /// next. What still stands there is said again.
    pub(super) fn told(&self) -> Vec<ConversationId> {
        self.told.clone()
    }
}

/// How a chat stands, as a part of what a button that opens it is called.
pub(super) const fn spoken(standing: Standing) -> &'static str {
    match standing {
        Standing::Working => ", which is working",
        Standing::NeedsAnswer => ", which needs an answer",
        Standing::Finished => ", which has finished",
        Standing::Failed => ", which has failed",
        _ => "",
    }
}

/// What to call the person for, and which chat it is, when the other chats
/// stood as in `before` and stand as in `now`. A question comes before
/// anything that ended.
pub(super) fn news(
    before: &HashMap<ChatId, Standing>,
    now: &HashMap<ChatId, Standing>,
) -> Option<(About, ChatId)> {
    let new = |standing: Standing| {
        let mut chats = now.iter().filter(|(_, stands)| **stands == standing);
        let chat = chats.find(|(id, _)| before.get(*id) != Some(&standing));
        chat.map(|(id, _)| id.clone())
    };
    let calls = [
        (Standing::NeedsAnswer, About::Question),
        (Standing::Failed, About::Failed),
        (Standing::Finished, About::Finished),
    ];
    let mut calls = calls.into_iter();
    calls.find_map(|(standing, about)| Some((about, new(standing)?)))
}

/// What is said of a chat that failed before anything of it was saved.
pub(super) fn lost(name: &str) -> String {
    format!("The chat \"{name}\" failed before anything of it was saved. It can't be opened again.")
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use super::*;

    #[test]
    fn the_line_names_the_chats_that_ask() {
        assert_eq!(ask(&[]), None);
        let said = |asking: &[&str]| {
            let asking: Vec<_> = asking.iter().map(|name| named(name, None)).collect();
            let asking: Vec<_> = asking.iter().map(String::as_str).collect();
            ask(&asking).expect("somebody asks")
        };
        assert_eq!(
            said(&["Sort the notes"]),
            "\"Sort the notes\" needs an answer."
        );
        assert_eq!(said(&["One", "Two"]), "\"One\" and \"Two\" need an answer.");
        assert_eq!(
            said(&["One", "Two", "Three"]),
            "\"One\" and 2 other chats need an answer."
        );
        let there = named("One", Some("~/site"));
        assert_eq!(
            ask(&[&there]).as_deref(),
            Some("\"One\" (~/site) needs an answer.")
        );
    }

    #[test]
    fn a_question_names_who_else_works_in_the_folder() {
        let named = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        assert_eq!(in_this_folder(&[]), None);
        assert_eq!(same_files(&[]), None);
        assert_eq!(
            in_this_folder(&named(&["Sort the notes"])).as_deref(),
            Some("Another chat, \"Sort the notes\", is working in this folder too.")
        );
        assert_eq!(
            in_this_folder(&named(&["One", "Two"])).as_deref(),
            Some("Two other chats, \"One\" and \"Two\", are working in this folder too.")
        );
        assert_eq!(
            same_files(&named(&["One", "Two", "Three"])).as_deref(),
            Some(
                "\"One\" and 2 other chats are working in this folder too. They can change the \
                 same files as this one."
            )
        );
        assert_eq!(
            same_files(&named(&["One"])).as_deref(),
            Some(
                "Another chat, \"One\", is working in this folder too. It can change the same \
                 files as this one."
            )
        );
    }

    #[test]
    fn the_person_is_told_of_each_chat_beside_this_one_once() {
        let (one, other) = (ConversationId::new(), ConversationId::new());
        let at_work = |chats: &[&ConversationId]| -> Arc<[ConversationId]> {
            chats.iter().map(|chat| (*chat).clone()).collect()
        };
        let mut beside = WorkBeside::default();

        // Nothing is said while this chat has nothing to do.
        assert!(beside.follow(&at_work(&[&one]), false));
        assert_eq!(beside.now(), from_ref(&one));
        assert!(beside.to_say().is_empty());

        // It stands there while the other works, also once this one is done.
        assert!(!beside.follow(&at_work(&[&one]), true));
        assert_eq!(beside.to_say(), from_ref(&one));
        beside.follow(&at_work(&[&one]), false);
        assert_eq!(beside.to_say(), from_ref(&one));
        beside.follow(&at_work(&[]), true);
        assert!(beside.to_say().is_empty());
        beside.follow(&at_work(&[&one]), true);
        assert!(beside.to_say().is_empty(), "it was said before");

        // Another one is new, until it is put away.
        beside.follow(&at_work(&[&one, &other]), true);
        assert_eq!(beside.to_say(), from_ref(&other));
        beside.put_away(from_ref(&one));
        assert_eq!(beside.to_say(), from_ref(&other), "it was not read");
        beside.put_away(from_ref(&other));
        beside.follow(&at_work(&[&one, &other]), true);
        assert!(beside.to_say().is_empty());
    }

    #[test]
    fn a_chat_that_is_shown_again_does_not_repeat_what_was_put_away() {
        let (one, other) = (ConversationId::new(), ConversationId::new());
        let mut before = WorkBeside::default();
        before.follow(&[one.clone()].into(), true);
        before.put_away(from_ref(&one));
        let both: Arc<[ConversationId]> = [one, other.clone()].into();
        before.follow(&both, true);

        let mut again = WorkBeside::after(before.told());
        again.follow(&both, true);
        assert_eq!(again.to_say(), [other], "nobody has read of that one");
    }

    #[test]
    fn the_person_is_called_once_for_what_is_new() {
        let (one, other) = (ChatId::new(), ChatId::new());
        let stand = |chats: &[(&ChatId, Standing)]| -> HashMap<ChatId, Standing> {
            chats
                .iter()
                .map(|(id, how)| ((*id).clone(), *how))
                .collect()
        };
        let works = stand(&[(&one, Standing::Working), (&other, Standing::Working)]);
        assert_eq!(news(&HashMap::new(), &works), None);

        let asks = stand(&[(&one, Standing::NeedsAnswer), (&other, Standing::Finished)]);
        assert_eq!(news(&works, &asks), Some((About::Question, one.clone())));
        assert_eq!(news(&asks, &asks), None);

        let done = stand(&[(&one, Standing::Finished), (&other, Standing::Finished)]);
        assert_eq!(news(&asks, &done), Some((About::Finished, one.clone())));
        let failed = stand(&[(&one, Standing::Failed), (&other, Standing::Finished)]);
        assert_eq!(news(&done, &failed), Some((About::Failed, one.clone())));
        // It was opened, so it is not one of the others any more.
        assert_eq!(news(&failed, &stand(&[(&one, Standing::Failed)])), None);
    }
}
