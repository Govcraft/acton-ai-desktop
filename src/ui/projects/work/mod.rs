//! One project, opened: its tasks by what they need, giving an agent a new
//! one, and the chat of a task.
//!
//! The page draws what the app's actor for the tasks publishes
//! ([`TasksView`]) and sends back what the person does. What is typed here
//! and was not sent is kept in [`Drafts`], which outlive the page.

mod change;
mod change_words;
mod form;
mod raise;
mod task;
mod words;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::agents::AgentSource;
use acton_ai::projects::FoundProject;
use acton_ai::projects::work::{ProjectView, TaskNow, TaskStage, TaskView};
use acton_ai::types::ChangeId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, SharedString, Task, WeakEntity, Window,
    div,
};

use crate::tasks::{Bridge, Done, Intent, Intents, NotDone, Order, OrderId, TasksView};
use crate::theme::{self, Palette, Type, Typeset as _, space};
use crate::trust::shown::one_line;
use crate::ui::check::said;
use crate::ui::copy::CopyButton;
use crate::ui::projects::limit;
use crate::ui::projects::words::{LINE_MAX, folders, sentence};
use crate::ui::reveal::Reveal;
use crate::ui::{chrome, sent};

use change::ChangePage;
use form::Form;
pub(super) use raise::ChangesProject;
use raise::Raising;
use task::TaskPage;
pub(super) use words::count;

/// What came of the last thing that was asked for, over the tasks.
const NEWS: &str = "work-news";

/// How much is shown of what was typed too late. Copying takes all of it.
const UNSENT_MAX: usize = 400;

/// A new task as it was typed, and not handed out.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Draft {
    agent: Option<Arc<str>>,
    words: String,
    writes: bool,
    /// A limit of its own, as it is typed.
    limit: Option<limit::Typed>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            agent: None,
            words: String::new(),
            writes: true,
            limit: None,
        }
    }
}

/// What is typed on this page and was not sent, of all projects.
#[derive(Clone, Debug, Default)]
pub(in crate::ui) struct Drafts {
    /// New tasks, by the key of their project.
    new: HashMap<Arc<str>, Draft>,
    /// What was typed to the agent of a task.
    said: HashMap<(Arc<str>, u32), String>,
    /// What the commit of a task's change is to say. It is no message to
    /// anybody, so nobody is asked before it goes with the app.
    commits: HashMap<(Arc<str>, u32), String>,
    /// What was typed to agents whose tasks were over before it was sent, by
    /// project and task, until the person puts it away. Nobody can send it
    /// any more, so nobody is asked about it either.
    late: Vec<(Arc<str>, u32, String)>,
}

impl Drafts {
    /// Whether nothing is typed that could still be sent.
    pub(super) fn is_empty(&self) -> bool {
        self.new.is_empty() && self.said.is_empty()
    }

    /// Whether there is something that came too late.
    pub(super) const fn has_late(&self) -> bool {
        !self.late.is_empty()
    }

    fn keep_new(&mut self, key: &Arc<str>, draft: Draft) {
        if draft.words.trim().is_empty() {
            self.new.remove(key);
        } else {
            self.new.insert(Arc::clone(key), draft);
        }
    }

    /// Sets aside what was typed to agents of tasks of a project that are
    /// over, which nobody can send any more.
    fn too_late(&mut self, key: &Arc<str>, is_over: impl Fn(u32) -> bool) {
        let ends = |(of, number): &(Arc<str>, u32)| of == key && is_over(*number);
        self.commits.retain(|task, _| !ends(task));
        let late = self.said.extract_if(|task, _| ends(task));
        let mut late: Vec<_> = late.map(|((_, number), words)| (number, words)).collect();
        late.sort_unstable();
        let late = late.into_iter();
        self.late
            .extend(late.map(|(number, words)| (Arc::clone(key), number, words)));
    }

