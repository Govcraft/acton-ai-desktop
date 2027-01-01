//! A task, opened: how it stands, its chat with the questions in it, and the
//! box to say something to its agent.
//!
//! The project's own conversation, with its coordinator, is a page like that
//! too, under the number [`COORDINATOR`]. What is about the task and not
//! about its chat is not in it: see [`super::lead`].
//!
//! The chat is drawn as any other ([`transcript`]). What its buttons are for
//! is done here ([`Presses`]), because the chat of a task has a front of its
//! own and no window.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use acton_ai::instructions::InstructionsView;
use acton_ai::projects::work::{Settle, TaskError, TaskNow, TaskStage, TaskView};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable as _, ScrollHandle, SharedString,
    StyleRefinement, Subscription, Task, Window, div,
};

use super::{Asked as For, Board, change, checked, raise, words};
use crate::chat::state::OPENS_AFTER;
use crate::chat::{Answer, ChatView, EntryId, Intent as ChatIntent, Verdict};
use crate::instructions;
use crate::tasks::{COORDINATOR, Done, NotDone, Order, TaskChat};
use crate::theme::{self, Palette, Type, Typeset as _, size, space};
use crate::trust::shown::one_line;
use crate::typed;
use crate::ui::calls::{CallKey, Tooling};
use crate::ui::check::said;
use crate::ui::press::{Press, Presses};
use crate::ui::projects::check_words;
use crate::ui::projects::words::LINE_MAX;
use crate::ui::queued::{Waits, WaitsFor};
use crate::ui::reason::{self, About, Asked, Reason, Written};
use crate::ui::turns::{self, Turn};
use crate::ui::window::FileAsked;
use crate::ui::{alone, chrome, format, guidance, queued, sent, transcript};

/// A task that is open on the page, or the project's own conversation.
pub(super) struct TaskPage {
    pub(super) number: u32,
    /// Whether its chat is to be opened as soon as it can be.
    wants: bool,
    /// Why nothing came of the last thing that was asked for.
    pub(super) trouble: Option<String>,
    /// Whether its worktree was found to be gone.
    is_gone: bool,
    /// What the person is asked before the chat goes to somebody new.
    pub(super) asks_to_go: Option<String>,
    pub(super) chat: Option<Shown>,
    /// What is typed to the agent.
    pub(super) words: Entity<TextareaState>,
    _events: Subscription,
}

/// The chat of a task, as it is drawn.
pub(super) struct Shown {
    chat: Box<TaskChat>,
    pub(super) view: ChatView,
    pub(super) turns: Rc<[Turn]>,
    /// The top of the page is the first of its items, and the turns follow.
    scroller: Entity<MessageScrollerState>,
    /// The calls that the person opened, and what they want to see all of.
    unfolded: HashSet<CallKey>,
    whole: HashSet<CallKey>,
    /// What they are writing to go with a no.
    reasons: HashMap<Asked, Reason>,
    /// The first answer to the first question.
    answer: FocusHandle,
    files: InstructionsView,
    file_asked: Option<FileAsked>,
    /// The message they wanted back from the queue.
    awaited: Option<EntryId>,
    /// How many of the messages that came back are in the box.
    given_back: usize,
    /// Why a message came back.
    not_sent: Option<String>,
    _feeds: [Task<()>; 2],
}

/// Whether a page's chat is to be opened when the person comes back to it.
const fn is_wanted_again(wanted: bool, has_chat: bool, is_opening: bool) -> bool {
    wanted || has_chat || is_opening
}

impl TaskPage {
    pub(super) const fn has_chat(&self) -> bool {
        self.chat.is_some()
    }

    /// Has a chat that was open here opened again, now that the person is
    /// back. Says whether there was one. One that `is_opening` counts: the
    /// order for it ended as a look when they left, so whoever has the chat
    /// takes it that nobody is there.
    pub(super) const fn wants_it_again(&mut self, is_opening: bool) -> bool {
        self.wants = is_wanted_again(self.wants, self.chat.is_some(), is_opening);
        self.wants
    }

    /// Whether the chat on the page is this one, and goes on.
    fn shows(&self, chat: &TaskChat) -> bool {
        self.chat
            .as_ref()
            .is_some_and(|shown| shown.chat.is_still(chat))
    }

    /// Something was not done. The engine may have closed the chat to find
    /// out, and the person is still there.
    pub(super) fn refused(&mut self, why: String) {
        self.trouble = Some(why);
        self.wants = self.chat.is_some();
    }

    /// Something was done after all.
    pub(super) fn done(&mut self) {
        self.trouble = None;
    }

    pub(super) fn typed(&self, cx: &App) -> String {
        self.words.read(cx).value().to_string()
    }

    /// Clears the field with the words to the agent.
    pub(super) fn empties(&self, window: &mut Window, cx: &mut App) {
        self.words
            .update(cx, |field, cx| field.set_value("", window, cx));
    }

