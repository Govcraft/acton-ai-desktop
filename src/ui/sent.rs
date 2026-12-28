//! What the model was sent in the last request of a turn, what it no longer
//! had by then, and where the turn's record is, on a page of its own. It opens with the last turn,
//! and goes to the ones before it that are on record.
//!
//! The figures are the engine's. Only the request's total is counted by the
//! provider, so the page says "about" in front of every other figure. What
//! it says is plain data, made by functions that know nothing of a window.

use std::path::Path;
use std::sync::Arc;

use acton_ai::approval::make_safe;
use acton_ai::record::{
    ContextAt, ContextCarried, ContextFigures, ContextLost, ContextSent, PartSize,
};
use acton_ai::types::TurnId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClipboardItem, Context, Div, FocusHandle, SharedString, div};

use super::format;
use super::settings::{self, Behind};
use super::window::ChatWindow;
use crate::chat::{Room, WasSent};
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// The page's name, which the button that opens it has too.
pub const NAME: &str = "What the model was sent";

/// One thing the model no longer had.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lost {
    /// What, and how much of it.
    pub what: String,
    /// What became of it.
    pub how: String,
    /// Whether something is missing. A row can also say that nothing is.
    pub missing: bool,
}

/// One part of what a request carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// What it is.
    pub what: String,
    /// Its size.
    pub size: String,
}

/// `1 message`, `14 messages`, `1,200 messages`.
fn many(number: u64, one: &str, more: &str) -> String {
    let what = if number == 1 { one } else { more };
    format!("{} {what}", format::count(number))
}

/// A count of things as the engine keeps it, for [`many`].
fn whole(number: usize) -> u64 {
    u64::try_from(number).unwrap_or(u64::MAX)
}

/// An estimated size.
fn about(tokens: u64) -> String {
    format!("about {}", many(tokens, "token", "tokens"))
}

/// The turn the page is of, as the chat and its receipts name it.
#[must_use]
pub fn turn(number: Option<usize>, id: &str) -> String {
    let id = format::id_tail(id);
    number.map_or_else(
        || format!("Turn {id}"),
        |number| format!("Turn {number} · {id}"),
    )
}

/// Which request the figures are of.
#[must_use]
pub fn which(request: usize) -> String {
    match request {
        0 | 1 => "This turn asked the model once. This is what it sent.".to_owned(),
        more => format!(
            "This turn asked the model {} times. This is what it sent the last time.",
            format::count(whole(more))
        ),
    }
}

/// Why there are no figures of a turn. `None` when there are.
#[must_use]
pub fn none_of(sent: &ContextSent) -> Option<String> {
    match sent {
        ContextSent::Request(_) => None,
        ContextSent::Nothing => {
            Some("This turn ended before it asked the model anything.".to_owned())
        }
        ContextSent::StillRuns => {
            Some("This turn still runs. What it sent is known when it ends.".to_owned())
        }
        ContextSent::NotOnRecord => Some(
            "This turn has no record. The oldest are removed when all of them take more room \
             than your setup gives them."
                .to_owned(),
        ),
        ContextSent::NotRead { why } => Some(format!(
            "The record of this turn can't be read: {}",
            make_safe(why)
        )),
        _ => Some("What this turn sent is not known to this version of the app.".to_owned()),
    }
}

/// The start of what the person wrote in a turn, to tell the turn by.
#[must_use]
pub fn wrote(message: Option<&str>) -> Option<String> {
    let line = message?
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    Some(format!("You wrote: {}", format::chat_title(Some(line))))
}

/// That the turn the person wanted is not shown.
#[must_use]
pub fn not_there(why: &str) -> String {
    format!("That turn can't be shown now: {}", make_safe(why))
}

