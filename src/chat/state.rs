//! The conversation as a state machine.
//!
//! Nothing here knows about windows, actors, clocks or the model. An
//! [`Event`] goes in, the state changes, and the [`Effect`]s say what the
//! outside world has to do next. Time and identifiers arrive inside the
//! events, so a test can replay any sequence and get the same answer.
//!
//! The session actor is the only caller in the running app. It owns one
//! [`ChatState`], feeds it every message it receives, carries out the
//! effects and publishes [`ChatState::view`] to the window.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mti::prelude::*;

/// Names one row of the conversation.
///
/// A question and its answer each get their own. The answer's identifier is
/// made when the turn starts, so the row keeps it from the first streamed
/// token to the finished answer, and it also names the turn in flight.
///
/// Example: `entry_01h455vb4pex5vsknk084sn02q`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EntryId(MagicTypeId);

impl Row {
    /// The place of an answer that is not on record, with a fresh identifier.
    #[must_use]
    pub fn unanswered() -> Self {
        Self {
            id: EntryId::new(),
            role: Role::Assistant,
            text: Arc::from(""),
            ending: Ending::Unanswered,
            receipt: None,
        }
    }

    /// A row that ran to its end, with a fresh identifier.
    #[must_use]
    pub fn complete(role: Role, text: &str) -> Self {
        Self {
            id: EntryId::new(),
            role,
            text: Arc::from(text),
            ending: Ending::Complete,
            receipt: None,
        }
    }
}

impl EntryId {
    /// The TypeID prefix for conversation rows.
    pub const PREFIX: &'static str = "entry";

    /// A fresh, time-sortable identifier.
    #[must_use]
    pub fn new() -> Self {
        Self(Self::PREFIX.create_type_id::<V7>())
    }
}

impl Default for EntryId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for EntryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Who wrote a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The person at the keyboard.
    User,
    /// The model.
    Assistant,
}

/// How a row came to its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The whole text is here.
    Complete,
    /// The person stopped the turn. The text is what had arrived by then.
    Stopped,
    /// The turn failed, for the reason given.
    Failed(Arc<str>),
    /// The turn ended with no answer on record, and the reason is not known
    /// any more. A conversation restored from the engine's history has such
    /// a turn where one was stopped or cut off before the model answered.
    Unanswered,
}

/// What one finished turn took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// From sending the question to the end of the answer.
    pub elapsed: Duration,
    /// Tokens sent to the model.
    pub input_tokens: u64,
    /// Tokens the model wrote.
    pub output_tokens: u64,
    /// The engine's own name for the turn, for finding its record later.
    pub turn: Arc<str>,
}

/// One finished row of the conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Stable for as long as the row exists.
    pub id: EntryId,
    /// Who wrote it.
    pub role: Role,
    /// The text, as Markdown for an answer.
    pub text: Arc<str>,
    /// How it ended.
    pub ending: Ending,
    /// What it took, for an answer that ran to its end.
    pub receipt: Option<Receipt>,
}

/// What a running turn is doing right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The question is on its way to the engine.
    Sending,
    /// The model has the question and has not answered yet.
    Thinking,
    /// The answer is arriving.
    Answering,
    /// The person asked to stop and the engine has not confirmed yet.
    Stopping,
}

impl Step {
    /// The step in a few plain words.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sending => "Sending",
            Self::Thinking => "Waiting for the model",
            Self::Answering => "Writing the answer",
            Self::Stopping => "Stopping",
        }
    }
}

/// The turn in flight, as the window shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveView {
    /// The answer row being filled.
    pub id: EntryId,
    /// What has arrived so far.
    pub text: Arc<str>,
    /// What the turn is doing.
    pub step: Step,
    /// Since the question was sent.
    pub elapsed: Duration,
}

/// Everything the window needs to draw the conversation.
///
/// Cheap to clone: the finished rows are shared, and only the turn in flight
/// is copied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatView {
    /// The finished rows, oldest first.
    pub settled: Arc<[Row]>,
    /// The turn in flight, if there is one.
    pub live: Option<LiveView>,
}

