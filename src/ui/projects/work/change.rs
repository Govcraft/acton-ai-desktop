//! What a task changed: its files and their lines, whether it fits, and what
//! becomes of it.
//!
//! The person decides about the change they see. Its name goes with every
//! answer, so that a change the agent went on with is looked at again and
//! never merged unseen.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use acton_ai::projects::work::{Settle, Spending, TaskNow, TaskView};
use acton_ai::types::ChangeId;
use acton_ai::worktrees::{Change, ChangedFile, Ignored, MergeAs};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Focusable as _, Pixels, SharedString, Subscription,
    Window, div, px,
};

use super::change_words::{self, Bears};
use super::{Asked, Board, words};
use crate::chat::state::OPENS_AFTER;
use crate::diff::{Kind, Row};
use crate::tasks::{Differs, Done, NotDone, Order};
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown::one_line;
use crate::ui::calls::{change_box, label};
use crate::ui::check::said;
use crate::ui::choice::one_of;
use crate::ui::copy::CopyButton;
use crate::ui::projects::check_words;
use crate::ui::projects::words::LINE_MAX;
use crate::ui::sent;
use crate::ui::transcript::mark;

/// How many lines of a file are shown before the person asks for all of them,
/// and how many there are then.
const LINES: usize = 300;
const LINES_MAX: usize = 4000;

/// The room for the number of a line.
const NUMBER: Pixels = px(36.0);

/// What the person is about to do with the change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum About {
    Merge,
    Keep,
    ThrowAway,
}

/// What there is of the lines of a file.
enum Lines {
    Reading,
    Read(Arc<Differs>),
    Not(String),
}

/// The change of a task, on the page.
pub(super) struct ChangePage {
    pub(super) number: u32,
    /// Whether it lies over the chat of its task.
    from_task: bool,
    /// The change as it was last looked at.
    change: Option<Arc<Change>>,
    /// Since when the buttons that decide are where they are. A press that
    /// was meant for what stood there before does nothing.
    since: Instant,
    /// Whether the last look at it failed, so that nobody knows what is in
    /// the worktree.
    look_failed: bool,
    /// Why nothing came of the last thing.
    trouble: Option<String>,
    is_gone: bool,
    /// Whether the agent was at work when the page last heard of it.
    was_at_work: bool,
    opened: HashSet<PathBuf>,
    /// The files with all their lines shown.
    whole: HashSet<PathBuf>,
    lines: HashMap<PathBuf, Lines>,
    about: About,
    as_edits: bool,
    message: Entity<TextareaState>,
    branch: Entity<InputState>,
    _events: [Subscription; 2],
}

impl ChangePage {
    pub(super) fn typed(&self, cx: &App) -> String {
        self.message.read(cx).value().to_string()
    }

    fn is_open(&self) -> bool {
        self.since.elapsed() >= OPENS_AFTER
    }
}

/// Whether there is a change of a task to look at.
pub(super) fn is_there(view: &TaskView) -> bool {
    // One that only reads has a worktree when it began with another's change.
    view.task.writes && view.task.worktree.is_some() && !view.task.stage.is_over()
}

/// What a commit of the task says unless the person writes something else.
fn message_for(view: Option<&TaskView>) -> String {
    view.map_or_else(String::new, |view| view.task.commit_message())
}

impl Board {
    fn has_change(&mut self, number: u32) -> Option<&mut ChangePage> {
        self.change.as_mut().filter(|page| page.number == number)
    }

    fn is_settling(&self, number: u32) -> bool {
        let mut asked = self.asked.iter();
        asked.any(|(_, asked)| matches!(asked, Asked::Settle(it) if *it == number))
    }

    fn is_looking(&self, number: u32) -> bool {
        let mut asked = self.asked.iter();
        asked.any(|(_, asked)| matches!(asked, Asked::Look(it) if *it == number))
    }

