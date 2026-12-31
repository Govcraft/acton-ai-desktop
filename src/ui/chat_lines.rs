//! How the keys go through the list of saved chats.
//!
//! `Tab` stops once at the list, however many chats it has. From there the
//! arrows go on: up and down from line to line, left and right through what
//! can be done with one. So the list has one thing that takes the keyboard,
//! and the button the keys are at is drawn with it.
//!
//! What is in the list is the sidebar's to say. It hands the lines over as
//! it drew them, so the keys go where the person sees them go.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, FocusHandle, KeyBinding, Window, actions};

use crate::library::ChatId;
use crate::open_chats::OpenId;

actions!(
    chat_lines,
    [
        /// Go to the line above.
        LineUp,
        /// Go to the line below.
        LineDown,
        /// Go to the first line.
        FirstLine,
        /// Go to the last line.
        LastLine,
        /// Go to the button before.
        ButtonBefore,
        /// Go to the button after.
        ButtonAfter
    ]
);

/// The key context of the list.
const KEY_CONTEXT: &str = "ChatLines";

/// Registers the keys of the list. Call once, when the app starts.
pub(super) fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", LineUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", LineDown, Some(KEY_CONTEXT)),
        KeyBinding::new("home", FirstLine, Some(KEY_CONTEXT)),
        KeyBinding::new("end", LastLine, Some(KEY_CONTEXT)),
        KeyBinding::new("left", ButtonBefore, Some(KEY_CONTEXT)),
        KeyBinding::new("right", ButtonAfter, Some(KEY_CONTEXT)),
    ]);
}

/// Has `list` hear the keys, and tell `go` of each.
pub(super) fn heard(list: Div, go: impl Fn(Step, &mut Window, &mut App) + Clone + 'static) -> Div {
    let on = |step| {
        let go = go.clone();
        move |window: &mut Window, cx: &mut App| go(step, window, cx)
    };
    let (up, down) = (on(Step::Up), on(Step::Down));
    let (first, last) = (on(Step::First), on(Step::Last));
    let (before, after) = (on(Step::Before), on(Step::After));
    list.key_context(KEY_CONTEXT)
        .on_action(move |_: &LineUp, window, cx| up(window, cx))
        .on_action(move |_: &LineDown, window, cx| down(window, cx))
        .on_action(move |_: &FirstLine, window, cx| first(window, cx))
        .on_action(move |_: &LastLine, window, cx| last(window, cx))
        .on_action(move |_: &ButtonBefore, window, cx| before(window, cx))
        .on_action(move |_: &ButtonAfter, window, cx| after(window, cx))
}

/// Where a key takes the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Up,
    Down,
    First,
    Last,
    Before,
    After,
}

/// What can be done with a line, in the order its buttons stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Does {
    /// Opens the chat, or unfolds what is under it.
    #[default]
    Open,
    Rename,
    Delete,
}

/// What a line is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Of {
    /// A chat that is at work and not saved yet.
    Unlisted(OpenId),
    /// A saved chat, or an earlier version of one.
    Chat(ChatId),
    /// The button for the earlier versions of a chat.
    Versions(ChatId),
}

/// A line of the list, with the buttons the keys can go to. It has none
/// while it asks something: `Tab` goes through a question as anywhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Line {
    pub(super) of: Of,
    pub(super) does: &'static [Does],
}

/// Where the keys are in the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct At {
    /// The line. `None` for the first one.
    of: Option<Of>,
    /// The button. A line that does not have it takes the one before it,
    /// and the next that has it gets the keys there again.
    does: Does,
}

impl At {
    /// The saved chat the keys are at.
    pub(super) const fn chat(&self) -> Option<&ChatId> {
        match &self.of {
            Some(Of::Chat(chat)) => Some(chat),
            Some(Of::Unlisted(_) | Of::Versions(_)) | None => None,
        }
    }

    /// The place among `lines` of the one the keys are at, and its button.
    /// When theirs is gone or asks something, the first button of the first
    /// line that has one: what was deleted must not leave the keys at the
    /// Delete of another chat. `None` when no line has a button.
    pub(super) fn place(&self, lines: &[Line]) -> Option<(usize, Does)> {
        let mut places = (0..lines.len()).filter(|place| !lines[*place].does.is_empty());
        let first = places.clone().next()?;
        let theirs = places.find(|place| self.of.as_ref() == Some(&lines[*place].of));
        Some(theirs.map_or((first, Does::default()), |place| {
            (place, self.button(&lines[place]))
        }))
    }

    /// The button of `line` the keys are at when they are at that line.
    fn button(&self, line: &Line) -> Does {
        let mut before = line.does.iter().rev().filter(|does| **does <= self.does);
        before.next().copied().unwrap_or_default()
    }

    /// Goes one `step` through `lines`. The list ends at both ends, and so
    /// does a line.
    pub(super) fn step(&mut self, lines: &[Line], step: Step) {
        let Some((place, does)) = self.place(lines) else {
            return;
        };
        if self.of.as_ref() != Some(&lines[place].of) {
            self.does = does;
        }
        let mut places = (0..lines.len()).filter(|place| !lines[*place].does.is_empty());
        let mut buttons = lines[place].does.iter().copied();
        let to = match step {
            Step::Up => places.rfind(|other| *other < place),
            Step::Down => places.find(|other| *other > place),
            Step::First => places.next(),
            Step::Last => places.next_back(),
            Step::Before | Step::After => {
                let to = if step == Step::Before {
                    buttons.rfind(|other| *other < does)
                } else {
                    buttons.find(|other| *other > does)
                };
                // At the end of the line the keys stay as they are, also when
                // they mean a button this one does not have.
                self.does = to.unwrap_or(self.does);
                None
            }
        }
        .unwrap_or(place);
        self.of = Some(lines[to].of.clone());
    }
}

