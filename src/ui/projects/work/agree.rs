//! The question whether a command that the project's file names may check
//! work. A file can come from anywhere, so the person sees the command before
//! it runs.
//!
//! It stands with the other questions over the conversation and the tasks.
//! Nothing answers it but its own buttons, which open a moment after it came.

use std::path::PathBuf;
use std::time::Instant;

use acton_ai::projects::work::CheckCommand;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FocusHandle, Window, div};

use super::{Asked, Board};
use crate::chat::state::OPENS_AFTER;
use crate::tasks::Order;
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::ui::calls::block;
use crate::ui::check::said;
use crate::ui::projects::check_words;
use crate::ui::projects::words::place_of;
use crate::ui::{chrome, scrolls, sent};

/// What the person is asked about the commands.
#[derive(Default)]
pub(super) struct Agreeing {
    /// What they have answered about, until the engine's list says so too.
    answered: Vec<(PathBuf, String)>,
    /// The question that is up.
    up: Option<Up>,
}

/// One command, with each folder that it is for.
struct Up {
    command: String,
    checks: Vec<CheckCommand>,
    since: Instant,
    /// The first answer.
    focus: FocusHandle,
}

impl Up {
    fn is_open(&self) -> bool {
        self.since.elapsed() >= OPENS_AFTER
    }
}

impl Board {
    /// Puts the question up, or takes it away when nothing is left to ask.
    pub(super) fn follow_the_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answered = &self.agreeing.answered;
        let open = self.view.checks_to_ask_about(&self.key);
        let open = open.filter(|check| {
            let mut answered = answered.iter();
            !answered.any(|(folder, command)| *folder == check.folder && *command == check.command)
        });
        let open: Vec<CheckCommand> = open.cloned().collect();
        let first = open.first().map(|check| check.command.clone());
        let checks: Vec<_> = open
            .into_iter()
            .filter(|check| Some(&check.command) == first.as_ref())
            .collect();
        let before = self.agreeing.up.as_ref();
        if before.map_or(&[][..], |up| &up.checks) == checks {
            return;
        }
        let Some(command) = first else {
            let gone = self.agreeing.up.take();
            if gone.is_some_and(|up| up.focus.is_focused(window)) {
                self.to_the_box(window, cx);
            }
            return;
        };
        let focus = before.map_or_else(|| cx.focus_handle(), |up| up.focus.clone());
        self.agreeing.up = Some(Up {
            command,
            checks,
            since: Instant::now(),
            focus,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENS_AFTER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Takes the keyboard to the question, and says whether it did. What
    /// comes after it has the keyboard next: another question, or the box.
    pub(super) fn go_to_a_command(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(up) = self.agreeing.up.as_ref().filter(|_| !self.has_begun()) else {
            return false;
        };
        let others = [self.what_broke_off_at(), self.start_at(cx)];
        let mut others = others.iter().flatten();
        if up.focus.is_focused(window) {
            if others.next().is_some() {
                return false;
            }
            window.focus(&self.focus(cx), cx);
            return true;
        }
        if others.any(|other| other.is_focused(window)) {
            return false;
        }
        window.focus(&up.focus, cx);
        true
    }

    fn answers_a_command(&mut self, agrees: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Up { checks, .. }) = self.agreeing.up.take_if(|up| up.is_open()) else {
            return;
        };
        for check in checks {
            let answered = (check.folder.clone(), check.command.clone());
            self.agreeing.answered.push(answered.clone());
            let order = Order::AnswerCheck { check, agrees };
            self.ask(order, Asked::Agree(answered));
        }
        self.follow_the_commands(window, cx);
        self.to_the_box(window, cx);
        cx.notify();
    }

    /// The answer did not arrive, so they are asked again.
    pub(super) fn is_not_agreed(&mut self, which: &(PathBuf, String)) {
        self.agreeing.answered.retain(|answered| answered != which);
    }

    /// The question about one command, with its answers.
    pub(super) fn command_card(&self, palette: Palette) -> Option<Div> {
        let up = self.agreeing.up.as_ref()?;
        let home = chrome::home();
        let places = up.checks.iter();
        let places = places.map(|check| place_of(&check.folder, home.as_deref()));
        let places = places.collect::<Vec<_>>().join(", ");
        let is_unconfined = self.view.is_unconfined();
        let means = check_words::means(is_unconfined);
        let means = if is_unconfined {
            said(means, palette.warn)
        } else {
            sent::quiet(means, palette)
        };
        let is_shut = !up.is_open();
        // All of it: what is cut off could be what matters.
        let command = block("check-command", &up.command);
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
                        .child("MAY THIS COMMAND CHECK THE WORK?"),
                )
                .child(
                    div()
                        .typeset(Type::UI)
                        .child(check_words::asks(&places)),
                )
                .child(scrolls::short("check-command-all", size::QUESTION, command))
                .child(means)
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(space::S3)
                        .child(
                            Button::new("check-command-yes")
                                .label("Use it")
                                .primary()
                                .small()
                                .track_focus(&up.focus)
                                .disabled(is_shut)
                                .on_click(self.does(|this, window, cx| {
                                    this.answers_a_command(true, window, cx);
                                })),
                        )
                        .child(
                            Button::new("check-command-no")
                                .label("Don't use it")
                                .tooltip("The work is not checked with it. You can allow it later, where you change the project")
                                .outline()
                                .small()
                                .disabled(is_shut)
                                .on_click(self.does(|this, window, cx| {
                                    this.answers_a_command(false, window, cx);
                                })),
                        ),
                ),
        )
    }
}
