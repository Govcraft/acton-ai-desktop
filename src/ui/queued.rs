//! The messages that wait for their turn, above the message box.
//!
//! Which message goes when is decided by [`crate::chat::Queue`]. This says
//! it in words and draws the list.

use acton_ai::config::conversation::NotChosen;
use acton_ai::input::{Goes, Waiting};
use acton_ai::messages::Image;
use acton_ai::session::row::Question;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, div, px};

use super::{ChatWindow, format};
use crate::chat::{EntryId, Queue};
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// The tallest the list gets before it scrolls.
const TALLEST: f32 = 132.0;

/// What the messages wait for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WaitsFor<'a> {
    /// The model's next step: what waits goes into the answer that is on
    /// its way.
    Step,
    /// The model's next step for the messages before a command of the
    /// person's own, and the end of the answer for that and the rest.
    StepThenTurn,
    /// What runs now to end.
    Turn,
    /// This model to take over.
    Model(&'a str),
    /// The person to say which model answers.
    Choice,
    /// The engine to say whether this chat can have what the person picked.
    Pick,
    /// The person to send the next one.
    Person {
        /// Why it does not go by itself.
        why: Waits<'a>,
        /// Whether they can send it now. Nothing goes while something runs.
        now: bool,
    },
}

/// Why the messages do not go by themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Waits<'a> {
    /// The last answer failed.
    Failed,
    /// The chat did not move to the model they were meant for.
    NotMoved {
        /// The engine's reason.
        why: &'a NotChosen,
        /// The model that answers instead.
        instead: &'a str,
    },
    /// Something else, which the window says in a place of its own.
    Otherwise,
}

/// What the messages in `queue` wait for while something runs. `asked` is
/// whether that is the model, and not a command of the person's own.
///
/// They go into the model's work up to the first command. That runs
/// after it, and everything behind the command goes later still.
pub(super) fn while_running(queue: &Queue, asked: bool) -> WaitsFor<'static> {
    if !asked || queue.is_held() || queue.is_paused() {
        return WaitsFor::Turn;
    }
    let waiting = queue.waiting();
    let first = waiting
        .iter()
        .position(|message| message.goes == Goes::AfterTheTurn);
    match first {
        None => WaitsFor::Step,
        Some(0) => WaitsFor::Turn,
        Some(_) => WaitsFor::StepThenTurn,
    }
}

/// The line under the list.
fn note(waits_for: WaitsFor<'_>, count: usize) -> String {
    let next = if count == 1 { "it" } else { "the first" };
    match waits_for {
        WaitsFor::Step if count == 1 => {
            "Goes to the model at its next step, or when this is done.".to_owned()
        }
        WaitsFor::Step => "They go to the model at its next step, or when this is done.".to_owned(),
        WaitsFor::StepThenTurn => "What is above the command goes to the model at its next step. \
                                   The rest waits until this is done."
            .to_owned(),
        WaitsFor::Turn if count == 1 => "Sends when this is done.".to_owned(),
        WaitsFor::Turn => "They go one after another, when this is done.".to_owned(),
        WaitsFor::Model(name) if count == 1 => format!("Goes to {name}, once it has taken over."),
        WaitsFor::Model(name) => format!("They go to {name}, once it has taken over."),
        WaitsFor::Choice if count == 1 => "Goes once you have said which model answers.".to_owned(),
        WaitsFor::Choice => "They go once you have said which model answers.".to_owned(),
        WaitsFor::Pick if count == 1 => "Goes once your pick is taken.".to_owned(),
        WaitsFor::Pick => "They go once your pick is taken.".to_owned(),
        WaitsFor::Person { why, now } => {
            let held = match why {
                Waits::Failed => "Not sent, because the last answer failed.".to_owned(),
                Waits::NotMoved { why, instead } => format!(
                    "Not sent, because the model you picked did not take over: {}. {instead} \
                     still answers.",
                    format::not_chosen(why)
                ),
                Waits::Otherwise => "Not sent.".to_owned(),
            };
            if now {
                format!("{held} Enter in the empty box sends {next}.")
            } else {
                format!("{held} You can send {next} when this is done.")
            }
        }
    }
}

/// A message in one line: its first one with something in it, and how many
/// `pictures` it has.
fn in_a_line(text: &str, pictures: usize) -> String {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next().unwrap_or_default();
    let line = if lines.next().is_some() {
        format!("{first} …")
    } else {
        first.to_owned()
    };
    match (line.is_empty(), pictures) {
        (_, 0) => line,
        (true, _) => format::pictures(pictures),
        (false, _) => format!("{line} · {}", format::pictures(pictures)),
    }
}

/// The text of a box that gets a message back while something else is
/// typed in it. Neither is lost.
pub(super) fn joined(back: &str, typed: &str) -> String {
    match (back.trim().is_empty(), typed.trim().is_empty()) {
        (_, true) => back.to_owned(),
        (true, false) => typed.to_owned(),
        (false, false) => format!("{back}\n\n{typed}"),
    }
}

/// Everything that was written and not sent, as one text: the messages that
/// wait and then what is typed. That is how they go to another chat, where
/// nothing is sent until the person sends it.
pub(super) fn unsent(waiting: &[Waiting<EntryId>], typed: String) -> String {
    waiting
        .iter()
        .rfold(typed, |after, message| joined(&message.text, &after))
}

/// The pictures that go with these messages and that no text names.
pub(super) fn pictures(waiting: &[Waiting<EntryId>]) -> impl Iterator<Item = Image> + '_ {
    let said = waiting.iter().cloned().map(Question::from);
    said.flat_map(|said| said.attached())
}

