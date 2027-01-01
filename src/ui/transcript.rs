//! How one turn is drawn.
//!
//! A turn is a record, not a pair of speech bubbles: a numbered header on a
//! hairline, what the person asked, the answer, and a receipt between two
//! dashed rules that says what the turn took. A note about the turn in
//! flight sits in the margin beside it.
//!
//! Everything here is a function of a [`Turn`] and the palette, so a turn
//! looks the same wherever it is drawn.

use std::sync::Arc;
use std::time::Duration;

use acton_ai::approval::make_safe;
use acton_ai::plain_math;
use acton_ai::session::row::AskedBy;
use acton_ai::tools::{HowRead, Source};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Div, HighlightStyle, Hsla, Pixels, SharedString, StyleRefinement, div, px,
};

use super::back;
use super::calls::{self, Part, Tooling};
use super::check;
use super::copy::CopyButton;
use super::format;
use super::mentions;
use super::own_command;
use super::pictures;
use super::plan;
use super::press::Press;
use super::proposal;
use super::remembered;
use super::reported;
use super::scrolls;
use super::sent;
use super::skills;
use super::turns::{self, Answer, Turn};
use crate::chat::{
    Ending, EntryId, LiveView, Receipt, Retry, Row, RunningView, Said, Step, ToolCall, WentWithout,
};
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// Whether a window this wide has room for the margin column. In a narrow
/// window the column would squeeze the answer, and the row under the input
/// box already names the step and its time.
pub fn has_margin(window: Pixels) -> bool {
    window >= size::MARGIN_FROM
}

/// One turn of the conversation, with the margin column beside it when
/// `with_margin` is set.
pub fn turn(turn: &Turn, with_margin: bool, tooling: &Tooling, palette: Palette) -> AnyElement {
    let earlier = turn.earlier.iter().flat_map(|row| {
        [
            remembered::line_before(row.memory.checked.as_ref(), palette),
            skills::line_before(row.skills.as_deref(), palette),
            reported::before(row.tasks.as_deref(), palette),
            without(&row.without, palette),
            drawn(row, turn.number, tooling, palette),
            sources(row, palette),
            pictures::after(tooling.albums.get(&row.id), palette),
            remembered::line_after(&row.memory, palette),
            receipt(row, turn.number, palette),
        ]
    });
    let settled = match &turn.answer {
        Answer::Settled(row) => Some(row),
        _ => None,
    };
    h_flex()
        .w_full()
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::S4)
                .child(header(turn, tooling, palette))
                .children(
                    turn.command()
                        .map(|command| own_command::command(command, palette)),
                )
                .children(turn.question.as_ref().and_then(|row| match row.by {
                    AskedBy::TheirCheck => Some(told("SENT BACK BY THE CHECK", row, palette)),
                    AskedBy::TheirBranch => {
                        Some(told("ASKED TO FIT ITS CHANGE TO YOUR BRANCH", row, palette))
                    }
                    _ => question(&row.text, palette),
                }))
                .children(
                    turn.question
                        .as_ref()
                        .and_then(|row| mentions::beside(&row.attached, palette)),
                )
                .children(turn.question.as_ref().and_then(|row| {
                    let key = calls::skill_key(&row.id, None);
                    skills::beside(row.skill.as_ref(), key, turn.number, tooling, palette)
                }))
                .children(
                    turn.question
                        .as_ref()
                        .and_then(|row| back::card(&row.id, turn.number, tooling, palette)),
                )
                .children(earlier.flatten())
                .children(remembered::line_before(turn.checked(), palette))
                .children(skills::line_before(turn.skills_changed(), palette))
                .children(reported::before(turn.reported(), palette))
                .children(without(turn.without(), palette))
                .children(answer(turn, tooling, palette))
                .children(settled.and_then(|row| sources(row, palette)))
                .children(pictures::after(
                    turn.answer_id().and_then(|id| tooling.albums.get(id)),
                    palette,
                ))
                .children(settled.and_then(|row| mentions::after(row.unseen.as_deref(), palette)))
                .children(settled.and_then(|row| remembered::line_after(&row.memory, palette)))
                .children(settled.and_then(|row| truncated(row, palette)))
                .children(settled.and_then(|row| receipt(row, turn.number, palette)))
                .children(settled.map_or_else(Vec::new, |row| answered_instead(row, palette)))
                .children(settled.map_or_else(Vec::new, |row| made_with(row, palette)))
                .children(sent_nothing(turn, tooling, palette))
                .children(of_the_records(turn, tooling, palette))
                .children(
                    turn.may_be_a_plan
                        .then(|| plan::offer(turn.number, tooling, palette)),
                )
                .children(
                    turn.retry
                        // Nobody asked what began for news of tasks alone.
                        .filter(|retry| *retry == Retry::TryAgain || turn.is_the_persons())
                        .map(|retry| again(retry, turn, tooling)),
                ),
        )
        .children(with_margin.then(|| margin(&turn.answer, tooling.of_a_task, palette)))
        .into_any_element()
}

