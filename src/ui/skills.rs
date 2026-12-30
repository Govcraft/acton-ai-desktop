//! The skills in the window: the list of their names while one is typed,
//! the card that asks about one of the project's, the line under a message
//! that started one, and what the settings page says about them.
//!
//! Which skills there are and what a typed line does with one is said by
//! the engine ([`SkillRegistry`]). Only the card's own buttons answer it. Enter in the
//! message box never does.

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use acton_ai::agreements::{Answer, FileShown};
use acton_ai::approval::make_safe;
use acton_ai::instructions::Standing;
use acton_ai::skills::{
    OfferedSkill, ProjectSkill, SkillRegistry, SkillSource, SkillsTold, SkippedSkill, StartedSkill,
    Starts,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, FocusHandle, Role, ScrollHandle, SharedString, deferred, div,
    relative,
};

use super::calls::{CallKey, Tooling, block, label};
use super::guidance::{length, place};
use super::window::{ChatWindow, Way};
use super::{format, scrolls};
use crate::chat::state::OPENS_AFTER;
use crate::plan_first::Command;
use crate::skills::{Answers, Became, SkillsView, is_command};
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown;

/// The most names the list shows at once.
const LISTED: usize = 8;

/// The most of a file's reason that is shown.
const WHY_MAX: usize = 300;

/// The keys that work while the list is open.
const KEYS: &str = "Up and Down choose · Enter or Tab picks · Esc closes";

/// What happens to the skill while nobody has answered, and for how long an
/// answer holds.
const CONSEQUENCE: &str = "Until you say yes, the model is given none of this. After that it goes \
    with a message that starts it, and the model may also read it by itself. Your answer is kept, \
    also for the acton-ai command, and you are asked again when the file changes.";

/// What to know about a skill that has commands in it.
const HAS_COMMANDS: &str = "It has commands in it that some other apps run while they read it. \
    Here the model reads them as text.";

/// The skills of one window, and what the person does about them there.
pub(super) struct Skills {
    view: SkillsView,
    /// The app's own commands that do something now. They come first.
    commands: Vec<Command>,
    answers: Answers,
    /// The text of the message box as the list knows it.
    heard: SharedString,
    list: Option<List>,
    /// Whether a list opens for what stands in the box. It does not once
    /// the person picked a name or closed the list, until they type on.
    lists: bool,
    asked: Option<Asked>,
}

/// The skills whose name is being typed.
struct List {
    fits: Vec<Fit>,
    chosen: usize,
}

/// A skill as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Fit {
    /// What to type to start it.
    call: String,
    purpose: String,
    /// Whose it is, and whether the person is asked before it is used.
    whose: &'static str,
}

impl From<OfferedSkill<'_>> for Fit {
    fn from(offered: OfferedSkill<'_>) -> Self {
        Self {
            whose: whose(&offered),
            purpose: format::skill_purpose(offered.skill),
            call: offered.call,
        }
    }
}

impl From<&Command> for Fit {
    fn from(command: &Command) -> Self {
        Self {
            call: format!("/{}", command.name),
            purpose: command.does.to_owned(),
            whose: "command",
        }
    }
}

/// The commands and the skills whose name may stand in the box as `text`.
fn fits(commands: &[Command], read: Option<&SkillRegistry>, text: &str) -> Vec<Fit> {
    let named = commands.iter().map(Fit::from);
    let named = named.filter(|fit| text.starts_with('/') && fit.call.starts_with(text));
    let offered = read.map_or_else(Vec::new, |read| read.offered(text, is_command));
    named.chain(offered.into_iter().map(Fit::from)).collect()
}

/// The project's skill the window asks about.
struct Asked {
    name: Arc<str>,
    shown: FileShown,
    since: Instant,
    /// How far the skill's text was read.
    read: ScrollHandle,
    /// Whether the message in the box goes once the skill may be used.
    sends: bool,
    /// What the person said, until that is kept.
    said: Option<Answer>,
}

