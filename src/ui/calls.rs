//! How a tool call is drawn.
//!
//! A call is one short line in the answer, at the place the model made it:
//! how it stands, the tool, what it was asked to do and what came of it.
//! Clicking the line opens everything the call was given and everything it
//! returned, and clicking again closes it.
//!
//! A call that waits for a yes is open and stays open. It shows what will
//! run, where, and what the sandbox really keeps in, above the answers the
//! `acton-ai` command also offers. A long command or change shows its
//! start and its end with a count of what is between, and all of it on a
//! click. A call too long to show in full cannot be allowed from here.
//!
//! Two kinds of text meet here and are never mixed. The window's own words
//! are set in the window's type, outside any box. What the model wrote, and
//! what a tool returned, is drawn only as a single line next to the tool's
//! name, or inside a bordered box as a code block or a line of a change. So
//! a command that contains the words "Allowed by you" is still plainly a
//! command.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use acton_ai::approval::{
    Change, ChangeKind, ChangePart, ChangeRow, Extent, Limits, SETTINGS_TOOL, call_parts,
    make_safe, outcome,
};
use acton_ai::tools::present_plan::{self, PRESENT_PLAN_TOOL};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Div, FocusHandle, SharedString, div};
use serde_json::Value;

use super::back::Returns;
use super::came::{self, Seen};
use super::format::{self, EachTime};
use super::pictures::Albums;
use super::plan;
use super::press::{Press, Presses};
use super::reason::{self, About, Asked, Reasons};
use super::remedy::Fix;
use super::remembered;
use super::transcript::mark;
use crate::chat::{Answer, ApprovalId, Consent, EntryId, Progress, Said, ToolCall};
use crate::plan_first::Guard;
use crate::servers::{self, Server};
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::{self, shown};

/// Names one call in the window: the answer it belongs to and its place in
/// it. It is the same while the answer arrives and after it has ended, so a
/// row the person opened stays open.
pub type CallKey = SharedString;

/// The key of the call at `index` of an answer.
pub fn key(answer: &EntryId, index: usize) -> CallKey {
    format!("{answer}-call-{index}").into()
}

/// The key of the call at `index` among those the person was asked about
/// for the agents of an answer.
pub fn agents_key(answer: &EntryId, index: usize) -> CallKey {
    format!("{answer}-agent-{index}").into()
}

/// The key of the skill a message started: the question of `row`, or what
/// was said at the place `said` of the answer `row`.
pub fn skill_key(row: &EntryId, said: Option<usize>) -> CallKey {
    let place = said.map_or_else(String::new, |said| format!("-said-{said}"));
    format!("{row}{place}-skill").into()
}

/// The key of a question that belongs to no answer.
pub fn alone_key(approval: &ApprovalId) -> CallKey {
    format!("{approval}-alone").into()
}

/// Names what a call returned, which is opened in full apart from what the
/// call was given.
fn result_key(call: &CallKey) -> CallKey {
    format!("{call}-result").into()
}

/// What the transcript needs from the window to draw calls: which ones are
/// open, where the tools run, and the window itself to tell about a click.
#[derive(Clone)]
pub struct Tooling {
    /// The calls the person opened.
    pub opened: Rc<HashSet<CallKey>>,
    /// What the person asked to see all of, however long: a call by its
    /// key, its result by [`result_key`], and a proposal by its id.
    pub whole: Rc<HashSet<CallKey>>,
    /// Where a call to a built-in tool runs, in the window's words: the
    /// folder, and what the sandbox keeps in.
    pub place: SharedString,
    /// Which other chats work there now, in the window's words, if any do.
    pub others: Option<SharedString>,
    /// The MCP servers whose tools the model has. Neither the folder nor
    /// the sandbox holds a call to one of those.
    pub servers: Arc<[Server]>,
    /// What the chat is held to beside its approvals.
    pub guard: Guard,
    /// Whether the person is asked about every shell command, whatever the
    /// chat is held to.
    pub each_command: bool,
    /// What the person is writing to go with a no.
    pub reasons: Rc<Reasons>,
    /// The question the keyboard is taken to, and what takes it there: the
    /// first of its answers.
    pub first_asked: Option<(Asked, FocusHandle)>,
    /// Whether the chat is of a task that an agent was given. It is closed
    /// with the task, and Esc leads back to the project.
    pub of_a_task: bool,
    /// Whether there is anything to show of what the last turn sent.
    pub sent: bool,
    /// Whether the answers in this chat can be checked.
    pub checks: bool,
    /// What there is to say about the records of the turns.
    pub records: Option<SharedString>,
    /// The pictures of the answers that name any.
    pub albums: Albums,
    /// Whether the last turn failed before anything was sent.
    pub sent_nothing: bool,
    /// What the window can do about the last turn, where it failed.
    pub fixes: Rc<[Fix]>,
    /// What going back shows. `None` in a chat whose files have no copies.
    pub returns: Option<Returns>,
    /// Who does what a button is pressed for.
    pub(super) presses: Presses,
}

impl Tooling {
    /// Has `button`, the first answer to `asked`, take the keyboard when the
    /// person goes to the question by key.
    pub(super) fn reached_by_key(&self, button: Button, asked: &Asked) -> Button {
        match &self.first_asked {
            Some((first, focus)) if first == asked => button.track_focus(focus),
            _ => button,
        }
    }
}

/// How a call stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It waits for the person.
    Asking,
    /// It is running.
    Running,
    /// It ran and returned a value.
    Succeeded,
    /// It ran and failed, or the engine refused it.
    Failed,
    /// The person said no, wanted a plan first, or never answered.
    DidNotRun,
    /// The turn ended before anything was heard of it.
    Unknown,
}

