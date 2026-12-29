//! The page that asks the project's kept questions again: which there are,
//! what asking them would do, the answers as they come in, and which were
//! wrong.
//!
//! The page draws what the desk publishes ([`EvalsView`]) and sends back
//! what the person does. Seeing what it would do and having it done are two
//! buttons, because the second one can spend money. Of its own the page
//! holds only what is folded.
//!
//! Several models can answer them too, side by side: see [`beside`].

mod beside;
mod beside_words;
mod words;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use acton_ai::eval::{DatasetFile, TrialOutcome, TrialResult};
use acton_ai::types::TurnId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, Hsla, SharedString, Task, Window, div, relative,
};

use super::calls::{block, label};
use super::check::{said, two_lines};
use super::{chrome, format, sent};
use crate::evals::came::{Question, Stands, Trial};
use crate::evals::desk::{EvalsBridge, Intent, Intents};
use crate::evals::plan::{AskedAs, Asks, Choice, Plan, TIMES_MAX, Whom};
use crate::evals::state::{Asked, EvalsView, Found, Opened, Over, Sent, Stage, Whole};
use crate::theme::{self, Palette, Type, Typeset as _, size, space};

pub use words::NAME;

/// How often what is left of a wait is drawn again.
const TICK: Duration = Duration::from_secs(1);

/// The page, without its name and the way back.
pub(super) struct KeptPage {
    intents: Intents,
    view: EvalsView,
    /// The provider that answers in the chat, as it was when the page came
    /// to the front.
    answering: Option<Arc<str>>,
    /// The questions the person folded or unfolded, each of a model by its
    /// place in the plan. Where one model answers, those whose answer was
    /// wrong are open on their own, and the others are not.
    turned: HashSet<(usize, Arc<str>)>,
    /// The trial whose answer is open, by its model, question and number.
    open: Option<(usize, Arc<str>, usize)>,
    /// The models of several whose questions are shown, by their places.
    unfolded: HashSet<usize>,
    /// The picked model whose efforts are shown, by its place.
    levels: Option<usize>,
    /// Whether the models to add are shown.
    adds: bool,
    _feed: Task<()>,
    /// Has the page drawn again each second while a model waits for its
    /// provider, for what is left of that.
    clock: Option<Task<()>>,
}

/// What the rows under the questions share.
#[derive(Clone, Copy)]
struct Rows<'a> {
    plan: &'a Plan,
    /// The model they are about, by its place in the plan.
    model: usize,
    /// Whether answers are still to come.
    asks: bool,
    palette: Palette,
}

impl KeptPage {
    pub(super) fn new(evals: EvalsBridge, window: &Window, cx: &mut Context<Self>) -> Self {
        let EvalsBridge { intents, mut feed } = evals;
        let view = feed.latest();
        let listening = cx.spawn_in(window, async move |this, cx| {
            while feed.changed().await {
                let view = feed.latest();
                if this.update(cx, |this, cx| this.take(view, cx)).is_err() {
                    break;
                }
            }
        });
        let mut page = Self {
            intents,
            view: EvalsView::default(),
            answering: None,
            turned: HashSet::new(),
            open: None,
            unfolded: HashSet::new(),
            levels: None,
            adds: false,
            _feed: listening,
            clock: None,
        };
        page.take(view, cx);
        page
    }

    /// The name of the way here, where there is something to ask.
    pub(super) fn way_in(&self) -> Option<String> {
        words::way_in(&self.view)
    }

    /// How many models have a whole result, while several are asked: the
    /// person is asked before they leave that.
    pub(super) fn at_stake(&self) -> Option<Whole> {
        self.view.at_stake()
    }

    /// The page comes to the front, in a chat this provider answers.
    pub(super) fn come_to(&mut self, answering: Option<&str>) {
        self.answering = answering.map(Arc::from);
        self.look_again();
    }

    /// Has the file looked at again: it may have changed.
    fn look_again(&self) {
        self.intents.send(Intent::LookAgain);
    }

