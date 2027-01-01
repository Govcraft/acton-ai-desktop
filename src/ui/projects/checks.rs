//! How the work of a project's tasks is checked, in its form: the command
//! for its folders and a second agent, and trying a command on a folder as
//! it is.
//!
//! What is typed is [`Typed`]. A trial is an order like any other, to the
//! app's actor for the tasks.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::projects::work::{CheckCommand, TaskCheck, USUAL_MINUTES, USUAL_TRIES};
use acton_ai::projects::{FoundProject, ProjectFile};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, FocusHandle, Focusable as _, SharedString, Subscription, Window, div,
};

use super::editing::Editing;
use super::{CHECK, ProjectsPage, check_words, words, work};
use crate::projects::checks::Typed;
use crate::tasks::{Done, Intent, Order, OrderId};
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::ui::calls::{block, label};
use crate::ui::check::said;
use crate::ui::choice::one_of;
use crate::ui::kept_file::setting;
use crate::ui::{chrome, scrolls, sent};

/// How often an agent can be sent back to work.
const TRIES: [(u8, &str); 5] = [
    (0, "Never"),
    (1, "Once"),
    (2, "Twice"),
    (3, "3 times"),
    (5, "5 times"),
];

/// How many minutes a command can get.
const MINUTES: [u8; 5] = [5, 10, 20, 30, 60];

/// What a command looks like, in an empty field.
const SUCH_AS: &str = "cargo test";

/// The fields for the commands.
pub(super) struct Fields {
    by_folder: bool,
    one: Entity<InputState>,
    each: Vec<Own>,
    _hears: Subscription,
}

/// The field of one folder.
struct Own {
    folder: PathBuf,
    field: Entity<InputState>,
    _hears: Subscription,
}

fn field(
    window: &mut Window,
    cx: &mut Context<ProjectsPage>,
) -> (Entity<InputState>, Subscription) {
    let field = cx.new(|cx| InputState::new(window, cx).placeholder(SUCH_AS));
    let hears = cx.subscribe(&field, |this, _, event, cx| this.typed(event, cx));
    (field, hears)
}

fn says(field: &Entity<InputState>, cx: &App) -> String {
    field.read(cx).value().to_string()
}

impl Fields {
    pub(super) fn new(window: &mut Window, cx: &mut Context<ProjectsPage>) -> Self {
        let (one, _hears) = field(window, cx);
        Self {
            by_folder: false,
            one,
            each: Vec::new(),
            _hears,
        }
    }

    /// The first field.
    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        let own = self.each.first().filter(|_| self.by_folder);
        own.map_or(&self.one, |own| &own.field)
            .read(cx)
            .focus_handle(cx)
    }

    pub(super) fn typed(&self, cx: &App) -> Typed {
        let each = self.each.iter();
        Typed {
            by_folder: self.by_folder,
            one: says(&self.one, cx),
            each: each
                .map(|own| (own.folder.clone(), says(&own.field, cx)))
                .collect(),
        }
    }

    pub(super) fn fill(
        &mut self,
        typed: Typed,
        window: &mut Window,
        cx: &mut Context<ProjectsPage>,
    ) {
        let Typed {
            by_folder,
            one,
            each,
        } = typed;
        self.by_folder = by_folder;
        self.one
            .update(cx, |field, cx| field.set_value(one, window, cx));
        let folders: Vec<_> = each.iter().map(|(folder, _)| folder.clone()).collect();
        self.are_for(&folders, window, cx);
        for (own, (_, command)) in self.each.iter().zip(each) {
            own.field
                .update(cx, |field, cx| field.set_value(command, window, cx));
        }
    }

    /// Has a field for each of `folders`, in their order. Those that stay keep
    /// what was typed.
    pub(super) fn are_for(
        &mut self,
        folders: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<ProjectsPage>,
    ) {
        let mut had = std::mem::take(&mut self.each);
        for folder in folders {
            let kept = had.iter().position(|own| own.folder == *folder);
            self.each.push(kept.map_or_else(
                || {
                    let (field, _hears) = field(window, cx);
                    Own {
                        folder: folder.clone(),
                        field,
                        _hears,
                    }
                },
                |at| had.remove(at),
            ));
        }
        // With one folder there is one field.
        if let ([own], true) = (self.each.as_slice(), self.by_folder) {
            let command = says(&own.field, cx);
            self.by_folder = false;
            self.one
                .update(cx, |field, cx| field.set_value(command, window, cx));
        }
    }

    /// Has every folder share one command, or each its own. What was typed
    /// for the one way is where the other begins.
    fn go_by_folder(
        &mut self,
        by_folder: bool,
        window: &mut Window,
        cx: &mut Context<ProjectsPage>,
    ) {
        if self.by_folder == by_folder {
            return;
        }
        self.by_folder = by_folder;
        let is_empty =
            |field: &Entity<InputState>, cx: &App| field.read(cx).value().trim().is_empty();
        if by_folder {
            let one = says(&self.one, cx);
            for own in &self.each {
                if is_empty(&own.field, cx) {
                    let one = one.clone();
                    own.field
                        .update(cx, |field, cx| field.set_value(one, window, cx));
                }
            }
        } else if is_empty(&self.one, cx) {
            let first = self.each.iter().find(|own| !is_empty(&own.field, cx));
            let first = first.map(|own| says(&own.field, cx)).unwrap_or_default();
            self.one
                .update(cx, |field, cx| field.set_value(first, window, cx));
        }
    }
}