/// How a call stands, from who allowed it and how far it came.
#[must_use]
pub const fn standing(tool: &ToolCall) -> Standing {
    match (&tool.consent, &tool.progress) {
        (
            Consent::Declined { .. }
            | Consent::DeclinedAlready
            | Consent::WaitsForPlan
            | Consent::Unanswered,
            _,
        ) => Standing::DidNotRun,
        (Consent::Asking { .. }, Progress::Running) => Standing::Asking,
        (_, Progress::Running) => Standing::Running,
        (_, Progress::Finished { success: true, .. }) => Standing::Succeeded,
        (_, Progress::Finished { success: false, .. }) => Standing::Failed,
        (_, Progress::Unfinished | Progress::CutOff) => Standing::Unknown,
    }
}

/// How a call stands, as its line is marked. A command that ended with an
/// error and a page that was refused count as failed, although the tool
/// itself worked.
fn marked(tool: &ToolCall) -> Standing {
    let standing = standing(tool);
    match &tool.progress {
        Progress::Finished {
            success,
            summary,
            output,
        } if standing == Standing::Succeeded
            && outcome(&tool.arguments, *success, summary, output.as_deref()).failed() =>
        {
            Standing::Failed
        }
        _ => standing,
    }
}

/// The longest a call's line says how a plan begins.
const HEADLINE_MAX: usize = 200;

/// The longest a call's line says what came of it.
const SUMMARY_MAX: usize = 72;

/// What came of a call, at the end of its line: who allowed it, and how it
/// went.
#[must_use]
pub fn note(tool: &ToolCall) -> String {
    let allowed = match &tool.consent {
        Consent::Asking { .. } => return "needs your OK".to_owned(),
        Consent::Declined { words: Some(words) } => {
            return format!("declined by you: {}", shown::one_line(words, SUMMARY_MAX));
        }
        Consent::Declined { words: None } => return "declined by you · did not run".to_owned(),
        Consent::DeclinedAlready => return "already declined by you · did not run".to_owned(),
        Consent::WaitsForPlan => return "waits for the plan · did not run".to_owned(),
        Consent::Unanswered if tool.progress == Progress::CutOff => {
            return "not answered yet · most likely did not run".to_owned();
        }
        Consent::Unanswered => return "not answered · did not run".to_owned(),
        Consent::NotAsked => None,
        Consent::Allowed => Some("allowed by you"),
        Consent::AlwaysAllowed => Some("always allowed"),
    };
    let came = match &tool.progress {
        Progress::Running => "running".to_owned(),
        // What came of it is the agent's to know.
        Progress::Unfinished if tool.agent.is_some() => {
            return allowed.unwrap_or("allowed").to_owned();
        }
        Progress::Unfinished => "the turn ended first".to_owned(),
        Progress::CutOff => "may have partly run".to_owned(),
        Progress::Finished {
            success,
            summary,
            output,
        } if *tool.name == *PRESENT_PLAN_TOOL && *success => {
            return allowed.map_or("shown", |_| "you agreed").to_owned();
        }
        Progress::Finished { success: true, .. } if plan::steps_of(tool).is_some() => {
            "written down".to_owned()
        }
        Progress::Finished {
            success,
            summary,
            output,
        } => settings_note(tool, output.as_deref()).map_or_else(
            || {
                let ended = outcome(&tool.arguments, *success, summary, output.as_deref());
                came::brief(&ended, SUMMARY_MAX)
            },
            str::to_owned,
        ),
    };
    allowed.map_or_else(|| came.clone(), |allowed| format!("{allowed} · {came}"))
}

/// What came of a proposal to change a setting, in the window's words.
/// `None` for every other call, and for one that only read the settings.
fn settings_note(tool: &ToolCall, output: Option<&Value>) -> Option<&'static str> {
    let asked = &*tool.name == SETTINGS_TOOL && tool.arguments.get("propose").is_some();
    let changed = output?.get("changed")?.as_bool()?;
    asked.then_some(if changed { "changed" } else { "not changed" })
}

/// A call, as a screen reader names it.
fn spoken(tool: &str) -> String {
    if tool == PRESENT_PLAN_TOOL {
        "the plan".to_owned()
    } else {
        format!("the {} call", shown::name(tool))
    }
}

/// What a call was asked to do, for its line. A proposal to change a
/// setting names the setting and the value, and a plan says how it begins.
#[must_use]
pub fn headline(tool: &ToolCall) -> String {
    if let Some(plan) = present_plan::plan_in(&tool.name, &tool.arguments) {
        return shown::one_line(present_plan::first_line(plan), HEADLINE_MAX);
    }
    if let Some(steps) = plan::steps_of(tool) {
        return shown::one_line(&plan::how_far(&steps), HEADLINE_MAX);
    }
    let proposed = (&*tool.name == SETTINGS_TOOL)
        .then(|| tool.arguments.get("propose"))
        .flatten()
        .and_then(|proposed| {
            let setting = proposed.get("setting")?.as_str()?;
            let value = match proposed.get("value")? {
                Value::String(text) => shown::name(text),
                other => shown::name(&other.to_string()),
            };
            Some(format!("{} to {value}", shown::name(setting)))
        });
    proposed.unwrap_or_else(|| came::headline(&tool.arguments))
}

/// How many lines a call may have before its first one can be out of sight
/// when its answers are not.
const SHORT_CALL: usize = 8;

/// About how many characters of a call fit on one line of a narrow window.
const LINE_OF_A_CALL: usize = 60;

/// Whether what a call was given takes so many lines that the question
/// under it has to say again what it is about.
fn is_long(arguments: &Value) -> bool {
    fn lines(value: &Value) -> usize {
        match value {
            Value::String(text) => text
                .lines()
                .map(|line| line.chars().count().div_ceil(LINE_OF_A_CALL).max(1))
                .sum(),
            Value::Array(values) => values.iter().map(lines).sum(),
            Value::Object(fields) => fields.values().map(lines).sum(),
            Value::Null | Value::Bool(_) | Value::Number(_) => 1,
        }
    }
    lines(arguments) > SHORT_CALL
}

