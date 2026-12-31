//! The part of the page where several models answer the kept questions side
//! by side: which ones, what asking them would do, how far each is, and
//! what the answers show about them.

use std::sync::Arc;

use acton_ai::session::note::NewPlace;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Pixels, SharedString, div};

use super::beside_words::{self as words, Figures, Shows};
use super::words::left;
use super::{KeptPage, PLACE, Rows, bar, headline, slow, waiting};
use crate::evals::came::Stands;
use crate::evals::desk::Intent;
use crate::evals::plan::{Asks, Choice, Picked, Plan};
use crate::evals::state::{Asked, Over, Turn};
use crate::models::{Offer, levels};
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::ui::check::said;
use crate::ui::choice::one_of;
use crate::ui::{chrome, format, sent};

/// The order in which the questions of a model stand: what was wrong first.
const ORDER: [Stands; 5] = [
    Stands::Failed,
    Stands::Untold,
    Stands::Unsent,
    Stands::Passed,
    Stands::Unasked,
];

/// A row of a list, under a line.
fn row(palette: Palette) -> Div {
    v_flex()
        .gap(space::S1)
        .pt(space::S3)
        .border_t_1()
        .border_color(palette.line)
}

fn name(called: &str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .typeset(Type::UI_STRONG)
        .child(SharedString::from(called.to_owned()))
}

/// A figure at the right of its column.
fn figure(width: Pixels, said: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .w(width)
        .text_right()
        .typeset(Type::META)
        .child(said.into())
}

impl KeptPage {
    /// The offer of the provider with this name.
    fn offer(&self, provider: &str) -> Option<&Offer> {
        let mut offers = self.view.offers.iter();
        offers.find(|offer| offer.provider == provider)
    }

    /// The models that are picked, and the way to more of them.
    pub(super) fn models_to_compare(
        &self,
        is_preparing: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let choice = &self.view.choice;
        let rows = choice
            .models
            .iter()
            .enumerate()
            .map(|(at, pick)| self.pick(at, pick, is_preparing, palette, cx));
        let add = Button::new("kept-add")
            .label("Add a model")
            .outline()
            .small()
            .disabled(is_preparing)
            .on_click(cx.listener(|this, _, _, cx| {
                this.adds = !this.adds;
                this.levels = None;
                cx.notify();
            }));
        let offers = self.adds.then(|| {
            let offers = self.view.offers.iter();
            let offers = offers.map(|offer| self.to_add(offer, is_preparing, palette, cx));
            v_flex().gap(space::S3).children(offers)
        });
        let body = v_flex()
            .gap(space::S3)
            .children(rows)
            .child(
                row(palette).child(
                    h_flex()
                        .flex_wrap()
                        .gap(space::S3)
                        .child(add)
                        .child(sent::quiet(words::FROM_THE_LIST, palette)),
                ),
            )
            .children(offers);
        sent::section("MODELS TO COMPARE", body, palette)
    }