/// What a kept answer means for the message in the box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Then {
    /// It starts the skill this is the name of, and goes now if it still
    /// does.
    Send(Arc<str>),
    /// It stays, for the skill of this name is left out.
    Keep(Arc<str>),
}

impl Skills {
    pub(super) fn new(view: SkillsView, answers: Answers) -> Self {
        Self {
            view,
            commands: Vec::new(),
            answers,
            heard: SharedString::default(),
            list: None,
            lists: false,
            asked: None,
        }
    }

    pub(super) const fn view(&self) -> &SkillsView {
        &self.view
    }

    /// The app's own commands are these now.
    pub(super) fn beside_commands(&mut self, commands: Vec<Command>) {
        if self.commands != commands {
            self.commands = commands;
            self.list_anew();
        }
    }

    /// The text of the box may have changed. Whether the list did. With the
    /// first letter of a name the folders are looked at again, and what is
    /// found there comes with [`show`](Self::show).
    pub(super) fn follow(&mut self, text: &SharedString) -> bool {
        if *text == self.heard {
            return false;
        }
        if text.starts_with('/') && !self.heard.starts_with('/') {
            self.look();
        }
        self.heard = text.clone();
        self.lists = true;
        let was_open = self.list.is_some();
        let fits = fits(&self.commands, self.view.read.as_deref(), text);
        self.list = (!fits.is_empty()).then_some(List { fits, chosen: 0 });
        was_open || self.list.is_some()
    }

    /// The person is about to see which skills there are.
    pub(super) fn look(&self) {
        self.answers.look();
    }

    /// Has the list say what there is now. The chosen name stays chosen
    /// where it is still there.
    fn list_anew(&mut self) {
        if !self.lists {
            return;
        }
        let fits = fits(&self.commands, self.view.read.as_deref(), &self.heard);
        let was = self.list.take();
        let chosen = was
            .and_then(|list| list.fits.into_iter().nth(list.chosen))
            .and_then(|was| fits.iter().position(|fit| fit.call == was.call))
            .unwrap_or_default();
        self.list = (!fits.is_empty()).then_some(List { fits, chosen });
    }

    /// Takes the list away until the person types on.
    fn unlist(&mut self) -> Option<List> {
        self.lists = false;
        self.list.take()
    }

    /// A text was put in the box whole. It opens no list.
    pub(super) fn put_there(&mut self, text: &SharedString) {
        self.heard = text.clone();
        self.unlist();
    }

    /// Chooses the next skill that `way`. Whether there is a list.
    pub(super) fn step(&mut self, way: Way) -> bool {
        let Some(list) = &mut self.list else {
            return false;
        };
        let count = list.fits.len();
        list.chosen = match way {
            Way::Up => (list.chosen + count - 1) % count,
            Way::Down => (list.chosen + 1) % count,
        };
        true
    }

    /// What the box holds once the skill at `place` of the list, or the
    /// chosen one, is picked. `None` where no list is open, and where the
    /// chosen name stands there already and the key `sends` the message.
    pub(super) fn pick(&mut self, place: Option<usize>, sends: bool) -> Option<String> {
        let list = self.unlist()?;
        let fit = list.fits.get(place.unwrap_or(list.chosen))?;
        // With room behind it for what they say to it.
        (!sends || fit.call != *self.heard).then(|| format!("{} ", fit.call))
    }

    /// Whether the list is open.
    pub(super) const fn lists(&self) -> bool {
        self.list.is_some()
    }

    /// The person closed the list. Whether it was open.
    pub(super) fn close(&mut self) -> bool {
        self.unlist().is_some()
    }

