//! What the window says about the project's memory: beside an answer, in a
//! question about a fact, in the side column and on the settings page.
//!
//! The sentences are the window's own. What a fact says was written by a
//! model or by a person, so it stands only in a box of its own.

use std::path::Path;

use acton_ai::approval::make_safe;
use acton_ai::memory::MEMORY_WRITE_TOOLS;
use acton_ai::memory::facts::MIN_MEMORY_WINDOW_TOKENS;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::{Div, div};

use super::calls::{block, label};
use super::format;
use crate::memory::{Beside, Checked, Given, InQuestion, MemoryView, Off};
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::{Changes, Tools, shown};

/// The most of a reason that is shown.
const REASON_MAX: usize = 300;

/// A number of tokens or facts, with commas.
fn count(number: usize) -> String {
    format::count(u64::try_from(number).unwrap_or(u64::MAX))
}

/// `1 fact`, `2 facts`.
fn facts(number: usize) -> String {
    let noun = if number == 1 { "fact" } else { "facts" };
    format!("{} {noun}", count(number))
}

/// What stands before an answer about the look at the project's memory.
#[must_use]
pub fn before(checked: &Checked) -> String {
    match checked {
        Checked::News {
            saved,
            corrected,
            forgotten,
            not_shown,
        } => {
            let more = match not_shown {
                0 => None,
                1 => Some("1 more change that did not fit".to_owned()),
                more => Some(format!("{} more changes that did not fit", count(*more))),
            };
            let parts: Vec<String> = [
                (*saved, "saved"),
                (*corrected, "corrected"),
                (*forgotten, "forgotten"),
            ]
            .into_iter()
            .filter(|(number, _)| *number > 0)
            .map(|(number, what)| format!("{} {what}", facts(number)))
            .chain(more)
            .collect();
            let what = if parts.is_empty() {
                String::new()
            } else {
                format!(": {}", parts.join(", "))
            };
            format!("Project memory changed outside this chat{what}. The model was told.")
        }
        Checked::Failed(why) => format!(
            "Your question went out without a look at what changed in project memory: {}",
            shown::one_line(why, REASON_MAX)
        ),
    }
}

/// What stands under an answer that speaks of a change nobody made.
pub const UNCHANGED: &str =
    "This answer speaks of a change to project memory, but nothing in it was changed.";

/// The line before an answer.
pub(super) fn line_before(beside: Option<&Checked>, palette: Palette) -> Option<Div> {
    let checked = beside?;
    let color = match checked {
        Checked::News { .. } => palette.mute,
        Checked::Failed(_) => palette.warn,
    };
    Some(line(before(checked), color))
}

/// The line under an answer.
pub(super) fn line_after(beside: &Beside, palette: Palette) -> Option<Div> {
    beside
        .unchanged
        .then(|| line(UNCHANGED.to_owned(), palette.warn))
}

fn line(says: String, color: gpui_kit::Hsla) -> Div {
    div()
        .pl(size::INDENT)
        .typeset(Type::SMALL)
        .text_color(color)
        .child(says)
}

/// What a call to `tool` changes, for a tool that changes the project's
/// memory. It runs in no folder and in no sandbox.
#[must_use]
pub fn place(tool: &str) -> Option<&'static str> {
    MEMORY_WRITE_TOOLS.contains(&tool).then_some(
        "This changes what is remembered about this project. Every later chat about it is told.",
    )
}

/// The fact a call is about, in boxes of its own: the model names it only
/// by its ID.
pub(super) fn fact(key: &str, fact: &InQuestion, palette: Palette) -> Div {
    let part = |name: &'static str, id: &str, text: &str| {
        v_flex()
            .gap(space::S1)
            .child(label(name, palette))
            .child(block(format!("{key}-fact-{id}"), text))
    };
    v_flex()
        .gap(space::S3)
        .child(part("REMEMBERED NOW", "now", &fact.now))
        .children(
            fact.becomes
                .as_deref()
                .map(|becomes| part("AFTER THIS CALL", "becomes", becomes)),
        )
}

/// What the side column says of a chat that was given facts when it was
/// opened, or could not have them. A chat that was given none, and one whose
/// setup wants none, says nothing.
#[must_use]
pub fn in_use(view: &MemoryView) -> Option<String> {
    match view {
        MemoryView::On(given) if given.saved > 0 => {
            Some(format!("Began with {} remembered", facts(given.saved)))
        }
        MemoryView::Off(Off::Unopened(_)) => Some("Project memory did not open".to_owned()),
        MemoryView::On(_) | MemoryView::Off(_) => None,
    }
}

/// How much of the project's memory the model was given.
#[must_use]
pub fn given(given: &Given) -> String {
    let Given {
        saved, left_out, ..
    } = *given;
    match (saved, left_out) {
        (0, _) => "Nothing was remembered about this project when the chat was opened.".to_owned(),
        (_, 0) => format!("The model was given {} with this chat.", facts(saved)),
        _ => format!(
            "{} remembered. {} did not fit in what the model was given, and it can search for \
             them.",
            facts(saved),
            count(left_out)
        ),
    }
}

