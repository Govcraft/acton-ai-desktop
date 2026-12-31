//! The page with the agents: which there are, whose, what each may do, and
//! making, changing and deleting one without leaving the app.
//!
//! The page draws what the app's actor for them publishes ([`AgentsView`])
//! and sends back what the person does. Of its own it holds what is being
//! typed ([`editing`]) and the question before a file is deleted. What was
//! typed and not saved stays there while the person goes back to the chat.

mod asking;
pub(super) mod choosing;
mod editing;
mod words;

use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::agents::{AgentChangeError, AgentList, AgentProblem, AgentSource, FoundAgent};
use acton_ai::agreements::FileShown;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, ScrollHandle, SharedString, Task,
    WeakEntity, Window, div,
};

use super::check::said;
use super::reveal::Reveal;
use super::{chrome, sent};
use crate::agents::actor::Intent;
use crate::agents::draft::{Base, Since, goes_to};
use crate::agents::state::Change;
use crate::agents::{AgentsView, Bridge, ChangeId, Intents, Outcome};
use crate::theme::{self, Palette, Type, Typeset as _, space};
use crate::trust::shown::one_line;

use asking::Asking;
use editing::Editing;
pub(super) use editing::Unsaved;
pub use words::{Answering, NAME, UNSAVED_TIP, WAY_IN_TIP};
pub(super) use words::{LINE_MAX, place_of, runs_at, sentence};

/// What was done last, over the list.
const NEWS: &str = "news";

/// The page, without its name and the way back.
pub(super) struct AgentsPage {
    intents: Intents,
    view: AgentsView,
    there: words::Answering,
    /// The tools a chat here can have, by the names the model calls them.
    tools: Vec<Arc<str>>,
    /// The folder of the chat, whose project can have agents.
    project: Option<PathBuf>,
    /// The agent that is made or changed. The list without one.
    editing: Option<Editing>,
    /// What was typed before and is of no use here: of another project's
    /// agents, or while something else was begun.
    aside: Vec<Unsaved>,
    /// The file the person may be about to delete.
    removing: Option<FileShown>,
    /// The question about an agent of the project's, while it is open.
    asking: Option<Asking>,
    /// The first answer of that question.
    first: FocusHandle,
    /// The change of the list's that is under way.
    changing: Option<ChangeId>,
    /// What came of the last change, and whether it went wrong.
    news: Option<(String, bool)>,
    /// Where the page is scrolled to.
    reveal: Reveal,
    /// What takes the keyboard when a field is put away.
    rest: FocusHandle,
    /// The page itself, for the buttons that stand at its edges.
    page: WeakEntity<Self>,
    _feed: Task<()>,
}

impl AgentsPage {
    pub(super) fn new(
        agents: Bridge,
        project: Option<PathBuf>,
        unsaved: Vec<Unsaved>,
        rest: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Bridge { intents, mut feed } = agents;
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
        let (mut here, mut aside): (Vec<_>, Vec<_>) = unsaved
            .into_iter()
            .partition(|unsaved| unsaved.is_of(project.as_deref()));
        let editing = (!here.is_empty()).then(|| here.remove(0));
        let editing = editing.map(|unsaved| Editing::again(unsaved, window, cx));
        aside.extend(here);
        Self {
            intents,
            view,
            there: words::Answering::default(),
            tools: Vec::new(),
            project,
            editing,
            aside,
            removing: None,
            asking: None,
            first: cx.focus_handle(),
            changing: None,
            news: None,
            reveal: Reveal::default(),
            rest,
            page: cx.weak_entity(),
            _feed: listening,
        }
    }

    /// Where the page is scrolled to.
    pub(super) const fn reveal(&self) -> &Reveal {
        &self.reveal
    }

    /// Whether a whole file is edited here, which has all the room there is.
    pub(super) fn fills(&self) -> bool {
        self.editing.as_ref().is_some_and(Editing::is_text)
    }

    /// The page comes to the front, in a chat that `there` can answer and
    /// that has `tools`.
    pub(super) fn come_to(
        &mut self,
        there: words::Answering,
        tools: Vec<Arc<str>>,
        cx: &mut Context<Self>,
    ) {
        self.there = there;
        self.tools = tools;
        self.news = None;
        self.removing = None;
        self.asking = None;
        self.look();
        cx.notify();
    }

    /// The agents there are, once somebody has looked.
    pub(super) fn there_are(&self) -> Option<&Arc<AgentList>> {
        self.view.list.as_ref()
    }

    /// Has the files read again: one may have been written elsewhere.
    pub(super) fn look(&self) {
        self.intents.send(Intent::Look);
    }

    /// What was typed and is not saved, for the window after this one.
    pub(super) fn unsaved(&self, cx: &App) -> Vec<Unsaved> {
        let editing = self.editing.as_ref();
        let typed = editing.and_then(|editing| editing.unsaved(self.project.as_deref(), cx));
        typed
            .into_iter()
            .chain(self.aside.iter().cloned())
            .collect()
    }