/// That an answer is not whole, under it.
fn truncated(row: &Row, palette: Palette) -> Option<Div> {
    row.truncated.then(|| {
        div()
            .pl(size::INDENT)
            .typeset(Type::SMALL)
            .text_color(palette.warn)
            .child(TRUNCATED)
    })
}

/// What the question went to the model without, before the answer.
fn without(without: &[WentWithout], palette: Palette) -> Option<Div> {
    let lines = without.iter().map(format::went_without);
    (!without.is_empty()).then(|| {
        v_flex()
            .pl(size::INDENT)
            .gap(space::S2)
            .typeset(Type::SMALL)
            .text_color(palette.warn)
            .children(lines.map(|line| div().child(line)))
    })
}

/// That the last turn failed before anything was sent, so that nobody
/// wonders what the model did with it.
fn sent_nothing(turn: &Turn, tooling: &Tooling, palette: Palette) -> Option<Div> {
    (tooling.sent_nothing && turn.retry.is_some()).then(|| {
        div()
            .pl(size::INDENT)
            .typeset(Type::SMALL)
            .text_color(palette.mute)
            .child(SENT_NOTHING)
    })
}

/// What there is to say about the records of the turns, under the last one
/// once it is over.
fn of_the_records(turn: &Turn, tooling: &Tooling, palette: Palette) -> Option<Div> {
    turn.retry.and(tooling.records.clone()).map(|said| {
        div()
            .pl(size::INDENT)
            .typeset(Type::SMALL)
            .text_color(palette.mute)
            .child(said)
    })
}

/// Which providers did not serve a turn, and who answered instead. Each is
/// said under the first answer it is true of.
fn answered_instead(row: &Row, palette: Palette) -> Vec<Div> {
    row.news_of_stand_ins
        .iter()
        .map(|news| {
            div()
                .pl(size::INDENT)
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .child(format::stood_in(news))
        })
        .collect()
}

/// What of the setup changed before a turn, and who took over in it.
fn made_with(row: &Row, palette: Palette) -> Vec<Div> {
    let said = row.made_with.as_deref().map(format::made_with);
    said.unwrap_or_default()
        .into_iter()
        .map(|said| {
            div()
                .pl(size::INDENT)
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(said)
        })
        .collect()
}

/// `TURN 14`, then a hairline to the edge of the column. A command says
/// that it is the person's own. A message whose files can go back has the
/// button for that at the end.
fn header(turn: &Turn, tooling: &Tooling, palette: Palette) -> Div {
    let whose = if turn.command().is_some() {
        " · YOUR COMMAND"
    } else {
        ""
    };
    h_flex()
        .gap(space::S4)
        .items_center()
        .child(
            div()
                .typeset(Type::LABEL)
                .text_color(palette.ink)
                .child(format!("TURN {}{whose}", turn.number)),
        )
        .child(div().flex_1().h(px(1.0)).bg(palette.line))
        .children(
            turn.question
                .as_ref()
                .and_then(|row| back::button(&row.id, turn.number, tooling)),
        )
}

/// What an agent was told that the person did not write, under what it is.
fn told(what: &'static str, row: &Row, palette: Palette) -> Div {
    let text = div()
        .typeset(Type::SMALL)
        .text_color(palette.mute)
        .child(SharedString::from(Arc::clone(&row.text)));
    v_flex()
        .pl(size::INDENT)
        .gap(space::S2)
        .child(calls::label(what, palette))
        .child(scrolls::short(
            SharedString::from(format!("told-{}", row.id)),
            size::QUESTION,
            text,
        ))
}