    fn take(&mut self, view: EvalsView, cx: &mut Context<Self>) {
        // Another asking, or the end of this one, is looked at afresh.
        if std::mem::discriminant(&view.stage) != std::mem::discriminant(&self.view.stage) {
            self.turned.clear();
            self.open = None;
            self.unfolded.clear();
        }
        self.view = view;
        if !self.view.waits() {
            self.clock = None;
        } else if self.clock.is_none() {
            self.clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }

    fn choose(&self, change: impl FnOnce(&mut Choice)) {
        let mut choice = self.view.choice.clone();
        change(&mut choice);
        self.intents.send(Intent::Choose(choice));
    }

    /// Whether the trials of a question are shown.
    fn unfolds(&self, question: &Question, rows: Rows<'_>) -> bool {
        let is_one = matches!(rows.plan.whom, Whom::One { .. });
        let on_its_own =
            is_one && !rows.asks && matches!(question.stands(), Stands::Failed | Stands::Untold);
        let place = (rows.model, Arc::clone(&question.case));
        on_its_own != self.turned.contains(&place)
    }

    fn turn(&mut self, place: &(usize, Arc<str>)) {
        if !self.turned.remove(place) {
            self.turned.insert(place.clone());
        }
    }

    fn turn_trial(&mut self, place: (usize, Arc<str>, usize)) {
        self.open = if self.open.as_ref() == Some(&place) {
            None
        } else {
            Some(place)
        };
    }

    /// The questions, how to ask them, and what that would do.
    fn before(&self, file: &DatasetFile, palette: Palette, cx: &Context<Self>) -> Div {
        let cases = file.dataset.cases.iter().map(|case| {
            let (name, asks) = words::titled(case);
            v_flex()
                .gap(space::S1)
                .pt(space::S3)
                .border_t_1()
                .border_color(palette.line)
                .child(
                    div()
                        .typeset(Type::UI_STRONG)
                        .child(SharedString::from(name)),
                )
                .children(asks.map(|asks| div().typeset(Type::UI).child(SharedString::from(asks))))
                .child(sent::quiet(words::holds(case), palette))
        });
        v_flex()
            .gap(space::S6)
            .child(v_flex().gap(space::S3).children(cases))
            .child(sent::section("ASK THEM", self.asking(palette, cx), palette))
    }

    /// Who answers and how often, and the way to what that would do.
    fn asking(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let choice = &self.view.choice;
        let is_preparing = matches!(self.view.stage, Stage::Preparing);
        let way = |id: SharedString, name: SharedString, asked_as: AskedAs| {
            let is_picked = choice.asked_as == asked_as;
            picked(Button::new(id).label(name).xsmall(), is_picked)
                .disabled(is_preparing)
                .on_click(cx.listener(move |this, _, _, _| {
                    let asked_as = asked_as.clone();
                    this.choose(|choice| choice.asked_as = asked_as);
                }))
        };
        let jobs = self.view.jobs.iter().map(|name| {
            way(
                format!("kept-as-{name}").into(),
                words::named(name).into(),
                AskedAs::Job(Arc::clone(name)),
            )
        });
        let about = match &choice.asked_as {
            asked_as if choice.several => beside_words::about(asked_as),
            AskedAs::Chat => words::AS_CHAT.to_owned(),
            AskedAs::Job(name) => words::job(name),
        };
        let how_many = |id: &'static str, name: &'static str, several: bool| {
            picked(
                Button::new(id).label(name).xsmall(),
                choice.several == several,
            )
            .disabled(is_preparing)
            .on_click(cx.listener(move |this, _, _, _| {
                this.choose(|choice| choice.several = several);
            }))
        };
        let times = choice.times;
        let step = |id: &'static str, label: &'static str, says: &'static str, to: usize| {
            Button::new(id)
                .label(label)
                .accessibility_label(says)
                .outline()
                .xsmall()
                .disabled(is_preparing || to == times)
                .on_click(cx.listener(move |this, _, _, _| {
                    this.choose(|choice| choice.times = to);
                }))
        };
        let look = Button::new("kept-plan")
            .label("See what it would do")
            .outline()
            .xsmall()
            .disabled(is_preparing || choice.lacks().is_some())
            .on_click(cx.listener(|this, _, _, _| this.intents.send(Intent::Plan)));
        let row = h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(step(
                "kept-fewer",
                "−",
                "Ask each question once less",
                times.saturating_sub(1).max(1),
            ))
            .child(
                div()
                    .id("kept-times")
                    .typeset(Type::UI_STRONG)
                    .child(SharedString::from(words::how_often(times))),
            )
            .child(step(
                "kept-more",
                "+",
                "Ask each question once more",
                times.saturating_add(1).min(TIMES_MAX),
            ))
            .child(look)
            .child(sent::quiet("This starts nothing yet.", palette));
        let planned = match &self.view.stage {
            Stage::Preparing => Some(sent::quiet(
                "Looking at what it would do. No model is asked.",
                palette,
            )),
            Stage::NotPlanned(why) => Some(self.not_planned(why, palette, cx)),
            Stage::Ready { plan, renewed } => Some(self.plan(plan, *renewed, palette, cx)),
            _ => None,
        };
        let models = choice
            .several
            .then(|| self.models_to_compare(is_preparing, palette, cx));
        v_flex()
            .gap(space::S4)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(way(
                        "kept-as-chat".into(),
                        "As a chat".into(),
                        AskedAs::Chat,
                    ))
                    .children(jobs),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(how_many("kept-one", "One model", false))
                    .child(how_many("kept-several", "Compare models", true)),
            )
            .child(sent::quiet(about, palette))
            .children(models)
            .child(row)
            .children(planned)
    }

    /// Why there is no plan. Copies that were asked for can be what is in the
    /// way, so the choice between them and the folder stays there.
    fn not_planned(&self, why: &str, palette: Palette, cx: &Context<Self>) -> Div {
        let choice = &self.view.choice;
        let in_copies = choice.in_copies && !choice.several;
        v_flex()
            .gap(space::S3)
            .child(said(words::not_planned(why), palette.warn))
            .children(in_copies.then(|| self.where_tools_work(true, palette, cx)))
    }

    /// Whether the tools work in the project's folder or in copies of it.
    fn where_tools_work(&self, in_copies: bool, palette: Palette, cx: &Context<Self>) -> Div {
        let side = |id: &'static str, name: &'static str, sets: bool| {
            picked(Button::new(id).label(name).xsmall(), in_copies == sets).on_click(cx.listener(
                move |this, _, _, _| {
                    this.choose(|choice| choice.in_copies = sets);
                },
            ))
        };
        h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(label("TOOLS WORK IN", palette))
            .child(side("kept-in-place", "The project's folder", false))
            .child(side("kept-in-copies", "A fresh copy for each answer", true))
    }

    /// What it would do, and the button that has it done.
    fn plan(&self, plan: &Arc<Plan>, renewed: bool, palette: Palette, cx: &Context<Self>) -> Div {
        let renewed = renewed.then(|| {
            said(
                "AGENTS.md changed since you looked, so nothing was asked. This is what it would \
                 do now.",
                palette.warn,
            )
        });
        let does = match &plan.whom {
            Whom::One {
                model, compares, ..
            } => self.of_one(plan, model, *compares, palette, cx),
            Whom::Several { .. } => self.of_several(plan, palette, cx),
        };
        let open = self.view.unsettled();
        let id = plan.id.clone();
        let yes = Button::new("kept-start")
            .label(SharedString::from(words::yes(plan)))
            .primary()
            .xsmall()
            .disabled(!open.is_empty())
            .on_click(cx.listener(move |this, _, _, _| {
                this.intents.send(Intent::Agree(id.clone()));
            }));
        let not_yet = beside_words::not_yet(&open);
        v_flex()
            .gap(space::S3)
            .p(space::S4)
            .rounded(size::RADIUS)
            .border_1()
            .border_color(palette.line)
            .children(renewed)
            .child(does)
            .child(h_flex().child(yes))
            .children(not_yet.map(|said| sent::quiet(said, palette)))
    }

    /// What asking one model would do.
    fn of_one(
        &self,
        plan: &Plan,
        model: &Asks,
        compares: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let now = format::now();
        let line = |said: String| div().typeset(Type::UI).child(SharedString::from(said));
        let quiet = |said: String| sent::quiet(said, palette);
        let compare = model.last.as_ref().map(|last| {
            let side = |id: &'static str, name: SharedString, sets: bool| {
                let is_picked = compares == sets;
                picked(Button::new(id).label(name).xsmall(), is_picked).on_click(cx.listener(
                    move |this, _, _, _| {
                        this.choose(|choice| choice.compares = sets);
                    },
                ))
            };
            h_flex()
                .flex_wrap()
                .gap(space::S3)
                .child(label("COMPARE WITH", palette))
                .child(side("kept-compare", words::earlier(last, now).into(), true))
                .child(side("kept-alone", "Nothing".into(), false))
        });
        let copies = plan.in_copies();
        let copies = copies.map(|in_copies| self.where_tools_work(in_copies, palette, cx));
        v_flex()
            .gap(space::S3)
            .child(line(words::who(model)))
            .child(line(words::cost(model, now)))
            .children(words::left(plan).map(quiet))
            .child(quiet(words::tools(plan, chrome::home().as_deref())))
            .children(words::notes(plan).into_iter().map(quiet))
            .children(copies)
            .children(compare)
    }

    /// The button that has it stopped.
    fn stop(stopping: bool, cx: &Context<Self>) -> Button {
        Button::new("kept-stop")
            .label("Stop")
            .accessibility_label("Stop asking the kept questions")
            .outline()
            .xsmall()
            .disabled(stopping)
            .on_click(cx.listener(|this, _, _, _| this.intents.send(Intent::Stop)))
    }

    /// The button that goes back to asking them.
    fn again(cx: &Context<Self>) -> Button {
        Button::new("kept-again")
            .label("Ask them again")
            .outline()
            .xsmall()
            .on_click(cx.listener(|this, _, _, _| {
                this.intents.send(Intent::Back);
                this.look_again();
            }))
    }

    /// The answers of one model while they come in.
    fn under_way(&self, plan: &Plan, stopping: bool, palette: Palette, cx: &Context<Self>) -> Div {
        let (progress, warns) = words::progress(&self.view, plan, stopping);
        let rows = Rows {
            plan,
            model: 0,
            asks: true,
            palette,
        };
        let questions = self.view.questions().iter();
        v_flex()
            .gap(space::S4)
            .child(
                h_flex()
                    .gap(space::S4)
                    .child(headline(progress, warns, palette))
                    .child(Self::stop(stopping, cx)),
            )
            .child(bar(self.view.done(), plan.trials, palette))
            .children(
                self.view
                    .asked
                    .first()
                    .and_then(|asked| waiting(asked, stopping, palette)),
            )
            .children(
                self.view
                    .asked
                    .first()
                    .and_then(|asked| slow(plan, asked, stopping, palette)),
            )
            .child(sent::quiet(
                "You can go on with the chat. Leaving it stops the rest.",
                palette,
            ))
            .children(questions.map(|question| self.question(question, rows, cx)))
    }

    /// What came of asking one model, with what was wrong first.
    fn over(&self, plan: &Plan, over: &Over, palette: Palette, cx: &Context<Self>) -> Div {
        let (said, warns) = words::headline(&self.view, plan, over);
        let sums = words::sums(&self.view, plan, over, format::now());
        let sums = sums.into_iter().map(|said| sent::quiet(said, palette));
        let rows = Rows {
            plan,
            model: 0,
            asks: false,
            palette,
        };
        let groups = [
            ("FAILED", Stands::Failed),
            ("NOT JUDGED", Stands::Untold),
            ("NOT SENT", Stands::Unsent),
            ("PASSED", Stands::Passed),
            ("NO ANSWER", Stands::Unasked),
        ];
        let groups = groups.into_iter().filter_map(|(name, stands)| {
            let questions = self.view.questions().iter();
            let mut questions = questions
                .filter(|question| question.stands() == stands)
                .peekable();
            questions.peek()?;
            let rows = questions.map(|question| self.question(question, rows, cx));
            Some(sent::section(
                name,
                v_flex().gap(space::S3).children(rows),
                palette,
            ))
        });
        v_flex()
            .gap(space::S6)
            .child(
                v_flex()
                    .gap(space::S3)
                    .child(headline(said, warns, palette))
                    .children(sums)
                    .child(h_flex().child(Self::again(cx))),
            )
            .children(groups)
    }

    /// A question with how it stands, and its trials when it is unfolded.
    fn question(&self, question: &Question, rows: Rows<'_>, cx: &Context<Self>) -> Div {
        let Rows {
            plan,
            model,
            asks,
            palette,
        } = rows;
        let unfolds = self.unfolds(question, rows);
        let color = match question.stands() {
            Stands::Failed => palette.bad,
            Stands::Untold | Stands::Unsent => palette.warn,
            Stands::Passed => palette.ok,
            Stands::Unasked => palette.mute,
        };
        let mut cases = plan.questions.dataset.cases.iter();
        let (name, input) = cases
            .find(|case| case.id == *question.case)
            .map_or_else(|| (words::named(&question.case), None), words::titled);
        let fold = (!question.trials.is_empty()).then(|| {
            let place = (model, Arc::clone(&question.case));
            let (label, says) = if unfolds {
                ("Hide", format!("Hide the answers to {name}"))
            } else {
                ("Show", format!("Show the answers to {name}"))
            };
            Button::new(SharedString::from(format!("kept-fold-{}", question.case)))
                .label(label)
                .accessibility_label(says)
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.turn(&place);
                    cx.notify();
                }))
        });
        let meta = |said: String, color: Hsla| {
            div()
                .flex_none()
                .typeset(Type::META)
                .text_color(color)
                .child(SharedString::from(said))
        };
        let trials = unfolds.then(|| {
            let trials = question.trials.iter();
            v_flex()
                .gap(space::S3)
                .pt(space::S2)
                .pl(size::INDENT)
                .children(trials.map(|trial| self.trial(&question.case, &name, trial, rows, cx)))
        });
        v_flex()
            .gap(space::S1)
            .pt(space::S3)
            .border_t_1()
            .border_color(palette.line)
            .child(
                h_flex()
                    .items_start()
                    .gap(space::S4)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_x(space::S4)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(size::QUESTION)
                                    .truncate()
                                    .typeset(Type::UI_STRONG)
                                    .child(SharedString::from(name)),
                            )
                            .child(meta(words::stands(question, plan.times, asks), color))
                            .children(
                                words::stood(plan, &question.case)
                                    .map(|stood| meta(stood, palette.mute)),
                            ),
                    )
                    .children(fold),
            )
            .children(input.map(|input| sent::quiet(input, palette)))
            .children(trials)
    }

    /// One asking of a question.
    fn trial(
        &self,
        case: &Arc<str>,
        name: &str,
        trial: &Trial,
        rows: Rows<'_>,
        cx: &Context<Self>,
    ) -> Div {
        let Rows {
            plan,
            model,
            asks,
            palette,
        } = rows;
        let number = trial.number;
        let place = (model, Arc::clone(case), number);
        let is_open = self.open.as_ref() == Some(&place);
        let result = trial.result.as_deref();
        let outcome = result.map(TrialResult::outcome);
        let color = match outcome {
            Some(TrialOutcome::Right) => palette.ok,
            Some(TrialOutcome::Wrong) => palette.bad,
            Some(_) => palette.warn,
            None => palette.mute,
        };
        // Of one that was not sent there is nothing more to see.
        let show = result.is_some_and(|result| !result.not_sent).then(|| {
            let (label, says) = if is_open {
                ("Hide", format!("Hide answer {number} to {name}"))
            } else {
                ("Show", format!("Show answer {number} to {name}"))
            };
            let place = place.clone();
            Button::new(SharedString::from(format!("kept-show-{number}-{case}")))
                .label(label)
                .accessibility_label(says)
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.turn_trial(place.clone());
                    cx.notify();
                }))
        });
        let refused = words::refused(&trial.refused);
        // What was refused comes before what is missing, as it can be why.
        let beneath = result.filter(|_| !is_open).and_then(words::beneath);
        let (beneath, after) = if refused.is_some() {
            (None, beneath)
        } else {
            (beneath, None)
        };
        v_flex()
            .gap(space::S3)
            .child(two_lines(
                &format!("Answer {number}"),
                (words::ended(result, asks), color),
                result.and_then(|result| words::figures(result, plan.models().get(model))),
                show,
                beneath,
                palette,
            ))
            .children(refused.map(|refused| said(refused, palette.warn)))
            .children(after.map(|missed| sent::quiet(missed, palette)))
            .children(is_open.then(|| self.opened(trial, palette, cx)))
    }

    /// The whole of an answer, what was wrong with it, and the way to what
    /// the model was sent.
    fn opened(&self, trial: &Trial, palette: Palette, cx: &Context<Self>) -> Div {
        let result = trial.result.as_deref();
        let answer = result
            .and_then(|result| result.answer.as_deref())
            .map_or("", str::trim);
        let body: AnyElement = if answer.is_empty() {
            sent::quiet("There is no answer.", palette).into_any_element()
        } else {
            div()
                .id("kept-answer")
                .max_h(size::ANSWER)
                .overflow_y_scroll()
                .child(block("kept-answer-text", answer))
                .into_any_element()
        };
        let misses = result.map(words::misses).unwrap_or_default();
        let misses = misses.into_iter().map(|missed| said(missed, palette.warn));
        let looked_into = |run: &TurnId| {
            let opened = self.view.opened.as_ref();
            opened.filter(|opened| opened.run == *run)
        };
        let sent = trial.run.as_ref().and_then(looked_into);
        let look = trial.run.clone().filter(|_| trial.record.is_some());
        let look = look.filter(|_| sent.is_none()).map(|run| {
            Button::new("kept-sent")
                .label("What the model was sent")
                .outline()
                .xsmall()
                .on_click(cx.listener(move |this, _, _, _| {
                    this.intents.send(Intent::Open(run.clone()));
                }))
        });
        let record = trial.record.as_ref().map(|record| {
            let path = record.to_string_lossy().into_owned();
            Button::new("kept-record")
                .label("Copy the path of its record")
                .outline()
                .xsmall()
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                })
        });
        v_flex()
            .gap(space::S3)
            .child(body)
            .children(misses)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .children(look)
                    .children(record),
            )
            .children(sent.map(|opened| was_sent(opened, palette).pt(space::S3)))
    }
}

