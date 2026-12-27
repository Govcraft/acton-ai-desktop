//! The actor that owns one conversation.
//!
//! Everything that can change the conversation arrives here as a message:
//! what the person does in the window, each piece of the answer, the clock,
//! and the outcome of a turn. The actor feeds each one to its
//! [`ChatState`], carries out the effects and publishes the new
//! [`ChatView`]. It never waits for anything inside a handler.
//!
//! It also staffs the engine's approval desk. The desk decides which call
//! needs a yes and puts the question to the session as a message. The
//! session keeps the way back until the person has answered in the window,
//! and takes the question down when the engine gives the call up.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use acton_ai::approval::desk::{Answered, Approvals, CallAnswered, Question};
use acton_ai::config::tool::{
    ConversationOn, PersonSpoke, ProposalAnswer, ProposalAnswered, ProposalStillOpen,
    ProposalWithdrawn, ProposeSetting,
};
use acton_ai::config::{ConfigChanged, ListSettings, SettingEntry, SettingsList};
use acton_ai::conversation::{Added, Addition, AnythingToAdd, Conversation};
use acton_ai::input::Waiting;
use acton_ai::kept_files::TurnChanges;
use acton_ai::llm::SamplingParams;
use acton_ai::messages::{LLMStreamStart, LLMStreamToolResult, TurnLifecycle};
use acton_ai::policy::ToolInvocation;
use acton_ai::prelude::LimitsChanged;
use acton_ai::record::ContextAt;
use acton_ai::session::note::{AnsweredBy, Dollars};
use acton_ai::shell::{CommandEnded, CommandPrinted, Ending, OutputShown, RunCommand, StopCommand};
use acton_ai::types::{CommandId, ProposalId, TurnId};
use acton_reactive::prelude::*;
use runtime::sync::{oneshot, watch};

use super::command::{self, Over, WentBack};
pub use super::keys::Keys;
use super::noted::{ends_in_a_note, restored_rows};
use super::proposal::{Proposal, Verdict, chat_on};
use super::questions::{LetGo, OpenCall};
use super::state::{
    Answers, ChatState, ChatView, Effect, EntryId, Event, Row, Ruling, as_message, take_out,
};
use super::tools::{Answer, ApprovalId};
use super::turn::{
    self, Asked, Ended, Ends, LookedAt, OfTheRecords, TookIn, TurnFinished, TurnToken, WentAlong,
};
pub use super::turn::{Guided, Saving};
use crate::account::Effort;
use crate::caps::{Books, Caps, Counted};
use crate::copies::Copies;
use crate::memory::{Remembering, lifted_fact};
use crate::mention::{Attached, Files};
use crate::own_command::Line;
use crate::records::Recording;
use crate::roster::{Known, Roster};
use crate::trust::Changes;

/// How often the elapsed time of a running turn is refreshed.
const TICK: Duration = Duration::from_millis(100);

/// Something the person did in the window.
#[acton_message]
pub enum Intent {
    /// Send a question. A line that starts with `!` is a command of the
    /// person's own instead: it is run on their computer, as them, and the
    /// model reads what came of it with the next question. While something
    /// runs, either waits its turn.
    Submit {
        /// What they wrote.
        text: String,
    },
    /// Take a message back that waits. The view then has it as the one
    /// that was taken, unless it had gone already.
    TakeBack {
        /// The message.
        id: EntryId,
    },
    /// Send the next message that waits, although the answer before it
    /// failed. The rest follow when it is answered.
    SendNext,
    /// Keep what waits: a model is about to take over that needs another
    /// engine.
    Pause,
    /// Get ready to move to another engine: keep what waits, and say so in
    /// the view. Everything sent before this is in that view.
    HandOver,
    /// Let what waits go again.
    GoOn,
    /// The model that was to answer what waits does not take over. Keep it
    /// until the person sends it.
    Hold,
    /// Put the last question to the model again. One with no answer is
    /// tried again where it stands; one that was answered is asked once
    /// more. Does nothing while a turn runs.
    Retry,
    /// Stop the turn in flight, or the person's command.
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
    /// Answer the model's proposal to change one of its settings.
    Judge {
        /// The proposal being answered. An answer reaches only the one it
        /// names.
        proposal: ProposalId,
        /// What they said.
        verdict: Verdict,
    },
    /// Look at what a turn sent the model. The view has it once the turn's
    /// record is read.
    Look {
        /// The turn, or `None` for the last one.
        turn: Option<TurnId>,
    },
    /// Look at what going back to before a message would do to the files.
    /// Nothing goes back yet. Does nothing while something runs.
    GoBack {
        /// The message.
        at: EntryId,
    },
    /// Put the files back as the view offers it. What is sent meanwhile
    /// waits.
    PutBack {
        /// The files that go back although somebody else changed or
        /// removed them. Any other stays as it is then.
        also: Vec<PathBuf>,
        /// Whether the chat goes back with them, as with
        /// [`Self::TakeTheChatBack`].
        and_the_chat: bool,
    },
    /// Have the chat go on from before the message, and leave the files.
    /// The view says when it is time ([`ChatView::leaving`]): whoever runs
    /// the engine then starts another on the shorter chat.
    TakeTheChatBack,
    /// Undo the last going back.
    Undo,
    /// Leave the files as they are, or put away what came of a going back.
    Stay,
}