/// What the person asked, or said while the model worked, behind the
/// prompt mark. `None` where they only gave a picture, which has a line of
/// its own.
fn question(text: &Arc<str>, palette: Palette) -> Option<Div> {
    if text.trim().is_empty() {
        return None;
    }
    let question = h_flex()
        .items_start()
        .typeset(Type::PROMPT)
        .child(
            div()
                .w(size::INDENT)
                .flex_none()
                .text_color(palette.ink)
                .child("›"),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(SharedString::from(Arc::clone(text))),
        );
    Some(question)
}

/// What the button that puts the question to the model again says. Under a
/// command it names the question: the command is not run again.
const fn retry_label(retry: Retry, after_command: bool) -> &'static str {
    match (retry, after_command) {
        (Retry::TryAgain, _) => "Try again",
        (Retry::AskAgain, false) => "Ask again",
        (Retry::AskAgain, true) => "Ask the last question again",
    }
}

/// The buttons under the last turn: one puts its question to the model
/// again, one opens what the model was sent for it and one checks its
/// answer. After the first are the steps that may put a failure right.
fn again(retry: Retry, turn: &Turn, tooling: &Tooling) -> Div {
    let command = turn.command().is_some();
    let label = retry_label(retry, command);
    let turn = turn.number;
    let fixes = tooling.fixes.iter().enumerate().map(|(index, fix)| {
        Button::new(SharedString::from(format!("fix-{turn}-{index}")))
            .label(fix.label())
            .outline()
            .small()
            .on_click(tooling.presses.on(Press::Take(fix.clone())))
    });
    let sent = tooling.sent.then(|| {
        Button::new(SharedString::from(format!("sent-{turn}")))
            .label(sent::NAME)
            .ghost()
            .small()
            .on_click(tooling.presses.on(Press::Sent))
    });
    let checks = (tooling.checks && !command).then(|| {
        Button::new(SharedString::from(format!("check-{turn}")))
            .label(check::NAME)
            .ghost()
            .small()
            .on_click(tooling.presses.on(Press::Check))
    });
    h_flex()
        .flex_wrap()
        .pl(size::INDENT)
        .gap(space::S3)
        .child(
            Button::new(SharedString::from(format!("retry-{turn}")))
                .label(label)
                .accessibility_label(format!("{label}: turn {turn}"))
                .outline()
                .small()
                .on_click(tooling.presses.on(Press::Retry)),
        )
        .children(fixes)
        .children(sent)
        .children(checks)
}

/// The answer: what the model wrote as formatted text, with each tool call
/// at the place it was made. While nothing has arrived it says what is
/// known, and near a cap what it waits for. A proposal the turn waits on stands at its end.
fn answer(turn: &Turn, tooling: &Tooling, palette: Palette) -> Option<Div> {
    let live = match &turn.answer {
        Answer::Missing => return None,
        Answer::Settled(row) => return drawn(row, turn.number, tooling, palette),
        Answer::Running(running) => {
            return Some(own_command::running(running, turn.number, tooling, palette));
        }
        Answer::Ran(row) => {
            let ran = row.ran.as_deref()?;
            return Some(own_command::ran(row, ran, turn.number, tooling, palette));
        }
        Answer::Live(live) => live,
    };
    let pieces = Pieces {
        id: &live.id,
        turn: turn.number,
        text: &live.text,
        tools: &live.tools,
        for_agents: &live.for_agents,
        said: &live.said,
        streaming: true,
    }
    .drawn(tooling, palette);
    let asked = live
        .proposal
        .as_ref()
        .map(|asked| proposal::card(asked, turn.number, tooling, palette));
    let nothing_yet = pieces.is_empty() && asked.is_none();
    let known = format::waits_near_a_cap(live)
        .or_else(|| nothing_yet.then(|| format!("{}…", live.step.label())));
    let known = known.map(|known| {
        div()
            .pl(size::INDENT)
            .typeset(Type::BODY)
            .text_color(palette.mute)
            .child(known)
    });
    Some(
        v_flex()
            .gap(space::S4)
            .children(pieces)
            .children(known)
            .children(asked),
    )
}

/// An answer that has ended, or what a try that was stopped or failed left
/// of one. Nothing when nothing had arrived.
fn drawn(row: &Row, turn: usize, tooling: &Tooling, palette: Palette) -> Option<Div> {
    let pieces = Pieces {
        id: &row.id,
        turn,
        text: &row.text,
        tools: &row.tools,
        for_agents: &row.for_agents,
        said: &row.said,
        streaming: false,
    }
    .drawn(tooling, palette);
    (!pieces.is_empty()).then(|| v_flex().gap(space::S4).children(pieces))
}