    /// The question whose field has the keyboard.
    pub(super) fn writing_no(&self, window: &Window, cx: &App) -> Option<Asked> {
        let mut reasons = self.chat.iter().flat_map(|chat| &chat.reasons);
        reasons
            .find(|(_, reason)| reason.input.focus_handle(cx).is_focused(window))
            .map(|(asked, _)| asked.clone())
    }

    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        self.words.read(cx).focus_handle(cx)
    }
}

impl Shown {
    /// Whether an answer is on its way.
    pub(super) fn is_working(&self) -> bool {
        self.view.live.is_some() || self.view.running.is_some()
    }

    fn first_asked(&self) -> Option<Asked> {
        let of_a_turn = self.turns.last().and_then(Turn::first_asked);
        of_a_turn.or_else(|| {
            let mut alone = self.view.alone.iter();
            alone.find_map(|call| call.asking().cloned().map(Asked::Call))
        })
    }

    /// Whether the question that `asked` names is still up.
    fn is_up(&self, asked: &Asked) -> bool {
        let last = self.turns.last();
        match asked {
            Asked::Call(approval) => {
                last.is_some_and(|turn| turn.puts(approval))
                    || self
                        .view
                        .alone
                        .iter()
                        .any(|call| call.asking() == Some(approval))
            }
            Asked::Setting(proposal) => last.is_some_and(|turn| turn.proposes(proposal)),
        }
    }

    /// What the messages that were sent wait for.
    fn waits_for(&self) -> WaitsFor<'_> {
        let now = !self.is_working();
        if now && self.view.queue.is_held() {
            let why = match turns::last_failure(&self.turns) {
                Some(_) => Waits::Failed,
                None => Waits::Otherwise,
            };
            return WaitsFor::Person { why, now };
        }
        queued::while_running(&self.view.queue, true)
    }

    /// A turn is drawn taller or shorter than it was. The turns count from
    /// one, and the top of the page is before them.
    fn resized(&self, turn: Option<usize>, cx: &mut App) {
        if let Some(index) = turn {
            self.scroller.update(cx, |scroller, cx| {
                let _ = scroller.remeasure_items(index..index + 1, cx);
            });
        }
    }
}

/// Whether the chat of a task can be opened now.
fn can_open(task: &TaskView) -> bool {
    match task.now {
        TaskNow::Working | TaskNow::Asks(_) | TaskNow::Open => true,
        TaskNow::AtRest => {
            let began = task.task.conversation.is_some();
            began && !task.task.stage.is_over() && !task.chat_is_gone
        }
        _ => false,
    }
}

impl Board {
    /// What there is to read by page.
    pub(in crate::ui::projects) fn read_to(&self) -> Option<ScrollHandle> {
        let shown = self.in_front().and_then(|page| page.chat.as_ref());
        let Some(shown) = shown.filter(|_| self.change.is_none()) else {
            return Some(self.reveal.scrolled().clone());
        };
        shown.file_asked.as_ref().map(|asked| asked.read.clone())
    }

    /// Takes the keyboard to the first answer of the question that waits, and
    /// from there to the box. It answers nothing: that takes another key.
    pub(in crate::ui::projects) fn go_to_question(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if self.go_to_a_command(window, cx)
            || self.go_to_what_broke_off(window, cx)
            || self.go_to_a_start(window, cx)
        {
            return true;
        }
        let Some(shown) = self.in_front().and_then(|page| page.chat.as_ref()) else {
            return false;
        };
        let file = shown.file_asked.as_ref().map(|asked| &asked.focus);
        // The field for what goes with a no stands in place of the answers.
        let asked = shown.first_asked().map(|asked| {
            let reason = shown.reasons.get(&asked);
            reason.map_or_else(
                || shown.answer.clone(),
                |reason| reason.input.focus_handle(cx),
            )
        });
        let Some(question) = asked.or_else(|| file.cloned()) else {
            return false;
        };
        let asks = shown.turns.last().is_some_and(Turn::asks);
        let asks_in = asks.then(|| shown.scroller.clone());
        // It is behind what the task changed, and behind the new limit. On a
        // narrow window the conversation can be behind the tasks.
        self.change = None;
        self.shows_tasks = false;
        if let Some(raising) = self.raising.take() {
            self.set_aside = Some(raising);
        }
        let was_there = question.is_focused(window);
        if !was_there && let Some(scroller) = asks_in {
            scroller.update(cx, |it, cx| it.scroll_to_end(cx));
        }
        let to = if was_there { self.focus(cx) } else { question };
        window.focus(&to, cx);
        true
    }

    pub(super) fn task_now(&self, number: u32) -> Option<&TaskView> {
        self.tasks().and_then(|view| view.task(number))
    }

