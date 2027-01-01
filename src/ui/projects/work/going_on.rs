//! Tasks that broke off when a program ended: a line about those that go on
//! by themselves, and one question about all the others.
//!
//! The library says which are which and why. The question stands over the
//! conversation and the tasks, so it is seen with either of them. Nothing
//! answers it but its own buttons, which open a moment after it came.

use std::collections::BTreeMap;
use std::time::Instant;

use acton_ai::projects::work::{ProjectView, TaskView, WhyNot};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FocusHandle, Window, div};

use super::{Asked, Board, words};
use crate::chat::state::OPENS_AFTER;
use crate::tasks::Order;
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown::one_line;
use crate::ui::check::said;
use crate::ui::projects::words::LINE_MAX;
use crate::ui::sent;

/// The most tasks that the question names one by one.
const NAMED: usize = 4;

/// What the person was asked about the tasks that broke off.
#[derive(Default)]
pub(super) struct GoingOn {
    /// The tasks they have answered about, each with whether they heard that
    /// it could not go on. They are asked once while the page is open.
    answered: BTreeMap<u32, bool>,
    /// The question that is up.
    up: Option<Up>,
}

struct Up {
    /// The tasks it is about.
    tasks: Vec<u32>,
    since: Instant,
    /// The first answer.
    focus: FocusHandle,
}

impl GoingOn {
    /// The tasks to ask about. One whose limit is used up is not among
    /// them: a yes changes nothing until that is raised, and its row says so.
    fn waiting<'a>(
        &'a self,
        view: &'a ProjectView,
    ) -> impl Iterator<Item = (&'a TaskView, &'a WhyNot)> {
        view.waiting_to_go_on().filter(|(one, why)| {
            **why != WhyNot::UsedUp && !self.answered.contains_key(&one.task.number)
        })
    }

    /// The tasks that the person had go on and that could not, as far as
    /// they have not heard of it.
    fn could_not(&mut self, view: &ProjectView) -> Vec<String> {
        let waiting = view.waiting_to_go_on();
        let failed = waiting.filter_map(|(one, why)| {
            let WhyNot::Trouble(why) = why else {
                return None;
            };
            let number = one.task.number;
            let heard = self.answered.get_mut(&number)?;
            (!std::mem::replace(heard, true)).then(|| words::could_not_go_on(number, why))
        });
        failed.collect()
    }
}