/// Why a chat has no project memory.
#[must_use]
pub fn off(why: &Off) -> String {
    match why {
        Off::ThisRun => "This run was started without project memory.".to_owned(),
        Off::Setup => {
            "The setup file turns it off, with memory = false in its [cli] section.".to_owned()
        }
        Off::NoFolder => {
            "The model works in no folder in this chat, so there is no project to remember."
                .to_owned()
        }
        Off::SmallWindow(tokens) => format!(
            "This model reads {} tokens at a time. Project memory needs {} or more.",
            count(*tokens),
            count(MIN_MEMORY_WINDOW_TOKENS)
        ),
        Off::Unopened(why) => format!(
            "It could not be opened, so this chat goes on without it: {}",
            shown::one_line(why, REASON_MAX)
        ),
    }
}

/// Who decides about a change the model wants to make.
#[must_use]
pub const fn who_decides(tools: &Tools) -> Option<&'static str> {
    match tools {
        Tools::Off(_) => None,
        Tools::On {
            changes: Changes::Ask,
            ..
        } => Some("The model asks before it saves, corrects or forgets a fact."),
        Tools::On {
            changes: Changes::Refuse,
            ..
        } => Some("The model can search them. Its changes are refused."),
        Tools::On {
            changes: Changes::AsListed,
            ..
        } => Some(
            "The model changes them without a question where the setup file's list of tools has \
             the tool, and is refused where it does not.",
        ),
    }
}

/// The project's memory on the settings page.
pub(super) fn section(
    view: &MemoryView,
    tools: &Tools,
    home: Option<&Path>,
    palette: Palette,
) -> Div {
    let note = |says: String| {
        div()
            .typeset(Type::SMALL)
            .text_color(palette.mute)
            .child(says)
    };
    let section = v_flex()
        .gap(space::S4)
        .child(label("PROJECT MEMORY", palette));
    match view {
        MemoryView::Off(why) => section.child(note(off(why))),
        MemoryView::On(told) => {
            section
                .child(
                    v_flex()
                        .min_w_0()
                        .child(div().typeset(Type::META).child(
                            make_safe(&format::folder(&told.project, home)).replace('\n', " "),
                        ))
                        .child(note(given(told))),
                )
                .children(who_decides(tools).map(|says| note(says.to_owned())))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use acton_ai::memory::{MEMORY_FORGET_TOOL, MEMORY_SEARCH_TOOL};

    use super::*;

    fn held(saved: usize, left_out: usize) -> Given {
        Given {
            project: PathBuf::from("/home/dana/work"),
            saved,
            left_out,
        }
    }

    #[test]
    fn news_names_only_what_there_is() {
        let news = |saved, corrected, forgotten, not_shown| {
            before(&Checked::News {
                saved,
                corrected,
                forgotten,
                not_shown,
            })
        };

        assert_eq!(
            news(1, 0, 2, 0),
            "Project memory changed outside this chat: 1 fact saved, 2 facts forgotten. The \
             model was told."
        );
        assert!(news(0, 1, 0, 0).contains(": 1 fact corrected."));
        assert!(news(3, 0, 0, 2).contains(": 3 facts saved, 2 more changes that did not fit."));
        assert_eq!(
            news(0, 0, 0, 0),
            "Project memory changed outside this chat. The model was told."
        );
    }

    #[test]
    fn a_look_that_failed_says_why_on_one_line() {
        let says = before(&Checked::Failed(Arc::from("the file\nis busy")));

        assert!(says.contains("went out without"), "{says}");
        assert!(!says.contains('\n'), "{says}");
    }

    #[test]
    fn only_a_call_that_changes_memory_says_so() {
        assert!(place(MEMORY_FORGET_TOOL).is_some());
        assert_eq!(place(MEMORY_SEARCH_TOOL), None);
        assert_eq!(place("bash"), None);
    }

    #[test]
    fn the_side_column_speaks_of_facts_and_of_a_failure() {
        assert_eq!(in_use(&MemoryView::On(held(0, 0))), None);
        assert_eq!(
            in_use(&MemoryView::On(held(1, 0))).as_deref(),
            Some("Began with 1 fact remembered")
        );
        for quiet in [
            Off::ThisRun,
            Off::Setup,
            Off::NoFolder,
            Off::SmallWindow(4_096),
        ] {
            assert_eq!(in_use(&MemoryView::Off(quiet)), None);
        }
        let broken = MemoryView::Off(Off::Unopened(Arc::from("busy")));
        assert!(in_use(&broken).is_some());
    }

    #[test]
    fn the_page_says_how_much_the_model_was_given() {
        assert!(given(&held(0, 0)).starts_with("Nothing"));
        assert_eq!(
            given(&held(3, 0)),
            "The model was given 3 facts with this chat."
        );
        assert!(given(&held(40, 12)).starts_with("40 facts remembered. 12 did not fit"));
    }

    #[test]
    fn the_page_says_why_there_is_none() {
        for (why, words) in [
            (Off::ThisRun, "This run"),
            (Off::Setup, "memory = false"),
            (Off::NoFolder, "no folder"),
            (Off::SmallWindow(4_096), "4,096 tokens"),
            (Off::Unopened(Arc::from("disk full")), "disk full"),
        ] {
            assert!(off(&why).contains(words), "{why:?}");
        }
    }
}
