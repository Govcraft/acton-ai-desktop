//! Running the turn at hand in two ways, drawn beside each other: as it was
//! asked, and as the chat is set now.

use std::fmt;

use acton_ai::again::follow::Batch;
use acton_ai::again::{Compared as Beside, PromptChange, PromptFrom, Run, RunPlan, RunSet};
use acton_ai::approval::{Change, ChangeKind, ChangeRow, Extent, Limits};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, div};

use super::super::calls::{change_box, change_heading, change_row, label};
use super::super::sent;
use super::{CheckPage, beside_words as words, run_words, said};
use crate::checks::compared::{Compared, Side};
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// How many lines that stay are shown on each side of one that changed.
const AROUND: usize = 3;

/// A part of the prompt whose change is open, line by line.
pub(super) struct Reading {
    of: PromptChange,
    lines: Change,
}

// The lines are the prompt, which is not for a log.
impl fmt::Debug for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Reading");
        shown.field("of", &self.of).finish_non_exhaustive()
    }
}

impl Reading {
    /// Compares the two texts. It is done once, as the change is opened.
    fn new(of: &PromptChange) -> Self {
        Self {
            of: of.clone(),
            lines: Change::between(&of.from, &of.to, Extent::Whole, &Limits::default()),
        }
    }
}

/// One line of what is shown of a change.
#[derive(Debug, PartialEq, Eq)]
enum Shown<'a> {
    Row(&'a ChangeRow),
    /// So many lines that are the same in both texts and near no change.
    Same(usize),
}

/// The lines that changed, each with the few around it that say where it is.
fn near(rows: &[ChangeRow]) -> Vec<Shown<'_>> {
    let mut shown = Vec::new();
    let mut at = 0;
    for run in rows.chunk_by(|one, next| one.kind == next.kind) {
        let before = if at == 0 { 0 } else { AROUND };
        at += run.len();
        let after = if at == rows.len() { 0 } else { AROUND };
        let same = run.len().saturating_sub(before + after);
        // One line takes no more room than the words that would stand for it.
        if run.iter().any(|row| row.kind != ChangeKind::Kept) || same < 2 {
            shown.extend(run.iter().map(Shown::Row));
            continue;
        }
        shown.extend(run[..before].iter().map(Shown::Row));
        shown.push(Shown::Same(same));
        shown.extend(run[run.len() - after..].iter().map(Shown::Row));
    }
    shown
}

/// What stands under the names of the two ways.
fn columns(recorded: Div, now: Div, palette: Palette) -> Div {
    let column = |set: RunSet, body: Div| {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(space::S2)
            .child(label(words::way(set), palette))
            .child(body)
    };
    h_flex()
        .items_start()
        .gap(space::S5)
        .child(column(RunSet::Recorded, recorded))
        .child(column(RunSet::Now, now))
}

fn line(said: impl Into<SharedString>) -> Div {
    div().typeset(Type::UI).child(said.into())
}

impl CheckPage {
    /// Whom each way asks and what that costs, and what they are sent
    /// differently.
    pub(super) fn both_ways(
        &self,
        plan: &RunPlan,
        beside: &Beside,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let quiet = |said: String| sent::quiet(said, palette);
        let recorded = v_flex()
            .gap(space::S2)
            .child(line(run_words::asks(plan)))
            .child(quiet(run_words::cost(plan)));
        let now = v_flex()
            .gap(space::S2)
            .child(line(words::asks(plan, beside)))
            .child(quiet(words::cost(plan, beside)));
        let differs = beside.differs.iter().map(|difference| {
            let change = words::texts(difference);
            // Another plan can have the same part with other texts.
            let open = self.asked.reads.as_ref();
            let open = open.filter(|open| change == Some(&open.of));
            v_flex()
                .gap(space::S3)
                .child(
                    h_flex()
                        .gap(space::S3)
                        .child(
                            line(format!("· {}", words::difference(difference)))
                                .flex_1()
                                .min_w_0(),
                        )
                        .children(change.map(|change| read(change, open.is_some(), cx))),
                )
                .children(open.map(|open| lines(&open.lines, palette)))
        });
        v_flex()
            .gap(space::S4)
            .child(columns(recorded, now, palette))
            .children(run_words::in_all(plan).map(quiet))
            .children(words::together(plan, beside).map(line))
            .children(words::takes_longer(beside).map(|longer| said(longer, palette.warn)))
            .child(
                v_flex()
                    .gap(space::S2)
                    .child(label("WHAT DIFFERS", palette))
                    .children(differs),
            )
    }
}