impl Board {
    /// Puts the question up, or takes it away when nothing is left to ask.
    pub(super) fn follow_what_broke_off(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.view.project(&self.key) else {
            return;
        };
        let could_not = self.going_on.could_not(view);
        let waiting = self.going_on.waiting(view);
        let tasks: Vec<u32> = waiting.map(|(one, _)| one.task.number).collect();
        if !could_not.is_empty() {
            self.tell(could_not.join(" "), true);
        }
        let before = self.going_on.up.as_ref();
        if before.map_or(&[][..], |up| &up.tasks) == tasks {
            return;
        }
        if tasks.is_empty() {
            let gone = self.going_on.up.take();
            if gone.is_some_and(|up| up.focus.is_focused(window)) {
                self.to_the_box(window, cx);
            }
            return;
        }
        // One more in it makes it another question.
        let focus = before.map_or_else(|| cx.focus_handle(), |up| up.focus.clone());
        self.going_on.up = Some(Up {
            tasks,
            since: Instant::now(),
            focus,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENS_AFTER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Takes the keyboard to the question, and says whether it did. From
    /// there and from the one under it, what comes next has the keyboard.
    pub(super) fn go_to_what_broke_off(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(up) = self.going_on.up.as_ref().filter(|_| !self.has_begun()) else {
            return false;
        };
        if up.focus.is_focused(window) {
            if self.start_at(cx).is_some() {
                return false;
            }
            window.focus(&self.focus(cx), cx);
            return true;
        }
        if self.start_at(cx).is_some_and(|it| it.is_focused(window)) {
            return false;
        }
        window.focus(&up.focus, cx);
        true
    }

    /// What takes the keyboard for the question, while one is up.
    pub(super) fn what_broke_off_at(&self) -> Option<FocusHandle> {
        self.going_on.up.as_ref().map(|up| up.focus.clone())
    }

    /// Has a task go on where it was, from its row or from the question.
    pub(super) fn has_it_go_on(&mut self, number: u32, cx: &mut Context<Self>) {
        self.going_on.answered.insert(number, false);
        self.ask(Order::Start(number), Asked::GoOn(number));
        cx.notify();
    }

    /// The order did not arrive, so they are asked about again.
    pub(super) fn are_not_put_off(&mut self, tasks: &[u32]) {
        let answered = &mut self.going_on.answered;
        answered.retain(|number, _| !tasks.contains(number));
    }

    fn answers_what_broke_off(
        &mut self,
        they_go: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let up = self.going_on.up.take_if(|up| is_open(up));
        let Some(Up { tasks, .. }) = up else {
            return;
        };
        if they_go {
            for number in tasks {
                self.has_it_go_on(number, cx);
            }
        } else {
            let answered = tasks.iter().map(|number| (*number, false));
            self.going_on.answered.extend(answered);
            self.ask(Order::PutOff(tasks.clone()), Asked::PutOff(tasks));
        }
        self.to_the_box(window, cx);
        cx.notify();
    }

    /// What went on by itself, in a line.
    pub(super) fn what_went_on(&self, palette: Palette) -> Option<Div> {
        let went_on = self.tasks()?.went_on();
        let went_on: Vec<u32> = went_on.map(|one| one.task.number).collect();
        let says = words::went_on(&went_on)?;
        Some(said(says, palette.text))
    }

    /// The question about all that wait for a word, with its answers.
    pub(super) fn broke_off_card(&self, palette: Palette) -> Option<Div> {
        let up = self.going_on.up.as_ref()?;
        let waiting = self.going_on.waiting(self.tasks()?);
        let waiting: Vec<_> = waiting
            .filter(|(one, _)| up.tasks.contains(&one.task.number))
            .collect();
        let (_, first) = waiting.first()?;
        // What is true of all of them is said once.
        let is_one_reason = waiting.iter().all(|(_, why)| why == first);
        let together = is_one_reason.then(|| sent::quiet(words::why_not(first), palette));
        let rows = waiting.iter().take(NAMED).map(|(one, why)| {
            let title = one_line(&one.task.title, LINE_MAX);
            let named = format!("{}. {title}", one.task.number);
            v_flex()
                .child(div().typeset(Type::UI).child(named))
                .children((!is_one_reason).then(|| sent::quiet(words::why_not(why), palette)))
        });
        let more = waiting.len().checked_sub(NAMED).filter(|more| *more > 0);
        let more = more.map(|more| sent::quiet(format!("And {more} more."), palette));
        let (label, yes, no) = words::broke_off(waiting.len());
        let is_shut = !is_open(up);
        Some(
            v_flex()
                .flex_none()
                .p(space::S4)
                .gap(space::S3)
                .rounded(size::RADIUS)
                .bg(palette.surf)
                .border_1()
                .border_color(palette.warn)
                .child(
                    div()
                        .typeset(Type::LABEL)
                        .text_color(palette.warn)
                        .child(label),
                )
                .child(v_flex().gap(space::S2).children(rows).children(more))
                .children(together)
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(space::S3)
                        .child(
                            Button::new("broke-off-yes")
                                .label(yes)
                                .tooltip("The agent takes up its work where it was")
                                .primary()
                                .small()
                                .track_focus(&up.focus)
                                .disabled(is_shut)
                                .on_click(self.does(|this, window, cx| {
                                    this.answers_what_broke_off(true, window, cx);
                                })),
                        )
                        .child(
                            Button::new("broke-off-no")
                                .label(no)
                                .tooltip("Nothing is lost, and “Go on” stays beside each task")
                                .outline()
                                .small()
                                .disabled(is_shut)
                                .on_click(self.does(|this, window, cx| {
                                    this.answers_what_broke_off(false, window, cx);
                                })),
                        ),
                ),
        )
    }
}

fn is_open(up: &Up) -> bool {
    up.since.elapsed() >= OPENS_AFTER
}