    /// Asks about the project's skill that `typed` starts, where the person
    /// has not said yes to it. Whether that is so: the message has to stay
    /// then.
    pub(super) fn asks_first(&mut self, typed: &str) -> bool {
        let read = self.view.read.clone();
        let Some(Starts::Asks(theirs)) = read
            .as_deref()
            .and_then(|read| read.starts(typed, is_command))
        else {
            return false;
        };
        self.ask(theirs, true);
        true
    }

    /// Asks once more about a skill the person left out.
    pub(super) fn ask_again(&mut self, shown: &FileShown) {
        let read = self.view.read.clone();
        let mut theirs = read.iter().flat_map(|read| read.of_project());
        if let Some(theirs) = theirs.find(|theirs| theirs.shown == *shown) {
            self.ask(theirs, false);
        }
    }

    fn ask(&mut self, theirs: &ProjectSkill, sends: bool) {
        self.unlist();
        match &mut self.asked {
            Some(asked) if asked.shown == theirs.shown => asked.sends |= sends,
            asked => {
                *asked = Some(Asked {
                    name: Arc::from(theirs.skill.name()),
                    shown: theirs.shown.clone(),
                    since: Instant::now(),
                    read: ScrollHandle::new(),
                    sends,
                    said: None,
                });
            }
        }
    }

    /// The person answered the card.
    pub(super) fn answer(&mut self, answer: Answer) {
        if let Some(asked) = &mut self.asked {
            asked.said = Some(answer);
            self.answers.send(asked.shown.clone(), answer);
        }
    }

    /// The person changed what they said about a skill on the settings page.
    pub(super) fn leave_out(&self, shown: FileShown) {
        self.answers.send(shown, Answer::LeaveOut);
    }

    /// The person decides later. Whether the card was there.
    pub(super) fn put_off(&mut self) -> bool {
        self.asked.take().is_some()
    }

    /// Whether the card is there.
    pub(super) const fn asks(&self) -> bool {
        self.asked.is_some()
    }

    /// The file the card shows, while it is there.
    pub(super) fn asks_about(&self) -> Option<&FileShown> {
        self.asked.as_ref().map(|asked| &asked.shown)
    }

    /// How far the text on the card was read, while it is there.
    pub(super) fn read_to(&self) -> Option<&ScrollHandle> {
        self.asked.as_ref().map(|asked| &asked.read)
    }

    /// The skills changed. Gives what that means for the message in the box,
    /// where the card was about it.
    pub(super) fn show(&mut self, view: SkillsView) -> Option<Then> {
        self.view = view;
        self.list_anew();
        let asked = self.asked.as_mut()?;
        let Some(said) = asked.said else {
            if self.view.theirs(&asked.shown).is_none() {
                self.ask_about_what_is_there_now();
            }
            return None;
        };
        match self.view.became(&asked.shown, said) {
            Became::Waits => None,
            Became::NotKept => {
                asked.said = None;
                None
            }
            Became::Gone => {
                self.ask_about_what_is_there_now();
                None
            }
            Became::Kept => {
                let asked = self.asked.take().filter(|asked| asked.sends)?;
                Some(match said {
                    Answer::Use => Then::Send(asked.name),
                    Answer::LeaveOut => Then::Keep(asked.name),
                })
            }
        }
    }

    /// The file the card shows is not there as it was. Shows the skill of
    /// that name as it is now, or closes the card.
    fn ask_about_what_is_there_now(&mut self) {
        let Some(asked) = self.asked.take() else {
            return;
        };
        let read = self.view.read.clone();
        let mut waiting = read.iter().flat_map(|read| read.waiting());
        if let Some(theirs) = waiting.find(|theirs| theirs.skill.name() == &*asked.name) {
            self.ask(theirs, asked.sends);
        }
    }

    /// Whether `typed` starts the skill `name`.
    pub(super) fn starts(&self, typed: &str, name: &str) -> bool {
        let read = self.view.read.as_deref();
        matches!(
            read.and_then(|read| read.starts(typed, is_command)),
            Some(Starts::Skill(started)) if &*started.name == name
        )
    }

