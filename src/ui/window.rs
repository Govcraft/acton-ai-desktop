//! The chat window.

use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::{IconName, Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, EventEmitter, KeyBinding, PathPromptOptions, SharedString,
    StyleRefinement, Subscription, Task, Window, actions, div, px,
};

use super::account::{AccountPanel, InUse, Picked};
use super::calls::{CallKey, Tooling};
use super::turns::{self, Turn};
use super::wordmark::wordmark;
use super::{chrome, format, transcript};
use crate::account::{AccountBridge, Choice};
use crate::bridge::{Bridge, Intents};
use crate::chat::{Answer, ApprovalId, ChatView, Intent};
use crate::engine::Shutdown;
use crate::setup::{Using, Via};
use crate::theme::{self, Palette, Type, Typeset as _, size, space};
use crate::trust::Tools;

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

/// The person picked a folder for the model's tools to work in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderChosen(pub std::path::PathBuf);

impl EventEmitter<FolderChosen> for ChatWindow {}

/// The person picked what answers, and said so again if that ends a chat
/// with messages in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelChosen(pub Choice);

impl EventEmitter<ModelChosen> for ChatWindow {}

/// The chat window.
///
/// It holds what the session last published, grouped into turns, and the
/// state of the two controls it owns itself: where the transcript is
/// scrolled to and what is typed in the input box.
pub struct ChatWindow {
    intents: Intents,
    shutdown: Option<Shutdown>,
    folder: SharedString,
    /// The model in use and where it is from, as the status row shows it.
    using: SharedString,
    /// What an empty chat says about that model.
    start_note: &'static str,
    /// The tools the model has.
    tools: Tools,
    /// Where a tool call runs, as the question about one says it.
    place: SharedString,
    /// The tool calls the person opened.
    opened: HashSet<CallKey>,
    /// The tool calls the person asked to see all of, however long.
    whole: HashSet<CallKey>,
    /// Where the person signs in with ChatGPT and picks one of their
    /// plan's models.
    account: Option<Entity<AccountPanel>>,
    /// What the person picked to answer with, while the window asks
    /// whether to end this chat for it.
    asking: Option<Choice>,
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
        using: &Using,
        tools: Tools,
        account: Option<&AccountBridge>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Bridge { intents, mut feed } = bridge;
        let account = account.map(|account| {
            let in_use = match using.via {
                Via::Plan => InUse::Plan(using.model.clone()),
                Via::Script | Via::Provider { .. } => InUse::Other,
            };
            let panel = cx.new(|cx| AccountPanel::new(account, in_use, cx));
            cx.subscribe(&panel, |this, _, Picked(choice), cx| {
                this.picked(choice.clone(), cx);
            })
            .detach();
            panel
        });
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
            // The folder the window names is the one the tools work in.
            folder: match &tools {
                Tools::On { folder, .. } => {
                    format::folder(folder, chrome::home().as_deref()).into()
                }
                Tools::Off(_) => chrome::folder_here(),
            },
            using: format::using(using, chrome::home().as_deref()).into(),
            start_note: format::start_note(using),
            place: format::place(&tools, chrome::home().as_deref()).into(),
            tools,
            opened: HashSet::new(),
            whole: HashSet::new(),
            account,
            asking: None,
            turns: first,
            scroller,
            composer,
            _feed: feed,
            _composer_events: composer_events,
        }
    }

    /// Hands over the engine's stop, for whoever replaces this chat with
    /// another. The window says it is closing from then on.
    pub(super) fn take_shutdown(&mut self, cx: &mut Context<Self>) -> Option<Shutdown> {
        cx.notify();
        self.shutdown.take()
    }

    /// Asks the person for a folder and tells whoever listens which one
    /// they picked. Nothing changes if they pick none.
    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use this folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(folders))) = picked.await else {
                return;
            };
            let Some(folder) = folders.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |_, cx| cx.emit(FolderChosen(folder)));
        })
        .detach();
    }

    /// The person picked what answers. A new model is a new engine and a
    /// new chat, and turns are not saved: a chat with messages in it is
    /// only ended when the person says so once more.
    fn picked(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if self.turns.is_empty() {
            cx.emit(ModelChosen(choice));
        } else {
            self.asking = Some(choice);
            cx.notify();
        }
    }

    /// The person's answer to whether this chat ends for the model they
    /// picked.
    fn settle(&mut self, start: bool, cx: &mut Context<Self>) {
        let Some(choice) = self.asking.take() else {
            return;
        };
        if start {
            cx.emit(ModelChosen(choice));
        }
        cx.notify();
    }

    /// The question whether to end this chat, with its two answers. Only
    /// its own buttons answer it, as with a question about a tool call.
    fn new_chat_question(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let choice = self.asking.as_ref()?;
        Some(
            h_flex()
                .flex_none()
                .flex_wrap()
                .mx(space::S7)
                .mb(space::S3)
                .px(space::S4)
                .py(space::S3)
                .gap(space::S4)
                .justify_between()
                .rounded(size::RADIUS)
                .bg(palette.surf)
                .border_1()
                .border_color(palette.warn)
                .child(
                    div()
                        .min_w_0()
                        .typeset(Type::UI)
                        .child(format::new_chat_question(choice)),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .gap(space::S3)
                        .child(
                            Button::new("new-chat-start")
                                .label("Start a new chat")
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| this.settle(true, cx))),
                        )
                        .child(
                            Button::new("new-chat-keep")
                                .label("Keep this chat")
                                .outline()
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| this.settle(false, cx))),
                        ),
                ),
        )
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

    /// Opens a tool call, or closes it again.
    pub(super) fn toggle(&mut self, call: CallKey, turn: usize, cx: &mut Context<Self>) {
        if !self.opened.remove(&call) {
            self.opened.insert(call);
        }
        self.resized(turn, cx);
    }

    /// Shows all of a tool call's long parts, or shortens them again.
    pub(super) fn unfold(&mut self, call: CallKey, turn: usize, cx: &mut Context<Self>) {
        if !self.whole.remove(&call) {
            self.whole.insert(call);
        }
        self.resized(turn, cx);
    }

    /// A turn is drawn taller or shorter than it was.
    fn resized(&mut self, turn: usize, cx: &mut Context<Self>) {
        let index = turn.saturating_sub(1);
        self.scroller.update(cx, |scroller, cx| {
            let _ = scroller.remeasure_items(index..index + 1, cx);
        });
        cx.notify();
    }

    /// Sends the person's answer to the question it was given for. Only
    /// pressing one of the question's own buttons gets here. Nothing typed
    /// in the message box answers a question: Enter there sends a message
    /// or does nothing. The buttons can be reached with Tab and pressed
    /// from the keyboard, which is as deliberate as a click, and no button
    /// has the focus when a question appears.
    pub(super) fn answer(
        &mut self,
        approval: ApprovalId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.intents.send(Intent::Answer { approval, answer });
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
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
        chrome::title_bar(self.folder.clone(), palette).on_close_window(move |_, _, cx| {
            let _ = this.update(cx, |this, cx| this.close(cx));
        })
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
            .child(div().flex_1().min_h_0())
            .children(self.account.clone().map(|panel| {
                div()
                    .flex_none()
                    .px(space::S3)
                    .pt(space::S4)
                    .pb(space::S3)
                    .border_t_1()
                    .border_color(palette.line)
                    .child(panel)
            }))
    }

    fn header(&self, palette: Palette, cx: &Context<Self>) -> Div {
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
            .child(self.tools_note(palette, cx))
    }

    /// Where the model's tools work, or why it has none and how to give it
    /// some.
    fn tools_note(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let note = h_flex().gap(space::S4).items_center().typeset(Type::META);
        match &self.tools {
            // How the tools are held back is never cut short. The folder
            // may be: the title bar and every question name it too.
            Tools::On { .. } => note
                .min_w_0()
                .text_color(palette.mute)
                .child(
                    div()
                        .flex_none()
                        .child(format!("tools: {}", self.tools.label())),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(format!("· in {}", self.folder)),
                ),
            Tools::Off(why) => note
                .flex_none()
                .child(div().text_color(palette.warn).child(why.label()))
                .child(
                    Button::new("choose-folder")
                        .label("Choose a folder")
                        .tooltip("Starts a new chat with tools in the folder you pick")
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
                ),
        }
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
                    .min_w_0()
                    .gap(space::S3)
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .child(
                        div()
                            .flex_none()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(palette.text)
                            .child(self.folder.clone()),
                    )
                    .child("·")
                    .child(div().min_w_0().truncate().child(self.using.clone())),
            )
            .child(
                div()
                    .max_w(px(560.0))
                    .typeset(Type::BODY)
                    .text_color(palette.mute)
                    .child(self.start_note),
            )
    }

    fn transcript(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let body = div().flex_1().min_h_0();
        if self.turns.is_empty() {
            return body.child(self.start(palette));
        }
        let turns = Rc::clone(&self.turns);
        let tooling = Tooling {
            opened: Rc::new(self.opened.clone()),
            whole: Rc::new(self.whole.clone()),
            place: self.place.clone(),
            window: cx.weak_entity(),
        };
        body.child(
            MessageScroller::new(
                "transcript",
                self.scroller.clone(),
                move |index, window, cx| {
                    let margin = transcript::has_margin(window.viewport_size().width);
                    turns.get(index).map_or_else(
                        || div().into_any_element(),
                        |turn| transcript::turn(turn, margin, &tooling, theme::palette(cx)),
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
            .child(div().min_w_0().truncate().child(self.using.clone()))
            .child(div().flex_none().child(now))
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
                            .child(self.header(palette, cx))
                            .child(self.transcript(palette, cx))
                            .children(self.new_chat_question(palette, cx))
                            .child(self.composer(palette, cx)),
                    ),
            )
    }
}
