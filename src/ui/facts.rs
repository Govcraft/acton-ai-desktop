//! Where the person goes through what is remembered about the project:
//! sees each fact, adds one, corrects it, files it under tags or has it
//! forgotten, and reads what was ever done to them.
//!
//! The panel draws what the facts' actor publishes and sends back what the
//! person does. It asks for the facts only when the person wants to see
//! them. Of its own it holds the words that are being typed, the fact the
//! person may be about to forget, the tags whose facts they want to see,
//! and whose history they are reading.
//!
//! What a fact says was written by a model or by a person, so it stands
//! apart from the window's own words and with nothing hidden in it.

use std::path::Path;
use std::sync::Arc;

use acton_ai::approval::make_safe;
use acton_ai::memory::facts::{MAX_FACT_TAGS, MAX_FACTS_PER_PROJECT, MAX_TAG_CHARS};
use acton_ai::memory::{Fact, FactAction, FactEvent, FactOrigin};
use acton_ai::types::MemoryId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, SharedString, Subscription, Task, Window,
    div,
};

use super::{chrome, format};
use crate::library::ChatId;
use crate::memory::desk::{FactsBridge, Intent, Intents};
use crate::memory::facts::{
    Change, Elsewhere, FactsView, History, Outcome, Past, ToFile, Why, can_be_erased, done_to,
    tagged, tags_in, tags_line,
};
use crate::setup::APP;
use crate::theme::{self, Palette, Type, Typeset as _, size, space};
use crate::trust::shown;

/// The most of a reason that is shown.
const REASON_MAX: usize = 300;

/// What stands over the list.
const SHARED: &str = "The app and the acton-ai command share these. A chat that uses project \
                      memory is told of a change with your next message.";

/// What the person is asked before a fact is forgotten.
const SURE: &str = "Forget this? What it said stays in the fact's history on this machine until \
                    you erase it too. Neither can be taken back here.";

/// What the person is asked before what a forgotten fact said is erased.
const SURE_TO_ERASE: &str = "Erase what this fact said from its whole history? This cannot be \
                             taken back.";

/// How many lines of history are drawn at first, and how many more each
/// time the person asks for older ones.
const LINES: usize = 50;

/// What stands over the words of a person whose fact went away meanwhile.
const LOST: &str = "The fact you were correcting is gone. Your words are saved as a new one.";

/// How many facts there are, and how many there may be.
fn how_many(facts: usize) -> String {
    match facts {
        0 => "Nothing is remembered about this project.".to_owned(),
        1 => format!("1 fact. A project holds {MAX_FACTS_PER_PROJECT} at most."),
        many => format!("{many} facts. A project holds {MAX_FACTS_PER_PROJECT} at most."),
    }
}

/// How many of the facts carry the `tags` the person wants to see.
fn how_many_of(found: usize, facts: usize, tags: &[String]) -> String {
    let tags: Vec<String> = tags.iter().map(|tag| tag_shown(tag)).collect();
    let (tags, every) = (
        tags.join(" and "),
        if facts == 1 { "fact" } else { "facts" },
    );
    match found {
        0 => format!("No fact is tagged {tags}."),
        1 => format!("1 of {facts} {every} is tagged {tags}."),
        many => format!("{many} of {facts} {every} are tagged {tags}."),
    }
}

/// How many changes there were.
fn how_many_changes(changes: usize) -> String {
    match changes {
        0 => "Nothing was ever remembered about this project.".to_owned(),
        1 => "1 change.".to_owned(),
        many => format!("{many} changes, the newest first."),
    }
}

/// How many other projects have facts.
fn how_many_elsewhere(projects: usize) -> String {
    match projects {
        1 => "1 other project has facts.".to_owned(),
        many => format!("{many} other projects have facts."),
    }
}

/// What a file with everything remembered about `project` is called at
/// first. The person can call it something else.
fn name_of_file(project: &str) -> String {
    let folder = Path::new(project).file_name();
    folder.map_or_else(
        || "remembered.json".to_owned(),
        |folder| format!("{}-remembered.json", folder.to_string_lossy()),
    )
}

/// What came of saving everything to a file.
fn came_of_the_file(to_file: &ToFile, home: Option<&Path>) -> String {
    match to_file {
        ToFile::Writing => "Writing the file…".to_owned(),
        ToFile::Written {
            file,
            facts,
            history,
        } => {
            let facts = match facts {
                1 => "1 fact".to_owned(),
                many => format!("{many} facts"),
            };
            let history = match history {
                1 => "1 change".to_owned(),
                many => format!("{many} changes"),
            };
            let file = shown::one_line(&format::folder(file, home), REASON_MAX);
            format!("Saved {facts} and {history} to {file}")
        }
        ToFile::NotWritten(why) => format!(
            "The file was not saved: {}",
            shown::one_line(why, REASON_MAX)
        ),
    }
}

/// Another project and how much is remembered about it.
fn elsewhere_line(project: &Elsewhere, home: Option<&Path>) -> String {
    let folder = format::folder(Path::new(&*project.project), home);
    let facts = if project.facts == 1 { "fact" } else { "facts" };
    format!(
        "{}: {} {facts}",
        shown::one_line(&folder, REASON_MAX),
        project.facts
    )
}

/// A tag as it stands on a fact.
fn tag_shown(tag: &str) -> String {
    format!("#{}", shown::one_line(tag, MAX_TAG_CHARS))
}

/// Who did something to a fact.
const fn who(origin: FactOrigin) -> &'static str {
    match origin {
        FactOrigin::Model => "a model",
        FactOrigin::Person => "you",
    }
}

/// The application something was done in, as it follows who did it.
fn place(app: Option<&str>) -> String {
    app.map(|app| match app {
        APP => " in this app".to_owned(),
        other => format!(" in {}", shown::one_line(other, 40)),
    })
    .unwrap_or_default()
}