/// The one stop `Tab` makes at a list, and where the keys are in it.
pub(super) struct Stop {
    pub(super) focus: FocusHandle,
    pub(super) at: At,
    /// Whether the list had the keyboard when the window was last drawn.
    had: bool,
}

impl Stop {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            at: At::default(),
            had: false,
        }
    }

    /// Whether the keyboard has come to the list since this was last asked.
    /// It is asked as the window is drawn: what the window tells of the
    /// keyboard would count coming back to the app as well.
    pub(super) fn got_the_keys(&mut self, window: &Window) -> bool {
        let has = self.focus.is_focused(window);
        !std::mem::replace(&mut self.had, has) && has
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &[Does] = &[Does::Open, Does::Rename, Does::Delete];

    fn chat(does: &'static [Does]) -> Line {
        Line {
            of: Of::Chat(ChatId::new()),
            does,
        }
    }

    fn versions(of: &Line) -> Line {
        let Of::Chat(chat) = &of.of else {
            panic!("only a chat has versions");
        };
        Line {
            of: Of::Versions(chat.clone()),
            does: &[Does::Open],
        }
    }

    fn at(line: &Line, does: Does) -> At {
        At {
            of: Some(line.of.clone()),
            does,
        }
    }

    /// The place the keys are at once they went one `step`.
    fn went(keys: &mut At, lines: &[Line], step: Step) -> Option<usize> {
        keys.step(lines, step);
        keys.place(lines).map(|(place, _)| place)
    }

    #[test]
    fn the_keys_begin_at_the_first_chat_and_stay_in_the_list() {
        let lines = [chat(ALL), chat(ALL), chat(ALL)];
        let mut keys = At::default();
        assert_eq!(keys.place(&lines), Some((0, Does::Open)));
        assert_eq!(went(&mut keys, &lines, Step::Up), Some(0));
        assert_eq!(went(&mut keys, &lines, Step::Down), Some(1));
        assert_eq!(went(&mut keys, &lines, Step::Down), Some(2));
        assert_eq!(went(&mut keys, &lines, Step::Down), Some(2));
        assert_eq!(went(&mut keys, &lines, Step::First), Some(0));
        assert_eq!(went(&mut keys, &lines, Step::Last), Some(2));
        assert_eq!(went(&mut keys, &lines, Step::Up), Some(1));
        assert_eq!(keys, at(&lines[1], Does::Open));
    }

    #[test]
    fn left_and_right_go_through_what_a_chat_can_do() {
        let lines = [chat(ALL)];
        let mut keys = At::default();
        let mut to = |step| {
            assert_eq!(went(&mut keys, &lines, step), Some(0));
            keys.place(&lines).map(|(_, does)| does)
        };
        assert_eq!(to(Step::Before), Some(Does::Open));
        assert_eq!(to(Step::After), Some(Does::Rename));
        assert_eq!(to(Step::After), Some(Does::Delete));
        assert_eq!(to(Step::After), Some(Does::Delete));
        assert_eq!(to(Step::Before), Some(Does::Rename));
        assert_eq!(to(Step::Before), Some(Does::Open));
    }

    #[test]
    fn a_line_without_the_button_is_passed_on_the_way() {
        let first = chat(ALL);
        let unfolds = versions(&first);
        // One that is at work is not deleted.
        let works = chat(&[Does::Open, Does::Rename]);
        let lines = [first, unfolds, works, chat(ALL)];
        let mut keys = at(&lines[0], Does::Delete);
        let mut down = || {
            keys.step(&lines, Step::Down);
            keys.place(&lines)
        };
        assert_eq!(down(), Some((1, Does::Open)));
        assert_eq!(down(), Some((2, Does::Rename)));
        assert_eq!(down(), Some((3, Does::Delete)));
    }

    #[test]
    fn a_step_aside_starts_from_the_button_that_is_shown() {
        let works = chat(&[Does::Open, Does::Rename]);
        let lines = [works, chat(ALL)];
        let mut keys = at(&lines[0], Does::Delete);
        keys.step(&lines, Step::Before);
        assert_eq!(keys.place(&lines), Some((0, Does::Open)));
    }

    #[test]
    fn a_line_that_asks_something_or_is_gone_leaves_the_keys_to_the_first() {
        let lines = [chat(&[]), chat(ALL), chat(&[]), chat(ALL)];
        assert_eq!(
            at(&lines[2], Does::Open).place(&lines),
            Some((1, Does::Open))
        );
        assert_eq!(
            at(&chat(ALL), Does::Open).place(&lines),
            Some((1, Does::Open))
        );
        // Not to the button they were at, which was about that chat.
        let mut deleted = at(&chat(ALL), Does::Delete);
        assert_eq!(deleted.place(&lines), Some((1, Does::Open)));
        assert_eq!(went(&mut deleted, &lines, Step::Down), Some(3));
        assert_eq!(deleted, at(&lines[3], Does::Open));
        // They go past it, and none is a way out of the list.
        let mut keys = at(&lines[1], Does::Open);
        assert_eq!(went(&mut keys, &lines, Step::Down), Some(3));
        assert_eq!(went(&mut keys, &lines, Step::First), Some(1));
        assert_eq!(at(&lines[0], Does::Open).place(&lines[..1]), None);
        assert_eq!(went(&mut at(&lines[0], Does::Open), &[], Step::Down), None);
    }
}
