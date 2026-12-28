//! Running the turn at hand in two ways, drawn beside each other: as it was
//! asked, and as the chat is set now.

use acton_ai::again::follow::Batch;
use acton_ai::again::{Compared as Beside, PromptChange, PromptFrom, Run, RunPlan, RunSet};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, div};

use super::super::calls::{block, label};
use super::super::sent;
use super::{CheckPage, beside_words as words, run_words, said};
use crate::checks::compared::{Compared, Side};
use crate::theme::{Palette, Type, Typeset as _, size, space};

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
            let open = change.filter(|change| self.asked.reads == Some(change.part));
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
                        .children(change.map(|change| read(change.part, open.is_some(), cx))),
                )
                .children(open.map(|change| texts(change, palette)))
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

/// The button that shows both texts of a part of the prompt.
fn read(part: PromptFrom, open: bool, cx: &Context<CheckPage>) -> Button {
    let id = match part {
        PromptFrom::Prompt => "runs-prompt",
        PromptFrom::Instructions => "runs-instructions",
        PromptFrom::Memory => "runs-facts",
        _ => "runs-part",
    };
    Button::new(id)
        .label(if open { "Hide" } else { "Read both" })
        .ghost()
        .xsmall()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.asked.reads = (!open).then_some(part);
            cx.notify();
        }))
}

/// Both texts of a part of the prompt.
fn texts(change: &PromptChange, palette: Palette) -> Div {
    let text = |id: &'static str, text: &str| {
        let text = text.trim();
        if text.is_empty() {
            return div().child(sent::quiet("Nothing was sent of it.", palette));
        }
        div().child(
            div()
                .id(id)
                .max_h(size::ANSWER)
                .overflow_y_scroll()
                .child(block(format!("{id}-text"), text)),
        )
    };
    columns(
        text("runs-text-then", &change.from),
        text("runs-text-now", &change.to),
        palette,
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