/// The web pages a finished answer drew on: those the turn opened, how far
/// each was read, and how many more it saw only in a search. The words are
/// the window's, from the record of the calls, and not the model's.
fn sources(row: &Row, palette: Palette) -> Option<Div> {
    if row.sources.is_empty() {
        return None;
    }
    let pages = row.sources.pages.iter().enumerate();
    Some(
        v_flex()
            .pl(size::INDENT)
            .gap(space::S3)
            .child(
                div()
                    .typeset(Type::LABEL)
                    .text_color(palette.mute)
                    .child("SOURCES"),
            )
            .children(pages.map(|(place, page)| source(&row.id, place, page, palette)))
            .children(format::more_pages(&row.sources).map(|more| {
                div()
                    .typeset(Type::SMALL)
                    .text_color(palette.mute)
                    .child(more)
            })),
    )
}

/// One page: its title when there is one, how far it was read, and its
/// whole address, which is what the button opens.
fn source(id: &EntryId, place: usize, page: &Source, palette: Palette) -> Div {
    let color = match page.how {
        HowRead::FailedToOpen => palette.warn,
        _ => palette.mute,
    };
    let open = format::page_link(page).map(|url| {
        let url = url.to_owned();
        Button::new(SharedString::from(format!("{id}-source-{place}")))
            .label("Open")
            .accessibility_label(format!("Open {url} in the browser"))
            .ghost()
            .small()
            .on_click(move |_, _, cx| cx.open_url(&url))
    });
    h_flex()
        .items_start()
        .gap(space::S3)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .children(
                    format::page_title(page).map(|title| div().typeset(Type::SMALL).child(title)),
                )
                .child(
                    div()
                        .typeset(Type::META)
                        .text_color(palette.mute)
                        .child(make_safe(&page.url)),
                ),
        )
        .child(
            div()
                .flex_none()
                .typeset(Type::META)
                .text_color(color)
                .child(page.how.label()),
        )
        .children(open)
}

/// What an answer is made of: the text, the calls, and what the person
/// said meanwhile.
struct Pieces<'a> {
    id: &'a EntryId,
    turn: usize,
    text: &'a str,
    tools: &'a [ToolCall],
    for_agents: &'a [ToolCall],
    said: &'a [Said],
    /// Whether it is still arriving.
    streaming: bool,
}

/// Draws the parts of an answer in order.
///
/// The row's id names the first text view, so the view an answer streamed
/// into is the one that shows it once it has finished: nothing is drawn
/// twice and nothing that was shown changes. Only the last piece of text of
/// an answer that is still arriving fades in.
impl Pieces<'_> {
    fn drawn(&self, tooling: &Tooling, palette: Palette) -> Vec<AnyElement> {
        let id = self.id;
        let parts = calls::parts(self.text, self.tools, self.for_agents, self.said);
        let last = parts.len().saturating_sub(1);
        let mut pieces = 0_usize;
        parts
            .into_iter()
            .enumerate()
            .filter_map(|(place, part)| match part {
                Part::Text(piece) => {
                    let name = if pieces == 0 {
                        id.to_string()
                    } else {
                        format!("{id}-text-{pieces}")
                    };
                    pieces += 1;
                    Some(
                        div()
                            .pl(size::INDENT)
                            .typeset(Type::BODY)
                            .child(
                                text(
                                    name,
                                    plain_math::plain(piece).into_owned(),
                                    self.streaming && place == last,
                                    palette,
                                )
                                .image_source(pictures::source(tooling.albums.get(id))),
                            )
                            .into_any_element(),
                    )
                }
                Part::Call(index) => self.tools.get(index).map(|tool| {
                    let key = calls::key(id, index);
                    calls::call(key, Some(self.turn), tool, tooling, palette)
                }),
                Part::ForAgent(index) => self.for_agents.get(index).map(|tool| {
                    let key = calls::agents_key(id, index);
                    calls::call(key, Some(self.turn), tool, tooling, palette)
                }),
                Part::Said(index) => self.said.get(index).map(|said| {
                    let key = calls::skill_key(id, Some(index));
                    let skill = said.skill.as_ref();
                    let skill = skills::beside(skill, key, self.turn, tooling, palette);
                    meanwhile(said, palette).children(skill).into_any_element()
                }),
            })
            .collect()
    }
}