/// The sampling settings a turn is sent with: the effort the person
/// picked, if they picked one.
///
/// Whatever is left unset is the provider's own, which is where a setup
/// file's settings for it are and where the engine makes a change to them.
/// What is set here wins over the provider's own and would hide a later
/// change, so a temperature is never set.
#[must_use]
pub fn sampling(effort: Effort) -> SamplingParams {
    effort.map_or_else(SamplingParams::default, |effort| {
        SamplingParams::default().with_reasoning_effort(effort)
    })
}

/// The engine's own key for what happens to a call that can change
/// something.
const APPROVAL: &str = "cli.approval";

/// What a change to the engine's settings does to the window's rule
/// about calls that can change something, as an event for the session's
/// state. `None` when the change is to other settings.
///
/// The engine's keeper takes such a change from whoever asks and leaves
/// it to whoever puts the question, which is the session. Whatever the
/// new value is, the window asks, unless it is `deny`.
#[must_use]
pub fn ruled_by(changes: &[(String, Option<String>)]) -> Option<Event> {
    changes
        .iter()
        .rfind(|(key, _)| key == APPROVAL)
        .map(|(_, written)| Event::Ruled {
            changes: Changes::ruled(written.as_deref()),
        })
}

/// The same from the keeper's list: what it holds for the rule, where it
/// holds anything. A list that has nothing for it leaves the rule the
/// engine was started with.
#[must_use]
pub fn ruled_in(entries: &[SettingEntry]) -> Option<Event> {
    let held = entries
        .iter()
        .find(|entry| entry.key.join(".") == APPROVAL)?
        .value
        .as_ref()?
        .to_string();
    Some(Event::Ruled {
        changes: Changes::ruled(Some(&held)),
    })
}

/// Whether a change to the engine's settings changed a cap. The engine
/// follows such a change itself. The app reads the count again, so that
/// what stands under the message box is the cap the next request meets.
#[must_use]
pub fn recapped(changes: &[(String, Option<String>)]) -> bool {
    changes.iter().any(|(key, _)| key.starts_with("budget."))
}

/// Starts a task of the session's own that asks the engine where its
/// count stands and tells the session. The engine's accountant hears of
/// the change before the question reaches it: the task asks the broker
/// first, which has handed the change on by the time it answers.
fn count_again(actor: &ManagedActor<Started, Session>) {
    let Some(books) = actor.model.books.clone() else {
        return;
    };
    let session = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        if let Some(counted) = books.count().await {
            session.send(Recounted { counted }).await;
        }
    }));
}

/// The model that `provider` serves, if the engine has it.
///
/// A person can add a model while the engine runs. The engine has it
/// before it says so, so a name the session does not know yet is looked
/// up in what the engine has now.
fn model_of(actor: &mut ManagedActor<Started, Session>, provider: &str) -> Option<Arc<str>> {
    if !actor.model.known.models.contains_key(provider) {
        actor.model.known = actor.model.roster.as_ref()?.known();
        price_again(actor);
    }
    let model = actor.model.known.models.get(provider)?;
    Some(Arc::from(model.as_str()))
}

/// Shows which providers have no price now, and has the count made again
/// with the prices there are.
fn price_again(actor: &mut ManagedActor<Started, Session>) {
    let Session { roster, known, .. } = &actor.model;
    if let Some(unpriced) = roster.as_ref().map(|roster| roster.unpriced(known)) {
        note(actor, Event::Priced { unpriced });
    }
    count_again(actor);
}

/// What a session starts with.
#[derive(Clone, Debug, Default)]
pub struct Start {
    /// What answers the first message.
    pub answers: Answers,
    /// What the engine can answer with. The session asks it when it
    /// starts, and again when it is handed to a model that joined since.
    pub roster: Option<Roster>,
    /// The rows of a chat that goes on from another engine, as they were
    /// drawn there, and how many messages of history they stand for.
    pub carried: Option<(Arc<[Row]>, usize)>,
    /// Where each turn is saved when it ends. `None` for a session that
    /// is not saved.
    pub saving: Option<Saving>,
    /// The engine's approval desk, which asks the session before a call
    /// that can change something runs. `None` where the model has no tools.
    pub approvals: Option<Approvals>,
    /// The tools the desk has the person asked about every time, by name:
    /// the shell, where nothing else keeps a command from a saved sign-in.
    pub each_time: Arc<[Arc<str>]>,
    /// The engine's books, where it keeps a count: each turn's task asks
    /// them what the answer cost and where the count stands.
    pub books: Option<Books>,
    /// What writes down the requests of each turn. `None` for a session
    /// that says nothing of what the model was sent.
    pub recording: Option<Recording>,
    /// What has a copy made of each file a turn changes. `None` where no
    /// copies are made.
    pub copies: Option<Copies>,
    /// The engine's keys and tokens, which are kept out of what is saved
    /// and of what the person tells the model with a no.
    pub keys: Option<Keys>,
    /// Where the setup's caps stand as the engine starts.
    pub caps: Arc<Caps>,
    /// What was spent as the engine starts, where the engine can say.
    pub spend: Option<Dollars>,
    /// The engine's configuration keeper. The session asks it what it
    /// holds when it starts, so that a session its supervisor starts
    /// again goes on by a rule that was changed while the engine ran.
    pub keeper: Option<ActorHandle>,
    /// What happens to a call that can change something, as the engine
    /// starts. `None` where the model has no tools.
    pub changes: Option<Changes>,
    /// Whether the setup lists the tools that may run, which then need no
    /// yes unless changes are refused.
    pub by_list: bool,
    /// The engine's actor that holds the rules for a model's proposals to
    /// change a setting. `None` where the model has no way to make one.
    pub proposals: Option<ActorHandle>,
    /// The way to the files that steer the model. `None` for an engine
    /// that uses none.
    pub guided: Option<Guided>,
    /// The project's memory. `None` for a chat that has none.
    pub memory: Option<Remembering>,
    /// What reads the pictures a question names. `None` where the model
    /// has no files.
    pub pictures: Option<Files>,
    /// The engine's shell, which runs the person's own commands in the
    /// chat's folder. `None` where there is no way to run one.
    pub shell: Option<ActorHandle>,
}