    /// Opens the page about the change of a task.
    pub(super) fn show_change(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.task_now(number);
        let is_at_work = view.is_some_and(|view| view.now.is_at_work());
        let kept = self.drafts.commits.get(&(Arc::clone(&self.key), number));
        let says = kept.cloned().unwrap_or_else(|| message_for(view));
        let title = view.map_or("", |view| view.task.title.as_str());
        let name = change_words::branch_for(title, number);
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .placeholder("What the commit says")
        });
        message.update(cx, |field, cx| field.set_value(says, window, cx));
        let branch = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(name)
                .placeholder("The name of the branch")
        });
        let changes = |this: &mut Self, event: &InputEvent, cx: &mut Context<Self>| {
            if matches!(event, InputEvent::Change) {
                if let Some(page) = &mut this.change {
                    page.trouble = None;
                }
                cx.notify();
            }
        };
        let events = [
            cx.subscribe(&message, move |this, _, event, cx| changes(this, event, cx)),
            cx.subscribe(&branch, move |this, _, event, cx| changes(this, event, cx)),
        ];
        self.change = Some(ChangePage {
            number,
            from_task: self.task.is_some(),
            change: None,
            since: Instant::now(),
            look_failed: false,
            trouble: None,
            is_gone: false,
            was_at_work: is_at_work,
            opened: HashSet::new(),
            whole: HashSet::new(),
            lines: HashMap::new(),
            about: About::Merge,
            as_edits: false,
            message,
            branch,
            _events: events,
        });
        self.news = None;
        self.reveal.rewind();
        self.ask(Order::Look(number), Asked::Look(number));
        window.focus(&self.rest, cx);
        cx.notify();
    }

    /// Goes back one step from the page about a change.
    pub(super) fn leave_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &self.change else { return };
        if page.about != About::Merge {
            self.is_about(About::Merge, window, cx);
            return;
        }
        self.drafts = self.drafts(cx);
        let from_task = page.from_task;
        self.change = None;
        self.reveal.rewind();
        let focus = if from_task {
            self.focus(cx)
        } else {
            self.rest.clone()
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    fn is_about(&mut self, about: About, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &mut self.change else { return };
        page.about = about;
        page.trouble = None;
        let focus = match about {
            About::Keep => page.branch.read(cx).focus_handle(cx),
            _ => self.rest.clone(),
        };
        window.focus(&focus, cx);
        self.the_buttons_moved(cx);
    }

    /// Has the buttons that decide take no press for a moment.
    fn the_buttons_moved(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.change {
            page.since = Instant::now();
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENS_AFTER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// Looks again once the agent has ended what it was at.
    pub(super) fn follow_the_change(&mut self) {
        let Some(page) = &self.change else { return };
        let number = page.number;
        let view = self.task_now(number);
        let is_at_work = view.is_some_and(|view| view.now.is_at_work());
        let has_ended = page.was_at_work && !is_at_work;
        if let Some(page) = &mut self.change {
            page.was_at_work = is_at_work;
        }
        if has_ended && !self.is_settling(number) && !self.is_looking(number) {
            self.ask(Order::Look(number), Asked::Look(number));
        }
    }

    /// Why the work is not checked once more.
    pub(super) fn is_not_checked(&mut self, number: u32, why: &NotDone) {
        let says = words::not_done(why);
        if let Some(page) = self.has_change(number) {
            page.trouble = Some(says);
            self.reveal.rewind();
        } else {
            self.tell(says, true);
        }
    }

    /// Has the agent of a task fit its change to the branch.
    fn fit(&mut self, cx: &mut Context<Self>) {
        self.makes_another(|number, change| Order::Fit { number, change }, cx);
    }

    /// Puts the change before that back, or the fitted one again.
    fn swap(&mut self, cx: &mut Context<Self>) {
        self.makes_another(|number, change| Order::Swap { number, change }, cx);
    }

    fn makes_another(&mut self, order: fn(u32, ChangeId) -> Order, cx: &mut Context<Self>) {
        let Some(page) = self.change.as_mut().filter(|page| page.is_open()) else {
            return;
        };
        let Some(change) = &page.change else { return };
        page.trouble = None;
        let (number, change) = (page.number, change.id.clone());
        self.ask(order(number, change), Asked::Fit(number));
        cx.notify();
    }

    /// The change of a task is another one now, or it is known why not.
    pub(super) fn came_of_the_fit(
        &mut self,
        number: u32,
        came: Result<Done, NotDone>,
        cx: &mut Context<Self>,
    ) {
        if let Err(why) = came {
            if change_words::changed_since(&why) {
                if let Some(page) = self.has_change(number) {
                    page.trouble = Some(change_words::CHANGED_SINCE.to_owned());
                }
            } else {
                self.is_not_checked(number, &why);
            }
        }
        if self.has_change(number).is_some() {
            self.ask_quietly(Order::Look(number), Asked::Look(number));
            self.the_buttons_moved(cx);
        }
    }

    /// What a look at the change found.
    pub(super) fn looked(
        &mut self,
        number: u32,
        came: Result<Done, NotDone>,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.has_change(number) else {
            return;
        };
        let change = match came {
            Ok(Done::Looked(change)) => change,
            Ok(_) => return,
            Err(why) => {
                page.look_failed = true;
                page.is_gone = words::is_gone(&why);
                page.trouble = Some(words::not_done(&why));
                self.the_buttons_moved(cx);
                return;
            }
        };
        page.look_failed = false;
        let was = page.change.replace(Arc::clone(&change));
        // There was nothing to choose about one without files.
        let is_first = was.as_ref().is_none_or(|was| was.files.is_empty());
        let is_new = was.is_none_or(|was| was.id != change.id);
        let as_edits = !change.files.is_empty()
            && change.fits.is_err()
            && change_words::goes_to(&change, true).is_some();
        if is_first && as_edits {
            page.as_edits = true;
        }
        if is_new {
            page.lines.clear();
            let there = |path: &PathBuf| change.files.iter().any(|file| file.path == *path);
            page.opened.retain(there);
            page.whole.retain(there);
            if let Some(first) = change.files.first().filter(|_| is_first) {
                page.opened.insert(first.path.clone());
            }
            let opened: Vec<_> = page.opened.iter().cloned().collect();
            for path in opened {
                self.read_lines(number, path);
            }
            self.the_buttons_moved(cx);
        }
    }

    fn read_lines(&mut self, number: u32, path: PathBuf) {
        let Some(page) = self.has_change(number) else {
            return;
        };
        let Some(change) = &page.change else { return };
        let id = change.id.clone();
        page.lines.insert(path.clone(), Lines::Reading);
        let order = Order::Read {
            number,
            change: id.clone(),
            path: path.clone(),
        };
        self.ask_quietly(order, Asked::Read(number, id, path));
    }

    /// The lines of a file are there.
    pub(super) fn lines_are(&mut self, asked: &Asked, came: Result<Done, NotDone>) {
        let Asked::Read(number, change, path) = asked else {
            return;
        };
        let Some(page) = self.has_change(*number) else {
            return;
        };
        if page.change.as_ref().is_none_or(|now| now.id != *change) {
            return;
        }
        let lines = match came {
            Ok(Done::Read(differs)) => Lines::Read(differs),
            Ok(_) => return,
            // It is no longer what the page shows. That is looked at again
            // once its agent has answered.
            Err(_) if page.was_at_work => Lines::Not(change_words::CHANGES_IT.to_owned()),
            Err(why) => Lines::Not(words::not_done(&why)),
        };
        page.lines.insert(path.clone(), lines);
    }

    /// What came of the person's decision.
    pub(super) fn settled(
        &mut self,
        number: u32,
        came: Result<Done, NotDone>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_shown = self.has_change(number).is_some();
        match came {
            Ok(Done::Task(task)) => {
                let key = (Arc::clone(&self.key), number);
                if is_shown {
                    self.change = None;
                    self.drafts = self.drafts(cx);
                    self.leave_the_task();
                    self.reveal.rewind();
                    window.focus(&self.rest, cx);
                }
                self.drafts.commits.remove(&key);
                self.tell(change_words::settled(&task), false);
            }
            Ok(_) => {}
            Err(why) => {
                let was_seen = self.has_change(number).is_none_or(|page| !page.look_failed);
                let says = match change_words::changed_since(&why) {
                    true if was_seen => change_words::CHANGED_SINCE.to_owned(),
                    true => change_words::SEEN_NOW.to_owned(),
                    false => words::not_done(&why),
                };
                let Some(page) = self.has_change(number) else {
                    self.tell(format!("Task {number}: {says}"), true);
                    return;
                };
                page.is_gone = words::is_gone(&why);
                page.trouble = Some(says);
                if !page.is_gone {
                    // What stopped it is seen in how the change stands now.
                    self.ask_quietly(Order::Look(number), Asked::Look(number));
                }
                // The reason stands over the files, which may be far down.
                self.reveal.rewind();
                self.the_buttons_moved(cx);
            }
        }
    }

    fn settle(&mut self, how: Settle, cx: &mut Context<Self>) {
        let Some(page) = &mut self.change else { return };
        page.trouble = None;
        let number = page.number;
        self.ask(Order::Settle(number, how), Asked::Settle(number));
        cx.notify();
    }

    fn merge(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.change.as_ref().filter(|page| page.is_open()) else {
            return;
        };
        let Some(change) = &page.change else { return };
        let Some(onto) = change_words::goes_to(change, page.as_edits) else {
            return;
        };
        let how = if page.as_edits {
            MergeAs::Edits
        } else {
            let message = page.typed(cx);
            let message = message.trim();
            if message.is_empty() {
                return;
            }
            MergeAs::Commit(message.to_owned())
        };
        let how = Settle::Merge {
            change: change.id.clone(),
            onto: onto.to_owned(),
            how,
        };
        self.settle(how, cx);
    }

    fn keep(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.change.as_ref().filter(|page| page.is_open()) else {
            return;
        };
        let Some(change) = &page.change else { return };
        let branch = page.branch.read(cx).value().trim().to_owned();
        let message = page.typed(cx).trim().to_owned();
        if branch.is_empty() || message.is_empty() {
            return;
        }
        let how = Settle::KeepAsBranch {
            change: change.id.clone(),
            branch,
            message,
        };
        self.settle(how, cx);
    }

    fn throw_away(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.change.as_ref().filter(|page| page.is_open()) else {
            return;
        };
        let seen = page.change.as_ref().map(|change| change.id.clone());
        let change = seen.filter(|_| !page.look_failed);
        // Without a name it deletes whatever is there. That is only for what
        // can't be looked at, and the page has said so.
        if change.is_some() || page.look_failed {
            self.settle(Settle::ThrowAway { change }, cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.change.as_ref().is_some_and(ChangePage::is_open) {
            self.settle(Settle::Close, cx);
        }
    }

    /// What there is to do about what the page knows.
    fn asks_again(&self, page: &ChangePage) -> Div {
        let checks = (!page.was_at_work).then(|| self.checks_again(page.number));
        let allows = (!page.was_at_work).then(|| self.allows_it(page.number));
        h_flex()
            .flex_wrap()
            .gap(space::S3)
            .children(checks.flatten())
            .children(allows.flatten())
            .child(self.look_again(page))
    }

    fn look_again(&self, page: &ChangePage) -> Div {
        h_flex().child(
            Button::new("change-look")
                .label("Look again")
                .outline()
                .small()
                .disabled(self.is_looking(page.number))
                .on_click(self.does(|this, _, cx| {
                    if let Some(page) = &mut this.change {
                        page.trouble = None;
                        let number = page.number;
                        this.ask(Order::Look(number), Asked::Look(number));
                        cx.notify();
                    }
                })),
        )
    }

    /// Shows the lines of a file, or puts them away.
    fn toggle_lines(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(page) = &mut self.change else { return };
        if page.opened.remove(path) {
            page.whole.remove(path);
        } else {
            page.opened.insert(path.to_path_buf());
            let is_there = matches!(page.lines.get(path), Some(Lines::Reading | Lines::Read(_)));
            if !is_there {
                let number = page.number;
                self.read_lines(number, path.to_path_buf());
            }
        }
        cx.notify();
    }

    /// The task's name over its change, and the ways on.
    pub(super) fn over_a_change(&self, page: &ChangePage, palette: Palette) -> AnyElement {
        let number = page.number;
        let view = self.task_now(number);
        let title = view.map_or("", |view| view.task.title.as_str());
        let who = view.map(|view| {
            let folder = self.folder_of(&view.task.folder);
            words::who_and_where(&view.task, folder)
        });
        let much = page
            .change
            .as_ref()
            .filter(|change| !change.files.is_empty());
        let much = much.map(|change| change_words::how_much(&change.files));
        let says: Vec<_> = [much, who].into_iter().flatten().collect();
        let to_task = if page.from_task {
            "Back to the task"
        } else {
            "Open the task"
        };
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
                    .child(
                        div()
                            .truncate()
                            .typeset(Type::SMALL)
                            .text_color(palette.mute)
                            .child(says.join(" · ")),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::S3)
                    .child(
                        Button::new("change-task")
                            .label(to_task)
                            .outline()
                            .small()
                            .on_click(self.does(move |this, window, cx| {
                                this.drafts = this.drafts(cx);
                                this.change = None;
                                if this.task.is_none() {
                                    this.show_task(number, window, cx);
                                } else {
                                    let focus = this.focus(cx);
                                    window.focus(&focus, cx);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("change-back")
                            .label("Back to the project")
                            .outline()
                            .small()
                            .on_click(self.does(|this, window, cx| {
                                this.drafts = this.drafts(cx);
                                this.change = None;
                                this.step_back(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// That only the agent looked at whether its change and the branch work
    /// together, for one that was fitted.
    fn untested(&self, page: &ChangePage, change: &Change, palette: Palette) -> Option<Div> {
        let view = self.task_now(page.number)?;
        let is_untested = !page.was_at_work && view.task.is_fitted_untested(change);
        is_untested.then(|| {
            let says = change_words::untested(self.project.project.check.is_some());
            before_line((Bears::Know, says), palette)
        })
    }

    pub(super) fn change_body(&self, page: &ChangePage, palette: Palette) -> Div {
        // What stops a merge is on the list of what to know already.
        let before = page.change.as_deref();
        let before = before.map(|change| change_words::before(change, page.as_edits));
        let before = before.unwrap_or_default();
        let trouble = page.trouble.clone();
        let trouble = trouble.filter(|why| before.iter().all(|(_, says)| says != why));
        let trouble = trouble.map(|why| said(why, palette.warn));
        let body = v_flex().gap(space::S6).children(trouble);
        let Some(change) = &page.change else {
            let looking = !page.look_failed || self.is_looking(page.number);
            let again = page.look_failed && !page.is_gone;
            return body
                .children(looking.then(|| said("Looking at what the agent changed…", palette.text)))
                .children(again.then(|| self.look_again(page)));
        };
        let now = self.task_now(page.number).map(|view| &view.now);
        let at_work = match now {
            Some(TaskNow::Checking(step)) => Some(format!(
                "{}. Whatever you decide stops that first.",
                check_words::step(*step)
            )),
            _ => page.was_at_work.then(|| change_words::AT_WORK.to_owned()),
        };
        let at_work = at_work.map(|says| said(says, palette.warn));
        let checked = (!page.was_at_work)
            .then(|| self.check_of(page.number, change, palette))
            .flatten();
        let ignored = change.ignored.as_ref();
        let ignored = ignored.map(|it| self::ignored(it, change.files.is_empty(), palette));
        if change.files.is_empty() {
            let left = change_words::left_out(&change.left_out);
            let nothing = self.only_in(page.number).is_none();
            let nothing = nothing.then(|| {
                let (says, why) = change_words::nothing(change);
                v_flex()
                    .gap(space::S3)
                    .child(said(says, palette.text))
                    .children(why.into_iter().map(|line| before_line(line, palette)))
            });
            return body
                .children(at_work)
                .children(nothing)
                .children(checked)
                .children(ignored)
                .children(left.map(|line| before_line(line, palette)));
        }
        let before = v_flex()
            .gap(space::S3)
            .children(before.into_iter().map(|line| before_line(line, palette)))
            .children(checked)
            .children(self.untested(page, change, palette))
            .children(ignored)
            .child(self.asks_again(page));
        let files = change.files.iter().enumerate();
        let files = files.map(|(nth, file)| self.file(page, nth, file, palette));
        body.children(at_work)
            .child(sent::section("BEFORE YOU DECIDE", before, palette))
            .child(sent::section(
                "WHAT IT CHANGED",
                v_flex().gap(space::S4).children(files),
                palette,
            ))
    }

    /// A file of the change, with its lines where they are wanted.
    fn file(&self, page: &ChangePage, nth: usize, file: &ChangedFile, palette: Palette) -> Div {
        let path = file.path.clone();
        let is_open = page.opened.contains(&path);
        let name = change_words::name(&path);
        let toggle = if is_open { "Hide" } else { "Show" };
        let (come, go) = file.lines.unwrap_or_default();
        let count = |many: u64, sign: &str, color| {
            (many > 0).then(|| {
                let says = format!("{sign}{many}");
                div().typeset(Type::META).text_color(color).child(says)
            })
        };
        let head = h_flex()
            .gap(space::S4)
            .justify_between()
            .child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap_x(space::S4)
                    .child(div().min_w_0().typeset(Type::META).child(name.clone()))
                    .children(change_words::how(file).map(|how| sent::quiet(how, palette))),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::S3)
                    .children(count(come, "+", palette.ok))
                    .children(count(go, "−", palette.bad))
                    .child(
                        Button::new(("change-file", nth))
                            .label(toggle)
                            .accessibility_label(format!("{toggle} what differs in {name}"))
                            .ghost()
                            .small()
                            .on_click(self.does({
                                let path = path.clone();
                                move |this, _, cx| this.toggle_lines(&path, cx)
                            })),
                    ),
            );
        let lines = is_open.then(|| match page.lines.get(&path) {
            Some(Lines::Read(differs)) => {
                let is_whole = page.whole.contains(&path);
                self.lines(nth, file, differs, is_whole, palette)
            }
            Some(Lines::Not(why)) => said(why.clone(), palette.warn),
            Some(Lines::Reading) | None => sent::quiet("Reading it…", palette),
        });
        v_flex().gap(space::S2).child(head).children(lines)
    }

    fn lines(
        &self,
        nth: usize,
        file: &ChangedFile,
        differs: &Differs,
        is_whole: bool,
        palette: Palette,
    ) -> Div {
        let rows = &differs.rows.rows;
        let notes = differs.rows.notes.iter();
        let notes = notes.map(|note| sent::quiet(change_words::note(*note), palette));
        let all = v_flex().gap(space::S2).children(notes);
        if rows.is_empty() {
            let says = match (file.lines, differs.rows.notes.is_empty()) {
                (None, _) => "It is not text, so there are no lines to show.",
                (Some(_), true) => "None of its lines changed.",
                (Some(_), false) => return all,
            };
            return all.child(sent::quiet(says, palette));
        }
        let most = if is_whole { LINES_MAX } else { LINES };
        let more = rows.len().saturating_sub(most);
        let shows = change_box(
            rows.iter().take(most).map(|row| line(row, palette)),
            palette,
        );
        let rest = match (more, is_whole) {
            (0, _) if differs.is_cut => {
                Some("There is more than this. Read the rest in the worktree.".to_owned())
            }
            (0, _) => None,
            (more, true) => Some(format!("{more} more lines. Read them in the worktree.")),
            (_, false) => None,
        };
        let path = file.path.clone();
        let all_of_it = (more > 0 && !is_whole).then(|| {
            h_flex().child(
                Button::new(("change-lines", nth))
                    .label(format!("Show {more} more lines"))
                    .outline()
                    .small()
                    .on_click(self.does(move |this, _, cx| {
                        if let Some(page) = &mut this.change {
                            page.whole.insert(path.clone());
                            cx.notify();
                        }
                    })),
            )
        });
        all.child(shows)
            .children(all_of_it)
            .children(rest.map(|rest| sent::quiet(rest, palette)))
    }

    /// What the person can do with the change.
    pub(super) fn changes_foot(
        &self,
        page: &ChangePage,
        palette: Palette,
        cx: &App,
    ) -> Option<Div> {
        let number = page.number;
        let is_settling = self.is_settling(number);
        let keeps_it = self.tasks().map(|view| {
            let others = view.come_after(number).map(|one| one.task.number);
            others.collect::<Vec<_>>()
        });
        let keeps_it = keeps_it.and_then(|others| change_words::kept_by(&others));
        // One that is looked at again may be about to change.
        let is_open = page.is_open() && !is_settling && !self.is_looking(number);
        let is_empty = page
            .change
            .as_ref()
            .is_some_and(|change| change.files.is_empty());
        let only_in = self.only_in(number);
        if page.is_gone || (is_empty && only_in.is_none()) {
            // An agent that fitted its change may have dropped it too soon.
            let change = page.change.as_ref().filter(|_| !page.is_gone);
            let is_busy = self.is_busy(number) || page.was_at_work;
            let other = change.and_then(|it| self.other_version(it, is_open && !is_busy));
            return Some(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(
                        Button::new("change-close")
                            .label(if is_settling {
                                "Closing it…"
                            } else {
                                "Close task"
                            })
                            .primary()
                            .small()
                            .disabled(!is_open)
                            .on_click(self.does(|this, _, cx| this.close(cx))),
                    )
                    .children(other.map(Button::outline)),
            );
        }
        if page.change.is_none() && !page.look_failed {
            return None;
        }
        Some(match (page.about, &page.change) {
            // Git alone has what there is to merge.
            (About::Merge | About::Keep, _) if only_in.is_some() => {
                h_flex().child(self.turns_to(About::ThrowAway, is_settling))
            }
            (About::Merge, Some(change)) => {
                self.merges(page, change, is_open, is_settling, palette, cx)
            }
            (About::Keep, Some(change)) => {
                let keeps_it = keeps_it.map(|says| said(says, palette.warn));
                let keeps = self.keeps(page, change, is_open, is_settling, palette, cx);
                v_flex().gap(space::S3).children(keeps_it).child(keeps)
            }
            // Nothing was seen of it, so nothing else can be done with it.
            (About::Merge | About::Keep, None) => {
                h_flex().child(self.turns_to(About::ThrowAway, is_settling))
            }
            (About::ThrowAway, _) => {
                let throws = Button::new("change-throw-away")
                    .label(if is_settling {
                        "Throwing it away…"
                    } else {
                        "Throw it away"
                    })
                    .danger()
                    .small()
                    .disabled(!is_open)
                    .on_click(self.does(|this, _, cx| this.throw_away(cx)));
                v_flex()
                    .gap(space::S3)
                    .children(
                        page.look_failed
                            .then(|| said(change_words::UNSEEN, palette.warn)),
                    )
                    .children(only_in.map(|commit| said(check_words::loses(commit), palette.bad)))
                    .child(said(change_words::THROWN_AWAY, palette.warn))
                    .children(keeps_it.map(|says| said(says, palette.warn)))
                    .child(self.answers(throws, is_settling))
            }
        })
    }

    /// The button that does it, and the one that doesn't.
    fn answers(&self, does: Button, is_settling: bool) -> Div {
        h_flex().flex_wrap().gap(space::S3).child(does).child(
            Button::new("change-not-now")
                .label("Back")
                .outline()
                .small()
                .disabled(is_settling)
                .on_click(self.does(|this, window, cx| {
                    this.is_about(About::Merge, window, cx);
                })),
        )
    }

    /// The button that puts the other version of a change in its place.
    fn other_version(&self, change: &Change, is_open: bool) -> Option<Button> {
        change.has_other_version.then(|| {
            let (label, tip) = change_words::other_version(change);
            Button::new("change-other")
                .label(label)
                .tooltip(tip)
                .small()
                .disabled(!is_open)
                .on_click(self.does(|this, _, cx| this.swap(cx)))
        })
    }

    /// The button that asks about another way.
    fn turns_to(&self, about: About, is_settling: bool) -> Button {
        let (id, says) = match about {
            About::Keep => ("change-keep", "Keep as a branch…"),
            About::Merge | About::ThrowAway => ("change-throw", "Throw away…"),
        };
        Button::new(id)
            .label(says)
            .outline()
            .small()
            .disabled(is_settling)
            .on_click(self.does(move |this, window, cx| this.is_about(about, window, cx)))
    }

    fn merges(
        &self,
        page: &ChangePage,
        change: &Change,
        is_open: bool,
        is_settling: bool,
        palette: Palette,
        cx: &App,
    ) -> Div {
        let number = page.number;
        let onto = change_words::goes_to(change, page.as_edits);
        let says_nothing = !page.as_edits && page.typed(cx).trim().is_empty();
        let takes = |id: &'static str, says: &'static str, as_edits: bool| {
            let button = Button::new(id).label(says).small().disabled(is_settling);
            one_of(button, page.as_edits == as_edits, palette).on_click(self.does(
                move |this, _, cx| {
                    if let Some(page) = &mut this.change {
                        page.as_edits = as_edits;
                        page.trouble = None;
                    }
                    this.the_buttons_moved(cx);
                },
            ))
        };
        let how = h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(takes("change-commit", "As one commit", false))
            .child(takes("change-edits", "As edits you commit", true));
        let message = (!page.as_edits).then(|| {
            Textarea::new(&page.message)
                .aria_label("What the commit says")
                .disabled(is_settling)
        });
        let merge: SharedString = match (is_settling, onto) {
            (true, _) => "Merging it…".into(),
            (false, Some(_)) if page.as_edits => "Put it in your folder".into(),
            (false, Some(onto)) => format!("Merge into {}", one_line(onto, 40)).into(),
            (false, None) => "Merge".into(),
        };
        let is_busy = self.is_busy(number) || page.was_at_work;
        let clashes = change_words::can_be_fitted(change).filter(|_| !page.as_edits);
        let is_kept = clashes.is_some() && change_words::keeps_the_fitted(change);
        let fits = clashes.map(|files| {
            let is_shut = !is_open || is_busy;
            self.fits_it(number, files, is_shut, is_kept, palette)
        });
        let (fits, below) = fits.unzip();
        // Nothing can be merged then, so the way on is the first button.
        let merges = fits.is_none().then(|| {
            Button::new("change-merge")
                .label(merge)
                .map(|button| match self.may_be_right(number) {
                    true => button.primary(),
                    false => button.outline(),
                })
                .small()
                .disabled(!is_open || onto.is_none() || says_nothing)
                .on_click(self.does(|this, _, cx| this.merge(cx)))
        });
        let message = message.filter(|_| fits.is_none());
        let other = self.other_version(change, is_open && !is_busy);
        let other = other.map(|button| match is_kept {
            true => button.primary(),
            false => button.outline(),
        });
        let (first, other) = if is_kept {
            (other, None)
        } else {
            (None, other)
        };
        v_flex()
            .gap(space::S3)
            .child(how)
            .children(message)
            .children(below)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .children(first)
                    .children(fits)
                    .children(merges)
                    .children(other)
                    .child(self.turns_to(About::Keep, is_settling))
                    .child(self.turns_to(About::ThrowAway, is_settling))
                    .children(self.can_begin_from(number).then(|| {
                        Button::new("change-check")
                            .label("New task from it…")
                            .tooltip("Hand out a task that begins with this change")
                            .outline()
                            .small()
                            .disabled(is_settling)
                            .on_click(self.does(move |this, window, cx| {
                                this.begin_from(number, window, cx);
                            }))
                    }))
                    // The reason itself may be scrolled out of sight.
                    .children(
                        (onto.is_none() && clashes.is_none())
                            .then(|| sent::quiet(change_words::STOPPED, palette)),
                    ),
            )
    }

    /// The button that has the agent of a task fit its change to the branch,
    /// and what comes of it. `is_kept` says that a fitted one is there to take
    /// again, which costs nothing and so comes first.
    fn fits_it(
        &self,
        number: u32,
        files: usize,
        is_shut: bool,
        is_kept: bool,
        palette: Palette,
    ) -> (Button, Div) {
        let view = self.task_now(number);
        let agent = view.and_then(|view| view.task.agent.as_deref());
        let who = agent.map_or_else(|| "its agent".to_owned(), |name| one_line(name, 40));
        let project = self.tasks().map(|view| &view.spending);
        let task = view.map(|view| &view.spending);
        let is_used_up = task.into_iter().chain(project).any(Spending::is_used_up);
        let below = if is_used_up {
            said(change_words::USED_UP, palette.warn)
        } else if is_kept {
            sent::quiet(change_words::fits_it_again(&who), palette)
        } else {
            let who = agent.map_or_else(|| "Its agent".to_owned(), |_| who.clone());
            sent::quiet(change_words::fits_it(&who, files), palette)
        };
        let button = Button::new("change-fit")
            .label(format!("Have {who} fit it in"))
            .map(|button| match is_kept {
                true => button.outline(),
                false => button.primary(),
            })
            .small()
            .disabled(is_shut || is_used_up)
            .on_click(self.does(|this, _, cx| this.fit(cx)));
        (button, below)
    }

    fn keeps(
        &self,
        page: &ChangePage,
        change: &Change,
        is_open: bool,
        is_settling: bool,
        palette: Palette,
        cx: &App,
    ) -> Div {
        let is_named = !page.branch.read(cx).value().trim().is_empty();
        let says_something = !page.typed(cx).trim().is_empty();
        let keeps = Button::new("change-keeps")
            .label(if is_settling {
                "Keeping it…"
            } else {
                "Keep as a branch"
            })
            .primary()
            .small()
            .disabled(!is_open || !is_named || !says_something)
            .on_click(self.does(|this, _, cx| this.keep(cx)));
        v_flex()
            .gap(space::S3)
            .child(sent::quiet(change_words::KEPT, palette))
            .child(label("BRANCH", palette))
            .child(
                Input::new(&page.branch)
                    .aria_label("The name of the branch")
                    .disabled(is_settling),
            )
            .child(label("WHAT ITS COMMIT SAYS", palette))
            .child(
                Textarea::new(&page.message)
                    .aria_label("What its commit says")
                    .disabled(is_settling),
            )
            .children(
                change
                    .wants_signing
                    .then(|| said(change_words::KEPT_UNSIGNED, palette.warn)),
            )
            .child(self.answers(keeps, is_settling))
    }
}

/// How something bears on a merge, with its mark.
pub(super) fn before_line((bears, says): (Bears, String), palette: Palette) -> Div {
    let (color, is_full) = match bears {
        Bears::Well => (palette.ok, true),
        Bears::Know => (palette.warn, true),
        Bears::Stops => (palette.bad, false),
    };
    h_flex()
        .items_start()
        .gap(space::S3)
        .child(div().flex_none().pt(px(5.0)).child(mark(color, is_full)))
        .child(
            div()
                .min_w_0()
                .typeset(Type::UI)
                .child(SharedString::from(says)),
        )
}

/// The files that git ignores and that go with the worktree, with the way to
/// them.
fn ignored(ignored: &Ignored, is_empty: bool, palette: Palette) -> Div {
    let says = change_words::ignored(&ignored.files, ignored.more, is_empty);
    let copied = ignored.top.clone();
    let first = ignored.files.first().map(|file| ignored.top.join(file));
    let shown = first.unwrap_or_else(|| copied.clone());
    v_flex()
        .gap(space::S3)
        .child(before_line((Bears::Know, says), palette))
        .child(
            h_flex()
                .gap(space::S3)
                .pl(size::MARK + space::S3)
                .child(
                    Button::new("change-show-ignored")
                        .label("Show in its folder")
                        .accessibility_label("Show the first ignored file in its folder")
                        .outline()
                        .small()
                        .on_click(move |_, _, cx| cx.reveal_path(&shown)),
                )
                .child(CopyButton::new(
                    "change-copy-worktree",
                    "Copy the worktree's path",
                    move || copied.display().to_string(),
                )),
        )
}

/// One line of a file.
fn line(row: &Row, palette: Palette) -> Div {
    let (sign, color, ground) = match row.kind {
        Kind::Same => (" ", palette.mute, None),
        Kind::Removed => ("−", palette.bad, Some(palette.bad)),
        Kind::Added => ("+", palette.ok, Some(palette.ok)),
        Kind::Gap => ("·", palette.mute, None),
    };
    let is_same = matches!(row.kind, Kind::Same | Kind::Gap);
    let number = row.number.map(|number| number.to_string());
    h_flex()
        .items_start()
        .px(space::S3)
        .gap(space::S3)
        .when_some(ground, |line, color| line.bg(palette.wash(color)))
        .child(
            div()
                .flex_none()
                .w(NUMBER)
                .text_right()
                .text_color(palette.mute)
                .children(number),
        )
        .child(div().flex_none().text_color(color).child(sign))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(if is_same { palette.mute } else { palette.text })
                .child(SharedString::from(row.text.clone())),
        )
}
