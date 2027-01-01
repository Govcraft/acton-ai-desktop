//! What tasks used and what they may: how it is said, and the way to let a
//! task or the project use more.

use acton_ai::accounting::Allowance;
use acton_ai::projects::work::{Spending, TaskView};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FocusHandle, Subscription, Window};

use super::{Asked, Board, FromBoard, Part, words};
use crate::tasks::{Done, NotDone, Order};
use crate::theme::{Palette, space};
use crate::ui::check::said;
use crate::ui::kept_file::setting;
use crate::ui::projects::limit;
use crate::ui::sent;

/// The new limit of a task, as it is typed.
pub(super) struct Raising {
    number: u32,
    limit: limit::Fields,
    under_way: bool,
    trouble: Option<String>,
    _events: [Subscription; 2],
}

impl Raising {
    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        self.limit.focus(cx)
    }
}

/// Whether a task can do no more before its own limit is raised.
pub(super) fn is_wanted(view: &TaskView) -> bool {
    view.spending.is_used_up() && !view.task.stage.is_over()
}

impl Board {
    /// Opens the page of a task with the fields for its limit.
    pub(super) fn raise(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        let is_shown = self.task.as_ref().is_some_and(|page| page.number == number);
        if !is_shown {
            self.show_task(number, window, cx);
        }
        let set_aside = self.set_aside.take();
        if let Some(raising) = set_aside.filter(|raising| raising.number == number) {
            window.focus(&raising.focus(cx), cx);
            self.raising = Some(raising);
            cx.notify();
            return;
        }
        let Some(view) = self.task_now(number) else {
            return;
        };
        let typed = limit::Typed::from(view.spending.budget);
        let limit = limit::Fields::new(window, cx);
        limit.fill(typed, window, cx);
        let events = limit.listen(Self::typed_of_a_limit, cx);
        window.focus(&limit.focus(cx), cx);
        self.raising = Some(Raising {
            number,
            limit,
            under_way: false,
            trouble: None,
            _events: events,
        });
        cx.notify();
    }

