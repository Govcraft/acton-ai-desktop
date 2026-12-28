//! Saying no in words of one's own: why not, or what to do instead. It goes
//! with a no to a call, to a plan and to a setting the model proposes.
//!
//! The field stands on the card of the question it answers, in place of
//! the three buttons. It is a box of its own and opens only by a press of
//! the card's button, so nothing typed in the message box ever answers a
//! question.

use std::collections::HashMap;
use std::fmt;

use acton_ai::types::ProposalId;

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

/// The question a no with words answers.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Asked {
    /// Whether a call may run, or a plan be carried out.
    Call(ApprovalId),
    /// Whether a setting changes.
    Setting(ProposalId),
}

impl fmt::Display for Asked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Call(approval) => approval.fmt(f),
            Self::Setting(proposal) => proposal.fmt(f),
        }
    }
}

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
pub type Reasons = HashMap<Asked, Written>;

/// What a no with words is said to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum About {
    /// A call of the tool of this name.
    Call(String),
    /// The plan the model shows before it changes anything.
    Plan,
    /// The change of a setting of its own that the model proposes.
    Setting,
}

impl About {
    /// What the field says before anything is typed.
    pub(super) const fn placeholder(&self) -> &'static str {
        match self {
            Self::Call(_) | Self::Setting => "Why not, or what to do instead",
            Self::Plan => "What should be different",
        }
    }

    /// The field by its name.
    fn field(&self) -> String {
        match self {
            Self::Call(tool) => format!("What to say with a no to {tool}"),
            Self::Plan => "What should be different in the plan".to_owned(),
            Self::Setting => "What to say with a no to the change".to_owned(),
        }
    }

    /// What the button that sends the words says, and what it does.
    fn sends(&self) -> (&'static str, String) {
        match self {
            Self::Call(tool) => (
                "Deny and send",
                format!("Deny {tool} and send what you wrote"),
            ),
            Self::Plan => (
                "Send",
                "Send what should be different in the plan".to_owned(),
            ),
            Self::Setting => (
                "Leave it and send",
                "Leave the setting as it is and send what you wrote".to_owned(),
            ),
        }
    }

    /// What comes of the words.
    const fn note(&self) -> &'static str {
        match self {
            Self::Call(_) => {
                "Nothing runs. The model reads your words and goes on from them, and may ask \
                 about the same call again. Enter sends them. Esc goes back."
            }
            Self::Plan => {
                "Nothing is changed. The model reads your words and shows you the plan again. \
                 Enter sends them. Esc goes back."
            }
            Self::Setting => {
                "The setting stays as it is. The model gets your words as your next message and \
                 goes on from them. Enter sends them. Esc goes back."
            }
        }
    }
}

/// What stands under the field.
fn field_note(about: &About, too_many: usize) -> String {
    if too_many == 0 {
        about.note().to_owned()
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
    asked: &Asked,
    about: &About,
    written: &Written,
    window: &WeakEntity<ChatWindow>,
    palette: Palette,
) -> Div {
    let send = (window.clone(), asked.clone());
    let back = (window.clone(), asked.clone());
    let (sends, does) = about.sends();
    v_flex()
        .gap(space::S3)
        .child(Textarea::new(&written.input).aria_label(about.field()))
        .child(
            h_flex()
                .gap(space::S3)
                .child(
                    Button::new(SharedString::from(format!("{asked}-say")))
                        .label(sends)
                        .accessibility_label(does)
                        .outline()
                        .small()
                        .disabled(written.too_many > 0)
                        .on_click(move |_, view, cx| {
                            let (window, asked) = &send;
                            let _ = window.update(cx, |this, cx| this.send_no(asked, view, cx));
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("{asked}-back")))
                        .label("Back")
                        .accessibility_label("Back to the answers")
                        .ghost()
                        .small()
                        .on_click(move |_, view, cx| {
                            let (window, asked) = &back;
                            let _ = window.update(cx, |this, cx| this.leave_no(asked, view, cx));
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
                .child(field_note(about, written.too_many)),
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
        let about = About::Plan;
        assert!(field_note(&about, 1).contains("1 character too long"));
        assert!(field_note(&about, 1_200).contains("1,200 characters too long"));
    }

    #[test]
    fn words_about_a_plan_are_not_spoken_of_as_a_no() {
        let call = About::Call("bash".to_owned());
        assert!(call.sends().1.starts_with("Deny bash"));
        assert!(!About::Plan.sends().1.contains("Deny"));
        assert_ne!(call.placeholder(), About::Plan.placeholder());
        assert!(field_note(&About::Plan, 0).starts_with("Nothing is changed"));
    }

    #[test]
    fn words_about_a_setting_say_that_it_stays_as_it_is() {
        assert!(About::Setting.sends().1.starts_with("Leave the setting"));
        assert!(field_note(&About::Setting, 0).starts_with("The setting stays"));
        assert!(field_note(&About::Setting, 3).contains("3 characters too long"));
    }
}
