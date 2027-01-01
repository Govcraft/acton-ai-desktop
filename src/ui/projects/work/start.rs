//! What the coordinator wants to start and the person decides about: a yes, a
//! no, a no with words, or a limit for the whole project, within which it
//! starts tasks without asking.
//!
//! One question is up at a time, over the box of the project's conversation.
//! Nothing answers it but its own buttons, and those open a moment after it
//! came: the person may be about to press what was there before.

use std::time::Instant;

use acton_ai::accounting::Allowance;
use acton_ai::projects::work::coordinator::{AskedStart, MOST_STARTS, StartAnswer, WhyAsked};
use acton_ai::types::StartQuestionId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable as _, SharedString, Subscription,
    Window, div,
};

use super::{Asked, Board, FromBoard};
use crate::chat::state::OPENS_AFTER;
use crate::tasks::{COORDINATOR, Order};
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown::one_line;
use crate::ui::check::said;
use crate::ui::kept_file::setting;
use crate::ui::projects::limit;
use crate::ui::projects::words::LINE_MAX;
use crate::ui::scrolls;
use crate::ui::sent;

/// How much is shown of a name.
const NAME_MAX: usize = 60;

/// Why a limit without a figure doesn't answer the question.
const NO_FIGURE: &str = "Give an amount in dollars, in tokens, or both.";

/// The question that is up.
pub(super) struct StartAsked {
    id: StartQuestionId,
    since: Instant,
    /// The first answer.
    focus: FocusHandle,
    writes: Option<Writes>,
    /// Whether an answer is on its way.
    is_answered: bool,
}

/// What the person writes to answer it with.
enum Writes {
    /// What goes with a no.
    No {
        words: Entity<TextareaState>,
        _events: Subscription,
    },
    /// A limit for the project.
    Limit {
        fields: limit::Fields,
        under_way: bool,
        trouble: Option<String>,
        _events: [Subscription; 2],
    },
}

impl Writes {
    fn focus(&self, cx: &App) -> FocusHandle {
        match self {
            Self::No { words, .. } => words.read(cx).focus_handle(cx),
            Self::Limit { fields, .. } => fields.focus(cx),
        }
    }
}

/// Who would do it, on what, and how, and in which `folder` where that has
/// to be said.
fn who(asked: &AskedStart, folder: Option<String>) -> String {
    let agent = asked.agent.as_deref();
    let agent = agent.map_or_else(
        || "No agent in particular".to_owned(),
        |name| one_line(name, NAME_MAX),
    );
    let how = if asked.writes {
        "may change files"
    } else {
        "only looks"
    };
    let provider = one_line(&asked.provider, NAME_MAX);
    let folder = folder.map_or_else(String::new, |folder| format!(" · in {folder}"));
    format!("{agent} · {provider} · {how}{folder}")
}

/// That it would not begin with the person's own files.
fn begins_with(asked: &AskedStart) -> Option<String> {
    let from = asked.from_task?;
    Some(format!(
        "It begins with what task {from} changed, which you have not merged."
    ))
}

/// What it wants, over the question.
fn heading(asked: &AskedStart) -> String {
    match asked.task {
        Some(number) if asked.clashes.is_some() => {
            format!("IT WANTS TASK {number} FITTED TO YOUR BRANCH")
        }
        None => "IT WANTS TO START A TASK".to_owned(),
        Some(number) => format!("IT WANTS TO GO ON WITH TASK {number}"),
    }
}

/// What the agent would be told, or what it would put right.
fn what(asked: &AskedStart) -> SharedString {
    let Some(files) = &asked.clashes else {
        return asked.words.clone().into();
    };
    let files = files.iter().map(|file| file.to_string_lossy());
    let files = files.collect::<Vec<_>>().join(", ");
    format!(
        "Your branch changed in the same places since: {}.",
        one_line(&files, LINE_MAX)
    )
    .into()
}

/// Why the person is asked.
fn why(why: WhyAsked) -> String {
    match why {
        WhyAsked::NoBudget => {
            "You are asked because the project has no limit and this provider is not on this \
             machine."
                .to_owned()
        }
        WhyAsked::ManyStarts => {
            format!("You are asked because it started {MOST_STARTS} since you last wrote to it.")
        }
        WhyAsked::EachTime => "You are asked each time, as the project's settings say.".to_owned(),
        WhyAsked::PersonsTask => {
            "You are asked because you handed this task out yourself.".to_owned()
        }
        WhyAsked::ChangesWhatIsThere => {
            "You are asked because the change that is there now becomes another one. You see it \
             before anything is merged, and can go back to this one."
                .to_owned()
        }
        // And whatever reason a later engine has.
        _ => "It needs your yes.".to_owned(),
    }
}