/// One part of an answer, in the order it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part<'a> {
    /// Text the model wrote.
    Text(&'a str),
    /// The call at this place in the answer's list of calls.
    Call(usize),
    /// The call at this place among those the person was asked about for an
    /// agent.
    ForAgent(usize),
    /// What the person said meanwhile, by its place in the answer's list.
    Said(usize),
}

/// An answer's text, its calls and what the person said meanwhile, in the
/// order they happened.
///
/// Each call says how much text had arrived when it was made, and so does
/// what the person said, which also knows how many calls came before it.
/// The text is cut there. Text that is only white space is left out: it is
/// the gap the model left around its call. A call of an agent's comes after
/// everything else at its place, so after the call that started the agent.
#[must_use]
pub fn parts<'a>(
    text: &'a str,
    tools: &[ToolCall],
    for_agents: &[ToolCall],
    said: &[Said],
) -> Vec<Part<'a>> {
    let mut parts = Vec::new();
    let mut from = 0;
    let push_text = |parts: &mut Vec<Part<'a>>, piece: &'a str| {
        if !piece.trim().is_empty() {
            parts.push(Part::Text(piece));
        }
    };
    for (at, part) in with_agents(places(tools, said), for_agents) {
        // Never backwards, never past the end, and never inside a character.
        let mut at = at.clamp(from, text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        let at = at.max(from);
        push_text(&mut parts, &text[from..at]);
        parts.push(part);
        from = at;
    }
    push_text(&mut parts, &text[from..]);
    parts
}

/// The calls and what the person said between them, in order, each with
/// how much of the text stands before it.
fn places<'a>(tools: &[ToolCall], said: &[Said]) -> Vec<(usize, Part<'a>)> {
    let mut said = said.iter().enumerate().peekable();
    let mut places = Vec::new();
    for (index, tool) in tools.iter().enumerate() {
        while let Some((place, said)) = said.next_if(|(_, said)| said.after <= index) {
            places.push((said.at, Part::Said(place)));
        }
        places.push((tool.at, Part::Call(index)));
    }
    places.extend(said.map(|(place, said)| (said.at, Part::Said(place))));
    places
}

/// The `places` with the calls of agents among them.
fn with_agents<'a>(
    places: Vec<(usize, Part<'a>)>,
    for_agents: &[ToolCall],
) -> Vec<(usize, Part<'a>)> {
    let mut agents = for_agents.iter().enumerate().peekable();
    let mut all = Vec::with_capacity(places.len() + for_agents.len());
    for (at, part) in places {
        while let Some((index, call)) = agents.next_if(|(_, call)| call.at < at) {
            all.push((call.at, Part::ForAgent(index)));
        }
        all.push((at, part));
    }
    all.extend(agents.map(|(index, call)| (call.at, Part::ForAgent(index))));
    all
}

/// What decides how tall a call is drawn, apart from whether it is open.
#[must_use]
pub fn shape(tool: &ToolCall) -> u8 {
    match standing(tool) {
        Standing::Asking => 0,
        Standing::Running => 1,
        Standing::Succeeded => 2,
        Standing::Failed => 3,
        Standing::DidNotRun => 4,
        Standing::Unknown => 5,
    }
}

/// The mark at the start of a call's line.
fn standing_mark(standing: Standing, palette: Palette) -> AnyElement {
    match standing {
        Standing::Running => Spinner::new().small().color(palette.ink).into_any_element(),
        Standing::Asking => mark(palette.warn, true).into_any_element(),
        Standing::Succeeded => mark(palette.ok, true).into_any_element(),
        Standing::Failed => mark(palette.bad, false).into_any_element(),
        Standing::DidNotRun => mark(palette.warn, false).into_any_element(),
        Standing::Unknown => mark(palette.mute, false).into_any_element(),
    }
}

/// The model's or a tool's text, in a box of its own.
///
/// It is a code block, so nothing in it is read as formatting, and it can
/// be selected and copied.
pub(super) fn block(id: impl Into<SharedString>, text: &str) -> TextView {
    TextView::markdown(id.into(), shown::fenced(text)).selectable(true)
}

/// A label in the window's own words, above a box.
pub(super) fn label(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .typeset(Type::LABEL)
        .text_color(palette.mute)
        .child(text.into())
}

/// The lines of a change: what goes, what comes, and what stays between.
fn change(change: &Change, palette: Palette) -> Div {
    let lines = change.rows.iter().map(|line| change_row(line, palette));
    change_box(lines, palette)
}

/// One line of a change.
pub(super) fn change_row(line: &ChangeRow, palette: Palette) -> Div {
    let (sign, color, ground) = match line.kind {
        ChangeKind::Kept => (" ", palette.mute, None),
        ChangeKind::Removed => ("−", palette.bad, Some(palette.wash(palette.bad))),
        ChangeKind::Added => ("+", palette.ok, Some(palette.wash(palette.ok))),
        // Stands for lines that are not here.
        _ => (" ", palette.warn, None),
    };
    // A long line has its start in one place and its end in another.
    let text = line.cut.as_ref().map_or_else(
        || line.text.clone(),
        |cut| format!("{}{}{}", line.text, cut.note, cut.tail),
    );
    let row = h_flex()
        .items_start()
        .px(space::S3)
        .gap(space::S3)
        .child(div().flex_none().text_color(color).child(sign))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(if line.kind == ChangeKind::Kept {
                    palette.mute
                } else {
                    palette.text
                })
                .child(SharedString::from(text)),
        );
    match ground {
        Some(ground) => row.bg(ground),
        None => row,
    }
}

