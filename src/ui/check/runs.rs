//! Running the turn at hand again: what that would do, the runs as they
//! come in, and what they say together.
//!
//! Finding out what the runs would do and starting them are two buttons,
//! because the second one can spend money.

use acton_ai::again::follow::{Batch, Followed, Planning, Stage, fits};
use acton_ai::again::{MOST_RUNS, Run, RunEnding, RunPlan, RunSet, USUAL_RUNS};
use acton_ai::case::{CheckFailure, Observed};
use acton_ai::types::BatchId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClipboardItem, Context, Div, Hsla, SharedString, div};

use super::super::calls::{block, label};
use super::super::choice::one_of;
use super::super::{chrome, sent};
use super::{CheckPage, beside, beside_words, run_words as words, said};
use crate::bridge::Intents;
use crate::chat::{Checking, Intent, Which};
use crate::checks::Turn;
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// A run of a batch.
type Place = (BatchId, RunSet, usize);

/// What the person set about the runs, and what they look at.
#[derive(Debug)]
pub(super) struct Asked {
    /// How often the turn is to be run. Where two ways are compared, each
    /// of them.
    times: usize,
    /// Whether it is to be run as the chat is set now as well.
    compare: bool,
    /// The part of the prompt whose change is open.
    pub(super) reads: Option<super::beside::Reading>,
    /// The run that is open under its row.
    open: Option<Place>,
    /// Whether the turn's own answer stands there in its place.
    shows_the_turn: bool,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            times: USUAL_RUNS,
            compare: false,
            reads: None,
            open: None,
            shows_the_turn: false,
        }
    }
}

impl Asked {
    /// One more run, or one less.
    fn count(&mut self, more: bool) {
        self.times = self.stepped(more);
    }

    fn stepped(&self, more: bool) -> usize {
        stepped(self.times, more, most(self.compare))
    }

    /// Whether the turn is to be run both ways. The engine makes only so
    /// many runs in all, so there can be fewer of each.
    fn go_beside(&mut self, compare: bool) {
        self.compare = compare;
        self.times = self.times.min(most(compare));
    }

    fn is_open(&self, batch: &Batch, run: &Run) -> bool {
        self.open.as_ref() == Some(&(batch.plan.batch.clone(), run.set, run.number))
    }

    /// Opens a run, or closes it when it is the one that is open.
    fn turn_to(&mut self, run: Place) {
        let run = Some(run);
        self.open = if self.open == run { None } else { run };
        self.shows_the_turn = false;
    }
}

/// The most runs of one way.
const fn most(compare: bool) -> usize {
    if compare { MOST_RUNS / 2 } else { MOST_RUNS }
}

fn stepped(times: usize, more: bool, most: usize) -> usize {
    let times = if more {
        times.saturating_add(1)
    } else {
        times.saturating_sub(1)
    };
    times.clamp(1, most)
}

/// What the runs would do, as a part of the page that is brought into view.
const PLAN: &str = "plan";

/// What comes of the runs, likewise.
const RUNS: &str = "runs";

