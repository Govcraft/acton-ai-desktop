//! An agent that is being made or changed: the form, and the same file as
//! text.
//!
//! The two are one file. Going from one to the other carries over what was
//! typed, and is refused while what is typed is no agent's file, with the
//! reason. The form has a field or a row of buttons for each setting it
//! knows; what else is in the file stays as it is.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::agents::{AgentFile, AgentFileError, AgentSource};
use acton_ai::approval::{Change, Extent, Limits};
use acton_ai::llm::ReasoningEffort;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Editor, EditorState, Input, InputEvent, InputState, Textarea, TextareaState,
};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, FocusHandle, Focusable as _, Pixels, SharedString, Subscription,
    Window, div, px,
};

use super::{AgentsPage, words};
use crate::agents::ChangeId;
use crate::agents::draft::{self, Base, Since};
use crate::models::{Offer, levels};
use crate::theme::{Palette, size, space};
use crate::trust::shown::one_line;
use crate::ui::calls::{folded_change, label};
use crate::ui::check::said;
use crate::ui::choice::one_of;
use crate::ui::{chrome, scrolls, sent};

/// How many lines of the instructions are seen at once.
const LINES: usize = 10;

/// How many it grows to. The page scrolls from there on, not the field.
const LINES_MAX: usize = 400;

/// The least of the file as text that a low window leaves.
const LEAST: Pixels = px(96.0);

/// The most of what differs that is seen at once.
const DIFFERS: Pixels = px(140.0);

/// How many lines that are the same stand beside one that differs.
const AROUND: usize = 1;

/// Which of the two is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shows {
    Form,
    Text,
}

/// The fields of the form that are typed in.
struct Fields {
    name: Entity<InputState>,
    description: Entity<InputState>,
    instructions: Entity<TextareaState>,
}

/// An agent that is being made or changed.
pub(super) struct Editing {
    /// The file it begins with. `None` for a new one.
    pub(super) base: Option<Base>,
    /// Whose a new one is.
    source: AgentSource,
    pub(super) shows: Shows,
    /// The agent as the form has it, except for what is typed.
    form: AgentFile,
    fields: Fields,
    text: Entity<EditorState>,
    /// All of the text as it was when this was opened, or as it was last
    /// taken over from the file.
    had: String,
    /// The change that saves it, while that is under way.
    pub(super) saving: Option<ChangeId>,
    /// Why it can't be saved, or shown the other way.
    pub(super) trouble: Option<String>,
    /// Whether the person is asked if what they typed goes.
    pub(super) dropping: bool,
    /// What became of the file since.
    pub(super) since: Since,
    _events: Vec<Subscription>,
}

/// What is typed of an agent and not saved, for the window after this one.
#[derive(Clone, Debug)]
pub(in crate::ui) struct Unsaved {
    /// The folder it was typed in.
    project: Option<PathBuf>,
    base: Option<Base>,
    source: AgentSource,
    shows: Shows,
    form: AgentFile,
    /// The file as text, while that is what was shown.
    text: String,
}

impl Unsaved {
    /// What the person knows the agent by: the name its file has, or else
    /// the one they typed.
    pub(super) fn name(&self) -> Option<String> {
        let base = self.base.as_ref().map(Base::name);
        base.or_else(|| Some(self.form.name.trim().to_owned()))
            .filter(|name| !name.is_empty())
    }

    /// Whether a window in the folder `project` can go on with it.
    pub(super) fn is_of(&self, project: Option<&Path>) -> bool {
        let source = self.base.as_ref().map_or(self.source, |base| base.source);
        source == AgentSource::Own || self.project.as_deref() == project
    }
}

/// What a form begins with where nothing was written yet.
fn blank() -> AgentFile {
    AgentFile::new("", "")
}

/// The agent of a file, or why it is none.
fn read(base: &Base) -> (AgentFile, Option<String>) {
    match base.agent() {
        Ok(agent) => (agent, None),
        Err(why) => (blank(), Some(words::sentence(&why.to_string()))),
    }
}

