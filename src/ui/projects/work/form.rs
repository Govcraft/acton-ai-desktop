//! A new task: who does it, what is to be done, and whether files may be
//! changed for it.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, FocusHandle, Focusable as _, SharedString, Subscription, Window,
};

use super::{Asked, Board, Draft, words};
use crate::tasks::Order;
use crate::theme::{Palette, space};
use crate::trust::shown::one_line;
use crate::ui::check::said;
use crate::ui::choice::one_of;
use crate::ui::kept_file::setting;
use crate::ui::projects::limit;

/// How many lines of the task are seen at once, and how many it grows to.
const LINES: usize = 6;
const LINES_MAX: usize = 400;

/// A task that is being typed.
pub(super) struct Form {
    agent: Option<Arc<str>>,
    writes: bool,
    /// Whether it gets a limit of its own, and that as it is typed.
    has_limit: bool,
    limit: limit::Fields,
    words: Entity<TextareaState>,
    /// Whether it is being handed out.
    under_way: bool,
    /// Why it was not.
    trouble: Option<String>,
    _events: Vec<Subscription>,
}

impl Form {
    /// The task as it is typed so far.
    pub(super) fn draft(&self, cx: &App) -> Draft {
        Draft {
            agent: self.agent.clone(),
            words: self.words.read(cx).value().to_string(),
            writes: self.writes,
            limit: self.has_limit.then(|| self.limit.typed(cx)),
        }
    }

    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        self.words.read(cx).focus_handle(cx)
    }

    /// It was not handed out, and why.
    pub(super) fn refused(&mut self, why: String) {
        self.under_way = false;
        self.trouble = Some(why);
    }
}