/// The button that shows how a part of the prompt changed.
fn read(change: &PromptChange, open: bool, cx: &Context<CheckPage>) -> Button {
    let id = match change.part {
        PromptFrom::Prompt => "runs-prompt",
        PromptFrom::Instructions => "runs-instructions",
        PromptFrom::Memory => "runs-facts",
        _ => "runs-part",
    };
    let change = change.clone();
    Button::new(id)
        .label(if open { "Hide" } else { "Show the change" })
        .ghost()
        .xsmall()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.asked.reads = (!open).then(|| Reading::new(&change));
            cx.notify();
        }))
}

/// What goes from a part of the prompt and what comes.
fn lines(change: &Change, palette: Palette) -> Div {
    let rows = near(&change.rows).into_iter().map(|shown| match shown {
        Shown::Row(row) => change_row(row, palette),
        Shown::Same(many) => div()
            .px(space::S3)
            .text_color(palette.mute)
            .child(format!("· {many} lines that are the same")),
    });
    v_flex()
        .gap(space::S1)
        .child(change_heading(change, palette))
        .child(
            div()
                .id("runs-change")
                .max_h(size::ANSWER)
                .overflow_y_scroll()
                .child(change_box(rows, palette)),
        )
}

/// What each way came to, and how far that is apart.
pub(super) fn sums(batch: &Batch, compared: &Compared, palette: Palette) -> Div {
    let quiet = |said: String| sent::quiet(said, palette);
    let has_checks = batch.plan.expect.is_some();
    let column = |set: RunSet, side: &Side| {
        let of_set: Vec<&Run> = batch.runs.iter().filter(|run| run.set == set).collect();
        let priced_by = batch.plan.compared.as_ref().filter(|_| set == RunSet::Now);
        v_flex()
            .gap(space::S2)
            .child(
                div()
                    .id(match set {
                        RunSet::Now => "runs-side-now",
                        _ => "runs-side-then",
                    })
                    .typeset(Type::UI_STRONG)
                    .child(SharedString::from(words::side(side, &of_set))),
            )
            .children(
                [
                    run_words::cut_off(&side.tally, has_checks.then_some(false)),
                    run_words::left_aside(&side.tally),
                    run_words::took(&side.tally, &batch.plan, priced_by),
                ]
                .into_iter()
                .flatten()
                .map(quiet),
            )
    };
    v_flex()
        .gap(space::S4)
        .children(compared.change.as_ref().map(words::apart).map(quiet))
        .child(columns(
            column(RunSet::Recorded, &compared.recorded),
            column(RunSet::Now, &compared.now),
            palette,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is shown of the change from `old` to `new`: the lines with a
    /// sign before them, and in one word how many are left out.
    fn told(old: &str, new: &str) -> Vec<String> {
        let change = Change::between(old, new, Extent::Whole, &Limits::default());
        near(&change.rows)
            .iter()
            .map(|shown| match shown {
                Shown::Same(many) => format!("({many})"),
                Shown::Row(row) => match row.kind {
                    ChangeKind::Added => format!("+{}", row.text),
                    ChangeKind::Removed => format!("-{}", row.text),
                    _ => row.text.clone(),
                },
            })
            .collect()
    }

    #[test]
    fn a_change_is_shown_with_the_few_lines_around_it() {
        let old: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        let new = old.replace("line 10\n", "line ten\n");
        assert_eq!(
            told(&old, &new),
            [
                "(6)",
                "line 7",
                "line 8",
                "line 9",
                "-line 10",
                "+line ten",
                "line 11",
                "line 12",
                "line 13",
                "(7)",
            ]
        );
    }

    #[test]
    fn a_single_line_is_not_left_out() {
        let old = "a\nb\nc\nd\ne\n";
        assert_eq!(
            told(old, "a\nb\nc\nd\n!\n"),
            ["a", "b", "c", "d", "-e", "+!"]
        );
    }

    #[test]
    fn a_part_that_was_not_sent_before_is_all_new() {
        assert_eq!(
            told("", "Use tabs.\nBe brief.\n"),
            ["+Use tabs.", "+Be brief."]
        );
        assert_eq!(told("Use tabs.\n", ""), ["-Use tabs."]);
    }
}