/// The turn of a chat something was done in, as it follows the place. A
/// chat of this app has no name a person would know it by.
fn turn_of(session: Option<&str>, turn: Option<u32>) -> String {
    let chat = session.map(|session| match ChatId::of_session(session) {
        Some(_) => "a chat".to_owned(),
        None => format!("the chat {}", shown::one_line(session, 40)),
    });
    match (chat, turn) {
        (Some(chat), Some(turn)) => format!(", in turn {turn} of {chat}"),
        (Some(chat), None) => format!(", in {chat}"),
        (None, _) => String::new(),
    }
}

/// When something was done, as it follows the rest.
fn when(stamp: &str, now: u64) -> String {
    match format::ago(stamp, now) {
        ago if ago.is_empty() => ago,
        ago => format!(", {ago}"),
    }
}

/// What was done to a fact, by whom, where and when.
fn done(event: &FactEvent, now: u64) -> String {
    let did = match event.action {
        FactAction::Saved => "Saved",
        FactAction::Updated => "Corrected",
        FactAction::Forgotten => "Forgotten",
        FactAction::Erased => "Erased",
    };
    format!(
        "{did} by {}{}{}{}",
        who(event.by),
        place(event.app.as_deref()),
        turn_of(event.session.as_deref(), event.turn),
        when(&event.at, now)
    )
}

/// What stands in the place of the words when there are none.
const fn without_words(action: FactAction) -> &'static str {
    match action {
        FactAction::Erased => "What it said was erased from its earlier lines.",
        FactAction::Saved | FactAction::Updated | FactAction::Forgotten => {
            "What it said is erased."
        }
    }
}

/// Who wrote a fact and when.
fn about(fact: &Fact, now: u64) -> String {
    let saved = format!(
        "Saved by {}{}{}",
        who(fact.source.origin),
        place(fact.source.app.as_deref()),
        when(&fact.created_at, now)
    );
    let changed = fact.updated_at.as_deref().map(|at| {
        let by = fact
            .updated_by
            .map_or_else(String::new, |origin| format!(" by {}", who(origin)));
        format!("corrected{by}{}", when(at, now))
    });
    [Some(saved), changed]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What is said when older copies of a file still have what was erased.
fn copies_left(copies: usize) -> String {
    let (files, have) = if copies == 1 {
        ("one older file".to_owned(), "has")
    } else {
        (format!("{copies} older files"), "have")
    };
    format!(
        "{files} could not be reached and still {have} it. It is erased there when project memory \
         is next opened."
    )
}

/// What was `done` with a fact, and that a key or token of the person was
/// left out of it, where one was.
fn and_the_secret(done: &str, lost_a_secret: bool) -> String {
    if lost_a_secret {
        format!(
            "{done} It held a key or token that is in use here. That was left out, and [redacted] \
             stands in its place."
        )
    } else {
        done.to_owned()
    }
}

/// What came of a change, in the window's words.
fn came_of_it(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Saved { lost_a_secret, .. } => and_the_secret("Saved.", *lost_a_secret),
        Outcome::AlreadySaved { lost_a_secret, .. } => and_the_secret(
            "That is remembered already, word for word. Nothing was changed, its tags included.",
            *lost_a_secret,
        ),
        Outcome::Corrected { lost_a_secret, .. } => and_the_secret("Corrected.", *lost_a_secret),
        Outcome::Forgotten { history, .. } => match history {
            History::Kept => "Forgotten. What it said is still in its history.".to_owned(),
            History::Erased => "Forgotten, and what it said is erased from its history.".to_owned(),
            History::CopiesLeft(copies) => {
                format!("Forgotten and erased, but {}", copies_left(*copies))
            }
            History::NotErased(why) => format!(
                "Forgotten, but what it said could not be erased from its history: {}",
                shown::one_line(why, REASON_MAX)
            ),
        },
        Outcome::Erased(history) => match history {
            History::CopiesLeft(copies) => format!("Erased, but {}", copies_left(*copies)),
            History::NotErased(why) => format!(
                "What it said could not be erased: {}",
                shown::one_line(why, REASON_MAX)
            ),
            History::Kept | History::Erased => "Done.".to_owned(),
        },
        Outcome::NotDone(why) => match why {
            Why::Gone => "Nothing was done: that fact is not there any more.".to_owned(),
            Why::ChangedSince(_) => {
                "Nothing was done: the fact was changed elsewhere meanwhile. It is shown as it \
                 is now."
                    .to_owned()
            }
            Why::Full(most) => format!(
                "Nothing was saved: the project holds {most} facts already, and no more fit. \
                 Forget one first."
            ),
            Why::Said(why) => format!("Nothing was done: {}", shown::one_line(why, REASON_MAX)),
            Why::Unknown(why) => format!(
                "There was no answer in time, so it may or may not have been done: {}",
                shown::one_line(why, REASON_MAX)
            ),
        },
    }
}

/// Whether something did not go as the person wanted.
const fn went_wrong(outcome: &Outcome) -> bool {
    matches!(
        outcome,
        Outcome::NotDone(_)
            | Outcome::Erased(History::CopiesLeft(_) | History::NotErased(_))
            | Outcome::Forgotten {
                history: History::CopiesLeft(_) | History::NotErased(_),
                ..
            }
    )
}

/// What the words being typed are for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Purpose {
    /// A new fact.
    New,
    /// The fact with this ID, as it was at this revision.
    Correct(MemoryId, u32),
    /// A fact that went away while it was being corrected.
    Lost,
}

impl Purpose {
    fn is_about(&self, fact: &Fact) -> bool {
        matches!(self, Self::Correct(id, _) if *id == fact.id)
    }