    fn keep_said(&mut self, key: &Arc<str>, number: u32, words: String) {
        let task = (Arc::clone(key), number);
        if words.trim().is_empty() {
            self.said.remove(&task);
        } else {
            self.said.insert(task, words);
        }
    }
}

/// What the person asked for and has heard nothing of yet.
enum Asked {
    HandOut,
    /// Something of this task's, from the list or over its chat.
    Of(u32),
    /// That it may use something else.
    Limit(u32),
    /// That its chat is shown.
    Open(u32),
    /// What it changed.
    Look(u32),
    /// The lines of a file of its change.
    Read(u32, ChangeId, PathBuf),
    /// What the person decided about its change.
    Settle(u32),
}

/// A project that is open.
pub(super) struct Board {
    intents: Intents,
    view: TasksView,
    project: Arc<FoundProject>,
    key: Arc<str>,
    /// Who there is to give a task to.
    agents: Vec<Arc<str>>,
    drafts: Drafts,
    /// The task that is typed. The list or a task without one.
    form: Option<Form>,
    task: Option<TaskPage>,
    /// The change of a task, in front of its chat.
    change: Option<ChangePage>,
    asked: Vec<(OrderId, Asked)>,
    /// The orders that opened the chat of the task, or are to.
    looks: Vec<OrderId>,
    /// What came of the last thing, and whether it went wrong.
    news: Option<(String, bool)>,
    /// What a task may use from now on, as the person types it.
    raising: Option<Raising>,
    /// The same, half typed when the agent asked something.
    set_aside: Option<Raising>,
    reveal: Reveal,
    /// What takes the keyboard when a field is put away.
    rest: FocusHandle,
    me: WeakEntity<Self>,
    _feed: Task<()>,
}

/// What a page is opened with.
pub(super) struct Opens {
    pub(super) ends: Bridge,
    pub(super) project: FoundProject,
    /// The agents that the window knows, and the folder it knows them for.
    pub(super) agents: Vec<(Arc<str>, AgentSource)>,
    pub(super) here: Option<PathBuf>,
    pub(super) drafts: Drafts,
    pub(super) rest: FocusHandle,
}

impl Board {
    pub(super) fn new(opens: Opens, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Opens {
            ends,
            project,
            agents,
            here,
            drafts,
            rest,
        } = opens;
        let Bridge { intents, mut feed } = ends;
        intents.send(Intent::Show(Box::new(project.clone())));
        let view = feed.latest();
        let listening = cx.spawn_in(window, async move |this, cx| {
            while feed.changed().await {
                let view = feed.latest();
                let taken = this.update_in(cx, |this, window, cx| this.take(view, window, cx));
                if taken.is_err() {
                    break;
                }
            }
        });
        cx.on_release(|this, _| this.leave_the_task()).detach();
        Self {
            intents,
            view,
            key: Arc::from(project.key.as_str()),
            agents: there_are(&project, agents, here.as_deref()),
            project: Arc::new(project),
            drafts,
            form: None,
            task: None,
            change: None,
            asked: Vec::new(),
            looks: Vec::new(),
            news: None,
            raising: None,
            set_aside: None,
            reveal: Reveal::default(),
            rest,
            me: cx.weak_entity(),
            _feed: listening,
        }
    }

    pub(super) const fn reveal(&self) -> &Reveal {
        &self.reveal
    }

    /// Whether a chat is shown, which scrolls by itself.
    pub(super) fn fills(&self) -> bool {
        self.change.is_none() && self.task.as_ref().is_some_and(TaskPage::has_chat)
    }

    /// What this is open for.
    pub(super) fn key(&self) -> &str {
        &self.key
    }

    /// The project's file says something else now.
    pub(super) fn is_now(&mut self, project: &FoundProject) {
        if *self.project != *project {
            self.project = Arc::new(project.clone());
        }
    }