/// What the model no longer had, a row for each thing.
#[must_use]
pub fn lost(from: &ContextLost) -> Vec<Lost> {
    let gone = |what: String, how: String| Lost {
        what,
        how,
        missing: true,
    };
    let summarized = from.summarized.iter().map(|summary| {
        gone(
            many(summary.messages, "message", "messages"),
            format!(
                "A summary took their place in this turn. That brought the history from {} to {}.",
                about(summary.tokens_before),
                format::count(summary.tokens_after)
            ),
        )
    });
    let earlier = from.earlier_summary.map(|tokens| {
        gone(
            "Older messages".to_owned(),
            format!(
                "A summary of {} has stood in their place since an earlier turn.",
                about(tokens)
            ),
        )
    });
    let left_out = from.left_out.map(|left| {
        // A note of what was left out takes the place of a message, so the
        // two counts can be the same.
        let fewer = left.messages_before.saturating_sub(left.messages_after);
        let tool_work = left.results_replaced > 0 || left.rounds_dropped > 0;
        let (what, how) = match (fewer, tool_work) {
            (0, true) => (
                "Some tool work".to_owned(),
                "Taken out for lack of room, as the lines below say.",
            ),
            (0, false) => ("Older parts".to_owned(), "Left out for lack of room."),
            (fewer, _) => (
                many(fewer, "message", "messages"),
                "Left out for lack of room.",
            ),
        };
        gone(
            what,
            format!(
                "{how} The history came to {}, and there was room for {}.",
                about(left.tokens_before),
                format::count(left.tokens_available)
            ),
        )
    });
    let counted = [
        (
            whole(from.cut_outputs),
            ("command output", "command outputs"),
            "Too long, so the end was cut off before the model saw it.",
        ),
        (
            from.dropped_rounds,
            ("round of tool work", "rounds of tool work"),
            "Dropped whole in this turn: the calls and what came back.",
        ),
        (
            whole(from.replaced_results),
            ("tool result", "tool results"),
            "Only a line is left that says the output was dropped. The calls are still there.",
        ),
        (
            whole(from.shortened_results),
            ("tool result", "tool results"),
            "Too long to fit, so only the start and the end are there.",
        ),
        (
            whole(from.turns_without_tool_work),
            ("earlier turn's tool work", "earlier turns' tool work"),
            "Only the answers are there. Your setup keeps no tool work from one turn to the next.",
        ),
    ]
    .into_iter()
    .filter(|(number, ..)| *number > 0)
    .map(|(number, (one, more), how)| gone(many(number, one, more), how.to_owned()));
    let rows: Vec<Lost> = summarized
        .chain(earlier)
        .chain(left_out)
        .chain(counted)
        .collect();
    let messages = if from.known {
        let whole_history =
            from.summarized.is_empty() && from.earlier_summary.is_none() && from.left_out.is_none();
        whole_history.then(|| Lost {
            what: "Every message is there".to_owned(),
            how: "None was left out, and none was replaced by a summary.".to_owned(),
            missing: false,
        })
    } else {
        Some(Lost {
            what: "Not known".to_owned(),
            how: "Whether messages were left out can't be said, because the size of this \
                  model's window is not known."
                .to_owned(),
            missing: false,
        })
    };
    messages.into_iter().chain(rows).collect()
}