/// The part of the page that has something new because the person pressed a
/// button: what the runs would do, or the runs that just began. What was
/// there when the page first heard of it moves nothing.
pub(super) fn brought(before: Option<&Followed>, now: Option<&Followed>) -> Option<&'static str> {
    let (before, now) = (before?, now?);
    let planned = matches!(now.planning, Planning::There(_) | Planning::None(_));
    if now.out().is_some() && before.out().is_none() {
        Some(RUNS)
    } else if planned && before.planning != now.planning {
        Some(PLAN)
    } else {
        None
    }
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
                .disabled(self.asked.stepped(more) == self.asked.times)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.asked.count(more);
                    cx.notify();
                }))
        };
        let compare = self.asked.compare;
        let way = |id: &'static str, label: &'static str, beside: bool| {
            let button = Button::new(id).label(label).xsmall();
            one_of(button, compare == beside, palette).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.asked.go_beside(beside);
                    cx.notify();
                },
            ))
        };
        let ways = h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(way("runs-as-asked", "As it was asked", false))
            .child(way(
                "runs-both-ways",
                "Compare with the chat as it is set now",
                true,
            ));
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
                    .child(SharedString::from(words::how_often(
                        self.asked.times,
                        compare,
                    ))),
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
            Planning::None(why) => {
                let why = words::not_planned(why, chrome::home().as_deref());
                Some(said(why, palette.warn))
            }
            Planning::There(plan)
                if fits(plan, self.asked.times, expect) && plan.compared.is_some() == compare =>
            {
                Some(self.plan(plan, palette, cx))
            }
            Planning::There(_) => Some(sent::quiet(
                "What you ask for changed since you looked. Look again to see what it would do \
                 now.",
                palette,
            )),
            _ => None,
        };
        sent::section(
            "RUN IT AGAIN",
            v_flex()
                .gap(space::S4)
                .child(ways)
                .child(sent::quiet(
                    if compare {
                        beside_words::ABOUT
                    } else {
                        words::ABOUT
                    },
                    palette,
                ))
                .child(row)
                .child(held_to)
                .children(elsewhere)
                .children(planned.map(|planned| self.reveal.part(PLAN, planned))),
            palette,
        )
    }

    fn plan_runs(&self) {
        self.intents.send(Intent::PlanRuns {
            times: self.asked.times,
            compare: self.asked.compare,
            expect: self.judged.expect.clone().map(Box::new),
        });
    }

    /// What the runs would do, what the person has to agree to, and the
    /// button that starts them.
    fn plan(&self, plan: &RunPlan, palette: Palette, cx: &Context<Self>) -> Div {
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
                .label(SharedString::from(plan.compared.as_ref().map_or_else(
                    || words::start(plan),
                    |beside| beside_words::start(plan, beside),
                )))
                .primary()
                .xsmall()
                .on_click(move |_, _, _| {
                    intents.send(Intent::StartRuns {
                        batch: batch.clone(),
                        agreed: agreed.clone(),
                    });
                })
        };
        let asks_whom = plan.compared.as_ref().map_or_else(
            || {
                v_flex()
                    .gap(space::S3)
                    .child(line(words::asks(plan)))
                    .children(words::asked_before(plan).map(line))
                    .child(line(words::cost(plan)))
            },
            |beside| self.both_ways(plan, beside, palette, cx),
        );
        let finds_cases = self
            .checking
            .as_ref()
            .filter(|checking| checking.runs_find_the_cases())
            .and_then(|_| words::finds_cases(plan));
        let of_today = plan
            .compared
            .as_ref()
            .and_then(|beside| beside_words::reads_of_today(&beside.differs));
        let later = plan
            .compared
            .is_some()
            .then(|| sent::quiet(beside_words::LATER_FACTS, palette));
        v_flex()
            .gap(space::S3)
            .p(space::S4)
            .rounded(size::RADIUS)
            .border_1()
            .border_color(palette.line)
            .child(asks_whom)
            .children(words::left(plan).map(quiet))
            .child(quiet(words::tools(plan, chrome::home().as_deref())))
            .children(finds_cases.map(|said| sent::quiet(said, palette)))
            .children(words::differs(plan).into_iter().map(quiet))
            .children(of_today.map(|said| sent::quiet(said, palette)))
            .children(later)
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
        let compares = batch.plan.compared.is_some();
        let beside = over
            .filter(|_| compares)
            .map(|over| beside::sums(batch, over, palette));
        // Beside each other, each way has its own.
        let alone = over.filter(|_| !compares).into_iter();
        let sums = alone.flat_map(|over| {
            let has_checks = batch.plan.expect.is_some();
            let tally = over.tally();
            [
                over.rate.as_ref().map(words::doubt),
                words::cut_off(&tally, has_checks),
                words::left_aside(&tally),
                words::took(&tally, &batch.plan, None),
            ]
        });
        let removed = over.and_then(|over| words::removed(over.removed));
        let changed = batch.plan.expect != self.judged.expect;
        let changed = changed.then(|| {
            quiet("The checks above changed since. These runs keep what they were held to.".into())
        });
        let ends = batch
            .is_out()
            .then(|| quiet("You can go on with the chat. Leaving it stops the runs.".into()));
        let rows = batch.in_order();
        // Each way has its runs under its name.
        let mut under = None;
        let rows = rows.into_iter().map(|run| {
            let open = self.asked.is_open(batch, run);
            let is_first = under.replace(run.set) != Some(run.set);
            let way = (is_first && compares)
                .then(|| label(beside_words::way(run.set), palette).pt(space::S3));
            v_flex()
                .gap(space::S3)
                .children(way)
                .child(self.row(batch, run, open, palette, cx))
                .children(open.then(|| self.opened(run, turn, palette, cx)))
        });
        let went = sent::section(
            "HOW THE RUNS WENT",
            v_flex()
                .gap(space::S4)
                .child(
                    h_flex()
                        .gap(space::S4)
                        .child(
                            div()
                                .id("runs-headline")
                                .min_w_0()
                                .typeset(Type::UI_STRONG)
                                .text_color(color)
                                .child(SharedString::from(headline)),
                        )
                        .children(stop),
                )
                .children(beside)
                .children(sums.flatten().chain(removed).map(quiet))
                .children(changed)
                .children(ends)
                .child(the_turn(batch, turn, palette))
                .children(rows),
            palette,
        );
        self.reveal.part(RUNS, went)
    }

    /// A run: its number, how it went, and how its answer begins.
    fn row(
        &self,
        batch: &Batch,
        run: &Run,
        open: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let number = run.number;
        let name = format!("Run {number}");
        let place = (batch.plan.batch.clone(), run.set, number);
        let has_more = run.answer.is_some() || run.record.is_some();
        let id = match run.set {
            RunSet::Now => "runs-open-now",
            _ => "runs-open",
        };
        let which = match (&batch.plan.compared, run.set) {
            (None, _) => "",
            (_, RunSet::Now) => " as the chat is set now",
            _ => " as it was asked",
        };
        let look = has_more.then(|| {
            let (label, says) = if open {
                ("Hide", format!("Hide what run {number}{which} answered"))
            } else {
                ("Show", format!("Show what run {number}{which} answered"))
            };
            Button::new((id, number))
                .label(label)
                .accessibility_label(says)
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.asked.turn_to(place.clone());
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
    fn opened(&self, run: &Run, turn: &Turn, palette: Palette, cx: &Context<Self>) -> Div {
        let shows_the_turn = self.asked.shows_the_turn;
        let side = |id: &'static str, label: String, is_turn: bool| {
            let button = Button::new(id).label(SharedString::from(label)).xsmall();
            one_of(button, shows_the_turn == is_turn, palette).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.asked.shows_the_turn = is_turn;
                    cx.notify();
                },
            ))
        };
        let answer = if shows_the_turn {
            Observed::of(&turn.record).answer
        } else {
            run.answer.as_deref().unwrap_or_default()
        };
        let which = match run.set {
            _ if shows_the_turn => 0,
            RunSet::Now => MOST_RUNS + run.number,
            _ => run.number,
        };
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