/// Something the session hands to the engine before it takes its next
/// message: a decision on a call, or a change to the turns from here on.
enum Handed {
    /// Whether a call may run, on its way to the desk that asked.
    Decision(OutboundEnvelope, Answered),
    /// The provider that answers from here on.
    Provider(Conversation, Arc<str>),
    /// How much reasoning the turns from here on ask for.
    Sampling(Conversation, Effort),
    /// Which provider the chat is on and the effort it holds, for the
    /// rules about proposals.
    On(ActorHandle, ConversationOn),
    /// That the person sent a message, for the same rules: what they said
    /// no to may be proposed again.
    Spoke(ActorHandle),
    /// What came of a proposal.
    Proposal(ActorHandle, ProposalAnswered),
    /// A message to the shell about the person's command.
    Command(ToShell),
}

/// A message on its way to the shell. A shell that is not running any more
/// would never say how the command ended, so then the session is told.
struct ToShell {
    /// The way to the shell.
    shell: OutboundEnvelope,
    /// What it is told.
    told: Told,
    /// The session, and the row the command will be.
    session: ActorHandle,
    id: EntryId,
    /// When it was sent.
    at: Instant,
}

/// What the shell is told.
enum Told {
    Run(RunCommand),
    Stop(CommandId),
}

impl ToShell {
    async fn send(self) {
        let sent = match self.told {
            Told::Run(run) => self.shell.try_send(run).await,
            Told::Stop(id) => self.shell.try_send(StopCommand { id }).await,
        };
        if let Err(error) = sent {
            tracing::warn!(%error, "the shell that runs the person's commands is gone");
            not_run(&self.session, self.id, self.at);
        }
    }
}

/// Tells the session that nothing runs its command. In a task of its own:
/// this is called while the session handles a message, and it takes the
/// next one only after that.
fn not_run(session: &ActorHandle, id: EntryId, at: Instant) {
    let to = session.clone();
    drop(session.tracker().spawn(async move {
        to.send(Over {
            id,
            ending: Ending::Failed("the shell is not running".to_owned()),
            left_out: 0,
            at,
        })
        .await;
    }));
}

/// A message that waits is on its way into the turn with these pictures.
#[acton_message]
struct MadeReady {
    id: EntryId,
    attached: Attached,
}

/// The messages as they go into a turn, with the pictures they name. The
/// session hears what goes along before the turn has them.
async fn with_pictures(
    files: &Files,
    waiting: Vec<Waiting<EntryId>>,
    session: &ActorHandle,
) -> Vec<Addition> {
    let mut additions = Vec::with_capacity(waiting.len());
    for Waiting { id, text, .. } in waiting {
        let Some(name) = as_message(&id) else {
            continue;
        };
        if text.contains('@') {
            let (content, attached) = files.prepare(&text).await;
            session.send(MadeReady { id, attached }).await;
            additions.push(Addition::new(name, content));
        } else {
            additions.push(Addition::new(name, &*text));
        }
    }
    additions
}

/// The clock, while a turn runs.
#[acton_message]
struct Tick;

/// What the turns of the chat changed, for the message the person looks at.
#[acton_message]
struct Changed {
    at: EntryId,
    changes: Result<Vec<TurnChanges>, Arc<str>>,
}