impl Editing {
    /// Opens `base`, or an agent that has no file yet. A file that is no
    /// agent's is opened as text, which is where it can be put right.
    pub(super) fn open(
        base: Option<Base>,
        source: AgentSource,
        window: &mut Window,
        cx: &mut Context<AgentsPage>,
    ) -> Self {
        let (form, trouble) = base.as_ref().map_or_else(|| (blank(), None), read);
        let shows = if trouble.is_some() {
            Shows::Text
        } else {
            Shows::Form
        };
        let line =
            |placeholder: &'static str, window: &mut Window, cx: &mut Context<AgentsPage>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
            };
        let fields = Fields {
            name: line("reviewer", window, cx),
            description: line("Looks for faults in a change. Never edits.", window, cx),
            instructions: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(LINES, LINES_MAX)
                    .placeholder("What it does, how it goes about it, and what it leaves alone")
            }),
        };
        let text = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("markdown")
                .line_number(true)
                .folding(false)
                .soft_wrap(true)
        });
        let events = vec![
            cx.subscribe(&fields.name, |this, _, event, cx| this.typed(event, cx)),
            cx.subscribe(&fields.description, |this, _, event, cx| {
                this.typed(event, cx)
            }),
            cx.subscribe(&fields.instructions, |this, _, event, cx| {
                this.typed(event, cx)
            }),
            cx.subscribe(&text, |this, _, event, cx| this.typed(event, cx)),
        ];
        let mut editing = Self {
            had: base
                .as_ref()
                .map_or_else(String::new, |base| base.text.to_string()),
            base,
            source,
            shows,
            form,
            fields,
            text,
            saving: None,
            trouble,
            dropping: false,
            since: Since::Same,
            _events: events,
        };
        editing.fill(window, cx);
        editing
    }

    /// Goes on with what was typed in another window.
    pub(super) fn again(
        unsaved: Unsaved,
        window: &mut Window,
        cx: &mut Context<AgentsPage>,
    ) -> Self {
        let Unsaved {
            base,
            source,
            shows,
            form,
            text,
            ..
        } = unsaved;
        let mut editing = Self::open(base, source, window, cx);
        editing.shows = shows;
        editing.trouble = None;
        match shows {
            Shows::Form => {
                editing.form = form;
                editing.fill_the_form(window, cx);
            }
            Shows::Text => editing
                .text
                .update(cx, |field, cx| field.set_value(text, window, cx)),
        }
        editing
    }

    /// What is typed here and not saved, in the folder `project`.
    pub(super) fn unsaved(&self, project: Option<&Path>, cx: &App) -> Option<Unsaved> {
        self.has_changes(cx).then(|| Unsaved {
            project: project.map(Path::to_path_buf),
            base: self.base.clone(),
            source: self.source,
            shows: self.shows,
            form: self.in_the_form(cx),
            text: self.text.read(cx).value().to_string(),
        })
    }

    /// Puts the file it begins with in the fields.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<AgentsPage>) {
        self.fill_the_form(window, cx);
        let text = SharedString::from(self.had.clone());
        self.text
            .update(cx, |field, cx| field.set_value(text, window, cx));
    }

    fn fill_the_form(&self, window: &mut Window, cx: &mut Context<AgentsPage>) {
        let AgentFile {
            name,
            description,
            instructions,
            ..
        } = self.form.clone();
        self.fields
            .name
            .update(cx, |field, cx| field.set_value(name, window, cx));
        self.fields
            .description
            .update(cx, |field, cx| field.set_value(description, window, cx));
        self.fields
            .instructions
            .update(cx, |field, cx| field.set_value(instructions, window, cx));
    }

    /// Whether the whole file is shown as text.
    pub(super) fn is_text(&self) -> bool {
        self.shows == Shows::Text
    }

    /// The agent as the form has it now.
    fn in_the_form(&self, cx: &App) -> AgentFile {
        let mut agent = self.form.clone();
        agent.name = self.fields.name.read(cx).value().trim().to_owned();
        agent.description = self.fields.description.read(cx).value().trim().to_owned();
        agent.instructions = self.fields.instructions.read(cx).value().trim().to_owned();
        agent
    }

    /// The whole text as it would be saved now.
    pub(super) fn text(&self, cx: &App) -> Result<String, AgentFileError> {
        match self.shows {
            Shows::Text => Ok(self.text.read(cx).value().to_string()),
            Shows::Form => draft::text_of(&self.in_the_form(cx), self.base.as_ref()),
        }
    }

    /// Whether anything is there that is not saved.
    pub(super) fn has_changes(&self, cx: &App) -> bool {
        match (self.shows, &self.base) {
            (Shows::Text, _) => *self.text.read(cx).value() != *self.had,
            (Shows::Form, None) => self.in_the_form(cx) != blank(),
            // What can't be written was typed since the file was read.
            (Shows::Form, Some(_)) => self.text(cx).as_ref() != Ok(&self.had),
        }
    }

    /// Shows the other of the two, with what was typed.
    fn show(&mut self, shows: Shows, window: &mut Window, cx: &mut Context<AgentsPage>) {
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
                    draft::agent_of(&text, self.base.as_ref()).map(|agent| {
                        self.form = agent;
                        String::new()
                    })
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
            Err(why) => self.trouble = Some(words::sentence(&why.to_string())),
        }
    }

    /// The file is this now, and nothing typed here is kept. The fields stay
    /// the same ones, so the keyboard stays where it is.
    fn take(&mut self, now: Base, window: &mut Window, cx: &mut Context<AgentsPage>) {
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
        cx: &mut Context<AgentsPage>,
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

    /// Whose the agent is.
    pub(super) fn whose(&self) -> AgentSource {
        self.base.as_ref().map_or(self.source, |base| base.source)
    }
}

