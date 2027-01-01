//! The page with the projects: which there are, in which folder, who works on
//! each and who may see it, and making, changing and deleting one without
//! leaving the app.
//!
//! The page draws what the app's actor for them publishes ([`ProjectsView`])
//! and sends back what the person does. Of its own it holds what is being
//! typed ([`editing`]) and the question before a file is deleted. What was
//! typed and not saved stays there while the person goes back to the chat.

mod check_words;
mod checks;
mod editing;
mod limit;
mod words;
mod work;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::accounting::Allowance;
use acton_ai::agents::AgentSource;
use acton_ai::agreements::FileShown;
use acton_ai::projects::{FoundProject, ProjectChangeError, ProjectFile, ProjectProblem};
use acton_ai::providers::ProviderInfo;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, ScrollHandle, SharedString,
    Task, WeakEntity, Window, div,
};

use super::check::said;
use super::reveal::Reveal;
use super::{chrome, sent};
use crate::projects::draft::{Base, Since, Typing, goes_to, text_of};
use crate::projects::state::Change;
use crate::projects::{Bridge, ChangeId, Intent, Intents, Outcome, ProjectsView};
use crate::tasks::{self, TasksView, state::Count};
use crate::theme::{self, Palette, Type, Typeset as _, space};
use crate::trust::shown::one_line;

use editing::{Editing, Typed};
pub use words::{NAME, UNSAVED_TIP, WAY_IN_TIP};
use work::{Board, Drafts, FromBoard, Opens, Part};

/// What was done last, over the list.
const NEWS: &str = "news";

/// The part of the form with what all tasks may use.
const LIMITS: &str = "limits";

/// The part of the form with how the work is checked.
const CHECK: &str = "check";

/// What is typed on the page and not saved or sent, for the window after
/// this one.
#[derive(Clone, Debug)]
pub(super) struct Unsaved {
    /// Of a project's file.
    file: Option<Typed>,
    /// To agents.
    work: Drafts,
}

/// What the page is made of.
pub(super) struct Ends {
    /// The projects, and what agents do in them. Without the latter nothing
    /// can be handed out.
    pub(super) projects: Bridge,
    pub(super) tasks: Option<tasks::Bridge>,
    /// The folder of the chat.
    pub(super) here: Option<PathBuf>,
    pub(super) unsaved: Option<Unsaved>,
    /// What takes the keyboard when a field is put away.
    pub(super) rest: FocusHandle,
}

/// The page, without its name and the way back.
pub(super) struct ProjectsPage {
    intents: Intents,
    /// Where to hear what agents do, and that now.
    tasks: Option<tasks::Bridge>,
    work: TasksView,
    /// The project whose tasks are shown.
    open: Option<Entity<Board>>,
    drafts: Drafts,
    /// The folders of projects that are not on this machine.
    gone: HashSet<PathBuf>,
    _looking: Option<Task<()>>,
    view: ProjectsView,
    /// The folder of the chat, to make a project of.
    here: Option<PathBuf>,
    /// The agents there are, by name: the person's, and those of the
    /// chat's folder.
    agents: Vec<(Arc<str>, AgentSource)>,
    /// The providers of the setup that runs.
    listed: Arc<[ProviderInfo]>,
    /// The project that is made or changed. The list without one.
    editing: Option<Editing>,
    /// The project that is changed from its own page, by key. Its page comes
    /// back afterwards.
    comes_from: Option<Arc<str>>,
    /// The file the person may be about to delete.
    removing: Option<FileShown>,
    /// The change of the list's that is under way.
    changing: Option<ChangeId>,
    /// The new limit of the project whose tasks are shown, while it is saved.
    limiting: Option<ChangeId>,
    /// What came of the last change, and whether it went wrong.
    news: Option<(String, bool)>,
    /// Where the page is scrolled to.
    reveal: Reveal,
    /// What takes the keyboard when a field is put away.
    rest: FocusHandle,
    /// The page itself, for the buttons that stand at its edges.
    page: WeakEntity<Self>,
    _feed: Task<()>,
    _work: Option<Task<()>>,
}

