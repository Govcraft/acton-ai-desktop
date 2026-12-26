//! The actor that owns one conversation.
//!
//! Everything that can change the conversation arrives here as a message:
//! what the person does in the window, each piece of the answer, the clock,
//! and the outcome of a turn. The actor feeds each one to its
//! [`ChatState`], carries out the effects and publishes the new
//! [`ChatView`]. It never waits for anything inside a handler.
//!
//! It also answers the engine's question "may this call run?". The engine
//! asks with a request, and the session keeps the request's reply address
//! until the person has answered in the window. A reply address that is
//! dropped instead, because the turn was stopped or the session ended, is a
//! no: the engine hears that no answer is coming and refuses the call.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use acton_ai::conversation::Conversation;
use acton_ai::llm::SamplingParams;
use acton_ai::messages::{LLMStreamStart, LLMStreamToolResult, TurnLifecycle};
use acton_ai::policy::{ApprovalDecision, ToolInvocation};
use acton_reactive::prelude::*;
use runtime::sync::{oneshot, watch};

use super::noted::restored_row;
use super::state::{Answers, ChatState, ChatView, Effect, EntryId, Event, Row, Ruling};
use super::tools::{Answer, ApprovalId};
pub use super::turn::Saving;
use super::turn::{self, Asked, Ended, Ends, TurnFinished, TurnToken};
use crate::account::Effort;
use crate::caps::{Books, TokenCaps};
use crate::library::note::{AnsweredBy, Sent};
use crate::trust;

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
    /// Answer the question of whether a call may run.
    Answer {
        /// The question being answered. An answer reaches only the question
        /// it names.
        approval: ApprovalId,
        /// What they said.
        answer: Answer,
    },
    /// Have this provider of the engine answer from the next message on.
    /// The chat stays as it is.
    AnswerWith {
        /// The engine's name for the provider.
        provider: String,
    },
    /// Have the model reason this much from the next message on.
    Reason {
        /// How much. `None` leaves it to the model.
        effort: Effort,
    },
}

/// The sampling settings that ask for an effort and nothing else.
///
/// Whatever is left unset here is the provider's own, which is where a
/// setup file's settings for it are.
#[must_use]
pub fn sampling(effort: Effort) -> SamplingParams {
    effort.map_or_else(SamplingParams::default, |effort| {
        SamplingParams::default().with_reasoning_effort(effort)
    })
}

/// What a session starts with.
#[derive(Clone, Debug, Default)]
pub struct Start {
    /// What answers the first message.
    pub answers: Answers,
    /// The providers the engine has, each with the model it serves. A
    /// chat can only be handed to one of these.
    pub providers: Arc<BTreeMap<String, String>>,
    /// The rows of a chat that goes on from another engine, as they were
    /// drawn there, and how many messages of history they stand for.
    pub carried: Option<(Arc<[Row]>, usize)>,
    /// Where each turn is saved when it ends. `None` for a session that
    /// is not saved.
    pub saving: Option<Saving>,
    /// Where each provider's turns are sent, by the provider's name, for
    /// what is kept with a saved turn.
    pub places: Arc<BTreeMap<String, Sent>>,
    /// The tools the person is asked about every time, by name: the
    /// shell, where nothing else keeps a command from a saved sign-in.
    pub each_time: Arc<[Arc<str>]>,
    /// The engine's books, where the setup caps a provider in tokens:
    /// each turn's task asks them where the count stands.
    pub books: Option<Books>,
    /// Where those caps stand as the engine starts.
    pub caps: TokenCaps,
}

/// The engine asks whether a tool call may run. The reply is the decision.
#[acton_message]
pub(crate) struct MayRun {
    /// The call.
    pub(crate) invocation: ToolInvocation,
}

impl Request for MayRun {
    type Response = ApprovalDecision;
}

/// A decision on its way back to the engine.
type Decided = (OutboundEnvelope, ApprovalDecision);

