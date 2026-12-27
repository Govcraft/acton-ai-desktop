//! Running the turn at hand again: what that would do, the runs as they
//! come in, and what they say together.
//!
//! Finding out what the runs would do and starting them are two buttons,
//! because the second one can spend money.

use acton_ai::again::{MOST_RUNS, RunEnding, RunPlan, USUAL_RUNS};
use acton_ai::case::{CheckFailure, Observed};
use acton_ai::types::BatchId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClipboardItem, Context, Div, Hsla, SharedString, div};

use super::super::calls::block;
use super::super::{chrome, sent};
use super::{CheckPage, run_words as words, said};
use crate::bridge::Intents;
use crate::chat::{Batch, Checking, Intent, Planning, Stage, Which, fits};
use crate::checks::Turn;
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// What the person set about the runs, and what they look at.
#[derive(Debug)]
pub(super) struct Asked {
    /// How often the turn is to be run.
    times: usize,
    /// The run that is open under its row.
    open: Option<(BatchId, usize)>,
    /// Whether the turn's own answer stands there in its place.
    shows_the_turn: bool,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            times: USUAL_RUNS,
            open: None,
            shows_the_turn: false,
        }
    }
}

impl Asked {
    /// One more run, or one less.
    fn count(&mut self, more: bool) {
        self.times = stepped(self.times, more);
    }

    fn is_open(&self, batch: &Batch, number: usize) -> bool {
        self.open.as_ref() == Some(&(batch.plan.batch.clone(), number))
    }

    /// Opens a run, or closes it when it is the one that is open.
    fn turn_to(&mut self, batch: &BatchId, number: usize) {
        let run = Some((batch.clone(), number));
        self.open = if self.open == run { None } else { run };
        self.shows_the_turn = false;
    }
}

fn stepped(times: usize, more: bool) -> usize {
    let times = if more {
        times.saturating_add(1)
    } else {
        times.saturating_sub(1)
    };
    times.clamp(1, MOST_RUNS)
}