/// What the person said while the model worked, and what is known of its
/// pictures. It looks like a question, for that is how the model reads it.
fn meanwhile(said: &Said, palette: Palette) -> Div {
    v_flex()
        .gap(space::S4)
        .children(question(&said.text, palette))
        .children(mentions::beside(&said.attached, palette))
}

/// Formatted text that can be selected and copied. It shows no pictures:
/// an answer brings its own.
pub(super) fn text(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    streaming: bool,
    palette: Palette,
) -> TextView {
    let inline_code = HighlightStyle {
        color: Some(palette.ink),
        background_color: Some(gpui_kit::transparent_black()),
        ..HighlightStyle::default()
    };
    // The language and the button that copies stand over the code, not on it.
    let code_block = StyleRefinement::default().pt(size::CODE_HEAD);
    TextView::markdown(id.into(), text.into())
        .style(
            TextViewStyle::default()
                .inline_code(inline_code)
                .code_block(code_block),
        )
        .image_source(pictures::none)
        .selectable(true)
        .stream_fade(streaming)
        .code_block_actions(move |block, _, _| {
            let code = block.code();
            h_flex()
                .gap(space::S3)
                // Else the button's label is in the letters of the code.
                .typeset(Type::UI)
                // The library leaves the language out where a block has
                // something else in its corner.
                .children(
                    block
                        .lang()
                        .filter(|language| !language.is_empty())
                        .map(|language| {
                            div()
                                .typeset(Type::SMALL)
                                .text_color(palette.mute)
                                .child(language)
                        }),
                )
                .child(
                    CopyButton::new("copy-code", "Copy", move || code.to_string())
                        .spoken("Copy this code")
                        .quiet(),
                )
        })
}

/// A square that says how something ended: filled when it ran to its end,
/// outlined when it did not. The shape carries the meaning, not only the
/// color.
pub(super) fn mark(color: Hsla, filled: bool) -> Div {
    let mark = div().size(size::MARK).flex_none();
    if filled {
        mark.bg(color)
    } else {
        mark.border_1().border_color(color)
    }
}

/// Who gave an answer, for the line under it. A chat can move between agents
/// and models, so each answer names its own.
fn who_answered(row: &Row) -> Option<String> {
    let agent = row.agent.as_deref();
    format::who_answered(agent, &row.asked_of, row.stand_in.as_deref())
}

/// What a finished turn took, as one line of Markdown. Code spans are drawn
/// in the ink color, which is how the record's id stands out.
fn receipt_line(row: &Row) -> Option<String> {
    match (&row.ending, &row.receipt) {
        (Ending::Complete, Some(receipt)) => Some(
            format::tool_count(&row.tools)
                .into_iter()
                .chain(who_answered(row))
                .chain([
                    format::receipt(receipt),
                    format!("turn `{}`", format::id_tail(&receipt.turn)),
                ])
                .collect::<Vec<_>>()
                .join(" · "),
        ),
        (Ending::Complete, None) => None,
        (Ending::Stopped, _) => Some(broke_off(
            row,
            &format!("stopped by you · {}", what_is_kept(row)),
        )),
        (Ending::Left, _) => Some(broke_off(
            row,
            &format!("the chat was closed · {}", what_is_kept(row)),
        )),
        (Ending::CutOff, _) => Some(broke_off(
            row,
            "cut off when the app ended · its last words may be missing",
        )),
        (Ending::Failed(reason), _) => Some(broke_off(
            row,
            &format!("failed · {}", format::plain(reason)),
        )),
        (Ending::Unanswered, _) => Some("no answer on record for this turn".to_owned()),
    }
}

/// What is left of a turn that was ended before its time.
fn what_is_kept(row: &Row) -> &'static str {
    let has_come = !row.text.trim().is_empty() || !row.tools.is_empty();
    if has_come || !row.for_agents.is_empty() {
        "what had arrived is kept"
    } else {
        "nothing had arrived yet"
    }
}