/// What the request carried, a row for each kind. What there was none of
/// is left out.
#[must_use]
pub fn carried(from: &ContextCarried) -> Vec<Part> {
    let some = |part: &PartSize, what: String| {
        (part.count > 0).then(|| Part {
            what,
            size: about(part.tokens),
        })
    };
    let one = |tokens: Option<u64>, what: &str| {
        tokens.map(|tokens| Part {
            what: what.to_owned(),
            size: about(tokens),
        })
    };
    let count = |part: &PartSize, one: &str, more: &str| many(whole(part.count), one, more);
    [
        some(
            &from.instructions,
            "The instructions, with any project files and memory".to_owned(),
        ),
        some(
            &from.tools,
            count(
                &from.tools,
                "tool it could use, described",
                "tools it could use, described",
            ),
        ),
        one(from.summary, "The summary of older messages"),
        one(
            from.kept_requests,
            "Your own earlier messages, kept from what was left out",
        ),
        some(&from.messages, count(&from.messages, "message", "messages")),
        some(
            &from.tool_results,
            count(&from.tool_results, "tool result", "tool results"),
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The whole request, in the provider's own count.
#[must_use]
pub fn total(counted: Option<u64>) -> Part {
    Part {
        what: "All of it, as the provider counted".to_owned(),
        size: counted.map_or_else(
            || "not reported".to_owned(),
            |tokens| many(tokens, "token", "tokens"),
        ),
    }
}

/// How much of the room the history took.
#[must_use]
pub fn took(room: Room) -> String {
    let tokens = format::count(room.available);
    match room.percent() {
        None => format!("The history filled the {tokens} tokens there is room for."),
        Some(0) => {
            format!("The history took less than 1% of the {tokens} tokens there is room for.")
        }
        Some(percent) => {
            format!("The history took {percent}% of the {tokens} tokens there is room for.")
        }
    }
}

/// The same in two words, for the status row.
#[must_use]
pub fn at_a_glance(room: Room) -> String {
    room.percent().map_or_else(
        || "context full".to_owned(),
        |percent| format!("{percent}% context"),
    )
}

/// What the two words stand for. A full history still gets an answer, so
/// this says what the engine does then.
fn stands_for(room: Room) -> String {
    let took = took(room);
    if room.percent().is_some() {
        return took;
    }
    format!("{took} The oldest of it is summarized or left out.")
}

/// How full the chat is, in the status row. It opens the page where there
/// is a turn to look at.
pub(super) fn gauge(
    room: Room,
    looks: bool,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> AnyElement {
    let words = div()
        .when(room.percent().is_none(), |words| {
            words.text_color(palette.warn)
        })
        .child(at_a_glance(room));
    if !looks {
        // It stands where the button will, so the row does not jump.
        return words.px(space::S2).into_any_element();
    }
    Button::new("room")
        .accessibility_label(format!("{}. {NAME}", at_a_glance(room)))
        .tooltip(stands_for(room))
        .ghost()
        .xsmall()
        .child(words)
        .on_click(cx.listener(|this, _, window, cx| this.toggle_sent(window, cx)))
        .into_any_element()
}

/// The page, in the place of the chat. A chat that waits for the person
/// says so above it, as it does above the settings.
pub(super) fn pane(
    sent: Option<&WasSent>,
    number: Option<usize>,
    chat: Option<&Behind>,
    home: Option<&Path>,
    focus: &FocusHandle,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> AnyElement {
    v_flex()
        .track_focus(focus)
        .flex_1()
        .min_h_0()
        .children(
            chat.filter(|chat| chat.asks)
                .map(|chat| settings::waiting(chat, palette, cx)),
        )
        .child(
            div()
                .id("sent-pane")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(space::S7)
                .py(space::S6)
                .child(
                    v_flex()
                        .max_w(size::FIGURES)
                        .gap(space::S6)
                        .child(head(NAME, cx))
                        .map(|page| match sent {
                            Some(sent) => page
                                .child(place(&sent.at, number, cx))
                                .children(
                                    wrote(sent.at.message.as_deref())
                                        .map(|line| quiet(line, palette)),
                                )
                                .children(
                                    sent.not_there
                                        .as_deref()
                                        .map(|why| quiet(not_there(why), palette)),
                                )
                                .children(of_the_turn(&sent.at.sent, palette))
                                .children(
                                    sent.file.as_ref().map(|file| record(file, home, palette)),
                                ),
                            None => page.child(quiet(
                                "What the last turn sent the model was not written down.",
                                palette,
                            )),
                        }),
                ),
        )
        .into_any_element()
}

/// The page's name and the way back.
pub(super) fn head(name: &'static str, cx: &Context<ChatWindow>) -> Div {
    h_flex()
        .justify_between()
        .child(div().typeset(Type::HEADING).child(name))
        .child(
            Button::new("page-done")
                .label("Done")
                .accessibility_label("Back to the chat")
                .ghost()
                .xsmall()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.back_to_the_chat(window, cx);
                })),
        )
}

/// The turn, and the way to the ones beside it. A chat with one turn to
/// look at has no buttons.
fn place(sent: &ContextAt, number: Option<usize>, cx: &Context<ChatWindow>) -> Div {
    let to = |id: &'static str, label: &'static str, turn: &Option<TurnId>| {
        let turn = turn.clone();
        Button::new(id)
            .label(label)
            .outline()
            .xsmall()
            .disabled(turn.is_none())
            .on_click(cx.listener(move |this, _, _, _| this.look_at(turn.clone())))
    };
    let several = sent.earlier.is_some() || sent.later.is_some();
    h_flex()
        .justify_between()
        .gap(space::S5)
        .child(
            div()
                .typeset(Type::UI_STRONG)
                .child(turn(number, &sent.turn.to_string())),
        )
        .children(several.then(|| {
            h_flex()
                .flex_none()
                .gap(space::S3)
                .child(to("sent-earlier", "Earlier turn", &sent.earlier))
                .child(to("sent-later", "Later turn", &sent.later))
        }))
}

/// What there is to say of the turn: its figures, or why there are none.
pub(super) fn of_the_turn(sent: &ContextSent, palette: Palette) -> Vec<Div> {
    match sent {
        ContextSent::Request(figures) => drawn(figures, palette),
        without => none_of(without)
            .map(|why| quiet(why, palette))
            .into_iter()
            .collect(),
    }
}

/// The figures: which request, what was lost, what it carried, and the
/// summary the model read.
fn drawn(figures: &ContextFigures, palette: Palette) -> Vec<Div> {
    let sizes = v_flex()
        .gap(space::S3)
        .children(
            carried(&figures.carried)
                .iter()
                .map(|part| row(part, palette.mute)),
        )
        .child(
            div()
                .pt(space::S3)
                .border_t_1()
                .border_color(palette.line)
                .child(row(&total(figures.carried.counted), palette.text)),
        )
        .children(
            figures
                .room
                .map(|history| quiet(took(history.into()), palette)),
        )
        .child(quiet(
            "Only the provider's figure is a count. The others are estimates.",
            palette,
        ));
    let gone = v_flex()
        .gap(space::S3)
        .children(lost(&figures.lost).into_iter().map(|lost| {
            h_flex()
                .items_start()
                .gap(space::S5)
                .child(
                    div()
                        .w(size::HELP_WITH)
                        .flex_none()
                        .typeset(Type::UI_STRONG)
                        .text_color(if lost.missing {
                            palette.text
                        } else {
                            palette.mute
                        })
                        .child(SharedString::from(lost.what)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .typeset(Type::UI)
                        .text_color(palette.mute)
                        .child(SharedString::from(lost.how)),
                )
        }));
    [
        Some(quiet(which(figures.request), palette)),
        Some(section("WHAT IT NO LONGER HAD", gone, palette)),
        Some(section("WHAT THE REQUEST CARRIED", sizes, palette)),
        figures.summary.as_ref().map(|summary| {
            section(
                "WHAT IT READ IN PLACE OF OLDER MESSAGES",
                v_flex().child(
                    div()
                        .typeset(Type::UI)
                        .text_color(palette.mute)
                        .child(SharedString::from(make_safe(summary))),
                ),
                palette,
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Where the whole of the turn is written down. It is a file of the
/// person's own, so they can go to it.
fn record(file: &Arc<Path>, home: Option<&Path>, palette: Palette) -> Div {
    let (copied, shown) = (Arc::clone(file), Arc::clone(file));
    section(
        "THE RECORD OF THIS TURN",
        v_flex()
            .gap(space::S4)
            .child(quiet(
                "All that was sent and said in this turn, and what its tools did, is in this \
                 file. It can hold what was in your files.",
                palette,
            ))
            .child(
                div()
                    .typeset(Type::META)
                    .child(SharedString::from(format::folder(file, home))),
            )
            .child(
                h_flex()
                    .gap(space::S3)
                    .child(
                        Button::new("sent-copy-path")
                            .label("Copy the path")
                            .accessibility_label("Copy the path of this turn's record")
                            .outline()
                            .xsmall()
                            .on_click(move |_, _, cx| {
                                let path = copied.display().to_string();
                                cx.write_to_clipboard(ClipboardItem::new_string(path));
                            }),
                    )
                    .child(
                        Button::new("sent-show-file")
                            .label("Show in its folder")
                            .accessibility_label("Show this turn's record in its folder")
                            .outline()
                            .xsmall()
                            .on_click(move |_, _, cx| cx.reveal_path(&shown)),
                    ),
            ),
        palette,
    )
}

pub(super) fn section(name: &'static str, body: Div, palette: Palette) -> Div {
    v_flex()
        .gap(space::S4)
        .child(
            div()
                .typeset(Type::LABEL)
                .text_color(palette.mute)
                .child(name),
        )
        .child(body)
}

pub(super) fn quiet(said: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .max_w_full()
        .typeset(Type::SMALL)
        .text_color(palette.mute)
        .child(said.into())
}

/// A part at the left and its size at the right.
fn row(part: &Part, color: gpui_kit::Hsla) -> Div {
    h_flex()
        .items_start()
        .justify_between()
        .gap(space::S5)
        .text_color(color)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .typeset(Type::UI)
                .child(SharedString::from(part.what.clone())),
        )
        .child(
            div()
                .flex_none()
                .typeset(Type::META)
                .child(SharedString::from(part.size.clone())),
        )
}

#[cfg(test)]
mod tests {
    use acton_ai::record::{LeftOut, Summarized};
    use serde_json::json;

    use super::*;

    fn known() -> ContextLost {
        let mut lost = ContextLost::default();
        lost.known = true;
        lost
    }

    fn part(count: usize, tokens: u64) -> PartSize {
        let mut part = PartSize::default();
        part.count = count;
        part.tokens = tokens;
        part
    }

    fn whats(rows: &[Lost]) -> Vec<&str> {
        rows.iter().map(|row| row.what.as_str()).collect()
    }

    #[test]
    fn a_model_that_had_everything_is_said_to() {
        let rows = lost(&known());

        assert_eq!(whats(&rows), ["Every message is there"]);
        assert!(!rows[0].missing);
    }

    #[test]
    fn what_is_not_known_is_not_called_complete() {
        let mut from = ContextLost::default();
        from.replaced_results = 2;

        let rows = lost(&from);
        assert_eq!(whats(&rows), ["Not known", "2 tool results"]);
        assert!(rows[1].missing);
    }

    #[test]
    fn a_summary_and_what_was_left_out_are_a_row_each() -> Result<(), serde_json::Error> {
        let mut from = known();
        from.summarized = vec![serde_json::from_value::<Summarized>(json!({
            "messages": 14, "tokens_before": 31_000, "tokens_after": 4_200,
        }))?];
        from.left_out = Some(serde_json::from_value::<LeftOut>(json!({
            "messages_before": 9, "messages_after": 9,
            "tokens_before": 8_000, "tokens_available": 6_000,
        }))?);

        let rows = lost(&from);
        assert_eq!(whats(&rows), ["14 messages", "Older parts"]);
        assert!(rows[0].how.contains("about 31,000 tokens to 4,200"));
        assert!(rows[1].how.contains("about 8,000 tokens"));
        assert!(rows[1].how.contains("room for 6,000"));
        Ok(())
    }

    #[test]
    fn room_made_by_taking_tool_work_out_is_not_called_a_lost_message()
    -> Result<(), serde_json::Error> {
        let mut from = known();
        from.replaced_results = 3;
        from.left_out = Some(serde_json::from_value::<LeftOut>(json!({
            "messages_before": 11, "messages_after": 11, "results_replaced": 3,
            "tokens_before": 6_653, "tokens_available": 3_713,
        }))?);
        assert_eq!(whats(&lost(&from)), ["Some tool work", "3 tool results"]);

        from.left_out = Some(serde_json::from_value::<LeftOut>(json!({
            "messages_before": 11, "messages_after": 7, "results_replaced": 3,
            "tokens_before": 6_653, "tokens_available": 3_713,
        }))?);
        assert_eq!(whats(&lost(&from)), ["4 messages", "3 tool results"]);
        Ok(())
    }

    #[test]
    fn a_summary_of_an_earlier_turn_is_named() {
        let mut from = known();
        from.earlier_summary = Some(900);

        let rows = lost(&from);
        assert_eq!(whats(&rows), ["Older messages"]);
        assert!(rows[0].how.contains("about 900 tokens"));
    }

    #[test]
    fn a_kind_the_request_had_none_of_has_no_row() {
        let mut from = ContextCarried::default();
        from.instructions = part(1, 1_200);
        from.messages = part(1, 8);
        from.summary = Some(1);

        let rows: Vec<(String, String)> = carried(&from)
            .into_iter()
            .map(|part| (part.what, part.size))
            .collect();
        let named = |what: &str, size: &str| (what.to_owned(), size.to_owned());
        assert_eq!(
            rows,
            [
                named(
                    "The instructions, with any project files and memory",
                    "about 1,200 tokens"
                ),
                named("The summary of older messages", "about 1 token"),
                named("1 message", "about 8 tokens"),
            ]
        );
    }

    #[test]
    fn a_total_nobody_counted_is_not_a_zero() {
        assert_eq!(total(None).size, "not reported");
        assert_eq!(total(Some(1_234)).size, "1,234 tokens");
    }

    #[test]
    fn the_room_is_a_share_of_what_there_is() {
        let room = |used, available| took(Room { used, available });
        assert!(room(30, 120).contains("25% of the 120"));
        assert!(room(1, 100_000).contains("less than 1%"));
        assert!(room(120, 120).contains("filled"));
        // A window with no room left for a history.
        assert!(room(0, 0).contains("filled"));
    }

    #[test]
    fn the_status_row_says_it_in_two_words() {
        let room = |used| Room {
            used,
            available: 1_000,
        };
        assert_eq!(at_a_glance(room(412)), "41% context");
        assert_eq!(at_a_glance(room(1_000)), "context full");
        assert!(stands_for(room(1_200)).ends_with("summarized or left out."));
        assert_eq!(stands_for(room(412)), took(room(412)));
    }

    #[test]
    fn the_page_says_which_request_it_shows() {
        assert!(which(1).contains("once"));
        assert!(which(3).contains("3 times"));
    }

    #[test]
    fn the_turn_has_its_number_where_the_chat_knows_it() {
        let id = TurnId::new().to_string();
        let tail = format::id_tail(&id);
        assert_eq!(turn(Some(4), &id), format!("Turn 4 · {tail}"));
        assert_eq!(turn(None, &id), format!("Turn {tail}"));
    }

    #[test]
    fn a_turn_is_told_by_the_start_of_what_was_written_in_it() {
        assert_eq!(wrote(None), None);
        assert_eq!(wrote(Some(" \n ")), None);
        assert_eq!(
            wrote(Some("\n  how many lines?\nand words")).as_deref(),
            Some("You wrote: how many lines?")
        );
    }

    #[test]
    fn a_turn_without_figures_says_why() {
        let said = |sent: ContextSent| none_of(&sent).unwrap_or_default();
        assert!(said(ContextSent::Nothing).contains("before it asked"));
        assert!(said(ContextSent::StillRuns).contains("still runs"));
        assert!(said(ContextSent::NotOnRecord).contains("no record"));
        // A path is written as it is.
        let path = "'/home/dana/turn_a.json' could not be read";
        let why = path.to_owned();
        assert!(said(ContextSent::NotRead { why }).ends_with(path));
        let at = crate::records::tests::sent_in(&TurnId::new());
        assert_eq!(none_of(&at.sent), None);
    }
}