impl CheckPage {
    /// How often, held to what, and what that would do.
    pub(super) fn run_it_again(
        &self,
        checking: &Checking,
        turn: &Turn,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let running = &checking.running;
        let out = running.out();
        let starts = matches!(running.planning, Planning::Starting(_));
        let asks = running.planning == Planning::Asked;
        let held_to = words::held_to(&self.judged);
        let can = out.is_none() && !starts && !asks && held_to.is_some();
        let step = |id: &'static str, label: &'static str, says: &'static str, more: bool| {
            Button::new(id)
                .label(label)
                .accessibility_label(says)
                .outline()
                .xsmall()
                .disabled(stepped(self.asked.times, more) == self.asked.times)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.asked.count(more);
                    cx.notify();
                }))
        };
        let look = Button::new("runs-plan")
            .label("See what it would do")
            .outline()
            .xsmall()
            .disabled(!can)
            .on_click(cx.listener(|this, _, _, _| this.plan_runs()));
        let row = h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(step("runs-fewer", "−", "One run less", false))
            .child(
                div()
                    .id("runs-times")
                    .typeset(Type::UI_STRONG)
                    .child(SharedString::from(words::runs(self.asked.times))),
            )
            .child(step("runs-more", "+", "One run more", true))
            .child(look)
            .child(sent::quiet("This starts nothing yet.", palette));
        let held_to = held_to.map_or_else(
            || {
                said(
                    "A line above is no check yet. Put that right or remove it first.",
                    palette.warn,
                )
            },
            |held_to| sent::quiet(held_to, palette),
        );
        let elsewhere = out
            .filter(|batch| batch.plan.turn != turn.id)
            .map(|batch| elsewhere(batch, &self.intents, palette));
        let expect = self.judged.expect.as_ref();
        let planned = match &running.planning {
            Planning::No => None,
            Planning::Asked => Some(sent::quiet(
                "Looking at what the runs would do. A model is not asked.",
                palette,
            )),
            Planning::Starting(_) => Some(sent::quiet("Starting the runs.", palette)),
            Planning::None(why) => Some(said(words::not_planned(why), palette.warn)),
            Planning::There(plan) if fits(plan, self.asked.times, expect) => {
                Some(self.plan(plan, palette))
            }
            Planning::There(_) => Some(sent::quiet(
                "The number of runs or the checks changed since you looked. Look again to see \
                 what it would do now.",
                palette,
            )),
        };
        sent::section(
            "RUN IT AGAIN",
            v_flex()
                .gap(space::S4)
                .child(sent::quiet(words::ABOUT, palette))
                .child(row)
                .child(held_to)
                .children(elsewhere)
                .children(planned),
            palette,
        )
    }

    fn plan_runs(&self) {
        self.intents.send(Intent::PlanRuns {
            times: self.asked.times,
            expect: self.judged.expect.clone().map(Box::new),
        });
    }

    /// What the runs would do, what the person has to agree to, and the
    /// button that starts them.
    fn plan(&self, plan: &RunPlan, palette: Palette) -> Div {
        let line = |said: String| div().typeset(Type::UI).child(SharedString::from(said));
        let quiet = |said: String| sent::quiet(said, palette);
        let reasons = plan
            .needs_yes
            .iter()
            .map(|why| said(format!("· {}", words::reason(*why)), palette.warn));
        let asks = (!plan.needs_yes.is_empty()).then(|| {
            v_flex()
                .gap(space::S1)
                .child(said("Starting them means you agree to this:", palette.warn))
                .children(reasons)
        });
        let start = {
            let intents = self.intents.clone();
            let batch = plan.batch.clone();
            // Exactly what is on the page, and nothing that is not.
            let agreed = plan.needs_yes.clone();
            Button::new("runs-start")
                .label(SharedString::from(words::start(plan)))
                .primary()
                .xsmall()
                .on_click(move |_, _, _| {
                    intents.send(Intent::StartRuns {
                        batch: batch.clone(),
                        agreed: agreed.clone(),
                    });
                })
        };
        v_flex()
            .gap(space::S3)
            .p(space::S4)
            .rounded(size::RADIUS)
            .border_1()
            .border_color(palette.line)
            .child(line(words::asks(plan)))
            .children(words::asked_before(plan).map(line))
            .child(line(words::cost(plan)))
            .children(words::left(plan).map(quiet))
            .child(quiet(words::tools(plan, chrome::home().as_deref())))
            .children(words::differs(plan).into_iter().map(quiet))
            .children(asks)
            .child(h_flex().child(start))
    }

    /// The runs of the turn, and what they come to.
    pub(super) fn came_out(
        &self,
        batch: &Batch,
        turn: &Turn,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let (headline, warns) = words::headline(batch);
        let color = if warns { palette.warn } else { palette.text };
        let stop = (batch.stage == Stage::Out).then(|| stop("runs-stop", &self.intents));
        let quiet = |said: String| sent::quiet(said, palette);
        let over = match &batch.stage {
            Stage::Over(over) => Some(over),
            _ => None,
        };
        let sums = over.into_iter().flat_map(|over| {
            [
                over.rate.as_ref().map(words::doubt),
                words::left_aside(&over.tally),
                words::took(&over.tally, &batch.plan),
                words::removed(over.removed),
            ]
        });
        let changed = batch.plan.expect != self.judged.expect;
        let changed = changed.then(|| {
            quiet("The checks above changed since. These runs keep what they were held to.".into())
        });
        let ends = batch
            .is_out()
            .then(|| quiet("You can go on with the chat. Leaving it stops the runs.".into()));
        let rows = batch.in_order();
        let rows = rows.into_iter().map(|run| {
            let open = self.asked.is_open(batch, run.number);
            v_flex()
                .gap(space::S3)
                .child(self.row(batch, run, open, palette, cx))
                .children(open.then(|| self.opened(run, turn, palette, cx)))
        });
        sent::section(
            "HOW THE RUNS WENT",
            v_flex()
                .gap(space::S4)
                .child(
                    h_flex()
                        .gap(space::S4)
                        .child(
                            div()
                                .id("runs-headline")
                                .typeset(Type::UI_STRONG)
                                .text_color(color)
                                .child(SharedString::from(headline)),
                        )
                        .children(stop),
                )
                .children(sums.flatten().map(quiet))
                .children(changed)
                .children(ends)
                .child(the_turn(batch, turn, palette))
                .children(rows),
            palette,
        )
    }

    /// A run: its number, how it went, and how its answer begins.
    fn row(
        &self,
        batch: &Batch,
        run: &acton_ai::again::Run,
        open: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let number = run.number;
        let name = format!("Run {number}");
        let of = batch.plan.batch.clone();
        let has_more = run.answer.is_some() || run.record.is_some();
        let look = has_more.then(|| {
            let (label, says) = if open {
                ("Hide", format!("Hide what run {number} answered"))
            } else {
                ("Show", format!("Show what run {number} answered"))
            };
            Button::new(("runs-open", number))
                .label(label)
                .accessibility_label(says)
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.asked.turn_to(&of, number);
                    cx.notify();
                }))
        });
        let color = match run.ending {
            RunEnding::Passed => palette.ok,
            RunEnding::Failed(_) | RunEnding::Broke { .. } => palette.warn,
            _ => palette.mute,
        };
        two_lines(
            &name,
            (words::ended(&run.ending), color),
            words::figures(run),
            look,
            words::beneath(&run.ending, run.answer.as_deref()),
            palette,
        )
    }

    /// The answer of a run, or the turn's own in its place.
    fn opened(
        &self,
        run: &acton_ai::again::Run,
        turn: &Turn,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let shows_the_turn = self.asked.shows_the_turn;
        let side = |id: &'static str, label: String, is_turn: bool| {
            let button = Button::new(id).label(SharedString::from(label)).xsmall();
            let button = if shows_the_turn == is_turn {
                button.primary()
            } else {
                button.outline()
            };
            button.on_click(cx.listener(move |this, _, _, cx| {
                this.asked.shows_the_turn = is_turn;
                cx.notify();
            }))
        };
        let answer = if shows_the_turn {
            Observed::of(&turn.record).answer
        } else {
            run.answer.as_deref().unwrap_or_default()
        };
        let which = if shows_the_turn { 0 } else { run.number };
        let body: AnyElement = if answer.trim().is_empty() {
            sent::quiet("There is no answer.", palette).into_any_element()
        } else {
            div()
                .id(("runs-answer", which))
                .max_h(size::ANSWER)
                .overflow_y_scroll()
                .child(block(format!("runs-answer-{which}"), answer.trim()))
                .into_any_element()
        };
        let called = (!shows_the_turn).then(|| words::called(run)).flatten();
        let misses = match &run.ending {
            RunEnding::Failed(failures) if !shows_the_turn && failures.len() > 1 => {
                failures.as_slice()
            }
            _ => &[],
        };
        let misses = misses
            .iter()
            .filter_map(|failure| words::missed(std::slice::from_ref(failure)))
            .map(|missed| said(missed, palette.warn));
        let record = run.record.as_ref().map(|record| {
            let path = record.to_string_lossy().into_owned();
            Button::new("runs-record")
                .label("Copy the path of its record")
                .outline()
                .xsmall()
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                })
        });
        v_flex()
            .gap(space::S3)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(side("runs-this", format!("Run {}", run.number), false))
                    .child(side("runs-turn", "This turn".to_owned(), true)),
            )
            .child(body)
            .children(misses)
            .children(called.map(|called| sent::quiet(called, palette)))
            .children(record.map(|record| h_flex().child(record)))
    }
}