    /// The agents that something is typed of and not saved, by name. `None`
    /// for one without a name yet.
    pub(super) fn typed_of(&self, cx: &App) -> Vec<Option<String>> {
        self.unsaved(cx).iter().map(Unsaved::name).collect()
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
        let editing = self.editing.as_ref();
        editing.is_some_and(|editing| editing.has_changes(cx))
    }

    /// Whether something is open here that `Esc` closes before the page.
    pub(super) const fn has_begun(&self) -> bool {
        self.editing.is_some() || self.removing.is_some() || self.asking.is_some()
    }

    /// Goes back one step, to the list in the end. What was typed goes only
    /// after a yes.
    pub(super) fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_typed = self.has_typed(cx);
        if self.removing.take().is_some() || self.asking.take().is_some() {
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

    /// The first answer of the question that is open here, for the key that
    /// leads to it.
    pub(super) fn first_answer(&self) -> Option<FocusHandle> {
        self.asking.as_ref().map(|_| self.first.clone())
    }

    /// The text there is to read on the page: the file a question is about,
    /// or else the page.
    pub(super) fn read_to(&self) -> &ScrollHandle {
        let asking = self.asking.as_ref();
        asking.map_or_else(|| self.reveal.scrolled(), Asking::read_to)
    }

    /// What the keyboard goes to when the page comes to the front.
    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        let editing = self.editing.as_ref();
        editing.map_or_else(|| self.rest.clone(), |editing| editing.focus(cx))
    }