/// A button of a row of which one is picked.
fn picked(button: Button, is_picked: bool) -> Button {
    if is_picked {
        button.primary()
    } else {
        button.outline()
    }
}

fn headline(said: String, warns: bool, palette: Palette) -> impl IntoElement {
    let color = if warns { palette.warn } else { palette.text };
    div()
        .id("kept-headline")
        .min_w_0()
        .typeset(Type::UI_STRONG)
        .text_color(color)
        .child(SharedString::from(said))
}

/// What a model waits for, while it is not being stopped.
fn waiting(asked: &Asked, stopping: bool, palette: Palette) -> Option<Div> {
    let wait = asked.wait.as_ref().filter(|_| !stopping)?;
    let said_so = words::waits(wait, wait.left(Instant::now()));
    Some(said(said_so, palette.warn))
}

/// The answers that take long, while they are not being stopped.
fn slow(plan: &Plan, asked: &Asked, stopping: bool, palette: Palette) -> Option<Div> {
    let slow = words::slow(plan, asked);
    (!stopping && !slow.is_empty()).then(|| {
        let lines = slow.into_iter().map(|line| sent::quiet(line, palette));
        v_flex().gap(space::S2).children(lines)
    })
}

/// How much of it is done.
fn bar(done: usize, all: usize, palette: Palette) -> Div {
    let part = done.saturating_mul(1000) / all.max(1);
    let part = f32::from(u16::try_from(part).unwrap_or(1000)) / 1000.0;
    div()
        .w_full()
        .h(space::S1)
        .bg(palette.line)
        .child(div().h_full().w(relative(part)).bg(palette.ink))
}