    /// The list, right above the message box and over what is there.
    pub(super) fn list(&self, palette: Palette, cx: &Context<ChatWindow>) -> Option<AnyElement> {
        let List { fits, chosen } = self.list.as_ref()?;
        let shows = seen(*chosen, fits.len());
        let first = shows.start;
        let rows = fits.get(shows)?.iter().enumerate().map(|(at, fit)| {
            let place = first + at;
            row(fit, place, place == *chosen, palette, cx)
        });
        let foot = if fits.len() > LISTED {
            format!("{} names fit · {KEYS}", fits.len())
        } else {
            KEYS.to_owned()
        };
        let list = v_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom(relative(1.0))
            .mb(space::S2)
            .p(space::S3)
            .gap(space::S2)
            .occlude()
            .rounded(size::RADIUS)
            .bg(palette.surf)
            .border_1()
            .border_color(palette.bar)
            .child(
                v_flex()
                    .id("skills")
                    .role(Role::ListBox)
                    .aria_label("Commands and skills")
                    .children(rows),
            )
            .child(small(foot, palette).px(space::S3));
        Some(deferred(list).into_any_element())
    }

    /// The card about the skill the window asks about. The keyboard reaches
    /// its first answer by `focus`.
    pub(super) fn card(
        &self,
        focus: &FocusHandle,
        home: Option<&Path>,
        palette: Palette,
        cx: &Context<ChatWindow>,
    ) -> Option<Div> {
        let asked = self.asked.as_ref()?;
        let theirs = self.view.theirs(&asked.shown)?;
        let ready =
            asked.since.elapsed() >= OPENS_AFTER && asked.said.is_none() && !self.view.keeping;
        let answers = [
            ("skill-use", "Use in this project", Answer::Use, Some(focus)),
            ("skill-leave", "Leave out", Answer::LeaveOut, None),
        ];
        let buttons = answers.map(|(id, text, answer, focus)| {
            Button::new(id)
                .label(text)
                .outline()
                .small()
                .disabled(!ready)
                .when_some(focus, |button, focus| button.track_focus(focus))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.answer_about_skill(answer, window, cx);
                }))
        });
        let commands = theirs.skill.has_commands().then_some(HAS_COMMANDS);
        Some(
            v_flex()
                // On a low window the file's text gives way, never the
                // buttons.
                .min_h_0()
                .mx(space::S7)
                .mb(space::S3)
                .p(space::S4)
                .gap(space::S3)
                .rounded(size::RADIUS)
                .bg(palette.surf)
                .border_1()
                .border_color(palette.warn)
                .child(
                    div()
                        .flex_none()
                        .typeset(Type::UI_STRONG)
                        .child(question(&asked.name, theirs.standing)),
                )
                .child(
                    div()
                        .flex_none()
                        .typeset(Type::META)
                        .child(SharedString::from(place(&theirs.shown, home))),
                )
                .child(label(length(&theirs.text), palette).flex_none())
                .child(scrolls::within(
                    div().min_h(size::READING_LEAST).max_h(size::READING),
                    &asked.read,
                    div().id("skill-text").child(block(
                        format!("skill-{}", theirs.shown.content_hash),
                        &make_safe(&theirs.text),
                    )),
                ))
                .children(commands.map(|says| small(says, palette).flex_none()))
                .child(
                    h_flex()
                        .flex_none()
                        .flex_wrap()
                        .gap(space::S3)
                        .children(buttons)
                        .child(
                            Button::new("skill-later")
                                .label("Not now")
                                .ghost()
                                .small()
                                .disabled(asked.said.is_some())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.put_off_skill(window, cx);
                                })),
                        ),
                )
                .children(self.view.trouble.as_ref().map(|trouble| {
                    small(shown::one_line(trouble, WHY_MAX), palette)
                        .flex_none()
                        .text_color(palette.bad)
                }))
                .child(small(CONSEQUENCE, palette).flex_none()),
        )
    }
}

