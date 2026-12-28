//! Where the person goes through what is remembered about the project:
//! sees each fact, adds one, corrects it, files it under tags or has it
//! forgotten.
//!
//! The panel draws what the facts' actor publishes and sends back what the
//! person does. It asks for the facts only when the person wants to see
//! them. Of its own it holds the words that are being typed, the fact the
//! person may be about to forget, and the tags whose facts they want to
//! see.
//!
//! What a fact says was written by a model or by a person, so it stands
//! apart from the window's own words and with nothing hidden in it.

use acton_ai::approval::make_safe;
use acton_ai::memory::facts::{MAX_FACT_TAGS, MAX_FACTS_PER_PROJECT, MAX_TAG_CHARS};
use acton_ai::memory::{Fact, FactOrigin};
use acton_ai::types::MemoryId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, SharedString, Subscription, Task, Window, div,
};

use super::format;
use crate::memory::desk::{FactsBridge, Intent, Intents};
use crate::memory::facts::{Change, FactsView, History, Outcome, Why, tagged, tags_in, tags_line};
use crate::setup::APP;
use crate::theme::{self, Palette, Type, Typeset as _, size, space};
use crate::trust::shown;

/// The most of a reason that is shown.
const REASON_MAX: usize = 300;

/// What stands over the list.
const SHARED: &str = "The app and the acton-ai command share these. A chat that uses project \
                      memory is told of a change with your next message.";

/// What the person is asked before a fact is forgotten.
const SURE: &str = "Forget this? What it said stays in the fact's history on this machine, unless \
                    you erase it too. Neither can be taken back here.";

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

/// A tag as it stands on a fact.
fn tag_shown(tag: &str) -> String {
    format!("#{}", shown::one_line(tag, MAX_TAG_CHARS))
}

/// Who wrote a fact and when.
fn about(fact: &Fact, now: u64) -> String {
    let who = |origin| match origin {
        FactOrigin::Model => "a model",
        FactOrigin::Person => "you",
    };
    let place = fact
        .source
        .app
        .as_deref()
        .map(|app| match app {
            APP => " in this app".to_owned(),
            other => format!(" in {}", shown::one_line(other, 40)),
        })
        .unwrap_or_default();
    let when = |stamp: &str| match format::ago(stamp, now) {
        ago if ago.is_empty() => ago,
        ago => format!(", {ago}"),
    };
    let saved = format!(
        "Saved by {}{place}{}",
        who(fact.source.origin),
        when(&fact.created_at)
    );
    let changed = fact.updated_at.as_deref().map(|at| {
        let by = fact
            .updated_by
            .map_or_else(String::new, |origin| format!(" by {}", who(origin)));
        format!("corrected{by}{}", when(at))
    });
    [Some(saved), changed]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What came of a change, in the window's words.
fn came_of_it(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Saved(_) => "Saved.".to_owned(),
        Outcome::AlreadySaved(_) => {
            "That is remembered already, word for word. Nothing was changed, its tags included."
                .to_owned()
        }
        Outcome::Corrected(_) => "Corrected.".to_owned(),
        Outcome::Forgotten { history, .. } => match history {
            History::Kept => "Forgotten. What it said is still in its history.".to_owned(),
            History::Erased => "Forgotten, and what it said is erased from its history.".to_owned(),
            History::CopiesLeft(copies) => format!(
                "Forgotten and erased, but {} could not be reached and still {} it. It is erased \
                 there when project memory is next opened.",
                if *copies == 1 {
                    "one older file".to_owned()
                } else {
                    format!("{copies} older files")
                },
                if *copies == 1 { "has" } else { "have" },
            ),
            History::NotErased(why) => format!(
                "Forgotten, but what it said could not be erased from its history: {}",
                shown::one_line(why, REASON_MAX)
            ),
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

/// The facts of the project, for the person to go through.
pub(super) struct FactsPanel {
    intents: Intents,
    view: FactsView,
    /// Whether the person wants to see them.
    showing: bool,
    draft: Option<Draft>,
    /// The fact the person may be about to forget.
    forgetting: Option<MemoryId>,
    /// The tags whose facts the person wants to see. All facts without any.
    only: Vec<String>,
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
        let FactsBridge { intents, mut feed } = facts;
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
            showing: false,
            draft: None,
            forgetting: None,
            only: Vec::new(),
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
        cx.notify();
    }

    /// Shows the facts, or asks for them again when they could not be read.
    fn show(&mut self, cx: &mut Context<Self>) {
        self.showing = true;
        self.intents.send(Intent::Open);
        cx.notify();
    }

    /// Shows them no more. What was typed and not saved goes with them.
    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        if !self.showing {
            return;
        }
        self.showing = false;
        self.draft = None;
        self.forgetting = None;
        self.only.clear();
        self.asked = None;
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

    fn send(&mut self, change: Change, asked: Asked, cx: &mut Context<Self>) {
        // One at a time. The buttons say so, and Enter does not know.
        if self.view.changing {
            return;
        }
        self.asked = Some(asked);
        self.intents.send(Intent::Change(change));
        cx.notify();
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
            h_flex()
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
                h_flex().child(
                    Button::new("fact-add")
                        .label("Add a fact")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.write(None, window, cx);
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
            .children(self.narrowed(facts, palette, cx))
            .children(parts)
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
