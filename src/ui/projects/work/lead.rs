//! The project's own page: its conversation with the coordinator, and the
//! tasks beside it.
//!
//! The conversation is a chat page like that of a task ([`TaskPage`]). Here
//! is what only it has: the tasks next to it, what the coordinator asks to
//! start, that everything was stopped, and what the project used.

use acton_ai::projects::work::TaskNow;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Pixels, div, px};

use super::task::{Shown, TaskPage, Top};
use super::{Board, words};
use crate::chat::Intent as ChatIntent;
use crate::tasks::COORDINATOR;
use crate::theme::{Palette, Type, Typeset as _, space};
use crate::trust::shown::one_line;
use crate::ui::check::said;
use crate::ui::choice::one_of;
use crate::ui::{scrolls, sent};

/// How wide a window is that has room for the tasks beside the conversation,
/// and how wide they are there.
const BESIDE_FROM: Pixels = px(1040.0);
const TASKS: Pixels = px(272.0);

impl Board {
    /// The conversation and the tasks, side by side or one at a time.
    pub(super) fn home(&self, window: Pixels, palette: Palette, cx: &App) -> Div {
        let is_beside = window >= BESIDE_FROM;
        let news = self.news.as_ref().map(|(says, wrong)| {
            let color = if *wrong { palette.warn } else { palette.ok };
            said(says.clone(), color)
        });
        let talks = is_beside || !self.shows_tasks;
        let tasks = is_beside || self.shows_tasks;
        let talk = talks.then(|| self.talk(palette, cx));
        let tasks = tasks.then(|| {
            let frame = if is_beside {
                div()
                    .flex_none()
                    .w(TASKS)
                    .pl(space::S5)
                    .border_l_1()
                    .border_color(palette.line)
            } else {
                div().flex_1().min_w_0()
            };
            let list = div()
                .id("project-tasks")
                .pr(space::S4)
                .child(self.list(is_beside, palette));
            scrolls::within(frame.min_h_0(), self.reveal.scrolled(), list)
        });
        v_flex()
            .size_full()
            .min_h_0()
            .gap(space::S4)
            .children(news)
            .children(self.what_went_on(palette))
            .children(self.command_card(palette))
            .children(self.broke_off_card(palette))
            .children((!is_beside).then(|| self.switch(palette)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(space::S5)
                    .children(talk)
                    .children(tasks),
            )
    }

    /// Which of the two is seen, where there is no room for both.
    fn switch(&self, palette: Palette) -> Div {
        let waits = self.tasks().map_or(0, |view| {
            let asks = |now: &TaskNow| matches!(now, TaskNow::Asks(_));
            view.tasks.iter().filter(|task| asks(&task.now)).count()
        });
        let asks = self.tasks().map_or(0, |view| view.asks.len());
        let way = |id: &'static str, name: String, tasks: bool| {
            let button = Button::new(id).label(name).small();
            one_of(button, self.shows_tasks == tasks, palette).on_click(self.does(
                move |this, _, cx| {
                    this.shows_tasks = tasks;
                    cx.notify();
                },
            ))
        };
        h_flex()
            .flex_none()
            .gap(space::S3)
            .child(way(
                "project-talk",
                words::with_count("Conversation", asks),
                false,
            ))
            .child(way("project-list", words::with_count("Tasks", waits), true))
    }

    /// The conversation, with its box under it.
    fn talk(&self, palette: Palette, cx: &App) -> Div {
        let column = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .gap(space::S4);
        let Some(page) = &self.lead else {
            return column;
        };
        let said = match &page.chat {
            Some(shown) => {
                let top = Top {
                    works: self.about_the_lead(shown),
                    merge: None,
                };
                self.transcript(COORDINATOR, shown, Some(top), false, palette, cx)
            }
            None => self.without_a_talk(page, palette),
        };
        column
            .child(div().flex_1().min_h_0().child(said))
            .child(self.under_the_talk(page, palette, cx))
    }