/// A setting of the form: its name, what it is, and what sets it.
fn setting(
    name: &'static str,
    about: &'static str,
    sets: impl IntoElement,
    palette: Palette,
) -> Div {
    v_flex()
        .gap(space::S2)
        .child(label(name, palette))
        .child(sets)
        .child(sent::quiet(about, palette))
}

impl AgentsPage {
    /// Something was typed. What was said of it before is about another
    /// text.
    fn typed(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change)
            && let Some(editing) = &mut self.editing
        {
            editing.trouble = None;
            cx.notify();
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut AgentFile), cx: &mut Context<Self>) {
        if let Some(editing) = &mut self.editing {
            editing.trouble = None;
            change(&mut editing.form);
            cx.notify();
        }
    }

    /// The two ways to change an agent, for the bar over the page.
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
            .child(way("agent-as-form", "Form", Shows::Form))
            .child(way("agent-as-text", "Text", Shows::Text))
    }

    /// The agent that is made or changed.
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
                            .aria_label("The agent's file"),
                    ),
                ),
        }
    }

    /// That the file is not what it was, and what can be done about it.
    fn since(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let (says, now) = match &editing.since {
            Since::Same => return None,
            Since::Gone => (words::GONE, None),
            Since::Changed(now) => (words::CHANGED, Some(now.clone())),
        };
        // One look for both answers: what stands only in the file goes when
        // theirs is saved over it, and what stands only here when it is not.
        let differs = now.as_ref().map(|now| {
            let mine = editing.text(cx).unwrap_or_else(|_| editing.had.clone());
            let differs = Change::between(&mine, &now.text, Extent::Whole, &Limits::default());
            v_flex()
                .gap(space::S1)
                .min_h_0()
                .child(label(words::DIFFERS, palette).flex_none())
                .child(scrolls::short(
                    "agent-differs",
                    DIFFERS,
                    folded_change(&differs, AROUND, palette),
                ))
        });
        let take = now.map(|now| {
            Button::new("agent-take-theirs")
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
        Some(
            v_flex()
                .gap(space::S3)
                .p(space::S4)
                .rounded(size::RADIUS)
                .border_1()
                .border_color(palette.warn)
                .child(said(says, palette.warn).flex_none())
                .children(differs)
                .children(take.map(|take| h_flex().flex_none().child(take))),
        )
    }

    fn form(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let whose = editing.base.is_none().then(|| {
            let of = |id: &'static str, name: &'static str, source: AgentSource| {
                let button = Button::new(id).label(name).small();
                one_of(button, editing.source == source, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(editing) = &mut this.editing {
                            editing.source = source;
                        }
                        cx.notify();
                    },
                ))
            };
            let row = h_flex()
                .flex_wrap()
                .gap(space::S3)
                .child(of("agent-own", "Yours", AgentSource::Own))
                .child(of("agent-project", "This project's", AgentSource::Project));
            let about = "Yours is there in every project. This project's is a file in its folder, \
                         which others get with the project.";
            setting("WHOSE", about, row, palette)
        });
        v_flex()
            .gap(space::S5)
            .children(whose.filter(|_| self.project.is_some()))
            .child(setting(
                "NAME",
                "Small letters, digits and dashes. Its file is called after it.",
                Input::new(&editing.fields.name).aria_label("Its name"),
                palette,
            ))
            .child(setting(
                "WHAT IT IS FOR",
                "One sentence, for whoever picks one.",
                Input::new(&editing.fields.description).aria_label("What it is for"),
                palette,
            ))
            .child(self.model(editing, palette, cx))
            .children(self.effort(editing, palette, cx))
            .child(self.tools(editing, palette, cx))
            .child(setting(
                "INSTRUCTIONS",
                "The model is given these with every message, after those of the chat itself.",
                Textarea::new(&editing.fields.instructions).aria_label("Its instructions"),
                palette,
            ))
    }

    /// On which model it answers.
    fn model(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let picked = editing.form.provider.as_deref();
        let way = |id: SharedString, name: SharedString, provider: Option<String>| {
            let button = Button::new(id).label(name).small();
            one_of(button, picked == provider.as_deref(), palette).on_click(cx.listener(
                move |this, _, _, cx| {
                    let provider = provider.clone();
                    let offer = this.there.offer(provider.as_deref()).cloned();
                    this.change(
                        |form| {
                            // An effort the model doesn't take would keep the
                            // agent from ever being used.
                            form.effort =
                                form.effort.filter(|effort| takes(offer.as_ref(), *effort));
                            form.provider = provider;
                        },
                        cx,
                    );
                },
            ))
        };
        let models = self.there.offers.iter().map(|offer| {
            let name = format!("{} · {}", offer.name, words::runs_at(&offer.place));
            let id = format!("agent-on-{}", offer.provider);
            way(id.into(), name.into(), Some(offer.provider.clone()))
        });
        let unknown = picked
            .filter(|_| self.there.offer(picked).is_none())
            .map(|name| {
                let runs = self.there.runs_on(&editing.form);
                let says = runs.map_or_else(
                    || format!("{} · not set up", one_line(name, 60)),
                    |(model, place)| format!("{} · {place}", one_line(&model, 60)),
                );
                way(
                    "agent-on-unknown".into(),
                    says.into(),
                    Some(name.to_owned()),
                )
            });
        let row = h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(way(
                "agent-on-any".into(),
                "Whatever the chat is on".into(),
                None,
            ))
            .children(unknown)
            .children(models);
        let about = "A model you add in a chat's list of models is here too.";
        setting("ANSWERS ON", about, row, palette)
    }

    /// How much it is asked to reason. Nothing where its model takes none.
    fn effort(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let picked = editing.form.effort;
        let offer = self.there.offer(editing.form.provider.as_deref());
        let levels = levels(offer, picked);
        (levels.len() > 1).then(|| {
            let row = levels.into_iter().map(|level| {
                let (id, name) = level.map_or_else(
                    || ("own".to_owned(), "The model's own".to_owned()),
                    |level| (level.to_string(), level.to_string()),
                );
                let button = Button::new(SharedString::from(format!("agent-effort-{id}")))
                    .label(name)
                    .small();
                one_of(button, picked == level, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.change(|form| form.effort = level, cx);
                    },
                ))
            });
            let row = h_flex().flex_wrap().gap(space::S3).children(row);
            setting(
                "EFFORT",
                "How much the model reasons before it answers.",
                row,
                palette,
            )
        })
    }

    /// What it may use.
    fn tools(&self, editing: &Editing, palette: Palette, cx: &Context<Self>) -> Div {
        let named = editing.form.tools.as_ref();
        let every = |id: &'static str, name: &'static str, all: bool| {
            let button = Button::new(id).label(name).small();
            one_of(button, named.is_none() == all, palette).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.change(
                        |form| match (all, &form.tools) {
                            (true, _) => form.tools = None,
                            (false, None) => form.tools = Some(Vec::new()),
                            (false, Some(_)) => {}
                        },
                        cx,
                    );
                },
            ))
        };
        let these = named.map(|named| {
            // Those the file names and this chat hasn't are there too, or
            // nobody could take them out.
            let others = named
                .iter()
                .filter(|name| !self.tools.iter().any(|tool| **tool == ***name))
                .map(|name| Arc::from(name.as_str()));
            let all = self.tools.iter().cloned().chain(others);
            let row = all.map(|tool: Arc<str>| {
                let is_in = named.iter().any(|name| **name == *tool);
                let button = Button::new(SharedString::from(format!("agent-tool-{tool}")))
                    .label(one_line(&tool, 60))
                    .small();
                one_of(button, is_in, palette).on_click(cx.listener(move |this, _, _, cx| {
                    this.change(|form| turn(&mut form.tools, &tool), cx);
                }))
            });
            h_flex().flex_wrap().gap(space::S3).children(row)
        });
        let about = match named {
            None => "It still asks before a change, as the chat does.",
            Some(named) if named.is_empty() => {
                "It has none now. Pick those it may use, or leave it without."
            }
            Some(_) => "It has no other tool, and still asks before a change, as the chat does.",
        };
        let row = v_flex()
            .gap(space::S3)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(every("agent-every-tool", "Every tool the chat has", true))
                    .child(every("agent-these-tools", "Only these", false)),
            )
            .children(these);
        setting("TOOLS", about, row, palette)
    }

    /// What stays in sight under an agent that is made or changed: why it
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
                            Button::new("agent-drop")
                                .label("Drop it")
                                .outline()
                                .small()
                                .on_click(self.does(Self::close)),
                        )
                        .child(
                            Button::new("agent-go-on")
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
                        Button::new("agent-save")
                            .label(save)
                            .primary()
                            .small()
                            .disabled(is_saving || (!has_changes && editing.since == Since::Same))
                            .on_click(self.does(|this, _, cx| this.save(cx))),
                    )
                    .child(
                        Button::new("agent-leave")
                            .label(if has_changes {
                                "Cancel"
                            } else {
                                "Back to the list"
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

/// Whether a model takes `effort`. One that is not listed may.
fn takes(offer: Option<&Offer>, effort: ReasoningEffort) -> bool {
    offer.is_none_or(|offer| offer.efforts.contains(&effort))
}

/// Has the agent use `tool`, or not any more.
fn turn(tools: &mut Option<Vec<String>>, tool: &str) {
    let named = tools.get_or_insert_default();
    if let Some(at) = named.iter().position(|name| name == tool) {
        named.remove(at);
    } else {
        named.push(tool.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_is_taken_in_and_out() {
        let mut tools = None;
        turn(&mut tools, "grep");
        turn(&mut tools, "glob");
        assert_eq!(tools, Some(vec!["grep".to_owned(), "glob".to_owned()]));
        turn(&mut tools, "grep");
        assert_eq!(tools, Some(vec!["glob".to_owned()]));
        turn(&mut tools, "glob");
        // None is left, which is not the same as every one.
        assert_eq!(tools, Some(Vec::new()));
    }
}
