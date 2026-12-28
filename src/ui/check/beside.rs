//! Running the turn at hand in two ways, drawn beside each other: as it was
//! asked, and as the chat is set now.

use std::fmt;

use acton_ai::again::follow::Batch;
use acton_ai::again::{
    Compared, PassRate, PromptChange, PromptFrom, Run, RunPlan, RunSet, RunsFinished,
};
use acton_ai::approval::{Change, ChangePart, Extent, Limits};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, div};

use super::super::calls::{change_box, change_heading, change_row, label};
use super::super::sent;
use super::{CheckPage, beside_words as words, run_words, said};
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
        beside: &Compared,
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
    let rows = change
        .folded(AROUND)
        .into_iter()
        .filter_map(|part| match part {
            ChangePart::Row(row) => Some(change_row(row, palette)),
            ChangePart::Same(many) => Some(
                div()
                    .px(space::S3)
                    .text_color(palette.mute)
                    .child(format!("· {many} lines that are the same")),
            ),
            _ => None,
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
pub(super) fn sums(batch: &Batch, over: &RunsFinished, palette: Palette) -> Div {
    let quiet = |said: String| sent::quiet(said, palette);
    let has_checks = batch.plan.expect.is_some();
    let column = |set: RunSet, rate: Option<PassRate>| {
        let tally = over.tally_in(set);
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
                    .child(SharedString::from(words::side(
                        rate,
                        tally.answered,
                        &of_set,
                    ))),
            )
            .children(
                [
                    run_words::cut_off(&tally, has_checks),
                    run_words::left_aside(&tally),
                    run_words::took(&tally, &batch.plan, priced_by),
                ]
                .into_iter()
                .flatten()
                .map(quiet),
            )
    };
    v_flex()
        .gap(space::S4)
        .children(over.change.as_ref().map(words::apart).map(quiet))
        .child(columns(
            column(RunSet::Recorded, over.rate),
            column(RunSet::Now, over.rate_now),
            palette,
        ))
}
