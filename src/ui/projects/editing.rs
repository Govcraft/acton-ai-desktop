//! A project that is being made or changed: the form, and the same file as
//! text.
//!
//! The two are one file. Going from one to the other carries over what was
//! typed, and is refused while what is typed is no project's file, with the
//! reason. The form has a field or a row of buttons for each setting it
//! knows; what else is in the file stays as it is.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::agents::AgentSource;
use acton_ai::projects::{FoundProject, ProjectFile, ProjectFileError};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Editor, EditorState, Input, InputEvent, InputState, Textarea, TextareaState,
};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, FocusHandle, Focusable as _, PathPromptOptions, Pixels,
    SharedString, Subscription, Window, div, px,
};

use super::{LIMITS, ProjectsPage, checks, limit, words};
use crate::projects::ChangeId;
use crate::projects::checks::Typed as Checks;
use crate::projects::draft::{self, Base, Since};
use crate::theme::{Palette, Type, Typeset as _, space};
use crate::trust::shown::one_line;
use crate::ui::check::said;
use crate::ui::choice::one_of;
use crate::ui::kept_file::{CHANGED, Differs, GONE, outdated, setting};
use crate::ui::{chrome, sent};

/// How many lines of the instructions are seen at once.
const LINES: usize = 10;

/// How many it grows to. The page scrolls from there on, not the field.
const LINES_MAX: usize = 400;

/// The least of the file as text that a low window leaves.
const LEAST: Pixels = px(96.0);

/// How many tasks at the same time there are buttons for.
const AT_ONCE: [u8; 5] = [1, 2, 4, 6, 8];

/// Which of the two is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shows {
    Form,
    Text,
}

/// The fields of the form that are typed in.
pub(super) struct Fields {
    name: Entity<InputState>,
    goal: Entity<InputState>,
    /// What all tasks may use together, and what each may.
    limit: limit::Fields,
    task_limit: limit::Fields,
    /// The commands that check the work.
    pub(super) check: checks::Fields,
    instructions: Entity<TextareaState>,
}

/// A project that is being made or changed.
pub(super) struct Editing {
    /// The file it begins with. `None` for a new one.
    pub(super) base: Option<Base>,
    pub(super) shows: Shows,
    /// The project as the form has it, except for what is typed.
    pub(super) form: ProjectFile,
    pub(super) fields: Fields,
    text: Entity<EditorState>,
    /// All of the text as it was when this was opened, or as it was last
    /// taken over from the file.
    had: String,
    /// The change that saves it, while that is under way.
    pub(super) saving: Option<ChangeId>,
    /// Why it can't be saved, or shown the other way.
    pub(super) trouble: Option<String>,
    /// The command that was tried last.
    pub(super) trial: Option<checks::Trial>,
    /// A command that the person had said no to, and allows now.
    pub(super) allowing: Option<checks::Allowing>,
    /// The project for which the engine was asked what the person said of its
    /// commands.
    pub(super) looked_at: Option<FoundProject>,
    /// Whether the person is asked if what they typed goes.
    pub(super) dropping: bool,
    /// What became of the file since.
    pub(super) since: Since,
    _events: Vec<Subscription>,
}

/// What is typed of a project and not saved, for the window after this one.
#[derive(Clone, Debug)]
pub(super) struct Typed {
    base: Option<Base>,
    shows: Shows,
    form: ProjectFile,
    /// The two limits as they are typed, which may be none yet.
    limits: [limit::Typed; 2],
    /// The file as text, while that is what was shown.
    text: String,
}

impl Typed {
    /// What the person knows the project by: the name its file has, or else
    /// the one they typed.
    pub(super) fn name(&self) -> Option<String> {
        let base = self.base.as_ref().map(Base::name);
        base.or_else(|| Some(self.form.name.trim().to_owned()))
            .filter(|name| !name.is_empty())
    }
}

/// What a form begins with where nothing was written yet.
fn blank() -> ProjectFile {
    ProjectFile::new("")
}

/// The project of a file, or why it is none.
fn read(base: &Base) -> (ProjectFile, Option<String>) {
    match base.project() {
        Ok(project) => (project, None),
        Err(why) => (blank(), Some(words::sentence(&why.to_string()))),
    }
}