/// That the person allows a command which they had said no to.
pub(super) struct Allowing {
    /// The answers that are on their way, one for each folder.
    orders: Vec<OrderId>,
    /// Why one was not kept.
    why_not: Option<String>,
}

/// A command that the person tries.
pub(super) struct Trial {
    order: OrderId,
    key: Arc<str>,
    folder: PathBuf,
    command: Arc<str>,
    /// What came of it, or why nothing did.
    came: Option<Result<Box<TaskCheck>, String>>,
}

impl ProjectsPage {
    /// The folders of the project changed in the form.
    pub(super) fn change_folders(
        &mut self,
        change: impl FnOnce(&mut Vec<PathBuf>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change(|form| change(&mut form.folders), cx);
        if let Some(editing) = &mut self.editing {
            let folders = editing.form.folders.clone();
            editing.fields.check.are_for(&folders, window, cx);
        }
    }

    /// The project that is changed, as its file is now.
    fn that_is_changed(&self) -> Option<&FoundProject> {
        let base = self.editing.as_ref()?.base.as_ref()?;
        let mut all = self.view.list.as_deref()?.iter();
        all.find(|found| found.shown.path == base.shown.path)
    }

    /// Has the engine say what the person answered about the commands of the
    /// project that is changed. Its page may not have been open yet.
    pub(super) fn look_at_its_check(&mut self) {
        let found = self.that_is_changed();
        let found = found.filter(|found| found.project.check.is_some()).cloned();
        let (Some(found), Some(editing), Some(tasks)) = (found, &mut self.editing, &self.tasks)
        else {
            return;
        };
        if editing.looked_at.as_ref() != Some(&found) {
            let prepare = Intent::Prepare(Box::new(found.clone()));
            tasks.intents.send(prepare);
            editing.looked_at = Some(found);
        }
    }

    /// Has a command check work from now on that the person had said no to.
    fn allow(&mut self, checks: &[CheckCommand], cx: &mut Context<Self>) {
        let key = self.that_is_changed().map(|found| found.key.clone());
        let (Some(key), Some(editing), Some(tasks)) = (key, &mut self.editing, &self.tasks) else {
            return;
        };
        let key: Arc<str> = key.as_str().into();
        let orders = checks.iter().cloned().map(|check| {
            let agrees = true;
            tasks
                .intents
                .make(&key, Order::AnswerCheck { check, agrees })
        });
        editing.allowing = Some(Allowing {
            orders: orders.collect(),
            why_not: None,
        });
        cx.notify();
    }

    /// Takes in whether that was kept.
    pub(super) fn take_the_yes(&mut self) {
        let allowing = self.editing.as_mut().and_then(|it| it.allowing.as_mut());
        let Some(Allowing { orders, why_not }) = allowing else {
            return;
        };
        orders.retain(|order| match self.work.came_of(order) {
            None => true,
            Some(Ok(_)) => false,
            Some(Err(why)) => {
                *why_not = Some(work::not_done(why));
                false
            }
        });
    }

    /// Runs `command` once in `folder` of the project that is changed.
    fn try_it(&mut self, folder: &Path, command: &str, cx: &mut Context<Self>) {
        self.stop_trying();
        let found = self.that_is_changed().cloned();
        let (Some(found), Some(editing), Some(tasks)) = (found, &mut self.editing, &self.tasks)
        else {
            return;
        };
        let key: Arc<str> = Arc::from(found.key.as_str());
        let command: Arc<str> = Arc::from(command);
        tasks.intents.send(Intent::Prepare(Box::new(found)));
        let order = Order::Try {
            folder: folder.to_path_buf(),
            command: Arc::clone(&command),
        };
        editing.trial = Some(Trial {
            order: tasks.intents.make(&key, order),
            key,
            folder: folder.to_path_buf(),
            command,
            came: None,
        });
        cx.notify();
    }

    /// Ends the trial that is under way, if one is.
    pub(super) fn stop_trying(&self) {
        let trial = self.editing.as_ref().and_then(|it| it.trial.as_ref());
        let trial = trial.filter(|trial| trial.came.is_none());
        if let (Some(trial), Some(tasks)) = (trial, &self.tasks) {
            tasks.intents.make(&trial.key, Order::StopTrying);
        }
    }

    /// Takes in what came of a trial.
    pub(super) fn take_the_trial(&mut self) {
        let trial = self.editing.as_mut().and_then(|it| it.trial.as_mut());
        let Some(trial) = trial.filter(|trial| trial.came.is_none()) else {
            return;
        };
        trial.came = self.work.came_of(&trial.order).map(|came| match came {
            Ok(Done::Tried(check)) => Ok(check.clone()),
            Ok(_) => Err(String::new()),
            Err(why) => Err(work::not_done(why)),
        });
    }

    /// How the work is checked.
    pub(super) fn checks(
        &self,
        editing: &Editing,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let project = editing.in_the_form(cx);
        let has_command = project.check.is_some();
        let has_any = has_command || project.checker.is_some();
        let fields = &editing.fields.check;
        let several = fields.each.len() > 1;
        let ways = several.then(|| {
            let way = |id: &'static str, name: &'static str, by_folder: bool| {
                let button = Button::new(id).label(name).small();
                one_of(button, fields.by_folder == by_folder, palette).on_click(cx.listener(
                    move |this, _, window, cx| {
                        if let Some(editing) = &mut this.editing {
                            editing.trouble = None;
                            editing.fields.check.go_by_folder(by_folder, window, cx);
                            cx.notify();
                        }
                    },
                ))
            };
            h_flex()
                .flex_wrap()
                .gap(space::S3)
                .child(way("project-check-same", "The same in each folder", false))
                .child(way("project-check-own", "One for each folder", true))
        });
        let home = chrome::home();
        let place = |folder: &Path| words::place_of(folder, home.as_deref());
        let inputs: Vec<Div> = if several && fields.by_folder {
            let each = fields.each.iter();
            each.map(|own| {
                let place = place(&own.folder);
                v_flex()
                    .gap(space::S2)
                    .child(div().typeset(Type::META).child(place.clone()))
                    .child(
                        Input::new(&own.field)
                            .aria_label(format!("The command that checks the work in {place}")),
                    )
            })
            .collect()
        } else {
            let input = Input::new(&fields.one).aria_label("The command that checks the work");
            vec![div().child(input)]
        };
        let sets = v_flex()
            .gap(space::S3)
            .children(ways)
            .children(inputs)
            .children(self.refused(editing, &project, palette, cx))
            .children(self.trials(editing, &project, palette, cx))
            .when(self.work.is_unconfined(), |sets| {
                sets.child(said(check_words::UNCONFINED, palette.warn))
            });
        let mut all = vec![
            self.reveal.part(
                CHECK,
                setting("CHECK THE WORK", check_words::COMMAND, sets, palette),
            ),
            self.agent_picked(
                ("WHO ELSE LOOKS AT THE WORK", check_words::CHECKER),
                ("project-checker", "Nobody else"),
                &editing.form,
                |form| &mut form.checker,
                palette,
                cx,
            ),
        ];
        if has_any {
            all.push(Self::tries(&editing.form, palette, cx));
        }
        if has_command {
            all.push(Self::minutes(&editing.form, palette, cx));
        }
        all
    }

    /// How often an agent is sent back to work.
    fn tries(form: &ProjectFile, palette: Palette, cx: &Context<Self>) -> Div {
        let picked = form.check_tries.unwrap_or(USUAL_TRIES);
        // One that the file sets and that is not offered can be seen.
        let is_other = TRIES.iter().all(|(most, _)| *most != picked);
        let other = is_other.then(|| (picked, format!("{picked} times")));
        let offered = TRIES
            .into_iter()
            .map(|(most, name)| (most, name.to_owned()));
        let row = offered.chain(other).map(|(most, name)| {
            let id = SharedString::from(format!("project-check-tries-{most}"));
            let button = Button::new(id).label(name).small();
            one_of(button, picked == most, palette).on_click(cx.listener(move |this, _, _, cx| {
                let most = (most != USUAL_TRIES).then_some(most);
                this.change(|form| form.check_tries = most, cx);
            }))
        });
        setting(
            "WHEN A CHECK FAILS, ITS AGENT GOES BACK TO WORK",
            "After that the task waits for you, with what the check said.",
            h_flex().flex_wrap().gap(space::S3).children(row),
            palette,
        )
    }

    /// How long a command gets.
    fn minutes(form: &ProjectFile, palette: Palette, cx: &Context<Self>) -> Div {
        let picked = form.check_minutes.unwrap_or(USUAL_MINUTES);
        let other = (!MINUTES.contains(&picked)).then_some(picked);
        let row = MINUTES.into_iter().chain(other).map(|most| {
            let id = SharedString::from(format!("project-check-minutes-{most}"));
            let button = Button::new(id).label(format!("{most} minutes")).small();
            one_of(button, picked == most, palette).on_click(cx.listener(move |this, _, _, cx| {
                let most = (most != USUAL_MINUTES).then_some(most);
                this.change(|form| form.check_minutes = most, cx);
            }))
        });
        setting(
            "LONGEST THAT THE COMMAND MAY RUN",
            "It is stopped then, and counts as failed.",
            h_flex().flex_wrap().gap(space::S3).children(row),
            palette,
        )
    }

    /// The commands in the fields that the person said no to, each with the way
    /// to a yes, and what came of that.
    fn refused(
        &self,
        editing: &Editing,
        project: &ProjectFile,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let (Some(found), Some(home)) = (self.that_is_changed(), chrome::home()) else {
            return Vec::new();
        };
        let typed = project.checks_at(&home);
        let refused = self.work.checks_refused(&found.key).filter(|check| {
            let mut typed = typed.iter();
            typed.any(|(folder, command)| *folder == check.folder && *command == check.command)
        });
        let mut each: Vec<Vec<CheckCommand>> = Vec::new();
        for check in refused {
            let same = each.iter_mut().find(|it| it[0].command == check.command);
            match same {
                Some(same) => same.push(check.clone()),
                None => each.push(vec![check.clone()]),
            }
        }
        let allowing = editing.allowing.as_ref();
        let is_kept = allowing.is_some_and(|it| it.orders.is_empty() && it.why_not.is_none());
        let why_not = allowing.and_then(|it| it.why_not.clone());
        let is_shut = allowing.is_some_and(|it| !it.orders.is_empty());
        let allowed = (is_kept && each.is_empty())
            .then(|| div().child(said(check_words::ALLOWED, palette.ok)));
        let boxes = each.into_iter().enumerate().map(|(at, checks)| {
            let places = checks.iter();
            let places = places.map(|check| words::place_of(&check.folder, Some(&home)));
            let places = places.collect::<Vec<_>>().join(", ");
            // All of it: what the field cuts off could be what matters.
            let id = SharedString::from(format!("project-check-refused-{at}"));
            let command = block(format!("{id}-text"), &checks[0].command);
            v_flex()
                .gap(space::S2)
                .child(said(check_words::refused(&places), palette.warn))
                .child(scrolls::short(id, size::QUESTION, command))
                .child(
                    h_flex().child(
                        Button::new(("project-check-allow", at))
                            .label("Use it")
                            .tooltip("It runs each time an agent has answered and has changed files there")
                            .outline()
                            .small()
                            .disabled(is_shut)
                            .on_click(cx.listener(move |this, _, _, cx| this.allow(&checks, cx))),
                    ),
                )
        });
        boxes
            .chain(allowed)
            .chain(why_not.map(|why| div().child(said(why, palette.warn))))
            .collect()
    }

    /// The ways to try what is typed, and what came of it.
    fn trials(
        &self,
        editing: &Editing,
        project: &ProjectFile,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Option<Div> {
        self.tasks.as_ref()?;
        let home = chrome::home()?;
        let checks = project.checks_at(&home);
        if checks.is_empty() {
            return None;
        }
        let saved = editing.base.as_ref().and_then(|base| base.project().ok());
        let saved = saved.map_or_else(Vec::new, |saved| saved.folders_at(&home));
        let trial = editing.trial.as_ref();
        let is_trying = trial.is_some_and(|trial| trial.came.is_none());
        let several = checks.len() > 1;
        let buttons = checks.iter().enumerate().map(|(at, (folder, command))| {
            let label = if several {
                format!("Try it in {}", words::place_of(folder, Some(&home)))
            } else {
                "Try it now".to_owned()
            };
            let is_saved = saved.contains(folder);
            let tip = if is_saved {
                check_words::TRIES
            } else {
                check_words::SAVE_FIRST
            };
            let (folder, command) = (folder.clone(), (*command).to_owned());
            Button::new(("project-check-try", at))
                .label(label)
                .tooltip(tip)
                .outline()
                .small()
                .disabled(is_trying || !is_saved)
                .on_click(cx.listener(move |this, _, _, cx| this.try_it(&folder, &command, cx)))
        });
        let stop = is_trying.then(|| {
            Button::new("project-check-stop")
                .label("Stop")
                .outline()
                .small()
                .on_click(cx.listener(|this, _, _, _| this.stop_trying()))
        });
        let unsaved = checks.iter().all(|(folder, _)| !saved.contains(folder));
        Some(
            v_flex()
                .gap(space::S3)
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(space::S3)
                        .children(buttons)
                        .children(stop)
                        .children(unsaved.then(|| {
                            sent::quiet(format!("{}.", check_words::SAVE_FIRST), palette)
                        })),
                )
                .children((!unsaved).then(|| sent::quiet(check_words::TRIES, palette)))
                .children(trial.map(|trial| {
                    let place = words::place_of(&trial.folder, Some(&home));
                    came(trial, &place, palette)
                })),
        )
    }
}

/// What came of a trial, with what the command printed.
fn came(trial: &Trial, place: &str, palette: Palette) -> Div {
    let command = crate::trust::shown::one_line(&trial.command, words::LINE_MAX);
    let over = sent::quiet(format!("{command} · in {place}"), palette);
    let body = v_flex().gap(space::S2).child(over);
    match &trial.came {
        None => body.child(said("It runs…", palette.text)),
        Some(Err(why)) => body.child(said(why.clone(), palette.warn)),
        Some(Ok(check)) => body
            .child(said(
                check_words::tried(check),
                colored(check_words::tone(check), palette),
            ))
            .children(printed("project-check", check, palette)),
    }
}

/// The color that goes with a tone.
pub(super) const fn colored(tone: check_words::Tone, palette: Palette) -> gpui_kit::Hsla {
    match tone {
        check_words::Tone::Good => palette.ok,
        check_words::Tone::Bad => palette.bad,
        check_words::Tone::Open => palette.warn,
    }
}

/// What the command of a check printed, each text in a box that scrolls.
pub(super) fn printed(id: &str, check: &TaskCheck, palette: Palette) -> Vec<Div> {
    let texts = check_words::printed(check).into_iter().enumerate();
    let boxes = texts.map(|(at, (what, text))| {
        let id = format!("{id}-printed-{at}");
        let text = block(format!("{id}-text"), text);
        v_flex()
            .gap(space::S2)
            .child(label(what, palette))
            .child(scrolls::short(SharedString::from(id), size::ANSWER, text))
    });
    boxes.collect()
}
