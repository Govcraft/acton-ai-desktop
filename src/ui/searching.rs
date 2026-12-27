//! Finding a message the person sent earlier, in the field over the message
//! box.
//!
//! Which message the letters mean and which one comes before it are the
//! engine's to say ([`Search`]), and so is what was typed in the other
//! chats ([`crate::typed`]). Here is what the field makes of it, how that
//! looks, and how the message that is taken goes with what was being
//! written.

use std::ops::Range;
use std::sync::Arc;

use acton_ai::input::{Found, Search};
use acton_ai::types::ConversationId;
use gpui_kit::component::input::{IndentInline, Input, InputState, MoveDown, MoveUp};
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, HighlightStyle, SharedString, Stateful, StyledText,
    Subscription, deferred, div, relative,
};

use super::format;
use super::window::{ChatWindow, Way};
use crate::library::Listed;
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::typed::Elsewhere;

/// What the empty field says.
pub(super) const FIND: &str = "Type some letters of an earlier message";

/// The keys that work while the field is there.
const KEYS: &str = "Ctrl R or Up older · Down newer · Enter takes it · Esc back";

/// The most of a message that is shown, in lines and in characters.
const LINES: usize = 6;
const PART: usize = 480;

/// How much of its line stands in front of the letters, where the message
/// is not shown from its start.
const LEAD: usize = 80;

/// The other chats a search looks through, with the name each has in the
/// window.
type Others = Vec<(ConversationId, String)>;

/// The search the person is in.
pub(super) struct Searching {
    pub(super) input: Entity<InputState>,
    search: Search,
    /// The chats that were asked for, until it is known what was typed in
    /// them.
    waits_for: Option<Others>,
    pub(super) _events: Subscription,
}

impl Searching {
    /// Begins it with what was sent in the open chat, the oldest first.
    /// What was typed in `others` comes later.
    pub(super) fn new(
        input: Entity<InputState>,
        sent: &[Arc<str>],
        others: &[&Listed],
        events: Subscription,
    ) -> Self {
        let others: Others = others
            .iter()
            .map(|chat| (chat.conversation.clone(), format::chat_name(chat)))
            .collect();
        Self {
            input,
            search: Search::new(sent),
            waits_for: (!others.is_empty()).then_some(others),
            _events: events,
        }
    }

    /// The other chats that it has to be read for.
    pub(super) fn looks_in(&self) -> Vec<ConversationId> {
        let others = self.waits_for.iter().flatten();
        others.map(|(chat, _)| chat.clone()).collect()
    }

    /// The field has `text` in it now.
    pub(super) fn typed(&mut self, text: &str) {
        follow(&mut self.search, text);
    }

    /// What was typed in the other chats is here. Whether that is news.
    pub(super) fn hears(&mut self, typed: &Elsewhere) -> bool {
        let Some(others) = self.waits_for.take() else {
            return false;
        };
        add(&mut self.search, &others, typed);
        true
    }

    pub(super) fn older(&mut self) {
        self.search.older();
    }

    pub(super) fn newer(&mut self) {
        self.search.newer();
    }

    /// The message that is shown.
    pub(super) fn found(&self) -> Option<Arc<str>> {
        self.search.found().map(|found| found.text)
    }
}

/// Has `search` look for `text`, which the person changed anywhere in it.
fn follow(search: &mut Search, text: &str) {
    while !text.starts_with(search.words()) {
        search.take_back();
    }
    let more = &text[search.words().len()..];
    if !more.is_empty() {
        search.type_text(more);
    }
}

/// Adds what was typed in `others`, each under its name.
fn add(search: &mut Search, others: &Others, typed: &Elsewhere) {
    for (chat, sent) in typed.iter() {
        if let Some((_, name)) = others.iter().find(|(other, _)| other == chat) {
            search.add_from(name, sent);
        }
    }
}

/// What stands where the message would.
const fn nothing(typed_any: bool, waits: bool) -> Option<&'static str> {
    match (typed_any, waits) {
        (false, _) => None,
        (true, true) => Some("Not in this chat. The other chats are still being read."),
        (true, false) => Some("No earlier message has this."),
    }
}

/// Which chat a message was sent in, if it was another one.
fn whence(found: &Found) -> Option<String> {
    let chat = found.chat.as_ref()?;
    Some(format!("From the chat \"{chat}\""))
}