/// How a turn ended, as the engine reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The model answered.
    Answered {
        /// The whole answer.
        text: String,
        /// Tokens sent to the model.
        input_tokens: u64,
        /// Tokens the model wrote.
        output_tokens: u64,
        /// The engine's name for the turn.
        turn: String,
    },
    /// The turn was stopped before it finished.
    Stopped,
    /// The turn failed.
    Failed {
        /// Why, in the engine's words.
        reason: String,
    },
}

/// Something that happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The person sent a question.
    Submitted {
        /// The row for the question.
        question: EntryId,
        /// The row the answer will fill.
        answer: EntryId,
        /// What they wrote.
        text: String,
        /// When.
        at: Instant,
    },
    /// The person asked to stop the turn in flight.
    StopRequested,
    /// The engine sent a request to the model.
    RoundStarted,
    /// A piece of the answer arrived.
    Token {
        /// The row it belongs to.
        answer: EntryId,
        /// The piece.
        text: String,
    },
    /// Time passed.
    Ticked {
        /// The time now.
        at: Instant,
    },
    /// The turn ended.
    Finished {
        /// The row it was filling.
        answer: EntryId,
        /// How it ended.
        outcome: Outcome,
        /// When.
        at: Instant,
    },
}

/// Something the outside world has to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Send the question to the engine.
    StartTurn {
        /// The row the answer will fill, which also names the turn.
        answer: EntryId,
        /// The question.
        text: String,
    },
    /// Stop the turn in flight.
    CancelTurn {
        /// The turn to stop.
        answer: EntryId,
    },
    /// Start sending [`Event::Ticked`].
    StartClock,
    /// Stop sending [`Event::Ticked`].
    StopClock,
}

/// The turn in flight.
#[derive(Clone, Debug)]
struct Live {
    answer: EntryId,
    text: String,
    step: Step,
    started: Instant,
    now: Instant,
}

/// The conversation.
#[derive(Clone, Debug, Default)]
pub struct ChatState {
    settled: Arc<[Row]>,
    live: Option<Live>,
}

impl ChatState {
    /// An empty conversation.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A conversation that already has finished rows, such as one the engine
    /// kept while its session was started again.
    ///
    /// Every question gets an answer row. A question the record holds no
    /// answer for gets one that says so, because a question left alone on
    /// screen looks like a turn that is still on its way.
    #[must_use]
    pub fn restored(rows: impl IntoIterator<Item = Row>) -> Self {
        let mut settled: Vec<Row> = Vec::new();
        for row in rows {
            if row.role == Role::User && settled.last().is_some_and(|last| last.role == Role::User)
            {
                settled.push(Row::unanswered());
            }
            settled.push(row);
        }
        if settled.last().is_some_and(|last| last.role == Role::User) {
            settled.push(Row::unanswered());
        }
        Self {
            settled: settled.into(),
            live: None,
        }
    }

