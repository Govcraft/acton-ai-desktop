//! The page that checks an answer: what a right one must have, whether this
//! one has it, and keeping that with the question as a case.
//!
//! The page draws what the front publishes of the turn at hand
//! ([`Checking`]) and sends back what the person does. Of its own it holds
//! the checks being written. They are put to the answer as they are typed
//! ([`draft`]), and running the turn again holds the answers to them
//! ([`runs`]). Checks that were written for a turn and not kept are there
//! again when the person comes back to it, for as long as the window has
//! the chat.

mod beside;
mod beside_words;
pub(super) mod run_words;
mod runs;
pub(super) mod words;

use std::collections::HashMap;
use std::sync::Arc;

use acton_ai::case::{EarlierCalls, Kept, Observed};
use acton_ai::types::{CheckId, TurnId};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, Entity, FocusHandle, SharedString, Subscription,
    WeakEntity, Window, div,
};

use super::calls::block;
use super::settings::{self, Behind};
use super::window::ChatWindow;
use super::{chrome, sent};
use crate::bridge::Intents;
use crate::chat::{Checking, Intent, Keeping, Proposing, Which};
use crate::checks::Turn;
use crate::checks::draft::{self, Judged, Kind, Line, Stands};
use crate::theme::{self, Palette, Type, Typeset as _, size, space};

pub(super) use run_words::over_the_box;
pub(super) use runs::{stop_here, two_lines};

/// The page's name, on the button that opens it and at its top.
pub const NAME: &str = "Check this answer";

/// A check being written.
struct Field {
    /// Tells it from the others, wherever it stands.
    id: usize,
    kind: Kind,
    input: Entity<TextareaState>,
    _events: Subscription,
}

/// The page, without its name and the way back.
pub(super) struct CheckPage {
    intents: Intents,
    /// The window with the page that asks the kept questions, where there
    /// is one.
    to_the_kept: Option<WeakEntity<ChatWindow>>,
    checking: Option<Checking>,
    /// The number of the turn at hand in the chat, where that is known.
    number: Option<usize>,
    fields: Vec<Field>,
    /// The name the next field gets.
    next: usize,
    /// How the answer stands to the fields.
    judged: Judged,
    /// The turn the fields are for.
    of: Option<TurnId>,
    /// The proposal whose checks are among the fields already.
    taken_in: Option<CheckId>,
    /// What was written for the other turns.
    written: HashMap<TurnId, Vec<Line>>,
    /// How often the turn is to be run again, and the run that is open.
    asked: runs::Asked,
}

impl CheckPage {
    pub(super) fn new(intents: Intents, to_the_kept: Option<WeakEntity<ChatWindow>>) -> Self {
        Self {
            intents,
            to_the_kept,
            checking: None,
            number: None,
            fields: Vec::new(),
            next: 0,
            judged: Judged::default(),
            of: None,
            taken_in: None,
            written: HashMap::new(),
            asked: runs::Asked::default(),
        }
    }

    /// Takes in what the front says. `number` finds a turn's place in the
    /// chat. Says whether a question was kept.
    pub(super) fn take(
        &mut self,
        checking: Option<&Checking>,
        number: impl FnOnce(&TurnId) -> Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.checking.as_ref() == checking {
            return false;
        }
        let has_kept_one = keeps_another(self.checking.as_ref(), checking);
        self.checking = checking.cloned();
        let turn = checking.and_then(|checking| checking.turn.clone());
        self.number = turn.as_ref().and_then(|turn| number(&turn.id));
        if self.of.as_ref() != turn.as_ref().map(|turn| &turn.id) {
            self.go_over_to(turn.as_deref(), window, cx);
        }
        if let Some(Proposing::Came(proposal)) = checking.map(|checking| &checking.proposing)
            && self.taken_in.as_ref() != Some(&proposal.check)
        {
            self.taken_in = Some(proposal.check.clone());
            let more = draft::added(&self.lines(cx), draft::lines(&proposal.expect));
            // A line nobody wrote on makes room for them.
            self.fields
                .retain(|field| !field.input.read(cx).value().trim().is_empty());
            for line in more {
                self.add(line, window, cx);
            }
        }
        self.judge(cx);
        has_kept_one
    }