impl ProjectsPage {
    pub(super) fn new(ends: Ends, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Ends {
            projects,
            tasks,
            here,
            unsaved,
            rest,
        } = ends;
        let Bridge { intents, mut feed } = projects;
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
        let (file, drafts) = unsaved.map_or_else(
            || (None, Drafts::default()),
            |Unsaved { file, work }| (file, work),
        );
        let editing = file.map(|typed| Editing::again(typed, window, cx));
        let mut at_work = tasks.as_ref().map(|tasks| tasks.feed.clone());
        let work = at_work.as_mut().map(tasks::Feed::latest);
        // Whatever is in front, the way to the page says who waits.
        let following = at_work.map(|mut feed| {
            cx.spawn(async move |this, cx| {
                while feed.changed().await {
                    let view = feed.latest();
                    let taken = this.update(cx, |this, cx| {
                        this.work = view;
                        this.take_the_trial();
                        this.take_the_yes();
                        cx.notify();
                    });
                    if taken.is_err() {
                        break;
                    }
                }
            })
        });
        cx.on_release(|this, _| this.stop_trying()).detach();
        Self {
            intents,
            tasks,
            work: work.unwrap_or_default(),
            open: None,
            drafts,
            gone: HashSet::new(),
            _looking: None,
            view,
            here,
            agents: Vec::new(),
            listed: Arc::default(),
            editing,
            comes_from: None,
            removing: None,
            changing: None,
            limiting: None,
            news: None,
            reveal: Reveal::default(),
            rest,
            page: cx.weak_entity(),
            _feed: listening,
            _work: following,
        }
    }

    /// Where the page is scrolled to.
    pub(super) fn reveal<'a>(&'a self, cx: &'a App) -> &'a Reveal {
        let open = self.open.as_ref();
        open.map_or(&self.reveal, |open| open.read(cx).reveal())
    }

    /// Whether a whole file is edited here or a chat is shown, which has all
    /// the room there is.
    pub(super) fn fills(&self, cx: &App) -> bool {
        self.is_wide(cx) || self.editing.as_ref().is_some_and(Editing::is_text)
    }

    /// Whether a chat is shown, which is as wide as any other.
    pub(super) fn is_wide(&self, cx: &App) -> bool {
        let open = self.open.as_ref();
        open.is_some_and(|open| open.read(cx).fills())
    }

    /// What there is to read by page. A task's chat goes through its turns
    /// itself.
    pub(super) fn read_to(&self, cx: &App) -> Option<ScrollHandle> {
        match &self.open {
            Some(open) => open.read(cx).read_to(),
            None => Some(self.reveal.scrolled().clone()),
        }
    }

    /// Takes the keyboard to the question of the task in front, and from
    /// there to the box under its chat. Says whether there was one.
    pub(super) fn go_to_question(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.open.as_ref();
        open.is_some_and(|open| open.update(cx, |open, cx| open.go_to_question(window, cx)))
    }

    /// What the way to the page says after its name.
    pub(super) fn stands(&self) -> Option<String> {
        let Count { ask, work, .. } = self.work.count();
        work::count(ask, work)
    }

    /// The page comes to the front, where there are these `agents` and the
    /// setup `listed` these providers.
    pub(super) fn come_to(
        &mut self,
        agents: Vec<(Arc<str>, AgentSource)>,
        listed: Arc<[ProviderInfo]>,
        cx: &mut Context<Self>,
    ) {
        self.agents = agents;
        self.listed = listed;
        self.news = None;
        self.removing = None;
        self.look_for_the_folders(cx);
        self.look();
        if let Some(open) = &self.open {
            open.update(cx, |open, _| open.comes_back());
        }
        cx.notify();
    }