/// Where the count stands, read again after a cap or a price was changed.
#[acton_message]
struct Recounted {
    counted: Counted,
}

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
    /// The engine's approval desk, which the session staffs.
    approvals: Option<Approvals>,
    /// The questions the desk waits to have answered.
    waiting: HashMap<ApprovalId, OpenCall>,
    /// What the engine can answer with, for asking it again.
    roster: Option<Roster>,
    /// What it last said it has.
    known: Known,
    /// Where each turn is saved when it ends.
    saving: Option<Saving>,
    /// The engine's books, for the task of each turn.
    books: Option<Books>,
    /// What writes down the requests of each turn.
    recording: Option<Recording>,
    /// What has a copy made of each file a turn changes.
    copies: Option<Copies>,
    /// The engine's keys and tokens, for the tasks that save or tell.
    keys: Option<Keys>,
    /// The engine's configuration keeper, asked what it holds when the
    /// session starts.
    keeper: Option<ActorHandle>,
    /// The engine's actor that waits for the answer to each proposal.
    proposals: Option<ActorHandle>,
    /// The way to the files that steer the model, for the task of each
    /// turn.
    guided: Option<Guided>,
    /// The project's memory, for the task of each turn.
    memory: Option<Remembering>,
    /// What reads the pictures a question names, for the task of each turn.
    pictures: Option<Files>,
    /// The engine's shell.
    shell: Option<ActorHandle>,
    /// The command that runs: the row it will be, and the shell's name for
    /// it. Gone once the shell has said how it ended.
    command: Option<(EntryId, CommandId)>,
    /// The keeper's revision with the latest change the session heard of.
    /// A list older than that says less than the session knows.
    heard: u64,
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
            approvals: None,
            waiting: HashMap::new(),
            roster: None,
            known: Known::default(),
            saving: None,
            books: None,
            recording: None,
            copies: None,
            keys: None,
            keeper: None,
            proposals: None,
            guided: None,
            memory: None,
            pictures: None,
            shell: None,
            command: None,
            heard: 0,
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
        _ => ChatState::restored(history.iter().flat_map(restored_rows)),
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
    let spend = feed.borrow().spend.or(start.spend);
    // And for the rule about changes: the person may have changed it on
    // the settings page since the engine started.
    let changes = feed.borrow().changes.or(start.changes);
    // What waited is still what the person wrote. A session that was
    // started again does not know what became of the turn before, so it
    // leaves the sending to them.
    let queue = {
        let view = feed.borrow();
        let interrupted = view.live.is_some() || view.running.is_some();
        let mut queue = view.queue.clone();
        // The turn may have taken some of them in and nobody was there to
        // hear of it. The engine's conversation knows.
        take_out(&mut queue, &conversation.ids_added_while_it_worked());
        if interrupted { queue.held() } else { queue }
    };
    // What the last turn sent is known to nobody else.
    let context = feed.borrow().context.clone();
    let remedies = Arc::clone(&feed.borrow().remedies);
    // Nor is what the person allowed for good. A rule that changed since
    // took it out of what was published.
    let always = Arc::clone(&feed.borrow().always);
    // The engine has its prices at hand, so they are asked for here and not
    // carried over.
    let known = start.roster.as_ref().map(Roster::known).unwrap_or_default();
    let unpriced = start.roster.as_ref().map(|roster| roster.unpriced(&known));
    session.model.state = rows
        .queueing(queue)
        .having_sent(
            context,
            start.recording.as_ref().is_some_and(Recording::is_kept),
        )
        .answered_by(answers)
        .asking_each_time(Arc::clone(&start.each_time))
        .counting(caps)
        .spending(spend)
        .missing_prices(unpriced.unwrap_or_default())
        .put_right_by(remedies)
        .ruled(changes)
        .listing(start.by_list)
        .keeping_files(start.copies.is_some(), ends_in_a_note(&history))
        .being_saved(start.saving.is_some())
        .allowing(always);
    session.model.approvals.clone_from(&start.approvals);
    session.model.books.clone_from(&start.books);
    session.model.recording.clone_from(&start.recording);
    session.model.copies.clone_from(&start.copies);
    session.model.keys.clone_from(&start.keys);
    session.model.conversation = Some(conversation.clone());
    session.model.feed = feed.clone();
    session.model.roster.clone_from(&start.roster);
    session.model.known = known;
    session.model.saving.clone_from(&start.saving);
    session.model.keeper.clone_from(&start.keeper);
    session.model.proposals.clone_from(&start.proposals);
    session.model.guided.clone_from(&start.guided);
    session.model.memory.clone_from(&start.memory);
    session.model.pictures.clone_from(&start.pictures);
    session.model.shell.clone_from(&start.shell);

    // The handlers that can settle a question hand the decision back to the
    // engine before they take the next message. The rest never wait.
    session
        .mutate_on::<Intent>(|actor, ctx| {
            let at = now(actor);
            let event = match ctx.message() {
                Intent::AnswerWith { provider } => {
                    // The engine refuses a name it does not have. Nothing
                    // is shown as answering that cannot answer.
                    let Some(model) = model_of(actor, provider) else {
                        tracing::warn!(%provider, "the engine has no such provider to answer with");
                        return Reply::ready();
                    };
                    Event::Picked {
                        provider: Arc::from(provider.as_str()),
                        model,
                    }
                }
                Intent::Reason { effort } => Event::EffortPicked { effort: *effort },
                Intent::Submit { text } => Event::Submitted {
                    question: EntryId::new(),
                    answer: EntryId::new(),
                    text: text.clone(),
                    at,
                },
                Intent::TakeBack { id } => Event::TakenBack { id: id.clone() },
                Intent::SendNext => Event::NextSent { at },
                Intent::Pause => Event::Paused,
                Intent::HandOver => Event::HandedOver,
                Intent::GoOn => Event::Resumed { at },
                Intent::Hold => Event::Held,
                Intent::Retry => Event::RetryRequested {
                    question: EntryId::new(),
                    answer: EntryId::new(),
                    at,
                },
                Intent::Stop => Event::StopRequested,
                Intent::Answer { approval, answer } => Event::Answered {
                    approval: approval.clone(),
                    answer: answer.clone(),
                    at,
                },
                Intent::Judge { proposal, verdict } => Event::Judged {
                    id: proposal.clone(),
                    verdict: *verdict,
                    at,
                },
                Intent::Look { turn } => Event::Look { turn: turn.clone() },
                Intent::GoBack { at } => Event::GoingBack { at: at.clone() },
                Intent::PutBack { also, and_the_chat } => Event::PutBack {
                    also: also.clone(),
                    and_the_chat: *and_the_chat,
                },
                Intent::TakeTheChatBack => Event::ChatTakenBack,
                Intent::Undo => Event::UndoRequested,
                Intent::Stay => Event::BackClosed,
            };
            Reply::pending(deliver(advance(actor, event)))
        })
        // The model proposes a change to one of its settings. The engine
        // has judged that the person may be asked.
        .mutate_on::<ProposeSetting>(|actor, ctx| {
            let asked = ctx.message();
            let at = now(actor);
            let handed = match Proposal::of(asked) {
                Some(proposal) => advance(actor, Event::Proposed { proposal, at }),
                None => {
                    tracing::warn!(
                        setting = asked.name,
                        "a proposal cannot be carried out here"
                    );
                    proposal_answered(actor, &asked.id, ProposalAnswer::Withdrawn)
                        .into_iter()
                        .collect()
                }
            };
            Reply::pending(deliver(handed))
        })
        .mutate_on_sync::<ProposalWithdrawn>(|actor, ctx| {
            let id = ctx.message().id.clone();
            note(actor, Event::ProposalWithdrawn { id });
        })
        .mutate_on::<ProposalStillOpen>(|actor, ctx| {
            let id = ctx.message().id.clone();
            Reply::pending(deliver(advance(actor, Event::ProposalStillOpen { id })))
        })
        // The engine's keeper announces a change to the settings and
        // leaves it to whoever owns the value. A provider follows a change
        // to its own temperature or effort by itself.
        .mutate_on::<ConfigChanged>(|actor, ctx| {
            actor.model.heard = actor.model.heard.max(ctx.message().revision);
            if recapped(&ctx.message().changes) {
                count_again(actor);
            }
            // What happens to a call that can change something is the
            // session's too: it is the one that puts the question.
            let handed = ruled_by(&ctx.message().changes)
                .map(|event| advance(actor, event))
                .unwrap_or_default();
            Reply::pending(deliver(handed))
        })
        // The engine has other prices. It counts what the run spent with
        // them, for what was used before as well.
        .mutate_on_sync::<LimitsChanged>(|actor, ctx| {
            if ctx.message().prices.is_empty() {
                return;
            }
            price_again(actor);
        })
        // Where the count stands since a cap or a price was changed.
        .mutate_on_sync::<Recounted>(|actor, ctx| {
            let Counted { caps, spend } = ctx.message().counted.clone();
            note(actor, Event::Counted { caps, spend });
        })
        // What the keeper held when the session started. A session its
        // supervisor starts again learns here what was changed while the
        // engine ran, and goes on by it.
        .mutate_on::<SettingsList>(|actor, ctx| {
            let listed = ctx.message();
            if listed.revision < actor.model.heard {
                return Reply::ready();
            }
            let handed = ruled_in(&listed.entries)
                .map(|event| advance(actor, event))
                .unwrap_or_default();
            Reply::pending(deliver(handed))
        })
        .mutate_on::<Question>(|actor, ctx| {
            let question = ctx.message();
            // The question gets a name of its own, and the way back to the
            // desk waits under that name for the person's answer.
            let approval = ApprovalId::new();
            let open = OpenCall::new(
                question,
                ctx.reply_envelope(),
                approval.clone(),
                actor.handle(),
            );
            actor.model.waiting.insert(approval.clone(), open);
            let ToolInvocation {
                tool_name,
                arguments,
                tool_call_id,
                ..
            } = question.invocation.clone();
            // The desk shows what a fact says among the arguments, and the
            // window has a place of its own for it.
            let (arguments, fact) = lifted_fact(&tool_name, arguments);
            let at = now(actor);
            Reply::pending(deliver(advance(
                actor,
                Event::Asked {
                    approval,
                    call: Arc::from(tool_call_id),
                    tool: Arc::from(tool_name),
                    arguments: Arc::new(arguments),
                    fact: fact.map(Arc::new),
                    at,
                },
            )))
        })
        .mutate_on_sync::<LetGo>(|actor, ctx| {
            let approval = ctx.message().approval.clone();
            // The person may have answered first. Otherwise there is nobody
            // to answer: the desk drops the question by itself.
            if actor.model.waiting.remove(&approval).is_some() {
                note(actor, Event::LetGo { approval });
            }
        })
        .mutate_on_sync::<CallAnswered>(|actor, ctx| {
            let CallAnswered {
                conversation,
                turn,
                call,
                by,
                ..
            } = ctx.message();
            let own = actor.model.conversation.as_ref().map(Conversation::id);
            if own.is_none() || conversation.as_ref() != own {
                return;
            }
            let event = Event::CallRuled {
                turn: Arc::from(turn.to_string()),
                call: Arc::from(call.as_str()),
                by: *by,
            };
            note(actor, event);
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
                    refused: result.refused,
                },
            )))
        })
        .mutate_on::<TurnFinished>(|actor, ctx| {
            let TurnFinished {
                answer,
                outcome,
                counted,
                context,
                made_with,
            } = ctx.message().clone();
            // Published with the end of the turn, in one view.
            drop(actor.model.state.apply(Event::Sent { context }));
            if let Some(made_with) = made_with {
                let answer = answer.clone();
                let event = Event::MadeWith { answer, made_with };
                drop(actor.model.state.apply(event));
            }
            if let Some(Counted { caps, spend }) = counted {
                drop(actor.model.state.apply(Event::Counted { caps, spend }));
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
        .mutate_on::<OfTheRecords>(|actor, ctx| {
            let OfTheRecords(news) = ctx.message().clone();
            Reply::pending(deliver(advance(actor, Event::OfTheRecords(news))))
        })
        .mutate_on::<FromTheRecords>(|actor, ctx| {
            let FromTheRecords { asked, answer } = ctx.message().clone();
            let event = Event::RecordsRead { asked, answer };
            Reply::pending(deliver(advance(actor, event)))
        })
        .mutate_on_sync::<Changed>(|actor, ctx| {
            let Changed { at, changes } = ctx.message().clone();
            note(actor, Event::ChangesListed { at, changes });
        })
        .mutate_on::<WentBack>(|actor, ctx| {
            let result = ctx.message().result.clone();
            let at = now(actor);
            Reply::pending(deliver(advance(actor, Event::FilesPutBack { result, at })))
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
        // The shell sends the next part of the output once this one is on
        // screen, so a command that prints without end never gets ahead of
        // the window.
        .mutate_on::<CommandPrinted>(|actor, ctx| {
            let printed = ctx.message();
            let command = printed.id.clone();
            if let Some(id) = row_of(actor, &command) {
                let event = Event::CommandPrinted {
                    id,
                    lines: printed.lines.iter().map(Line::from).collect(),
                    partial: printed.partial.as_ref().map(Line::from),
                };
                note(actor, event);
            }
            let shell = ctx.reply_envelope();
            Reply::pending(async move { shell.send(OutputShown { id: command }).await })
        })
        .mutate_on_sync::<CommandEnded>(|actor, ctx| {
            let ended = ctx.message();
            let Some(id) = row_of(actor, &ended.id) else {
                return;
            };
            actor.model.command = None;
            let over = Over {
                id,
                ending: ended.ending.clone(),
                left_out: ended.shared.left_out,
                at: now(actor),
            };
            let session = actor.handle().clone();
            // Tracked, so stopping the session waits until the chat has
            // the command.
            drop(actor.handle().tracker().spawn(command::put_on_record(
                session,
                actor.model.conversation.clone(),
                actor.model.saving.clone(),
                actor.model.keys.clone(),
                actor.model.guided.clone(),
                ended.note.clone(),
                over,
            )));
        })
        .mutate_on_sync::<Over>(|actor, ctx| {
            let Over {
                id,
                ending,
                left_out,
                at,
            } = ctx.message().clone();
            note(
                actor,
                Event::CommandEnded {
                    id,
                    ending,
                    left_out,
                    at,
                },
            );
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
        .mutate_on_sync::<LookedAt>(|actor, ctx| {
            let LookedAt { answer, checked } = ctx.message().clone();
            note(actor, Event::Remembered { answer, checked });
        })
        .mutate_on_sync::<WentAlong>(|actor, ctx| {
            let WentAlong { answer, attached } = ctx.message().clone();
            note(actor, Event::Attached { answer, attached });
        })
        // The turn is between two steps, and takes in what the person sent
        // meanwhile. It waits a moment for the answer. One that comes
        // later is dropped, and the turn asks again at its next pause.
        .mutate_on::<AnythingToAdd>(|actor, ctx| {
            let question = ctx.message().clone();
            let reply = ctx.reply_envelope();
            let waiting = actor.model.state.hand_in(&question.turn_id.to_string());
            if !waiting.is_empty() {
                // They can no longer be taken back, and the view says so.
                actor.model.feed.send_replace(actor.model.state.view());
            }
            // Only an `@` can name a picture.
            let pictures = actor
                .model
                .pictures
                .clone()
                .filter(|_| waiting.iter().any(|message| message.text.contains('@')));
            let Some(files) = pictures else {
                let additions = waiting.into_iter().filter_map(|message| {
                    Some(Addition::new(as_message(&message.id)?, &*message.text))
                });
                let answer = question.answer(additions);
                return Reply::pending(async move { reply.send(answer).await });
            };
            let session = actor.handle().clone();
            // Tracked, so stopping the session waits for it. Reading the
            // pictures ends by itself.
            drop(actor.handle().tracker().spawn(async move {
                let additions = with_pictures(&files, waiting, &session).await;
                reply.send(question.answer(additions)).await;
            }));
            Reply::ready()
        })
        .mutate_on_sync::<MadeReady>(|actor, ctx| {
            let MadeReady { id, attached } = ctx.message().clone();
            note(actor, Event::Prepared { id, attached });
        })
        // The turn says what it took before the model reads it, and once
        // more when it ends: it may have been stopped in between.
        .mutate_on::<Added>(|actor, ctx| {
            let taken = &ctx.message().messages;
            let messages = taken.iter().map(|message| message.id.clone()).collect();
            Reply::pending(deliver(advance(actor, Event::WentIn { messages })))
        })
        .mutate_on::<TookIn>(|actor, ctx| {
            let messages = ctx.message().messages.clone();
            Reply::pending(deliver(advance(actor, Event::WentIn { messages })))
        })
        .mutate_on_sync::<Tick>(|actor, _| {
            let at = now(actor);
            note(actor, Event::Ticked { at });
        });

    // The window may already be open, so show what was restored.
    session.after_start(|actor| {
        actor.model.feed.send_replace(actor.model.state.view());
        let handle = actor.handle().clone();
        // The question goes out in an envelope that names the session as
        // the place the answer comes back to, and the answer is handled
        // as a message. The changes are subscribed to first, so none
        // falls between the list and the changes after it.
        let asked = actor
            .model
            .keeper
            .as_ref()
            .map(|keeper| handle.create_envelope(Some(keeper.reply_address())));
        // From here on a call that can change something has someone to be
        // put to. A question that was open when the last session went is
        // put to this one, and refused, for its turn is not here.
        let staffing = actor.model.approvals.clone();
        // The engine starts out assuming that the chat holds no effort of
        // its own, and a session that was started again may be on another
        // provider than the engine started with.
        let on = chat_is_on(actor);
        // What the last turn sent is on record in a chat that was opened
        // again, and so is which earlier turns can be looked at.
        read_the_records(actor, None);
        Reply::pending(async move {
            deliver(on.into_iter().collect()).await;
            handle.subscribe::<LLMStreamStart>().await;
            handle.subscribe::<TurnLifecycle>().await;
            handle.subscribe::<LLMStreamToolResult>().await;
            handle.subscribe::<ConfigChanged>().await;
            handle.subscribe::<LimitsChanged>().await;
            handle.subscribe::<CallAnswered>().await;
            if let Some(desk) = staffing {
                desk.staff(&handle).await;
            }
            if let Some(asked) = asked {
                asked.send(ListSettings).await;
            }
        })
    });

    // A session that stops hangs up its turn, so the task that waits on the
    // engine ends and the stop does not wait for the model. Every question
    // still open goes with it, for the engine lets go of a call whose turn
    // was hung up. The stop does not wait for that either.
    session.before_stop(|actor| {
        hang_up(actor.model.stop.as_ref());
        for open in actor.model.waiting.values() {
            open.stop_watching();
        }
        if let Some(clock) = actor.model.clock.as_ref() {
            clock.cancel();
        }
        Reply::ready()
    });
}

fn now(actor: &ManagedActor<Started, Session>) -> Instant {
    actor.handle().clock().now()
}

/// The row of the command the shell knows as `command`, while it runs.
fn row_of(actor: &ManagedActor<Started, Session>, command: &CommandId) -> Option<EntryId> {
    let (id, running) = actor.model.command.as_ref()?;
    (running == command).then(|| id.clone())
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
    let before = actor.model.state.answers().clone();
    let effects = actor.model.state.apply(event);
    // What the chat holds itself is told first: the engine then never
    // hears that a change is made while it still goes by the old value.
    let on = (*actor.model.state.answers() != before)
        .then(|| chat_is_on(actor))
        .flatten();
    let handed = on
        .into_iter()
        .chain(effects.into_iter().flat_map(|effect| {
            // A command of the person's own is something they said, too.
            let spoke = matches!(
                effect,
                Effect::StartTurn { .. } | Effect::RunCommand { .. } | Effect::PersonSpoke
            );
            let spoke = spoke.then(|| actor.model.proposals.clone()).flatten();
            spoke
                .map(Handed::Spoke)
                .into_iter()
                .chain(perform(actor, effect))
        }))
        .collect();
    actor.model.feed.send_replace(actor.model.state.view());
    handed
}

/// What the rules about proposals are told of the chat as it stands.
fn chat_is_on(actor: &ManagedActor<Started, Session>) -> Option<Handed> {
    let proposals = actor.model.proposals.clone()?;
    Some(Handed::On(proposals, chat_on(actor.model.state.answers())))
}

/// What the records of the chat say, for the session that asked.
#[acton_message]
struct FromTheRecords {
    /// The turn whose record was asked for, or `None` for the last one.
    asked: Option<TurnId>,
    answer: Result<Option<ContextAt>, Arc<str>>,
}

/// Has the record of `turn`, or the last one, read. Nothing happens in a
/// chat whose turns leave none.
fn read_the_records(actor: &ManagedActor<Started, Session>, turn: Option<TurnId>) {
    let Some(recording) = actor.model.recording.clone().filter(Recording::is_kept) else {
        return;
    };
    let session = actor.handle().clone();
    // Tracked, so stopping the session waits for it, and the chat is let go
    // of after that. Each step of it ends by itself.
    drop(actor.handle().tracker().spawn(async move {
        let answer = recording.read(turn.clone()).await;
        let asked = turn;
        session.send(FromTheRecords { asked, answer }).await;
    }));
}

/// What came of a proposal, on its way to the engine.
fn proposal_answered(
    actor: &ManagedActor<Started, Session>,
    id: &ProposalId,
    answer: ProposalAnswer,
) -> Option<Handed> {
    let proposals = actor.model.proposals.clone()?;
    Some(Handed::Proposal(
        proposals,
        ProposalAnswered::new(id.clone(), answer),
    ))
}

/// [`advance`] for an event that settles no question.
///
/// If one ever did, its answer would be dropped here, and the call would
/// wait on until its turn is stopped.
fn note(actor: &mut ManagedActor<Started, Session>, event: Event) {
    drop(advance(actor, event));
}

/// Answers the desk with a no and what the person said with it. The desk
/// takes the keys of the setup out of the words. It does not know the
/// tokens of a sign-in, so those are taken out here. That looks at the
/// disk, so it is not the session that waits for it.
async fn decline_saying(keys: Option<Keys>, words: Arc<str>, open: OpenCall) {
    let words = Keys::known(keys.as_ref())
        .await
        .taken_out_of(&words)
        .map_or(words, Arc::from);
    let (desk, answered) = open.answered(Ruling::No(Some(words)));
    desk.send(answered).await;
}

/// Hands the engine what the session decided, in order.
///
/// The one thing a handler of the session waits for. An answer goes to the
/// engine's approval desk, which never waits for the session. A change of
/// provider or of sampling is put in the conversation's queue, and nothing
/// waits for it to be carried out. What the engine's rules about proposals
/// are told is a message like any other. Because the session takes its
/// next message only after this, the question that follows a pick is
/// queued behind it and is answered by what was picked.
async fn deliver(handed: Vec<Handed>) {
    for handed in handed {
        match handed {
            Handed::Decision(desk, answered) => desk.send(answered).await,
            Handed::Provider(conversation, provider) => {
                if let Err(error) = conversation.set_provider(&*provider).await {
                    tracing::warn!(%error, %provider, "the engine did not take the provider");
                }
            }
            Handed::Sampling(conversation, effort) => {
                conversation.set_sampling(sampling(effort)).await;
            }
            Handed::On(proposals, on) => proposals.send(on).await,
            Handed::Spoke(proposals) => proposals.send(PersonSpoke).await,
            Handed::Proposal(proposals, answered) => proposals.send(answered).await,
            Handed::Command(command) => command.send().await,
        }
    }
}

/// Has the shell run the person's command. `command` is what they typed
/// after the `!`, and never anything a model, a tool or a saved chat says.
fn run(actor: &mut ManagedActor<Started, Session>, id: EntryId, command: &str) -> Option<Handed> {
    let provider = &actor.model.state.answers().provider;
    let room = actor.model.known.rooms.get(&**provider).copied();
    let run = RunCommand::new(command, actor.handle()).window(room);
    actor.model.command = Some((id.clone(), run.id().clone()));
    let handed = to_shell(actor, id.clone(), Told::Run(run));
    if handed.is_none() {
        not_run(actor.handle(), id, now(actor));
    }
    handed
}

/// `told` on its way to the shell. `None` where there is no shell.
fn to_shell(actor: &ManagedActor<Started, Session>, id: EntryId, told: Told) -> Option<Handed> {
    let shell = actor.model.shell.as_ref()?;
    let session = actor.handle().clone();
    Some(Handed::Command(ToShell {
        shell: session.create_envelope(Some(shell.reply_address())),
        told,
        session,
        id,
        at: now(actor),
    }))
}

fn perform(actor: &mut ManagedActor<Started, Session>, effect: Effect) -> Option<Handed> {
    match effect {
        Effect::AnswerWith { provider } => {
            let conversation = actor.model.conversation.clone()?;
            return Some(Handed::Provider(conversation, provider));
        }
        Effect::Sample { effort } => {
            let conversation = actor.model.conversation.clone()?;
            return Some(Handed::Sampling(conversation, effort));
        }
        Effect::Decide { approval, ruling } => {
            let open = actor.model.waiting.remove(&approval)?;
            if let Ruling::No(Some(words)) = ruling {
                // Tracked, so stopping the session waits until the desk
                // has its answer.
                let told = decline_saying(actor.model.keys.clone(), words, open);
                drop(actor.handle().tracker().spawn(told));
                return None;
            }
            let (desk, answered) = open.answered(ruling);
            return Some(Handed::Decision(desk, answered));
        }
        Effect::AnswerProposal { id, answer } => return proposal_answered(actor, &id, answer),
        Effect::StartTurn {
            answer,
            text,
            again,
        } => {
            let conversation = actor.model.conversation.clone()?;
            let (stop, stopped) = oneshot::channel();
            actor.model.stop = Some(stop);
            let session = actor.handle().clone();
            let runtime = actor.runtime().clone();
            // What answers this turn is what answers now: a pick that
            // comes while it runs is for the next one.
            let answers = actor.model.state.answers();
            let by = AnsweredBy::new(
                &*answers.provider,
                &*answers.model,
                actor
                    .model
                    .known
                    .places
                    .get(&*answers.provider)
                    .cloned()
                    .unwrap_or_default(),
            );
            let asked = Asked {
                answer,
                question: text,
                again,
                stop: stopped,
                by,
                shown: actor.model.feed.subscribe(),
                memory: actor.model.memory.clone(),
                pictures: actor.model.pictures.clone(),
                recording: actor.model.recording.clone(),
                copies: actor.model.copies.clone(),
                keys: actor.model.keys.clone(),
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
                actor.model.guided.clone(),
            )));
        }
        Effect::RunCommand { id, command } => {
            return run(actor, id, &command);
        }
        // `advance` tells the rules about proposals, for this and for
        // whatever else the person sends.
        Effect::PersonSpoke => {}
        Effect::ReadRecord { turn } => read_the_records(actor, Some(turn)),
        Effect::ListChanges { at } => {
            let copies = actor.model.copies.clone();
            let session = actor.handle().clone();
            drop(actor.handle().tracker().spawn(async move {
                let changes = match copies {
                    Some(copies) => copies.changes().await,
                    None => Ok(Vec::new()),
                };
                session.send(Changed { at, changes }).await;
            }));
        }
        Effect::PutBack(going) => {
            let copies = actor.model.copies.clone()?;
            // Tracked, so stopping the session waits until the files are
            // back and the chat says so.
            drop(actor.handle().tracker().spawn(command::put_back(
                actor.handle().clone(),
                copies,
                going,
                actor.model.conversation.clone(),
                actor.model.saving.clone(),
                actor.model.keys.clone(),
                actor.model.guided.clone(),
            )));
        }
        Effect::StopCommand { id } => {
            let (_, running) = actor.model.command.as_ref()?;
            let told = Told::Stop(running.clone());
            return to_shell(actor, id, told);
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

#[cfg(test)]
mod tests {
    use acton_ai::llm::ReasoningEffort;

    use super::*;

    #[test]
    fn a_turn_is_sent_with_the_effort_that_was_picked_and_nothing_else() {
        let high = Some(ReasoningEffort::High);

        assert_eq!(sampling(high).reasoning_effort, high);
        assert_eq!(sampling(None).reasoning_effort, None);
        // One that was set here would hide what the settings say later.
        assert_eq!(sampling(high).temperature, None);
    }
}