    /// Everything that is typed and was not sent.
    pub(super) fn drafts(&self, cx: &App) -> Drafts {
        let mut drafts = self.drafts.clone();
        if let Some(form) = &self.form {
            drafts.keep_new(&self.key, form.draft(cx));
        }
        if let Some(task) = &self.task {
            drafts.keep_said(&self.key, task.number, task.typed(cx));
        }
        if let Some(change) = &self.change {
            let task = (Arc::clone(&self.key), change.number);
            drafts.commits.insert(task, change.typed(cx));
        }
        drafts
    }

    /// Has the tasks looked at again: another program may have worked on
    /// them.
    pub(super) fn look(&self) {
        let project = Box::new((*self.project).clone());
        self.intents.send(Intent::Show(project));
    }

    /// Whether something is in front of the list of tasks.
    pub(super) const fn has_begun(&self) -> bool {
        self.form.is_some() || self.task.is_some() || self.change.is_some()
    }

    /// Goes back to the list of tasks. What was typed stays with the page.
    pub(super) fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.change.is_some() {
            self.leave_change(window, cx);
            return;
        }
        if self.raising.is_some() {
            self.leave_the_limit(window, cx);
            return;
        }
        let leaves_a_no = self
            .task
            .as_ref()
            .and_then(|task| task.writing_no(window, cx));
        if let Some(asked) = leaves_a_no {
            self.leave_no(&asked, window, cx);
            return;
        }
        self.drafts = self.drafts(cx);
        self.form = None;
        self.leave_the_task();
        self.reveal.rewind();
        window.focus(&self.rest, cx);
        cx.notify();
    }

    fn leave_the_task(&mut self) {
        self.task = None;
        self.raising = None;
        self.set_aside = None;
        for look in self.looks.drain(..) {
            self.intents.send(Intent::Leave(look));
        }
    }

    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        if self.change.is_some() {
            return self.rest.clone();
        }
        if let Some(raising) = &self.raising {
            return raising.focus(cx);
        }
        let form = self.form.as_ref().map(|form| form.focus(cx));
        let task = || self.task.as_ref().map(|task| task.focus(cx));
        form.or_else(task).unwrap_or_else(|| self.rest.clone())
    }

    fn does(
        &self,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let me = self.me.clone();
        move |_, window, cx| {
            // Fails only when the window has closed.
            let _ = me.update(cx, |this, cx| does(this, window, cx));
        }
    }

    /// The tasks, once they were read.
    fn tasks(&self) -> Option<&ProjectView> {
        self.view.project(&self.key)
    }

    fn ask(&mut self, order: Order, asked: Asked) {
        self.news = None;
        self.ask_quietly(order, asked);
    }

    /// The same for something that follows from what the person did.
    fn ask_quietly(&mut self, order: Order, asked: Asked) {
        let id = self.intents.make(&self.key, order);
        if matches!(asked, Asked::Open(_)) {
            self.looks.push(id.clone());
        }
        self.asked.push((id, asked));
    }

    /// Whether something is under way with this task.
    fn is_busy(&self, number: u32) -> bool {
        let mut asked = self.asked.iter().map(|(_, asked)| asked);
        asked.any(|asked| {
            matches!(asked, Asked::Of(it) | Asked::Open(it) | Asked::Settle(it) | Asked::Limit(it) if *it == number)
        })
    }

    fn take(&mut self, view: TasksView, window: &mut Window, cx: &mut Context<Self>) {
        self.view = view;
        let asked = std::mem::take(&mut self.asked);
        for (id, asked) in asked {
            match self.view.came_of(&id).cloned() {
                Some(came) => self.came(&asked, came, window, cx),
                None => self.asked.push((id, asked)),
            }
        }
        self.follow_the_task();
        self.follow_the_change();
        self.give_back_unsent(window, cx);
        cx.notify();
    }

    /// Takes what was typed to the agent of a task that is over by now out of
    /// what can be sent, and shows it as that.
    fn give_back_unsent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tasks) = self.view.project(&self.key) else {
            return;
        };
        let over = tasks.tasks.iter();
        let over = over.filter(|view| view.task.stage.is_over());
        let over: HashSet<u32> = over.map(|view| view.task.number).collect();
        let page = self.task.as_ref();
        if let Some(page) = page.filter(|page| over.contains(&page.number)) {
            let typed = page.typed(cx);
            if !typed.trim().is_empty() {
                self.drafts.keep_said(&self.key, page.number, typed);
                page.empties(window, cx);
            }
        }
        self.drafts
            .too_late(&self.key, |number| over.contains(&number));
    }

    /// What was typed to agents and came too late, of one task or of all.
    fn came_too_late(&self, of: Option<u32>, palette: Palette) -> Option<Div> {
        let late = self.drafts.late.iter();
        let late =
            late.filter(|(key, number, _)| *key == self.key && of.is_none_or(|of| of == *number));
        let mut unsent = late.map(|(_, number, words)| (number, words)).peekable();
        unsent.peek()?;
        let each = unsent.map(|(number, words)| {
            let (number, copied) = (*number, words.clone());
            let copy = CopyButton::new(format!("unsent-copy-{number}"), "Copy", move || {
                copied.clone()
            })
            .spoken(format!("Copy what you typed to the agent of task {number}"));
            let away = Button::new(("unsent-away", number as usize))
                .label("Dismiss")
                .ghost()
                .small()
                .on_click(self.does(move |this, _, cx| {
                    let key = Arc::clone(&this.key);
                    let late = &mut this.drafts.late;
                    late.retain(|(of, task, _)| *of != key || *task != number);
                    cx.notify();
                }));
            v_flex()
                .gap(space::S2)
                .child(said(change_words::not_sent(number), palette.warn))
                .child(sent::quiet(one_line(words, UNSENT_MAX), palette))
                .child(h_flex().gap(space::S3).child(copy).child(away))
        });
        Some(v_flex().gap(space::S5).children(each))
    }

    fn came(
        &mut self,
        asked: &Asked,
        came: Result<Done, NotDone>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (asked, came) {
            (Asked::HandOut, Ok(Done::Task(task))) => {
                if self.form.take().is_some() {
                    window.focus(&self.rest, cx);
                }
                self.drafts.new.remove(&self.key);
                self.tell(format!("Handed out as task {}.", task.number), false);
            }
            (Asked::HandOut, Err(why)) => match &mut self.form {
                Some(form) => form.refused(words::not_done(&why)),
                None => self.tell(words::not_done(&why), true),
            },
            (Asked::Open(number), came) => self.opened(*number, came, window, cx),
            (Asked::Look(number), came) => self.looked(*number, came, cx),
            (Asked::Read(..), came) => self.lines_are(asked, came),
            (Asked::Settle(number), came) => self.settled(*number, came, window, cx),
            (Asked::Limit(number), came) => self.limited(*number, came, window, cx),
            (Asked::Of(number), Err(why)) => {
                let says = words::not_done(&why);
                match self.task.as_mut().filter(|task| task.number == *number) {
                    Some(task) => task.refused(says),
                    None => self.tell(says, true),
                }
            }
            (Asked::Of(number), Ok(_)) => {
                let task = self.task.as_mut().filter(|task| task.number == *number);
                if let Some(task) = task {
                    task.done();
                }
            }
            (_, Ok(_)) => {}
        }
    }

    fn tell(&mut self, says: String, wrong: bool) {
        self.news = Some((says, wrong));
        self.reveal.show(NEWS);
    }

    /// The name of the project and the ways on, which stay in sight.
    pub(super) fn bar(&self, palette: Palette) -> AnyElement {
        if let Some(change) = &self.change {
            return self.over_a_change(change, palette);
        }
        if let Some(task) = &self.task {
            return self.over_a_task(task, palette);
        }
        let name = one_line(&self.project.project.name, LINE_MAX);
        let name = if self.form.is_some() {
            format!("New task for {name}")
        } else {
            name
        };
        h_flex()
            .gap(space::S5)
            .justify_between()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .typeset(Type::UI_STRONG)
                    .child(name),
            )
            .children(self.form.is_none().then(|| {
                Button::new("work-new")
                    .label("New task")
                    .primary()
                    .small()
                    .disabled(self.tasks().is_none())
                    .on_click(self.does(Self::begin_a_task))
            }))
            .into_any_element()
    }

    /// What stays in sight at the bottom.
    pub(super) fn foot(&self, palette: Palette, cx: &App) -> Option<AnyElement> {
        if let Some(form) = &self.form {
            return Some(self.forms_foot(form, palette, cx).into_any_element());
        }
        if let Some(change) = &self.change {
            let foot = self.changes_foot(change, palette, cx);
            return foot.map(IntoElement::into_any_element);
        }
        self.task
            .as_ref()
            .and_then(|task| self.tasks_foot(task, palette, cx))
            .map(IntoElement::into_any_element)
    }

    /// One task of the list, with what can be done to it from here.
    fn row(&self, view: &TaskView, palette: Palette) -> Div {
        let number = view.task.number;
        let part = words::Part::of(view);
        let title = one_line(&view.task.title, LINE_MAX);
        let color = match (part, &view.task.stage) {
            (words::Part::NeedsYou, _) => palette.warn,
            (_, TaskStage::Failed { .. }) => palette.bad,
            _ => palette.text,
        };
        let is_busy = self.is_busy(number);
        let button = |what: &str, label: &'static str| {
            Button::new(SharedString::from(format!("task-{what}-{number}")))
                .label(label)
                .accessibility_label(format!("{label}: {title}"))
                .small()
        };
        let opens = button(
            "open",
            if part == words::Part::NeedsYou {
                "Answer"
            } else {
                "Open"
            },
        )
        .on_click(self.does(move |this, window, cx| this.show_task(number, window, cx)));
        let opens = if part == words::Part::NeedsYou {
            opens.primary()
        } else {
            opens.outline()
        };
        let begins = view.now == TaskNow::AtRest && view.task.stage == TaskStage::Waiting;
        let begins = begins.then(|| {
            button("begin", "Begin")
                .outline()
                .disabled(is_busy)
                .on_click(self.does(move |this, _, cx| {
                    this.ask(Order::Start(number), Asked::Of(number));
                    cx.notify();
                }))
        });
        let raises = raise::is_wanted(view).then(|| {
            button("limit", "Raise its limit…")
                .outline()
                .disabled(is_busy)
                .on_click(self.does(move |this, window, cx| this.raise(number, window, cx)))
        });
        let has_change = part == words::Part::Answered && change::is_there(view);
        let changes = has_change.then(|| {
            button("change", "See the change")
                .outline()
                .on_click(self.does(move |this, window, cx| this.show_change(number, window, cx)))
        });
        v_flex()
            .gap(space::S2)
            .pt(space::S3)
            .border_t_1()
            .border_color(palette.line)
            .child(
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
                                    .typeset(Type::UI_STRONG)
                                    .child(format!("{number}. {title}")),
                            )
                            .child(said(words::stands(view), color))
                            .child(sent::quiet(words::used_and_who(view), palette)),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap(space::S3)
                            .children(begins)
                            .children(raises)
                            .children(changes)
                            .child(opens),
                    ),
            )
    }

    /// The tasks by what they need, and what there is to know of the project.
    fn list(&self, palette: Palette) -> Div {
        let project = &self.project.project;
        let home = chrome::home();
        let news = self.news.as_ref().map(|(says, wrong)| {
            let color = if *wrong { palette.warn } else { palette.ok };
            self.reveal.part(NEWS, said(says.clone(), color))
        });
        let goal = project.goal.as_deref().map(|goal| {
            let goal = one_line(goal, LINE_MAX);
            div().typeset(Type::UI).child(goal)
        });
        let about = v_flex().gap(space::S2).children(goal).child(sent::quiet(
            folders(&project.folders, home.as_deref()),
            palette,
        ));
        let Some(view) = self.tasks() else {
            return v_flex()
                .gap(space::S6)
                .child(about)
                .child(said(words::LOOKING, palette.text));
        };
        let nothing = view.tasks.is_empty() && view.unreadable.is_empty();
        let parts = words::Part::ALL.into_iter().filter_map(|part| {
            let tasks = view
                .tasks
                .iter()
                .filter(|task| words::Part::of(task) == part);
            // The newest of what is over is what the person looks for.
            let mut rows: Vec<_> = tasks.map(|task| self.row(task, palette)).collect();
            if part == words::Part::Over {
                rows.reverse();
            }
            (!rows.is_empty()).then(|| {
                sent::section(part.name(), v_flex().gap(space::S3).children(rows), palette)
            })
        });
        let unreadable = view.unreadable.iter().map(|file| {
            let says = format!(
                "Task {} can't be read. {}",
                file.number,
                sentence(&file.why)
            );
            said(says, palette.warn)
        });
        let in_your_folder = view.no_worktrees.as_ref().map(|why| {
            let why = sentence(&why.to_string());
            let says = format!(
                "Agents work in your folder itself, one that changes files at a time. {why}"
            );
            sent::quiet(says, palette)
        });
        v_flex()
            .gap(space::S6)
            .child(about)
            .children(self.what_it_used(&view.spending, palette))
            .children(news)
            .children(self.came_too_late(None, palette))
            .children(nothing.then(|| said(words::NONE, palette.text)))
            .children(parts)
            .children(unreadable)
            .children(in_your_folder)
    }
}