    /// The change that `content` and `tags` make.
    fn change(&self, content: String, tags: Vec<String>) -> Change {
        match self {
            Self::New | Self::Lost => Change::Add { content, tags },
            Self::Correct(fact, revision) => Change::Correct {
                fact: fact.clone(),
                revision: *revision,
                content,
                tags,
            },
        }
    }

    /// What the words are for once `view` is what there is. The revision
    /// stays the one the person saw, so that a correction made elsewhere
    /// is not written over before they were told of it.
    fn after(self, view: &FactsView) -> Self {
        let Self::Correct(id, revision) = self else {
            return self;
        };
        if let Some(Outcome::NotDone(Why::ChangedSince(now))) = &view.outcome
            && now.id == id
        {
            return Self::Correct(id, now.revision);
        }
        let gone = view
            .facts
            .as_ref()
            .is_some_and(|facts| facts.iter().all(|fact| fact.id != id));
        if gone {
            Self::Lost
        } else {
            Self::Correct(id, revision)
        }
    }
}

/// Words the person is typing.
struct Draft {
    purpose: Purpose,
    input: Entity<TextareaState>,
    tags: Entity<InputState>,
    /// What the two fields held when they opened.
    had: (SharedString, SharedString),
    _events: [Subscription; 2],
}

/// Where the person asked for the latest change, which is where they look
/// for what came of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    /// How far down the list, counted from the newest fact.
    row: usize,
    /// Whether it was sent from the words being typed.
    typed: bool,
}

/// Whose history the person is reading.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Reading {
    /// That of all facts, those that are gone too, in the place of the
    /// facts.
    All,
    /// That of one fact, under it.
    Of(MemoryId),
}

/// The facts of the project, for the person to go through.
pub(super) struct FactsPanel {
    intents: Intents,
    view: FactsView,
    /// The project's folder.
    project: Arc<str>,
    /// Why the person could not be asked for a file.
    no_question: Option<String>,
    /// Whether the person wants to see them.
    showing: bool,
    draft: Option<Draft>,
    /// The fact the person may be about to forget.
    forgetting: Option<MemoryId>,
    /// The tags whose facts the person wants to see. All facts without any.
    only: Vec<String>,
    /// `None` while they read no history.
    reading: Option<Reading>,
    /// How many lines of the history of all facts are drawn at most.
    lines: usize,
    /// The fact whose words the person may be about to erase.
    erasing: Option<MemoryId>,
    /// The fact whose words they had erased last.
    erased: Option<MemoryId>,
    /// Whether they want to see the other projects.
    elsewhere: bool,
    /// `None` once the person has gone on to something else.
    asked: Option<Asked>,
    /// What takes the keyboard when a field is put away.
    rest: FocusHandle,
    _feed: Task<()>,
}

impl FactsPanel {
    /// Builds the panel on a front end's ends of the facts. The keyboard
    /// goes to `rest` when a field is put away.
    pub(super) fn new(
        facts: FactsBridge,
        rest: FocusHandle,
        window: &Window,
        cx: &Context<Self>,
    ) -> Self {
        let FactsBridge {
            intents,
            mut feed,
            project,
        } = facts;
        let view = feed.latest();
        let listening = cx.spawn_in(window, async move |this, cx| {
            while feed.changed().await {
                let view = feed.latest();
                let drawn = this.update_in(cx, |this, window, cx| this.take(view, window, cx));
                if drawn.is_err() {
                    break;
                }
            }
        });
        Self {
            intents,
            view,
            project,
            no_question: None,
            showing: false,
            draft: None,
            forgetting: None,
            only: Vec::new(),
            reading: None,
            lines: LINES,
            erasing: None,
            erased: None,
            elsewhere: false,
            asked: None,
            rest,
            _feed: listening,
        }
    }

    /// Takes in what the facts' actor published.
    fn take(&mut self, view: FactsView, window: &mut Window, cx: &mut Context<Self>) {
        let settled = view.settled != self.view.settled && view.outcome.is_some();
        self.view = view;
        // The actor was started again and knows nothing of this window.
        if self.showing && !self.view.open {
            self.intents.send(Intent::Open);
            self.intents.send(Intent::ShowPast(self.reading.is_some()));
        }
        let refused = matches!(self.view.outcome, Some(Outcome::NotDone(_)));
        if settled && !refused && self.asked.is_some_and(|asked| asked.typed) {
            self.put_away(window, cx);
        }
        if let Some(draft) = self.draft.take() {
            self.draft = Some(Draft {
                purpose: draft.purpose.after(&self.view),
                ..draft
            });
        }
        let there = |id: &MemoryId| {
            self.view
                .facts
                .as_ref()
                .is_none_or(|facts| facts.iter().any(|fact| fact.id == *id))
        };
        if self.forgetting.as_ref().is_some_and(|id| !there(id)) {
            self.forgetting = None;
        }
        if matches!(&self.reading, Some(Reading::Of(id)) if !there(id)) {
            // What came of forgetting it is still to be read.
            self.reading = None;
            self.intents.send(Intent::ShowPast(false));
        }
        cx.notify();
    }

    /// Shows the history the person wants to read, or none.
    fn read(&mut self, reading: Option<Reading>, cx: &mut Context<Self>) {
        self.intents.send(Intent::ShowPast(reading.is_some()));
        self.reading = reading;
        self.lines = LINES;
        self.erasing = None;
        self.asked = None;
        cx.notify();
    }

    /// Shows the facts, or asks for them again when they could not be read.
    fn show(&mut self, cx: &mut Context<Self>) {
        self.showing = true;
        self.intents.send(Intent::Open);
        cx.notify();
    }

    /// Whether something is open here that `Esc` closes: a field, or the
    /// question whether a fact goes.
    pub(super) const fn has_begun(&self) -> bool {
        self.showing
            && (self.draft.is_some() || self.forgetting.is_some() || self.erasing.is_some())
    }

