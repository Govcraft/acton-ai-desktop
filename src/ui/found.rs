//! Finding a saved chat by typing, in the field over the list of them.
//!
//! Which chats the words mean is the engine's to say
//! ([`Listed::is_found`]). Here is which of them the list shows, which one
//! the keys are at, and what a row says so that nobody has to wonder why it
//! is there.

use std::ops::Range;

use gpui_kit::component::input::InputState;
use gpui_kit::{App, Entity, Focusable as _, SharedString, Subscription, Window};

use super::reveal::Reveal;
use super::window::Way;
use crate::library::{ChatId, Listed};
use crate::trust::shown;

/// What the empty field says.
pub(super) const FIND: &str = "Find a saved chat";

/// The keys that work while something is typed.
pub(super) const KEYS: &str = "↑↓ · Enter opens · Esc clears";

/// The most of a question a row shows, in characters.
const PART: usize = 72;

/// How much of it stands in front of the word that was found.
const LEAD: usize = 16;

/// The most of a text that is looked at for the word. The engine keeps less
/// than that of a question.
const TEXT: usize = 600;

/// The field, and where the person is in what it finds.
pub(super) struct Finding {
    pub(super) input: Entity<InputState>,
    /// The chat the keys are at. `None` for the first one.
    pub(super) marked: Option<ChatId>,
    /// Where the list is scrolled to. What opens on one of its chats is
    /// brought into view.
    pub(super) reveal: Reveal,
    pub(super) _events: Subscription,
}

impl Finding {
    /// What is typed. `None` when nothing is, and the list is as always.
    pub(super) fn words(&self, cx: &App) -> Option<SharedString> {
        let typed = self.input.read(cx).value();
        (!typed.trim().is_empty()).then_some(typed)
    }

    /// Whether what the person types goes into the field.
    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }

    /// Goes back to the first chat of the list.
    pub(super) fn rewind(&mut self) {
        self.marked = None;
        self.reveal.rewind();
    }
}

/// The chats that were found, in the order of the list.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Found<'a> {
    /// The ones to choose from. An earlier version of a chat stands by
    /// itself here.
    pub(super) chats: Vec<&'a Listed>,
    /// Whether the chat that is open is one too. It has its card, so it is
    /// not among the others.
    pub(super) open: bool,
}

impl<'a> Found<'a> {
    /// The chats among `chats` that a person who types `words` means, where
    /// `open` is the one this window has.
    pub(super) fn among(chats: &'a [Listed], open: Option<&ChatId>, words: &str) -> Self {
        let (opened, others): (Vec<_>, Vec<_>) = chats
            .iter()
            .filter(|chat| chat.is_found(words))
            .partition(|chat| open == Some(&chat.id));
        Self {
            chats: others,
            open: !opened.is_empty(),
        }
    }

    /// The place of the chat the keys are at: `marked`, or the first one
    /// when that is not here.
    pub(super) fn place(&self, marked: Option<&ChatId>) -> usize {
        marked
            .and_then(|marked| self.chats.iter().position(|chat| chat.id == *marked))
            .unwrap_or(0)
    }

    /// The place one further `way` from `marked`. The list ends at both
    /// ends.
    pub(super) fn step(&self, marked: Option<&ChatId>, way: Way) -> usize {
        let at = self.place(marked);
        match way {
            Way::Up => at.saturating_sub(1),
            Way::Down => (at + 1).min(self.chats.len().saturating_sub(1)),
        }
    }

    /// What stands under the field: the keys, or that there is nothing to
    /// choose.
    pub(super) const fn says(&self) -> &'static str {
        match (self.chats.is_empty(), self.open) {
            (false, _) => KEYS,
            (true, true) => "Only the chat you have open has that.",
            (true, false) => {
                "No saved chat has that in its title, or in its first or its last question."
            }
        }
    }
}