    fn typed_of_a_limit(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::PressEnter { .. }) {
            self.set_the_limit(cx);
        } else if matches!(event, InputEvent::Change)
            && let Some(raising) = &mut self.raising
        {
            raising.trouble = None;
            cx.notify();
        }
    }

    fn set_the_limit(&mut self, cx: &mut Context<Self>) {
        let raising = self.raising.as_mut();
        let Some(raising) = raising.filter(|raising| !raising.under_way) else {
            return;
        };
        match raising.limit.read(cx) {
            Ok(limit) => self.has_limit(Some(limit)),
            Err(why) => raising.trouble = Some(why.to_owned()),
        }
        cx.notify();
    }

    /// Asks for the task on the page to have this limit, or the usual one.
    fn has_limit(&mut self, limit: Option<Allowance>) {
        if let Some(raising) = &mut self.raising {
            raising.under_way = true;
            raising.trouble = None;
            let number = raising.number;
            self.ask(Order::Limit(number, limit), Asked::Limit(number));
        }
    }

    /// What came of a new limit.
    pub(super) fn limited(
        &mut self,
        number: u32,
        came: Result<Done, NotDone>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_it = |raising: &&mut Raising| raising.number == number;
        let Err(why) = came else {
            self.set_aside = None;
            if self.raising.as_mut().filter(is_it).is_some() {
                self.leave_the_limit(window, cx);
            }
            return;
        };
        let why = words::not_done(&why);
        if let Some(raising) = self.raising.as_mut().filter(is_it) {
            raising.under_way = false;
            raising.trouble = Some(why);
            return;
        }
        // The agent asked something meanwhile, and the fields made room for
        // that. The reason is said where the person looks now.
        if let Some(aside) = self.set_aside.as_mut().filter(is_it) {
            aside.under_way = false;
            aside.trouble = Some(why.clone());
        }
        let says = format!("The limit of task {number} was not changed. {why}");
        match self.page_mut(number) {
            Some(page) => page.trouble = Some(says),
            None => self.tell(says, true),
        }
    }

    /// Puts the fields away.
    pub(super) fn leave_the_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.raising = None;
        let focus = self.focus(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// The fields for the limit of a task, in place of its message box.
    pub(super) fn raises(&self, raising: &Raising, palette: Palette) -> Div {
        let view = self.task_now(raising.number);
        let used = view.and_then(|view| limit::used(&view.spending));
        // The way back from a limit of its own.
        let usual = view
            .is_some_and(|view| view.task.budget.is_some())
            .then(|| {
                let usual = limit::says(self.project.project.task_budget);
                Button::new("limit-usual")
                    .label(format!("As every task here: {usual}"))
                    .outline()
                    .small()
                    .disabled(raising.under_way)
                    .on_click(self.does(|this, _, cx| {
                        this.has_limit(None);
                        cx.notify();
                    }))
            });
        let used = used.map(|used| sent::quiet(format!("So far: {used}."), palette));
        v_flex()
            .gap(space::S3)
            .children(raising.trouble.clone().map(|why| said(why, palette.warn)))
            .child(setting(
                "MOST THIS TASK MAY USE",
                "It counts from the first message on, and at once. Leave both empty for no limit \
                 of its own.",
                raising.limit.row("this task", raising.under_way),
                palette,
            ))
            .children(used)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(
                        Button::new("limit-set")
                            .label("Set the limit")
                            .primary()
                            .small()
                            .disabled(raising.under_way)
                            .on_click(self.does(|this, _, cx| this.set_the_limit(cx))),
                    )
                    .children(usual)
                    .child(
                        Button::new("limit-back")
                            .label("Back")
                            .outline()
                            .small()
                            .disabled(raising.under_way)
                            .on_click(self.does(Self::leave_the_limit)),
                    ),
            )
    }

    /// Which limits keep a task from going on, with the way to raise each.
    pub(super) fn limits_used_up(&self, view: &TaskView, palette: Palette) -> Option<Div> {
        if view.task.stage.is_over() {
            return None;
        }
        let number = view.task.number;
        let own = is_wanted(view).then(|| {
            let raises = Button::new("limit-raise")
                .label("Raise its limit…")
                .outline()
                .small()
                .on_click(self.does(move |this, window, cx| this.raise(number, window, cx)));
            used_up("This task", &view.spending, raises, palette)
        });
        let whole = self.tasks().map(|project| project.spending);
        let whole = whole.filter(Spending::is_used_up);
        let whole = whole.map(|spending| self.project_is_used_up(&spending, palette));
        let all: Vec<_> = own.into_iter().chain(whole).collect();
        (!all.is_empty()).then(|| v_flex().gap(space::S3).children(all))
    }

    /// What all tasks of the project used, under its conversation.
    pub(super) fn what_it_used(&self, spending: &Spending, palette: Palette) -> Option<Div> {
        if spending.is_used_up() {
            return Some(self.project_is_used_up(spending, palette));
        }
        let used = limit::used(spending)?;
        Some(sent::quiet(
            format!("{used} by the whole project."),
            palette,
        ))
    }

    fn project_is_used_up(&self, spending: &Spending, palette: Palette) -> Div {
        let raises = Button::new("limit-of-all")
            .label("Raise the project's limit…")
            .outline()
            .small()
            .on_click(self.does(|_, _, cx| cx.emit(FromBoard::ChangesProject(Part::Limits))));
        used_up("The project", spending, raises, palette)
    }
}

fn used_up(who: &str, spending: &Spending, raises: Button, palette: Palette) -> Div {
    let figures = limit::figures(spending).unwrap_or_default();
    v_flex()
        .gap(space::S2)
        .child(said(
            format!("{who} has used up its limit: {figures}. Raise it to go on."),
            palette.warn,
        ))
        .child(h_flex().child(raises))
}