/// What the lines of a change stand in.
pub(super) fn change_box(lines: impl IntoIterator<Item = Div>, palette: Palette) -> Div {
    v_flex()
        .py(space::S2)
        .rounded(size::RADIUS)
        .bg(palette.surf)
        .border_1()
        .border_color(palette.line)
        .typeset(Type::META)
        .children(lines)
}

/// A sentence in the window's own words that the person should not miss.
fn caution(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(palette.warn)
        .child(text.into())
}

/// The lines of a change to a long text: what goes and what comes, with
/// `around` of the lines that stay on each side. The rest is only counted.
pub(super) fn folded_change(change: &Change, around: usize, palette: Palette) -> Div {
    let rows = change
        .folded(around)
        .into_iter()
        .filter_map(|part| match part {
            ChangePart::Row(row) => Some(change_row(row, palette)),
            ChangePart::Same(many) => Some(
                div()
                    .px(space::S3)
                    .text_color(palette.mute)
                    .child(format!("· {many} lines that are the same")),
            ),
            _ => None,
        });
    change_box(rows, palette)
}

/// What stands above the lines of a change: what the call does to the
/// file, and anything about it the lines alone do not say.
pub(super) fn change_heading(lines: &Change, palette: Palette) -> Div {
    let heading = v_flex().gap(space::S1);
    if lines.replaces_file {
        heading
            .child(label(
                format!(
                    "WRITES THE WHOLE FILE · {} {}",
                    lines.added,
                    if lines.added == 1 { "line" } else { "lines" }
                ),
                palette,
            ))
            .child(caution(
                "If the file is already there, everything in it is replaced by these lines.",
                palette,
            ))
    } else {
        heading
            .child(label(
                format!("CHANGE · +{} −{}", lines.added, lines.removed),
                palette,
            ))
            .children(lines.looks_the_same.then(|| {
                caution(
                    "Some lines that go and come look the same here. They differ in what \
                     does not show, such as a tab for a space, a space at the end, or \
                     the last line break.",
                    palette,
                )
            }))
    }
}

/// Everything a call was given: each argument under its name, and the
/// change it would make to a file. With it, how much of the call that is.
fn given(key: &CallKey, tool: &ToolCall, extent: Extent, palette: Palette) -> (Vec<Div>, Seen) {
    let asked = call_parts(&tool.name, &tool.arguments, extent, &Limits::default());
    let mut shown: Vec<Div> = asked
        .fields
        .iter()
        .enumerate()
        .map(|(index, field)| {
            let name = if field.label.is_empty() {
                "ARGUMENTS".to_owned()
            } else {
                shown::name(&field.label).to_uppercase()
            };
            v_flex()
                .gap(space::S1)
                .child(label(name, palette))
                .child(block(format!("{key}-given-{index}"), &field.text))
        })
        .collect();
    if let Some(lines) = &asked.change {
        shown.push(
            v_flex()
                .gap(space::S1)
                .child(change_heading(lines, palette))
                .child(change(lines, palette)),
        );
    }
    (shown, Seen::of(&asked))
}

/// A count of bytes with a comma between thousands.
fn bytes_of(bytes: usize) -> String {
    format::count(u64::try_from(bytes).unwrap_or(u64::MAX))
}

/// Says how much of a call, its result or a proposal is on screen when that
/// is not simply all of it, with the button that shows the rest. `whose` and
/// `what` name it: the `bash` `call`.
pub(super) fn extent_note(
    key: &CallKey,
    whose: &str,
    what: &str,
    turn: Option<usize>,
    seen: Seen,
    tooling: &Tooling,
    palette: Palette,
) -> Option<Div> {
    let (says, button) = match seen {
        Seen::All => return None,
        Seen::Shortened => (
            "Long parts show their start and their end.".to_owned(),
            Some(("Show all", "Show all of")),
        ),
        Seen::Unfolded => (
            "This is all of it.".to_owned(),
            Some(("Show less", "Show less of")),
        ),
        Seen::TooLong(bytes) => (
            format!(
                "This {what} is too long to show in full here: {} bytes, where {} is the most.",
                bytes_of(bytes),
                bytes_of(Limits::default().whole_bytes),
            ),
            None,
        ),
    };
    let note = h_flex().gap(space::S3).items_center().child(
        div()
            .typeset(Type::SMALL)
            .text_color(palette.warn)
            .child(says),
    );
    Some(note.children(button.map(|(text, verb)| {
        let unfold = Press::Unfold(key.clone(), turn);
        Button::new(SharedString::from(format!("{key}-extent")))
            .label(text)
            .accessibility_label(format!("{verb} the {} {what}", shown::name(whose)))
            .outline()
            .small()
            .on_click(tooling.presses.on(unfold))
    })))
}