/// How a turn ended that did not run to its end, and what is known of what
/// it took. Nobody reports what the request used that broke off, so its
/// tokens are the least it can have been.
///
/// What it took stands in a paragraph of its own under a `reason`, which can
/// be long and is what the person has to read.
fn broke_off(row: &Row, how: &str) -> String {
    let after = row.elapsed.filter(|took| *took >= WORTH_SAYING);
    let after = after.map(|elapsed| format!("after {}", format::took(elapsed)));
    let turn = row.turn.as_ref();
    let took: Vec<String> = after
        .into_iter()
        .chain(format::tool_count(&row.tools))
        .chain(who_answered(row))
        .chain(row.receipt.as_ref().map(|receipt| {
            // One that was saved before the library said so itself is a
            // least all the same.
            format::used(&Receipt {
                incomplete: true,
                ..receipt.clone()
            })
        }))
        .chain(turn.map(|turn| format!("turn `{}`", format::id_tail(&turn.to_string()))))
        .collect();
    let took = (!took.is_empty()).then(|| took.join(" · "));
    let between = match row.ending {
        Ending::Failed(_) => "\n\n",
        _ => " · ",
    };
    [Some(how.to_owned()), took]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(between)
}

/// What stands under a turn that failed before anything was sent.
const SENT_NOTHING: &str = "Nothing was sent to the model, so this cost nothing.";

/// What stands under an answer that the token limit ended.
pub const TRUNCATED: &str = "This answer is not complete. It reached the limit on how much the \
                             model may write, which is max_tokens in the setup.";

/// Less time than this would read "0.0s".
const WORTH_SAYING: Duration = Duration::from_millis(100);

/// The button that copies an answer as the model wrote it, in Markdown, or
/// what had arrived of one. `None` where the model wrote nothing.
fn copy(row: &Row, turn: usize) -> Option<CopyButton> {
    let text = Arc::clone(&row.text);
    (!text.trim().is_empty()).then(|| {
        CopyButton::new(format!("copy-{}", row.id), "Copy", move || {
            text.trim().to_owned()
        })
        .spoken(format!("Copy the answer: turn {turn}"))
        .tip("Copies the answer as Markdown")
        .quiet()
    })
}

/// What a finished turn took, between two dashed rules, with the button that
/// copies the answer at its end. The line is a text view, so it can be
/// selected and copied like the answer above it. An answer that nothing is
/// known of has the button alone.
fn receipt(row: &Row, turn: usize, palette: Palette) -> Option<Div> {
    let copy = copy(row, turn);
    let Some(line) = receipt_line(row) else {
        return copy.map(|copy| h_flex().pl(size::INDENT).justify_end().child(copy));
    };
    let (mark, color) = match row.ending {
        Ending::Complete => (mark(palette.ok, true), palette.mute),
        Ending::Stopped | Ending::Left | Ending::CutOff | Ending::Unanswered => {
            (mark(palette.warn, false), palette.mute)
        }
        Ending::Failed(_) => (mark(palette.bad, false), palette.bad),
    };
    Some(
        h_flex()
            .ml(size::INDENT)
            .py(space::S3)
            .gap(space::S3)
            .items_center()
            .border_t_1()
            .border_b_1()
            .border_dashed()
            .border_color(palette.bar)
            .typeset(Type::META)
            .text_color(color)
            .child(mark)
            .child(div().flex_1().min_w_0().child(text(
                format!("receipt-{}", row.id),
                line,
                false,
                palette,
            )))
            .children(copy.map(|copy| div().flex_none().typeset(Type::UI).child(copy))),
    )
}

/// The margin beside a turn. While the turn is in flight it names the step,
/// how long it has run and how to stop it, so working never looks like stuck.
fn margin(answer: &Answer, of_a_task: bool, palette: Palette) -> Div {
    let column = v_flex()
        .w(size::MARGIN)
        .flex_none()
        .pl(space::S6)
        .pt(space::S7)
        .gap(space::S2);
    match answer {
        Answer::Live(live) => column.children(note(live, of_a_task, palette)),
        Answer::Running(running) => column.children(running_note(running, palette)),
        Answer::Settled(_) | Answer::Missing | Answer::Ran(_) => column,
    }
}

fn running_note(running: &RunningView, palette: Palette) -> [Div; 2] {
    let (color, advice) = if running.stopping {
        (palette.warn, "Waiting for it to end.")
    } else {
        (palette.ink, "Esc stops the command.")
    };
    [
        div().typeset(Type::LABEL).text_color(color).child(format!(
            "{} · {}",
            turns::running_label(running).to_uppercase(),
            format::clock(running.elapsed)
        )),
        div().typeset(Type::SMALL).child(advice),
    ]
}