/// Who can be given a task: the agents on the project's team, or all of them
/// where it names none. The agents of a folder count for its projects alone.
fn there_are(
    project: &FoundProject,
    agents: Vec<(Arc<str>, AgentSource)>,
    here: Option<&std::path::Path>,
) -> Vec<Arc<str>> {
    let home = chrome::home().unwrap_or_default();
    let folder = project.project.folders_at(&home).into_iter().next();
    let is_here = here.is_some() && folder.as_deref() == here;
    let known = agents.into_iter();
    let known = known.filter(|(_, source)| is_here || *source == AgentSource::Own);
    let mut names: Vec<Arc<str>> = known.map(|(name, _)| name).collect();
    if let Some(team) = &project.project.team {
        // One that this window doesn't know can be the folder's own.
        names = team.iter().map(|name| Arc::from(name.as_str())).collect();
    }
    names.sort();
    names.dedup();
    names
}

impl Render for Board {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if let Some(form) = &self.form {
            return self.form(form, palette);
        }
        if let Some(change) = &self.change {
            return self.change_body(change, palette);
        }
        match &self.task {
            Some(task) => self.task_body(task, palette, cx),
            None => self.list(palette),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_to_a_task_that_is_over_are_given_back_once() {
        let (shop, other) = (Arc::from("shop"), Arc::from("other"));
        let mut drafts = Drafts::default();
        for (key, number) in [(&shop, 3), (&shop, 1), (&shop, 2), (&other, 1)] {
            drafts.keep_said(key, number, format!("words for {number}"));
        }
        drafts.commits.insert((Arc::clone(&shop), 1), "Add".into());
        drafts.too_late(&shop, |number| number != 2);
        let word = |number: u32| (Arc::clone(&shop), number, format!("words for {number}"));
        assert_eq!(drafts.late, [word(1), word(3)]);
        assert!(drafts.commits.is_empty());
        drafts.too_late(&shop, |number| number != 2);
        assert_eq!(drafts.late.len(), 2);
        // The one that goes on, and the other project's.
        assert_eq!(drafts.said.len(), 2);
        assert!(!drafts.is_empty());
        // What came too late is no reason to ask before the app closes.
        drafts.said.clear();
        assert!(drafts.is_empty() && drafts.has_late());
    }
}