/// The part of `text` to show, with the letters at `at` in it, and where
/// they are in that part.
fn part(text: &str, at: &Range<usize>) -> (String, Range<usize>) {
    let line = text[..at.start].rfind('\n').map_or(0, |end| end + 1);
    let above = text[..at.start].matches('\n').count();
    let ahead = text[..at.start].chars().count();
    // From the start, unless what was found would not be there then.
    let start = if above < LINES - 1 && ahead < PART / 2 {
        0
    } else {
        let before = &text[line..at.start];
        let lead = before.char_indices().rev().nth(LEAD);
        lead.map_or(line, |(cut, letter)| line + cut + letter.len_utf8())
    };
    let length = |end: usize| start + end;
    let by_lines = text[start..].match_indices('\n').nth(LINES - 1);
    let by_letters = text[start..].char_indices().nth(PART);
    let end = [by_lines.map(|(end, _)| end), by_letters.map(|(end, _)| end)]
        .into_iter()
        .flatten()
        .map(length)
        .min()
        .unwrap_or(text.len())
        .max(at.end);
    let ahead = if start > 0 { "…" } else { "" };
    let behind = if end < text.len() { "…" } else { "" };
    let shown = format!("{ahead}{}{behind}", &text[start..end]);
    let moved = |place: usize| place - start + ahead.len();
    (shown, moved(at.start)..moved(at.end))
}

/// The message that was found, with its letters set off. A click takes it.
fn message(found: &Found, palette: Palette, cx: &Context<ChatWindow>) -> Stateful<Div> {
    let (shown, letters) = part(&found.text, &found.letters);
    let look = HighlightStyle {
        color: Some(palette.ink),
        background_color: Some(palette.wash(palette.ink)),
        ..HighlightStyle::default()
    };
    v_flex()
        .id("found-message")
        .aria_label(format!("Take the message: {}", found.text))
        .px(space::S3)
        .py(space::S2)
        .gap(space::S1)
        .rounded(size::RADIUS)
        .cursor_pointer()
        .hover(|row| row.bg(palette.wash(palette.ink)))
        .on_click(cx.listener(|this, _, window, cx| this.take_found(window, cx)))
        .child(
            div().min_w_0().typeset(Type::PROMPT).child(
                StyledText::new(SharedString::from(shown)).with_highlights([(letters, look)]),
            ),
        )
        .children(whence(found).map(|says| {
            div()
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(says)
        }))
}

/// The field with what it found, right above the message box and over what
/// is there. What is being written stays in the box.
pub(super) fn panel(
    searching: &Searching,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> AnyElement {
    let found = searching.search.found();
    let nothing = nothing(
        !searching.search.words().is_empty(),
        searching.waits_for.is_some(),
    )
    .filter(|_| found.is_none());
    deferred(
        v_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom(relative(1.0))
            .mb(space::S2)
            .p(space::S3)
            .gap(space::S2)
            .occlude()
            .rounded(size::RADIUS)
            .bg(palette.surf)
            .border_1()
            .border_color(palette.bar)
            .children(found.map(|found| message(&found, palette, cx)))
            .children(nothing.map(|says| {
                div()
                    .px(space::S3)
                    .typeset(Type::SMALL)
                    .text_color(palette.mute)
                    .child(says)
            }))
            .child(
                div()
                    .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                        this.step_search(Way::Up, cx);
                    }))
                    .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                        this.step_search(Way::Down, cx);
                    }))
                    .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                        cx.stop_propagation();
                        this.take_found(window, cx);
                    }))
                    .child(Input::new(&searching.input).small().aria_label(FIND)),
            )
            .child(
                div()
                    .px(space::S3)
                    .typeset(Type::SMALL)
                    .text_color(palette.mute)
                    .child(KEYS),
            ),
    )
    .into_any_element()
}