impl Editing {
    /// Opens `base`, or a project that has no file yet. A file that is no
    /// project's is opened as text, which is where it can be put right.
    pub(super) fn open(
        base: Option<Base>,
        window: &mut Window,
        cx: &mut Context<ProjectsPage>,
    ) -> Self {
        let (form, trouble) = base.as_ref().map_or_else(|| (blank(), None), read);
        let shows = if trouble.is_some() {
            Shows::Text
        } else {
            Shows::Form
        };
        let line =
            |placeholder: &'static str, window: &mut Window, cx: &mut Context<ProjectsPage>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
            };
        let fields = Fields {
            name: line("stats-lib 1.0", window, cx),
            goal: line("Ship 1.0 by the end of January", window, cx),
            limit: limit::Fields::new(window, cx),
            task_limit: limit::Fields::new(window, cx),
            check: checks::Fields::new(window, cx),
            instructions: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(LINES, LINES_MAX)
                    .placeholder(
                        "What holds for all work here: how to do it, and what to leave alone",
                    )
            }),
        };
        let text = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("markdown")
                .line_number(true)
                .folding(false)
                .soft_wrap(true)
        });
        let mut events = vec![
            cx.subscribe(&fields.name, |this, _, event, cx| this.typed(event, cx)),
            cx.subscribe(&fields.goal, |this, _, event, cx| this.typed(event, cx)),
            cx.subscribe(&fields.instructions, |this, _, event, cx| {
                this.typed(event, cx)
            }),
            cx.subscribe(&text, |this, _, event, cx| this.typed(event, cx)),
        ];
        for fields in [&fields.limit, &fields.task_limit] {
            events.extend(fields.listen(ProjectsPage::typed, cx));
        }
        let mut editing = Self {
            had: base
                .as_ref()
                .map_or_else(String::new, |base| base.text.to_string()),
            base,
            shows,
            form,
            fields,
            text,
            saving: None,
            trouble,
            trial: None,
            allowing: None,
            looked_at: None,
            dropping: false,
            since: Since::Same,
            _events: events,
        };
        editing.fill(window, cx);
        editing
    }

    /// Goes on with what was typed in another window.
    pub(super) fn again(typed: Typed, window: &mut Window, cx: &mut Context<ProjectsPage>) -> Self {
        let Typed {
            base,
            shows,
            form,
            limits: [limit, task_limit],
            text,
        } = typed;
        let mut editing = Self::open(base, window, cx);
        editing.shows = shows;
        editing.trouble = None;
        match shows {
            Shows::Form => {
                editing.form = form;
                editing.fill_the_form(window, cx);
                editing.fields.limit.fill(limit, window, cx);
                editing.fields.task_limit.fill(task_limit, window, cx);
            }
            Shows::Text => editing
                .text
                .update(cx, |field, cx| field.set_value(text, window, cx)),
        }
        editing
    }

    /// What is typed here and not saved.
    pub(super) fn unsaved(&self, cx: &App) -> Option<Typed> {
        self.has_changes(cx).then(|| Typed {
            base: self.base.clone(),
            shows: self.shows,
            form: self.in_the_form(cx),
            limits: [&self.fields.limit, &self.fields.task_limit].map(|it| it.typed(cx)),
            text: self.text.read(cx).value().to_string(),
        })
    }

    /// Puts the file it begins with in the fields.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<ProjectsPage>) {
        self.fill_the_form(window, cx);
        let text = SharedString::from(self.had.clone());
        self.text
            .update(cx, |field, cx| field.set_value(text, window, cx));
    }

    fn fill_the_form(&mut self, window: &mut Window, cx: &mut Context<ProjectsPage>) {
        let ProjectFile {
            name,
            goal,
            instructions,
            budget,
            task_budget,
            ..
        } = self.form.clone();
        let commands = Checks::of(&self.form);
        self.fields.check.fill(commands, window, cx);
        let limit = limit::Typed::from(budget);
        self.fields.limit.fill(limit, window, cx);
        let limit = limit::Typed::from(task_budget);
        self.fields.task_limit.fill(limit, window, cx);
        self.fields
            .name
            .update(cx, |field, cx| field.set_value(name, window, cx));
        self.fields.goal.update(cx, |field, cx| {
            field.set_value(goal.unwrap_or_default(), window, cx)
        });
        self.fields
            .instructions
            .update(cx, |field, cx| field.set_value(instructions, window, cx));
    }

    /// Whether the whole file is shown as text.
    pub(super) fn is_text(&self) -> bool {
        self.shows == Shows::Text
    }

    /// The project as the form has it now.
    pub(super) fn in_the_form(&self, cx: &App) -> ProjectFile {
        let mut project = self.form.clone();
        project.name = self.fields.name.read(cx).value().trim().to_owned();
        let goal = self.fields.goal.read(cx).value().trim().to_owned();
        project.goal = (!goal.is_empty()).then_some(goal);
        // One that can't be read is said when it matters: see `text`.
        if let Ok(limit) = self.fields.limit.read(cx) {
            project.budget = limit;
        }
        if let Ok(limit) = self.fields.task_limit.read(cx) {
            project.task_budget = limit;
        }
        project.check = self.fields.check.typed(cx).written_for(&project);
        project.instructions = self.fields.instructions.read(cx).value().trim().to_owned();
        project
    }

    /// The first field for what all tasks may use.
    pub(super) fn limit_focus(&self, cx: &App) -> FocusHandle {
        self.fields.limit.focus(cx)
    }

    /// Why a limit in the form is none.
    fn wrong_limit(&self, cx: &App) -> Option<&'static str> {
        let limits = [&self.fields.limit, &self.fields.task_limit];
        limits.into_iter().find_map(|limit| limit.read(cx).err())
    }

    /// The whole text as it would be saved now, or why it can't be.
    pub(super) fn text(&self, cx: &App) -> Result<String, String> {
        if self.shows == Shows::Text {
            return Ok(self.text.read(cx).value().to_string());
        }
        if let Some(why) = self.wrong_limit(cx) {
            return Err(why.to_owned());
        }
        let text = draft::text_of(&self.in_the_form(cx), self.base.as_ref());
        text.map_err(|why| self.why_not(&why, cx))
    }

    /// Why what is typed is no project's file. A form without a name lacks
    /// the one thing it needs.
    fn why_not(&self, why: &ProjectFileError, cx: &App) -> String {
        let is_form = self.shows == Shows::Form;
        if is_form && self.fields.name.read(cx).value().trim().is_empty() {
            return words::NO_NAME.to_owned();
        }
        words::sentence(&why.to_string())
    }

    /// Whether anything is there that is not saved.
    pub(super) fn has_changes(&self, cx: &App) -> bool {
        match (self.shows, &self.base) {
            (Shows::Text, _) => *self.text.read(cx).value() != *self.had,
            (Shows::Form, None) => {
                self.in_the_form(cx) != blank() || self.wrong_limit(cx).is_some()
            }
            // What can't be written was typed since the file was read.
            (Shows::Form, Some(_)) => self.text(cx).as_ref() != Ok(&self.had),
        }
    }

    /// Shows the other of the two, with what was typed.
    fn show(&mut self, shows: Shows, window: &mut Window, cx: &mut Context<ProjectsPage>) {
        if self.shows == shows {
            return;
        }
        let carried = match shows {
            Shows::Text if self.base.is_none() && !self.has_changes(cx) => Ok(String::new()),
            Shows::Text => self.text(cx),
            Shows::Form => {
                let text = self.text.read(cx).value();
                if self.base.is_none() && text.trim().is_empty() {
                    self.form = blank();
                    Ok(String::new())
                } else {
                    draft::project_of(&text, self.base.as_ref())
                        .map(|project| {
                            self.form = project;
                            String::new()
                        })
                        .map_err(|why| self.why_not(&why, cx))
                }
            }
        };
        match carried {
            Ok(text) => {
                self.trouble = None;
                self.shows = shows;
                match shows {
                    Shows::Form => self.fill_the_form(window, cx),
                    Shows::Text => self
                        .text
                        .update(cx, |field, cx| field.set_value(text, window, cx)),
                }
            }
            Err(why) => self.trouble = Some(why),
        }
    }

    /// The file is this now, and nothing typed here is kept. The fields stay
    /// the same ones, so the keyboard stays where it is.
    fn take(&mut self, now: Base, window: &mut Window, cx: &mut Context<ProjectsPage>) {
        let (form, trouble) = read(&now);
        if trouble.is_some() {
            self.shows = Shows::Text;
        }
        self.form = form;
        self.trouble = trouble;
        self.had = now.text.to_string();
        self.base = Some(now);
        self.since = Since::Same;
        self.dropping = false;
        self.fill(window, cx);
    }

    /// Follows what became of the file. Where nothing was typed the fields
    /// are filled with what it says now.
    pub(super) fn follow(
        &mut self,
        since: Since,
        window: &mut Window,
        cx: &mut Context<ProjectsPage>,
    ) {
        match since {
            Since::Changed(now) if !self.has_changes(cx) => {
                self.take(*now, window, cx);
            }
            since => self.since = since,
        }
    }

    /// What the keyboard goes to.
    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        match self.shows {
            Shows::Form => self.fields.name.read(cx).focus_handle(cx),
            Shows::Text => self.text.read(cx).focus_handle(cx),
        }
    }
}