/// The turn itself, as the first row. It is not one of the runs, so it is
/// not in their rate.
fn the_turn(batch: &Batch, turn: &Turn, palette: Palette) -> Div {
    let seen = Observed::of(&turn.record);
    let expect = batch.plan.expect.as_ref();
    let failures: Vec<CheckFailure> = expect.map_or_else(Vec::new, |expect| expect.failures(&seen));
    let color = match (expect, failures.is_empty()) {
        (None, _) => palette.mute,
        (Some(_), true) => palette.ok,
        (Some(_), false) => palette.warn,
    };
    two_lines(
        "This turn",
        (words::stood(expect, &failures), color),
        Some("not counted".to_owned()),
        None,
        words::missed(&failures).or_else(|| words::begins(seen.answer)),
        palette,
    )
}

fn two_lines(
    name: &str,
    (stands, color): (&'static str, Hsla),
    figures: Option<String>,
    button: Option<Button>,
    beneath: Option<String>,
    palette: Palette,
) -> Div {
    v_flex()
        .gap(space::S1)
        .pt(space::S3)
        .border_t_1()
        .border_color(palette.line)
        .child(
            h_flex()
                .gap(space::S4)
                .child(
                    div()
                        .flex_none()
                        .typeset(Type::UI_STRONG)
                        .child(SharedString::from(name.to_owned())),
                )
                .child(
                    div()
                        .flex_none()
                        .typeset(Type::META)
                        .text_color(color)
                        .child(stands),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .typeset(Type::META)
                        .text_color(palette.mute)
                        .children(figures.map(SharedString::from)),
                )
                .children(button),
        )
        .children(beneath.map(|beneath| sent::quiet(beneath, palette)))
}

/// That the runs of another turn are out. One batch is made at a time.
fn elsewhere(batch: &Batch, intents: &Intents, palette: Palette) -> Div {
    let turn = batch.plan.turn.clone();
    let show = {
        let intents = intents.clone();
        Button::new("runs-elsewhere")
            .label("Show that turn")
            .outline()
            .xsmall()
            .on_click(move |_, _, _| {
                let which = Which::Turn(turn.clone());
                intents.send(Intent::Check { which });
            })
    };
    let progress = words::progress(batch).unwrap_or_default();
    h_flex()
        .flex_wrap()
        .gap(space::S3)
        .child(sent::quiet(
            format!("Another turn is being run again: {progress} One turn is run at a time."),
            palette,
        ))
        .child(show)
}

fn stop(id: &'static str, intents: &Intents) -> Button {
    let intents = intents.clone();
    Button::new(id)
        .label("Stop")
        .accessibility_label("Stop the runs")
        .outline()
        .xsmall()
        .on_click(move |_, _, _| intents.send(Intent::StopRuns))
}

/// The button beside the line over the message box that stops the runs,
/// while there are any to stop.
pub(in crate::ui) fn stop_here(batch: &Batch, intents: &Intents) -> Option<Button> {
    (batch.stage == Stage::Out).then(|| stop("runs-stop-here", intents))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_of_runs_stays_within_what_the_engine_makes() {
        assert_eq!(stepped(USUAL_RUNS, true), USUAL_RUNS + 1);
        assert_eq!(stepped(USUAL_RUNS, false), USUAL_RUNS - 1);
        assert_eq!(stepped(1, false), 1);
        assert_eq!(stepped(MOST_RUNS, true), MOST_RUNS);
    }

    #[test]
    fn a_run_opens_and_closes_and_begins_with_its_own_answer() {
        let batch = BatchId::new();
        let mut asked = Asked::default();
        asked.turn_to(&batch, 2);
        assert_eq!(asked.open, Some((batch.clone(), 2)));
        asked.shows_the_turn = true;
        asked.turn_to(&batch, 1);
        assert_eq!(asked.open, Some((batch.clone(), 1)));
        assert!(!asked.shows_the_turn);
        asked.turn_to(&batch, 1);
        assert_eq!(asked.open, None);
    }
}