/// Why `chat` was found, where its `name` does not show it: a part of the
/// question, or of the rest of its title, for the words that are not in the
/// name.
pub(super) fn why(chat: &Listed, name: &str, words: &str) -> Vec<String> {
    let name = name.to_lowercase();
    let words = words.to_lowercase();
    let mut unseen: Vec<&str> = words
        .split_whitespace()
        .filter(|word| !name.contains(word))
        .collect();
    let texts = [
        ("Asked", chat.latest.as_deref()),
        ("Asked", chat.opening.as_deref()),
        ("Title", chat.title.as_deref()),
    ];
    let mut parts = Vec::new();
    for (kind, text) in texts {
        let text = shown::one_line(text.unwrap_or_default(), TEXT);
        while let Some((word, at)) = unseen
            .iter()
            .find_map(|word| find(&text, word).map(|at| (*word, at)))
        {
            let part = part(&text, &at);
            let there = part.to_lowercase();
            unseen.retain(|other| *other != word && !there.contains(other));
            parts.push(format!("{kind}: \"{part}\""));
        }
    }
    parts
}

/// Where `word`, in lower case, stands in `text`.
fn find(text: &str, word: &str) -> Option<Range<usize>> {
    // A letter can take more or fewer bytes in lower case, so each keeps
    // where it came from.
    let mut lower = String::with_capacity(text.len());
    let mut letters = Vec::with_capacity(text.len());
    for (at, letter) in text.char_indices() {
        letters.push((lower.len(), at..at + letter.len_utf8()));
        lower.extend(letter.to_lowercase());
    }
    let start = lower.find(word)?;
    let end = start + word.len();
    let first = letters.iter().rfind(|(at, _)| *at <= start)?;
    let last = letters.iter().rfind(|(at, _)| *at < end)?;
    Some(first.1.start..last.1.end)
}