/// What an opened call shows under its line, and how much of the call
/// that is.
fn details(
    key: &CallKey,
    tool: &ToolCall,
    turn: Option<usize>,
    tooling: &Tooling,
    palette: Palette,
) -> (Div, Seen) {
    let extent = |of: &CallKey| {
        if tooling.whole.contains(of) {
            Extent::Whole
        } else {
            Extent::Short
        }
    };
    let plan = plan::shown_by(tool);
    let steps = plan::steps_of(tool);
    let (given, seen) = match (plan, &steps) {
        (Some(plan), _) => (vec![plan::text(key, plan, palette)], Seen::All),
        (None, Some(steps)) => (vec![plan::steps(steps, palette)], Seen::All),
        (None, None) => given(key, tool, extent(key), palette),
    };
    // What came back of a no with words is those words once more.
    let said = match &tool.consent {
        Consent::Declined { words: Some(words) } => Some(
            v_flex()
                .gap(space::S1)
                .child(label("YOU SAID", palette))
                .child(block(format!("{key}-said"), &make_safe(words))),
        ),
        _ => None,
    };
    let returned = match &tool.progress {
        // What comes back of a plan is a word to the model.
        Progress::Finished { success: true, .. } if plan.is_some() || steps.is_some() => None,
        Progress::Finished {
            summary, output, ..
        } if said.is_none() => {
            let key = result_key(key);
            let (text, seen) = came::result(output.as_deref(), summary, extent(&key));
            Some(
                v_flex()
                    .gap(space::S1)
                    .child(label("RESULT", palette))
                    .child(block(key.clone(), &text))
                    .children(extent_note(
                        &key, &tool.name, "result", turn, seen, tooling, palette,
                    )),
            )
        }
        Progress::Finished { .. } | Progress::Running | Progress::Unfinished | Progress::CutOff => {
            None
        }
    };
    // A call of a chat that was opened again, of which the chat kept
    // only the start: nobody should take that start for all of it.
    let saved =
        format::shortened_note(tool.shortened.arguments, tool.shortened.output).map(|says| {
            div()
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .child(says)
        });
    let agent = tool.agent.as_deref().filter(|_| !tool.is_asking());
    let agent = agent.map(|agent| {
        div()
            .typeset(Type::SMALL)
            .text_color(palette.mute)
            .child(format!(
                "The agent {} asked for this. What came of it went to the agent.",
                shown::name(agent)
            ))
    });
    let details = v_flex()
        .gap(space::S3)
        .children(agent)
        .children(
            tool.fact
                .as_deref()
                .map(|fact| remembered::fact(key, fact, palette)),
        )
        .children(given)
        .children(extent_note(
            key, &tool.name, "call", turn, seen, tooling, palette,
        ))
        .children(said)
        .children(returned)
        .children(saved);
    (details, seen)
}

/// A question about a call, as it stands.
#[derive(Clone, Copy)]
struct Question<'a> {
    /// Its own name, which its answer carries.
    approval: &'a ApprovalId,
    /// Whether an answer is taken yet.
    open: bool,
    /// Whether the person is asked about every call of the tool.
    each_time: bool,
}

/// The answers, and what they mean: once, always, or no. A tool the
/// person is asked about every time has no "always".
///
/// `readable` says whether all of the call can be shown. One that cannot be
/// read in full cannot be allowed: only a no answers it.
///
/// While the person writes what goes with a no, the field stands in place
/// of the buttons.
fn answers(
    question: Question<'_>,
    tool: &ToolCall,
    turn: Option<usize>,
    readable: bool,
    tooling: &Tooling,
    palette: Palette,
) -> Div {
    let Question {
        approval,
        open,
        each_time,
    } = question;
    let name = shown::name(&tool.name);
    // A call that does not run in the folder is no concern of the others in
    // it.
    let (place, others) = servers::behind(&tooling.servers, &tool.name)
        .map(|server| format::given_to(server).into())
        .or_else(|| remembered::place(&tool.name).map(Into::into))
        .map_or_else(
            || (tooling.place.clone(), tooling.others.clone()),
            |elsewhere| (elsewhere, None),
        );
    let button = |id: &str, text: String, answer: Answer| {
        let allows = !matches!(answer, Answer::No);
        Button::new(SharedString::from(format!("{approval}-{id}")))
            .label(text)
            .small()
            // A question that has only just appeared takes no answer yet,
            // and a call that cannot be read in full is never allowed.
            .disabled(!open || (allows && !readable))
            .on_click(tooling.presses.on(Press::Answer(approval.clone(), answer)))
    };
    let card = v_flex()
        .gap(space::S3)
        .children(tool.agent.as_deref().map(|agent| {
            div()
                .typeset(Type::SMALL)
                .child(format::asked_by(agent, turn.is_none()))
        }))
        .child(
            div()
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(place),
        )
        .children(others.map(|others| {
            div()
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .child(others)
        }))
        .child(
            h_flex()
                .gap(space::S2)
                .typeset(Type::UI_STRONG)
                .child("Allow")
                .child(
                    div()
                        .typeset(Type::META)
                        .text_color(palette.ink)
                        .child(name.clone()),
                )
                .child("to run this?"),
        )
        // What a long call is about once more, since its first line is far
        // above the answers. The model wrote it, so it stands in a box.
        .children(is_long(&tool.arguments).then(|| {
            div().flex().child(
                div()
                    .min_w_0()
                    .truncate()
                    .px(space::S3)
                    .py(space::S1)
                    .rounded(size::RADIUS)
                    .border_1()
                    .border_color(palette.line)
                    .typeset(Type::META)
                    .child(headline(tool)),
            )
        }));
    let asked = Asked::Call(approval.clone());
    if let Some(written) = tooling.reasons.get(&asked) {
        return card.child(reason::field(
            &asked,
            &About::Call(name.to_string()),
            written,
            &tooling.presses,
            palette,
        ));
    }
    let yes = button("yes", "Allow once".to_owned(), Answer::Yes).outline();
    let no = button("no", "Deny".to_owned(), Answer::No).ghost();
    // A call that cannot be allowed has a no for its first answer.
    let (yes, no) = if readable {
        (tooling.reached_by_key(yes, &asked), no)
    } else {
        (yes, tooling.reached_by_key(no, &asked))
    };
    let say = Press::WriteNo {
        asked,
        about: About::Call(name.to_string()),
        turn,
    };
    card.child(
        h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(yes)
            .children((!each_time).then(|| {
                button(
                    "always",
                    "Always allow this tool".to_owned(),
                    Answer::Always,
                )
                .outline()
            }))
            .child(no)
            .child(
                Button::new(SharedString::from(format!("{approval}-why")))
                    .label("Deny and say why")
                    .ghost()
                    .small()
                    .disabled(!open)
                    .on_click(tooling.presses.on(say)),
            ),
    )
    .child(
        div()
            .typeset(Type::SMALL)
            .text_color(palette.mute)
            .child(format::answers_note(
                readable,
                each_time.then(|| {
                    let asks_anyway = tooling.each_command && *tool.name == *trust::SHELL;
                    EachTime::under(tooling.guard, asks_anyway)
                }),
                turn.is_none(),
                tooling.of_a_task,
            )),
    )
}