    /// Puts away what was written for the last turn and takes out what
    /// there is for this one.
    fn go_over_to(&mut self, turn: Option<&Turn>, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        if let Some(of) = self.of.take() {
            self.written.insert(of, lines);
        }
        self.of = turn.map(|turn| turn.id.clone());
        self.taken_in = None;
        self.fields.clear();
        let Some(turn) = turn else {
            return;
        };
        let lines = self
            .written
            .remove(&turn.id)
            .or_else(|| turn.checks.as_ref().map(draft::lines))
            .filter(|lines| !lines.is_empty())
            .unwrap_or_else(|| vec![Line::new(Kind::Contains, "")]);
        for line in lines {
            self.add(line, window, cx);
        }
    }

    fn add(&mut self, line: Line, window: &mut Window, cx: &mut Context<Self>) {
        let Line { kind, text } = line;
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .default_value(SharedString::from(text))
                .placeholder(words::hint(kind))
                .submit_on_enter(true)
        });
        let events = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.judge(cx);
            }
        });
        self.fields.push(Field {
            id: self.next,
            kind,
            input,
            _events: events,
        });
        self.next += 1;
    }

    /// Adds a line for the person to write on. One about a tool begins with
    /// one the turn called.
    fn add_one(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let there = self.lines(cx);
        let is_there = |name: &String| {
            there
                .iter()
                .any(|line| line.kind == kind && line.text == *name)
        };
        let turn = self.at_hand();
        let name = turn
            .filter(|_| kind == Kind::Called)
            .map(words::tools_called)
            .and_then(|names| names.into_iter().find(|name| !is_there(name)));
        self.add(Line::new(kind, name.unwrap_or_default()), window, cx);
        if let Some(field) = self.fields.last() {
            field.input.update(cx, |input, cx| input.focus(window, cx));
        }
        self.judge(cx);
    }

    fn remove(&mut self, id: usize, cx: &mut Context<Self>) {
        self.fields.retain(|field| field.id != id);
        self.judge(cx);
    }

    fn lines(&self, cx: &Context<Self>) -> Vec<Line> {
        self.fields
            .iter()
            .map(|field| Line::new(field.kind, field.input.read(cx).value().to_string()))
            .collect()
    }

    fn at_hand(&self) -> Option<&Turn> {
        self.checking.as_ref()?.turn.as_deref()
    }

    /// Puts the answer to every line.
    fn judge(&mut self, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        self.judged = self.at_hand().map_or_else(Judged::default, |turn| {
            draft::judge(&lines, &Observed::of(&turn.record))
        });
        cx.notify();
    }

    fn keep(&self, earlier: Option<EarlierCalls>) {
        if let (Some(turn), Some(expect)) = (&self.of, &self.judged.expect) {
            self.intents.send(Intent::KeepCheck {
                turn: turn.clone(),
                expect: Box::new(expect.clone()),
                earlier,
            });
        }
    }

    /// Which turn it is, and the way to the ones beside it.
    fn place(&self, checking: &Checking, turn: &Turn, cx: &Context<Self>) -> Div {
        let stays = matches!(checking.keeping, Keeping::UnderWay(_));
        let to = |id: &'static str, label: &'static str, turn: &Option<TurnId>| {
            let turn = turn.clone();
            Button::new(id)
                .label(label)
                .outline()
                .xsmall()
                .disabled(turn.is_none() || stays)
                .on_click(cx.listener(move |this, _, _, _| {
                    if let Some(turn) = turn.clone() {
                        let which = Which::Turn(turn);
                        this.intents.send(Intent::Check { which });
                    }
                }))
        };
        let several = turn.earlier.is_some() || turn.later.is_some();
        h_flex()
            .justify_between()
            .gap(space::S5)
            .child(
                div()
                    .typeset(Type::UI_STRONG)
                    .child(sent::turn(self.number, &turn.id.to_string())),
            )
            .children(several.then(|| {
                h_flex()
                    .flex_none()
                    .gap(space::S3)
                    .child(to("check-earlier", "Earlier turn", &turn.earlier))
                    .child(to("check-later", "Later turn", &turn.later))
            }))
    }

    /// The checks, how the answer stands to them, and what adds more.
    fn checks(&self, checking: &Checking, palette: Palette, cx: &Context<Self>) -> Div {
        let fields = self.fields.iter().enumerate().map(|(index, field)| {
            let stands = self.judged.lines.get(index).unwrap_or(&Stands::Blank);
            line(field, index + 1, stands, palette, cx)
        });
        let (verdict, warns) = words::verdict(&self.judged);
        let color = if warns { palette.warn } else { palette.text };
        sent::section(
            "WHAT A RIGHT ANSWER MUST HAVE",
            v_flex()
                .gap(space::S5)
                .children(fields)
                .child(self.adding(palette, cx))
                .child(
                    div()
                        .id("check-verdict")
                        .typeset(Type::UI_STRONG)
                        .text_color(color)
                        .child(SharedString::from(verdict)),
                )
                .children(proposing(checking, palette, cx)),
            palette,
        )
    }

    /// A button for each kind of check that can still be added.
    fn adding(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let is_taken =
            |kind: Kind| kind.stands_once() && self.fields.iter().any(|field| field.kind == kind);
        let kinds = Kind::ALL
            .into_iter()
            .enumerate()
            .filter(|(_, kind)| !is_taken(*kind))
            .map(|(index, kind)| {
                Button::new(("check-add", index))
                    .label(words::adds(kind))
                    .accessibility_label(format!("Add a check: {}", words::asks(kind)))
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_one(kind, window, cx);
                    }))
            });
        h_flex()
            .flex_wrap()
            .gap(space::S2)
            .child(sent::quiet("Add a check:", palette))
            .children(kinds)
    }

    /// What keeping the turn takes along, the buttons that keep it and what
    /// came of that.
    fn keeping(
        &self,
        checking: &Checking,
        turn: &Turn,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let along = match &turn.takes_along {
            Ok(along) => along,
            Err(why) => {
                return sent::section(
                    "KEEP IT",
                    sent::quiet(words::makes_none(why), palette),
                    palette,
                );
            }
        };
        let under_way = matches!(checking.keeping, Keeping::UnderWay(_));
        // The same checks once more would be the same case twice.
        let is_done = matches!(
            &checking.keeping,
            Keeping::Done { with, .. } if self.judged.expect.as_ref() == Some(with)
        );
        let can = self.judged.expect.is_some() && !under_way && !is_done;
        let button = |id: &'static str, label: SharedString, earlier: Option<EarlierCalls>| {
            Button::new(id)
                .label(label)
                .xsmall()
                .disabled(!can)
                .on_click(cx.listener(move |this, _, _, _| this.keep(earlier)))
        };
        let buttons = if along.calls.is_empty() {
            let file = crate::checks::DATASET;
            let label = SharedString::from(format!("Keep in {file}"));
            h_flex().child(button("check-keep", label, None).primary())
        } else {
            let all = SharedString::from("Keep with what they returned");
            let less = SharedString::from("Keep without the results");
            h_flex()
                .flex_wrap()
                .gap(space::S3)
                .child(button("check-keep-all", all, Some(EarlierCalls::Keep)).primary())
                .child(
                    button("check-keep-less", less, Some(EarlierCalls::WithoutResults)).outline(),
                )
        };
        let file = super::format::folder(&checking.dataset, chrome::home().as_deref());
        let calls = words::calls(along).into_iter().map(|call| {
            div()
                .typeset(Type::META)
                .text_color(palette.mute)
                .child(SharedString::from(call))
        });
        let along = words::goes_along(along).map(|said| {
            v_flex()
                .gap(space::S3)
                .child(sent::quiet(said, palette))
                .child(v_flex().gap(space::S1).children(calls))
        });
        let outcome = match &checking.keeping {
            Keeping::No => None,
            Keeping::UnderWay(_) => Some(sent::quiet("Keeping it.", palette)),
            Keeping::Failed(why) => Some(said(words::not_kept(why), palette.warn)),
            Keeping::Done { kept, .. } => Some(self.done(kept, palette)),
        };
        sent::section(
            "KEEP IT",
            v_flex()
                .gap(space::S4)
                .child(sent::quiet(
                    format!(
                        "The question goes to {file} with these checks. It can then be asked \
                         again after a change to a prompt or a model, here or by the acton-ai \
                         command, to see whether the answer is still right."
                    ),
                    palette,
                ))
                .children(along)
                .child(buttons)
                .children(outcome),
            palette,
        )
    }

    /// The case as it was kept, and what to do with it.
    fn done(&self, kept: &Arc<Kept>, palette: Palette) -> Div {
        let command = words::command(&kept.dataset, &kept.made.asks_first);
        let copied = command.clone();
        let notes = words::notes(kept)
            .into_iter()
            .map(|note| sent::quiet(note, palette));
        let ask = self.to_the_kept.clone().map(|chat| {
            Button::new("check-ask-kept")
                .label("Ask the kept questions")
                .outline()
                .xsmall()
                .on_click(move |_, window, cx| {
                    // Fails only when the window has closed.
                    let _ = chat.update(cx, |chat, cx| chat.toggle_kept(window, cx));
                })
        });
        v_flex()
            .gap(space::S4)
            .child(said(
                words::kept(kept, chrome::home().as_deref()),
                palette.text,
            ))
            .children(ask.map(|ask| h_flex().child(ask)))
            .child(sent::quiet(
                "This asks every question in the file again, with the command's own setup:",
                palette,
            ))
            .child(block("check-command", &command))
            .child(
                h_flex().child(
                    Button::new("check-copy-command")
                        .label("Copy the command")
                        .outline()
                        .xsmall()
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                        }),
                ),
            )
            .children(notes)
    }
}

