//! The question whether an agent that came with a project may be used, in
//! the place of its line on the page.
//!
//! The question, and what the agent would answer on and may use, are in the
//! window's words. The file's text is set apart in a box: whoever wrote the
//! project wrote it, and it may say anything. Only the card's own buttons
//! answer.

use std::time::Instant;

use acton_ai::agents::{AgentList, AgentSource, FoundAgent};
use acton_ai::agreements::{Answer, FileShown};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Pixels, ScrollHandle, SharedString, Window, div, px};

use super::{AgentsPage, words};
use crate::agents::state::Change;
use crate::chat::state::OPENS_AFTER;
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown::one_line;
use crate::ui::{chrome, guidance, reading, sent};

/// The card, as the page brings it into view.
pub(super) const CARD: &str = "asking";

/// What of the window's height the card needs besides the file's text.
const BESIDE_THE_TEXT: Pixels = px(430.0);

/// What a line about news takes of that.
const NEWS_LINE: Pixels = px(30.0);

/// The question that is open.
pub(super) struct Asking {
    /// The agent it is about.
    name: String,
    /// The file as the card shows it. The answer is about this and nothing
    /// else.
    pub(super) shown: FileShown,
    /// Since when. The buttons open a moment later, so that nobody presses
    /// one that has just appeared where they were about to click.
    since: Instant,
    read: ScrollHandle,
    /// What the card says first: that the file has become another one, or
    /// that an answer was not kept.
    pub(super) news: Option<String>,
}

impl Asking {
    fn about(found: &FoundAgent) -> Self {
        Self {
            name: found.agent.name.clone(),
            shown: found.shown.clone(),
            since: Instant::now(),
            read: ScrollHandle::new(),
            news: None,
        }
    }

    /// How far the text was read.
    pub(super) const fn read_to(&self) -> &ScrollHandle {
        &self.read
    }

    /// The question that is right for what is there now: the same one, one
    /// about the file as it has become, or none.
    pub(super) fn after(self, list: &AgentList) -> Option<Self> {
        let is_same = |found: &&FoundAgent| found.shown == self.shown;
        if list.iter().any(|found| is_same(&found)) {
            return Some(self);
        }
        let mut now = list.iter();
        let now = now.find(|found| {
            found.shown.path == self.shown.path
                || found.source == AgentSource::Project && found.agent.name == self.name
        })?;
        (!now.standing.in_force()).then(|| Self {
            news: Some(words::IS_ANOTHER.to_owned()),
            ..Self::about(now)
        })
    }
}

impl AgentsPage {
    /// Opens the question about `shown`.
    pub(super) fn ask(&mut self, found: &FoundAgent, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = Some(Asking::about(found));
        self.removing = None;
        self.news = None;
        self.reveal.show(CARD);
        self.open_in_time(cx);
        // Nothing has the keyboard that could answer.
        window.focus(&self.rest, cx);
    }

    /// Comes from the chat to the question about `found`.
    pub(in crate::ui) fn ask_about(
        &mut self,
        found: &FoundAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What is being typed stays in front. The question is asked from
        // the list after that.
        if self.editing.is_none() {
            self.ask(found, window, cx);
        }
    }

    /// Draws now, and again when the question can be answered.
    pub(super) fn open_in_time(&self, cx: &mut Context<Self>) {
        cx.notify();
        if self.asking.is_some() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(OPENS_AFTER).await;
                // Fails only when the window has closed.
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }

    /// Has what the person said about `shown` kept.
    fn answer(&mut self, shown: FileShown, answer: Answer, cx: &mut Context<Self>) {
        self.changing = Some(self.intents.make(Change::Answer(shown, answer)));
        self.news = None;
        cx.notify();
    }

    /// What is done about an agent the person can answer for: look at it, or
    /// leave it out again.
    pub(super) fn answer_button(
        &self,
        found: &FoundAgent,
        name: &str,
        cx: &Context<Self>,
    ) -> Option<Button> {
        let is_used = found.standing.in_force();
        if is_used && found.source == AgentSource::Own {
            return None;
        }
        let id = SharedString::from(format!("agent-answer-{name}"));
        let button = Button::new(id).small().disabled(self.changing.is_some());
        Some(if is_used {
            let shown = found.shown.clone();
            button
                .label("Leave out")
                .accessibility_label(format!("Leave out {name}"))
                .ghost()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.answer(shown.clone(), Answer::LeaveOut, cx);
                }))
        } else {
            let found = found.clone();
            button
                .label("Look at it")
                .accessibility_label(format!("Look at {name}"))
                .outline()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ask(&found, window, cx);
                }))
        })
    }

    /// The question about `found`, in the place of its line.
    pub(super) fn card(
        &self,
        asking: &Asking,
        found: &FoundAgent,
        palette: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        // On a low window the file's text gives way, never the answers.
        let news_line = asking.news.as_ref().map_or(Pixels::ZERO, |_| NEWS_LINE);
        let left = window.viewport_size().height - BESIDE_THE_TEXT - news_line;
        let tallest = left.clamp(size::READING_LEAST, size::READING);
        let ready = asking.since.elapsed() >= OPENS_AFTER && self.changing.is_none();
        let answers = [
            (
                "agent-use",
                "Use in this project",
                Answer::Use,
                Some(&self.first),
            ),
            ("agent-leave", "Leave out", Answer::LeaveOut, None),
        ];
        let buttons = answers.map(|(id, text, answer, focus)| {
            let shown = asking.shown.clone();
            Button::new(id)
                .label(text)
                .outline()
                .small()
                .disabled(!ready)
                .when_some(focus, |button, focus| button.track_focus(focus))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.answer(shown.clone(), answer, cx);
                }))
        });
        let home = chrome::home();
        let (answers_on, is_there) = words::answers_on(&found.agent, &self.there);
        let line = |says: String| sent::quiet(says, palette);
        let news = asking.news.clone();
        let card = v_flex()
            .p(space::S4)
            .gap(space::S3)
            .rounded(size::RADIUS)
            .bg(palette.surf)
            .border_1()
            .border_color(palette.warn)
            .child(
                div()
                    .typeset(Type::UI_STRONG)
                    .child(words::question(&found.agent, found.standing)),
            )
            .children(news.map(|says| line(says).text_color(palette.warn)))
            .child(
                div()
                    .typeset(Type::META)
                    .child(SharedString::from(guidance::place(
                        &found.shown,
                        home.as_deref(),
                    ))),
            )
            .child(
                div()
                    .typeset(Type::UI)
                    .child(one_line(&found.agent.description, words::LINE_MAX)),
            )
            .child(line(answers_on).when(!is_there, |line| line.text_color(palette.warn)))
            .child(line(words::may_use(&found.agent)))
            .children(reading::file(
                "agent-asked-text",
                format!("agent-{}", found.shown.content_hash),
                &found.text,
                div().max_h(tallest),
                &asking.read,
                palette,
            ))
            .child(
                h_flex().flex_wrap().gap(space::S3).children(buttons).child(
                    Button::new("agent-later")
                        .label("Not now")
                        .ghost()
                        .small()
                        .disabled(self.changing.is_some())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.step_back(window, cx);
                        })),
                ),
            )
            .child(line(words::CONSEQUENCE.to_owned()));
        self.reveal.part(CARD, card)
    }
}