fn note(live: &LiveView, of_a_task: bool, palette: Palette) -> [Div; 2] {
    let (color, advice) = match live.step {
        Step::Stopping => (palette.warn, format::stopping(live)),
        Step::Asking => (palette.warn, "Nothing goes on until you answer.".to_owned()),
        Step::Sending | Step::Thinking | Step::Answering | Step::WaitingForRoom | Step::Working => {
            let advice = if of_a_task {
                "You can go back to the project meanwhile."
            } else {
                "Esc stops the turn."
            };
            (palette.ink, advice.to_owned())
        }
    };
    // For what is said where the answer goes, in windows of any width.
    let step = match live.step {
        Step::WaitingForRoom => "Waiting",
        step => step.label(),
    };
    [
        div().typeset(Type::LABEL).text_color(color).child(format!(
            "{} · {}",
            step.to_uppercase(),
            format::clock(live.elapsed)
        )),
        div().typeset(Type::SMALL).child(advice),
    ]
}

#[cfg(test)]
mod tests {
    use acton_ai::session::note::{Agents, AnsweredBy, Bill, Sent};
    use acton_ai::types::TurnId;
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::chat::Role;

    fn answer(ending: Ending, receipt: Option<Receipt>) -> Row {
        Row {
            ending,
            receipt,
            ..Row::complete(Role::Assistant, "An answer.")
        }
    }

    #[test]
    fn a_finished_turn_shows_what_it_took_and_its_record() {
        let mut row = answer(
            Ending::Complete,
            Some(Receipt {
                elapsed: Duration::from_secs(38),
                input_tokens: 14_210,
                cached_tokens: 0,
                output_tokens: 1_932,
                incomplete: false,
                turn: Arc::from("turn_01h455vb4pex5vsknk084sn02q"),
                cap: None,
                bill: Bill::default(),
                agents: Agents::default(),
            }),
        );
        row.asked_of = Arc::from("qwen3:8b");

        assert_eq!(
            receipt_line(&row).as_deref(),
            Some("qwen3:8b · 38s · 14,210 in, 1,932 out · turn `…4sn02q`")
        );
    }

    #[test]
    fn a_turn_that_used_tools_counts_them_first() {
        use crate::chat::{Consent, Progress, ToolCall};
        let call = |consent| ToolCall {
            call: Arc::from("call"),
            name: Arc::from("bash"),
            arguments: Arc::new(serde_json::Value::Null),
            at: 0,
            consent,
            progress: Progress::Unfinished,
            shortened: crate::chat::Shortened::default(),
            fact: None,
            agent: None,
        };
        let row = Row {
            tools: [
                call(Consent::NotAsked),
                call(Consent::Allowed),
                call(Consent::Declined { words: None }),
            ]
            .into(),
            ..answer(
                Ending::Complete,
                Some(Receipt {
                    elapsed: Duration::from_secs(38),
                    input_tokens: 14_210,
                    cached_tokens: 0,
                    output_tokens: 1_932,
                    incomplete: false,
                    turn: Arc::from("turn_01h455vb4pex5vsknk084sn02q"),
                    cap: None,
                    bill: Bill::default(),
                    agents: Agents::default(),
                }),
            )
        };

        assert_eq!(
            receipt_line(&row).as_deref(),
            Some("3 tool calls, 1 you approved · 38s · 14,210 in, 1,932 out · turn `…4sn02q`")
        );
    }

    #[test]
    fn an_answer_restored_without_a_receipt_shows_none() {
        assert_eq!(receipt_line(&answer(Ending::Complete, None)), None);
    }

    #[test]
    fn a_stopped_turn_says_who_stopped_it() {
        assert_eq!(
            receipt_line(&answer(Ending::Unanswered, None)).as_deref(),
            Some("no answer on record for this turn")
        );
        let line = receipt_line(&answer(Ending::Stopped, None));

        assert_eq!(
            line.as_deref(),
            Some("stopped by you · what had arrived is kept")
        );
        let line = receipt_line(&answer(Ending::Left, None));

        assert_eq!(
            line.as_deref(),
            Some("the chat was closed · what had arrived is kept")
        );
        for (ending, says) in [
            (Ending::Stopped, "stopped by you · nothing had arrived yet"),
            (
                Ending::Left,
                "the chat was closed · nothing had arrived yet",
            ),
        ] {
            let nothing_came = Row {
                text: Arc::from(""),
                ..answer(ending, None)
            };
            assert_eq!(receipt_line(&nothing_came).as_deref(), Some(says));
        }
        let line = receipt_line(&answer(Ending::CutOff, None));

        assert_eq!(
            line.as_deref(),
            Some("cut off when the app ended · its last words may be missing")
        );
    }