    /// What stands over the first turn: what this is for, and later who
    /// answers.
    fn about_the_lead(&self, shown: &Shown) -> String {
        let own = self.tasks().and_then(|view| view.coordinator.as_ref());
        let who = own.map(|own| {
            let provider = one_line(&own.provider, 60);
            own.agent.as_deref().map_or_else(
                || format!("You talk with {provider}."),
                |agent| format!("You talk with {} on {provider}.", one_line(agent, 60)),
            )
        });
        let is_new = shown.turns.is_empty() && !shown.is_working();
        let about = is_new.then(|| words::ABOUT_THE_LEAD.to_owned());
        let both = about.into_iter().chain(who);
        both.collect::<Vec<_>>().join(" ")
    }

    /// What stands in the place of a conversation that is not open.
    fn without_a_talk(&self, page: &TaskPage, palette: Palette) -> Div {
        let is_elsewhere = self.tasks().is_some_and(|view| {
            let own = view.coordinator.as_ref();
            own.is_some_and(|own| own.now == TaskNow::Elsewhere)
        });
        let trouble = page.trouble.clone();
        let trouble = trouble.or_else(|| is_elsewhere.then(|| words::LEAD_ELSEWHERE.to_owned()));
        let goes = self.asks_to_go(page, palette);
        let is_opening = trouble.is_none() && goes.is_none();
        let again = trouble.is_some().then(|| self.opens_again(COORDINATOR));
        v_flex()
            .gap(space::S4)
            .child(sent::quiet(words::ABOUT_THE_LEAD, palette))
            .children(is_opening.then(|| said(words::OPENING, palette.text)))
            .children(trouble.map(|why| said(why, palette.warn)))
            .children(goes)
            .children(again)
    }

    /// What asks the person something in the conversation, its box, and what
    /// the project used.
    fn under_the_talk(&self, page: &TaskPage, palette: Palette, cx: &App) -> Div {
        let view = self.tasks();
        let spending = view.map(|view| view.spending);
        let is_used_up = spending.is_some_and(|spending| spending.is_used_up());
        let used = spending.and_then(|spending| self.what_it_used(&spending, palette));
        let (over, under) = if is_used_up {
            (used, None)
        } else {
            (None, used)
        };
        let foot = v_flex().flex_none().gap(space::S3).children(over);
        let Some(shown) = &page.chat else {
            return foot
                .child(self.the_box(page, "Message the project", palette, cx))
                .children(under);
        };
        if !self.runs(COORDINATOR) {
            return foot
                .children(page.trouble.clone().map(|why| said(why, palette.warn)))
                .child(said(words::LEAD_CLOSED, palette.text))
                .child(self.opens_again(COORDINATOR))
                .children(under);
        }
        let is_stopped = view.is_some_and(|view| view.is_stopped);
        foot.children(page.trouble.clone().map(|why| said(why, palette.warn)))
            .children(self.start_card(palette))
            .children(self.above_the_box(COORDINATOR, shown, palette, cx))
            .children(is_stopped.then(|| said(words::STOPPED, palette.warn)))
            .children(self.working(shown, palette))
            .child(self.the_box(page, "Message the project", palette, cx))
            .children(under)
    }

    /// What it does now and for how long, with the way to stop its answer.
    /// The agents go on.
    fn working(&self, shown: &Shown, palette: Palette) -> Option<AnyElement> {
        let does = shown.turns.last()?.progress()?;
        let does = if self.tasks().is_some_and(|view| !view.asks.is_empty()) {
            "Waits for your answer".to_owned()
        } else {
            does
        };
        let row = h_flex()
            .gap(space::S4)
            .child(
                div()
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .child(does),
            )
            .child(
                Button::new("lead-stop")
                    .label("Stop answering")
                    .tooltip("The agents go on")
                    .outline()
                    .small()
                    .on_click(self.does(|this, _, _| this.send(COORDINATOR, ChatIntent::Stop))),
            );
        Some(row.into_any_element())
    }
}
