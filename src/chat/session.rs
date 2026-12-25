//! The actor that owns one conversation.
//!
//! Everything that can change the conversation arrives here as a message:
//! what the person does in the window, each piece of the answer, the clock,
//! and the outcome of a turn. The actor feeds each one to its
//! [`ChatState`], carries out the effects and publishes the new
//! [`ChatView`]. It never waits for anything inside a handler.

use std::time::{Duration, Instant};

use acton_ai::conversation::Conversation;
use acton_ai::messages::LLMStreamStart;
use acton_ai::messages::MessageRole;
use acton_reactive::prelude::*;
use runtime::sync::{oneshot, watch};

use super::state::{ChatState, ChatView, Effect, EntryId, Event, Role, Row};
use super::turn::{self, TurnFinished, TurnToken};

/// How often the elapsed time of a running turn is refreshed.
const TICK: Duration = Duration::from_millis(100);

/// Something the person did in the window.
#[acton_message]
pub enum Intent {
    /// Send a question.
    Submit {
        /// What they wrote.
        text: String,
    },
    /// Stop the turn in flight.
    Stop,
}

/// The clock, while a turn runs.
#[acton_message]
struct Tick;

/// One conversation and the turn it may have in flight.
#[acton_actor(no_default)]
pub struct Session {
    state: ChatState,
    /// Where the window reads the conversation from.
    feed: watch::Sender<ChatView>,
    /// The engine's side of the conversation: its history and its model.
    conversation: Option<Conversation>,
    /// Hangs up the turn in flight.
    stop: Option<oneshot::Sender<()>>,
    /// The repeating tick, while a turn runs.
    clock: Option<ScheduledSend>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            state: ChatState::new(),
            feed: watch::Sender::new(ChatView::default()),
            conversation: None,
            stop: None,
            clock: None,
        }
    }
}

/// Sets up a session: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation, so a session that had to
/// be started again shows the conversation the engine still holds.
pub fn configure(
    session: &mut ManagedActor<Idle, Session>,
    conversation: &Conversation,
    feed: &watch::Sender<ChatView>,
) {
    session.model.state = ChatState::restored(
        conversation
            .history()
            .iter()
            .filter_map(|message| restored_row(message.role, &message.text())),
    );
    session.model.conversation = Some(conversation.clone());
    session.model.feed = feed.clone();

    session
        .mutate_on_sync::<Intent>(|actor, ctx| {
            let event = match ctx.message() {
                Intent::Submit { text } => Event::Submitted {
                    question: EntryId::new(),
                    answer: EntryId::new(),
                    text: text.clone(),
                    at: now(actor),
                },
                Intent::Stop => Event::StopRequested,
            };
            advance(actor, event);
        })
        .mutate_on_sync::<LLMStreamStart>(|actor, _| advance(actor, Event::RoundStarted))
        .mutate_on_sync::<TurnToken>(|actor, ctx| {
            let TurnToken { answer, text } = ctx.message().clone();
            advance(actor, Event::Token { answer, text });
        })
        .mutate_on_sync::<Tick>(|actor, _| {
            let at = now(actor);
            advance(actor, Event::Ticked { at });
        })
        .mutate_on_sync::<TurnFinished>(|actor, ctx| {
            let TurnFinished { answer, outcome } = ctx.message().clone();
            let at = now(actor);
            advance(
                actor,
                Event::Finished {
                    answer,
                    outcome,
                    at,
                },
            );
        });

    // The window may already be open, so show what was restored.
    session.after_start(|actor| {
        actor.model.feed.send_replace(actor.model.state.view());
        let handle = actor.handle().clone();
        Reply::pending(async move { handle.subscribe::<LLMStreamStart>().await })
    });

    // A session that stops hangs up its turn, so the task that waits on the
    // engine ends and the stop does not wait for the model.
    session.before_stop(|actor| {
        hang_up(actor.model.stop.as_ref());
        if let Some(clock) = actor.model.clock.as_ref() {
            clock.cancel();
        }
        Reply::ready()
    });
}

/// The row a message of the engine's history shows as, if it shows at all.
/// System and tool messages are the engine's own business.
fn restored_row(role: MessageRole, text: &str) -> Option<Row> {
    let role = match role {
        MessageRole::User => Role::User,
        MessageRole::Assistant => Role::Assistant,
        MessageRole::System | MessageRole::Tool => return None,
    };
    (!text.trim().is_empty()).then(|| Row::complete(role, text))
}

fn now(actor: &ManagedActor<Started, Session>) -> Instant {
    actor.handle().clock().now()
}

fn hang_up(stop: Option<&oneshot::Sender<()>>) {
    if let Some(stop) = stop {
        // An error means the turn has already ended on its own.
        let _ = stop.send(());
    }
}

/// Feeds one event to the state machine, carries out what it asks for and
/// publishes the result.
fn advance(actor: &mut ManagedActor<Started, Session>, event: Event) {
    for effect in actor.model.state.apply(event) {
        perform(actor, effect);
    }
    actor.model.feed.send_replace(actor.model.state.view());
}

fn perform(actor: &mut ManagedActor<Started, Session>, effect: Effect) {
    match effect {
        Effect::StartTurn { answer, text } => {
            let Some(conversation) = actor.model.conversation.clone() else {
                return;
            };
            let (stop, stopped) = oneshot::channel();
            actor.model.stop = Some(stop);
            let session = actor.handle().clone();
            let runtime = actor.runtime().clone();
            // Tracked, so stopping the session waits for the turn to let go.
            drop(actor.handle().tracker().spawn(turn::run(
                runtime,
                conversation,
                session,
                answer,
                text,
                stopped,
            )));
        }
        Effect::CancelTurn { .. } => hang_up(actor.model.stop.take().as_ref()),
        Effect::StartClock => {
            actor.model.clock = Interval::new(TICK)
                .map(|every| actor.handle().send_every(Tick, every, Cadence::FixedRate));
        }
        Effect::StopClock => {
            actor.model.stop = None;
            if let Some(clock) = actor.model.clock.take() {
                clock.cancel();
            }
        }
    }
}