    #[test]
    fn a_turn_that_broke_off_says_what_is_known_of_what_it_took() {
        let turn = TurnId::new();
        let tail = format::id_tail(&turn.to_string());
        let row = |ending, elapsed| Row {
            asked_of: Arc::from("qwen3:8b"),
            elapsed,
            turn: Some(turn.clone()),
            ..answer(ending, None)
        };
        let after = Some(Duration::from_secs(38));

        assert_eq!(
            receipt_line(&row(Ending::Stopped, after)),
            Some(format!(
                "stopped by you · what had arrived is kept · after 38s · qwen3:8b · turn `{tail}`"
            ))
        );
        assert_eq!(
            receipt_line(&row(Ending::Failed(Arc::from("no route")), after)),
            Some(format!(
                "failed · no route\n\nafter 38s · qwen3:8b · turn `{tail}`"
            ))
        );
        // The library has figures for what was reported before the stop.
        let mut stopped = row(Ending::Stopped, after);
        stopped.receipt = Some(Receipt {
            elapsed: Duration::from_secs(38),
            input_tokens: 1_200,
            output_tokens: 34,
            cached_tokens: 0,
            incomplete: false,
            turn: Arc::from(turn.to_string()),
            cap: None,
            bill: Bill::default(),
            agents: Agents::default(),
        });
        let line = receipt_line(&stopped).expect("it broke off");
        assert!(line.contains("· at least 1,200 in, 34 out ·"), "{line}");
        // And says when there are none.
        if let Some(receipt) = &mut stopped.receipt {
            (receipt.input_tokens, receipt.output_tokens) = (0, 0);
        }
        let line = receipt_line(&stopped).expect("it broke off");
        assert!(line.contains("· qwen3:8b · tokens not known ·"), "{line}");
        // Too short to be a figure.
        let at_once = Some(Duration::from_millis(40));
        assert_eq!(
            receipt_line(&row(Ending::Failed(Arc::from("no route")), at_once)),
            Some(format!("failed · no route\n\nqwen3:8b · turn `{tail}`"))
        );
        // One of a chat that was opened again.
        assert_eq!(
            receipt_line(&row(Ending::CutOff, None)),
            Some(format!(
                "cut off when the app ended · its last words may be missing · qwen3:8b · \
                 turn `{tail}`"
            ))
        );
    }

    #[test]
    fn an_answer_of_a_stand_in_says_so_however_it_ended() {
        let by = AnsweredBy::new("backup", "small", Sent::Here);
        let row = |ending| Row {
            asked_of: Arc::from("large"),
            stand_in: Some(Arc::new(by.clone())),
            ..answer(ending, None)
        };
        assert_eq!(
            receipt_line(&row(Ending::Stopped)).as_deref(),
            Some("stopped by you · what had arrived is kept · small instead of large")
        );
        let whole = Row {
            receipt: Some(Receipt {
                elapsed: Duration::from_secs(2),
                input_tokens: 20,
                output_tokens: 7,
                cached_tokens: 0,
                incomplete: false,
                turn: Arc::default(),
                cap: None,
                bill: Bill::default(),
                agents: Agents::default(),
            }),
            ..row(Ending::Complete)
        };
        let line = receipt_line(&whole).expect("it is whole");
        assert!(line.starts_with("small instead of large · 2.0s"), "{line}");
    }

    #[test]
    fn a_failure_is_shown_as_it_was_reported() {
        let row = answer(Ending::Failed(Arc::from("no route to `host`")), None);

        assert_eq!(
            receipt_line(&row).as_deref(),
            Some("failed · no route to \\`host\\`")
        );
    }

    #[test]
    fn only_a_wide_window_has_the_margin_column() {
        assert!(has_margin(px(1200.0)));
        assert!(!has_margin(px(960.0)));
    }
}
