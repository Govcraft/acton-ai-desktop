//! The chat window.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::{IconName, Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, KeyBinding, SharedString, StyleRefinement, Subscription, Task,
    Window, actions, div, px,
};

use super::turns::{self, Turn};
use super::wordmark::wordmark;
use super::{format, transcript};
use crate::bridge::{Bridge, Intents};
use crate::chat::{ChatView, Intent};
use crate::engine::Shutdown;
use crate::scripted;
use crate::theme::{self, Palette, Type, Typeset as _, size, space};

actions!(
    chat,
    [
        /// Stop the turn in flight.
        StopTurn
    ]
);

/// The key context of the chat window, for its shortcuts.
const KEY_CONTEXT: &str = "Chat";

/// Registers the window's shortcuts. Call once, when the app starts.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", StopTurn, Some(KEY_CONTEXT))]);
}

/// The chat window.
///
/// It holds what the session last published, grouped into turns, and the
/// state of the two controls it owns itself: where the transcript is
/// scrolled to and what is typed in the input box.
pub struct ChatWindow {
    intents: Intents,
    shutdown: Option<Shutdown>,
    folder: SharedString,
    turns: Rc<[Turn]>,
    scroller: Entity<MessageScrollerState>,
    composer: Entity<TextareaState>,
    _feed: Task<()>,
    _composer_events: Subscription,
}