/// `sent`, the oldest first, with each text that was put aside behind as
/// many of them as were there at that time.
pub(super) fn with_aside(sent: Vec<Arc<str>>, aside: &[(usize, Arc<str>)]) -> Vec<Arc<str>> {
    let mut all = sent;
    // From the end, so that the places of the others stay right.
    for (place, text) in aside.iter().rev() {
        all.insert((*place).min(all.len()), Arc::clone(text));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(sent: &[&str]) -> Vec<Arc<str>> {
        sent.iter().map(|text| Arc::from(*text)).collect()
    }

    fn shows(search: &Search) -> Option<String> {
        search.found().map(|found| found.text.to_string())
    }

    #[test]
    fn the_search_follows_a_text_that_is_changed_anywhere() {
        let mut search = Search::new(["Run the tests", "Read the notes", "Run it again"]);
        follow(&mut search, "run");
        assert_eq!(shows(&search).as_deref(), Some("Run it again"));
        search.older();
        assert_eq!(shows(&search).as_deref(), Some("Run the tests"));

        // The same text once more leaves the person where they are.
        follow(&mut search, "run");
        assert_eq!(shows(&search).as_deref(), Some("Run the tests"));

        follow(&mut search, "the no");
        assert_eq!(search.words(), "the no");
        assert_eq!(shows(&search).as_deref(), Some("Read the notes"));

        follow(&mut search, "");
        assert_eq!(shows(&search), None);
    }

    #[test]
    fn a_message_of_another_chat_says_which_one() {
        let (one, other) = (ConversationId::new(), ConversationId::new());
        let mut search = Search::new(["Run the tests"]);
        let others = vec![(one.clone(), "Notes".to_owned())];
        let typed: Elsewhere = vec![
            (other, vec!["Sort the shed".to_owned()]),
            (one, vec!["Sort the notes".to_owned()]),
        ]
        .into();
        add(&mut search, &others, &typed);

        follow(&mut search, "sort");
        let found = search.found().expect("a message of the other chat");
        assert_eq!(&*found.text, "Sort the notes");
        assert_eq!(whence(&found).as_deref(), Some("From the chat \"Notes\""));
        follow(&mut search, "run");
        assert_eq!(whence(&search.found().expect("one of this chat")), None);
    }

    #[test]
    fn it_says_that_a_message_was_not_found_only_when_it_looked_everywhere() {
        assert_eq!(nothing(false, true), None);
        assert_eq!(nothing(false, false), None);
        assert!(nothing(true, true).is_some_and(|says| says.contains("still")));
        assert_eq!(nothing(true, false), Some("No earlier message has this."));
    }

    #[test]
    fn a_short_message_is_shown_as_it_is() {
        let text = "Run the tests\nand read them";
        assert_eq!(part(text, &(8..13)), (text.to_owned(), 8..13));
    }

    #[test]
    fn a_long_message_is_shown_around_what_was_found() {
        let line = "wörter ".repeat(200);
        let text = format!("{line}\n{line}here{line}");
        let at = text.find("here").expect("it is there");
        let (shown, letters) = part(&text, &(at..at + 4));
        assert_eq!(&shown[letters.clone()], "here");
        assert!(shown.starts_with('…') && shown.ends_with('…'));
        assert!(shown.chars().count() <= PART + 2);
        assert_eq!(shown[..letters.start].chars().count(), LEAD + 1);
    }

    #[test]
    fn a_message_of_many_lines_is_cut_to_a_few() {
        let text = (0..40).map(|n| format!("line {n}")).collect::<Vec<_>>();
        let text = text.join("\n");
        let (shown, letters) = part(&text, &(0..4));
        assert_eq!(&shown[letters], "line");
        assert_eq!(shown.lines().count(), LINES);

        let at = text.find("line 30").expect("it is there");
        let (shown, letters) = part(&text, &(at..at + 7));
        assert_eq!(&shown[letters], "line 30");
        assert_eq!(shown.lines().count(), LINES);
    }

    #[test]
    fn letters_longer_than_the_part_are_all_there() {
        let text = "a".repeat(PART * 2);
        let (shown, letters) = part(&text, &(0..text.len()));
        assert_eq!((shown.as_str(), letters), (text.as_str(), 0..text.len()));
    }

    #[test]
    fn what_was_put_aside_stands_where_it_was() {
        let sent = texts(&["one", "two", "three"]);
        let aside = vec![(1, Arc::from("a draft")), (1, Arc::from("another"))];
        assert_eq!(
            with_aside(sent.clone(), &aside),
            texts(&["one", "a draft", "another", "two", "three"])
        );
        assert_eq!(with_aside(sent.clone(), &[]), sent);
        assert_eq!(
            with_aside(Vec::new(), &[(4, Arc::from("a draft"))]),
            texts(&["a draft"])
        );
    }
}