    /// Whether words were typed here that are not saved.
    pub(super) fn has_typed(&self, cx: &App) -> bool {
        self.draft.as_ref().is_some_and(|draft| {
            draft.input.read(cx).value() != draft.had.0
                || draft.tags.read(cx).value() != draft.had.1
        })
    }

    /// Closes the question or the field that is open.
    pub(super) fn leave_what_was_begun(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.forgetting.take().is_none() && self.erasing.take().is_none() {
            self.put_away(window, cx);
        }
        window.focus(&self.rest, cx);
        cx.notify();
    }

    /// Shows them no more. With words that were typed and not saved they
    /// stay as they are, until the person comes back to them.
    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        if !self.showing {
            return;
        }
        if self.has_typed(cx) {
            self.forgetting = None;
            self.erasing = None;
            return;
        }
        self.showing = false;
        self.draft = None;
        self.forgetting = None;
        self.only.clear();
        self.reading = None;
        self.lines = LINES;
        self.erasing = None;
        self.elsewhere = false;
        self.asked = None;
        self.no_question = None;
        self.intents.send(Intent::Close);
        cx.notify();
    }

    /// Puts the field away and gives the keyboard back.
    fn put_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.take().is_some() {
            window.focus(&self.rest, cx);
        }
        cx.notify();
    }

    /// Opens the field for a new fact, or for the one given.
    fn write(&mut self, fact: Option<&Fact>, window: &mut Window, cx: &mut Context<Self>) {
        let says = fact.map_or_else(String::new, |fact| fact.content.clone());
        let filed = fact.map_or_else(String::new, |fact| tags_line(&fact.tags));
        let purpose = fact.map_or(Purpose::New, |fact| {
            Purpose::Correct(fact.id.clone(), fact.revision)
        });
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .default_value(SharedString::from(says))
                .placeholder("One thing worth knowing in every later chat")
                .submit_on_enter(true)
        });
        let tags = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(SharedString::from(filed))
                .placeholder(format!(
                    "Tags to find it by, such as build, style. {MAX_FACT_TAGS} at most"
                ))
        });
        let events = [
            cx.subscribe_in(&input, window, |this, _, event, _, cx| {
                this.typed(event, cx);
            }),
            cx.subscribe_in(&tags, window, |this, _, event, _, cx| {
                this.typed(event, cx);
            }),
        ];
        input.update(cx, |input, cx| input.focus(window, cx));
        self.draft = Some(Draft {
            purpose,
            had: (input.read(cx).value(), tags.read(cx).value()),
            input,
            tags,
            _events: events,
        });
        if fact.is_none() {
            // The new one may carry none of the tags, and would not be seen.
            self.only.clear();
        }
        self.forgetting = None;
        self.asked = None;
        cx.notify();
    }

    /// Enter saves, in either field.
    fn typed(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
            self.save(cx);
        }
    }

    /// Shows only the facts with `tag` too, or no longer only those.
    fn turn(&mut self, tag: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.only.iter().position(|only| only == tag) {
            self.only.remove(at);
        } else {
            self.only.push(tag.to_owned());
        }
        self.asked = None;
        cx.notify();
    }

    /// The facts the person wants to see, the newest first. One they are in
    /// the middle of stays, whatever its tags have become.
    fn wanted<'a>(&self, facts: &'a [Fact]) -> Vec<&'a Fact> {
        let tagged = tagged(facts, &self.only);
        let in_hand = |fact: &Fact| {
            self.forgetting.as_ref() == Some(&fact.id)
                || self
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.purpose.is_about(fact))
        };
        facts
            .iter()
            .rev()
            .filter(|fact| tagged.iter().any(|tagged| tagged.id == fact.id) || in_hand(fact))
            .collect()
    }

    /// Sends what was typed. The field stays until it is saved, so that
    /// words that are refused can be put right.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        let content = draft.input.read(cx).value().to_string();
        let tags = tags_in(&draft.tags.read(cx).value());
        let row = match &draft.purpose {
            Purpose::Correct(id, _) => self.row_of(id),
            Purpose::New | Purpose::Lost => 0,
        };
        let change = draft.purpose.change(content, tags);
        self.send(change, Asked { row, typed: true }, cx);
    }

    fn forget(&mut self, fact: MemoryId, revision: u32, erase: bool, cx: &mut Context<Self>) {
        let row = self.row_of(&fact);
        self.forgetting = None;
        let change = Change::Forget {
            fact,
            revision,
            erase,
        };
        self.send(change, Asked { row, typed: false }, cx);
    }

    /// Has what a fact that is gone said erased from its history.
    fn erase(&mut self, fact: MemoryId, cx: &mut Context<Self>) {
        self.erasing = None;
        self.erased = Some(fact.clone());
        let asked = Asked {
            row: 0,
            typed: false,
        };
        self.send(Change::Erase { fact }, asked, cx);
    }

    fn send(&mut self, change: Change, asked: Asked, cx: &mut Context<Self>) {
        // One at a time. The buttons say so, and Enter does not know.
        if self.view.changing {
            return;
        }
        self.asked = Some(asked);
        self.intents.send(Intent::Change(change));
        cx.notify();
    }

    /// Asks the person for a file, and has everything remembered about the
    /// project written to it. The system's own window asks, also before it
    /// takes a file that is there.
    fn save_to_a_file(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.no_question = None;
        let start = chrome::home().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&start, Some(&name_of_file(&self.project)));
        cx.spawn_in(window, async move |this, cx| {
            // Without an answer the question went away with the window.
            let Ok(answer) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(Some(file)) => this.intents.send(Intent::Save(file)),
                    Ok(None) => {}
                    Err(why) => this.no_question = Some(why.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// What came of saving everything to a file, if the person did.
    fn file(&self, palette: Palette) -> Option<Div> {
        if let Some(why) = &self.no_question {
            let why = shown::one_line(why, REASON_MAX);
            let says = format!("The system could not ask for a file: {why}");
            return Some(line(says, palette.warn));
        }
        let to_file = self.view.to_file.as_ref()?;
        let color = match to_file {
            ToFile::Writing => palette.mute,
            ToFile::Written { .. } => palette.ok,
            ToFile::NotWritten(_) => palette.warn,
        };
        let home = chrome::home();
        Some(line(came_of_the_file(to_file, home.as_deref()), color))
    }

    /// Where a fact stands in the list, which begins with the newest.
    fn row_of(&self, id: &MemoryId) -> usize {
        self.view
            .facts
            .as_ref()
            .and_then(|facts| self.wanted(facts).iter().position(|fact| fact.id == *id))
            .unwrap_or(0)
    }

    /// What came of the latest change, if the person has not gone on, and
    /// whether it belongs beside the words being typed.
    fn news(&self) -> Option<(Asked, &Outcome)> {
        let asked = self.asked?;
        let outcome = self.view.outcome.as_ref()?;
        let typed = asked.typed && self.draft.is_some();
        Some((Asked { typed, ..asked }, outcome))
    }

    /// The field and its buttons.
    fn editor(&self, draft: &Draft, palette: Palette, cx: &Context<Self>) -> Div {
        let (name, save) = match draft.purpose {
            Purpose::Correct(..) => ("What the fact is to say", "Save the correction"),
            Purpose::New | Purpose::Lost => ("A new fact", "Save the fact"),
        };
        let refused = self
            .news()
            .filter(|(asked, _)| asked.typed)
            .map(|(_, outcome)| said(outcome, palette));
        v_flex()
            .gap(space::S2)
            .children((draft.purpose == Purpose::Lost).then(|| line(LOST, palette.warn)))
            .child(Textarea::new(&draft.input).aria_label(name))
            .child(
                Input::new(&draft.tags)
                    .small()
                    .aria_label("Its tags, with commas between them"),
            )
            .children(refused)
            .child(
                h_flex()
                    .gap(space::S3)
                    .child(
                        Button::new("fact-save")
                            .label("Save")
                            .accessibility_label(save)
                            .primary()
                            .xsmall()
                            .disabled(self.view.changing)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )
                    .child(
                        Button::new("fact-cancel")
                            .label("Cancel")
                            .accessibility_label("Save nothing")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.put_away(window, cx);
                            })),
                    ),
            )
    }

    /// The question before a fact is forgotten.
    fn question(&self, fact: &Fact, palette: Palette, cx: &Context<Self>) -> Div {
        let forget = |id: &str, label: &'static str, erase| {
            let (fact, revision) = (fact.id.clone(), fact.revision);
            Button::new(SharedString::from(format!("{id}-{}", fact.as_ref())))
                .label(label)
                .outline()
                .xsmall()
                .disabled(self.view.changing)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.forget(fact.clone(), revision, erase, cx);
                }))
        };
        v_flex()
            .gap(space::S2)
            .child(line(SURE, palette.warn))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(forget("fact-forget-yes", "Forget", false))
                    .child(forget("fact-erase", "Forget and erase its history", true))
                    .child(
                        Button::new("fact-keep")
                            .label("Keep")
                            .accessibility_label("Keep this fact")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.forgetting = None;
                                cx.notify();
                            })),
                    ),
            )
    }

    /// What a fact is filed under. A tag shows the other facts that have it.
    fn tags(&self, fact: &Fact, cx: &Context<Self>) -> Option<Div> {
        let handle = fact.handle();
        let tags = fact.tags.iter().map(|tag| {
            let (on, pressed) = (self.only.contains(tag), tag.clone());
            let name = tag_shown(tag);
            let does = if on {
                format!("Show facts without {name} too")
            } else {
                format!("Show only the facts tagged {name}")
            };
            Button::new(SharedString::from(format!("fact-tag-{handle}-{tag}")))
                .label(name)
                .accessibility_label(does)
                .outline()
                .xsmall()
                .selected(on)
                .on_click(cx.listener(move |this, _, _, cx| this.turn(&pressed, cx)))
        });
        (!fact.tags.is_empty()).then(|| h_flex().flex_wrap().gap(space::S2).children(tags))
    }

    /// Which facts are shown, when it is not all of them.
    fn narrowed(&self, facts: &[Fact], palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let found = tagged(facts, &self.only).len();
        (!self.only.is_empty()).then(|| {
            h_flex()
                .flex_wrap()
                .gap(space::S3)
                .child(line(
                    how_many_of(found, facts.len(), &self.only),
                    palette.text,
                ))
                .child(
                    Button::new("facts-all")
                        .label("Show all facts")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.only.clear();
                            this.asked = None;
                            cx.notify();
                        })),
                )
        })
    }

    /// One fact, with what can be done to it.
    fn row(&self, fact: &Fact, now: u64, palette: Palette, cx: &Context<Self>) -> Div {
        let handle = fact.handle();
        let draft = self
            .draft
            .as_ref()
            .filter(|draft| draft.purpose.is_about(fact));
        let below = if let Some(draft) = draft {
            self.editor(draft, palette, cx)
        } else if self.forgetting.as_ref() == Some(&fact.id) {
            self.question(fact, palette, cx)
        } else {
            let (to_correct, to_forget) = (fact.clone(), fact.id.clone());
            let this_one = Reading::Of(fact.id.clone());
            let read = self.reading.as_ref() == Some(&this_one);
            let buttons = h_flex()
                .gap(space::S3)
                .child(
                    Button::new(SharedString::from(format!("fact-correct-{handle}")))
                        .label("Correct")
                        .accessibility_label("Correct this fact")
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.write(Some(&to_correct), window, cx);
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("fact-forget-{handle}")))
                        .label("Forget")
                        .accessibility_label("Forget this fact")
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.forgetting = Some(to_forget.clone());
                            this.asked = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("fact-history-{handle}")))
                        .label("History")
                        .accessibility_label(if read {
                            "Hide the history of this fact"
                        } else {
                            "Show the history of this fact"
                        })
                        .ghost()
                        .xsmall()
                        .selected(read)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.read((!read).then(|| this_one.clone()), cx);
                        })),
                );
            v_flex()
                .gap(space::S2)
                .child(buttons)
                .children(read.then(|| self.history_of(&fact.id, now, palette, cx)))
        };
        v_flex()
            .gap(space::S2)
            .px(space::S4)
            .py(space::S3)
            .rounded(size::RADIUS)
            .bg(palette.surf)
            .border_1()
            .border_color(palette.line)
            .child(div().typeset(Type::META).child(make_safe(&fact.content)))
            .child(line(about(fact, now), palette.mute))
            .children(self.tags(fact, cx))
            .child(below)
    }

    /// One line of history: what was done, and what the fact said then.
    fn past_line(event: &FactEvent, now: u64, palette: Palette) -> Div {
        let tags: Vec<String> = event.tags.iter().map(|tag| tag_shown(tag)).collect();
        let words = event.content.as_ref().map_or_else(
            || line(without_words(event.action), palette.mute),
            |content| div().typeset(Type::META).child(make_safe(content)),
        );
        v_flex()
            .gap(space::S1)
            .pl(space::S3)
            .border_l_1()
            .border_color(palette.line)
            .child(line(done(event, now), palette.mute))
            .child(words)
            .children((!tags.is_empty()).then(|| line(tags.join(" "), palette.mute)))
    }

    /// What stands in the place of a history that is not there to read.
    fn no_past(past: Option<&Past>, palette: Palette, cx: &Context<Self>) -> Div {
        let Some(Past::Unread(why)) = past else {
            return line("Reading the history…", palette.mute);
        };
        let why = shown::one_line(why, REASON_MAX);
        v_flex()
            .gap(space::S3)
            .child(line(
                format!("The history could not be read: {why}"),
                palette.warn,
            ))
            .child(
                h_flex().child(
                    Button::new("past-again")
                        .label("Try again")
                        .accessibility_label("Try to read the history again")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, _| {
                            this.intents.send(Intent::ShowPast(true));
                        })),
                ),
            )
    }

    /// The history of one fact, the newest first.
    fn history_of(&self, fact: &MemoryId, now: u64, palette: Palette, cx: &Context<Self>) -> Div {
        let Some(Past::Read(events)) = &self.view.past else {
            return Self::no_past(self.view.past.as_ref(), palette, cx);
        };
        v_flex().gap(space::S3).children(
            done_to(events, fact)
                .rev()
                .map(|event| Self::past_line(event, now, palette)),
        )
    }

    /// What the person can do about the words of a fact that is gone: have
    /// them erased, after a question.
    fn eraser(&self, fact: &MemoryId, palette: Palette, cx: &Context<Self>) -> Div {
        let (id, to_erase) = (fact.as_ref().to_owned(), fact.clone());
        if self.erasing.as_ref() != Some(fact) {
            return h_flex().child(
                Button::new(SharedString::from(format!("past-erase-{id}")))
                    .label("Erase what it said")
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.erasing = Some(to_erase.clone());
                        this.asked = None;
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .gap(space::S2)
            .child(line(SURE_TO_ERASE, palette.warn))
            .child(
                h_flex()
                    .gap(space::S3)
                    .child(
                        Button::new(SharedString::from(format!("past-erase-yes-{id}")))
                            .label("Erase")
                            .accessibility_label("Erase what this fact said")
                            .outline()
                            .xsmall()
                            .disabled(self.view.changing)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.erase(to_erase.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new("past-keep")
                            .label("Keep")
                            .accessibility_label("Keep what this fact said")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.erasing = None;
                                cx.notify();
                            })),
                    ),
            )
    }

    /// The history of all facts, the newest first.
    fn history(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let back = h_flex().child(
            Button::new("past-hide")
                .label("Back to the facts")
                .outline()
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| this.read(None, cx))),
        );
        let page = v_flex().gap(space::S4).child(back);
        let Some(Past::Read(events)) = &self.view.past else {
            return page.child(Self::no_past(self.view.past.as_ref(), palette, cx));
        };
        let now = format::now();
        let news = self
            .news()
            .and_then(|(_, outcome)| Some((self.erased.as_ref()?, outcome)));
        let lines = events.iter().rev().take(self.lines).map(|event| {
            let gone = event.action == FactAction::Forgotten;
            Self::past_line(event, now, palette)
                .children(
                    can_be_erased(events, event).then(|| self.eraser(&event.fact, palette, cx)),
                )
                .children(
                    news.filter(|(fact, _)| gone && **fact == event.fact)
                        .map(|(_, outcome)| said(outcome, palette)),
                )
        });
        let older = events.len().saturating_sub(self.lines);
        page.child(line(how_many_changes(events.len()), palette.mute))
            .children(lines)
            .children((older > 0).then(|| {
                h_flex().child(
                    Button::new("past-older")
                        .label("Show older changes")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.lines += LINES;
                            cx.notify();
                        })),
                )
            }))
    }

    /// The other projects that have facts.
    fn others(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let projects = &self.view.elsewhere;
        let home = chrome::home();
        let lines = projects.iter().filter(|_| self.elsewhere).map(|project| {
            div()
                .typeset(Type::META)
                .child(make_safe(&elsewhere_line(project, home.as_deref())))
        });
        (!projects.is_empty()).then(|| {
            v_flex()
                .gap(space::S2)
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(space::S3)
                        .child(line(how_many_elsewhere(projects.len()), palette.mute))
                        .child(
                            Button::new("facts-elsewhere")
                                .label(if self.elsewhere { "Hide" } else { "Show" })
                                .accessibility_label(if self.elsewhere {
                                    "Hide the other projects"
                                } else {
                                    "Show the other projects"
                                })
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.elsewhere = !this.elsewhere;
                                    cx.notify();
                                })),
                        ),
                )
                .children(lines)
        })
    }

    /// The facts, the newest first, with what came of the latest change
    /// where the person asked for it.
    fn list(&self, facts: &[Fact], palette: Palette, cx: &Context<Self>) -> Div {
        let now = format::now();
        let news = self.news().filter(|(asked, _)| !asked.typed);
        let mut parts: Vec<AnyElement> = self
            .wanted(facts)
            .into_iter()
            .map(|fact| self.row(fact, now, palette, cx).into_any_element())
            .collect();
        if let Some((asked, outcome)) = news {
            let at = asked.row.min(parts.len());
            parts.insert(at, said(outcome, palette).into_any_element());
        }
        let new = self
            .draft
            .as_ref()
            .filter(|draft| !matches!(draft.purpose, Purpose::Correct(..)));
        let add = new.map_or_else(
            || {
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(
                        Button::new("fact-add")
                            .label("Add a fact")
                            .outline()
                            .xsmall()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.write(None, window, cx);
                            })),
                    )
                    .child(
                        Button::new("past-show")
                            .label("Show what was changed")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.read(Some(Reading::All), cx);
                            })),
                    )
                    .child(
                        Button::new("facts-to-file")
                            .label("Save to a file…")
                            .accessibility_label("Save the facts and their history to a file")
                            .ghost()
                            .xsmall()
                            .disabled(self.view.to_file == Some(ToFile::Writing))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_to_a_file(window, cx);
                            })),
                    )
            },
            |draft| self.editor(draft, palette, cx),
        );
        v_flex()
            .gap(space::S4)
            .child(line(how_many(facts.len()), palette.mute))
            .child(line(SHARED, palette.mute))
            .child(add)
            .children(self.file(palette))
            .children(self.narrowed(facts, palette, cx))
            .children(parts)
            .children(self.others(palette, cx))
    }

    /// Why the facts could not be read, and another try.
    fn unread(why: &str, palette: Palette, cx: &Context<Self>) -> Div {
        let why = shown::one_line(why, REASON_MAX);
        v_flex()
            .gap(space::S3)
            .child(line(
                format!("What is remembered could not be read: {why}"),
                palette.warn,
            ))
            .child(
                h_flex().child(
                    Button::new("facts-again")
                        .label("Try again")
                        .accessibility_label("Try to read what is remembered again")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| this.show(cx))),
                ),
            )
    }
}