impl ProjectsPage {
    /// Something was typed. What was said of it before is about another
    /// text.
    pub(super) fn typed(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change)
            && let Some(editing) = &mut self.editing
        {
            editing.trouble = None;
            cx.notify();
        }
    }

    pub(super) fn change(&mut self, change: impl FnOnce(&mut ProjectFile), cx: &mut Context<Self>) {
        if let Some(editing) = &mut self.editing {
            editing.trouble = None;
            change(&mut editing.form);
            cx.notify();
        }
    }

    /// The two ways to change a project, for the bar over the page.
    pub(super) fn ways(&self, editing: &Editing, palette: Palette) -> Div {
        let way = |id: &'static str, name: &'static str, shows: Shows| {
            let button = Button::new(id).label(name).small();
            one_of(button, editing.shows == shows, palette)
                .disabled(editing.saving.is_some())
                .on_click(self.does(move |this, window, cx| {
                    if let Some(editing) = &mut this.editing {
                        editing.show(shows, window, cx);
                    }
                    cx.notify();
                }))
        };
        h_flex()
            .gap(space::S3)
            .child(way("project-as-form", "Form", Shows::Form))
            .child(way("project-as-text", "Text", Shows::Text))
    }

    /// The project that is made or changed.
    pub(super) fn editor(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let since = self.since(editing, palette, cx);
        match editing.shows {
            Shows::Form => v_flex()
                .gap(space::S5)
                .children(since)
                .child(self.form(editing, palette, cx)),
            // The text alone scrolls, and gets what room there is.
            Shows::Text => v_flex()
                .size_full()
                .gap(space::S3)
                .when(since.is_none(), |page| {
                    page.child(sent::quiet(words::AS_TEXT, palette).flex_none())
                })
                .children(since)
                .child(
                    div().flex_1().min_h(LEAST).child(
                        Editor::new(&editing.text)
                            .h(gpui_kit::relative(1.0))
                            .aria_label("The project's file"),
                    ),
                ),
        }
    }

    /// That the file is not what it was, and what can be done about it.
    fn since(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let (says, now) = match &editing.since {
            Since::Same => return None,
            Since::Gone => (GONE, None),
            Since::Changed(now) => (CHANGED, Some(now.clone())),
        };
        let differs = now.as_ref().map(|now| {
            let mine = editing.text(cx).unwrap_or_else(|_| editing.had.clone());
            Differs {
                mine,
                now: Arc::clone(&now.text),
            }
        });
        let take = now.map(|now| {
            Button::new("project-take-theirs")
                .label("Drop mine, take the file's")
                .outline()
                .small()
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(editing) = &mut this.editing {
                        editing.take((*now).clone(), window, cx);
                        let focus = editing.focus(cx);
                        window.focus(&focus, cx);
                    }
                    cx.notify();
                }))
        });
        Some(outdated(
            "project-differs",
            says,
            differs.as_ref(),
            take,
            palette,
        ))
    }

    fn form(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        v_flex()
            .gap(space::S5)
            .child(setting(
                "NAME",
                "What you call it. Its file is called after the name it gets first.",
                Input::new(&editing.fields.name).aria_label("Its name"),
                palette,
            ))
            .child(setting(
                "GOAL",
                "One sentence. Every agent that works on it is told.",
                Input::new(&editing.fields.goal).aria_label("Its goal"),
                palette,
            ))
            .child(self.folders(editing, palette, cx))
            .child(self.team(editing, palette, cx))
            .child(self.providers(editing, palette, cx))
            .child(self.coordinator(editing, palette, cx))
            .child(self.starts(editing, palette, cx))
            .child(self.at_once(editing, palette, cx))
            .child(self.reveal.part(
                LIMITS,
                setting(
                "MOST ALL TASKS TOGETHER MAY USE",
                "Counted from the first task on. When it is used up, no request is sent and no \
                 task begins until you raise it.",
                editing
                    .fields
                    .limit
                    .row("all tasks together", editing.saving.is_some()),
                palette,
                ),
            ))
            .child(setting(
                "MOST EACH TASK MAY USE",
                "You can give a task another limit when you hand it out, or later. A limit in \
                 dollars needs a price for each provider that isn't on this machine.",
                editing
                    .fields
                    .task_limit
                    .row("each task", editing.saving.is_some()),
                palette,
            ))
            .child(self.worktrees(editing, palette, cx))
            .children(self.checks(editing, palette, cx))
            .child(setting(
                "INSTRUCTIONS",
                "Every agent that works on it is given these, besides its own.",
                Textarea::new(&editing.fields.instructions).aria_label("Its instructions"),
                palette,
            ))
    }

    /// What it is about.
    fn folders(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let home = chrome::home();
        let folders = &editing.form.folders;
        let several = folders.len() > 1;
        let rows = folders.iter().enumerate().map(|(at, folder)| {
            let place = words::place_of(folder, home.as_deref());
            h_flex()
                .gap(space::S3)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .typeset(Type::META)
                        .child(place.clone()),
                )
                .children((several && at == 0).then(|| sent::quiet("the first", palette)))
                .children((at > 0).then(|| {
                    Button::new(("project-folder-first", at))
                        .label("Make first")
                        .accessibility_label(format!("Make {place} the first"))
                        .ghost()
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.change_folders(|folders| comes_first(folders, at), window, cx);
                        }))
                }))
                .child(
                    Button::new(("project-folder-out", at))
                        .label("Take out")
                        .accessibility_label(format!("Take {place} out"))
                        .ghost()
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let goes = |folders: &mut Vec<PathBuf>| {
                                if at < folders.len() {
                                    folders.remove(at);
                                }
                            };
                            this.change_folders(goes, window, cx);
                        })),
                )
        });
        let here = self.here.clone();
        let here = here.filter(|_| !self.is_about_here(&editing.form));
        let here = here.map(|here| {
            let place = words::place_of(&here, home.as_deref());
            Button::new("project-folder-here")
                .label(if folders.is_empty() {
                    format!("Use {place}")
                } else {
                    format!("Add {place}")
                })
                .outline()
                .small()
                .on_click(cx.listener(move |this, _, window, cx| this.take_in(&here, window, cx)))
        });
        let ways = h_flex().flex_wrap().gap(space::S3).children(here).child(
            Button::new("project-folder-choose")
                .label(if folders.is_empty() {
                    "Choose a folder…"
                } else {
                    "Add a folder…"
                })
                .outline()
                .small()
                .on_click(cx.listener(|_, _, window, cx| Self::choose_a_folder(window, cx))),
        );
        let (name, about) = if several {
            (
                "FOLDERS",
                "A task works in one of them, and reads the others. It is the first unless you or \
                 the project's conversation say another.",
            )
        } else {
            (
                "FOLDER",
                "Where its agents work. A git repository lets several of them change files at the \
                 same time. A project can have several folders.",
            )
        };
        let sets = v_flex().gap(space::S3).children(rows).child(ways);
        setting(name, about, sets, palette)
    }

    /// Whether the folder of the chat is one of the project's.
    fn is_about_here(&self, project: &ProjectFile) -> bool {
        self.here.as_ref().is_some_and(|here| {
            let at = chrome::home().map(|home| project.folders_at(&home));
            at.as_ref().unwrap_or(&project.folders).contains(here)
        })
    }

    /// Asks the person for a folder and puts it in the form.
    fn choose_a_folder(window: &Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use this folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(folders))) = picked.await else {
                return;
            };
            if let Some(folder) = folders.into_iter().next() {
                let _ = this.update_in(cx, |this, window, cx| this.take_in(&folder, window, cx));
            }
        })
        .detach();
    }

    /// Adds `folder` to those it is about.
    fn take_in(&mut self, folder: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let folder = as_written(folder, chrome::home().as_deref());
        self.change_folders(|folders| goes_in(folders, folder), window, cx);
    }

    /// Who works on it.
    fn team(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let named = editing.form.team.as_deref();
        // Those of the chat's folder are of use where that is the project's.
        let is_here = self.is_about_here(&editing.form);
        let names = self.agents.iter();
        let names = names.filter(|(_, source)| is_here || *source == AgentSource::Own);
        let names = names.map(|(name, _)| (Arc::clone(name), one_line(name, 60)));
        let row = some_of(
            Row {
                id: "project-agent",
                every: "Every agent of yours",
                these: "Only these",
                named,
                known: names.collect(),
            },
            |form| &mut form.team,
            palette,
            cx,
        );
        let about = match named {
            None => "Any of them can be given a task here, also those you make later.",
            Some([]) => "Pick at least one, or nobody can be given a task.",
            Some(_) => "Nobody else can be given a task here.",
        };
        setting("WHO WORKS ON IT", about, row, palette)
    }

    /// Who may see it.
    fn providers(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let named = editing.form.providers.as_deref();
        let known = words::entries(&self.listed);
        let known = known.into_iter().map(|name| {
            let says = words::provider(&name, &self.listed);
            (name, says)
        });
        let row = some_of(
            Row {
                id: "project-provider",
                every: "Every provider you have set up",
                these: "Only these",
                named,
                known: known.collect(),
            },
            |form| &mut form.providers,
            palette,
            cx,
        );
        let about = match named {
            None => "An agent whose model runs elsewhere takes the project's files there.",
            Some([]) => "Pick at least one, or nobody can work on it.",
            Some(_) => "An agent whose model runs anywhere else gets no task here.",
        };
        setting("WHO MAY SEE IT", about, row, palette)
    }

    /// Who the person talks with on the project's page.
    fn coordinator(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let about = "It splits the work into tasks and hands them out. An agent brings its own \
             model and role. It counts from the next time the conversation is opened.";
        self.agent_picked(
            ("WHO YOU TALK WITH", about),
            ("project-coordinator", "No agent in particular"),
            &editing.form,
            |form| &mut form.coordinator,
            palette,
            cx,
        )
    }

    /// The agents that a setting of the form can name, and none.
    pub(super) fn agent_picked(
        &self,
        (name, about): (&'static str, &'static str),
        (id, none): (&'static str, &'static str),
        form: &ProjectFile,
        set: fn(&mut ProjectFile) -> &mut Option<String>,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let picked = set(&mut form.clone()).clone();
        let picked = picked.as_deref();
        let is_here = self.is_about_here(form);
        let known = self.agents.iter();
        let known = known.filter(|(_, source)| is_here || *source == AgentSource::Own);
        let known: Vec<Arc<str>> = known.map(|(name, _)| Arc::clone(name)).collect();
        // One that the file names and that is not there can be seen.
        let other = picked.filter(|picked| known.iter().all(|name| **name != **picked));
        let other = other.map(Arc::from);
        let row = std::iter::once(None)
            .chain(known.into_iter().chain(other).map(Some))
            .map(|agent| {
                let name = agent.as_deref();
                let which = name.map_or_else(|| "none".to_owned(), |name| format!("agent-{name}"));
                let says = name.map_or_else(|| none.to_owned(), |name| one_line(name, 60));
                let button = Button::new(SharedString::from(format!("{id}-{which}")))
                    .label(says)
                    .small();
                let is_picked = picked == name;
                one_of(button, is_picked, palette).on_click(cx.listener(move |this, _, _, cx| {
                    let agent = agent.as_deref().map(str::to_owned);
                    this.change(|form| *set(form) = agent, cx);
                }))
            });
        setting(
            name,
            about,
            h_flex().flex_wrap().gap(space::S3).children(row),
            palette,
        )
    }

    /// Whether it starts tasks by itself.
    fn starts(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let way = |id: &'static str, name: &'static str, asks: bool| {
            let button = Button::new(id).label(name).small();
            one_of(button, editing.form.coordinator_asks == asks, palette).on_click(cx.listener(
                move |this, _, _, cx| this.change(|form| form.coordinator_asks = asks, cx),
            ))
        };
        let row = h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(way("project-starts", "By itself", false))
            .child(way("project-asks", "Ask me each time", true));
        let about = if editing.form.coordinator_asks {
            "You say yes to each task before an agent begins with it."
        } else {
            "Up to eight tasks for each message of yours, within the limit below. Without a limit \
             it asks before a task that goes to a provider outside this machine."
        };
        setting("HOW TASKS START", about, row, palette)
    }

    /// How many tasks are at work at the same time.
    fn at_once(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let picked = editing.form.tasks_at_once;
        // One that the file sets and that is not offered can be seen.
        let other = picked.filter(|picked| !AT_ONCE.contains(picked));
        let offered = AT_ONCE.into_iter().chain(other).map(Some);
        let row = std::iter::once(None).chain(offered).map(|most| {
            let (id, name) = most.map_or_else(
                || ("usual".to_owned(), "As usual".to_owned()),
                |most| (most.to_string(), most.to_string()),
            );
            let button = Button::new(SharedString::from(format!("project-at-once-{id}")))
                .label(name)
                .small();
            one_of(button, picked == most, palette).on_click(cx.listener(move |this, _, _, cx| {
                this.change(|form| form.tasks_at_once = most, cx);
            }))
        });
        setting(
            "TASKS AT THE SAME TIME",
            "The rest wait. As usual is 3. A provider on this machine works on one at a time.",
            h_flex().flex_wrap().gap(space::S3).children(row),
            palette,
        )
    }

    /// Whether each task that changes files has a worktree.
    fn worktrees(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let way = |id: &'static str, name: &'static str, has: bool| {
            let button = Button::new(id).label(name).small();
            one_of(button, editing.form.worktrees == has, palette).on_click(
                cx.listener(move |this, _, _, cx| this.change(|form| form.worktrees = has, cx)),
            )
        };
        let row = h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(way("project-worktrees", "One for each task", true))
            .child(way("project-no-worktrees", "None", false));
        let about = if editing.form.worktrees {
            "A task that changes files works in a copy of its own, and you merge what it did. This \
             needs a git repository."
        } else {
            "Agents work in your folder itself. They ask before each change, and one task that \
             changes files is at work at a time."
        };
        setting("GIT WORKTREES", about, row, palette)
    }

    /// What stays in sight under a project that is made or changed: why it
    /// is not saved, and the way to save it or to leave it.
    pub(super) fn editors_foot(&self, editing: &Editing, palette: Palette, cx: &App) -> Div {
        if editing.dropping {
            let says = if editing.base.is_some() {
                words::DROP
            } else {
                words::DROP_NEW
            };
            return v_flex()
                .gap(space::S3)
                .child(said(says, palette.warn))
                .child(
                    h_flex()
                        .gap(space::S3)
                        .child(
                            Button::new("project-drop")
                                .label("Drop it")
                                .outline()
                                .small()
                                .on_click(self.does(Self::close)),
                        )
                        .child(
                            Button::new("project-go-on")
                                .label("Go on with it")
                                .ghost()
                                .small()
                                .on_click(self.does(Self::step_back)),
                        ),
                );
        }
        let is_saving = editing.saving.is_some();
        let has_changes = editing.has_changes(cx);
        let save = match &editing.since {
            Since::Same => "Save",
            Since::Changed(_) => "Save mine over it",
            Since::Gone => "Save it again",
        };
        let file = editing.base.as_ref().map(|base| {
            let home = chrome::home();
            words::place_of(&base.shown.path, home.as_deref())
        });
        v_flex()
            .gap(space::S3)
            .children(editing.trouble.clone().map(|why| said(why, palette.warn)))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(
                        Button::new("project-save")
                            .label(save)
                            .primary()
                            .small()
                            .disabled(is_saving || (!has_changes && editing.since == Since::Same))
                            .on_click(self.does(|this, _, cx| this.save(cx))),
                    )
                    .child(
                        Button::new("project-leave")
                            .label(match (has_changes, &self.comes_from) {
                                (true, _) => "Cancel",
                                (false, Some(_)) => "Back to the project",
                                (false, None) => "Back to the list",
                            })
                            .ghost()
                            .small()
                            .disabled(is_saving)
                            .on_click(self.does(Self::step_back)),
                    )
                    .children(file.map(|file| sent::quiet(file, palette))),
            )
    }
}