impl ChatWindow {
    /// Builds the window on its end of the bridge.
    pub fn new(
        bridge: Bridge,
        shutdown: Shutdown,
        folder: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Bridge { intents, mut feed } = bridge;
        let first: Rc<[Turn]> = turns::turns(&feed.latest()).into();

        let scroller = cx.new(|cx| MessageScrollerState::new(first.len(), cx));
        cx.observe(&scroller, |_, _, cx| cx.notify()).detach();

        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder("Message the model")
                .submit_on_enter(true)
        });
        let composer_events = cx.subscribe_in(
            &composer,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                    this.submit(window, cx);
                }
            },
        );
        composer.update(cx, |composer, cx| composer.focus(window, cx));

        // The one place the window listens to the actors. Each pass takes the
        // newest conversation, however many changes were published since the
        // last one.
        let feed = cx.spawn(async move |this, cx| {
            while feed.changed().await {
                let view = feed.latest();
                if this.update(cx, |this, cx| this.show(&view, cx)).is_err() {
                    break;
                }
            }
        });

        // Closing the window stops the actors first and quits when they have
        // stopped, so the window stays until then.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |this, cx| this.close(cx)).is_err()
        });

        Self {
            intents,
            shutdown: Some(shutdown),
            folder,
            turns: first,
            scroller,
            composer,
            _feed: feed,
            _composer_events: composer_events,
        }
    }

    fn is_working(&self) -> bool {
        self.turns.last().is_some_and(Turn::is_live)
    }

    /// Draws what the session published.
    fn show(&mut self, view: &ChatView, cx: &mut Context<Self>) {
        let turns: Rc<[Turn]> = turns::turns(view).into();
        let change = turns::Change::between(&self.turns, &turns);
        self.turns = turns;
        self.scroller.update(cx, |scroller, cx| match change {
            turns::Change::Replaced { count } => scroller.reset(count, cx),
            turns::Change::Grew { added, resized } => {
                if added > 0 {
                    let _ = scroller.append(added, cx);
                }
                if let Some(index) = resized {
                    let _ = scroller.remeasure_items(index..index + 1, cx);
                }
            }
        });
        cx.notify();
    }

    /// Sends what is typed as a question. While a turn is in flight the
    /// draft stays where it is.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_working() {
            return;
        }
        let text = self.composer.read(cx).value();
        if text.trim().is_empty() {
            return;
        }
        self.intents.send(Intent::Submit {
            text: text.to_string(),
        });
        self.composer
            .update(cx, |composer, cx| composer.set_value("", window, cx));
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if self.is_working() {
            self.intents.send(Intent::Stop);
        } else {
            cx.propagate();
        }
    }

    /// Stops everything behind the window, then quits. Asking twice does
    /// nothing more.
    fn close(&mut self, cx: &mut Context<Self>) {
        let Some(shutdown) = self.shutdown.take() else {
            return;
        };
        let stopped = shutdown.begin();
        cx.spawn(async move |_, cx| {
            stopped.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
        cx.notify();
    }

    fn title(&self) -> String {
        format::chat_title(
            self.turns
                .iter()
                .find_map(|turn| turn.question.as_ref())
                .map(|row| row.text.as_ref()),
        )
    }

    fn title_bar(&self, palette: Palette, cx: &Context<Self>) -> TitleBar {
        let this = cx.weak_entity();
        TitleBar::new()
            .on_close_window(move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.close(cx));
            })
            .child(wordmark(size::WORDMARK_SQUARE, palette.brand, palette.text))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .child(self.folder.clone()),
            )
    }

    fn sidebar(&self, palette: Palette) -> Div {
        v_flex()
            .w(size::SIDEBAR)
            .h_full()
            .flex_none()
            .p(space::S4)
            .gap(space::S3)
            .bg(palette.side)
            .border_r_1()
            .border_color(palette.line)
            .child(
                div()
                    .px(space::S3)
                    .pt(space::S3)
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .truncate()
                    .child(self.folder.clone()),
            )
            .child(
                v_flex()
                    .px(space::S4)
                    .py(space::S3)
                    .rounded(size::RADIUS)
                    .bg(palette.surf)
                    .border_1()
                    .border_color(palette.line)
                    .child(
                        div()
                            .typeset(Type::UI_STRONG)
                            .truncate()
                            .child(self.title()),
                    )
                    .child(
                        div()
                            .typeset(Type::META)
                            .text_color(palette.mute)
                            .child(format::turn_count(self.turns.len())),
                    ),
            )
    }

    fn header(&self, palette: Palette) -> Div {
        h_flex()
            .h(px(48.0))
            .flex_none()
            .px(space::S7)
            .gap(space::S5)
            .justify_between()
            .border_b_1()
            .border_color(palette.line)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .typeset(Type::HEADING)
                    .child(self.title()),
            )
            .child(
                div()
                    .flex_none()
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .child("scripted model · turns are not recorded yet"),
            )
    }

    /// What an empty chat shows: the name, where the app is and what answers.
    fn start(&self, palette: Palette) -> Div {
        v_flex()
            .px(space::S7)
            .py(space::S7)
            .gap(space::S5)
            .child(
                h_flex()
                    .items_start()
                    .gap(space::S4)
                    .child(wordmark(
                        size::WORDMARK_SQUARE_LARGE,
                        palette.brand,
                        palette.text,
                    ))
                    .child(
                        div()
                            .typeset(Type::META)
                            .text_color(palette.mute)
                            .child(env!("CARGO_PKG_VERSION")),
                    ),
            )
            .child(
                h_flex()
                    .gap(space::S3)
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(palette.text)
                            .child(self.folder.clone()),
                    )
                    .child("·")
                    .child(scripted::MODEL)
                    .child("·")
                    .child("scripted model, no network"),
            )
            .child(
                div()
                    .max_w(px(560.0))
                    .typeset(Type::BODY)
                    .text_color(palette.mute)
                    .child(
                        "This build answers from a script, so it needs no server and no key. \
                         Every answer still travels through the engine and its actors, a few \
                         words at a time.",
                    ),
            )
    }

    fn transcript(&self, palette: Palette) -> Div {
        let body = div().flex_1().min_h_0();
        if self.turns.is_empty() {
            return body.child(self.start(palette));
        }
        let turns = Rc::clone(&self.turns);
        body.child(
            MessageScroller::new(
                "transcript",
                self.scroller.clone(),
                move |index, window, cx| {
                    let margin = transcript::has_margin(window.viewport_size().width);
                    turns.get(index).map_or_else(
                        || div().into_any_element(),
                        |turn| transcript::turn(turn, margin, theme::palette(cx)),
                    )
                },
            )
            .with_list_style(StyleRefinement::default().px(space::S7).py(space::S6))
            .with_row_style(StyleRefinement::default().pb(space::S6)),
        )
    }

    fn composer(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let working = self.is_working();
        let button = if working {
            Button::new("stop")
                .label("Stop")
                .outline()
                .small()
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
        } else {
            Button::new("send")
                .icon(IconName::ArrowUp)
                .accessibility_label("Send")
                .tooltip("Send")
                .outline()
                .small()
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
        };
        v_flex()
            .flex_none()
            .px(space::S7)
            .py(space::S4)
            .gap(space::S3)
            .border_t_1()
            .border_color(palette.line)
            .child(
                h_flex()
                    .items_end()
                    .gap(space::S3)
                    .px(space::S4)
                    .py(space::S3)
                    .rounded(size::RADIUS)
                    .bg(palette.surf)
                    .border_1()
                    .border_color(palette.line)
                    .child(
                        div()
                            .flex_none()
                            .pb(space::S2)
                            .typeset(Type::PROMPT)
                            .text_color(palette.ink)
                            .child("›"),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Textarea::new(&self.composer)
                                .appearance(false)
                                .bordered(false)
                                .aria_label("Message the model"),
                        ),
                    )
                    .child(button),
            )
            .child(self.status(palette))
    }

    /// The status row: what answers, and what is happening now.
    fn status(&self, palette: Palette) -> Div {
        let now = if self.shutdown.is_none() {
            "Closing".to_owned()
        } else {
            self.turns
                .last()
                .map_or_else(turns::idle_hint, turns::Turn::status)
        };
        h_flex()
            .justify_between()
            .gap(space::S5)
            .typeset(Type::META)
            .text_color(palette.mute)
            .child(format!("{} · scripted model, no network", scripted::MODEL))
            .child(now)
    }
}

impl Render for ChatWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        v_flex()
            .size_full()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &StopTurn, _, cx| this.stop(cx)))
            .bg(palette.bg)
            .text_color(palette.text)
            .typeset(Type::UI)
            .child(self.title_bar(palette, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(self.sidebar(palette))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.header(palette))
                            .child(self.transcript(palette))
                            .child(self.composer(palette, cx)),
                    ),
            )
    }
}