impl Render for CheckPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let page = v_flex().gap(space::S6);
        let Some(checking) = &self.checking else {
            return page.child(sent::quiet(
                "Nothing in this chat can be checked: its turns are not on record.",
                palette,
            ));
        };
        let not_there = checking.not_there.as_ref().map(|why| {
            let why = why.as_ref().map_or_else(
                || "No turn of this chat is on record yet.".to_owned(),
                |why| sent::not_there(why),
            );
            said(why, palette.warn)
        });
        let Some(turn) = checking.turn.as_deref() else {
            let reads = checking.reading.is_some();
            return page
                .children(not_there)
                .children(reads.then(|| sent::quiet("Reading the record of the turn.", palette)));
        };
        page.child(self.place(checking, turn, cx))
            .children(not_there)
            .child(answer(turn, palette))
            .child(self.checks(checking, palette, cx))
            .child(self.keeping(checking, turn, palette, cx))
            .child(self.run_it_again(checking, turn, palette, cx))
            .children(
                checking
                    .running
                    .of(&turn.id)
                    .map(|batch| self.came_out(batch, turn, palette, cx)),
            )
    }
}

pub(super) fn said(words: impl Into<SharedString>, color: gpui_kit::Hsla) -> Div {
    div()
        .typeset(Type::UI)
        .text_color(color)
        .child(words.into())
}