    /// Takes one event and says what has to happen because of it.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Submitted {
                question,
                answer,
                text,
                at,
            } => self.submitted(question, answer, &text, at),
            Event::StopRequested => self.stop_requested(),
            Event::RoundStarted => {
                self.round_started();
                Vec::new()
            }
            Event::Token { answer, text } => {
                self.token(&answer, &text);
                Vec::new()
            }
            Event::Ticked { at } => {
                if let Some(live) = self.live.as_mut() {
                    live.now = live.now.max(at);
                }
                Vec::new()
            }
            Event::Finished {
                answer,
                outcome,
                at,
            } => self.finished(&answer, outcome, at),
        }
    }

    /// What the window should show.
    #[must_use]
    pub fn view(&self) -> ChatView {
        ChatView {
            settled: Arc::clone(&self.settled),
            live: self.live.as_ref().map(|live| LiveView {
                id: live.answer.clone(),
                text: Arc::from(live.text.as_str()),
                step: live.step,
                elapsed: live.now.saturating_duration_since(live.started),
            }),
        }
    }

    fn submitted(
        &mut self,
        question: EntryId,
        answer: EntryId,
        text: &str,
        at: Instant,
    ) -> Vec<Effect> {
        let text = text.trim();
        // One turn at a time, and never an empty question. The window also
        // disables its send button, but the decision is made here.
        if self.live.is_some() || text.is_empty() {
            return Vec::new();
        }
        self.settle(Row {
            id: question,
            role: Role::User,
            text: Arc::from(text),
            ending: Ending::Complete,
            receipt: None,
        });
        self.live = Some(Live {
            answer: answer.clone(),
            text: String::new(),
            step: Step::Sending,
            started: at,
            now: at,
        });
        vec![
            Effect::StartTurn {
                answer,
                text: text.to_owned(),
            },
            Effect::StartClock,
        ]
    }

    fn stop_requested(&mut self) -> Vec<Effect> {
        match self.live.as_mut() {
            Some(live) if live.step != Step::Stopping => {
                live.step = Step::Stopping;
                vec![Effect::CancelTurn {
                    answer: live.answer.clone(),
                }]
            }
            _ => Vec::new(),
        }
    }

    fn round_started(&mut self) {
        if let Some(live) = self.live.as_mut()
            && live.step == Step::Sending
        {
            live.step = Step::Thinking;
        }
    }

    fn token(&mut self, answer: &EntryId, text: &str) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        // A piece of an earlier turn, or one that arrives after the person
        // asked to stop, is not part of this answer.
        if &live.answer != answer || live.step == Step::Stopping {
            return;
        }
        live.text.push_str(text);
        live.step = Step::Answering;
    }

    fn finished(&mut self, answer: &EntryId, outcome: Outcome, at: Instant) -> Vec<Effect> {
        let Some(live) = self.live.take_if(|live| &live.answer == answer) else {
            return Vec::new();
        };
        let elapsed = at.saturating_duration_since(live.started);
        let row = match outcome {
            Outcome::Answered {
                text,
                input_tokens,
                output_tokens,
                turn,
            } => Row {
                id: live.answer,
                role: Role::Assistant,
                text: Arc::from(text),
                ending: Ending::Complete,
                receipt: Some(Receipt {
                    elapsed,
                    input_tokens,
                    output_tokens,
                    turn: Arc::from(turn),
                }),
            },
            Outcome::Stopped => Row {
                id: live.answer,
                role: Role::Assistant,
                text: Arc::from(live.text),
                ending: Ending::Stopped,
                receipt: None,
            },
            Outcome::Failed { reason } => Row {
                id: live.answer,
                role: Role::Assistant,
                text: Arc::from(live.text),
                ending: Ending::Failed(Arc::from(reason)),
                receipt: None,
            },
        };
        self.settle(row);
        vec![Effect::StopClock]
    }

    fn settle(&mut self, row: Row) {
        self.settled = self.settled.iter().cloned().chain([row]).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn submit(state: &mut ChatState, text: &str, at: Instant) -> (EntryId, Vec<Effect>) {
        let answer = EntryId::new();
        let effects = state.apply(Event::Submitted {
            question: EntryId::new(),
            answer: answer.clone(),
            text: text.to_owned(),
            at,
        });
        (answer, effects)
    }

    fn answered(text: &str) -> Outcome {
        Outcome::Answered {
            text: text.to_owned(),
            input_tokens: 12,
            output_tokens: 34,
            turn: "turn_1".to_owned(),
        }
    }

    #[test]
    fn a_question_starts_a_turn_and_the_clock() {
        let mut state = ChatState::new();
        let (answer, effects) = submit(&mut state, "  hello  ", Instant::now());

        assert_eq!(
            effects,
            vec![
                Effect::StartTurn {
                    answer: answer.clone(),
                    text: "hello".to_owned(),
                },
                Effect::StartClock,
            ]
        );
        let view = state.view();
        assert_eq!(view.settled.len(), 1);
        assert_eq!(view.settled[0].role, Role::User);
        assert_eq!(&*view.settled[0].text, "hello");
        let live = view.live.expect("a turn is in flight");
        assert_eq!(live.id, answer);
        assert_eq!(live.step, Step::Sending);
        assert!(state.view().live.is_some());
    }

    #[test]
    fn an_empty_question_is_refused() {
        let mut state = ChatState::new();
        let (_, effects) = submit(&mut state, "   \n ", Instant::now());

        assert!(effects.is_empty());
        assert_eq!(state.view(), ChatView::default());
    }

    #[test]
    fn a_second_question_waits_for_the_first_turn() {
        let mut state = ChatState::new();
        let (first, _) = submit(&mut state, "one", Instant::now());
        let (_, effects) = submit(&mut state, "two", Instant::now());

        assert!(effects.is_empty());
        let view = state.view();
        assert_eq!(view.settled.len(), 1);
        assert_eq!(view.live.expect("first turn still running").id, first);
    }

    #[test]
    fn the_step_follows_the_turn() {
        let mut state = ChatState::new();
        let (answer, _) = submit(&mut state, "hi", Instant::now());

        state.apply(Event::RoundStarted);
        assert_eq!(state.view().live.unwrap().step, Step::Thinking);

        state.apply(Event::Token {
            answer: answer.clone(),
            text: "Hel".to_owned(),
        });
        state.apply(Event::Token {
            answer,
            text: "lo".to_owned(),
        });
        let live = state.view().live.unwrap();
        assert_eq!(live.step, Step::Answering);
        assert_eq!(&*live.text, "Hello");

        // A later round of the same turn does not take the answer off screen.
        state.apply(Event::RoundStarted);
        assert_eq!(state.view().live.unwrap().step, Step::Answering);
    }

    #[test]
    fn elapsed_time_comes_from_the_ticks() {
        let mut state = ChatState::new();
        let start = Instant::now();
        submit(&mut state, "hi", start);

        state.apply(Event::Ticked {
            at: start + Duration::from_millis(1500),
        });
        assert_eq!(
            state.view().live.unwrap().elapsed,
            Duration::from_millis(1500)
        );

        // A tick that was queued behind a later one never runs time backwards.
        state.apply(Event::Ticked {
            at: start + Duration::from_millis(900),
        });
        assert_eq!(
            state.view().live.unwrap().elapsed,
            Duration::from_millis(1500)
        );
    }

    #[test]
    fn a_finished_turn_leaves_an_answer_with_a_receipt() {
        let mut state = ChatState::new();
        let start = Instant::now();
        let (answer, _) = submit(&mut state, "hi", start);
        state.apply(Event::Token {
            answer: answer.clone(),
            text: "Hello".to_owned(),
        });

        let effects = state.apply(Event::Finished {
            answer: answer.clone(),
            outcome: answered("Hello there"),
            at: start + Duration::from_secs(2),
        });

        assert_eq!(effects, vec![Effect::StopClock]);
        let view = state.view();
        assert!(view.live.is_none());
        assert!(view.live.is_none());
        let row = &view.settled[1];
        assert_eq!(row.id, answer);
        assert_eq!(row.role, Role::Assistant);
        assert_eq!(&*row.text, "Hello there");
        assert_eq!(row.ending, Ending::Complete);
        let receipt = row.receipt.as_ref().expect("a finished turn has a receipt");
        assert_eq!(receipt.elapsed, Duration::from_secs(2));
        assert_eq!((receipt.input_tokens, receipt.output_tokens), (12, 34));
    }

    #[test]
    fn stopping_cancels_once_and_keeps_what_arrived() {
        let mut state = ChatState::new();
        let start = Instant::now();
        let (answer, _) = submit(&mut state, "hi", start);
        state.apply(Event::Token {
            answer: answer.clone(),
            text: "Half an".to_owned(),
        });

        assert_eq!(
            state.apply(Event::StopRequested),
            vec![Effect::CancelTurn {
                answer: answer.clone()
            }]
        );
        assert_eq!(state.view().live.unwrap().step, Step::Stopping);
        // Asking twice does not cancel twice.
        assert!(state.apply(Event::StopRequested).is_empty());

        // The stream may still deliver a piece before the engine lets go.
        state.apply(Event::Token {
            answer: answer.clone(),
            text: "swer".to_owned(),
        });
        state.apply(Event::Finished {
            answer,
            outcome: Outcome::Stopped,
            at: start + Duration::from_secs(1),
        });

        let view = state.view();
        assert!(view.live.is_none());
        assert_eq!(&*view.settled[1].text, "Half an");
        assert_eq!(view.settled[1].ending, Ending::Stopped);
        assert!(view.settled[1].receipt.is_none());
    }

    #[test]
    fn stopping_with_nothing_running_does_nothing() {
        let mut state = ChatState::new();
        assert!(state.apply(Event::StopRequested).is_empty());
        assert_eq!(state.view(), ChatView::default());
    }

    #[test]
    fn a_stale_token_never_reaches_the_next_turn() {
        let mut state = ChatState::new();
        let start = Instant::now();
        let (first, _) = submit(&mut state, "one", start);
        state.apply(Event::StopRequested);
        state.apply(Event::Finished {
            answer: first.clone(),
            outcome: Outcome::Stopped,
            at: start,
        });
        let (second, _) = submit(&mut state, "two", start);

        state.apply(Event::Token {
            answer: first,
            text: "late".to_owned(),
        });
        state.apply(Event::Token {
            answer: second,
            text: "fresh".to_owned(),
        });

        assert_eq!(&*state.view().live.unwrap().text, "fresh");
    }

    #[test]
    fn a_stale_finish_does_not_end_the_next_turn() {
        let mut state = ChatState::new();
        let start = Instant::now();
        let (first, _) = submit(&mut state, "one", start);
        state.apply(Event::Finished {
            answer: first.clone(),
            outcome: answered("done"),
            at: start,
        });
        let (second, _) = submit(&mut state, "two", start);

        let effects = state.apply(Event::Finished {
            answer: first,
            outcome: Outcome::Stopped,
            at: start,
        });

        assert!(effects.is_empty());
        assert_eq!(state.view().live.unwrap().id, second);
    }

    #[test]
    fn a_failed_turn_says_why_and_keeps_the_partial_answer() {
        let mut state = ChatState::new();
        let start = Instant::now();
        let (answer, _) = submit(&mut state, "hi", start);
        state.apply(Event::Token {
            answer: answer.clone(),
            text: "So far".to_owned(),
        });

        let effects = state.apply(Event::Finished {
            answer,
            outcome: Outcome::Failed {
                reason: "the model went away".to_owned(),
            },
            at: start,
        });

        assert_eq!(effects, vec![Effect::StopClock]);
        let view = state.view();
        assert_eq!(&*view.settled[1].text, "So far");
        assert_eq!(
            view.settled[1].ending,
            Ending::Failed(Arc::from("the model went away"))
        );
        assert!(view.live.is_none());
    }

    #[test]
    fn a_restored_conversation_is_idle_and_keeps_its_rows() {
        let state = ChatState::restored([
            Row::complete(Role::User, "hi"),
            Row::complete(Role::Assistant, "hello"),
        ]);

        let view = state.view();
        assert!(view.live.is_none());
        assert_eq!(view.settled.len(), 2);
        assert_eq!(&*view.settled[1].text, "hello");
    }

    #[test]
    fn finished_rows_are_shared_between_views() {
        let mut state = ChatState::new();
        let (answer, _) = submit(&mut state, "hi", Instant::now());
        let before = state.view();
        state.apply(Event::Token {
            answer,
            text: "x".to_owned(),
        });
        let after = state.view();

        assert!(Arc::ptr_eq(&before.settled, &after.settled));
    }

    #[test]
    fn a_restored_question_with_no_answer_on_record_says_so() {
        let state = ChatState::restored([
            Row::complete(Role::User, "stopped before the answer"),
            Row::complete(Role::User, "answered"),
            Row::complete(Role::Assistant, "the answer"),
            Row::complete(Role::User, "cut off"),
        ]);

        let view = state.view();

        let shown: Vec<(Role, &str, &Ending)> = view
            .settled
            .iter()
            .map(|row| (row.role, row.text.as_ref(), &row.ending))
            .collect();
        assert_eq!(
            shown,
            [
                (Role::User, "stopped before the answer", &Ending::Complete),
                (Role::Assistant, "", &Ending::Unanswered),
                (Role::User, "answered", &Ending::Complete),
                (Role::Assistant, "the answer", &Ending::Complete),
                (Role::User, "cut off", &Ending::Complete),
                (Role::Assistant, "", &Ending::Unanswered),
            ]
        );
        assert!(view.live.is_none());
    }

    #[test]
    fn a_restored_conversation_with_every_answer_is_left_as_it_is() {
        let rows = [
            Row::complete(Role::User, "one"),
            Row::complete(Role::Assistant, "first answer"),
        ];

        let view = ChatState::restored(rows.clone()).view();

        assert_eq!(view.settled.as_ref(), rows);
    }
}