/// What came of a change, as a line.
fn said(outcome: &Outcome, palette: Palette) -> Div {
    let color = if went_wrong(outcome) {
        palette.warn
    } else {
        palette.ok
    };
    line(came_of_it(outcome), color)
}

fn line(says: impl Into<SharedString>, color: gpui_kit::Hsla) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(color)
        .child(says.into())
}

impl Render for FactsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if !self.showing {
            return v_flex().child(
                h_flex().child(
                    Button::new("facts-show")
                        .label("Show what is remembered")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| this.show(cx))),
                ),
            );
        }
        let hide = h_flex().child(
            Button::new("facts-hide")
                .label("Hide what is remembered")
                .ghost()
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| this.leave(cx))),
        );
        let body = match (&self.view.unread, &self.view.facts) {
            (Some(why), _) => Self::unread(why, palette, cx),
            (None, Some(_)) if self.reading == Some(Reading::All) => self.history(palette, cx),
            (None, Some(facts)) => self.list(facts, palette, cx),
            (None, None) => line("Reading what is remembered…", palette.mute),
        };
        v_flex().gap(space::S4).child(hide).child(body)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;

    fn fact(extra: &serde_json::Value) -> Fact {
        let mut whole = json!({
            "id": MemoryId::new(),
            "project": "/work",
            "content": "Tabs.",
            "source": { "origin": "person", "app": APP },
            "created_at": "1970-01-01T00:00:00Z",
            "revision": 1,
        });
        for (name, value) in extra.as_object().into_iter().flatten() {
            whole[name] = value.clone();
        }
        serde_json::from_value(whole).expect("it is a fact")
    }

    fn view(facts: &[Fact], outcome: Option<Outcome>) -> FactsView {
        FactsView {
            open: true,
            facts: Some(Arc::from(facts)),
            outcome,
            ..FactsView::default()
        }
    }

    #[test]
    fn a_file_is_named_after_the_project_and_says_what_is_in_it() {
        assert_eq!(name_of_file("/work/heron"), "heron-remembered.json");
        assert_eq!(name_of_file("/"), "remembered.json");
        let written = |facts, history| ToFile::Written {
            file: "/home/sam/heron.json".into(),
            facts,
            history,
        };
        let home = Some(Path::new("/home/sam"));
        assert_eq!(
            came_of_the_file(&written(1, 3), home),
            "Saved 1 fact and 3 changes to ~/heron.json"
        );
        assert_eq!(
            came_of_the_file(&written(0, 1), None),
            "Saved 0 facts and 1 change to /home/sam/heron.json"
        );
    }

    #[test]
    fn a_fact_says_who_wrote_it_and_when() {
        assert_eq!(
            about(&fact(&json!({})), 3 * 3_600),
            "Saved by you in this app, 3 h ago"
        );
        let other = fact(&json!({
            "source": { "origin": "model", "app": "acton-ai" },
            "updated_at": "1970-01-01T02:00:00Z",
            "updated_by": "person",
        }));
        assert_eq!(
            about(&other, 3 * 3_600),
            "Saved by a model in acton-ai, 3 h ago · corrected by you, 1 h ago"
        );
    }

    fn event(extra: &serde_json::Value) -> FactEvent {
        let mut whole = json!({
            "id": acton_ai::types::MemoryChangeId::new(),
            "fact": MemoryId::new(),
            "project": "/work",
            "action": "saved",
            "content": "Tabs.",
            "by": "person",
            "app": APP,
            "revision": 1,
            "at": "1970-01-01T00:00:00Z",
        });
        for (name, value) in extra.as_object().into_iter().flatten() {
            whole[name] = value.clone();
        }
        serde_json::from_value(whole).expect("it is a line of history")
    }

    #[test]
    fn a_line_of_history_says_who_did_what_where_and_when() {
        let says = |extra| done(&event(&extra), 3 * 3_600);
        assert_eq!(says(json!({})), "Saved by you in this app, 3 h ago");
        assert_eq!(
            says(json!({
                "action": "updated", "by": "model", "app": "acton-ai",
                "session": "main", "turn": 3,
            })),
            "Corrected by a model in acton-ai, in turn 3 of the chat main, 3 h ago"
        );
        let ours = ChatId::new().to_string();
        assert_eq!(
            says(json!({ "action": "forgotten", "by": "model", "session": ours, "turn": 1 })),
            "Forgotten by a model in this app, in turn 1 of a chat, 3 h ago"
        );
        assert_eq!(
            says(json!({ "action": "erased", "app": null, "at": "?" })),
            "Erased by you"
        );
    }

    #[test]
    fn another_project_is_named_as_a_person_writes_it() {
        let named = |facts| {
            let project = Elsewhere {
                project: Arc::from("/home/dana/demo"),
                facts,
            };
            elsewhere_line(&project, Some(Path::new("/home/dana")))
        };
        assert_eq!(named(1), "~/demo: 1 fact");
        assert_eq!(named(3), "~/demo: 3 facts");
    }

    #[test]
    fn a_correction_made_elsewhere_is_told_before_it_is_written_over() {
        let old = fact(&json!({}));
        let mut now = old.clone();
        now.revision = 2;
        let typing = Purpose::Correct(old.id.clone(), 1);

        // The list has moved on, and the person was not told yet.
        let seen = typing
            .clone()
            .after(&view(std::slice::from_ref(&now), None));
        assert_eq!(seen, typing);

        let refused = Outcome::NotDone(Why::ChangedSince(Box::new(now.clone())));
        let told = typing.after(&view(&[now], Some(refused)));
        assert_eq!(told, Purpose::Correct(old.id, 2));
    }

    #[test]
    fn words_for_a_fact_that_went_away_become_a_new_one() {
        let typing = Purpose::Correct(fact(&json!({})).id, 1);
        // Facts that were not read yet say nothing about it.
        assert_eq!(typing.clone().after(&FactsView::default()), typing);

        let lost = typing.after(&view(&[], None));
        assert_eq!(lost, Purpose::Lost);
        assert_eq!(
            lost.change("Spaces.".to_owned(), vec!["style".to_owned()]),
            Change::Add {
                content: "Spaces.".to_owned(),
                tags: vec!["style".to_owned()],
            }
        );
    }

    #[test]
    fn a_key_that_was_left_out_is_told_after_what_was_done() {
        let done = "The fact was saved.";
        assert_eq!(and_the_secret(done, false), done);
        let said = and_the_secret(done, true);
        assert!(said.starts_with(done), "{said}");
        assert!(said.contains("[redacted]"), "{said}");
    }

    #[test]
    fn what_was_not_done_is_never_said_to_be() {
        let now = Box::new(fact(&json!({})));
        for why in [
            Why::Gone,
            Why::ChangedSince(now),
            Why::Full(200),
            Why::Said(Arc::from("a fact needs some text")),
        ] {
            let outcome = Outcome::NotDone(why);
            assert!(went_wrong(&outcome));
            assert!(
                came_of_it(&outcome).starts_with("Nothing was"),
                "{outcome:?}"
            );
        }
        let unknown = Outcome::NotDone(Why::Unknown(Arc::from("busy")));
        assert!(came_of_it(&unknown).contains("may or may not"));
    }

    #[test]
    fn a_history_that_still_has_the_text_says_so() {
        let gone = |history| Outcome::Forgotten {
            fact: MemoryId::new(),
            history,
        };
        assert!(came_of_it(&gone(History::Kept)).contains("still in its history"));
        assert!(!went_wrong(&gone(History::Kept)));
        assert!(!went_wrong(&gone(History::Erased)));
        let left = gone(History::CopiesLeft(1));
        assert!(went_wrong(&left));
        assert!(came_of_it(&left).contains("one older file could not be reached and still has"));
        assert!(went_wrong(&gone(History::NotErased(Arc::from("busy")))));
    }

    #[test]
    fn the_list_says_how_many_have_the_tags() {
        let tags = |tags: &[&str]| tags.iter().map(|&tag| tag.to_owned()).collect::<Vec<_>>();
        assert_eq!(
            how_many_of(0, 1, &tags(&["build"])),
            "No fact is tagged #build."
        );
        assert_eq!(
            how_many_of(1, 12, &tags(&["build"])),
            "1 of 12 facts is tagged #build."
        );
        assert_eq!(
            how_many_of(3, 12, &tags(&["build", "style"])),
            "3 of 12 facts are tagged #build and #style."
        );
    }

    #[test]
    fn the_list_says_how_many_there_are() {
        assert!(how_many(0).starts_with("Nothing"));
        assert!(how_many(1).starts_with("1 fact."));
        assert!(how_many(12).starts_with("12 facts."));
    }
}