    /// One picked model, with the effort it is asked for.
    fn pick(
        &self,
        at: usize,
        pick: &Picked,
        is_preparing: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let offer = self.offer(&pick.provider);
        let called = offer.map_or_else(|| pick.provider.to_string(), |offer| offer.name.clone());
        let own = offer.and_then(|offer| offer.own_effort);
        let asked_as = &self.view.choice.asked_as;
        let effort = words::level(pick.effort, own, asked_as);
        let opens = Button::new(SharedString::from(format!("kept-effort-{at}")))
            .label(format!("effort: {effort}"))
            .accessibility_label(format!("The effort of {called}: {effort}"))
            .outline()
            .small()
            .disabled(is_preparing)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.levels = (this.levels != Some(at)).then_some(at);
                this.adds = false;
                cx.notify();
            }));
        let remove = Button::new(SharedString::from(format!("kept-remove-{at}")))
            .label("Remove")
            .accessibility_label(format!("Do not compare {called}, effort {effort}"))
            .ghost()
            .small()
            .disabled(is_preparing)
            .on_click(cx.listener(move |this, _, _, _| {
                this.levels = None;
                this.choose(|choice| {
                    if at < choice.models.len() {
                        choice.models.remove(at);
                    }
                });
            }));
        let note = offer.map(|offer| {
            let note = words::picked_note(offer, self.answering.as_deref());
            div()
                .typeset(Type::META)
                .text_color(palette.mute)
                .child(SharedString::from(note))
        });
        let shown = (self.levels == Some(at)).then(|| {
            let all = levels(offer, pick.effort).into_iter().map(|effort| {
                let label = words::level(effort, own, asked_as);
                let id = effort.map_or_else(|| "own".to_owned(), |effort| effort.to_string());
                let button = Button::new(SharedString::from(format!("kept-level-{at}-{id}")))
                    .label(label.clone())
                    .accessibility_label(format!("Ask {called} with effort {label}"))
                    .small()
                    .disabled(is_preparing);
                one_of(button, effort == pick.effort, palette).on_click(cx.listener(
                    move |this, _, _, _| {
                        this.choose(|choice| {
                            if let Some(pick) = choice.models.get_mut(at) {
                                pick.effort = effort;
                            }
                        });
                    },
                ))
            });
            v_flex()
                .gap(space::S3)
                .pt(space::S2)
                .child(h_flex().flex_wrap().gap(space::S3).children(all))
                .child(sent::quiet(words::levels_note(offer), palette))
        });
        row(palette)
            .child(
                h_flex()
                    .items_start()
                    .gap(space::S3)
                    .child(name(&called))
                    .child(opens.flex_none())
                    .child(remove.flex_none()),
            )
            .children(note)
            .children(shown)
    }

    /// A model that can be added.
    fn to_add(
        &self,
        offer: &Offer,
        is_preparing: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let provider: Arc<str> = Arc::from(offer.provider.as_str());
        let add = Button::new(SharedString::from(format!("kept-add-{provider}")))
            .label("Add")
            .accessibility_label(format!("Compare {} too", offer.name))
            .outline()
            .small()
            .disabled(is_preparing)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.add(&provider);
                cx.notify();
            }));
        h_flex()
            .gap(space::S4)
            .pl(size::INDENT)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .typeset(Type::UI)
                            .child(SharedString::from(offer.name.clone())),
                    )
                    .child(div().typeset(Type::META).text_color(palette.mute).child(
                        SharedString::from(words::picked_note(offer, self.answering.as_deref())),
                    )),
            )
            .child(add)
    }

    /// Adds a model. One that is there already can stand there again with
    /// another effort, so that is offered at once.
    fn add(&mut self, provider: &Arc<str>) {
        let models = &self.view.choice.models;
        let is_there = models.iter().any(|pick| pick.provider == *provider);
        self.levels = is_there.then_some(models.len());
        self.adds = false;
        let pick = Picked {
            provider: Arc::clone(provider),
            effort: None,
        };
        self.choose(|choice: &mut Choice| choice.models.push(pick));
    }

    /// What asking several models would do.
    pub(super) fn of_several(&self, plan: &Plan, palette: Palette, cx: &Context<Self>) -> Div {
        let now = format::now();
        let quiet = |said: String| sent::quiet(said, palette);
        let too_few = words::too_few(plan).map(|few| {
            let cases = plan.questions.dataset.cases.len();
            v_flex()
                .gap(space::S1)
                .child(said(few, palette.warn))
                .child(quiet(words::more_questions(cases)))
        });
        let costs = plan.models().iter().map(|asks| {
            v_flex()
                .child(
                    div()
                        .typeset(Type::UI)
                        .child(SharedString::from(asks.name.to_string())),
                )
                .child(quiet(words::cost(asks, now)))
        });
        let costs = v_flex()
            .gap(space::S3)
            .children(costs)
            .children(left(plan).map(quiet));
        let how = words::how(plan, chrome::home().as_deref());
        let how = v_flex().gap(space::S3).children(how.into_iter().map(quiet));
        let open = self.view.unsettled();
        let places = open.iter().enumerate().map(|(at, place)| {
            let asks = self.may_send(at, plan, place, palette, cx);
            // The foot of the page leads to the first of them.
            if at == 0 {
                self.reveal.part(PLACE, asks)
            } else {
                asks
            }
        });
        v_flex()
            .gap(space::S4)
            .child(
                div()
                    .typeset(Type::UI_STRONG)
                    .child(SharedString::from(words::total(plan))),
            )
            .children(too_few)
            .child(sent::section("WHAT THEY COST", costs, palette))
            .child(sent::section("HOW THEY RUN", how, palette))
            .children(places)
    }

    /// Asks whether the questions may go to a place they would not go to
    /// from this chat.
    fn may_send(
        &self,
        at: usize,
        plan: &Plan,
        place: &NewPlace,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let asked = words::would_go(plan, place, &self.view.choice.asked_as);
        let (there, not_there) = (place.clone(), place.clone());
        let send = Button::new(SharedString::from(format!("kept-send-{at}")))
            .label("Send them there")
            .outline()
            .small()
            .on_click(cx.listener(move |this, _, _, _| {
                this.intents.send(Intent::SendThere(there.clone()));
            }));
        let leave = Button::new(SharedString::from(format!("kept-leave-{at}")))
            .label(words::leave_out(plan, place))
            .outline()
            .small()
            .on_click(cx.listener(move |this, _, _, _| {
                this.levels = None;
                this.intents.send(Intent::LeaveOut(not_there.clone()));
            }));
        v_flex()
            .gap(space::S3)
            .p(space::S4)
            .rounded(size::RADIUS)
            .border_1()
            .border_color(palette.warn)
            .child(said(asked, palette.text))
            .child(h_flex().flex_wrap().gap(space::S3).child(send).child(leave))
    }

    /// The models of the plan with what each answered.
    fn each<'a>(&'a self, plan: &'a Plan) -> impl Iterator<Item = (usize, &'a Asks, &'a Asked)> {
        let models = plan.models().iter().zip(&*self.view.asked);
        models
            .enumerate()
            .map(|(at, (asks, asked))| (at, asks, asked))
    }

    /// The button that shows what a model answered.
    fn fold(&self, at: usize, called: &str, cx: &Context<Self>) -> Button {
        let (label, says) = if self.unfolded.contains(&at) {
            ("Hide", format!("Hide the answers of {called}"))
        } else {
            ("Show", format!("Show the answers of {called}"))
        };
        Button::new(SharedString::from(format!("kept-model-{at}")))
            .label(label)
            .accessibility_label(says)
            .ghost()
            .small()
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.unfolded.remove(&at) {
                    this.unfolded.insert(at);
                }
                cx.notify();
            }))
    }

    /// The questions with what a model answered, when they are shown.
    fn answers_of(
        &self,
        asked: &Asked,
        rows: Rows<'_>,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        self.unfolded.contains(&rows.model).then(|| {
            // While they come in, a question stays where it is.
            let questions: Vec<_> = if rows.asks {
                asked.questions.iter().collect()
            } else {
                let of = |stands: Stands| {
                    let questions = asked.questions.iter();
                    questions.filter(move |question| question.stands() == stands)
                };
                ORDER.into_iter().flat_map(of).collect()
            };
            let questions = questions
                .into_iter()
                .map(|question| self.question(question, rows, cx));
            v_flex()
                .id(("kept-answers-of", rows.model))
                .gap(space::S3)
                .pt(space::S2)
                .pl(size::INDENT)
                .children(questions)
        })
    }

    /// The answers of all of them while they come in. Nothing is said about
    /// how many passed: a part of them can't be compared.
    pub(super) fn all_under_way(
        &self,
        plan: &Plan,
        stopping: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let progress = words::progress(&self.view, plan, stopping);
        let models = self.each(plan).map(|(at, asks, asked)| {
            let rows = Rows {
                plan,
                model: at,
                asks: asked.turn != Turn::Over,
                palette,
            };
            let waits = asked.turn == Turn::Waits;
            let after = waits.then(|| words::after(plan, &asks.name)).flatten();
            let is_there = asked.questions.iter().any(|one| !one.trials.is_empty());
            row(palette)
                .child(
                    h_flex()
                        .gap(space::S4)
                        .child(name(&asks.name))
                        .child(
                            div()
                                .flex_none()
                                .typeset(Type::META)
                                .text_color(palette.mute)
                                .child(SharedString::from(words::stands(asked, asks))),
                        )
                        .children(is_there.then(|| self.fold(at, &asks.name, cx))),
                )
                .children(after.map(|after| sent::quiet(after, palette)))
                .children((!waits).then(|| bar(asked.done(), asks.trials, palette)))
                .children(waiting(asked, stopping, palette))
                .children(slow(plan, asked, stopping, palette))
                .children(self.answers_of(asked, rows, cx))
        });
        v_flex()
            .gap(space::S4)
            .child(headline(progress, false, palette))
            .child(bar(self.view.done(), plan.trials, palette))
            .children(models)
            .child(sent::quiet(words::NO_RATES, palette))
    }

    /// What came of all of them.
    pub(super) fn all_over(
        &self,
        plan: &Plan,
        over: &Over,
        has_columns: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let (came, warns) = words::headline(&self.view, plan, over);
        let sums = words::sums(&self.view, plan, over);
        let sums = sums.into_iter().map(|said| sent::quiet(said, palette));
        v_flex()
            .gap(space::S6)
            .child(
                v_flex()
                    .gap(space::S3)
                    .child(headline(came, warns, palette))
                    .children(sums)
                    .child(h_flex().child(Self::clear(cx))),
            )
            .children(self.side_by_side(plan, over, has_columns, palette, cx))
            .children(Self::shows(plan, over, palette))
            .children(self.not_finished(plan, over, palette, cx))
    }

    /// The models that answered every question, in the order of the plan.
    fn side_by_side(
        &self,
        plan: &Plan,
        over: &Over,
        has_columns: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let results = over.of_several()?;
        let finished = |asks: &Asks| results.finished.iter().find(|one| one.name == *asks.name);
        let shown = self
            .each(plan)
            .filter(|(_, asks, _)| finished(asks).is_some());
        let decimals = words::decimals(shown.map(|(_, _, asked)| asked));
        let models: Vec<_> = self
            .each(plan)
            .filter_map(|(at, asks, asked)| {
                let finished = finished(asks)?;
                let figures = Figures::of(finished, asks, asked, decimals);
                let rows = Rows {
                    plan,
                    model: at,
                    asks: false,
                    palette,
                };
                let beneath = (!has_columns).then(|| {
                    div()
                        .typeset(Type::META)
                        .child(SharedString::from(figures.on_one_line()))
                });
                let columns = has_columns.then(|| {
                    [
                        figure(size::COLUMN_WIDE, figures.passed),
                        figure(size::COLUMN, figures.cost),
                        figure(size::COLUMN, figures.took),
                    ]
                });
                let others = words::others(finished, asks);
                let not_judged = words::not_judged(finished, asked);
                let not_kept = words::not_kept(&self.view, asked, over);
                Some(
                    row(palette)
                        .child(
                            h_flex()
                                .gap(space::S3)
                                .child(name(&asks.name))
                                .children(columns.into_iter().flatten())
                                .child(
                                    h_flex()
                                        .flex_none()
                                        .w(size::COLUMN_FOLD)
                                        .justify_end()
                                        .child(self.fold(at, &asks.name, cx)),
                                ),
                        )
                        .children(beneath)
                        .children(others.map(|words| said(words, palette.warn)))
                        .children(not_judged.map(|words| said(words, palette.warn)))
                        .children(not_kept.map(|words| sent::quiet(words, palette)))
                        .children(self.answers_of(asked, rows, cx)),
                )
            })
            .collect();
        if models.is_empty() {
            return None;
        }
        let names = has_columns.then(|| {
            let of = |width, said: &'static str| figure(width, said).text_color(palette.mute);
            h_flex()
                .gap(space::S3)
                .child(div().flex_1())
                .child(of(size::COLUMN_WIDE, "passed"))
                .child(of(size::COLUMN, "cost"))
                .child(of(size::COLUMN, "per answer"))
                .child(div().flex_none().w(size::COLUMN_FOLD))
        });
        let body = v_flex()
            .gap(space::S3)
            .children(names)
            .children(models)
            .child(sent::quiet(words::figures_note(results, plan), palette));
        Some(sent::section(
            "SIDE BY SIDE, IN THE ORDER YOU PICKED",
            body,
            palette,
        ))
    }

    /// What the answers show about the models, and what they leave open.
    fn shows(plan: &Plan, over: &Over, palette: Palette) -> Option<Div> {
        let Shows { nothing, said: all } = Shows::of(over.of_several()?, plan)?;
        let nothing = nothing.map(|(nothing, remedy)| {
            v_flex()
                .gap(space::S1)
                .child(said(nothing, palette.warn))
                .child(sent::quiet(remedy, palette))
        });
        let about = (!all.is_empty()).then(|| sent::quiet(words::PASSING_ONLY, palette));
        let all = all.into_iter().map(|one| said(one, palette.text));
        let body = v_flex()
            .gap(space::S3)
            .children(nothing)
            .children(all)
            .children(about);
        Some(sent::section("WHAT THIS SHOWS", body, palette))
    }

    /// The models that did not answer every question.
    fn not_finished(
        &self,
        plan: &Plan,
        over: &Over,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let mut models = self
            .each(plan)
            .filter_map(|(at, asks, asked)| {
                let why = words::unfinished(asks, asked, over)?;
                let rows = Rows {
                    plan,
                    model: at,
                    asks: false,
                    palette,
                };
                let is_there = asked.done() > 0;
                Some(
                    row(palette)
                        .child(
                            h_flex()
                                .gap(space::S3)
                                .child(name(&asks.name))
                                .children(is_there.then(|| self.fold(at, &asks.name, cx))),
                        )
                        .child(said(why, palette.warn))
                        .children(self.answers_of(asked, rows, cx)),
                )
            })
            .peekable();
        models.peek()?;
        let cap = words::cap_note(over).map(|note| sent::quiet(note, palette));
        let body = v_flex().gap(space::S3).children(models).children(cap);
        Some(sent::section(
            "NOT FINISHED, AND NOT COMPARED",
            body,
            palette,
        ))
    }
}