    /// Something else comes to the front. The page is as it was when the
    /// person is back.
    pub(super) fn goes_away(&self, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            open.update(cx, |open, _| open.goes_away());
        }
    }

    /// Has the files read again: one may have been written elsewhere.
    pub(super) fn look(&self) {
        self.intents.send(Intent::Look);
    }

    /// What was typed and is not saved, for the window after this one.
    pub(super) fn unsaved(&self, cx: &App) -> Option<Unsaved> {
        let file = self.editing.as_ref();
        let file = file.and_then(|editing| editing.unsaved(cx));
        let open = self.open.as_ref();
        let work = open.map_or_else(|| self.drafts.clone(), |open| open.read(cx).drafts(cx));
        let has_any = file.is_some() || !work.is_empty() || work.has_late();
        has_any.then_some(Unsaved { file, work })
    }

    /// The project that something is typed of and not saved, by name. `None`
    /// in it for one without a name yet.
    pub(super) fn typed_of(&self, cx: &App) -> Option<Option<String>> {
        let file = self.unsaved(cx).and_then(|unsaved| unsaved.file);
        file.map(|typed| typed.name())
    }

    /// Whether something is typed for an agent and not sent.
    pub(super) fn has_words(&self, cx: &App) -> bool {
        let unsaved = self.unsaved(cx);
        unsaved.is_some_and(|unsaved| !unsaved.work.is_empty())
    }

    /// How many agents work in the projects.
    pub(super) fn at_work(&self) -> usize {
        self.work.count().at_work
    }

    /// What a button at the page's edge does.
    fn does(
        &self,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let page = self.page.clone();
        move |_, window, cx| {
            // Fails only when the window has closed.
            let _ = page.update(cx, |page, cx| does(page, window, cx));
        }
    }

    /// Whether something was typed here that is not saved.
    pub(super) fn has_typed(&self, cx: &App) -> bool {
        let unsaved = self.unsaved(cx);
        unsaved.is_some_and(|unsaved| unsaved.file.is_some() || !unsaved.work.is_empty())
    }

    /// Whether what is typed in the form of a project is not saved.
    fn has_changes(&self, cx: &App) -> bool {
        let editing = self.editing.as_ref();
        editing.is_some_and(|editing| editing.has_changes(cx))
    }

    /// Whether something is open here that `Esc` closes before the page.
    pub(super) const fn has_begun(&self) -> bool {
        self.editing.is_some() || self.removing.is_some() || self.open.is_some()
    }

    /// Goes back one step, to the list in the end. What was typed goes only
    /// after a yes.
    pub(super) fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            if !open.update(cx, |open, cx| open.step_back(window, cx)) {
                self.go_to_all(window, cx);
            }
            return;
        }
        let has_typed = self.has_changes(cx);
        if self.removing.take().is_some() {
            window.focus(&self.rest, cx);
        } else if let Some(editing) = &mut self.editing {
            if editing.saving.is_some() {
                return;
            }
            if editing.dropping {
                editing.dropping = false;
                let focus = editing.focus(cx);
                window.focus(&focus, cx);
            } else if has_typed {
                editing.dropping = true;
            } else {
                self.close(window, cx);
            }
        }
        cx.notify();
    }

    /// What the keyboard goes to when the page comes to the front.
    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        if let Some(open) = &self.open {
            return open.read(cx).focus(cx);
        }
        let editing = self.editing.as_ref();
        editing.map_or_else(|| self.rest.clone(), |editing| editing.focus(cx))
    }

    /// Opens a project: its tasks, and a new one.
    fn open(&mut self, project: &FoundProject, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ends) = self.tasks.clone() else {
            return;
        };
        let opens = Opens {
            ends,
            project: project.clone(),
            agents: self.agents.clone(),
            here: self.here.clone(),
            drafts: self.drafts.clone(),
            rest: self.rest.clone(),
        };
        let open = cx.new(|cx| Board::new(opens, window, cx));
        cx.observe(&open, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&open, window, |this, _, event, window, cx| match event {
            FromBoard::ChangesProject(part) => this.change_the_open(*part, window, cx),
            FromBoard::HasLimit(limit) => this.limit_the_open(*limit, window, cx),
        })
        .detach();
        let focus = open.read(cx).focus(cx);
        self.open = Some(open);
        self.limiting = None;
        self.removing = None;
        self.news = None;
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Goes back to all projects.
    fn go_to_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.open.take() {
            self.drafts = open.read(cx).drafts(cx);
        }
        self.look_for_the_folders(cx);
        self.reveal.rewind();
        window.focus(&self.rest, cx);
        cx.notify();
    }

    /// Opens the form of the project whose tasks are shown, at a part of it.
    fn change_the_open(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.open.as_ref();
        let key = key.map(|open| Arc::<str>::from(open.read(cx).key()));
        let list = self.view.list.as_deref();
        let found = key.as_deref().and_then(|key| list?.get(key));
        let Some(base) = found.map(Base::from) else {
            return;
        };
        self.go_to_all(window, cx);
        self.edit(Some(base), window, cx);
        self.comes_from = key;
        if let Some(editing) = &self.editing {
            let focus = match part {
                Part::Limits => editing.limit_focus(cx),
                Part::Check => editing.fields.check.focus(cx),
            };
            window.focus(&focus, cx);
        }
        self.reveal.show(match part {
            Part::Limits => LIMITS,
            Part::Check => CHECK,
        });
    }

    /// Has the file of the project whose tasks are shown say this limit.
    fn limit_the_open(&mut self, limit: Allowance, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.clone() else {
            return;
        };
        let list = self.view.list.as_deref();
        let found = list.and_then(|list| list.get(open.read(cx).key()));
        let Some(base) = found.map(Base::from) else {
            let why = Some(words::GONE.to_owned());
            open.update(cx, |open, cx| open.limit_was_set(why, window, cx));
            return;
        };
        let text = base.project().and_then(|mut project| {
            project.budget = limit;
            text_of(&project, Some(&base))
        });
        match text {
            Ok(text) => {
                let (to, text) = (goes_to(Some(&base), false), Arc::from(text));
                let agrees = None;
                self.limiting = Some(self.intents.make(Change::Save { to, text, agrees }));
            }
            Err(why) => {
                let why = Some(words::sentence(&why.to_string()));
                open.update(cx, |open, cx| open.limit_was_set(why, window, cx));
            }
        }
    }

    /// Takes in what came of a limit that was set from the project's page.
    fn take_the_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let outcome = self.limiting.as_ref().and_then(|id| self.view.came_of(id));
        let Some(why) = outcome.map(words::went_wrong) else {
            return;
        };
        self.limiting = None;
        if let Some(open) = &self.open {
            open.update(cx, |open, cx| open.limit_was_set(why, window, cx));
        }
    }

    /// Shows the list again, or the page that the form was opened from.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_trying();
        self.editing = None;
        let list = self.view.list.as_deref();
        let from = self.comes_from.take();
        let from = from.and_then(|key| list?.get(&key).cloned());
        if let Some(project) = from {
            self.open(&project, window, cx);
            return;
        }
        self.reveal.rewind();
        window.focus(&self.rest, cx);
        cx.notify();
    }

    /// Opens a project to change it, or a new one.
    fn edit(&mut self, base: Option<Base>, window: &mut Window, cx: &mut Context<Self>) {
        self.comes_from = None;
        let editing = Editing::open(base, window, cx);
        window.focus(&editing.focus(cx), cx);
        self.editing = Some(editing);
        self.look_at_its_check();
        self.removing = None;
        self.news = None;
        self.reveal.rewind();
        cx.notify();
    }

    /// Has what is typed saved.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        if editing.saving.is_some() {
            return;
        }
        match editing.text(cx) {
            Ok(text) => {
                // What the person was shown last is what they save over.
                let (base, gone) = match &editing.since {
                    Since::Changed(now) => (Some(&**now), false),
                    Since::Gone => (editing.base.as_ref(), true),
                    Since::Same => (editing.base.as_ref(), false),
                };
                let to = goes_to(base, gone);
                // Who typed a command agreed to it, and not to one that the
                // file had already or that somebody else put there since.
                let had: Vec<_> = editing.base.iter().chain(base).collect();
                let agrees = chrome::home()
                    .and_then(|home| Typing::over(&had, home))
                    .map(Arc::new);
                let text = Arc::from(text);
                editing.saving = Some(self.intents.make(Change::Save { to, text, agrees }));
                editing.trouble = None;
            }
            Err(why) => editing.trouble = Some(why),
        }
        cx.notify();
    }

    /// Takes in what the app's actor published.
    fn take(&mut self, view: ProjectsView, window: &mut Window, cx: &mut Context<Self>) {
        self.view = view;
        self.look_for_the_folders(cx);
        self.take_the_saved(window, cx);
        self.take_the_limit(window, cx);
        self.look_at_its_check();
        if let (Some(open), Some(list)) = (&self.open, self.view.list.as_deref()) {
            open.update(cx, |open, _| {
                if let Some(project) = list.get(open.key()) {
                    open.is_now(project);
                }
            });
        }
        let outcome = self.changing.as_ref().and_then(|id| self.view.came_of(id));
        if let Some(outcome) = outcome {
            let wrong = words::went_wrong(outcome);
            let news = match (wrong, outcome) {
                (Some(why), _) => (why, true),
                (None, Outcome::Removed) => ("Deleted.".to_owned(), false),
                (None, _) => ("Done.".to_owned(), false),
            };
            self.news = Some(news);
            self.changing = None;
            self.reveal.show(NEWS);
        }
        if let (Some(editing), Some(list)) = (&mut self.editing, self.view.list.as_deref())
            && editing.saving.is_none()
            && let Some(base) = &editing.base
        {
            let since = base.since(list);
            editing.follow(since, window, cx);
        }
        cx.notify();
    }

    /// Finds out which folders are not on this machine. The disk may be a slow
    /// one, so that is done beside the window's own work.
    fn look_for_the_folders(&mut self, cx: &mut Context<Self>) {
        let (Some(list), Some(home)) = (self.view.list.as_deref(), chrome::home()) else {
            return;
        };
        let projects = list.iter();
        let folders = projects.flat_map(|found| found.project.folders_at(&home));
        let mut folders: HashSet<PathBuf> = folders.collect();
        let looking = cx.background_spawn(async move {
            folders.retain(|folder| !folder.is_dir());
            folders
        });
        self._looking = Some(cx.spawn(async move |this, cx| {
            let gone = looking.await;
            let _ = this.update(cx, |this, cx| {
                if this.gone != gone {
                    this.gone = gone;
                    cx.notify();
                }
            });
        }));
    }

    /// Takes in what came of saving what was typed.
    fn take_the_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        let Some(outcome) = editing.saving.as_ref().and_then(|id| self.view.came_of(id)) else {
            return;
        };
        if let Some(why) = words::went_wrong(outcome) {
            // That the file has changed is said over the text, with how.
            let is_shown = matches!(
                outcome,
                Outcome::NotChanged(ProjectChangeError::ChangedSince { .. })
            ) && self.view.list.is_some();
            editing.trouble = (!is_shown).then_some(why);
            editing.saving = None;
            return;
        }
        if let Outcome::Saved(found, trouble) = outcome {
            let name = one_line(&found.project.name, words::LINE_MAX);
            self.news = Some(match trouble {
                None => (format!("Saved {name}."), false),
                Some(why) => (words::not_agreed(&name, why), true),
            });
        }
        self.close(window, cx);
    }

    fn remove(&mut self, shown: FileShown, cx: &mut Context<Self>) {
        self.removing = None;
        self.changing = Some(self.intents.make(Change::Remove(shown)));
        cx.notify();
    }

    /// What stays in sight under the page's name.
    pub(super) fn bar(&self, palette: Palette, cx: &App) -> AnyElement {
        if let Some(open) = &self.open {
            let open = open.read(cx);
            if open.has_begun() {
                return open.bar(palette);
            }
            return h_flex()
                .gap(space::S5)
                .child(
                    Button::new("project-all")
                        .label("All projects")
                        .outline()
                        .small()
                        .on_click(self.does(Self::go_to_all)),
                )
                .child(div().flex_1().min_w_0().child(open.bar(palette)))
                .into_any_element();
        }
        if let Some(editing) = &self.editing {
            let name = editing.base.as_ref().map_or_else(
                || "New project".to_owned(),
                |base| {
                    let project = base.project();
                    project.map_or_else(
                        |_| "A file that is no project yet".to_owned(),
                        |project| one_line(&project.name, words::LINE_MAX),
                    )
                },
            );
            return h_flex()
                .gap(space::S5)
                .justify_between()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .typeset(Type::UI_STRONG)
                        .child(name),
                )
                .child(self.ways(editing, palette))
                .into_any_element();
        }
        h_flex()
            .child(
                Button::new("project-new")
                    .label("New project")
                    .primary()
                    .small()
                    .on_click(self.does(|this, window, cx| this.edit(None, window, cx))),
            )
            .into_any_element()
    }

    /// What stays in sight at the bottom.
    pub(super) fn foot(&self, palette: Palette, cx: &App) -> Option<AnyElement> {
        if let Some(open) = &self.open {
            return open.read(cx).foot(palette, cx);
        }
        let editing = self.editing.as_ref()?;
        Some(self.editors_foot(editing, palette, cx).into_any_element())
    }

    /// One project, with what can be done to it.
    fn row(&self, found: &FoundProject, palette: Palette, cx: &Context<Self>) -> Div {
        let project = &found.project;
        let home = chrome::home();
        let home = home.as_deref();
        let name = one_line(&project.name, words::LINE_MAX);
        let below = if self.removing.as_ref() == Some(&found.shown) {
            self.sure(found, &name, palette, cx)
        } else {
            let (base, shown) = (Base::from(found), found.shown.clone());
            let key = found.key.clone();
            h_flex()
                .gap(space::S3)
                .children(self.open_button(found, &name, cx))
                .child(self.edit_button(&name, base, cx))
                .child(
                    Button::new(SharedString::from(format!("project-delete-{}", found.key)))
                        .label("Delete…")
                        .accessibility_label(format!("Delete {name}"))
                        .ghost()
                        .small()
                        .disabled(self.changing.is_some())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // The engine refuses it then, and it looks itself.
                            let why = this.work.project(&key).and_then(words::why_it_stays);
                            this.removing = why.is_none().then(|| shown.clone());
                            this.news = why.map(|why| (why, true));
                            // The press can have been far below it.
                            if this.news.is_some() {
                                this.reveal.show(NEWS);
                            }
                            cx.notify();
                        })),
                )
        };
        let warn = |says: String| sent::quiet(says, palette).text_color(palette.warn);
        let folders = words::folders(&project.folders, home);
        let folders = if project.folders.is_empty() {
            warn(folders)
        } else {
            div().typeset(Type::META).child(folders)
        };
        let goal = project.goal.as_deref();
        v_flex()
            .gap(space::S2)
            .pt(space::S3)
            .border_t_1()
            .border_color(palette.line)
            .child(div().typeset(Type::UI_STRONG).child(name))
            .children(goal.map(|goal| {
                div()
                    .typeset(Type::UI)
                    .child(one_line(goal, words::LINE_MAX))
            }))
            .child(folders)
            .children(self.not_there(project).map(warn))
            .child(sent::quiet(words::team(project), palette))
            .child(sent::quiet(words::seen_by(project), palette))
            .children(words::no_effect(project).map(warn))
            .children(self.work_in(found, palette))
            .child(below)
    }

    /// The question before a file is deleted.
    fn sure(&self, found: &FoundProject, name: &str, palette: Palette, cx: &Context<Self>) -> Div {
        let home = chrome::home();
        let shown = found.shown.clone();
        v_flex()
            .gap(space::S3)
            .child(said(
                words::sure(name, home.as_deref(), &found.shown.path),
                palette.warn,
            ))
            .child(
                h_flex()
                    .gap(space::S3)
                    .child(
                        Button::new("project-delete-yes")
                            .label("Delete")
                            .accessibility_label(format!("Delete {name}"))
                            .outline()
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove(shown.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new("project-keep")
                            .label("Keep")
                            .accessibility_label(format!("Keep {name}"))
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.step_back(window, cx);
                            })),
                    ),
            )
    }

    /// What is said of a folder that is not on this machine.
    fn not_there(&self, project: &ProjectFile) -> Option<String> {
        let folders = project.folders_at(&chrome::home()?);
        let gone = folders.iter().any(|folder| self.gone.contains(folder));
        gone.then(|| words::not_there(folders.len()).to_owned())
    }

    /// What agents do in a project, once that is known.
    fn work_in(&self, found: &FoundProject, palette: Palette) -> Option<Div> {
        let Count { ask, work, .. } = self.work.count_in(&found.key);
        let color = if ask > 0 { palette.warn } else { palette.text };
        work::count(ask, work).map(|says| said(says, color))
    }

    fn open_button(&self, found: &FoundProject, name: &str, cx: &Context<Self>) -> Option<Button> {
        self.tasks.as_ref()?;
        let project = found.clone();
        Some(
            Button::new(SharedString::from(format!("project-open-{}", found.key)))
                .label("Open")
                .accessibility_label(format!("Open {name}"))
                .outline()
                .small()
                .disabled(self.changing.is_some())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open(&project, window, cx);
                })),
        )
    }

    fn edit_button(&self, name: &str, base: Base, cx: &Context<Self>) -> Button {
        // Two projects can have the same name, and not the same file.
        let file = base.shown.path.display();
        Button::new(SharedString::from(format!("project-edit-{file}")))
            .label("Change")
            .accessibility_label(format!("Change {name}"))
            .outline()
            .small()
            .disabled(self.changing.is_some())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.edit(Some(base.clone()), window, cx);
            }))
    }

    /// A file that no project came of, with the way to put it right where its
    /// text could be read.
    fn problem(&self, problem: &ProjectProblem, palette: Palette, cx: &Context<Self>) -> Div {
        let home = chrome::home();
        let place = words::place_of(&problem.path, home.as_deref());
        let puts_right = problem.read.clone().map(|(shown, text)| {
            let base = Base { shown, text };
            h_flex().child(self.edit_button(&place, base, cx))
        });
        v_flex()
            .gap(space::S2)
            .pt(space::S3)
            .border_t_1()
            .border_color(palette.line)
            .child(div().typeset(Type::META).child(place.clone()))
            .child(said(words::problem(problem), palette.warn))
            .children(puts_right)
    }

    fn list(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let problems = self.view.list.as_deref().map(|list| list.problems());
        let problems = problems.filter(|problems| !problems.is_empty());
        let problems = problems.map(|problems| {
            let rows = problems
                .iter()
                .map(|problem| self.problem(problem, palette, cx));
            sent::section("NOT READ", v_flex().gap(space::S3).children(rows), palette)
        });
        let list = self.view.list.as_deref();
        let rows = list.into_iter().flat_map(|list| list.iter());
        let rows = rows.map(|found| self.row(found, palette, cx));
        let nothing = match self.view.list.as_deref() {
            None if self.view.trouble.is_none() => Some(words::LOOKING),
            Some(list) if list.iter().next().is_none() && list.problems().is_empty() => {
                Some(words::NONE)
            }
            _ => None,
        };
        let news = self.news.as_ref().map(|(says, wrong)| {
            let color = if *wrong { palette.warn } else { palette.ok };
            self.reveal.part(NEWS, said(says.clone(), color))
        });
        let trouble = self.view.trouble.as_deref();
        v_flex()
            .gap(space::S6)
            .child(sent::quiet(words::ABOUT, palette))
            .children(news)
            .children(trouble.map(|why| said(why.to_owned(), palette.warn)))
            .children(nothing.map(|says| said(says, palette.text)))
            .children(rows)
            .children(problems)
    }
}

impl Render for ProjectsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if let Some(open) = &self.open {
            return div()
                .when(self.is_wide(cx), |body| body.size_full())
                .child(open.clone());
        }
        match &self.editing {
            Some(editing) => self.editor(editing, palette, cx),
            None => self.list(palette, cx),
        }
    }
}