/// What the model was sent in a trial.
fn was_sent(opened: &Opened, palette: Palette) -> Div {
    let body = v_flex().gap(space::S5);
    let body = match &opened.sent {
        Sent::Reading => body.child(sent::quiet("Reading its record.", palette)),
        Sent::There(at) => body.children(sent::of_the_turn(&at.sent, palette)),
        Sent::Unreadable(why) => body.child(said(words::unreadable(why), palette.warn)),
    };
    sent::section("WHAT THE MODEL WAS SENT", body, palette)
}

impl Render for KeptPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let page = v_flex().gap(space::S6);
        let has_columns = window.viewport_size().width >= size::COLUMNS_FROM;
        let place = |file: &DatasetFile| {
            div()
                .typeset(Type::META)
                .text_color(palette.mute)
                .child(SharedString::from(words::kept_in(
                    file,
                    chrome::home().as_deref(),
                )))
        };
        match (&self.view.stage, &self.view.found) {
            (Stage::Starting(plan), _) => page
                .child(place(&plan.questions))
                .child(sent::quiet("Starting.", palette)),
            (Stage::Asking { plan, stopping }, _) => {
                page.child(place(&plan.questions)).child(match plan.whom {
                    Whom::One { .. } => self.under_way(plan, *stopping, palette, cx),
                    Whom::Several { .. } => self.all_under_way(plan, *stopping, palette, cx),
                })
            }
            (Stage::Over { plan, over }, _) => {
                page.child(place(&plan.questions)).child(match plan.whom {
                    Whom::One { .. } => self.over(plan, over, palette, cx),
                    Whom::Several { .. } => self.all_over(plan, over, has_columns, palette, cx),
                })
            }
            (_, Found::There(file)) => page
                .child(place(file))
                .child(self.before(file, palette, cx)),
            (_, Found::Unreadable(why)) => page.child(said(words::unreadable(why), palette.warn)),
            (_, Found::Nothing) => page.child(sent::quiet(words::NONE, palette)),
            (_, Found::NotYet) => {
                page.child(sent::quiet("Looking at the project's questions.", palette))
            }
        }
    }
}