fn small(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(palette.mute)
        .child(text.into())
}

/// Which of `count` names the list shows, so that the chosen one is among
/// them.
fn seen(chosen: usize, count: usize) -> Range<usize> {
    let first = (chosen + 1).saturating_sub(LISTED);
    first..count.min(first + LISTED)
}

/// Whose a skill is, and whether the person is asked before it is used.
fn whose(offered: &OfferedSkill<'_>) -> &'static str {
    match offered.source {
        SkillSource::Project if offered.asks_first() => "project, asks first",
        SkillSource::Project => "project",
        SkillSource::Personal => "yours",
        _ => "setup",
    }
}

fn row(
    fit: &Fit,
    place: usize,
    chosen: bool,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> impl IntoElement {
    let name = shown::name(&fit.call);
    let Fit { purpose, whose, .. } = fit;
    h_flex()
        .id(("skill", place))
        .role(Role::ListBoxOption)
        .aria_label(format!("{name}, {whose}: {purpose}"))
        .aria_selected(chosen)
        .min_w_0()
        .gap(space::S4)
        .px(space::S3)
        .py(space::S1)
        .rounded(size::RADIUS)
        .cursor_pointer()
        .when(chosen, |row| row.bg(palette.wash(palette.ink)))
        .hover(|row| row.bg(palette.wash(palette.ink)))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.pick_skill(Some(place), false, window, cx);
        }))
        .child(
            div()
                .flex_none()
                .typeset(Type::META)
                .text_color(palette.ink)
                .child(name),
        )
        .child(
            small(purpose.clone(), palette)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(small(*whose, palette).flex_none())
}

/// What the person is asked about a skill that stands as `standing` says.
fn question(name: &str, standing: Standing) -> String {
    let name = shown::name(name);
    match standing {
        Standing::Changed { was: Answer::Use } => {
            format!(
                "This project's skill {name} has changed since you said yes. Use it as it is now?"
            )
        }
        Standing::Changed {
            was: Answer::LeaveOut,
        } => format!("This project's skill {name} has changed since you left it out. Use it now?"),
        Standing::Answered(Answer::LeaveOut) => {
            format!("You left out this project's skill {name}. Use it now?")
        }
        Standing::Unread => {
            format!("What you said about this project's skill {name} could not be read. Use it?")
        }
        _ => format!("This project comes with the skill {name}. Use it?"),
    }
}

/// Where a skill stands, on the settings page.
const fn standing(source: SkillSource, standing: Option<Standing>) -> &'static str {
    match (source, standing) {
        (_, Some(Standing::Answered(Answer::Use))) => {
            "From this project. In use: you said yes to it as it is."
        }
        (_, Some(Standing::Answered(Answer::LeaveOut))) => {
            "From this project. Left out, as you said."
        }
        (_, Some(Standing::Changed { .. })) => {
            "From this project. Not in use: it has changed since you answered. You are asked \
             when you start it."
        }
        (_, Some(_)) => "From this project. Not in use. You are asked when you start it.",
        (SkillSource::Personal, None) => "Your own. It is there in every folder.",
        (_, None) => "Named by the setup file.",
    }
}