/// A check: what it asks, how the answer stands to it, and its text.
fn line(
    field: &Field,
    number: usize,
    stands: &Stands,
    palette: Palette,
    cx: &Context<CheckPage>,
) -> Div {
    let asks = words::asks(field.kind);
    let id = field.id;
    let color = match stands {
        Stands::Passes => palette.ok,
        _ => palette.warn,
    };
    v_flex()
        .gap(space::S2)
        .child(
            h_flex()
                .gap(space::S4)
                .child(div().flex_1().min_w_0().typeset(Type::UI).child(asks))
                .children(words::stands(stands).map(|word| {
                    div()
                        .flex_none()
                        .typeset(Type::META)
                        .text_color(color)
                        .child(word)
                }))
                .child(
                    Button::new(("check-remove", id))
                        .label("Remove")
                        .accessibility_label(format!("Remove check {number}: {asks}"))
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx))),
                ),
        )
        .child(Textarea::new(&field.input).aria_label(format!("Check {number}: {asks}")))
        .children(words::why(stands).map(|why| said(why, palette.warn)))
}

/// The question and what the model answered.
fn answer(turn: &Turn, palette: Palette) -> Div {
    let text = Observed::of(&turn.record).answer.trim();
    let body = if text.is_empty() {
        sent::quiet("The turn ended without an answer.", palette).into_any_element()
    } else {
        div()
            .id("check-answer")
            .max_h(size::ANSWER)
            .overflow_y_scroll()
            .child(block(format!("check-answer-{}", turn.id), text))
            .into_any_element()
    };
    sent::section(
        "THE ANSWER",
        v_flex()
            .gap(space::S3)
            .children(sent::wrote(turn.message.as_deref()).map(|wrote| sent::quiet(wrote, palette)))
            .child(body)
            .children(words::called(turn).map(|called| sent::quiet(called, palette))),
        palette,
    )
}