    /// A page with nothing on it yet but the box, with what was typed there
    /// before.
    pub(super) fn new_page(
        &self,
        number: u32,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TaskPage {
        let typed = self.drafts.said.get(&(Arc::clone(&self.key), number));
        let typed = typed.cloned().unwrap_or_default();
        let words = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder(placeholder)
                .submit_on_enter(true)
        });
        let events = cx.subscribe_in(
            &words,
            window,
            move |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.say(number, window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        words.update(cx, |field, cx| field.set_value(typed, window, cx));
        TaskPage {
            number,
            wants: true,
            trouble: None,
            is_gone: false,
            asks_to_go: None,
            chat: None,
            words,
            _events: events,
        }
    }

    /// Opens the page of a task.
    pub(super) fn show_task(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.news = None;
        self.raising = None;
        self.set_aside = None;
        self.reveal.rewind();
        self.task = Some(self.new_page(number, "Say something to the agent", window, cx));
        self.follow(number);
        let focus = self.focus(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Whether the chat of a page is open in the engine.
    pub(super) fn runs(&self, number: u32) -> bool {
        if number == COORDINATOR {
            let own = self.tasks().and_then(|view| view.coordinator.as_ref());
            return own.is_some_and(|own| own.runs.is_some());
        }
        self.task_now(number)
            .is_some_and(|task| task.runs.is_some())
    }

    /// Whether the chat of a page can be opened now.
    pub(super) fn can_be_opened(&self, number: u32) -> bool {
        if number == COORDINATOR {
            return self.tasks().is_some_and(|view| {
                let own = view.coordinator.as_ref();
                own.is_none_or(|own| {
                    !matches!(
                        own.now,
                        TaskNow::Elsewhere | TaskNow::Stopping | TaskNow::Starting
                    )
                })
            });
        }
        self.task_now(number).is_some_and(can_open)
    }

    /// Has the chat of a page opened, once that can be.
    pub(super) fn follow(&mut self, number: u32) {
        let Some(page) = self.page(number).filter(|page| page.wants) else {
            return;
        };
        let is_seen = self.looks.iter().any(|(_, seen)| *seen == number);
        let is_open = page.chat.is_some() && self.runs(number) && is_seen;
        let is_open = is_open || page.asks_to_go.is_some();
        if !is_open && !self.is_away && !self.is_busy(number) && self.can_be_opened(number) {
            // Why it was closed, if it was, is still to be read.
            let trouble = self.page_mut(number).and_then(|page| page.trouble.take());
            self.open_chat(number, false);
            if let Some(page) = self.page_mut(number) {
                page.trouble = trouble;
            }
        }
    }

    pub(super) fn open_chat(&mut self, number: u32, agreed: bool) {
        if let Some(page) = self.page_mut(number) {
            page.wants = false;
            page.trouble = None;
            page.asks_to_go = None;
        }
        self.ask_quietly(Order::Open { number, agreed }, For::Open(number));
    }

    /// What came of opening the chat of a task.
    pub(super) fn opened(
        &mut self,
        number: u32,
        came: Result<Done, NotDone>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.page_mut(number) else {
            // They went back meanwhile.
            return;
        };
        match came {
            // The person was away, and it went on behind the page.
            Ok(Done::Open(_, chat)) if page.shows(&chat) => {}
            Ok(Done::Open(_, chat)) => {
                page.chat = Some(shown(number, chat, window, cx));
                self.ask_about_the_next_file(number, cx);
            }
            Ok(_) => {}
            Err(NotDone::Said(TaskError::NewPlace(at))) => {
                page.asks_to_go = Some(words::new_place(&at, number == COORDINATOR));
            }
            // It was just closed because nobody looked at it.
            Err(NotDone::Said(TaskError::Stopping)) => page.wants = true,
            Err(why) => {
                page.is_gone = words::is_gone(&why);
                page.trouble = Some(if number == COORDINATOR {
                    words::lead_not_opened(&why)
                } else {
                    words::not_done(&why)
                });
            }
        }
    }

    /// Changes the chat that a page shows.
    fn with_chat(&mut self, number: u32, does: impl FnOnce(&mut Shown)) {
        if let Some(chat) = self.page_mut(number).and_then(|page| page.chat.as_mut()) {
            does(chat);
        }
    }

    fn chat(&self, number: u32) -> Option<&Shown> {
        self.page(number)?.chat.as_ref()
    }

    pub(super) fn send(&self, number: u32, intent: ChatIntent) {
        if let Some(shown) = self.chat(number) {
            shown.chat.bridge.intents.send(intent);
        }
    }

    /// Takes in what the chat published.
    fn chat_shows(
        &mut self,
        number: u32,
        view: ChatView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.page_mut(number) else {
            return;
        };
        let Some(shown) = &mut page.chat else { return };
        let turns: Rc<[Turn]> = turns::turns(&view).into();
        let change = turns::Change::between(&shown.turns, &turns);
        let asked_before = shown.first_asked();
        shown.turns = turns;
        shown.view = view;
        shown.scroller.update(cx, |scroller, cx| match change {
            turns::Change::Replaced { count } => scroller.reset(count + 1, cx),
            turns::Change::Grew { added, resized } => {
                if added > 0 {
                    let _ = scroller.append(added, cx);
                }
                if let Some(turn) = resized {
                    let _ = scroller.remeasure_items(turn + 1..turn + 2, cx);
                }
            }
        });
        let mut had_keyboard = false;
        let mut back = Vec::new();
        // The fields of questions that are gone. Words that nobody waits for
        // are still the person's.
        let gone = shown.reasons.keys().filter(|asked| !shown.is_up(asked));
        let gone: Vec<Asked> = gone.cloned().collect();
        for asked in gone {
            if let Some(reason) = shown.reasons.remove(&asked) {
                had_keyboard |= reason.input.focus_handle(cx).is_focused(window);
                back.push(reason.input.read(cx).value().trim().to_owned());
            }
        }
        if let Some(awaited) = shown.awaited.take() {
            let queue = &shown.view.queue;
            let taken = queue.taken().filter(|message| message.id == awaited);
            if let Some(message) = taken {
                back.push(message.text.to_string());
            } else if queue.waiting().iter().any(|message| message.id == awaited)
                && !queue.is_on_the_way(&awaited)
            {
                shown.awaited = Some(awaited);
            }
        }
        let returned = shown.view.returned.get(shown.given_back..);
        for message in returned.unwrap_or_default() {
            shown.not_sent = Some(format::not_sent(&message.why));
            back.push(message.text.to_string());
        }
        shown.given_back = shown.view.returned.len();
        let had_answer = shown.answer.is_focused(window) && shown.first_asked() != asked_before;
        let back: Vec<_> = back.into_iter().filter(|text| !text.is_empty()).collect();
        if !back.is_empty() {
            page.words.update(cx, |field, cx| {
                let now = field.value().to_string();
                let text = back
                    .iter()
                    .rev()
                    .fold(now, |behind, text| typed::joined(text, &behind));
                field.set_value(text, window, cx);
            });
        }
        // The key that would answer the question before must not answer the
        // one that came in its place.
        if had_keyboard || had_answer {
            let focus = page.focus(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// Puts words that were not sent in front of what is typed in a box.
    pub(super) fn joins_the_box(
        &mut self,
        number: u32,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.page(number).filter(|_| !words.is_empty());
        if let Some(page) = page {
            page.words.update(cx, |field, cx| {
                let now = field.value().to_string();
                field.set_value(typed::joined(words, &now), window, cx);
            });
        }
    }

    fn files_are(&mut self, number: u32, files: InstructionsView, cx: &mut Context<Self>) {
        self.with_chat(number, |shown| shown.files = files);
        self.ask_about_the_next_file(number, cx);
        cx.notify();
    }

    /// Notes since when a file of the project is asked about. The question
    /// takes no answer at first: the person may be about to press what was
    /// there.
    fn ask_about_the_next_file(&mut self, number: u32, cx: &mut Context<Self>) {
        let Some(shown) = self.page_mut(number).and_then(|page| page.chat.as_mut()) else {
            return;
        };
        let next = shown.files.next().map(|file| file.shown.clone());
        if next.as_ref() == shown.file_asked.as_ref().map(|asked| &asked.shown) {
            return;
        }
        shown.file_asked = next.map(|shown| FileAsked {
            shown,
            since: Instant::now(),
            focus: cx.focus_handle(),
            read: ScrollHandle::new(),
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENS_AFTER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Sends what is typed to the agent, or the next message that waits.
    fn say(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        if !self.runs(number) {
            return;
        }
        let Some(page) = self.page_mut(number) else {
            return;
        };
        let Some(shown) = &mut page.chat else { return };
        let text = page.words.read(cx).value().to_string();
        if text.trim().is_empty() {
            if shown.view.queue.is_held() && !shown.is_working() {
                shown.chat.bridge.intents.send(ChatIntent::SendNext);
            }
            return;
        }
        shown.not_sent = None;
        shown.chat.bridge.intents.send(ChatIntent::Submit { text });
        shown.scroller.update(cx, |it, cx| it.scroll_to_end(cx));
        page.words
            .update(cx, |field, cx| field.set_value("", window, cx));
        cx.notify();
    }

    fn presses(&self, number: u32) -> Presses {
        let me = self.me.clone();
        Presses::to(move |press, window, cx| {
            // Fails only when the window has closed.
            let _ = me.update(cx, |this, cx| this.pressed(number, press, window, cx));
        })
    }

    fn pressed(&mut self, number: u32, press: &Press, window: &mut Window, cx: &mut Context<Self>) {
        match press.clone() {
            Press::Answer(approval, answer) => {
                self.send(number, ChatIntent::Answer { approval, answer });
                self.to_the_box(window, cx);
            }
            Press::Judge(proposal, verdict) => {
                self.send(number, ChatIntent::Judge { proposal, verdict });
                self.to_the_box(window, cx);
            }
            Press::WriteNo { asked, about, turn } => {
                self.write_no(number, asked, &about, turn, window, cx)
            }
            Press::SendNo(asked) => self.send_no(number, &asked, window, cx),
            Press::LeaveNo(asked) => self.leave_no(number, &asked, window, cx),
            Press::Toggle(call, turn) => self.with_chat(number, |shown| {
                if !shown.unfolded.remove(&call) {
                    shown.unfolded.insert(call);
                }
                shown.resized(turn, cx);
            }),
            Press::Unfold(call, turn) => self.with_chat(number, |shown| {
                if !shown.whole.remove(&call) {
                    shown.whole.insert(call);
                }
                shown.resized(turn, cx);
            }),
            Press::Retry => self.send(number, ChatIntent::Retry),
            Press::TakeBack(id) => {
                self.with_chat(number, |shown| shown.awaited = Some(id.clone()));
                self.send(number, ChatIntent::TakeBack { id });
                self.to_the_box(window, cx);
            }
            Press::SendNext => {
                self.send(number, ChatIntent::SendNext);
                self.to_the_box(window, cx);
            }
            Press::AboutFile(shown, answer) => {
                self.about_a_file(
                    number,
                    instructions::Intent::Answer { shown, answer },
                    window,
                    cx,
                );
            }
            Press::AboutFileLater(shown) => {
                self.about_a_file(number, instructions::Intent::Later { shown }, window, cx);
            }
            // Nothing in a task's chat has a button for these.
            Press::Take(_) | Press::Sent | Press::Check | Press::GoAhead { .. } => {}
        }
        cx.notify();
    }

    fn about_a_file(
        &self,
        number: u32,
        says: instructions::Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(shown) = self.chat(number) {
            shown.chat.about_a_file(says);
        }
        self.to_the_box(window, cx);
    }

    /// A button goes away with its press, and the keyboard goes to the box.
    pub(super) fn to_the_box(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.focus(cx);
        window.focus(&focus, cx);
    }

    /// Opens the field for what goes with a no.
    fn write_no(
        &mut self,
        number: u32,
        asked: Asked,
        about: &About,
        turn: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .placeholder(about.placeholder())
                .submit_on_enter(true)
        });
        let answers = asked.clone();
        let events = cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => {
                    this.send_no(number, &answers, window, cx)
                }
                InputEvent::Change => {
                    this.with_chat(number, |shown| shown.resized(turn, cx));
                    cx.notify();
                }
                _ => {}
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        let reason = Reason {
            turn,
            input,
            _events: events,
        };
        self.with_chat(number, |shown| {
            shown.reasons.insert(asked, reason);
            shown.resized(turn, cx);
        });
    }

    fn send_no(&mut self, number: u32, asked: &Asked, window: &mut Window, cx: &mut Context<Self>) {
        let reason = self.chat(number).and_then(|shown| shown.reasons.get(asked));
        let Some(words) = reason.map(|reason| reason.input.read(cx).value()) else {
            return;
        };
        if !reason::fits(&words) {
            return;
        }
        self.send(
            number,
            match asked.clone() {
                Asked::Call(approval) => ChatIntent::Answer {
                    approval,
                    answer: Answer::no_saying(&words),
                },
                Asked::Setting(proposal) => ChatIntent::Judge {
                    proposal,
                    verdict: Verdict::no_saying(&words),
                },
            },
        );
        self.leave_no(number, asked, window, cx);
    }

    /// Puts the field away. The question stays while nobody answered it.
    pub(super) fn leave_no(
        &mut self,
        number: u32,
        asked: &Asked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_chat(number, |shown| {
            if let Some(reason) = shown.reasons.remove(asked) {
                shown.resized(reason.turn, cx);
            }
        });
        self.to_the_box(window, cx);
        cx.notify();
    }

    /// The task's name, and what can be done with all of it.
    pub(super) fn over_a_task(&self, page: &TaskPage, palette: Palette) -> AnyElement {
        let number = page.number;
        let view = self.task_now(number);
        let title = view.map_or("", |view| view.task.title.as_str());
        let part = view.map(words::Part::of);
        let stops = view
            .is_some_and(|view| view.now.is_at_work() || matches!(view.now, TaskNow::Queued(_)));
        let stops = stops.then(|| {
            Button::new("task-stop")
                .label("Stop")
                .accessibility_label("Stop this task")
                .outline()
                .small()
                .disabled(self.is_busy(number))
                .on_click(self.does(move |this, _, cx| {
                    this.ask(Order::Stop(number), For::Of(number));
                    cx.notify();
                }))
        });
        // One that may have changed files is decided about with its change in
        // view.
        let changes = view.filter(|view| change::is_there(view)).map(|_| {
            let button = Button::new("task-change").label("See the change").small();
            let button = if part == Some(words::Part::Answered) {
                button.primary()
            } else {
                button.outline()
            };
            button.on_click(self.does(move |this, window, cx| this.show_change(number, window, cx)))
        });
        let is_closable = matches!(part, Some(words::Part::BrokenOff | words::Part::Answered));
        let closes = is_closable && (changes.is_none() || page.is_gone);
        let changes = changes.filter(|_| !page.is_gone);
        let closes = closes.then(|| {
            Button::new("task-close")
                .label("Close task")
                .tooltip("You are done with it. The list keeps the end of its answer.")
                .outline()
                .small()
                .disabled(self.is_busy(number))
                .on_click(self.does(move |this, _, cx| {
                    this.ask(Order::Settle(number, Settle::Close), For::Of(number));
                    cx.notify();
                }))
        });
        // Where it is used up, the foot of the page has the way to raise it.
        let limits = view.is_some_and(|view| !view.task.stage.is_over() && !raise::is_wanted(view));
        let limits = (limits && self.raising.is_none()).then(|| {
            Button::new("task-limit")
                .label("Limit…")
                .tooltip("The most this task may use")
                .outline()
                .small()
                .on_click(self.does(move |this, window, cx| this.raise(number, window, cx)))
        });
        h_flex()
            .gap(space::S5)
            .items_start()
            .justify_between()
            .child(
                v_flex()
                    .min_w_0()
                    .gap(space::S1)
                    .child(
                        div()
                            .truncate()
                            .typeset(Type::UI_STRONG)
                            .child(format!("{number}. {}", one_line(title, LINE_MAX))),
                    )
                    .children(view.map(|view| {
                        let who = words::used_and_who(view, self.folder_of(&view.task.folder));
                        let says = match part {
                            // The answer is in the chat below.
                            Some(words::Part::Answered) => {
                                let check = checked::of(view).and_then(check_words::short);
                                check
                                    .map_or_else(|| who.clone(), |check| format!("{check} · {who}"))
                            }
                            _ => format!("{} · {who}", words::stands(view)),
                        };
                        div()
                            .truncate()
                            .typeset(Type::SMALL)
                            .text_color(palette.mute)
                            .child(says)
                    })),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::S3)
                    .children(stops)
                    .children(limits)
                    .children(changes)
                    .children(closes)
                    .child(
                        Button::new("task-back")
                            .label("Back to the project")
                            .outline()
                            .small()
                            .on_click(self.does(|this, window, cx| {
                                this.step_back(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// What the agent works on and where, at the top of its chat.
    fn top(&self, page: &TaskPage) -> Option<Top> {
        let view = self.task_now(page.number)?;
        let folder = view.runs.as_ref().map(|runs| runs.folder.as_path());
        let home = chrome::home();
        let is_done =
            matches!(view.task.stage, TaskStage::Answered { .. }) && change::is_there(view);
        let of = self.folder_of(&view.task.folder);
        Some(Top {
            works: words::works_in(&view.task, folder, of.as_deref(), home.as_deref()),
            merge: (is_done && !page.is_gone).then_some(words::TO_MERGE),
        })
    }

    pub(super) fn task_body(&self, page: &TaskPage, palette: Palette, cx: &Context<Self>) -> Div {
        let top = self.top(page);
        let Some(shown) = &page.chat else {
            return self.without_a_chat(page, top, palette);
        };
        self.transcript(page.number, shown, top, true, palette, cx)
    }

    /// The turns of a chat, under `top`. In a column that is narrower than
    /// the window there is no room for the margin.
    pub(super) fn transcript(
        &self,
        number: u32,
        shown: &Shown,
        top: Option<Top>,
        is_whole: bool,
        palette: Palette,
        cx: &App,
    ) -> Div {
        let tooling = self.tooling(number, shown, cx);
        let turns = Rc::clone(&shown.turns);
        let asks = shown.turns.last().is_some_and(Turn::asks);
        let warn = palette.warn;
        div().size_full().flex().flex_col().child(
            MessageScroller::new(
                ("task-transcript", number as usize),
                shown.scroller.clone(),
                move |index, window, cx| {
                    let palette = theme::palette(cx);
                    let Some(index) = index.checked_sub(1) else {
                        return over_the_turns(top.as_ref(), palette).into_any_element();
                    };
                    let margin = is_whole && transcript::has_margin(window.viewport_size().width);
                    turns.get(index).map_or_else(
                        || div().into_any_element(),
                        |turn| transcript::turn(turn, margin, &tooling, palette),
                    )
                },
            )
            .with_row_style(StyleRefinement::default().pb(space::S6))
            .with_jump_button_renderer(move |button| {
                if asks {
                    let who = if number == COORDINATOR {
                        "It"
                    } else {
                        "The agent"
                    };
                    let says = format!("{who} waits on you");
                    button.label(says).border_color(warn)
                } else {
                    button
                }
            }),
        )
    }

    /// The page of a task whose chat is not open: what was asked, how it
    /// stands, and what is in the way.
    fn without_a_chat(&self, page: &TaskPage, top: Option<Top>, palette: Palette) -> Div {
        let number = page.number;
        let view = self.task_now(number);
        let words = view.map(|view| SharedString::from(view.task.words.clone()));
        let answered = view.and_then(|view| match &view.task.stage {
            TaskStage::Answered { said } => Some(SharedString::from(said.clone())),
            _ => None,
        });
        let over = view.filter(|view| view.task.stage.is_over());
        let trouble = page.trouble.clone().filter(|_| over.is_none());
        let over = over.map(|view| said(format!("{}.", words::stands(view)), palette.text));
        let is_opening = self.is_busy(number) && page.trouble.is_none();
        let gone = view.is_some_and(|view| view.chat_is_gone);
        let goes = self.asks_to_go(page, palette);
        let again = page.trouble.is_some() && !page.is_gone && view.is_some_and(can_open);
        let again = again.then(|| self.opens_again(number));
        v_flex()
            .gap(space::S5)
            .child(over_the_turns(top.as_ref(), palette))
            .children(words.map(|words| {
                sent::section("THE TASK", div().typeset(Type::UI).child(words), palette)
            }))
            .children(over)
            .children(self.came_too_late(Some(number), palette))
            .children(is_opening.then(|| said("Opening its chat…", palette.text)))
            .children(gone.then(|| {
                said(
                    "Its chat was deleted, so only this is left of it.",
                    palette.warn,
                )
            }))
            // What was in the way of a task that is over is no matter any more.
            .children(trouble.map(|why| said(why, palette.warn)))
            .children(goes)
            .children(again)
            .children(answered.filter(|_| !is_opening).map(|answer| {
                let answer = div().typeset(Type::UI).child(answer);
                sent::section("THE END OF ITS ANSWER", answer, palette)
            }))
    }

    /// The question before the chat goes to somebody new.
    pub(super) fn asks_to_go(&self, page: &TaskPage, palette: Palette) -> Option<Div> {
        let number = page.number;
        let says = page.asks_to_go.clone()?;
        let goes = Button::new("task-goes")
            .label("Go on there")
            .outline()
            .small()
            .on_click(self.does(move |this, _, cx| {
                this.open_chat(number, true);
                cx.notify();
            }));
        // The project's own page is the one to stay on.
        let stays = (number != COORDINATOR).then(|| {
            Button::new("task-stays")
                .label("Leave it")
                .ghost()
                .small()
                .on_click(self.does(|this, window, cx| {
                    this.step_back(window, cx);
                }))
        });
        Some(
            v_flex()
                .gap(space::S3)
                .child(said(says, palette.warn))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(space::S3)
                        .child(goes)
                        .children(stays),
                ),
        )
    }

    /// The way to have a chat opened that could not be.
    pub(super) fn opens_again(&self, number: u32) -> Div {
        h_flex().child(
            Button::new("task-again")
                .label("Try again")
                .outline()
                .small()
                .disabled(self.is_busy(number))
                .on_click(self.does(move |this, _, cx| {
                    this.open_chat(number, false);
                    cx.notify();
                })),
        )
    }

    /// What the drawing of the chat needs to know.
    fn tooling(&self, number: u32, shown: &Shown, cx: &App) -> Tooling {
        let tools = &shown.chat.tools;
        let task = self.task_now(number);
        let own = task.is_some_and(|view| view.task.writes && view.task.worktree.is_some());
        let reasons = shown.reasons.iter().map(|(asked, reason)| {
            let written = Written {
                input: reason.input.clone(),
                too_many: Answer::too_many(&reason.input.read(cx).value()),
            };
            (asked.clone(), written)
        });
        Tooling {
            opened: Rc::new(shown.unfolded.clone()),
            whole: Rc::new(shown.whole.clone()),
            place: words::runs(tools, own, chrome::home().as_deref()).into(),
            others: None,
            servers: tools.servers().into(),
            guard: shown.view.guard,
            each_command: tools.shell_each_time(),
            reasons: Rc::new(reasons.collect()),
            first_asked: shown
                .first_asked()
                .map(|asked| (asked, shown.answer.clone())),
            of_a_task: true,
            sent: false,
            checks: false,
            records: None,
            albums: Default::default(),
            sent_nothing: shown.view.sent_nothing,
            fixes: Rc::default(),
            returns: None,
            presses: self.presses(number),
        }
    }

    /// The box to say something to the agent, with what waits and what it
    /// asks above it.
    pub(super) fn tasks_foot(&self, page: &TaskPage, palette: Palette, cx: &App) -> Option<Div> {
        if let Some(raising) = self.raising.as_ref() {
            return Some(self.raises(raising, palette));
        }
        let view = self.task_now(page.number)?;
        let limits = self.limits_used_up(view, palette);
        let Some(shown) = page.chat.as_ref() else {
            return limits;
        };
        let trouble = page.trouble.clone().map(|why| said(why, palette.warn));
        let number = page.number;
        if view.runs.is_none() {
            // It was stopped, here or in another window.
            let goes_on = can_open(view).then(|| {
                Button::new("task-go-on")
                    .label("Open it again")
                    .primary()
                    .small()
                    .disabled(self.is_busy(number))
                    .on_click(self.does(move |this, _, cx| {
                        this.open_chat(number, false);
                        cx.notify();
                    }))
            });
            return Some(
                v_flex()
                    .gap(space::S3)
                    .children(limits)
                    .children(trouble)
                    .child(said(words::is_closed(view), palette.text))
                    .children(self.came_too_late(Some(number), palette))
                    .children(goes_on.map(|button| h_flex().child(button))),
            );
        }
        let lost = shown.chat.lost_files();
        Some(
            v_flex()
                .gap(space::S3)
                .children(limits)
                .children(lost.then(|| said(words::LOST_FILES, palette.warn)))
                .children(trouble)
                .children(self.above_the_box(number, shown, palette, cx))
                .child(self.the_box(page, "Message the agent", palette, cx)),
        )
    }

    /// What waits in a chat for the person, above its box: a file to answer
    /// about, questions that belong to no turn, and what they sent.
    pub(super) fn above_the_box(
        &self,
        number: u32,
        shown: &Shown,
        palette: Palette,
        cx: &App,
    ) -> impl IntoIterator<Item = AnyElement> + use<> {
        let presses = self.presses(number);
        let home = chrome::home();
        let file = shown.file_asked.as_ref().and_then(|asked| {
            guidance::card(&shown.files, asked, home.as_deref(), &presses, palette)
        });
        let tooling = self.tooling(number, shown, cx);
        let alone = alone::card(&shown.view.alone, size::READING, &tooling, palette);
        let not_sent = shown.not_sent.clone().map(|why| said(why, palette.warn));
        let queue = queued::list(&shown.view.queue, shown.waits_for(), &presses, palette);
        [
            file.map(IntoElement::into_any_element),
            alone.map(IntoElement::into_any_element),
            not_sent.map(IntoElement::into_any_element),
            queue.map(IntoElement::into_any_element),
        ]
        .into_iter()
        .flatten()
    }

    /// The box to say something in, which a screen reader calls `name`.
    pub(super) fn the_box(
        &self,
        page: &TaskPage,
        name: &'static str,
        palette: Palette,
        cx: &App,
    ) -> Div {
        let number = page.number;
        let typed = page.words.read(cx).value();
        let is_working = page.chat.as_ref().is_some_and(Shown::is_working);
        let send = if is_working {
            "Send at the model's next step"
        } else {
            "Send"
        };
        let send = Button::new("task-say")
            .icon(IconName::ArrowUp)
            .accessibility_label(send)
            .tooltip(send)
            .outline()
            .small()
            .disabled(typed.trim().is_empty() || !self.runs(number) || page.chat.is_none())
            .on_click(self.does(move |this, window, cx| this.say(number, window, cx)));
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
                div().flex_1().min_w_0().child(
                    Textarea::new(&page.words)
                        .appearance(false)
                        .bordered(false)
                        .aria_label(name),
                ),
            )
            .child(send)
    }
}

/// What stands over the turns of a task's chat.
pub(super) struct Top {
    /// Where its agent works, or what a conversation is for.
    pub(super) works: String,
    /// Where what it changed is.
    pub(super) merge: Option<&'static str>,
}

fn over_the_turns(top: Option<&Top>, palette: Palette) -> Div {
    v_flex().gap(space::S1).children(top.map(|top| {
        v_flex()
            .gap(space::S1)
            .child(sent::quiet(top.works.clone(), palette))
            .children(top.merge.map(|says| sent::quiet(says, palette)))
    }))
}

/// Listens to the chat of a task and to the files it is given.
fn shown(number: u32, chat: Box<TaskChat>, window: &mut Window, cx: &mut Context<Board>) -> Shown {
    let mut feed = chat.bridge.feed.clone();
    let mut files = chat.files.clone();
    let (view, files_now) = (feed.latest(), files.latest());
    let turns: Rc<[Turn]> = turns::turns(&view).into();
    let scroller = cx.new(|cx| MessageScrollerState::new(turns.len() + 1, cx));
    cx.observe(&scroller, |_, _, cx| cx.notify()).detach();
    scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
    let chat_feed = cx.spawn_in(window, async move |this, cx| {
        while feed.changed().await {
            let view = feed.latest();
            let shown = this.update_in(cx, |this, window, cx| {
                this.chat_shows(number, view, window, cx)
            });
            if shown.is_err() {
                break;
            }
        }
    });
    let files_feed = cx.spawn(async move |this, cx| {
        while files.changed().await {
            let now = files.latest();
            if this
                .update(cx, |this, cx| this.files_are(number, now, cx))
                .is_err()
            {
                break;
            }
        }
    });
    Shown {
        chat,
        given_back: view.returned.len(),
        view,
        turns,
        scroller,
        unfolded: HashSet::new(),
        whole: HashSet::new(),
        reasons: HashMap::new(),
        answer: cx.focus_handle(),
        files: files_now,
        file_asked: None,
        awaited: None,
        not_sent: None,
        _feeds: [chat_feed, files_feed],
    }
}

#[cfg(test)]
mod tests {
    use super::is_wanted_again;

    #[test]
    fn whoever_comes_back_gets_the_chat_that_was_open_or_about_to_be() {
        assert!(is_wanted_again(false, true, false));
        // They left before it was open.
        assert!(is_wanted_again(false, false, true));
        assert!(is_wanted_again(true, false, false));
        // It could not be opened, and the page says why.
        assert!(!is_wanted_again(false, false, false));
    }
}