/// What stands under a message that started a skill: its name, how long it
/// is, and a way to read what the model was given.
pub(super) fn beside(
    skill: Option<&Arc<StartedSkill>>,
    key: CallKey,
    turn: usize,
    tooling: &Tooling,
    palette: Palette,
) -> Option<Div> {
    let skill = skill?;
    let name = shown::name(&skill.name);
    let open = tooling.opened.contains(&key);
    let does = if open { "Hide" } else { "Show" };
    let window = tooling.window.clone();
    let pressed = key.clone();
    let button = Button::new(SharedString::from(format!("{key}-show")))
        .label(does)
        .accessibility_label(format!("{does} what the skill {name} says: turn {turn}"))
        .outline()
        .small()
        .on_click(move |_, _, cx| {
            // Fails only when the window has closed.
            let _ = window.update(cx, |this, cx| this.toggle(pressed.clone(), Some(turn), cx));
        });
    let text = open.then(|| {
        scrolls::short(
            SharedString::from(format!("{key}-box")),
            size::READING,
            block(key, &make_safe(&skill.text)),
        )
    });
    Some(
        v_flex()
            .pl(size::INDENT)
            .gap(space::S3)
            .child(
                h_flex()
                    .gap(space::S4)
                    .child(small(line(&name, &skill.text), palette).min_w_0())
                    .child(div().flex_none().child(button)),
            )
            .children(text),
    )
}

fn line(name: &str, text: &str) -> String {
    match text.lines().count() {
        1 => format!("Skill {name} · 1 line"),
        lines => format!("Skill {name} · {lines} lines"),
    }
}

/// The skills on the settings page: what each is for, where it is from and
/// a way to change what the person said about one of the project's.
pub(super) fn section(
    view: &SkillsView,
    home: Option<&Path>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Div {
    let read = view.read.as_deref();
    let there = read.map_or_else(Vec::new, |read| read.all(is_command));
    let passed_over = read.map_or_else(Vec::new, |read| read.skipped().iter().collect());
    v_flex()
        .gap(space::S4)
        .child(label("SKILLS", palette))
        .children(there.iter().enumerate().map(|(at, offered)| {
            let skill = offered.skill;
            let said = offered.project.map(|theirs| theirs.standing);
            h_flex()
                .justify_between()
                .items_start()
                .gap(space::S4)
                .child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .typeset(Type::META)
                                .child(SharedString::from(shown::name(skill.name()))),
                        )
                        .child(small(format::skill_purpose(skill), palette))
                        .child(small(format::folder(&skill.info.path, home), palette))
                        .child(small(standing(offered.source, said), palette))
                        .children(skill.has_commands().then(|| small(HAS_COMMANDS, palette))),
                )
                .children(change(at, offered, cx).map(|button| {
                    div()
                        .flex_none()
                        .child(button.outline().small().disabled(view.keeping))
                }))
        }))
        .children(passed_over.into_iter().map(|skill| {
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .typeset(Type::META)
                        .child(SharedString::from(format::folder(&skill.path, home))),
                )
                .child(small(not_used(skill), palette).text_color(palette.warn))
        }))
        .children(view.trouble.as_ref().map(|trouble| {
            small(shown::one_line(trouble, WHY_MAX), palette).text_color(palette.bad)
        }))
}

/// Why a file that is there is not one of the skills.
fn not_used(skill: &SkippedSkill) -> String {
    format!(
        "Not used: {}.",
        shown::one_line(&skill.error.to_string(), WHY_MAX)
    )
}

/// The button of a project's skill on the settings page.
fn change(at: usize, offered: &OfferedSkill<'_>, cx: &Context<ChatWindow>) -> Option<Button> {
    let shown = offered.project?.shown.clone();
    let name = shown::name(offered.skill.name());
    Some(if offered.asks_first() {
        Button::new(("skill-again", at))
            .label("Look at it")
            .accessibility_label(format!("Look at the skill {name}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.ask_again_about_skill(&shown, window, cx);
            }))
    } else {
        Button::new(("skill-stop", at))
            .label("Leave out")
            .accessibility_label(format!("Leave out the skill {name}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.leave_out_skill(shown.clone(), cx);
            }))
    })
}