/// Something the session hands to the engine before it takes its next
/// message: a decision on a call, or a change to the turns from here on.
enum Handed {
    /// Whether a call may run, to the request that asked.
    Decision(Decided),
    /// The provider that answers from here on.
    Provider(Conversation, Arc<str>),
    /// How much the model is asked to reason from here on.
    Reasoning(Conversation, Effort),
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
    /// Where the engine waits for each open question's answer. Dropping an
    /// entry tells the engine that no answer is coming.
    waiting: HashMap<ApprovalId, OutboundEnvelope>,
    /// The providers the engine has, each with the model it serves.
    providers: Arc<BTreeMap<String, String>>,
    /// Where each turn is saved when it ends.
    saving: Option<Saving>,
    /// Where each provider's turns are sent.
    places: Arc<BTreeMap<String, Sent>>,
    /// The engine's books, for the task of each turn.
    books: Option<Books>,
    /// The turn the session was last asked about by the task that saves
    /// it, and when. That is when the turn ended: what is saved of it and
    /// what the window shows then say the same time.
    ended: Option<(EntryId, Instant)>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            state: ChatState::new(),
            feed: watch::Sender::new(ChatView::default()),
            conversation: None,
            stop: None,
            clock: None,
            waiting: HashMap::new(),
            providers: Arc::default(),
            saving: None,
            places: Arc::default(),
            books: None,
            ended: None,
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
    start: &Start,
) {
    let history = conversation.history();
    let rows = match &start.carried {
        // Nothing was said since the chat came over, so it is shown as it
        // was drawn there.
        Some((rows, messages)) if *messages == history.len() => {
            ChatState::carried(Arc::clone(rows))
        }
        _ => ChatState::restored(history.iter().filter_map(restored_row)),
    };
    // What the last incarnation published is newer than what the engine
    // was started with: the engine's conversation outlives a session, and
    // so does what the person picked for it.
    let published = feed.borrow().answers.clone();
    let answers = if published.provider.is_empty() {
        start.answers.clone()
    } else {
        published
    };
    // The same goes for the caps: a turn of the last incarnation moved
    // the count on from where the engine started.
    let published = Arc::clone(&feed.borrow().caps);
    let caps = if published.is_empty() {
        Arc::clone(&start.caps)
    } else {
        published
    };
    session.model.state = rows
        .answered_by(answers)
        .asking_each_time(Arc::clone(&start.each_time))
        .counting(caps);
    session.model.books.clone_from(&start.books);
    session.model.conversation = Some(conversation.clone());
    session.model.feed = feed.clone();
    session.model.providers = Arc::clone(&start.providers);
    session.model.saving.clone_from(&start.saving);
    session.model.places = Arc::clone(&start.places);

    // The handlers that can settle a question hand the decision back to the
    // engine before they take the next message. The rest never wait.
    session
        .mutate_on::<Intent>(|actor, ctx| {
            let at = now(actor);
            let event = match ctx.message() {
                Intent::AnswerWith { provider } => {
                    // The engine refuses a name it does not have. Nothing
                    // is shown as answering that cannot answer.
                    let Some((provider, model)) = actor.model.providers.get_key_value(provider)
                    else {
                        tracing::warn!(%provider, "the engine has no such provider to answer with");
                        return Reply::ready();
                    };
                    Event::Picked {
                        provider: Arc::from(provider.as_str()),
                        model: Arc::from(model.as_str()),
                    }
                }
                Intent::Reason { effort } => Event::EffortPicked { effort: *effort },
                Intent::Submit { text } => Event::Submitted {
                    question: EntryId::new(),
                    answer: EntryId::new(),
                    text: text.clone(),
                    at,
                },
                Intent::Stop => Event::StopRequested,
                Intent::Answer { approval, answer } => Event::Answered {
                    approval: approval.clone(),
                    answer: *answer,
                    at,
                },
            };
            Reply::pending(deliver(advance(actor, event)))
        })
        .mutate_on::<MayRun>(|actor, ctx| {
            let ToolInvocation {
                tool_name,
                arguments,
                tool_call_id,
                ..
            } = ctx.message().invocation.clone();
            // The question gets a name of its own, and the engine's reply
            // address waits under that name for the person's answer.
            let approval = ApprovalId::new();
            actor
                .model
                .waiting
                .insert(approval.clone(), ctx.reply_envelope());
            let at = now(actor);
            Reply::pending(deliver(advance(
                actor,
                Event::Asked {
                    approval,
                    call: Arc::from(tool_call_id),
                    tool: Arc::from(tool_name),
                    arguments: Arc::new(arguments),
                    at,
                },
            )))
        })
        .mutate_on::<LLMStreamToolResult>(|actor, ctx| {
            let result = ctx.message().clone();
            Reply::pending(deliver(advance(
                actor,
                Event::ToolFinished {
                    turn: Arc::from(result.turn_id.to_string()),
                    call: Arc::from(result.tool_call_id),
                    success: result.success,
                    summary: Arc::from(result.summary),
                    output: result.output.map(Arc::new),
                },
            )))
        })
        .mutate_on::<TurnFinished>(|actor, ctx| {
            let TurnFinished {
                answer,
                outcome,
                caps,
            } = ctx.message().clone();
            // Published with the end of the turn, in one view.
            if let Some(caps) = caps {
                drop(actor.model.state.apply(Event::Counted { caps }));
            }
            // A turn that was saved ended when the task that saved it
            // asked what it leaves, not when the saving was done.
            let at = actor
                .model
                .ended
                .take()
                .filter(|(ended, _)| *ended == answer)
                .map_or_else(|| now(actor), |(_, at)| at);
            Reply::pending(deliver(advance(
                actor,
                Event::Finished {
                    answer,
                    outcome,
                    at,
                },
            )))
        })
        // What the turn in flight leaves on screen, ending now, for the
        // task that saves it. Everything that arrived before the question
        // has had its turn. The conversation is not changed: the turn
        // ends when the task says so, after the saving. Only the time is
        // kept, so that the end is shown with the time that was saved.
        .mutate_on::<Ends>(|actor, ctx| {
            let Ends { answer, outcome } = ctx.message().clone();
            let at = now(actor);
            let finishing = actor.model.state.ending_in(&answer, outcome, at);
            if finishing.is_some() {
                actor.model.ended = Some((answer, at));
            }
            let reply = ctx.reply_envelope();
            Reply::pending(async move { reply.send(Ended { finishing }).await })
        })
        .mutate_on_sync::<LLMStreamStart>(|actor, _| note(actor, Event::RoundStarted))
        .mutate_on_sync::<TurnLifecycle>(|actor, ctx| {
            if let Some(event) = lifecycle_event(ctx.message()) {
                note(actor, event);
            }
        })
        .mutate_on_sync::<TurnToken>(|actor, ctx| {
            let TurnToken { answer, text } = ctx.message().clone();
            note(actor, Event::Token { answer, text });
        })
        .mutate_on_sync::<Tick>(|actor, _| {
            let at = now(actor);
            note(actor, Event::Ticked { at });
        });

    // The window may already be open, so show what was restored.
    session.after_start(|actor| {
        actor.model.feed.send_replace(actor.model.state.view());
        let handle = actor.handle().clone();
        Reply::pending(async move {
            handle.subscribe::<LLMStreamStart>().await;
            handle.subscribe::<TurnLifecycle>().await;
            handle.subscribe::<LLMStreamToolResult>().await;
        })
    });

    // A session that stops hangs up its turn, so the task that waits on the
    // engine ends and the stop does not wait for the model. Every question
    // still open goes with it, twice over: the engine lets go of a call
    // whose turn was hung up, and the reply addresses kept here are dropped
    // with the session, which tells the engine that no answer is coming.
    session.before_stop(|actor| {
        hang_up(actor.model.stop.as_ref());
        if let Some(clock) = actor.model.clock.as_ref() {
            clock.cancel();
        }
        Reply::ready()
    });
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

/// What the engine's own account of a turn means for the conversation: the
/// name of the turn it started, and each tool call it announces.
fn lifecycle_event(lifecycle: &TurnLifecycle) -> Option<Event> {
    match lifecycle {
        TurnLifecycle::TurnStarted { turn_id, .. } => Some(Event::EngineTurnStarted {
            turn: Arc::from(turn_id.to_string()),
        }),
        TurnLifecycle::ToolStarted {
            turn_id,
            tool_call_id,
            tool_name,
            arguments,
            ..
        } => Some(Event::ToolStarted {
            turn: Arc::from(turn_id.to_string()),
            call: Arc::from(tool_call_id.as_str()),
            name: Arc::from(tool_name.as_str()),
            arguments: Arc::new(arguments.clone()),
        }),
        // How a call ended arrives with its output, as a tool result.
        _ => None,
    }
}

/// Feeds one event to the state machine, carries out what it asks for and
/// publishes the result. Returns what is left to hand to the engine.
fn advance(actor: &mut ManagedActor<Started, Session>, event: Event) -> Vec<Handed> {
    let decided = actor
        .model
        .state
        .apply(event)
        .into_iter()
        .filter_map(|effect| perform(actor, effect))
        .collect();
    actor.model.feed.send_replace(actor.model.state.view());
    decided
}

/// [`advance`] for an event that settles no question.
///
/// If one ever did, its decision would be dropped here, and a dropped
/// decision is a refusal.
fn note(actor: &mut ManagedActor<Started, Session>, event: Event) {
    drop(advance(actor, event));
}

/// Hands the engine what the session decided, in order.
///
/// The one thing a handler of the session waits for. A decision goes into
/// a channel whose other end is a request that is waiting for exactly
/// this. A change of provider or of effort is put in the conversation's
/// queue, and nothing waits for it to be carried out. Because the session
/// takes its next message only after this, the question that follows a
/// pick is queued behind it and is answered by what was picked.
async fn deliver(handed: Vec<Handed>) {
    for handed in handed {
        match handed {
            Handed::Decision((reply, decision)) => reply.send(decision).await,
            Handed::Provider(conversation, provider) => {
                if let Err(error) = conversation.set_provider(&*provider).await {
                    tracing::warn!(%error, %provider, "the engine did not take the provider");
                }
            }
            Handed::Reasoning(conversation, effort) => {
                conversation.set_sampling(sampling(effort)).await;
            }
        }
    }
}

fn perform(actor: &mut ManagedActor<Started, Session>, effect: Effect) -> Option<Handed> {
    match effect {
        Effect::AnswerWith { provider } => {
            let conversation = actor.model.conversation.clone()?;
            return Some(Handed::Provider(conversation, provider));
        }
        Effect::Reason { effort } => {
            let conversation = actor.model.conversation.clone()?;
            return Some(Handed::Reasoning(conversation, effort));
        }
        Effect::Decide {
            approval,
            tool,
            ruling,
        } => {
            let reply = actor.model.waiting.remove(&approval)?;
            let decision = match ruling {
                Ruling::Approve => ApprovalDecision::Approve,
                Ruling::Refuse(why) => trust::refuse(&tool, why),
            };
            return Some(Handed::Decision((reply, decision)));
        }
        Effect::StartTurn { answer, text } => {
            let conversation = actor.model.conversation.clone()?;
            let (stop, stopped) = oneshot::channel();
            actor.model.stop = Some(stop);
            let session = actor.handle().clone();
            let runtime = actor.runtime().clone();
            // What answers this turn is what answers now: a pick that
            // comes while it runs is for the next one.
            let answers = actor.model.state.answers();
            let by = AnsweredBy {
                provider: answers.provider.to_string(),
                model: answers.model.to_string(),
                place: actor
                    .model
                    .places
                    .get(&*answers.provider)
                    .cloned()
                    .unwrap_or_default(),
            };
            let asked = Asked {
                answer,
                question: text,
                stop: stopped,
                by,
                shown: actor.model.feed.subscribe(),
            };
            // Tracked, so stopping the session waits for the turn to let
            // go, and for what it left to be handed to the saved chats.
            drop(actor.handle().tracker().spawn(turn::run(
                runtime,
                conversation,
                session,
                asked,
                actor.model.saving.clone(),
                actor.model.books.clone(),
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
    None
}