/// How many questions wait behind this one.
fn more(asks: usize) -> Option<String> {
    match asks {
        0 | 1 => None,
        2 => Some("One more start to answer after this one.".to_owned()),
        many => Some(format!(
            "{} more starts to answer after this one.",
            many - 1
        )),
    }
}

impl Board {
    /// What waits for an answer, the oldest first.
    fn starts(&self) -> &[AskedStart] {
        self.tasks().map_or(&[], |view| &view.asks)
    }

    /// The question that is up, as the engine has it.
    fn start_now(&self) -> Option<(&StartAsked, &AskedStart)> {
        let up = self.start.as_ref()?;
        let asked = self.starts().iter().find(|asked| asked.id == up.id)?;
        Some((up, asked))
    }

    /// Puts the oldest question up. What was written to answer one that is
    /// gone goes to the box, and the keyboard with it.
    pub(super) fn follow_the_starts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let up = self.start.as_ref().map(|up| up.id.clone());
        if up.is_some() && self.start_now().is_some() {
            return;
        }
        let first = self.starts().first().map(|asked| asked.id.clone());
        if let Some(gone) = self.start.take() {
            let written = gone.writes.as_ref();
            let focus = written.map_or_else(|| gone.focus.clone(), |written| written.focus(cx));
            let had_keyboard = focus.is_focused(window);
            // A no that was sent is not to be sent again.
            if let Some(Writes::No { words, .. }) = written.filter(|_| !gone.is_answered) {
                let words = words.read(cx).value().trim().to_owned();
                self.joins_the_box(COORDINATOR, &words, window, cx);
            }
            if had_keyboard {
                self.to_the_box(window, cx);
            }
        }
        self.start = first.map(|id| StartAsked {
            id,
            since: Instant::now(),
            focus: cx.focus_handle(),
            writes: None,
            is_answered: false,
        });
        if self.start.is_some() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(OPENS_AFTER).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }

    /// What takes the keyboard of the question that is up.
    pub(super) fn start_at(&self, cx: &App) -> Option<FocusHandle> {
        let (up, _) = self.start_now()?;
        let written = up.writes.as_ref();
        Some(written.map_or_else(|| up.focus.clone(), |written| written.focus(cx)))
    }

    /// Takes the keyboard to the question that is up, and from there back to
    /// the box. Says whether one is up.
    pub(super) fn go_to_a_start(&mut self, window: &mut Window, cx: &mut App) -> bool {
        if self.has_begun() {
            return false;
        }
        let Some(to) = self.start_at(cx) else {
            return false;
        };
        self.shows_tasks = false;
        let to = if to.is_focused(window) {
            self.focus(cx)
        } else {
            to
        };
        window.focus(&to, cx);
        true
    }

    /// Puts away what is written to answer a question, and says whether there
    /// was something. The question stays.
    pub(super) fn leaves_a_start(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(up) = &mut self.start else {
            return false;
        };
        let is_saving = matches!(
            up.writes,
            Some(Writes::Limit {
                under_way: true,
                ..
            })
        );
        if is_saving {
            return true;
        }
        if up.writes.take().is_none() {
            return false;
        }
        window.focus(&up.focus.clone(), cx);
        cx.notify();
        true
    }

    fn answers_the_start(
        &mut self,
        answer: StartAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(up) = &mut self.start else { return };
        if up.is_answered || up.since.elapsed() < OPENS_AFTER {
            return;
        }
        up.is_answered = true;
        let id = up.id.clone();
        self.ask(Order::AnswerStart(id, answer), Asked::Start);
        self.to_the_box(window, cx);
        cx.notify();
    }

    /// The answer did not arrive, so the question can be answered again. What
    /// the person wrote with it is still there.
    pub(super) fn is_not_answered(&mut self, cx: &mut Context<Self>) {
        if let Some(up) = &mut self.start {
            up.is_answered = false;
            cx.notify();
        }
    }

    fn writes_a_no(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .placeholder("Why not, or what to do instead")
                .submit_on_enter(true)
        });
        let events =
            cx.subscribe_in(
                &words,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => this.sends_the_no(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            );
        self.write(
            Writes::No {
                words,
                _events: events,
            },
            window,
            cx,
        );
    }

    fn writes_a_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = limit::Fields::new(window, cx);
        let typed = limit::Typed::from(self.project.project.budget);
        fields.fill(typed, window, cx);
        let events = fields.listen(Self::typed_of_the_projects_limit, cx);
        self.write(
            Writes::Limit {
                fields,
                under_way: false,
                trouble: None,
                _events: events,
            },
            window,
            cx,
        );
    }

    fn write(&mut self, writes: Writes, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(up) = self.start.as_mut().filter(|up| !up.is_answered) {
            window.focus(&writes.focus(cx), cx);
            up.writes = Some(writes);
            cx.notify();
        }
    }

    fn sends_the_no(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let up = self.start.as_ref();
        let Some(Writes::No { words, .. }) = up.and_then(|up| up.writes.as_ref()) else {
            return;
        };
        let words = words.read(cx).value().trim().to_owned();
        let words = (!words.is_empty()).then_some(words);
        self.answers_the_start(StartAnswer::No(words), window, cx);
    }

    fn typed_of_the_projects_limit(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::PressEnter { .. }) {
            self.sets_the_projects_limit(cx);
        } else if matches!(event, InputEvent::Change)
            && let Some(StartAsked {
                writes: Some(Writes::Limit { trouble, .. }),
                ..
            }) = &mut self.start
        {
            *trouble = None;
            cx.notify();
        }
    }

    /// Has the project's file say the limit that is typed. The engine starts
    /// what waited for it then, where it is within that.
    fn sets_the_projects_limit(&mut self, cx: &mut Context<Self>) {
        let Some(StartAsked {
            writes:
                Some(Writes::Limit {
                    fields,
                    under_way: under_way @ false,
                    trouble,
                    ..
                }),
            ..
        }) = &mut self.start
        else {
            return;
        };
        match fields.read(cx) {
            Ok(limit) if limit == Allowance::default() => *trouble = Some(NO_FIGURE.to_owned()),
            Ok(limit) => {
                *under_way = true;
                *trouble = None;
                cx.emit(FromBoard::HasLimit(limit));
            }
            Err(why) => *trouble = Some(why.to_owned()),
        }
        cx.notify();
    }

    /// What came of a limit for the project: `why` it was not saved, if it
    /// was not.
    pub(in crate::ui::projects) fn limit_was_set(
        &mut self,
        why: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let up = self.start.as_mut();
        let written = up.and_then(|up| up.writes.as_mut());
        match (written, why) {
            (
                Some(Writes::Limit {
                    under_way, trouble, ..
                }),
                why @ Some(_),
            ) => {
                *under_way = false;
                *trouble = why;
            }
            (Some(Writes::Limit { under_way, .. }), None) => {
                *under_way = false;
                self.leaves_a_start(window, cx);
                self.to_the_box(window, cx);
            }
            (_, Some(why)) => self.tell(why, true),
            (_, None) => {}
        }
        cx.notify();
    }

    /// The question, with its answers.
    pub(super) fn start_card(&self, palette: Palette) -> Option<Div> {
        let (up, asked) = self.start_now()?;
        let is_shut = up.is_answered || up.since.elapsed() < OPENS_AFTER;
        let words = div().typeset(Type::UI).child(what(asked));
        let below: AnyElement = match &up.writes {
            Some(Writes::No { words, .. }) => self.no_with_words(words, is_shut),
            Some(Writes::Limit {
                fields,
                under_way,
                trouble,
                ..
            }) => self.new_limit(fields, *under_way, trouble.as_ref(), palette),
            None => self.ways_to_answer(up, asked, is_shut),
        };
        let waiting = more(self.starts().len());
        let label = div()
            .typeset(Type::LABEL)
            .text_color(palette.warn)
            .child(heading(asked));
        Some(
            v_flex()
                .p(space::S4)
                .gap(space::S3)
                .rounded(size::RADIUS)
                .bg(palette.surf)
                .border_1()
                .border_color(palette.warn)
                .child(label)
                .child(scrolls::short(
                    "start-words",
                    size::READING_LEAST * 2.0,
                    words,
                ))
                .child(sent::quiet(
                    who(asked, self.folder_of(&asked.folder)),
                    palette,
                ))
                .children(begins_with(asked).map(|says| said(says, palette.text)))
                .child(sent::quiet(why(asked.why), palette))
                .child(below)
                .children(waiting.map(|says| sent::quiet(says, palette))),
        )
    }

    fn ways_to_answer(&self, up: &StartAsked, asked: &AskedStart, is_shut: bool) -> AnyElement {
        let limits = (asked.why == WhyAsked::NoBudget).then(|| {
            Button::new("start-limit")
                .label("Set a limit for the project…")
                .tooltip("Within a limit it starts tasks without asking you")
                .outline()
                .small()
                .disabled(is_shut)
                .on_click(self.does(Self::writes_a_limit))
        });
        let (yes, yes_says) = match asked.task {
            Some(_) if asked.clashes.is_some() => ("Have it fitted", "Yes, have it fitted"),
            None => ("Start it", "Yes, start this task"),
            Some(_) => ("Go on", "Yes, go on with this task"),
        };
        h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(
                Button::new("start-yes")
                    .label(yes)
                    .accessibility_label(yes_says)
                    .primary()
                    .small()
                    .track_focus(&up.focus)
                    .disabled(is_shut)
                    .on_click(self.does(|this, window, cx| {
                        this.answers_the_start(StartAnswer::Yes, window, cx);
                    })),
            )
            .children(limits)
            .child(
                Button::new("start-no")
                    .label("No")
                    .accessibility_label("No, don't start it")
                    .outline()
                    .small()
                    .disabled(is_shut)
                    .on_click(self.does(|this, window, cx| {
                        this.answers_the_start(StartAnswer::No(None), window, cx);
                    })),
            )
            .child(
                Button::new("start-no-words")
                    .label("No, and say…")
                    .accessibility_label("No, and say why not or what to do instead")
                    .ghost()
                    .small()
                    .disabled(is_shut)
                    .on_click(self.does(Self::writes_a_no)),
            )
            .into_any_element()
    }

    fn no_with_words(&self, words: &Entity<TextareaState>, is_shut: bool) -> AnyElement {
        v_flex()
            .gap(space::S3)
            .child(Textarea::new(words).aria_label("What to say with the no"))
            .child(
                h_flex()
                    .gap(space::S3)
                    .child(
                        Button::new("start-no-send")
                            .label("Say no")
                            .primary()
                            .small()
                            .disabled(is_shut)
                            .on_click(self.does(Self::sends_the_no)),
                    )
                    .child(self.back("start-no-back", is_shut)),
            )
            .into_any_element()
    }

    fn new_limit(
        &self,
        fields: &limit::Fields,
        under_way: bool,
        trouble: Option<&String>,
        palette: Palette,
    ) -> AnyElement {
        v_flex()
            .gap(space::S3)
            .children(trouble.map(|why| said(why.clone(), palette.warn)))
            .child(setting(
                "MOST ALL TASKS TOGETHER MAY USE",
                "Within it, it starts tasks without asking you. The project's file keeps it, and \
                 you can change it there.",
                fields.row("all tasks together", under_way),
                palette,
            ))
            .child(
                h_flex()
                    .gap(space::S3)
                    .child(
                        Button::new("start-limit-set")
                            .label("Set the limit and start")
                            .primary()
                            .small()
                            .disabled(under_way)
                            .on_click(self.does(|this, _, cx| this.sets_the_projects_limit(cx))),
                    )
                    .child(self.back("start-limit-back", under_way)),
            )
            .into_any_element()
    }

    fn back(&self, id: &'static str, is_off: bool) -> Button {
        Button::new(id)
            .label("Back")
            .outline()
            .small()
            .disabled(is_off)
            .on_click(self.does(|this, window, cx| {
                this.leaves_a_start(window, cx);
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_somebody_is_asked_is_said_in_a_sentence() {
        for reason in [
            WhyAsked::NoBudget,
            WhyAsked::ManyStarts,
            WhyAsked::EachTime,
            WhyAsked::PersonsTask,
            WhyAsked::ChangesWhatIsThere,
        ] {
            let says = why(reason);
            assert!(says.starts_with("You are asked") && says.ends_with('.'));
        }
        assert!(why(WhyAsked::ManyStarts).contains(" 8 "));
    }

    #[test]
    fn the_questions_behind_the_first_are_counted() {
        assert_eq!(more(1), None);
        assert!(more(2).is_some_and(|says| says.starts_with("One more start")));
        assert!(more(4).is_some_and(|says| says.starts_with("3 more starts")));
    }
}