/// What stands before an answer when the skills changed before its question:
/// the same names the model was told. One of the project that only waits for
/// a new yes is not called gone.
#[must_use]
pub fn changed(told: &SkillsTold) -> String {
    // The model was told that these are gone, but the person can have them
    // back.
    let waits = &told.to_agree_again;
    let gone: Vec<String> = told
        .gone
        .iter()
        .filter(|name| !waits.contains(name))
        .cloned()
        .collect();
    let named = [
        ("New", &told.added),
        ("Changed", &told.changed),
        ("Gone", &gone),
    ];
    let mut parts: Vec<String> = named
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(what, names)| {
            let names: Vec<String> = names.iter().map(|name| shown::name(name)).collect();
            format!("{what}: {}.", names.join(", "))
        })
        .collect();
    parts.extend(waits.iter().map(|name| {
        let name = shown::name(name);
        format!("Changed and waiting for your yes: {name}. Type /{name} to look at it.")
    }));
    match told.not_shown {
        0 => {}
        1 => parts.push("1 more change did not fit.".to_owned()),
        more => parts.push(format!("{more} more changes did not fit.")),
    }
    let what: String = parts.iter().map(|part| format!(" {part}")).collect();
    format!("The skills changed.{what} The model was told.")
}

/// The line before an answer about the skills that changed.
pub(super) fn line_before(told: Option<&SkillsTold>, palette: Palette) -> Option<Div> {
    let says = changed(told?);
    Some(
        div()
            .pl(size::INDENT)
            .typeset(Type::SMALL)
            .text_color(palette.mute)
            .child(says),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_first::{self, Guard};
    use crate::skills::tests::read;

    fn skills(names: &[&str]) -> Skills {
        let view = SkillsView {
            read: Some(Arc::new(read(names))),
            ..SkillsView::default()
        };
        Skills::new(view, Answers::to_nobody())
    }

    #[test]
    fn what_changed_is_said_by_name_and_only_what_there_is() {
        let says = |text: &str| changed(&SkillsTold::read(text));

        assert_eq!(
            says("- changed: `deploy`\n- new: `review` (Reads a change)\n- new: `notes`"),
            "The skills changed. New: review, notes. Changed: deploy. The model was told."
        );
        assert_eq!(
            says("- gone: `old`\n(2 more not shown here. list_skills has the rest.)"),
            "The skills changed. Gone: old. 2 more changes did not fit. The model was told."
        );
        // One that only waits for the person is not gone for them.
        let mut told = SkillsTold::read("- gone: `old`\n- gone: `deploy`");
        told.to_agree_again = vec!["deploy".to_owned()];
        assert_eq!(
            changed(&told),
            "The skills changed. Gone: old. Changed and waiting for your yes: deploy. Type \
             /deploy to look at it. The model was told."
        );
        // A name comes from a file and stays on its line.
        assert!(!says("- new: `a\u{202e}b`").contains('\u{202e}'));
    }

    #[test]
    fn a_name_is_picked_from_the_ones_that_fit() {
        let mut skills = skills(&["deploy", "release-notes", "review"]);
        assert!(!skills.step(Way::Down));
        assert!(skills.follow(&"/re".into()));
        assert!(skills.step(Way::Down));
        assert_eq!(skills.pick(None, true).as_deref(), Some("/review "));
        // Picking closed it, and another cursor place opens nothing.
        assert!(!skills.follow(&"/re".into()));
        assert_eq!(skills.pick(None, true), None);

        assert!(skills.follow(&"/skill:re".into()));
        assert!(skills.step(Way::Up));
        assert_eq!(skills.pick(None, false).as_deref(), Some("/skill:review "));
        assert!(skills.follow(&"/".into()));
        assert_eq!(
            skills.pick(Some(1), false).as_deref(),
            Some("/release-notes ")
        );
    }

    #[test]
    fn the_apps_own_commands_come_before_the_skills() {
        let mut skills = skills(&["planning", "plan"]);
        skills.beside_commands(plan_first::commands(Some(Guard::Nothing), true));
        assert!(skills.follow(&"/pl".into()));
        assert_eq!(skills.pick(None, true).as_deref(), Some("/plan "));
        // A skill of the same name is still there, by its longer one.
        assert!(skills.follow(&"/plan".into()));
        assert_eq!(skills.pick(Some(1), false).as_deref(), Some("/skill:plan "));
        assert!(skills.follow(&"/go".into()));
        assert_eq!(skills.pick(None, true), None);

        // There is nothing to agree to any more, and the list says so.
        assert!(skills.follow(&"/g".into()));
        skills.beside_commands(plan_first::commands(Some(Guard::Nothing), false));
        assert!(!skills.close());
    }

    #[test]
    fn enter_behind_a_whole_name_sends_the_message() {
        let mut skills = skills(&["review"]);
        assert!(skills.follow(&"/review".into()));
        assert_eq!(skills.pick(None, true), None);
        assert!(skills.follow(&"/revie".into()));
        assert!(skills.follow(&"/review".into()));
        assert_eq!(skills.pick(None, false).as_deref(), Some("/review "));
    }

    #[test]
    fn the_list_closes_with_the_name_and_on_the_persons_word() {
        let mut skills = skills(&["review"]);
        assert!(skills.follow(&"/re".into()));
        assert!(skills.follow(&"/re view".into()));
        assert!(!skills.close());
        assert!(skills.follow(&"/re".into()));
        assert!(skills.close());
        skills.put_there(&"/rev".into());
        assert!(!skills.follow(&"/rev".into()));
        assert!(!skills.close());
    }

    #[test]
    fn a_list_that_is_open_takes_in_what_a_look_found() {
        let found = |names: &[&str]| SkillsView {
            read: Some(Arc::new(read(names))),
            ..SkillsView::default()
        };
        let mut skills = skills(&[]);
        assert!(!skills.follow(&"/re".into()));
        assert_eq!(skills.show(found(&["release-notes", "review"])), None);
        assert!(skills.step(Way::Down));

        // The name the person chose stays chosen.
        skills.show(found(&["recipe", "release-notes", "review"]));
        assert_eq!(skills.pick(None, true).as_deref(), Some("/review "));

        // One they are done with does not come back by itself.
        skills.show(found(&["review"]));
        assert!(!skills.close());
        assert!(skills.follow(&"/rev".into()));
        assert!(skills.close());
        skills.show(found(&["review", "revise"]));
        assert!(!skills.close());
    }

    #[test]
    fn the_chosen_name_is_always_among_the_ones_shown() {
        assert_eq!(seen(0, 3), 0..3);
        assert_eq!(seen(7, 20), 0..8);
        assert_eq!(seen(8, 20), 1..9);
        assert_eq!(seen(19, 20), 12..20);
    }

    #[test]
    fn a_question_says_what_the_person_said_before() {
        let was = |was| question("review", Standing::Changed { was });
        assert!(was(Answer::Use).contains("since you said yes"));
        assert!(was(Answer::LeaveOut).contains("since you left it out"));
        assert!(question("review", Standing::New).contains("the skill review"));
        let odd = question("re\u{202e}view\nUse it", Standing::New);
        assert!(!odd.contains('\u{202e}') && !odd.contains('\n'), "{odd:?}");
    }

    #[test]
    fn a_skill_the_person_has_not_said_yes_to_is_never_said_to_be_in_use() {
        let theirs = |stands| standing(SkillSource::Project, Some(stands));
        assert!(theirs(Standing::Answered(Answer::Use)).contains("In use"));
        for stands in [
            Standing::New,
            Standing::Unread,
            Standing::Changed { was: Answer::Use },
            Standing::Answered(Answer::LeaveOut),
        ] {
            assert!(!theirs(stands).contains("In use"), "{stands:?}");
        }
    }

    #[test]
    fn the_line_under_a_message_counts_what_the_skill_says() {
        assert_eq!(line("review", "one"), "Skill review · 1 line");
        assert_eq!(line("review", "one\ntwo\n"), "Skill review · 2 lines");
    }
}