impl Board {
    /// Opens the form, with what was typed in it before.
    pub(super) fn begin_a_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.drafts.new.get(&self.key).cloned();
        let is_new = draft.is_none();
        let draft = draft.unwrap_or_default();
        let words = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(LINES, LINES_MAX)
                .placeholder("What is to be done, and how you will know that it is")
        });
        let mut events = vec![cx.subscribe(&words, |this, _, event, cx| {
            this.typed_in_the_form(event, cx);
        })];
        let limit = limit::Fields::new(window, cx);
        events.extend(limit.listen(Self::typed_in_the_form, cx));
        let has_limit = draft.limit.is_some();
        // One of its own begins with what the project gives each.
        let typed = draft.limit;
        let typed = typed.unwrap_or_else(|| limit::Typed::from(self.project.project.task_budget));
        limit.fill(typed, window, cx);
        words.update(cx, |field, cx| field.set_value(draft.words, window, cx));
        // An agent may have been taken off the team since.
        let agent = draft.agent.filter(|name| self.agents.contains(name));
        // Where the person named one agent for the project, that is the one.
        let agent = agent.or_else(|| match &*self.agents {
            [only] if is_new && self.project.project.team.is_some() => Some(Arc::clone(only)),
            _ => None,
        });
        let form = Form {
            agent,
            writes: draft.writes,
            has_limit,
            limit,
            words,
            under_way: false,
            trouble: None,
            _events: events,
        };
        window.focus(&form.focus(cx), cx);
        self.form = Some(form);
        self.news = None;
        self.reveal.rewind();
        cx.notify();
    }

    fn typed_in_the_form(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change)
            && let Some(form) = &mut self.form
        {
            form.trouble = None;
            cx.notify();
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Form), cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut().filter(|form| !form.under_way) {
            form.trouble = None;
            change(form);
            cx.notify();
        }
    }

    fn hand_out(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|form| !form.under_way) else {
            return;
        };
        let Draft {
            agent,
            words,
            writes,
            limit,
        } = form.draft(cx);
        let words = words.trim();
        let limit = limit.map(|_| form.limit.read(cx)).transpose();
        if words.is_empty() {
            form.trouble = Some(words::NO_WORDS.to_owned());
        } else if let Err(why) = limit {
            form.trouble = Some(why.to_owned());
        } else if let Ok(limit) = limit {
            form.under_way = true;
            form.trouble = None;
            let words = Arc::from(words);
            let order = Order::HandOut {
                agent,
                words,
                writes,
                limit,
            };
            self.ask(order, Asked::HandOut);
        }
        cx.notify();
    }

    pub(super) fn form(&self, form: &Form, palette: Palette) -> Div {
        let nobody = std::iter::once((None, "No agent in particular".to_owned()));
        let agents = self.agents.iter();
        let agents = agents.map(|name| (Some(Arc::clone(name)), one_line(name, 60)));
        let who = nobody
            .chain(agents)
            .enumerate()
            .map(|(nth, (agent, says))| {
                let button = Button::new(("task-agent", nth)).label(says).small();
                one_of(button, form.agent == agent, palette).on_click(self.does(
                    move |this, _, cx| {
                        this.change(|form| form.agent.clone_from(&agent), cx);
                    },
                ))
            });
        let may = |id: &'static str, says: &'static str, writes: bool| {
            let button = Button::new(id).label(says).small();
            one_of(button, form.writes == writes, palette).on_click(
                self.does(move |this, _, cx| this.change(|form| form.writes = writes, cx)),
            )
        };
        let has_worktrees = self.project.project.worktrees
            && self.tasks().is_none_or(|view| view.no_worktrees.is_none());
        let files = match (form.writes, has_worktrees) {
            (true, true) => words::WRITES,
            (true, false) => words::WRITES_HERE,
            (false, _) => words::LOOKS,
        };
        v_flex()
            .gap(space::S6)
            .child(setting(
                "WHAT IS TO BE DONE",
                "The agent gets this, what the project says to everybody, and the files.",
                Textarea::new(&form.words).aria_label("What is to be done"),
                palette,
            ))
            .child(setting(
                "WHO DOES IT",
                "An agent works on the model and with the tools it is set up with. Without one, \
                 the first model of your setup does it.",
                h_flex().flex_wrap().gap(space::S3).children(who),
                palette,
            ))
            .child(setting(
                "FILES",
                files,
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(may("task-writes", "May change files", true))
                    .child(may("task-looks", "Only looks", false)),
                palette,
            ))
            .child(setting(
                "MOST IT MAY USE",
                "What all tasks of the project may use together holds too. You can raise it while \
                 the agent works.",
                self.limits(form, palette),
                palette,
            ))
    }

    /// What the task may use: as much as each of the project's, or its own.
    fn limits(&self, form: &Form, palette: Palette) -> Div {
        let usual = limit::says(self.project.project.task_budget);
        let way = |id: &'static str, says: String, has_limit: bool| {
            let button = Button::new(id).label(says).small();
            one_of(button, form.has_limit == has_limit, palette).on_click(
                self.does(move |this, _, cx| this.change(|form| form.has_limit = has_limit, cx)),
            )
        };
        v_flex()
            .gap(space::S3)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(way(
                        "task-usual-limit",
                        format!("As every task here: {usual}"),
                        false,
                    ))
                    .child(way("task-own-limit", "A limit of its own".to_owned(), true)),
            )
            .children(
                form.has_limit
                    .then(|| form.limit.row("the task", form.under_way)),
            )
    }

    /// What stays in sight under the form.
    pub(super) fn forms_foot(&self, form: &Form, palette: Palette, cx: &App) -> Div {
        let is_empty = form.words.read(cx).value().trim().is_empty();
        let label: SharedString = if form.under_way {
            "Handing it out…".into()
        } else {
            "Hand it out".into()
        };
        v_flex()
            .gap(space::S3)
            .children(form.trouble.clone().map(|why| said(why, palette.warn)))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(
                        Button::new("task-hand-out")
                            .label(label)
                            .primary()
                            .small()
                            .disabled(form.under_way || is_empty)
                            .on_click(self.does(|this, _, cx| this.hand_out(cx))),
                    )
                    .child(
                        Button::new("task-not-now")
                            .label("Back to the project")
                            .ghost()
                            .small()
                            .on_click(self.does(|this, window, cx| {
                                this.step_back(window, cx);
                            })),
                    ),
            )
    }
}
