//! The window's root: what is shown before, and in place of, the chat.
//!
//! The window opens at once. While the engine starts it says so, with a
//! running time, and then becomes the chat. If no model can be started it
//! becomes the explanation of why.

use std::time::{Duration, Instant};

use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Entity, SharedString, Task, Window, div, px};

use super::wordmark::wordmark;
use super::{ChatWindow, SetupNeeded, chrome, format};
use crate::engine::{Opened, Opening, Shutdown, Starting};
use crate::setup::Problem;
use crate::theme::{self, Palette, Type, Typeset as _, size, space};

/// How often the running time of a start is drawn again.
const TICK: Duration = Duration::from_secs(1);

/// What the window shows.
enum Screen {
    /// The engine is starting.
    Starting {
        /// What is starting, as the window says it.
        what: SharedString,
        since: Instant,
        /// Waits for the engine. Dropping it stops the waiting.
        _engine: Task<()>,
        /// Draws the running time again every second.
        _clock: Task<()>,
    },
    Chat(Entity<ChatWindow>),
    Setup(Entity<SetupNeeded>),
}

/// The root view of the app's window.
pub struct Shell {
    folder: SharedString,
    screen: Screen,
}

impl Shell {
    /// Builds the window for an engine on its way, or for the reason there
    /// is none.
    pub fn new(opening: Opening, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let screen = match opening {
            Opening::Refused(problem) => Self::setup(&problem, window, cx),
            Opening::Starting(starting) => Self::starting(starting, window, cx),
        };
        Self {
            folder: chrome::folder_here(),
            screen,
        }
    }

    fn setup(problem: &Problem, window: &mut Window, cx: &mut Context<Self>) -> Screen {
        Screen::Setup(cx.new(|cx| SetupNeeded::new(problem, window, cx)))
    }

    fn starting(starting: Starting, window: &mut Window, cx: &mut Context<Self>) -> Screen {
        let Starting {
            source,
            engine,
            workers,
        } = starting;

        // Nothing of the app's own runs yet, so closing ends the app.
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            true
        });

        let engine = cx.spawn_in(window, async move |this, cx| {
            let opened = engine.opened().await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.screen = match opened {
                    Ok(Opened {
                        engine,
                        bridge,
                        using,
                    }) => {
                        let shutdown = Shutdown::new(engine, workers);
                        Screen::Chat(
                            cx.new(|cx| ChatWindow::new(bridge, shutdown, &using, window, cx)),
                        )
                    }
                    Err(problem) => Self::setup(&problem, window, cx),
                };
                cx.notify();
            });
        });
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });

        Screen::Starting {
            what: format::starting(source.as_deref(), chrome::home().as_deref()).into(),
            since: Instant::now(),
            _engine: engine,
            _clock: clock,
        }
    }

    /// The window while the engine starts. It is laid out like the window
    /// that explains a missing setup: the two are what there is to see
    /// before a chat.
    fn starting_screen(&self, what: &SharedString, elapsed: Duration, palette: Palette) -> Div {
        v_flex()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .typeset(Type::UI)
            .child(
                chrome::title_bar(self.folder.clone(), palette)
                    .on_close_window(|_, _, cx| cx.quit()),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .px(space::S7)
                    .py(space::S7)
                    .gap(space::S5)
                    .child(wordmark(
                        size::WORDMARK_SQUARE_LARGE,
                        palette.brand,
                        palette.text,
                    ))
                    .child(
                        h_flex()
                            .gap(space::S3)
                            .child(Spinner::new().small().color(palette.brand))
                            .child(div().typeset(Type::HEADING).child("Loading the model")),
                    )
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap(space::S3)
                            .typeset(Type::META)
                            .text_color(palette.mute)
                            .child(div().min_w_0().truncate().child(what.clone()))
                            .child("·")
                            .child(div().flex_none().child(format::clock(elapsed))),
                    )
                    .children(format::slow_start_note(elapsed).map(|note| {
                        div()
                            .max_w(px(560.0))
                            .typeset(Type::BODY)
                            .text_color(palette.mute)
                            .child(note)
                    })),
            )
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen: AnyElement = match &self.screen {
            Screen::Starting { what, since, .. } => self
                .starting_screen(what, since.elapsed(), theme::palette(cx))
                .into_any_element(),
            Screen::Chat(chat) => chat.clone().into_any_element(),
            Screen::Setup(setup) => setup.clone().into_any_element(),
        };
        div().size_full().child(screen)
    }
}