    /// Shows the list again.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.reveal.rewind();
        window.focus(&self.rest, cx);
        cx.notify();
    }

    /// Opens an agent to change it, or a new one.
    fn edit(&mut self, base: Option<Base>, window: &mut Window, cx: &mut Context<Self>) {
        let editing = Editing::open(base, AgentSource::Own, window, cx);
        window.focus(&editing.focus(cx), cx);
        self.editing = Some(editing);
        self.removing = None;
        self.asking = None;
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
                let to = goes_to(base, editing.whose(), gone);
                let text = Arc::from(text);
                editing.saving = Some(self.intents.make(Change::Save { to, text }));
                editing.trouble = None;
            }
            Err(why) => editing.trouble = Some(words::sentence(&why.to_string())),
        }
        cx.notify();
    }

    /// Takes in what the app's actor published.
    fn take(&mut self, view: AgentsView, window: &mut Window, cx: &mut Context<Self>) {
        self.view = view;
        self.take_the_saved(window, cx);
        let outcome = self.changing.as_ref().and_then(|id| self.view.came_of(id));
        let came = outcome.is_some();
        if let Some(outcome) = outcome {
            let wrong = words::went_wrong(outcome);
            // The agent's own line says what the person answered.
            let news = match (wrong, outcome) {
                (Some(why), _) => Some((why, true)),
                (None, Outcome::Answered(_)) => {
                    self.asking = None;
                    if self.first.is_focused(window) {
                        window.focus(&self.rest, cx);
                    }
                    None
                }
                (None, Outcome::Removed) => Some(("Deleted.".to_owned(), false)),
                (None, _) => Some(("Done.".to_owned(), false)),
            };
            self.news = news;
            self.changing = None;
        }
        if let Some(list) = self.view.list.clone()
            && let Some(asking) = self.asking.take()
        {
            let asked = asking.shown.clone();
            self.asking = asking.after(&list);
            if self.asking.as_ref().map(|asking| &asking.shown) != Some(&asked) {
                // A key meant for the one never answers the other.
                if self.first.is_focused(window) {
                    window.focus(&self.rest, cx);
                }
                self.open_in_time(cx);
            }
        }
        if came {
            // What went wrong with an answer is said where the question is.
            if let Some(asking) = &mut self.asking {
                if let Some((why, _)) = self.news.take() {
                    asking.news.get_or_insert(why);
                }
                self.reveal.show(asking::CARD);
            } else if self.news.is_some() {
                self.reveal.show(NEWS);
            }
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
                Outcome::NotChanged(AgentChangeError::ChangedSince { .. })
            ) && self.view.list.is_some();
            editing.trouble = (!is_shown).then_some(why);
            editing.saving = None;
            return;
        }
        if let Outcome::Saved(found) = outcome {
            let name = one_line(&found.agent.name, words::LINE_MAX);
            self.news = Some((format!("Saved {name}."), false));
        }
        self.close(window, cx);
    }

    fn remove(&mut self, shown: FileShown, cx: &mut Context<Self>) {
        self.removing = None;
        self.changing = Some(self.intents.make(Change::Remove(shown)));
        cx.notify();
    }

    /// What stays in sight under the page's name.
    pub(super) fn bar(&self, palette: Palette) -> AnyElement {
        if let Some(editing) = &self.editing {
            let name = editing.base.as_ref().map_or_else(
                || "New agent".to_owned(),
                |base| {
                    let agent = base.agent();
                    agent.map_or_else(
                        |_| "A file that is no agent yet".to_owned(),
                        |agent| one_line(&agent.name, words::LINE_MAX),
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
                Button::new("agent-new")
                    .label("New agent")
                    .primary()
                    .small()
                    .on_click(self.does(|this, window, cx| this.edit(None, window, cx))),
            )
            .into_any_element()
    }

    /// What stays in sight at the bottom.
    pub(super) fn foot(&self, palette: Palette, cx: &App) -> Option<AnyElement> {
        let editing = self.editing.as_ref()?;
        Some(self.editors_foot(editing, palette, cx).into_any_element())
    }

    /// The agents of one source, under whose they are.
    fn group(
        &self,
        source: AgentSource,
        palette: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let list = self.view.list.as_deref()?;
        let mut theirs = list
            .iter()
            .filter(|found| found.source == source)
            .peekable();
        theirs.peek()?;
        let rows = theirs.map(|found| self.row(found, palette, window, cx));
        Some(sent::section(
            words::group(source),
            v_flex().gap(space::S3).children(rows),
            palette,
        ))
    }

    /// One agent, with what can be done to it.
    fn row(
        &self,
        found: &FoundAgent,
        palette: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        if let Some(asking) = self.asking.as_ref().filter(|it| it.shown == found.shown) {
            return self.card(asking, found, palette, window, cx);
        }
        let agent = &found.agent;
        let home = chrome::home();
        let name = one_line(&agent.name, words::LINE_MAX);
        let (answers, is_there) = words::answers_on(agent, &self.there);
        let below = if self.removing.as_ref() == Some(&found.shown) {
            let shown = found.shown.clone();
            v_flex()
                .gap(space::S3)
                .child(said(
                    words::sure(&name, home.as_deref(), &found.shown.path),
                    palette.warn,
                ))
                .child(
                    h_flex()
                        .gap(space::S3)
                        .child(
                            Button::new("agent-delete-yes")
                                .label("Delete")
                                .accessibility_label(format!("Delete {name}"))
                                .outline()
                                .small()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove(shown.clone(), cx);
                                })),
                        )
                        .child(
                            Button::new("agent-keep")
                                .label("Keep")
                                .accessibility_label(format!("Keep {name}"))
                                .ghost()
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.step_back(window, cx);
                                })),
                        ),
                )
        } else {
            let (base, shown) = (Base::from(found), found.shown.clone());
            h_flex()
                .gap(space::S3)
                .children(self.answer_button(found, &name, cx))
                .child(self.edit_button(&name, base, cx))
                .child(
                    Button::new(SharedString::from(format!(
                        "agent-delete-{}",
                        shown.path.display()
                    )))
                    .label("Delete…")
                    .accessibility_label(format!("Delete {name}"))
                    .ghost()
                    .small()
                    .disabled(self.changing.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.removing = Some(shown.clone());
                        this.asking = None;
                        this.news = None;
                        cx.notify();
                    })),
                )
        };
        let warn = |says: String| sent::quiet(says, palette).text_color(palette.warn);
        v_flex()
            .gap(space::S2)
            .pt(space::S3)
            .border_t_1()
            .border_color(palette.line)
            .child(div().typeset(Type::UI_STRONG).child(name.clone()))
            .child(
                div()
                    .typeset(Type::UI)
                    .child(one_line(&agent.description, words::LINE_MAX)),
            )
            .child(if is_there {
                sent::quiet(answers, palette)
            } else {
                warn(answers)
            })
            .child(sent::quiet(words::may_use(agent), palette))
            .children(words::waits(found).map(|says| warn(says.to_owned())))
            .children(words::agreed(found).map(|says| sent::quiet(says, palette)))
            .children(words::no_effect(agent).map(warn))
            .child(below)
    }

    fn edit_button(&self, name: &str, base: Base, cx: &Context<Self>) -> Button {
        // Two agents can have one name, in the folder and of the person's own.
        let id = format!("agent-edit-{}", base.shown.path.display());
        Button::new(SharedString::from(id))
            .label("Change")
            .accessibility_label(format!("Change {name}"))
            .outline()
            .small()
            .disabled(self.changing.is_some())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.edit(Some(base.clone()), window, cx);
            }))
    }

    /// A file that no agent came of, with the way to put it right where its
    /// text could be read.
    fn problem(&self, problem: &AgentProblem, palette: Palette, cx: &Context<Self>) -> Div {
        let home = chrome::home();
        let place = words::place_of(&problem.path, home.as_deref());
        let puts_right = problem.read.clone().map(|(shown, text)| {
            let base = Base {
                shown,
                text,
                source: problem.source,
            };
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

    fn list(&self, palette: Palette, window: &Window, cx: &Context<Self>) -> Div {
        let problems = self.view.list.as_deref().map(|list| list.problems());
        let problems = problems.filter(|problems| !problems.is_empty());
        let problems = problems.map(|problems| {
            let rows = problems
                .iter()
                .map(|problem| self.problem(problem, palette, cx));
            sent::section("NOT READ", v_flex().gap(space::S3).children(rows), palette)
        });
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
            .children(self.group(AgentSource::Own, palette, window, cx))
            .children(self.group(AgentSource::Project, palette, window, cx))
            .children(problems)
    }
}

impl Render for AgentsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        match &self.editing {
            Some(editing) => self.editor(editing, palette, cx),
            None => self.list(palette, window, cx),
        }
    }
}