/// The messages that wait, each with the way to take it back.
pub(super) fn list(
    queue: &Queue,
    waits_for: WaitsFor<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Option<Div> {
    if queue.is_empty() {
        return None;
    }
    let (held, sends) = match waits_for {
        WaitsFor::Person { now, .. } => (true, now),
        _ => (false, false),
    };
    let rows = queue.waiting().iter().enumerate().map(|(place, message)| {
        let line: SharedString = in_a_line(&message.text, message.images.len()).into();
        let id = message.id.clone();
        // The turn has it, or is about to say so.
        let on_the_way = queue.is_on_the_way(&id);
        h_flex()
            .gap(space::S4)
            .justify_between()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .typeset(Type::UI)
                    .child(line.clone()),
            )
            .child(
                div().flex_none().child(
                    Button::new(("take-back", place))
                        .label("Take back")
                        .disabled(on_the_way)
                        .accessibility_label(format!("Take back: {line}"))
                        .tooltip(if on_the_way {
                            "It is on its way to the model"
                        } else {
                            "Puts it in the message box and does not send it"
                        })
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.take_back(&id, window, cx);
                        })),
                ),
            )
    });
    Some(
        v_flex()
            .px(space::S4)
            .py(space::S3)
            .gap(space::S2)
            .rounded(size::RADIUS)
            .border_1()
            .border_color(palette.line)
            .child(
                div()
                    .id("queued")
                    .max_h(px(TALLEST))
                    .overflow_y_scroll()
                    .child(v_flex().gap(space::S2).children(rows)),
            )
            .child(
                h_flex()
                    .gap(space::S4)
                    .justify_between()
                    .typeset(Type::SMALL)
                    .text_color(if held { palette.warn } else { palette.mute })
                    .child(
                        div()
                            .min_w_0()
                            .child(note(waits_for, queue.waiting().len())),
                    )
                    .children(sends.then(|| {
                        div().flex_none().child(
                            Button::new("send-next")
                                .label("Send")
                                .accessibility_label("Send the next message that waits")
                                .outline()
                                .xsmall()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.send_next(window, cx);
                                })),
                        )
                    })),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_says_what_the_messages_wait_for() {
        assert_eq!(
            note(WaitsFor::Step, 1),
            "Goes to the model at its next step, or when this is done."
        );
        assert_eq!(note(WaitsFor::Turn, 1), "Sends when this is done.");
        assert_eq!(
            note(WaitsFor::Model("Gemma"), 2),
            "They go to Gemma, once it has taken over."
        );
        assert_eq!(
            note(WaitsFor::Choice, 1),
            "Goes once you have said which model answers."
        );
        assert_eq!(note(WaitsFor::Pick, 1), "Goes once your pick is taken.");
        let person = |why, now| WaitsFor::Person { why, now };
        assert_eq!(
            note(person(Waits::Failed, true), 1),
            "Not sent, because the last answer failed. Enter in the empty box sends it."
        );
        assert_eq!(
            note(person(Waits::Otherwise, true), 3),
            "Not sent. Enter in the empty box sends the first."
        );
        let not_moved = Waits::NotMoved {
            why: &NotChosen::NotListed,
            instead: "small",
        };
        assert_eq!(
            note(person(not_moved, false), 1),
            "Not sent, because the model you picked did not take over: the setup does not have \
             it. small still answers. You can send it when this is done."
        );
    }

    #[test]
    fn what_waits_goes_to_another_chat_as_text_in_its_order() {
        let waiting = ["One.", "Two."].map(|text| Waiting::new(EntryId::new(), text));
        assert_eq!(
            unsent(&waiting, "Three".to_owned()),
            "One.\n\nTwo.\n\nThree"
        );
        assert_eq!(unsent(&waiting, String::new()), "One.\n\nTwo.");
        assert_eq!(unsent(&[], "Three".to_owned()), "Three");
    }

    #[test]
    fn a_message_goes_into_the_work_of_a_model_and_not_of_a_command() {
        let message = |text: &str| Waiting::new(EntryId::new(), text);
        let mut queue = Queue::default();
        assert_eq!(while_running(&queue, true), WaitsFor::Step);
        assert_eq!(while_running(&queue, false), WaitsFor::Turn);

        queue.push(message("And the tests."));
        assert_eq!(while_running(&queue, true), WaitsFor::Step);
        assert_eq!(while_running(&queue.clone().held(), true), WaitsFor::Turn);

        let command = message("!cargo test").going(Goes::AfterTheTurn);
        queue.push(command.clone());
        queue.push(message("And the docs."));
        assert_eq!(while_running(&queue, true), WaitsFor::StepThenTurn);

        let mut behind = Queue::default();
        behind.push(command);
        behind.push(message("And the docs."));
        assert_eq!(while_running(&behind, true), WaitsFor::Turn);
    }

    #[test]
    fn a_message_of_several_lines_says_that_there_is_more() {
        assert_eq!(in_a_line("one", 0), "one");
        assert_eq!(in_a_line("\n  one\n\ntwo", 0), "one …");
        assert_eq!(in_a_line("one\ntwo", 1), "one … · 1 picture");
        assert_eq!(in_a_line("", 1), "1 picture");
        assert_eq!(in_a_line(" \n", 2), "2 pictures");
    }

    #[test]
    fn a_message_that_comes_back_goes_before_what_is_typed() {
        assert_eq!(joined("back", ""), "back");
        assert_eq!(joined("back", "typed"), "back\n\ntyped");
        assert_eq!(joined("", "typed"), "typed");
    }
}