/// A row of buttons for a setting that is everything or a list of names.
struct Row<'a> {
    /// What its buttons are known by.
    id: &'static str,
    /// The button for everything.
    every: &'static str,
    /// The button for a list.
    these: &'static str,
    /// The names in the list. Everything without one.
    named: Option<&'a [String]>,
    /// The names there are to pick from, and what to show for each.
    known: Vec<(Arc<str>, String)>,
}

/// The buttons of `row`, for the setting that `list` finds in the form.
fn some_of(
    row: Row<'_>,
    list: fn(&mut ProjectFile) -> &mut Option<Vec<String>>,
    palette: Palette,
    cx: &Context<ProjectsPage>,
) -> Div {
    let Row {
        id,
        every,
        these,
        named,
        known,
    } = row;
    let way = |all: bool, name: &'static str| {
        let button = Button::new(SharedString::from(format!("{id}-{all}")));
        one_of(button.label(name).small(), named.is_none() == all, palette).on_click(cx.listener(
            move |this, _, _, cx| {
                this.change(
                    |form| {
                        let list = list(form);
                        if all {
                            *list = None;
                        } else {
                            list.get_or_insert_default();
                        }
                    },
                    cx,
                );
            },
        ))
    };
    let picks = named.map(|named| {
        // Those the file names and nobody here has are there too, or nobody
        // could take them out.
        let others = named
            .iter()
            .filter(|name| !known.iter().any(|(known, _)| **known == ***name))
            .map(|name| {
                (
                    Arc::from(name.as_str()),
                    format!("{} · not here", one_line(name, 60)),
                )
            });
        let others: Vec<_> = others.collect();
        let all = known.into_iter().chain(others).map(|(name, says)| {
            let is_in = named.iter().any(|it| **it == *name);
            let button = Button::new(SharedString::from(format!("{id}-named-{name}")))
                .label(says)
                .small();
            one_of(button, is_in, palette).on_click(cx.listener(move |this, _, _, cx| {
                this.change(|form| turn(list(form), &name), cx);
            }))
        });
        h_flex().flex_wrap().gap(space::S3).children(all)
    });
    v_flex()
        .gap(space::S3)
        .child(
            h_flex()
                .flex_wrap()
                .gap(space::S3)
                .child(way(true, every))
                .child(way(false, these)),
        )
        .children(picks)
}

