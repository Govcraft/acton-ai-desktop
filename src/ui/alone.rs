//! The questions that belong to no answer in the chat.
//!
//! An agent can go on working once the turn it was started in is over, and
//! can still need a yes. No answer waits for that, so there is no place for
//! the question among the turns. It stands between the transcript and the
//! message box instead, wherever the transcript is scrolled to, until it is
//! answered.

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::{Div, Pixels, div};

use super::calls::{self, Tooling};
use crate::chat::ToolCall;
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// What stands above the questions.
#[must_use]
pub fn heading(questions: usize) -> String {
    match questions {
        1 => "A QUESTION FROM OTHER WORK".to_owned(),
        many => format!("{many} QUESTIONS FROM OTHER WORK"),
    }
}

/// The card with every one of `questions`, in a window as high as `window`.
/// Nothing when there is none.
pub(super) fn card(
    questions: &[ToolCall],
    window: Pixels,
    tooling: &Tooling,
    palette: Palette,
) -> Option<Div> {
    let calls: Vec<_> = questions
        .iter()
        .filter_map(|question| {
            let key = calls::alone_key(question.asking()?);
            Some(calls::call(key, None, question, tooling, palette))
        })
        .collect();
    (!calls.is_empty()).then(|| {
        v_flex()
            // On a low window the questions scroll, and the message box
            // keeps its room.
            .min_h(size::READING_LEAST)
            .mx(space::S7)
            .mb(space::S3)
            .p(space::S4)
            .gap(space::S3)
            .rounded(size::RADIUS)
            .bg(palette.surf)
            .border_1()
            .border_color(palette.line)
            .child(
                div()
                    .flex_none()
                    .typeset(Type::LABEL)
                    .text_color(palette.warn)
                    .child(heading(calls.len())),
            )
            .child(
                v_flex()
                    .id("questions-alone")
                    .min_h_0()
                    .max_h(window * size::QUESTIONS_SHARE)
                    .gap(space::S4)
                    .overflow_y_scroll()
                    .children(calls),
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heading_counts_the_questions() {
        assert_eq!(heading(1), "A QUESTION FROM OTHER WORK");
        assert_eq!(heading(3), "3 QUESTIONS FROM OTHER WORK");
    }
}