/// Asking the model for checks, where it may be asked, and what came of it.
fn proposing(checking: &Checking, palette: Palette, cx: &Context<CheckPage>) -> Option<Div> {
    if !checking.asks_a_model {
        return None;
    }
    let ask = |label: &'static str| {
        Button::new("check-propose")
            .label(label)
            .outline()
            .xsmall()
            .on_click(cx.listener(|this, _, _, _| this.intents.send(Intent::ProposeCheck)))
    };
    let row = h_flex().flex_wrap().gap(space::S4);
    let costs = "It is a request of its own, and counts toward what you spend.";
    let row = match &checking.proposing {
        Proposing::No => row
            .child(ask("Ask the model to propose checks"))
            .child(sent::quiet(costs, palette)),
        Proposing::Asked => row
            .child(sent::quiet("The model is thinking of checks.", palette))
            .child(
                Button::new("check-skip")
                    .label("Skip")
                    .accessibility_label("Do not wait for the model's checks")
                    .outline()
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, _| this.intents.send(Intent::SkipCheck))),
            ),
        Proposing::Came(proposal) => row
            .child(ask("Ask for others"))
            .children(words::took(&proposal.usage).map(|took| sent::quiet(took, palette))),
        Proposing::None(why) => {
            let why = words::not_proposed(why);
            return Some(
                v_flex()
                    .gap(space::S3)
                    .children(why.map(|why| said(why, palette.warn)))
                    .child(
                        row.child(ask("Ask again"))
                            .child(sent::quiet(costs, palette)),
                    ),
            );
        }
    };
    Some(v_flex().child(row))
}

/// Whether a question was kept between `was` and `is`.
fn keeps_another(was: Option<&Checking>, is: Option<&Checking>) -> bool {
    let now = is.map(|checking| &checking.keeping);
    matches!(now, Some(Keeping::Done { .. })) && now != was.map(|checking| &checking.keeping)
}

/// A page with its name, in the place of the chat. A chat that waits for
/// the person says so above it, as it does above the settings.
pub(super) fn pane<P: Render>(
    name: &'static str,
    page: &Entity<P>,
    chat: Option<&Behind>,
    focus: &FocusHandle,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> AnyElement {
    v_flex()
        .track_focus(focus)
        .flex_1()
        .min_h_0()
        .children(
            chat.filter(|chat| chat.asks)
                .map(|chat| settings::waiting(chat, palette, cx)),
        )
        .child(
            div()
                .id(name)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(space::S7)
                .py(space::S6)
                .child(
                    v_flex()
                        .max_w(size::FIGURES)
                        .gap(space::S6)
                        .child(sent::head(name, cx))
                        .child(page.clone()),
                ),
        )
        .into_any_element()
}
