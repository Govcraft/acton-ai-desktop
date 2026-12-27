//! Saying no to a call in words of one's own: why not, or what to do
//! instead.
//!
//! The field stands on the card of the question it answers, in place of
//! the three buttons. It is a box of its own and opens only by a press of
//! the card's button, so nothing typed in the message box ever answers a
//! question.

use std::collections::HashMap;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    Div, Entity, ParentElement as _, SharedString, Styled as _, Subscription, WeakEntity, div,
};

use super::format;
use super::window::ChatWindow;
use crate::chat::{Answer, ApprovalId};
use crate::theme::{Palette, Type, Typeset as _, space};

/// The words the person is writing to go with a no.
pub(super) struct Reason {
    /// The turn the question stands in, as the transcript counts them.
    /// `None` for one that belongs to no turn.
    pub(super) turn: Option<usize>,
    pub(super) input: Entity<TextareaState>,
    pub(super) _events: Subscription,
}

/// What a card needs to draw the field.
#[derive(Clone)]
pub struct Written {
    /// The field.
    pub input: Entity<TextareaState>,
    /// How many characters are too many.
    pub too_many: usize,
}

/// The fields that are open, by the question each one answers.
pub type Reasons = HashMap<ApprovalId, Written>;

/// What the field says before anything is typed.
pub(super) const PLACEHOLDER: &str = "Why not, or what to do instead";

/// What stands under the field.
fn field_note(too_many: usize) -> String {
    if too_many == 0 {
        "Nothing runs. The model reads your words and goes on from them, and may ask about the \
         same call again. Enter sends them. Esc goes back."
            .to_owned()
    } else {
        let count = format::count(u64::try_from(too_many).unwrap_or(u64::MAX));
        let characters = if too_many == 1 {
            "character"
        } else {
            "characters"
        };
        format!("That is {count} {characters} too long to go with a no.")
    }
}

/// The field with its two buttons.
pub(super) fn field(
    approval: &ApprovalId,
    tool: &str,
    written: &Written,
    window: &WeakEntity<ChatWindow>,
    palette: Palette,
) -> Div {
    let send = (window.clone(), approval.clone());
    let back = (window.clone(), approval.clone());
    v_flex()
        .gap(space::S3)
        .child(Textarea::new(&written.input).aria_label(format!("What to say with a no to {tool}")))
        .child(
            h_flex()
                .gap(space::S3)
                .child(
                    Button::new(SharedString::from(format!("{approval}-say")))
                        .label("Deny and send")
                        .accessibility_label(format!("Deny {tool} and send what you wrote"))
                        .outline()
                        .small()
                        .disabled(written.too_many > 0)
                        .on_click(move |_, view, cx| {
                            let (window, approval) = &send;
                            let _ = window.update(cx, |this, cx| this.send_no(approval, view, cx));
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("{approval}-back")))
                        .label("Back")
                        .accessibility_label("Back to the answers")
                        .ghost()
                        .small()
                        .on_click(move |_, view, cx| {
                            let (window, approval) = &back;
                            let _ = window.update(cx, |this, cx| this.leave_no(approval, view, cx));
                        }),
                ),
        )
        .child(
            div()
                .typeset(Type::SMALL)
                .text_color(if written.too_many > 0 {
                    palette.warn
                } else {
                    palette.mute
                })
                .child(field_note(written.too_many)),
        )
}

/// Whether words nobody waits for any more go to the message box: they are
/// still the person's, and there they are in nobody's way.
pub(super) fn kept<'a>(words: &'a str, draft: &str) -> Option<&'a str> {
    let words = words.trim();
    (!words.is_empty() && draft.is_empty()).then_some(words)
}

/// Whether `text` can go with a no as it is.
pub(super) fn fits(text: &str) -> bool {
    Answer::too_many(text) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_nobody_waits_for_go_to_an_empty_message_box_only() {
        assert_eq!(kept(" use spaces ", ""), Some("use spaces"));
        assert_eq!(kept("use spaces", "a message"), None);
        assert_eq!(kept("  \n", ""), None);
    }

    #[test]
    fn a_no_takes_as_many_words_as_the_engine_passes_on() {
        let most = "é".repeat(Answer::WORDS_MAX);

        assert!(fits(&most));
        assert!(fits(&format!(" {most} ")), "space around it is not sent");
        assert!(!fits(&format!("{most}é")));
        assert!(field_note(1).contains("1 character too long"));
        assert!(field_note(1_200).contains("1,200 characters too long"));
    }
}