/// A folder the way a project's file has it: below the person's home with a
/// `~`, so that the file is of use on another machine too.
fn as_written(folder: &Path, home: Option<&Path>) -> PathBuf {
    let inside = home.and_then(|home| folder.strip_prefix(home).ok());
    inside.map_or_else(
        || folder.to_path_buf(),
        |inside| Path::new("~").join(inside),
    )
}

/// Adds `folder` after the others, unless it is one of them.
fn goes_in(folders: &mut Vec<PathBuf>, folder: PathBuf) {
    if !folders.contains(&folder) {
        folders.push(folder);
    }
}

/// Puts the folder `at` this place before the others, which keep their order.
fn comes_first(folders: &mut [PathBuf], at: usize) {
    if let Some(up_to) = folders.get_mut(..=at) {
        up_to.rotate_right(1);
    }
}

/// Has the list name `name`, or not any more.
fn turn(named: &mut Option<Vec<String>>, name: &str) {
    let named = named.get_or_insert_default();
    if let Some(at) = named.iter().position(|it| it == name) {
        named.remove(at);
    } else {
        named.push(name.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_taken_in_and_out() {
        let mut named = None;
        turn(&mut named, "builder");
        turn(&mut named, "scout");
        turn(&mut named, "builder");
        assert_eq!(named, Some(vec!["scout".to_owned()]));
        turn(&mut named, "scout");
        // Nobody is left, which is not the same as everybody.
        assert_eq!(named, Some(Vec::new()));
    }

    #[test]
    fn a_folder_goes_after_the_others_and_can_be_made_the_first() {
        let [one, two, three] = ["/srv/one", "/srv/two", "/srv/three"].map(PathBuf::from);
        let mut folders = Vec::new();
        for folder in [&one, &two, &three, &two] {
            goes_in(&mut folders, folder.clone());
        }
        assert_eq!(folders, [one.clone(), two.clone(), three.clone()]);
        comes_first(&mut folders, 2);
        assert_eq!(folders, [three, one, two]);
        comes_first(&mut folders, 3);
        assert_eq!(folders.len(), 3);
    }

    #[test]
    fn a_folder_below_home_is_written_with_a_tilde() {
        let home = Some(Path::new("/home/dana"));
        let written = |folder: &str| as_written(Path::new(folder), home);
        assert_eq!(written("/home/dana/code/shop"), Path::new("~/code/shop"));
        assert_eq!(written("/srv/shop"), Path::new("/srv/shop"));
        assert_eq!(as_written(Path::new("/srv"), None), Path::new("/srv"));
    }
}