/// A row: its name, how it stands, its figures and a button, with a line
/// under them.
pub(in crate::ui) fn two_lines(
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
    use acton_ai::again::AgainErrorKind;
    use acton_ai::again::follow::NotPlanned;

    use super::*;

    #[test]
    fn what_a_button_brought_comes_into_view_once() {
        let stands = |planning| {
            let mut followed = Followed::default();
            followed.planning = planning;
            followed
        };
        let nothing = stands(Planning::No);
        let looks = stands(Planning::Asked);
        let refused = stands(Planning::None(NotPlanned::Because(
            AgainErrorKind::NothingDiffers,
        )));
        assert_eq!(brought(Some(&nothing), Some(&looks)), None);
        assert_eq!(brought(Some(&looks), Some(&refused)), Some(PLAN));
        assert_eq!(brought(Some(&refused), Some(&refused)), None);
        // It was there before the page was.
        assert_eq!(brought(None, Some(&refused)), None);
    }

    #[test]
    fn the_number_of_runs_stays_within_what_the_engine_makes() {
        let mut asked = Asked::default();
        assert_eq!(asked.stepped(true), USUAL_RUNS + 1);
        assert_eq!(asked.stepped(false), USUAL_RUNS - 1);
        asked.times = 1;
        assert_eq!(asked.stepped(false), 1);
        asked.times = MOST_RUNS;
        assert_eq!(asked.stepped(true), MOST_RUNS);
        // Both ways together are no more than that.
        asked.go_beside(true);
        assert_eq!(
            (asked.times, asked.stepped(true)),
            (MOST_RUNS / 2, MOST_RUNS / 2)
        );
    }

    #[test]
    fn a_run_opens_and_closes_and_begins_with_its_own_answer() {
        let batch = BatchId::new();
        let mut asked = Asked::default();
        let run = |set, number| (batch.clone(), set, number);
        asked.turn_to(run(RunSet::Recorded, 2));
        assert_eq!(asked.open, Some(run(RunSet::Recorded, 2)));
        asked.shows_the_turn = true;
        asked.turn_to(run(RunSet::Now, 2));
        assert_eq!(asked.open, Some(run(RunSet::Now, 2)));
        assert!(!asked.shows_the_turn);
        asked.turn_to(run(RunSet::Now, 2));
        assert_eq!(asked.open, None);
    }
}