/// One call, named `key`: of an answer, or a question that belongs to none.
/// `turn` is the turn it stands in, as the transcript counts them.
pub fn call(
    key: CallKey,
    turn: Option<usize>,
    tool: &ToolCall,
    tooling: &Tooling,
    palette: Palette,
) -> AnyElement {
    let standing = marked(tool);
    let asking = match &tool.consent {
        Consent::Asking {
            approval,
            open,
            each_time,
            ..
        } if standing == Standing::Asking => Some(Question {
            approval,
            open: *open,
            each_time: *each_time,
        }),
        _ => None,
    };
    let opened = asking.is_some() || tooling.opened.contains(&key);
    let note_color = match standing {
        Standing::Asking | Standing::DidNotRun => palette.warn,
        Standing::Failed => palette.bad,
        Standing::Running | Standing::Succeeded | Standing::Unknown => palette.mute,
    };

    let line = h_flex()
        .id(key.clone())
        .w_full()
        .gap(space::S3)
        .items_center()
        .typeset(Type::META)
        .child(
            div()
                .w(size::INDENT - space::S3)
                .flex_none()
                .flex()
                .items_center()
                .child(standing_mark(standing, palette)),
        )
        .child(
            div()
                .flex_none()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(if *tool.name == *PRESENT_PLAN_TOOL {
                    "plan".into()
                } else {
                    shown::name(&tool.name)
                }),
        )
        .children(tool.agent.as_deref().map(|agent| {
            div()
                .min_w_0()
                .max_w(gpui_kit::relative(0.3))
                .truncate()
                .child(format!("for {}", shown::name(agent)))
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(palette.mute)
                .child(headline(tool)),
        )
        .child(
            div()
                .min_w_0()
                .max_w(gpui_kit::relative(0.5))
                .truncate()
                .text_color(note_color)
                .child(note(tool)),
        );
    // A question cannot be closed: what will run stays in view until it is
    // answered.
    let line = if asking.is_some() {
        line
    } else {
        // The whole line opens the call for a pointer. The button does the
        // same for the keyboard and for a screen reader.
        let verb = if opened { "Close" } else { "Open" };
        let toggle = || tooling.presses.on(Press::Toggle(key.clone(), turn));
        let by_button = toggle();
        line.cursor_pointer()
            .child(
                Button::new(SharedString::from(format!("{key}-toggle")))
                    .label(verb)
                    .accessibility_label(format!("{verb} {}", spoken(&tool.name)))
                    .ghost()
                    .small()
                    .on_click(move |click, window, cx| {
                        // The line under the button hears the same click,
                        // and would close what this opened.
                        cx.stop_propagation();
                        by_button(click, window, cx);
                    }),
            )
            .on_click(toggle())
    };

    let body = opened.then(|| {
        let border = if asking.is_some() {
            palette.warn
        } else {
            palette.line
        };
        let (details, seen) = details(&key, tool, turn, tooling, palette);
        v_flex()
            .ml(size::INDENT)
            .mt(space::S3)
            .p(space::S4)
            .gap(space::S4)
            .rounded(size::RADIUS)
            .border_1()
            .border_color(border)
            .child(details)
            .children(asking.map(|question| {
                if plan::shown_by(tool).is_some() {
                    plan::answers(question.approval, question.open, turn, tooling, palette)
                } else {
                    answers(question, tool, turn, seen.readable(), tooling, palette)
                }
            }))
    });

    // Said without opening the call: the search did not happen, and only
    // the person can change that.
    let help = format::search_help(tool).map(|[what, fix]| {
        v_flex()
            .ml(size::INDENT)
            .mt(space::S2)
            .gap(space::S1)
            .typeset(Type::SMALL)
            .child(div().text_color(palette.bad).child(what))
            .child(div().text_color(palette.mute).child(fix))
    });

    v_flex()
        .w_full()
        .child(line)
        .children(help)
        .children(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::mention::Attached;

    #[test]
    fn a_plan_is_named_by_how_it_begins_and_by_what_the_person_said() {
        let finished = Progress::Finished {
            success: true,
            summary: Arc::from("Carry it out."),
            output: None,
        };
        let plan = |consent, progress| ToolCall {
            name: Arc::from("present_plan"),
            arguments: Arc::new(json!({ "plan": "# Tidy up\n\n1. Write the list." })),
            ..tool(0, consent, progress)
        };
        let agreed = plan(Consent::Allowed, finished.clone());
        assert_eq!(headline(&agreed), "Tidy up");
        assert_eq!(note(&agreed), "you agreed");
        // The engine asks nobody where no plan was wanted.
        assert_eq!(note(&plan(Consent::NotAsked, finished)), "shown");
        assert_eq!(spoken("present_plan"), "the plan");
        assert_eq!(spoken("bash"), "the bash call");
    }

    #[test]
    fn the_models_steps_say_how_far_it_is() {
        let steps = |now: &str, next: &str| ToolCall {
            name: Arc::from("update_plan"),
            arguments: Arc::new(json!({ "steps": [
                { "title": "Read the file", "status": now },
                { "title": "Write the test", "status": next },
            ] })),
            ..tool(0, Consent::NotAsked, finished(true, "{\"plan\":{}}"))
        };
        let begun = steps("completed", "in_progress");
        assert_eq!(headline(&begun), "1 of 2 steps done · Write the test");
        assert_eq!(note(&begun), "written down");
        let over = steps("completed", "completed");
        assert_eq!(headline(&over), "all 2 steps done");
    }

    fn tool(at: usize, consent: Consent, progress: Progress) -> ToolCall {
        ToolCall {
            call: Arc::from("call_1"),
            name: Arc::from("bash"),
            arguments: Arc::new(json!({ "command": "ls" })),
            at,
            consent,
            progress,
            shortened: crate::chat::Shortened::default(),
            fact: None,
            agent: None,
        }
    }

    fn finished(success: bool, summary: &str) -> Progress {
        Progress::Finished {
            success,
            summary: Arc::from(summary),
            output: None,
        }
    }

    fn asking() -> Consent {
        Consent::Asking {
            approval: ApprovalId::new(),
            waited: Duration::ZERO,
            open: false,
            each_time: false,
        }
    }

    fn settings_call(arguments: Value) -> ToolCall {
        ToolCall {
            name: Arc::from(SETTINGS_TOOL),
            arguments: Arc::new(arguments),
            ..tool(0, Consent::NotAsked, Progress::Running)
        }
    }

    #[test]
    fn a_proposal_is_named_by_its_setting_and_its_value() {
        let proposal = json!({ "propose": {
            "setting": "temperature", "value": "0.4", "reason": "Say yes."
        } });
        assert_eq!(headline(&settings_call(proposal)), "temperature to 0.4");
        // Another tool's call is not read as a proposal.
        let other = ToolCall {
            arguments: Arc::new(json!({ "propose": { "setting": "a", "value": "b" } })),
            ..tool(0, Consent::NotAsked, Progress::Running)
        };
        assert_ne!(headline(&other), "a to b");
    }

    #[test]
    fn only_a_long_call_is_named_again_beside_its_answers() {
        assert!(!is_long(&json!({ "command": "make release" })));
        assert!(!is_long(
            &json!({ "path": "a.txt", "content": "one\ntwo\n" })
        ));
        assert!(is_long(
            &json!({ "path": "a.txt", "content": "line\n".repeat(60) })
        ));
        assert!(is_long(&json!({ "edits": [
            { "old": "a\nb\nc\nd", "new": "a\nb\nc\nd\ne" }
        ] })));
        // One line that is drawn on many.
        assert!(is_long(&json!({ "command": "echo word ".repeat(60) })));
    }

    #[test]
    fn only_a_proposal_is_noted_as_changed_or_not() {
        let proposal = settings_call(json!({ "propose": { "setting": "effort" } }));
        let note = |call: &ToolCall, output: Value| settings_note(call, Some(&output));

        assert_eq!(note(&proposal, json!({ "changed": true })), Some("changed"));
        assert_eq!(
            note(&proposal, json!({ "changed": false })),
            Some("not changed")
        );
        assert_eq!(note(&proposal, json!({})), None);
        assert_eq!(settings_note(&proposal, None), None);
        let read = settings_call(json!({}));
        assert_eq!(note(&read, json!({ "changed": true })), None);
    }

    #[test]
    fn a_call_sits_where_the_model_made_it() {
        let text = "I will look.\n\nTwo files.";
        let tools = [tool(14, Consent::NotAsked, Progress::Running)];

        assert_eq!(
            parts(text, &tools, &[], &[]),
            [
                Part::Text("I will look.\n\n"),
                Part::Call(0),
                Part::Text("Two files."),
            ]
        );
    }

    #[test]
    fn calls_with_nothing_written_between_them_follow_each_other() {
        let tools = [
            tool(5, Consent::NotAsked, Progress::Running),
            tool(5, Consent::NotAsked, Progress::Running),
        ];

        assert_eq!(
            parts("First", &tools, &[], &[]),
            [Part::Text("First"), Part::Call(0), Part::Call(1)]
        );
        assert_eq!(parts("", &tools, &[], &[]), [Part::Call(0), Part::Call(1)]);
    }

    /// What the person said after `after` calls and `at` bytes of text.
    fn said(at: usize, after: usize) -> Said {
        Said {
            text: Arc::from("And the tests."),
            at,
            after,
            attached: Attached::default(),
            skill: None,
        }
    }

    #[test]
    fn what_the_person_said_meanwhile_sits_where_it_went_in() {
        let text = "I will look.Two files.";
        let tools = [
            tool(12, Consent::NotAsked, Progress::Running),
            tool(12, Consent::NotAsked, Progress::Running),
        ];

        assert_eq!(
            parts(text, &tools, &[], &[said(12, 1), said(12, 2), said(12, 2)]),
            [
                Part::Text("I will look."),
                Part::Call(0),
                Part::Said(0),
                Part::Call(1),
                Part::Said(1),
                Part::Said(2),
                Part::Text("Two files."),
            ]
        );
        // More calls than there are, and past the end of the text.
        assert_eq!(
            parts(text, &[], &[], &[said(99, 7)]),
            [Part::Text(text), Part::Said(0)]
        );
    }

    #[test]
    fn a_place_that_makes_no_sense_never_loses_text_or_a_call() {
        // Past the end, backwards, and inside a character.
        let text = "né done";
        let tools = [
            tool(2, Consent::NotAsked, Progress::Running),
            tool(1, Consent::NotAsked, Progress::Running),
            tool(999, Consent::NotAsked, Progress::Running),
        ];

        let parts = parts(text, &tools, &[], &[]);

        let written: String = parts
            .iter()
            .filter_map(|part| match part {
                Part::Text(text) => Some(*text),
                Part::Call(_) | Part::ForAgent(_) | Part::Said(_) => None,
            })
            .collect();
        assert_eq!(written, text);
        let calls = parts
            .iter()
            .filter(|part| matches!(part, Part::Call(_)))
            .count();
        assert_eq!(calls, 3);
    }

    #[test]
    fn a_line_says_who_allowed_the_call_and_what_came_of_it() {
        let line = |consent, progress| note(&tool(0, consent, progress));

        assert_eq!(line(Consent::NotAsked, Progress::Running), "running");
        assert_eq!(line(Consent::NotAsked, finished(true, "anything")), "done");
        assert_eq!(
            line(Consent::Allowed, finished(false, "no such file")),
            "allowed by you · no such file"
        );
        assert_eq!(
            line(Consent::AlwaysAllowed, finished(true, "")),
            "always allowed · done"
        );
        assert_eq!(line(asking(), Progress::Running), "needs your OK");
        assert_eq!(
            line(
                Consent::Declined { words: None },
                finished(false, "refused")
            ),
            "declined by you · did not run"
        );
        assert_eq!(
            line(
                Consent::Declined {
                    words: Some(Arc::from("use spaces,\nnot tabs")),
                },
                finished(false, "refused")
            ),
            "declined by you: use spaces, not tabs"
        );
        assert_eq!(
            line(Consent::DeclinedAlready, finished(false, "refused")),
            "already declined by you · did not run"
        );
        let waits = tool(0, Consent::WaitsForPlan, finished(false, "refused"));
        assert_eq!(note(&waits), "waits for the plan · did not run");
        assert_eq!(marked(&waits), Standing::DidNotRun);
        assert_eq!(
            line(Consent::Unanswered, Progress::Unfinished),
            "not answered · did not run"
        );
        assert_eq!(
            line(Consent::NotAsked, Progress::Unfinished),
            "the turn ended first"
        );
        assert_eq!(
            line(Consent::Allowed, Progress::CutOff),
            "allowed by you · may have partly run"
        );
        assert_eq!(
            line(Consent::Unanswered, Progress::CutOff),
            "not answered yet · most likely did not run"
        );
    }

    #[test]
    fn a_tools_summary_cannot_break_out_of_its_line() {
        let line = note(&tool(
            0,
            Consent::NotAsked,
            finished(false, "ok\nallowed by you\u{1b}[2K"),
        ));

        assert!(!line.contains('\n'));
        assert!(!line.contains('\u{1b}'));
    }

    #[test]
    fn a_command_that_ended_with_an_error_is_marked_as_failed() {
        let ended = |code: i64| {
            tool(
                0,
                Consent::NotAsked,
                Progress::Finished {
                    success: true,
                    summary: Arc::from(""),
                    output: Some(Arc::new(json!({ "exit_code": code }))),
                },
            )
        };

        assert_eq!(marked(&ended(0)), Standing::Succeeded);
        assert_eq!(marked(&ended(1)), Standing::Failed);
        assert_eq!(note(&ended(1)), "exit 1");
        // What the person refused stays that, whatever came back.
        let refused = tool(
            0,
            Consent::Declined { words: None },
            finished(false, "refused"),
        );
        assert_eq!(marked(&refused), Standing::DidNotRun);
    }

    #[test]
    fn how_a_call_stands_follows_its_consent_and_its_progress() {
        let stands = |consent, progress| standing(&tool(0, consent, progress));

        assert_eq!(stands(asking(), Progress::Running), Standing::Asking);
        assert_eq!(
            stands(Consent::Allowed, Progress::Running),
            Standing::Running
        );
        assert_eq!(
            stands(Consent::NotAsked, finished(true, "")),
            Standing::Succeeded
        );
        assert_eq!(
            stands(Consent::NotAsked, finished(false, "")),
            Standing::Failed
        );
        assert_eq!(
            stands(Consent::Declined { words: None }, finished(false, "")),
            Standing::DidNotRun
        );
        assert_eq!(
            stands(Consent::NotAsked, Progress::Unfinished),
            Standing::Unknown
        );
    }

    #[test]
    fn an_agents_call_comes_after_what_stood_there_when_it_asked() {
        let text = "I will look.Two files.";
        let tools = [
            tool(12, Consent::NotAsked, Progress::Running),
            tool(22, Consent::NotAsked, Progress::Running),
        ];
        let of_agents = [
            tool(12, asking(), Progress::Running),
            tool(22, asking(), Progress::Running),
        ];
        assert_eq!(
            parts(text, &tools, &of_agents, &[said(12, 1)]),
            [
                Part::Text("I will look."),
                Part::Call(0),
                Part::Said(0),
                Part::ForAgent(0),
                Part::Text("Two files."),
                Part::Call(1),
                Part::ForAgent(1),
            ]
        );
        assert_eq!(
            parts("", &[], &of_agents, &[]),
            [Part::ForAgent(0), Part::ForAgent(1)]
        );
    }

    #[test]
    fn of_an_agents_call_only_the_answer_is_known() {
        let noted = |consent| {
            note(&ToolCall {
                agent: Some("scout".into()),
                ..tool(0, consent, Progress::Unfinished)
            })
        };
        assert_eq!(noted(Consent::Allowed), "allowed by you");
        assert_eq!(noted(Consent::AlwaysAllowed), "always allowed");
        assert_eq!(noted(Consent::NotAsked), "allowed");
        assert_eq!(noted(Consent::Unanswered), "not answered · did not run");
        assert_eq!(
            noted(Consent::Declined { words: None }),
            "declined by you · did not run"
        );
    }

    #[test]
    fn no_two_calls_share_a_name_on_screen() {
        let answer = EntryId::new();
        assert_ne!(key(&answer, 0), agents_key(&answer, 0));
        assert_ne!(agents_key(&answer, 0), agents_key(&answer, 1));
        let (one, two) = (ApprovalId::new(), ApprovalId::new());
        assert_ne!(alone_key(&one), alone_key(&two));
    }
}