/// The part of `text` around what is at `at`, cut between words where that
/// is possible. A short text is there as a whole.
fn part(text: &str, at: &Range<usize>) -> String {
    if text.chars().count() <= PART {
        return text.to_owned();
    }
    let before = &text[..at.start];
    let start = match before.char_indices().rev().nth(LEAD) {
        // The word that is cut there is left out.
        Some((cut, _)) => before[cut..].find(' ').map_or(cut, |space| cut + space + 1),
        None => 0,
    };
    let end = match text[start..].char_indices().nth(PART) {
        Some((cut, _)) => {
            let cut = (start + cut).max(at.end);
            text[at.end..cut]
                .rfind(' ')
                .map_or(cut, |space| at.end + space)
        }
        None => text.len(),
    };
    let ahead = if start > 0 { "…" } else { "" };
    let behind = if end < text.len() { "…" } else { "" };
    format!("{ahead}{}{behind}", &text[start..end])
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use acton_ai::memory::SessionSummary;
    use acton_ai::types::ConversationId;

    use super::*;
    use crate::library::Findable;

    fn chat(title: Option<&str>, opening: Option<&str>, latest: Option<&str>) -> Listed {
        let id = ChatId::new();
        let conversation = ConversationId::new();
        let listed: SessionSummary = serde_json::from_value(serde_json::json!({
            "name": id.to_string(),
            "conversation_id": conversation,
            "created_at": "2026-12-25 10:00:00",
            "last_active": "2026-12-25 10:05:00",
            "message_count": 2,
            "title": title,
            "opening": opening,
            "latest": latest,
        }))
        .expect("a chat of the engine's list");
        Listed {
            id,
            conversation,
            title: title.map(Arc::from),
            opening: opening.map(Arc::from),
            latest: latest.map(Arc::from),
            findable: Findable::from(listed),
            folder: None,
            created: Arc::from("2026-12-25 10:00:00"),
            last_active: Arc::from("2026-12-25 10:05:00"),
            messages: 2,
            set_aside: None,
            under: None,
            elsewhere: false,
        }
    }

    fn titled(title: &str) -> Listed {
        chat(Some(title), None, None)
    }

    #[test]
    fn the_chat_that_is_open_is_found_and_not_among_the_others() {
        let mut chats = [titled("one"), titled("two"), titled("one more")];
        chats[2].under = Some(chats[0].id.clone());

        let found = Found::among(&chats, Some(&chats[0].id), "One");
        // An earlier version is there without the chat it is of.
        assert_eq!(found.chats, [&chats[2]]);
        assert!(found.open);
        assert_eq!(found.says(), KEYS);

        let only = Found::among(&chats[..2], Some(&chats[0].id), "One");
        assert_eq!(only.chats, Vec::<&Listed>::new());
        assert!(only.says().starts_with("Only the chat you have open"));
        let none = Found::among(&chats, None, "four");
        assert!(none.says().starts_with("No saved chat"));
    }

    #[test]
    fn each_word_may_be_in_another_text_of_the_chat() {
        let chats = [
            chat(Some("Trip"), Some("How do I get to Lisbon?"), None),
            chat(None, Some("Bake bread"), Some("With which flour?")),
        ];
        let found = |words| Found::among(&chats, None, words).chats;
        assert_eq!(found("lisbon trip"), [&chats[0]]);
        assert_eq!(found("FLOUR"), [&chats[1]]);
        assert_eq!(found("trip flour"), Vec::<&Listed>::new());
        // The ID the chat is saved under is nothing a person can look for.
        assert!(found(&chats[0].id.to_string()).is_empty());
    }

    #[test]
    fn the_keys_stay_in_the_list_and_begin_at_the_first_chat() {
        let chats = [titled("one"), titled("two"), titled("three")];
        let found = Found::among(&chats, None, "");
        let id = |place: usize| Some(&chats[place].id);
        assert_eq!(found.place(None), 0);
        assert_eq!(found.step(None, Way::Up), 0);
        assert_eq!(found.step(None, Way::Down), 1);
        assert_eq!(found.step(id(1), Way::Down), 2);
        assert_eq!(found.step(id(2), Way::Down), 2);
        assert_eq!(found.step(id(2), Way::Up), 1);

        // The one they were at was deleted, or is no longer found.
        assert_eq!(found.place(Some(&ChatId::new())), 0);
        let none = Found::among(&chats, None, "four");
        assert_eq!(none.step(None, Way::Down), 0);
    }

    #[test]
    fn a_row_says_only_what_its_name_does_not_show() {
        let trip = chat(
            Some("Trip to Lisbon"),
            Some("How do I get to Lisbon?"),
            Some("And back by\ntrain from Porto?"),
        );
        let why = |words| why(&trip, "Trip to Lisbon", words);
        assert_eq!(why("lisbon TRIP"), Vec::<String>::new());
        assert_eq!(
            why("lisbon porto train"),
            ["Asked: \"And back by train from Porto?\""]
        );
        // One word in each question.
        assert_eq!(
            why("how porto"),
            [
                "Asked: \"And back by train from Porto?\"",
                "Asked: \"How do I get to Lisbon?\""
            ]
        );
    }

    #[test]
    fn a_row_says_the_part_of_a_long_text_where_the_word_is() {
        let long = format!(
            "{} the lighthouse {}",
            "before ".repeat(12),
            "after ".repeat(30)
        );
        let asked = chat(Some("Coast"), None, Some(&long));
        let [said] = &why(&asked, "Coast", "LIGHT")[..] else {
            panic!("one part of the question");
        };
        assert!(said.starts_with("Asked: \"…before "), "{said}");
        assert!(said.contains("the lighthouse after"), "{said}");
        assert!(said.ends_with("after…\""), "{said}");
        assert!(said.chars().count() < PART + 15, "{said}");

        // The end of a title that is cut in the list.
        let title = "The plan for the week after the next one, and the lighthouse";
        assert_eq!(
            why(
                &titled(title),
                "The plan for the week after the next one,…",
                "house"
            ),
            [format!("Title: \"{title}\"")]
        );
        // A word that is longer than the part is there to its end.
        let word = "x".repeat(PART * 2);
        let [said] = &why(&chat(None, Some(&word), None), "Untitled chat", &word)[..] else {
            panic!("one part of the question");
        };
        assert!(said.contains(&word));
    }

    #[test]
    fn a_word_is_found_where_lower_case_takes_other_room() {
        // Its lower case has one byte more, and it stands in front.
        let text = "İİİ Straße ÖL";
        let at = find(text, "öl").expect("it is there");
        assert_eq!(&text[at], "ÖL");
        let at = find(text, "straße").expect("it is there");
        assert_eq!(&text[at], "Straße");
        assert_eq!(find(text, "oil"), None);
    }
}
