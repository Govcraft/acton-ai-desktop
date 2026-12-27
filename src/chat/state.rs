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

use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use acton_ai::approval::desk::DecidedBy;
use acton_ai::config::tool::ProposalAnswer;
use acton_ai::input::{Goes, Waiting};
use acton_ai::kept_files::TurnChanges;
use acton_ai::policy::Refused;
use acton_ai::prelude::Remedy;
use acton_ai::record::ContextAt;
use acton_ai::session::note::{Bill, Cost, Dollars, TokenCap, TurnSources};
use acton_ai::shell::{self, command_in};
use acton_ai::types::{MessageId, ProposalId, TurnId};
use mti::prelude::*;
use serde_json::Value;

use super::Queue;
use super::back::{Back, Done, Going, Leaving, NotDone, Returning, Stands};
use super::look::{Look, WasSent};
use super::proposal::{About, Proposal, Verdict};
use super::tools::{Answer, ApprovalId, Consent, Progress, Shortened, ToolCall, sources};
use crate::account::Effort;
use crate::caps::Caps;
use crate::memory::{Beside, Checked, InQuestion};
use crate::mention::{Attached, Unseen};
use crate::own_command::{Line, Output, Ran};
use crate::records::{MadeWith, News};
use crate::trust::Changes;

/// How long a question has to be on screen before an answer to it counts.
///
/// A question appears when the model decides, not when the person looks. A
/// click that was already on its way to whatever stood there before must
/// not approve a call nobody has read.
pub const OPENS_AFTER: Duration = Duration::from_millis(500);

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
            tools: Arc::default(),
            sources: Arc::default(),
            ending: Ending::Unanswered,
            receipt: None,
            ran: None,
            memory: Beside::default(),
            attached: Attached::default(),
            unseen: None,
            made_with: None,
            said: Arc::default(),
            turn: None,
        }
    }

    /// A row that ran to its end, with a fresh identifier.
    #[must_use]
    pub fn complete(role: Role, text: &str) -> Self {
        Self {
            id: EntryId::new(),
            role,
            text: Arc::from(text),
            tools: Arc::default(),
            sources: Arc::default(),
            ending: Ending::Complete,
            receipt: None,
            ran: None,
            memory: Beside::default(),
            attached: Attached::default(),
            unseen: None,
            made_with: None,
            said: Arc::default(),
            turn: None,
        }
    }

    /// A command the person ran themself, and what came of it.
    #[must_use]
    pub fn command(id: EntryId, command: &str, ran: Ran) -> Self {
        Self {
            id,
            ran: Some(Arc::new(ran)),
            ..Self::complete(Role::Command, command)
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

    /// The name the engine knows a message by that goes into a running
    /// turn, which is this one behind the engine's own prefix.
    ///
    /// Nothing has to remember which name stands for which: a message the
    /// engine names is found again by asking each one that waits. `None`
    /// never happens, for the two kinds of name differ only in front.
    #[must_use]
    pub fn as_message(&self) -> Option<MessageId> {
        let name = self.to_string();
        let (_, suffix) = name.rsplit_once('_')?;
        MessageId::parse(&format!("{}_{suffix}", MessageId::PREFIX)).ok()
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
    /// The person, as a command they ran on their own computer. It is
    /// neither a question nor an answer: the model reads what came of it
    /// with the next question.
    Command,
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
    /// Tokens sent to the model: the whole prompt of every request of the
    /// turn, whether or not a cache already held part of it.
    pub input_tokens: u64,
    /// How many of those a prompt cache served.
    pub cached_tokens: u64,
    /// Tokens the model wrote.
    pub output_tokens: u64,
    /// The engine's own name for the turn, for finding its record later.
    pub turn: Arc<str>,
    /// The model that answered. One chat can have several.
    pub model: Arc<str>,
    /// Where the tokens of the provider that answered stood against the
    /// setup's cap on them when the turn had ended. `None` for a provider
    /// with no cap in tokens.
    pub cap: Option<TokenCap>,
    /// What the answer cost, and where the dollars stood against the
    /// setup's spend cap when the turn had ended.
    pub bill: Bill,
}

/// Something the person said while the model worked on their question. It
/// went in between two steps of the turn, and the answer goes on after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    /// Its name while it waited, and here.
    pub id: EntryId,
    /// What they wrote.
    pub text: Arc<str>,
    /// How much of the answer's text stands before it, in bytes.
    pub at: usize,
    /// How many of the answer's calls stand before it.
    pub after: usize,
    /// The pictures that went with it, and the ones that did not.
    pub attached: Attached,
}

/// One finished row of the conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Stable for as long as the row exists.
    pub id: EntryId,
    /// Who wrote it.
    pub role: Role,
    /// The text, as Markdown for an answer. Of a command, the command.
    pub text: Arc<str>,
    /// The tools an answer called, in the order it called them. Each one
    /// says where in the text it was called.
    pub tools: Arc<[ToolCall]>,
    /// The web pages those calls drew on.
    pub sources: Arc<TurnSources>,
    /// How it ended.
    pub ending: Ending,
    /// What it took, for an answer that ran to its end.
    pub receipt: Option<Receipt>,
    /// What came of a command.
    pub ran: Option<Arc<Ran>>,
    /// What there is to say about the project's memory, for an answer.
    pub memory: Beside,
    /// The pictures that went with a question, and the ones that did not.
    pub attached: Attached,
    /// The pictures an answer was given without. It is not saved with the
    /// chat.
    pub unseen: Option<Arc<Unseen>>,
    /// What there is to say of how the turn of an answer was asked: what of
    /// the setup changed since the turn before, and who took over. It is
    /// not saved with the chat.
    pub made_with: Option<Arc<MadeWith>>,
    /// What the person said while an answer was on its way, in the order
    /// it went in.
    pub said: Arc<[Said]>,
    /// The engine's own name for the turn an answer is from, however it
    /// ended. `None` where it is not known, as for a chat that was saved
    /// without one.
    pub turn: Option<TurnId>,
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
    /// A tool the model called is running.
    Working,
    /// A call, or a proposal to change a setting, waits for the person's
    /// yes or no.
    Asking,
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
            Self::Working => "Running a tool",
            Self::Asking => "Waiting on you",
            Self::Stopping => "Stopping",
        }
    }
}

/// The turn in flight, as the window shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveView {
    /// The answer row being filled.
    pub id: EntryId,
    /// What has arrived so far.
    pub text: Arc<str>,
    /// The tools called so far, in order.
    pub tools: Arc<[ToolCall]>,
    /// What the person said meanwhile that has gone in, in order.
    pub said: Arc<[Said]>,
    /// The change to one of its settings the model proposed, while it
    /// waits for the person. There is never more than one.
    pub proposal: Option<Proposal>,
    /// The look at the project's memory before the question went out,
    /// where there is something to say about it.
    pub checked: Option<Checked>,
    /// What the turn is doing.
    pub step: Step,
    /// Since the question was sent.
    pub elapsed: Duration,
}

/// A command of the person's own that runs now, as the window shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningView {
    /// The row it will be.
    pub id: EntryId,
    /// The command, without the `!`.
    pub command: Arc<str>,
    /// What it has printed so far.
    pub output: Output,
    /// The line it is still writing, if there is anything on it.
    pub partial: Option<Arc<Line>>,
    /// Since it was sent.
    pub elapsed: Duration,
    /// Whether the person asked to stop it.
    pub stopping: bool,
}

/// What answers the next message, and how much it reasons first.
///
/// A turn in flight finishes with what it started with. This is what the
/// one after it gets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answers {
    /// The engine's name for the provider.
    pub provider: Arc<str>,
    /// The model it serves.
    pub model: Arc<str>,
    /// The reasoning effort asked for. `None` leaves it to the model and
    /// to what the setup says for its provider.
    pub effort: Effort,
}

/// How the last question of a conversation can be put to the model again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    /// It got no answer: its turn was stopped or failed, or no answer is
    /// on record. It is tried again where it stands, and the model takes
    /// up from the tool work that is there.
    TryAgain,
    /// It was answered, or the person ran a command after it. It is asked
    /// once more, as a question of its own.
    AskAgain,
}

/// Takes the messages a turn took in out of `queue`, by the engine's names
/// for them. One that is not there is passed over.
pub(super) fn take_out(queue: &mut Queue, messages: &[MessageId]) -> Vec<Waiting<EntryId>> {
    let names: Vec<EntryId> = queue
        .waiting()
        .iter()
        .map(|waiting| &waiting.id)
        .filter(|id| id.as_message().is_some_and(|id| messages.contains(&id)))
        .cloned()
        .collect();
    queue.went_in(&names)
}

/// What another try at the last question among `settled` would be, and
/// that question. `None` when nothing was asked yet.
///
/// A question a command was run after is asked as a new one, answered or
/// not: what the command printed stands after it, and the model is to read
/// that before it answers. So is one after which the model was `told`
/// something else.
fn retry_of(settled: &[Row], told: bool) -> Option<(Retry, &Row)> {
    let question = settled.iter().rfind(|row| row.role == Role::User)?;
    let settles = settled.last().is_some_and(|last| match last.role {
        Role::Assistant => last.ending == Ending::Complete,
        Role::Command => true,
        Role::User => false,
    });
    let retry = if settles || told {
        Retry::AskAgain
    } else {
        Retry::TryAgain
    };
    Some((retry, question))
}

/// Everything the window needs to draw the conversation.
///
/// Cheap to clone: the finished rows and the lines of a command are shared,
/// and only the turn in flight is copied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatView {
    /// The finished rows, oldest first.
    pub settled: Arc<[Row]>,
    /// The turn in flight, if there is one.
    pub live: Option<LiveView>,
    /// The person's own command that runs now, if there is one. Never at
    /// the same time as a turn.
    pub running: Option<RunningView>,
    /// What the person sent meanwhile, which waits for its turn.
    pub queue: Queue,
    /// What answers the next message.
    pub answers: Answers,
    /// The providers the setup caps in tokens, and where each stands as
    /// the engine last counted.
    pub caps: Arc<Caps>,
    /// What was spent so far, as the engine last counted, where it can
    /// say: against the setup's spend cap, or at the setup's prices.
    pub spend: Option<Dollars>,
    /// The providers whose answers cost money and that have no price, by
    /// name, as the engine has its prices now.
    pub unpriced: Arc<[String]>,
    /// What the person can do about the last turn, where it failed and the
    /// engine can say. Empty once something else was started.
    pub remedies: Arc<[Remedy]>,
    /// What happens now to a call that can change something. `None`
    /// where the engine asks the window about no call, and before a
    /// session has said.
    pub changes: Option<Changes>,
    /// What the last request of the last turn carried, and what the model
    /// no longer had by then. In a chat that was opened again it is the last
    /// turn on record. `None` before the first turn, and after one that
    /// nothing was written down of.
    pub context: Option<Arc<ContextAt>>,
    /// The same of the turn the person looks at, which is the last one
    /// until they go to another, and the turns beside it.
    pub sent: Option<WasSent>,
    /// What the person should know about the records of the turns. `None`
    /// once another turn was started.
    pub records: Option<News>,
    /// Whether files can go back in this chat: copies are made of those
    /// its turns change.
    pub goes_back: bool,
    /// Whether the chat is saved. Only then can the chat itself go back.
    pub saved: bool,
    /// The message the person thinks of going back to.
    pub back: Option<Back>,
    /// Whether the model was told after the last question that files were
    /// put back.
    pub told: bool,
    /// The tools the person answered "always" for.
    pub always: Arc<BTreeSet<Arc<str>>>,
}

impl ChatView {
    /// How the last question can be put to the model again. `None` while
    /// a turn or a command runs, while the chat waits for another model,
    /// and when nothing was asked yet.
    #[must_use]
    pub fn retry(&self) -> Option<Retry> {
        if self.live.is_some()
            || self.running.is_some()
            || self.is_putting_back()
            || self.queue.is_paused()
        {
            return None;
        }
        retry_of(&self.settled, self.told).map(|(retry, _)| retry)
    }

    /// Whether files or the chat are on their way back. Nothing else runs
    /// meanwhile.
    #[must_use]
    pub fn is_putting_back(&self) -> bool {
        self.back
            .as_ref()
            .is_some_and(|back| matches!(back.stands, Stands::Going | Stands::Leaving(_)))
    }

    /// What the chat goes on from, once the person had it go back. Whoever
    /// runs the engine does that, and nothing is sent here any more.
    #[must_use]
    pub fn leaving(&self) -> Option<&Leaving> {
        match &self.back.as_ref()?.stands {
            Stands::Leaving(leaving) => Some(leaving),
            _ => None,
        }
    }
}

/// How a turn ended, as the engine reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The model answered.
    Answered {
        /// The whole answer.
        text: String,
        /// Tokens sent to the model, cached or not.
        input_tokens: u64,
        /// How many of those a prompt cache served.
        cached_tokens: u64,
        /// Tokens the model wrote.
        output_tokens: u64,
        /// The engine's name for the turn.
        turn: String,
        /// Where the tokens of the provider that answered stand against
        /// the setup's cap on them, the turn included.
        cap: Option<TokenCap>,
        /// What the answer cost, and where the dollars stand against the
        /// setup's spend cap, the turn included.
        bill: Bill,
        /// Whether the answer speaks of a change to the project's memory
        /// that the turn did not make.
        unchanged: bool,
        /// The pictures the model was not shown, where there is something
        /// to say about them.
        unseen: Option<Unseen>,
    },
    /// The turn was stopped before it finished.
    Stopped,
    /// The turn failed.
    Failed {
        /// Why, in the engine's words.
        reason: String,
        /// What the person can do about it, where the engine can say.
        remedies: Arc<[Remedy]>,
    },
}

impl Outcome {
    /// The same outcome, saying where the provider that answered stands
    /// against its cap in tokens, and where the dollars stand against the
    /// setup's spend cap. Only a turn that answered has a receipt to say
    /// it on. What the answer cost stays as it was priced.
    #[must_use]
    pub fn against(self, standing: Option<TokenCap>, spend: Option<Dollars>) -> Self {
        match self {
            Self::Answered {
                text,
                input_tokens,
                cached_tokens,
                output_tokens,
                turn,
                cap: _,
                bill,
                unchanged,
                unseen,
            } => Self::Answered {
                text,
                input_tokens,
                cached_tokens,
                output_tokens,
                turn,
                cap: standing,
                bill: Bill::of(bill.cost, spend),
                unchanged,
                unseen,
            },
            other @ (Self::Stopped | Self::Failed { .. }) => other,
        }
    }

    /// The same outcome with this bill. A turn that did not answer has no
    /// receipt to put one on.
    #[cfg(test)]
    fn with(mut self, now: Bill) -> Self {
        if let Self::Answered { bill, .. } = &mut self {
            *bill = now;
        }
        self
    }

    /// Whether this is an answer from a service the setup gives no price
    /// for, which its receipt says.
    #[must_use]
    pub const fn says_no_price(&self) -> bool {
        matches!(
            self,
            Self::Answered {
                bill: Bill {
                    cost: Cost::NoPrice,
                    ..
                },
                ..
            }
        )
    }

    /// The same outcome with nothing said about a price that is missing.
    #[must_use]
    pub fn saying_no_more_of_it(mut self) -> Self {
        if let Self::Answered { bill, .. } = &mut self
            && bill.cost == Cost::NoPrice
        {
            bill.cost = Cost::NotShown;
        }
        self
    }
}

/// Something that happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The person sent a question, or a command of their own: a line that
    /// starts with `!`.
    Submitted {
        /// The row for the question, or for the command.
        question: EntryId,
        /// The row the answer will fill.
        answer: EntryId,
        /// What they wrote.
        text: String,
        /// When.
        at: Instant,
    },
    /// The person wants a message back that waits, to change or drop it.
    TakenBack {
        /// The message.
        id: EntryId,
    },
    /// The person sends the next message that waits, although the answer
    /// before it failed.
    NextSent {
        /// When.
        at: Instant,
    },
    /// Another model is about to take over: what waits stays until then.
    Paused,
    /// The chat is about to move to another engine: what waits stays, and
    /// nothing that was sent before this is missing from it.
    HandedOver,
    /// What waits may go again, once nothing runs.
    Resumed {
        /// When.
        at: Instant,
    },
    /// The model that was to answer what waits does not take over. What
    /// waits stays until the person sends it.
    Held,
    /// The person asked for another try at the last question.
    RetryRequested {
        /// The row for the question, should it be asked once more as a
        /// question of its own.
        question: EntryId,
        /// The row the answer will fill.
        answer: EntryId,
        /// When.
        at: Instant,
    },
    /// The person asked to stop the turn in flight, or their command.
    StopRequested,
    /// The command that runs printed something.
    CommandPrinted {
        /// The row it will be.
        id: EntryId,
        /// The lines it finished since the last time.
        lines: Vec<Line>,
        /// The line it is still writing, in the place of the one before.
        partial: Option<Line>,
    },
    /// The command is over, and the engine's history has what the model is
    /// told about it.
    CommandEnded {
        /// The row it will be.
        id: EntryId,
        /// How it ended.
        ending: shell::Ending,
        /// How many lines of its output the model is not given.
        left_out: usize,
        /// When it ended.
        at: Instant,
    },
    /// The engine sent a request to the model.
    RoundStarted,
    /// A piece of the answer arrived.
    Token {
        /// The row it belongs to.
        answer: EntryId,
        /// The piece.
        text: String,
    },
    /// The engine started a turn of its own for the question, and named it.
    /// Every tool call says which of the engine's turns it belongs to.
    EngineTurnStarted {
        /// The engine's name for the turn.
        turn: Arc<str>,
    },
    /// The model called a tool. Nothing has decided yet whether it may run.
    ToolStarted {
        /// The engine's turn the call belongs to.
        turn: Arc<str>,
        /// The engine's name for the call.
        call: Arc<str>,
        /// The tool.
        name: Arc<str>,
        /// The arguments the model gave.
        arguments: Arc<Value>,
    },
    /// A tool call ended: it ran, it failed, or it was refused.
    ToolFinished {
        /// The engine's turn the call belongs to.
        turn: Arc<str>,
        /// The engine's name for the call.
        call: Arc<str>,
        /// Whether the tool ran and returned a value.
        success: bool,
        /// One line on what came of it.
        summary: Arc<str>,
        /// Everything the tool returned, when the engine kept it.
        output: Option<Arc<Value>>,
        /// Why it did not run, when it was refused.
        refused: Option<Refused>,
    },
    /// The project's memory was looked at before the question went out.
    Remembered {
        /// The row the answer will fill.
        answer: EntryId,
        /// What came of it.
        checked: Checked,
    },
    /// The question of the turn is on its way with these pictures.
    Attached {
        /// The row the answer will fill.
        answer: EntryId,
        /// What went along and what did not.
        attached: Attached,
    },
    /// A message that waits was made ready to go into the turn.
    Prepared {
        /// The message.
        id: EntryId,
        /// The pictures that are to go along, and the ones that are not.
        attached: Attached,
    },
    /// The turn took these messages in: the model reads them with its next
    /// step. One that was told of before changes nothing.
    WentIn {
        /// The messages, by the engine's names for them.
        messages: Vec<MessageId>,
    },
    /// The engine's approval desk will not let a call run until someone
    /// says it may.
    Asked {
        /// The name this question goes by from now on.
        approval: ApprovalId,
        /// The engine's name for the call.
        call: Arc<str>,
        /// The tool.
        tool: Arc<str>,
        /// The arguments that will run.
        arguments: Arc<Value>,
        /// The remembered fact the call would correct or forget.
        fact: Option<Arc<InQuestion>>,
        /// When.
        at: Instant,
    },
    /// The person answered a question.
    Answered {
        /// The question they answered.
        approval: ApprovalId,
        /// What they said.
        answer: Answer,
        /// When.
        at: Instant,
    },
    /// The engine gave a call up while its question was open.
    LetGo {
        /// The question.
        approval: ApprovalId,
    },
    /// The engine's approval desk has ruled on a call.
    CallRuled {
        /// The engine's turn the call belongs to.
        turn: Arc<str>,
        /// The engine's name for the call.
        call: Arc<str>,
        /// Who or what settled it.
        by: DecidedBy,
    },
    /// The model proposed a change to one of its settings, and the engine
    /// has found nothing against asking.
    Proposed {
        /// The change.
        proposal: Proposal,
        /// When.
        at: Instant,
    },
    /// The person answered a proposal.
    Judged {
        /// The proposal they answered.
        id: ProposalId,
        /// What they said.
        verdict: Verdict,
        /// When.
        at: Instant,
    },
    /// The engine took a proposal back: the turn that made it was hung up.
    ProposalWithdrawn {
        /// The proposal.
        id: ProposalId,
    },
    /// The engine wants to know whether a proposal it still waits on is
    /// in front of the person.
    ProposalStillOpen {
        /// The proposal.
        id: ProposalId,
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
    /// The engine said where the setup's caps stand, and what
    /// was spent.
    Counted {
        /// Each capped provider, and where it stands.
        caps: Arc<Caps>,
        /// What was spent so far, where the engine can say.
        spend: Option<Dollars>,
    },
    /// A provider's price was set, changed or taken away.
    Priced {
        /// The providers whose answers cost money and that have none.
        unpriced: Arc<[String]>,
    },
    /// The engine wrote down what the turn that ends now sent the model.
    Sent {
        /// What it sent. `None` when that is not known.
        context: Option<Arc<ContextAt>>,
    },
    /// The engine compared how the turn that ends now was asked with the
    /// turn before it, and there is something to say.
    MadeWith {
        /// The answer row the turn fills.
        answer: EntryId,
        /// What there is to say.
        made_with: Arc<MadeWith>,
    },
    /// The person looks at what a turn sent the model.
    Look {
        /// The turn, or `None` for the last one.
        turn: Option<TurnId>,
    },
    /// The records of the chat were read.
    RecordsRead {
        /// The turn whose record was asked for, or `None` for the last.
        asked: Option<TurnId>,
        /// What the engine says of it, or why it does not answer. `None`
        /// while no turn is on record.
        answer: Result<Option<ContextAt>, Arc<str>>,
    },
    /// A turn's record was written, or was not, and there is something to
    /// say about it.
    OfTheRecords(News),
    /// The person wants to see what going back to before a message would
    /// do to the files.
    GoingBack {
        /// The message.
        at: EntryId,
    },
    /// The engine said what the turns of the chat changed, or why it can't.
    ChangesListed {
        /// The message the person looked at then.
        at: EntryId,
        /// What each turn changed, the oldest first.
        changes: Result<Vec<TurnChanges>, Arc<str>>,
    },
    /// The person picked: the files go back.
    PutBack {
        /// The files that go back although somebody else changed them.
        also: Vec<PathBuf>,
        /// Whether the chat goes back with them.
        and_the_chat: bool,
    },
    /// The person picked: the chat goes back, and the files stay.
    ChatTakenBack,
    /// The person wants the last going back undone.
    UndoRequested,
    /// The files are back, or why they are not. The engine's history has
    /// what the model is told about it.
    FilesPutBack {
        /// What came of it.
        result: Result<Done, NotDone>,
        /// When.
        at: Instant,
    },
    /// The person does not want to go back, or has read what came of it.
    BackClosed,
    /// The person picked what answers from the next message on. Only a
    /// provider the engine has gets here.
    Picked {
        /// The engine's name for the provider.
        provider: Arc<str>,
        /// The model it serves.
        model: Arc<str>,
    },
    /// The person picked how much the model reasons from the next message
    /// on.
    EffortPicked {
        /// How much. `None` is the model's own.
        effort: Effort,
    },
    /// The engine's approval setting says this from now on.
    Ruled {
        /// What it comes to in the window.
        changes: Changes,
    },
}

/// Something the outside world has to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Send the turns from here on to this provider of the engine.
    AnswerWith {
        /// The engine's name for it.
        provider: Arc<str>,
    },
    /// Send the turns from here on with this effort.
    Sample {
        /// How much reasoning to ask for. `None` asks for nothing, and
        /// the model decides.
        effort: Effort,
    },
    /// Send the question to the engine.
    StartTurn {
        /// The row the answer will fill, which also names the turn.
        answer: EntryId,
        /// The question.
        text: String,
        /// Whether this is another try at a question that has no answer
        /// yet.
        again: bool,
    },
    /// Stop the turn in flight.
    CancelTurn {
        /// The turn to stop.
        answer: EntryId,
    },
    /// Run a command the person sent, as them.
    RunCommand {
        /// The row it will be, which also names it.
        id: EntryId,
        /// The command.
        command: Arc<str>,
    },
    /// Say that something the person sent is with the model now. The
    /// start of a turn and of a command say it by themselves.
    PersonSpoke,
    /// Stop that command.
    StopCommand {
        /// The command to stop.
        id: EntryId,
    },
    /// Read the record of a turn, for [`Event::RecordsRead`].
    ReadRecord {
        /// The turn.
        turn: TurnId,
    },
    /// Have the engine say what the turns changed, for
    /// [`Event::ChangesListed`].
    ListChanges {
        /// The message it is asked for.
        at: EntryId,
    },
    /// Put files back and tell the model, for [`Event::FilesPutBack`].
    PutBack(Going),
    /// Start sending [`Event::Ticked`].
    StartClock,
    /// Stop sending [`Event::Ticked`].
    StopClock,
    /// Tell the engine's approval desk whether a call may run.
    Decide {
        /// The question this settles.
        approval: ApprovalId,
        /// What was decided.
        ruling: Ruling,
    },
    /// Tell the engine what came of a proposal.
    AnswerProposal {
        /// The proposal.
        id: ProposalId,
        /// What came of it.
        answer: ProposalAnswer,
    },
}

/// Whether a call may run, in the words the engine's approval desk takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ruling {
    /// It may.
    Yes,
    /// It may, and so may every later call of the tool in this chat.
    Always,
    /// It may not: the person said no, with these words or none.
    No(Option<Arc<str>>),
}

/// A call of the turn in flight.
#[derive(Clone, Debug)]
struct LiveTool {
    /// The engine's turn that announced the call. A call first heard of
    /// through its question has none yet.
    turn: Option<Arc<str>>,
    /// When the person was asked about it, while they are.
    asked: Option<Instant>,
    call: ToolCall,
}

impl LiveTool {
    /// The call as the window shows it at `now`.
    fn shown(&self, now: Instant) -> ToolCall {
        let mut call = self.call.clone();
        if let (Consent::Asking { waited, open, .. }, Some(asked)) = (&mut call.consent, self.asked)
        {
            *waited = now.saturating_duration_since(asked);
            *open = *waited >= OPENS_AFTER;
        }
        call
    }

    /// Takes the question about it down: nobody will answer it.
    fn unanswered(&mut self) {
        self.call.consent = Consent::Unanswered;
        self.asked = None;
    }

    /// The call as it stands when its turn ends.
    fn settled(self) -> ToolCall {
        self.call.settled()
    }
}

/// The turn in flight.
#[derive(Clone, Debug)]
struct Live {
    answer: EntryId,
    text: String,
    step: Step,
    started: Instant,
    now: Instant,
    /// The engine's own turn for this question, once it has said so.
    engine: Option<Arc<str>>,
    /// The model the question went to. A pick made while the turn runs
    /// is for the next one, so this is fixed when the turn starts.
    model: Arc<str>,
    tools: Vec<LiveTool>,
    /// What the person said meanwhile that has gone in.
    said: Vec<Said>,
    /// What each message that was made ready to go in takes along.
    prepared: Vec<(EntryId, Attached)>,
    /// What came of the look at the project's memory.
    checked: Option<Checked>,
    /// What its record says of how it was asked, once it is over.
    made_with: Option<Arc<MadeWith>>,
    /// The proposal in front of the person, and since when.
    proposal: Option<(Instant, Proposal)>,
}

impl Live {
    /// The call the engine knows as `call` that has not ended. A model
    /// server may give the same name to calls of different rounds, so only
    /// one that is still on its way is ever matched, newest first.
    fn running(&mut self, call: &str) -> Option<&mut LiveTool> {
        self.tools
            .iter_mut()
            .rev()
            .find(|tool| tool.call.call.as_ref() == call && tool.call.is_running())
    }

    /// The call a question is about.
    fn asking(&mut self, approval: &ApprovalId) -> Option<&mut LiveTool> {
        self.tools.iter_mut().find(|tool| {
            matches!(&tool.call.consent, Consent::Asking { approval: asked, .. } if asked == approval)
        })
    }

    /// What the turn is doing, as the window names it. A waiting question
    /// comes first: nothing else moves until it is answered.
    fn step(&self) -> Step {
        if self.step == Step::Stopping {
            Step::Stopping
        } else if self.proposal.is_some() || self.tools.iter().any(|tool| tool.call.is_asking()) {
            Step::Asking
        } else if self.tools.iter().any(|tool| tool.call.is_running()) {
            Step::Working
        } else {
            self.step
        }
    }

    /// The proposal as the window shows it.
    fn proposal(&self) -> Option<Proposal> {
        self.proposal.as_ref().map(|(asked, proposal)| Proposal {
            open: self.now.saturating_duration_since(*asked) >= OPENS_AFTER,
            ..proposal.clone()
        })
    }

    /// Takes every open question down, with what to send for a proposal:
    /// that nobody answered it. For a call there is nothing to say. The
    /// engine gives it up with its turn, and a no would be put down as the
    /// person's.
    fn withdraw_questions(&mut self) -> Vec<Effect> {
        for tool in &mut self.tools {
            if tool.call.is_asking() {
                tool.unanswered();
            }
        }
        self.proposal
            .take()
            .map(|(_, proposal)| withdrawn(proposal.id))
            .into_iter()
            .collect()
    }
}

/// Says that a proposal was not answered. It is not a no, so the model may
/// ask again.
const fn withdrawn(id: ProposalId) -> Effect {
    Effect::AnswerProposal {
        id,
        answer: ProposalAnswer::Withdrawn,
    }
}

/// What a turn leaves as its row, and the engine's name for the turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Finishing {
    /// The answer's row, as it stands once the turn has ended.
    pub row: Row,
    /// The engine's own name for the turn, once it has said so. A turn
    /// that answered has it in its receipt too. One that was stopped or
    /// failed has it only here.
    pub engine_turn: Option<Arc<str>>,
}

/// What a row says about memory when no answer claims anything.
const fn beside(checked: Option<Checked>) -> Beside {
    Beside {
        checked,
        unchanged: false,
    }
}

/// What had arrived of an answer when its turn ended.
struct Arrived {
    answer: EntryId,
    /// The text as it streamed.
    text: String,
    /// The calls, as they stand at the end of a turn.
    tools: Arc<[ToolCall]>,
    /// What the person said meanwhile.
    said: Arc<[Said]>,
    /// The look at the project's memory before the question.
    checked: Option<Checked>,
    /// What its record says of how it was asked.
    made_with: Option<Arc<MadeWith>>,
    /// Since the question was sent.
    elapsed: Duration,
    /// The model the question went to.
    model: Arc<str>,
    /// The engine's name for the turn, once it has said so.
    engine: Option<Arc<str>>,
}

impl Arrived {
    /// The row the turn leaves, having ended in `outcome`.
    fn ended(self, outcome: Outcome) -> Row {
        let Self {
            answer,
            text: streamed,
            tools,
            said,
            checked,
            made_with,
            elapsed,
            model,
            engine,
        } = self;
        let sources = Arc::new(sources(&tools));
        let named = match (&engine, &outcome) {
            (None, Outcome::Answered { turn, .. }) => Some(&**turn),
            (engine, _) => engine.as_deref(),
        };
        let named = named.and_then(|name| TurnId::parse(name).ok());
        match outcome {
            Outcome::Answered {
                text,
                input_tokens,
                cached_tokens,
                output_tokens,
                turn,
                cap,
                bill,
                unchanged,
                unseen,
            } => Row {
                id: answer,
                role: Role::Assistant,
                // Each tool says where in the streamed text it was called,
                // so an answer with tools keeps the text as it arrived.
                text: if tools.is_empty() || streamed.is_empty() {
                    Arc::from(text)
                } else {
                    Arc::from(streamed)
                },
                tools,
                sources,
                ending: Ending::Complete,
                receipt: Some(Receipt {
                    elapsed,
                    input_tokens,
                    cached_tokens,
                    output_tokens,
                    turn: Arc::from(turn),
                    model,
                    cap,
                    bill,
                }),
                ran: None,
                memory: Beside { checked, unchanged },
                attached: Attached::default(),
                unseen: unseen.map(Arc::new),
                made_with,
                said,
                turn: named,
            },
            Outcome::Stopped => Row {
                id: answer,
                role: Role::Assistant,
                text: Arc::from(streamed),
                tools,
                sources,
                ending: Ending::Stopped,
                receipt: None,
                ran: None,
                memory: beside(checked),
                attached: Attached::default(),
                unseen: None,
                made_with,
                said,
                turn: named,
            },
            Outcome::Failed {
                reason,
                remedies: _,
            } => Row {
                id: answer,
                role: Role::Assistant,
                text: Arc::from(streamed),
                tools,
                sources,
                ending: Ending::Failed(Arc::from(reason)),
                receipt: None,
                ran: None,
                memory: beside(checked),
                attached: Attached::default(),
                unseen: None,
                made_with,
                said,
                turn: named,
            },
        }
    }
}

/// The row a turn leaves when the window's last view of it is all there
/// is to go by: the conversation that held the turn has closed.
///
/// `live` is the turn as it was last shown, `outcome` how it ended and
/// `model` what the question went to. The time it took is the time the
/// view last showed.
#[must_use]
pub fn cut_off(live: &LiveView, outcome: Outcome, model: Arc<str>) -> Row {
    Arrived {
        answer: live.id.clone(),
        text: live.text.to_string(),
        tools: live.tools.iter().cloned().map(ToolCall::settled).collect(),
        said: Arc::clone(&live.said),
        checked: live.checked.clone(),
        made_with: None,
        elapsed: live.elapsed,
        model,
        engine: None,
    }
    .ended(outcome)
}

/// The person's own command that runs now.
#[derive(Clone, Debug)]
struct Running {
    id: EntryId,
    command: Arc<str>,
    output: Output,
    partial: Option<Arc<Line>>,
    started: Instant,
    now: Instant,
    stopping: bool,
}

impl Running {
    fn view(&self) -> RunningView {
        RunningView {
            id: self.id.clone(),
            command: Arc::clone(&self.command),
            output: self.output.clone(),
            partial: self.partial.clone(),
            elapsed: self.now.saturating_duration_since(self.started),
            stopping: self.stopping,
        }
    }

    /// The row it leaves. Whatever it was still writing is the last of its
    /// output.
    fn ended(self, ending: shell::Ending, left_out: usize, at: Instant) -> Row {
        let rest = self.partial.map(Arc::unwrap_or_clone);
        let ran = Ran {
            output: self.output.followed_by(rest),
            ending: Some(ending),
            left_out,
            took: Some(at.saturating_duration_since(self.started)),
        };
        Row::command(self.id, &self.command, ran)
    }
}

/// The conversation.
#[derive(Clone, Debug, Default)]
pub struct ChatState {
    settled: Arc<[Row]>,
    live: Option<Live>,
    /// The command that runs. One thing runs at a time, so never while a
    /// turn does.
    running: Option<Running>,
    /// What the person sent while something ran.
    queue: Queue,
    /// The tools the person answered "always" for. The engine's approval
    /// desk remembers them too and does not ask again. They are kept here
    /// for a chat that goes on in another engine, whose desk knows of none.
    always: Arc<BTreeSet<Arc<str>>>,
    /// The tools the person is asked about every time. "Always" is no
    /// answer for one of them.
    each_time: Arc<[Arc<str>]>,
    /// What answers the next message.
    answers: Answers,
    /// Where the setup's caps stand, as the engine last said.
    caps: Arc<Caps>,
    /// What was spent so far, as the engine last said.
    spend: Option<Dollars>,
    /// The providers whose answers cost money and that have no price.
    unpriced: Arc<[String]>,
    /// What the person can do about the last turn, where it failed.
    remedies: Arc<[Remedy]>,
    /// What happens to a call that can change something, for the window
    /// to say. The engine goes by its approval setting, which can change
    /// while it runs. `None` where the model has no tools.
    changes: Option<Changes>,
    /// What the turns sent the model, and which of them is looked at.
    look: Look,
    records: Option<News>,
    /// Going back to before a message.
    returning: Returning,
    /// Whether the chat is saved.
    saved: bool,
    /// Whether the setup's list of tools stands in for the question, so
    /// that a rule that stops refusing goes back to the list.
    by_list: bool,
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
            let answers = row.role == Role::Assistant;
            if !answers && settled.last().is_some_and(|last| last.role == Role::User) {
                settled.push(Row::unanswered());
            }
            match (row.role, settled.last_mut()) {
                // A turn that called tools has an answer in several pieces,
                // one for each round. They are one answer, a blank line
                // between two pieces whatever space each ends or begins
                // with.
                (Role::Assistant, Some(last)) if last.role == Role::Assistant => {
                    last.text = Arc::from(format!(
                        "{}\n\n{}",
                        last.text.trim_end(),
                        row.text.trim_start()
                    ));
                }
                _ => settled.push(row),
            }
        }
        if settled.last().is_some_and(|last| last.role == Role::User) {
            settled.push(Row::unanswered());
        }
        Self {
            settled: settled.into(),
            ..Self::default()
        }
    }

    /// What answers the next message.
    #[must_use]
    pub const fn answers(&self) -> &Answers {
        &self.answers
    }

    /// The finished rows.
    #[must_use]
    pub fn rows(&self) -> Arc<[Row]> {
        Arc::clone(&self.settled)
    }

    /// A conversation whose finished rows are these, as they were drawn: a
    /// chat that goes on behind a new engine keeps its receipts and its
    /// tool calls on screen.
    #[must_use]
    pub fn carried(settled: Arc<[Row]>) -> Self {
        Self {
            settled,
            ..Self::default()
        }
    }

    /// The same conversation, answered by this from the next message on.
    /// For the start: what the engine was started with needs no telling.
    #[must_use]
    pub fn answered_by(mut self, answers: Answers) -> Self {
        self.answers = answers;
        self
    }

    /// The same conversation, with these messages waiting. They go once
    /// they are let go, with [`Event::Resumed`].
    #[must_use]
    pub fn queueing(mut self, queue: Queue) -> Self {
        self.queue = queue;
        self
    }

    /// The same conversation, whose last turn sent this. `kept` is whether
    /// its turns leave a record.
    #[must_use]
    pub fn having_sent(mut self, context: Option<Arc<ContextAt>>, kept: bool) -> Self {
        self.look = Look::of(context, kept);
        self
    }

    /// The same conversation, in which the person is asked about every
    /// call of these tools.
    #[must_use]
    pub fn asking_each_time(mut self, tools: Arc<[Arc<str>]>) -> Self {
        self.each_time = tools;
        self
    }

    /// The same conversation, with where the setup's caps stand
    /// as the engine starts.
    #[must_use]
    pub fn counting(mut self, caps: Arc<Caps>) -> Self {
        self.caps = caps;
        self
    }

    /// The same conversation, with what was spent as the engine starts.
    #[must_use]
    pub const fn spending(mut self, spend: Option<Dollars>) -> Self {
        self.spend = spend;
        self
    }

    /// The same conversation, on an engine that has no price for these.
    #[must_use]
    pub fn missing_prices(mut self, unpriced: Arc<[String]>) -> Self {
        self.unpriced = unpriced;
        self
    }

    /// The same conversation, whose last turn failed in a way these steps
    /// may put right.
    #[must_use]
    pub fn put_right_by(mut self, remedies: Arc<[Remedy]>) -> Self {
        self.remedies = remedies;
        self
    }

    /// The same conversation, with this rule for a call that can change
    /// something. `None` where the model has no tools.
    #[must_use]
    pub const fn ruled(mut self, changes: Option<Changes>) -> Self {
        self.changes = changes;
        self
    }

    /// The same conversation, in a chat where the setup's list of tools
    /// stands in for the person's yes, if `by_list` says so.
    #[must_use]
    pub const fn listing(mut self, by_list: bool) -> Self {
        self.by_list = by_list;
        self
    }

    /// The same where copies are made of the files its turns change, if
    /// `kept` says so: those can go back. `told` is whether the model was
    /// told after the last question that some did.
    #[must_use]
    pub fn keeping_files(mut self, kept: bool, told: bool) -> Self {
        self.returning = Returning::of(kept, told);
        self
    }

    /// The same conversation, which is saved where `saved` says so. Only
    /// then can it go back to an earlier message.
    #[must_use]
    pub const fn being_saved(mut self, saved: bool) -> Self {
        self.saved = saved;
        self
    }

    /// The same conversation, in which the person answered "always" for
    /// these tools before.
    #[must_use]
    pub fn allowing(mut self, always: Arc<BTreeSet<Arc<str>>>) -> Self {
        self.always = always;
        self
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
            Event::TakenBack { id } => {
                self.queue.take_back(&id);
                Vec::new()
            }
            Event::NextSent { at } => {
                if self.is_busy() {
                    return Vec::new();
                }
                let next = self.queue.send_next();
                self.go(next, at)
            }
            Event::Paused => {
                self.queue.pause();
                Vec::new()
            }
            Event::HandedOver => {
                self.queue.hand_over();
                Vec::new()
            }
            Event::Resumed { at } => {
                self.queue.resume();
                self.go_on(at)
            }
            Event::Held => {
                self.queue.resume();
                // With nothing in it there is nothing to hold, and what is
                // sent next goes.
                if !self.queue.is_empty() {
                    self.queue.hold();
                }
                Vec::new()
            }
            Event::RetryRequested {
                question,
                answer,
                at,
            } => self.retried(question, answer, at),
            Event::StopRequested => self.stop_requested(),
            Event::CommandPrinted { id, lines, partial } => {
                if let Some(running) = self.running.as_mut().filter(|running| running.id == id) {
                    running.output = running.output.followed_by(lines);
                    running.partial = partial.map(Arc::new);
                }
                Vec::new()
            }
            Event::CommandEnded {
                id,
                ending,
                left_out,
                at,
            } => {
                let Some(running) = self.running.take_if(|running| running.id == id) else {
                    return Vec::new();
                };
                self.settle(running.ended(ending, left_out, at));
                let mut effects = vec![Effect::StopClock];
                effects.extend(self.go_on(at));
                effects
            }
            Event::RoundStarted => {
                self.round_started();
                Vec::new()
            }
            Event::Token { answer, text } => {
                self.token(&answer, &text);
                Vec::new()
            }
            Event::EngineTurnStarted { turn } => {
                self.engine_turn_started(turn);
                Vec::new()
            }
            Event::ToolStarted {
                turn,
                call,
                name,
                arguments,
            } => {
                self.tool_started(turn, call, name, arguments);
                Vec::new()
            }
            Event::ToolFinished {
                turn,
                call,
                success,
                summary,
                output,
                refused,
            } => {
                self.tool_finished(&turn, &call, success, summary, output, refused);
                Vec::new()
            }
            Event::Remembered { answer, checked } => {
                if let Some(live) = self.live.as_mut().filter(|live| live.answer == answer) {
                    live.checked = Some(checked);
                }
                Vec::new()
            }
            Event::Attached { answer, attached } => {
                if self.live.as_ref().is_some_and(|live| live.answer == answer) {
                    self.attach(attached);
                }
                Vec::new()
            }
            Event::Prepared { id, attached } => {
                if let Some(live) = self.live.as_mut() {
                    live.prepared.push((id, attached));
                }
                Vec::new()
            }
            Event::WentIn { messages } => self.went_in(&messages),
            Event::Asked {
                approval,
                call,
                tool,
                arguments,
                fact,
                at,
            } => {
                let asked = LiveTool {
                    turn: None,
                    asked: Some(at),
                    call: ToolCall {
                        call,
                        name: tool,
                        arguments,
                        at: 0,
                        consent: Consent::NotAsked,
                        progress: Progress::Running,
                        shortened: Shortened::default(),
                        fact,
                    },
                };
                self.asked(approval, asked, at)
            }
            Event::Answered {
                approval,
                answer,
                at,
            } => self.answered(&approval, answer, at),
            Event::LetGo { approval } => {
                let asked = self.live.as_mut().and_then(|live| live.asking(&approval));
                if let Some(tool) = asked {
                    tool.unanswered();
                }
                Vec::new()
            }
            Event::CallRuled { turn, call, by } => {
                self.call_ruled(&turn, &call, by);
                Vec::new()
            }
            Event::Proposed { proposal, at } => self.proposed(proposal, at),
            Event::Judged { id, verdict, at } => self.judged(&id, verdict, at),
            Event::ProposalWithdrawn { id } => {
                if let Some(live) = self.live.as_mut() {
                    live.proposal.take_if(|(_, open)| open.id == id);
                }
                Vec::new()
            }
            Event::ProposalStillOpen { id } => {
                let here = self
                    .live
                    .as_ref()
                    .and_then(|live| live.proposal.as_ref())
                    .is_some_and(|(_, open)| open.id == id);
                if here {
                    Vec::new()
                } else {
                    vec![withdrawn(id)]
                }
            }
            Event::Ticked { at } => {
                if let Some(live) = self.live.as_mut() {
                    live.now = live.now.max(at);
                }
                if let Some(running) = self.running.as_mut() {
                    running.now = running.now.max(at);
                }
                Vec::new()
            }
            Event::Finished {
                answer,
                outcome,
                at,
            } => self.finished(&answer, outcome, at),
            Event::Counted { caps, spend } => {
                self.caps = caps;
                self.spend = spend;
                Vec::new()
            }
            Event::Priced { unpriced } => {
                self.unpriced = unpriced;
                Vec::new()
            }
            Event::Sent { context } => {
                self.look.ended(context);
                Vec::new()
            }
            Event::MadeWith { answer, made_with } => {
                if let Some(live) = self.live.as_mut().filter(|live| live.answer == answer) {
                    live.made_with = Some(made_with);
                }
                Vec::new()
            }
            Event::Look { turn } => self
                .look
                .go_to(turn)
                .map(|turn| Effect::ReadRecord { turn })
                .into_iter()
                .collect(),
            Event::RecordsRead { asked, answer } => {
                self.look.read(asked.as_ref(), answer);
                Vec::new()
            }
            Event::OfTheRecords(news) => {
                self.records = Some(news);
                Vec::new()
            }
            Event::GoingBack { at } => {
                let looks = !self.is_busy() && self.returning.look_at(at.clone(), &self.settled);
                looks
                    .then_some(Effect::ListChanges { at })
                    .into_iter()
                    .collect()
            }
            Event::ChangesListed { at, changes } => {
                let reaches = self.changes.is_some();
                self.returning.listed(&at, changes, &self.settled, reaches);
                Vec::new()
            }
            Event::PutBack { also, and_the_chat } => {
                let and_the_chat = and_the_chat && self.saved;
                self.goes(|returning, rows| returning.pick(&also, and_the_chat, rows))
            }
            Event::ChatTakenBack => {
                if self.saved && !self.is_busy() {
                    self.returning.leave(&self.settled);
                }
                Vec::new()
            }
            Event::UndoRequested => self.goes(Returning::undo),
            Event::FilesPutBack { result, at } => {
                if self.returning.came(result, &self.settled) {
                    self.go_on(at)
                } else {
                    Vec::new()
                }
            }
            Event::BackClosed => {
                self.returning.close();
                Vec::new()
            }
            Event::Picked { provider, model } => {
                if self.answers.provider == provider {
                    return Vec::new();
                }
                self.answers.provider = Arc::clone(&provider);
                self.answers.model = model;
                vec![Effect::AnswerWith { provider }]
            }
            Event::EffortPicked { effort } => self.effort_picked(effort).into_iter().collect(),
            Event::Ruled { changes } => {
                let before = self.changes;
                self.changes = before.map(|_| changes.with_list(self.by_list));
                // A changed rule ends every "always", so that going back
                // to asking asks again. A question that is on screen
                // stays for the person: they can see it, and it was asked
                // while the window still asked.
                if self.changes != before {
                    self.always = Arc::default();
                }
                Vec::new()
            }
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
                tools: live.tools.iter().map(|tool| tool.shown(live.now)).collect(),
                said: live.said.as_slice().into(),
                proposal: live.proposal(),
                checked: live.checked.clone(),
                step: live.step(),
                elapsed: live.now.saturating_duration_since(live.started),
            }),
            running: self.running.as_ref().map(Running::view),
            queue: self.queue.clone(),
            answers: self.answers.clone(),
            caps: Arc::clone(&self.caps),
            spend: self.spend,
            unpriced: Arc::clone(&self.unpriced),
            remedies: Arc::clone(&self.remedies),
            changes: self.changes,
            context: self.look.last().cloned(),
            sent: self.look.shown(),
            records: self.records.clone(),
            goes_back: self.returning.is_kept(),
            saved: self.saved,
            back: self.returning.open().cloned(),
            told: self.returning.has_told(),
            always: Arc::clone(&self.always),
        }
    }

    /// Has files put back, as `pick` says. Not while something runs: a
    /// turn or a command may be changing the same files.
    fn goes(&mut self, pick: impl FnOnce(&mut Returning, &[Row]) -> Option<Going>) -> Vec<Effect> {
        if self.is_busy() {
            return Vec::new();
        }
        pick(&mut self.returning, &self.settled)
            .map(Effect::PutBack)
            .into_iter()
            .collect()
    }

    fn submitted(
        &mut self,
        question: EntryId,
        answer: EntryId,
        text: &str,
        at: Instant,
    ) -> Vec<Effect> {
        let text = text.trim();
        // Never an empty question or command. The window does not send
        // one either, but the decision is made here.
        if text.is_empty() || command_in(text) == Some("") {
            return Vec::new();
        }
        // One thing at a time: what is sent meanwhile waits its turn. So
        // does what is sent while another model is about to take over.
        if self.is_busy() || self.queue.is_paused() {
            // A question goes in at the model's next step. A command runs
            // by itself, so it waits for the end.
            let goes = match command_in(text) {
                Some(_) => Goes::AfterTheTurn,
                None => Goes::AtTheNextPause,
            };
            self.queue.push(Waiting::new(question, text).going(goes));
            return Vec::new();
        }
        self.send(question, answer, text, at)
    }

    /// Sends what the person wrote.
    ///
    /// This is the one place a command is looked for: what the person
    /// wrote just now, or while something else ran. Nothing that is read
    /// back from a chat gets here by itself.
    fn send(&mut self, question: EntryId, answer: EntryId, text: &str, at: Instant) -> Vec<Effect> {
        match command_in(text) {
            Some(command) => self.run(question, command, at),
            None => self.ask(question, answer, text, at),
        }
    }

    /// Sends the next message that waits, if nothing runs and it may go.
    fn go_on(&mut self, at: Instant) -> Vec<Effect> {
        if self.is_busy() {
            return Vec::new();
        }
        let next = self.queue.pop();
        self.go(next, at)
    }

    fn go(&mut self, next: Option<Waiting<EntryId>>, at: Instant) -> Vec<Effect> {
        next.map_or_else(Vec::new, |next| {
            self.send(next.id, EntryId::new(), &next.text, at)
        })
    }

    /// Whether something runs that has to end before the next thing starts.
    const fn is_busy(&self) -> bool {
        self.live.is_some() || self.running.is_some() || self.returning.is_going()
    }

    /// Runs the person's own command.
    fn run(&mut self, id: EntryId, command: &str, at: Instant) -> Vec<Effect> {
        let command: Arc<str> = Arc::from(command);
        self.remedies = Arc::default();
        self.returning.started();
        self.running = Some(Running {
            id: id.clone(),
            command: Arc::clone(&command),
            output: Output::default(),
            partial: None,
            started: at,
            now: at,
            stopping: false,
        });
        vec![Effect::RunCommand { id, command }, Effect::StartClock]
    }

    /// Puts a question to the model, whatever it begins with.
    fn ask(&mut self, question: EntryId, answer: EntryId, text: &str, at: Instant) -> Vec<Effect> {
        self.settle(Row {
            id: question,
            ..Row::complete(Role::User, text)
        });
        self.begin(answer, text.to_owned(), false, at)
    }

    /// The messages that may go into the running turn at the pause it is
    /// at, for the engine's turn that asks. Until the turn says that it
    /// took them they are on their way, and cannot be taken back.
    ///
    /// None once the person has stopped the turn: what they sent then
    /// waits for the next one.
    pub fn hand_in(&mut self, turn: &str) -> Vec<Waiting<EntryId>> {
        let takes = self.live.as_ref().is_some_and(|live| {
            live.step != Step::Stopping
                && live.engine.as_deref().is_none_or(|engine| engine == turn)
        });
        if takes {
            self.queue.hand_in()
        } else {
            Vec::new()
        }
    }

    /// Takes the messages the turn took in out of the queue and shows them
    /// at the place in the answer where they went in.
    fn went_in(&mut self, messages: &[MessageId]) -> Vec<Effect> {
        let went = take_out(&mut self.queue, messages);
        if went.is_empty() {
            return Vec::new();
        }
        if let Some(live) = self.live.as_mut() {
            let (at, after) = (live.text.len(), live.tools.len());
            for message in went {
                let attached = live
                    .prepared
                    .iter()
                    .rfind(|(id, _)| *id == message.id)
                    .map(|(_, attached)| attached.clone())
                    .unwrap_or_default();
                live.said.push(Said {
                    text: message.text,
                    id: message.id,
                    at,
                    after,
                    attached,
                });
            }
        }
        vec![Effect::PersonSpoke]
    }

    /// Says at the last question what went with it.
    fn attach(&mut self, attached: Attached) {
        let asked = self
            .settled
            .iter()
            .rposition(|row| row.role == Role::User)
            .filter(|at| self.settled[*at].attached != attached);
        let Some(asked) = asked else {
            return;
        };
        let mut rows = self.settled.to_vec();
        rows[asked].attached = attached;
        self.settled = rows.into();
    }

    /// Another try at the last question.
    ///
    /// A question that was answered is asked once more. One that was not
    /// stays where it is, and so does what the earlier try left: a file it
    /// wrote is written, whatever the next try does. Only the row that
    /// says no answer is on record makes way.
    fn retried(&mut self, question: EntryId, answer: EntryId, at: Instant) -> Vec<Effect> {
        // While the chat waits for another model, nothing goes to the one
        // that answers now.
        if self.is_busy() || self.queue.is_paused() {
            return Vec::new();
        }
        let Some((retry, asked)) = retry_of(&self.settled, self.returning.has_told()) else {
            return Vec::new();
        };
        let text = asked.text.to_string();
        match retry {
            Retry::AskAgain => self.ask(question, answer, &text, at),
            Retry::TryAgain => {
                let placeholder = self.settled.last().is_some_and(|last| {
                    last.ending == Ending::Unanswered
                        && last.text.is_empty()
                        && last.tools.is_empty()
                });
                if placeholder {
                    let keep = self.settled.len() - 1;
                    self.settled = self.settled.iter().take(keep).cloned().collect();
                }
                self.begin(answer, text, true, at)
            }
        }
    }

    /// Starts the turn that fills `answer`.
    fn begin(&mut self, answer: EntryId, text: String, again: bool, at: Instant) -> Vec<Effect> {
        self.remedies = Arc::default();
        self.records = None;
        self.returning.started();
        self.live = Some(Live {
            answer: answer.clone(),
            text: String::new(),
            step: Step::Sending,
            started: at,
            now: at,
            engine: None,
            model: self.answers.model.clone(),
            tools: Vec::new(),
            said: Vec::new(),
            prepared: Vec::new(),
            checked: None,
            made_with: None,
            proposal: None,
        });
        vec![
            Effect::StartTurn {
                answer,
                text,
                again,
            },
            Effect::StartClock,
        ]
    }

    fn stop_requested(&mut self) -> Vec<Effect> {
        if let Some(running) = self.running.as_mut() {
            if std::mem::replace(&mut running.stopping, true) {
                return Vec::new();
            }
            return vec![Effect::StopCommand {
                id: running.id.clone(),
            }];
        }
        match self.live.as_mut() {
            Some(live) if live.step != Step::Stopping => {
                live.step = Step::Stopping;
                // A call that waits for a yes ends with the turn.
                let mut effects = live.withdraw_questions();
                effects.push(Effect::CancelTurn {
                    answer: live.answer.clone(),
                });
                effects
            }
            _ => Vec::new(),
        }
    }

    /// The model has the conversation again: at the start of the turn, and
    /// after each round of tool calls.
    fn round_started(&mut self) {
        if let Some(live) = self.live.as_mut()
            && live.step != Step::Stopping
        {
            live.step = Step::Thinking;
        }
    }

    /// The newest turn the engine names is the one in flight. Calls that a
    /// turn before it announced are not part of this answer.
    fn engine_turn_started(&mut self, turn: Arc<str>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.tools
            .retain(|tool| tool.turn.as_ref().is_none_or(|other| *other == turn));
        live.engine = Some(turn);
    }

    fn tool_started(
        &mut self,
        turn: Arc<str>,
        call: Arc<str>,
        name: Arc<str>,
        arguments: Arc<Value>,
    ) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if live.engine.as_ref() != Some(&turn) {
            return;
        }
        // Its question may have arrived first, and then holds the arguments
        // that will run.
        if let Some(known) = live.running(&call) {
            known.turn = Some(turn);
            return;
        }
        live.tools.push(LiveTool {
            turn: Some(turn),
            asked: None,
            call: ToolCall {
                call,
                name,
                arguments,
                at: live.text.len(),
                consent: Consent::NotAsked,
                progress: Progress::Running,
                shortened: Shortened::default(),
                fact: None,
            },
        });
    }

    fn tool_finished(
        &mut self,
        turn: &Arc<str>,
        call: &str,
        success: bool,
        summary: Arc<str>,
        output: Option<Arc<Value>>,
        refused: Option<Refused>,
    ) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if live.engine.as_ref() != Some(turn) {
            return;
        }
        let Some(tool) = live.running(call) else {
            return;
        };
        tool.call.progress = Progress::Finished {
            success,
            summary,
            output,
        };
        // A call that ended while its question was still up was settled
        // without the person. The question comes down.
        if tool.call.is_asking() {
            tool.unanswered();
            return;
        }
        // A no of theirs is what refused it, also where the engine did not
        // ask twice about the same call.
        match refused {
            Some(Refused::Declined { words }) => {
                let words = words.map(Arc::from);
                tool.call.consent = Consent::Declined { words };
            }
            Some(Refused::DeclinedAlready) => tool.call.consent = Consent::DeclinedAlready,
            _ => {}
        }
    }

    /// The engine's approval desk has ruled on a call. What the person
    /// answered here is known already, so this is news only of a call
    /// nobody was asked about: an "always" from before let it run, or
    /// there was nobody to ask.
    fn call_ruled(&mut self, turn: &Arc<str>, call: &str, by: DecidedBy) {
        let consent = match by {
            DecidedBy::PersonAlways => Consent::AlwaysAllowed,
            DecidedBy::Unanswered => Consent::Unanswered,
            _ => return,
        };
        let known = self
            .live
            .as_mut()
            .filter(|live| live.engine.as_ref() == Some(turn))
            .and_then(|live| live.running(call));
        if let Some(tool) = known
            && tool.call.consent == Consent::NotAsked
        {
            // The desk outlives a session that is started again, which
            // learns here what the person told the one before it.
            if consent == Consent::AlwaysAllowed {
                Arc::make_mut(&mut self.always).insert(Arc::clone(&tool.call.name));
            }
            tool.call.consent = consent;
        }
    }

    /// The engine asks about a call. `question` is the call as it will run.
    fn asked(&mut self, approval: ApprovalId, question: LiveTool, at: Instant) -> Vec<Effect> {
        let tool = question.call.name.clone();
        // No turn to ask in, or one that is being stopped: nobody is asked
        // and nothing runs.
        let Some(live) = self
            .live
            .as_mut()
            .filter(|live| live.step != Step::Stopping)
        else {
            return vec![Effect::Decide {
                approval,
                ruling: Ruling::No(None),
            }];
        };
        let each_time = self.each_time.contains(&tool);
        // The desk does not ask about a tool it was told "always" for. This
        // chat was told in another engine, and now its desk is told too. An
        // "always" from before the tool was asked about every time does not
        // count.
        let always = !each_time && self.always.contains(&tool);
        let consent = if always {
            Consent::AlwaysAllowed
        } else {
            Consent::Asking {
                approval: approval.clone(),
                waited: Duration::ZERO,
                open: false,
                each_time,
            }
        };
        let asked = (!always).then_some(at);
        let at_text = live.text.len();
        match live.running(&question.call.call) {
            Some(known) => {
                // The question says what will run. The row shows that, name
                // and arguments both, whatever was announced before it.
                known.call.name = tool.clone();
                known.call.arguments = question.call.arguments;
                known.call.fact = question.call.fact;
                known.call.consent = consent;
                known.asked = asked;
            }
            None => live.tools.push(LiveTool {
                asked,
                call: ToolCall {
                    at: at_text,
                    consent,
                    ..question.call
                },
                ..question
            }),
        }
        // Time moves with the question, so it is never shown as older than
        // it is.
        live.now = live.now.max(at);
        if always {
            vec![Effect::Decide {
                approval,
                ruling: Ruling::Always,
            }]
        } else {
            Vec::new()
        }
    }

    fn answered(&mut self, approval: &ApprovalId, answer: Answer, at: Instant) -> Vec<Effect> {
        let Some(live) = self.live.as_mut() else {
            return Vec::new();
        };
        // An answer to a question that is no longer up answers nothing.
        let Some(tool) = live.asking(approval) else {
            return Vec::new();
        };
        let too_soon = tool
            .asked
            .is_none_or(|asked| at.saturating_duration_since(asked) < OPENS_AFTER);
        if too_soon {
            return Vec::new();
        }
        let name = tool.call.name.clone();
        // The window offers no "always" for a question that is put every
        // time. One that arrives anyway is a yes to this call alone.
        let answer = match (answer, &tool.call.consent) {
            (
                Answer::Always,
                Consent::Asking {
                    each_time: true, ..
                },
            ) => Answer::Yes,
            (answer, _) => answer,
        };
        let (consent, ruling) = match &answer {
            Answer::Yes => (Consent::Allowed, Ruling::Yes),
            Answer::Always => (Consent::AlwaysAllowed, Ruling::Always),
            Answer::No => (Consent::Declined { words: None }, Ruling::No(None)),
            Answer::NoSaying(words) => (
                Consent::Declined {
                    words: Some(Arc::clone(words)),
                },
                Ruling::No(Some(Arc::clone(words))),
            ),
        };
        tool.call.consent = consent;
        tool.asked = None;
        let mut effects = vec![Effect::Decide {
            approval: approval.clone(),
            ruling,
        }];
        if answer == Answer::Always {
            // The other calls of this tool that wait are answered too.
            for other in &mut live.tools {
                let Consent::Asking { approval, .. } = &other.call.consent else {
                    continue;
                };
                if other.call.name != name {
                    continue;
                }
                effects.push(Effect::Decide {
                    approval: approval.clone(),
                    ruling: Ruling::Always,
                });
                other.call.consent = Consent::AlwaysAllowed;
                other.asked = None;
            }
            Arc::make_mut(&mut self.always).insert(name);
        }
        effects
    }

    /// Has the turns from here on ask for `effort`, unless they do.
    fn effort_picked(&mut self, effort: Effort) -> Option<Effect> {
        if self.answers.effort == effort {
            return None;
        }
        self.answers.effort = effort;
        Some(Effect::Sample { effort })
    }

    fn proposed(&mut self, proposal: Proposal, at: Instant) -> Vec<Effect> {
        // No turn to ask in, or one that is being stopped: the person is
        // not asked, and nothing changes.
        let Some(live) = self
            .live
            .as_mut()
            .filter(|live| live.step != Step::Stopping)
        else {
            return vec![withdrawn(proposal.id)];
        };
        live.now = live.now.max(at);
        // The engine has one open at a time. If another is still here,
        // the engine has let go of it.
        live.proposal
            .replace((at, proposal))
            .map(|(_, before)| withdrawn(before.id))
            .into_iter()
            .collect()
    }

    fn judged(&mut self, id: &ProposalId, verdict: Verdict, at: Instant) -> Vec<Effect> {
        // An answer reaches only the proposal it names, and only once that
        // has been on screen long enough to be read.
        let answered = self.live.as_mut().and_then(|live| {
            live.proposal.take_if(|(asked, open)| {
                open.id == *id && at.saturating_duration_since(*asked) >= OPENS_AFTER
            })
        });
        let Some((_, proposal)) = answered else {
            return Vec::new();
        };
        let answer = Effect::AnswerProposal {
            id: proposal.id.clone(),
            answer: proposal.answer(verdict),
        };
        // The chat's own pick changes before the engine is told that it
        // has.
        let picked = match (verdict, proposal.about) {
            (Verdict::ForNow | Verdict::Save, About::Effort(effort)) => {
                self.effort_picked(Some(effort))
            }
            (Verdict::No, _) | (_, About::Temperature) => None,
        };
        picked.into_iter().chain([answer]).collect()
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
        // A call is announced on a shorter path than the words before it
        // travel, so its last words can arrive after it. The model writes
        // nothing while it waits for its tools, so words that arrive while a
        // call is still running were written before it, and the call moves
        // behind them.
        let end = live.text.len();
        for tool in &mut live.tools {
            if tool.call.is_running() {
                tool.call.at = end;
            }
        }
    }

    fn finished(&mut self, answer: &EntryId, outcome: Outcome, at: Instant) -> Vec<Effect> {
        let Some(mut live) = self.live.take_if(|live| &live.answer == answer) else {
            return Vec::new();
        };
        let elapsed = at.saturating_duration_since(live.started);
        let failed = matches!(outcome, Outcome::Failed { .. });
        self.remedies = match &outcome {
            Outcome::Failed { remedies, .. } => Arc::clone(remedies),
            Outcome::Answered { .. } | Outcome::Stopped => Arc::default(),
        };
        let outcome = self.once(outcome);
        // Whatever still waits for an answer will never get one.
        let mut effects = live.withdraw_questions();
        effects.push(Effect::StopClock);
        let tools: Arc<[ToolCall]> = live.tools.into_iter().map(LiveTool::settled).collect();
        let arrived = Arrived {
            answer: live.answer,
            text: live.text,
            tools,
            said: live.said.into(),
            checked: live.checked,
            made_with: live.made_with,
            elapsed,
            model: live.model,
            engine: live.engine,
        };
        self.settle(arrived.ended(outcome));
        self.queue.answered(failed);
        effects.extend(self.go_on(at));
        effects
    }

    /// That the setup has no price for the service that answers is said
    /// once in a chat, on the first answer it holds for. Every later
    /// answer would say the same.
    fn once(&self, outcome: Outcome) -> Outcome {
        let said = self.settled.iter().any(|row| {
            row.receipt
                .as_ref()
                .is_some_and(|receipt| receipt.bill.cost == Cost::NoPrice)
        });
        if said && outcome.says_no_price() {
            outcome.saying_no_more_of_it()
        } else {
            outcome
        }
    }

    /// The row a turn in flight would leave if it ended now in `outcome`,
    /// and the engine's name for the turn if the engine has given one.
    ///
    /// Nothing changes: the turn still runs afterwards. This is for
    /// whoever saves the turn, which happens before the conversation
    /// hears that it ended. The row is made the way the turn's real end
    /// makes it, so what is saved is what the window will show.
    ///
    /// `None` when no turn is filling `answer`.
    #[must_use]
    pub fn ending_in(&self, answer: &EntryId, outcome: Outcome, at: Instant) -> Option<Finishing> {
        let live = self.live.as_ref().filter(|live| &live.answer == answer)?;
        let engine_turn = live.engine.clone();
        let mut after = Self {
            settled: Arc::default(),
            live: Some(live.clone()),
            running: None,
            queue: Queue::default(),
            always: Arc::default(),
            each_time: Arc::clone(&self.each_time),
            answers: self.answers.clone(),
            caps: Arc::clone(&self.caps),
            spend: self.spend,
            unpriced: Arc::clone(&self.unpriced),
            remedies: Arc::default(),
            changes: self.changes,
            look: Look::default(),
            records: None,
            returning: Returning::default(),
            saved: self.saved,
            by_list: self.by_list,
        };
        // What the end would ask of the session is not carried out. The
        // copy has none of the rows before, so what they have already
        // said is settled here.
        drop(after.finished(answer, self.once(outcome), at));
        let row = after.settled.last().cloned()?;
        Some(Finishing { row, engine_turn })
    }

    fn settle(&mut self, row: Row) {
        self.settled = self.settled.iter().cloned().chain([row]).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::super::back::{Did, PutFile};
    use acton_ai::config::KeepSetting;
    use acton_ai::llm::ReasoningEffort;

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
            cached_tokens: 5,
            output_tokens: 34,
            turn: "turn_1".to_owned(),
            cap: None,
            bill: Bill::default(),
            unchanged: false,
            unseen: None,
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
                    again: false,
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

    fn retry(state: &mut ChatState, at: Instant) -> (EntryId, Vec<Effect>) {
        let answer = EntryId::new();
        let effects = state.apply(Event::RetryRequested {
            question: EntryId::new(),
            answer: answer.clone(),
            at,
        });
        (answer, effects)
    }

    fn finish(state: &mut ChatState, answer: &EntryId, outcome: Outcome) {
        state.apply(Event::Finished {
            answer: answer.clone(),
            outcome,
            at: Instant::now(),
        });
    }

    fn drawn(state: &ChatState) -> Vec<(Role, String, Ending)> {
        state
            .rows()
            .iter()
            .map(|row| (row.role, row.text.to_string(), row.ending.clone()))
            .collect()
    }

    /// The row a command will be, once it was sent.
    fn command_of(state: &ChatState) -> EntryId {
        state.view().running.expect("a command runs").id
    }

    fn command_ended(state: &mut ChatState, ending: shell::Ending, at: Instant) -> Vec<Effect> {
        let id = command_of(state);
        state.apply(Event::CommandEnded {
            id,
            ending,
            left_out: 0,
            at,
        })
    }

    #[test]
    fn a_line_behind_the_mark_runs_and_asks_the_model_nothing() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (_, effects) = submit(&mut state, " !git status ", at);
        let id = command_of(&state);
        let command = Arc::from("git status");
        assert_eq!(
            effects,
            [
                Effect::RunCommand {
                    id: id.clone(),
                    command
                },
                Effect::StartClock
            ]
        );
        assert_eq!(state.view().live, None);
        assert!(state.rows().is_empty());

        state.apply(Event::CommandPrinted {
            id: id.clone(),
            lines: vec![Line::plain("clean")],
            partial: Some(Line::plain("half")),
        });
        state.apply(Event::Ticked {
            at: at + Duration::from_secs(2),
        });
        let shown = state.view().running.expect("it still runs");
        assert_eq!(shown.output.text(), "clean");
        assert_eq!(shown.partial.expect("a line").text, "half");
        assert_eq!(shown.elapsed, Duration::from_secs(2));

        let effects = command_ended(
            &mut state,
            shell::Ending::Exited(Some(0)),
            at + Duration::from_secs(3),
        );
        assert_eq!(effects, [Effect::StopClock]);
        assert_eq!(state.view().running, None);
        let [row] = &*state.rows() else {
            panic!("one row");
        };
        assert_eq!((row.role, &*row.text), (Role::Command, "git status"));
        let ran = row.ran.as_ref().expect("what came of it");
        assert_eq!(ran.output.text(), "clean\nhalf");
        assert_eq!(ran.took, Some(Duration::from_secs(3)));
        // Nothing was asked, so there is nothing to ask again.
        assert_eq!(state.view().retry(), None);
    }

    #[test]
    fn a_mark_with_nothing_behind_it_does_nothing() {
        let mut state = ChatState::new();
        for text in ["!", " ! ", "!\n"] {
            assert_eq!(submit(&mut state, text, Instant::now()).1, []);
        }
        assert_eq!(state.view(), ChatState::new().view());
    }

    #[test]
    fn one_thing_runs_at_a_time() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (answer, _) = submit(&mut state, "one", at);
        assert_eq!(submit(&mut state, "!ls", at).1, []);
        assert_eq!(submit(&mut state, "two", at).1, []);
        finish(&mut state, &answer, answered("first"));

        // The command that waited runs now, and the question behind it
        // goes on waiting.
        assert!(state.view().running.is_some());
        assert_eq!(state.view().retry(), None);
        assert_eq!(retry(&mut state, at).1, []);
        assert_eq!(waiting(&state), ["two"]);
        let effects = command_ended(&mut state, shell::Ending::Exited(Some(0)), at);
        assert_eq!(effects.first(), Some(&Effect::StopClock));
        assert!(matches!(effects.get(1), Some(Effect::StartTurn { text, .. }) if text == "two"));
        assert_eq!(waiting(&state), Vec::<String>::new());
    }

    /// A chat of one answered question, in the middle of a going back.
    fn returning(stands: Stands) -> ChatState {
        let mut state = ChatState::new().keeping_files(true, false);
        let (answer, _) = submit(&mut state, "one", Instant::now());
        finish(&mut state, &answer, answered("first"));
        let at = state.rows()[0].id.clone();
        state.returning = Returning::standing(at, stands);
        state
    }

    fn put_back(files: Vec<PutFile>) -> Done {
        Done {
            did: Did::PutBack,
            undo: (!files.is_empty()).then(TurnId::new),
            files,
            left: Vec::new(),
        }
    }

    fn a_file() -> Vec<PutFile> {
        vec![PutFile {
            path: PathBuf::from("/work/notes.txt"),
            there: true,
        }]
    }

    #[test]
    fn looking_at_what_would_go_back_does_nothing_to_the_files() {
        let mut state = ChatState::new().keeping_files(true, false);
        let (answer, _) = submit(&mut state, "one", Instant::now());
        // Nobody goes back while the model may be changing files.
        assert_eq!(state.view().settled.len(), 1);
        let at = state.rows()[0].id.clone();
        assert_eq!(state.apply(Event::GoingBack { at: at.clone() }), []);
        finish(&mut state, &answer, answered("first"));

        let looks = state.apply(Event::GoingBack { at: at.clone() });
        assert_eq!(looks, [Effect::ListChanges { at }]);
        // Before the list is there, there is nothing to pick from.
        assert_eq!(
            state.apply(Event::PutBack {
                also: Vec::new(),
                and_the_chat: true,
            }),
            []
        );
        assert_eq!(state.apply(Event::ChatTakenBack), []);
        assert_eq!(state.apply(Event::UndoRequested), []);
        assert!(!state.view().is_putting_back());
        state.apply(Event::BackClosed);
        assert_eq!(state.view().back, None);
    }

    #[test]
    fn what_is_sent_while_files_go_back_waits_until_they_are() {
        let at = Instant::now();
        let mut state = returning(Stands::Going);
        assert!(state.view().is_putting_back());
        assert_eq!(state.view().retry(), None);
        assert_eq!(submit(&mut state, "two", at).1, []);
        assert_eq!(retry(&mut state, at).1, []);
        // Putting the card away does not stop it.
        state.apply(Event::BackClosed);
        assert_eq!(waiting(&state), ["two"]);

        let effects = state.apply(Event::FilesPutBack {
            result: Ok(put_back(a_file())),
            at,
        });
        assert!(matches!(effects.first(), Some(Effect::StartTurn { text, .. }) if text == "two"));
        assert_eq!(waiting(&state), Vec::<String>::new());
        // What the card showed was before this turn.
        assert_eq!(state.view().back, None);
    }

    #[test]
    fn a_question_after_files_went_back_is_asked_anew() {
        let at = Instant::now();
        let mut state = returning(Stands::Going);
        // The answer was stopped, so it would be tried again.
        state.settled = state
            .settled
            .iter()
            .cloned()
            .map(|mut row| {
                if row.role == Role::Assistant {
                    row.ending = Ending::Stopped;
                }
                row
            })
            .collect();
        state.returning = Returning::standing(state.rows()[0].id.clone(), Stands::Going);
        state.apply(Event::FilesPutBack {
            result: Ok(put_back(Vec::new())),
            at,
        });
        assert_eq!(state.view().retry(), Some(Retry::TryAgain));

        state.returning = Returning::standing(state.rows()[0].id.clone(), Stands::Going);
        state.apply(Event::FilesPutBack {
            result: Ok(put_back(a_file())),
            at,
        });
        // The model was told something since.
        assert_eq!(state.view().retry(), Some(Retry::AskAgain));
        retry(&mut state, at);
        assert!(!state.view().told);
    }

    #[test]
    fn a_going_back_can_be_undone_once_it_is_done() {
        let done = put_back(a_file());
        let name = done.undo.clone().expect("it can be undone");
        let mut state = returning(Stands::Done(done));
        let effects = state.apply(Event::UndoRequested);
        let [Effect::PutBack(going)] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        assert_eq!((going.did, &going.before), (Did::Undid, &name));
        assert!(state.view().is_putting_back());
        // Once is enough.
        assert_eq!(state.apply(Event::UndoRequested), []);

        // One that put nothing back leaves nothing to undo.
        let mut state = returning(Stands::Done(put_back(Vec::new())));
        assert_eq!(state.apply(Event::UndoRequested), []);
    }

    #[test]
    fn a_chat_that_goes_back_sends_nothing_any_more() {
        let at = Instant::now();
        let mut state = ChatState::new();
        let (answer, _) = submit(&mut state, "one", at);
        finish(&mut state, &answer, answered("first"));
        let row = state.rows()[0].id.clone();
        state.apply(Event::GoingBack { at: row.clone() });
        state.apply(Event::ChangesListed {
            at: row,
            changes: Ok(Vec::new()),
        });
        // A chat that is not saved has nowhere to go back to.
        assert_eq!(state.apply(Event::ChatTakenBack), []);
        assert_eq!(state.view().leaving(), None);

        state = state.being_saved(true);
        assert_eq!(state.apply(Event::ChatTakenBack), []);

        let view = state.view();
        let leaving = view.leaving().expect("it goes back");
        assert_eq!((leaving.before, leaving.of), (0, 1));
        assert!(view.is_putting_back());
        // What is sent now belongs to the chat as it will be.
        assert_eq!(submit(&mut state, "two", at).1, []);
        assert_eq!(state.apply(Event::Resumed { at }), []);
        assert_eq!(waiting(&state), ["two"]);
        state.apply(Event::BackClosed);
        assert!(state.view().leaving().is_some());
    }

    #[test]
    fn a_going_back_that_fails_says_why_and_lets_the_chat_go_on() {
        let mut state = returning(Stands::Going);
        let why: Arc<str> = Arc::from("the disk is gone");
        let result = Err(NotDone::NotTried(Arc::clone(&why)));
        state.apply(Event::FilesPutBack {
            result,
            at: Instant::now(),
        });
        let back = state.view().back.expect("the card says why");
        assert_eq!(back.stands, Stands::Failed(why));
        assert!(!state.view().told);
        assert!(!submit(&mut state, "two", Instant::now()).1.is_empty());
    }

    #[test]
    fn a_going_back_nobody_heard_the_end_of_is_not_a_failed_one() {
        let at = Instant::now();
        let mut state = returning(Stands::Going);
        state.apply(Event::FilesPutBack {
            result: Err(NotDone::Unknown),
            at,
        });
        let back = state.view().back.expect("the card says so");
        assert_eq!(back.stands, Stands::Unknown);
        // The model was told that files may differ.
        assert!(state.view().told);
        // Nothing is known that could be undone, but the person can look.
        assert_eq!(state.apply(Event::UndoRequested), []);
        let looks = state.apply(Event::GoingBack {
            at: back.at.clone(),
        });
        assert_eq!(looks, [Effect::ListChanges { at: back.at }]);
    }

    fn waiting(state: &ChatState) -> Vec<String> {
        let queue = state.view().queue;
        queue
            .waiting()
            .iter()
            .map(|message| message.text.to_string())
            .collect()
    }

    fn live(state: &ChatState) -> EntryId {
        state.view().live.expect("a turn runs").id
    }

    fn failed() -> Outcome {
        Outcome::Failed {
            reason: "refused".to_owned(),
            remedies: Arc::default(),
        }
    }

    #[test]
    fn a_failed_answer_holds_what_waits_until_one_works() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (answer, _) = submit(&mut state, "one", at);
        submit(&mut state, "two", at);
        submit(&mut state, "three", at);
        finish(&mut state, &answer, failed());

        assert!(state.view().live.is_none());
        assert!(state.view().queue.is_held());
        assert_eq!(waiting(&state), ["two", "three"]);

        // Something new goes at once, before what waits.
        submit(&mut state, "!ls", at);
        command_ended(&mut state, shell::Ending::Exited(Some(0)), at);
        assert_eq!(waiting(&state), ["two", "three"]);
        let (answer, _) = submit(&mut state, "instead", at);
        assert_eq!(live(&state), answer);
        finish(&mut state, &answer, answered("yes"));

        // That one worked, so the next goes.
        assert_eq!(waiting(&state), ["three"]);
        assert!(state.view().live.is_some());
    }

    #[test]
    fn the_person_sends_the_next_one_that_was_held() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (answer, _) = submit(&mut state, "one", at);
        submit(&mut state, "two", at);
        submit(&mut state, "three", at);
        // Not while something runs.
        assert_eq!(state.apply(Event::NextSent { at }), []);
        finish(&mut state, &answer, failed());

        let effects = state.apply(Event::NextSent { at });
        assert!(matches!(effects.first(), Some(Effect::StartTurn { text, .. }) if text == "two"));
        let answer = live(&state);
        finish(&mut state, &answer, answered("yes"));
        assert_eq!(waiting(&state), Vec::<String>::new());
        assert!(state.view().live.is_some());
    }

    #[test]
    fn stopping_an_answer_sends_the_next_message() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (answer, _) = submit(&mut state, "one", at);
        submit(&mut state, "two", at);
        state.apply(Event::StopRequested);
        finish(&mut state, &answer, Outcome::Stopped);

        assert!(state.view().live.is_some());
        assert_eq!(waiting(&state), Vec::<String>::new());
    }

    #[test]
    fn what_waits_goes_to_the_model_that_takes_over() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (answer, _) = submit(&mut state, "one", at);
        submit(&mut state, "two", at);
        state.apply(Event::Paused);
        finish(&mut state, &answer, answered("yes"));
        assert!(state.view().live.is_none());

        // What is sent before the other model is there waits behind it.
        submit(&mut state, "three", at);
        state.apply(Event::HandedOver);
        let view = state.view();
        assert!(view.queue.is_handed_over());
        assert_eq!(waiting(&state), ["two", "three"]);

        let mut next = ChatState::new().queueing(view.queue.carried());
        assert_eq!(next.apply(Event::NextSent { at }), []);
        let effects = next.apply(Event::Resumed { at });
        assert!(matches!(effects.first(), Some(Effect::StartTurn { text, .. }) if text == "two"));
        assert_eq!(waiting(&next), ["three"]);
    }

    #[test]
    fn nothing_is_put_again_to_a_model_that_answers_in_place_of_another() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (answer, _) = submit(&mut state, "one", at);
        finish(&mut state, &answer, failed());
        assert!(state.view().retry().is_some());

        state.apply(Event::Paused);
        assert_eq!(state.view().retry(), None);
        assert_eq!(retry(&mut state, at).1, []);
        assert!(state.view().live.is_none());

        state.apply(Event::Resumed { at });
        assert!(state.view().retry().is_some());
        assert!(!retry(&mut state, at).1.is_empty());
    }

    #[test]
    fn a_model_that_is_missing_holds_only_what_was_meant_for_it() {
        let mut state = ChatState::new();
        let at = Instant::now();
        state.apply(Event::Paused);
        // Nothing was sent meanwhile, so there is nothing to ask about.
        state.apply(Event::Held);
        assert!(!state.view().queue.is_held());

        let (answer, _) = submit(&mut state, "one", at);
        finish(&mut state, &answer, answered("yes"));
        state.apply(Event::Paused);
        submit(&mut state, "for the other", at);
        assert!(state.view().live.is_none());
        state.apply(Event::Held);
        assert!(state.view().queue.is_held());
        assert_eq!(waiting(&state), ["for the other"]);
    }

    #[test]
    fn a_model_that_does_not_take_over_leaves_the_sending_to_the_person() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (answer, _) = submit(&mut state, "one", at);
        submit(&mut state, "two", at);
        state.apply(Event::Paused);
        finish(&mut state, &answer, answered("yes"));
        state.apply(Event::Held);

        assert_eq!(state.apply(Event::Resumed { at }), []);
        assert_eq!(state.apply(Event::NextSent { at }).len(), 2);
    }

    #[test]
    fn nothing_empty_waits() {
        let mut state = ChatState::new();
        submit(&mut state, "one", Instant::now());
        submit(&mut state, "  ", Instant::now());
        submit(&mut state, "!  ", Instant::now());

        assert!(state.view().queue.is_empty());
    }

    #[test]
    fn a_command_is_stopped_once() {
        let mut state = ChatState::new();
        submit(&mut state, "!sleep 100", Instant::now());
        let id = command_of(&state);
        assert_eq!(
            state.apply(Event::StopRequested),
            [Effect::StopCommand { id }]
        );
        assert_eq!(state.apply(Event::StopRequested), []);
        assert!(state.view().running.expect("it still runs").stopping);
        command_ended(&mut state, shell::Ending::Stopped, Instant::now());
        assert_eq!(state.apply(Event::StopRequested), []);
    }

    #[test]
    fn what_another_command_says_is_not_this_ones() {
        let mut state = ChatState::new();
        submit(&mut state, "!ls", Instant::now());
        let before = state.view();
        assert_eq!(
            state.apply(Event::CommandEnded {
                id: EntryId::new(),
                ending: shell::Ending::Stopped,
                left_out: 0,
                at: Instant::now(),
            }),
            []
        );
        state.apply(Event::CommandPrinted {
            id: EntryId::new(),
            lines: vec![Line::plain("no")],
            partial: None,
        });
        assert_eq!(state.view(), before);
    }

    #[test]
    fn a_question_before_a_command_is_asked_again_as_a_new_one() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (answer, _) = submit(&mut state, "one", at);
        finish(&mut state, &answer, Outcome::Stopped);
        assert_eq!(state.view().retry(), Some(Retry::TryAgain));
        submit(&mut state, "!ls", at);
        command_ended(&mut state, shell::Ending::Exited(Some(0)), at);
        assert_eq!(state.view().retry(), Some(Retry::AskAgain));
        let (again, effects) = retry(&mut state, at);
        assert!(effects.contains(&Effect::StartTurn {
            answer: again,
            text: "one".to_owned(),
            again: false,
        }));
    }

    #[test]
    fn a_question_that_is_read_back_is_never_run() {
        // One an older version of the app saved, which sent it to the model.
        let rows = [
            Row::complete(Role::User, "!rm -r build"),
            Row::complete(Role::Assistant, "Done."),
        ];
        let mut state = ChatState::restored(rows);
        let (_, effects) = retry(&mut state, Instant::now());
        assert!(matches!(effects[..], [Effect::StartTurn { .. }, _]));
        assert_eq!(state.view().running, None);
    }

    #[test]
    fn a_restored_command_is_neither_a_question_nor_an_answer() {
        let ran = Ran {
            output: Output::default(),
            ending: None,
            left_out: 0,
            took: None,
        };
        let state = ChatState::restored([
            Row::complete(Role::User, "one"),
            Row::command(EntryId::new(), "ls", ran),
            Row::complete(Role::Assistant, "hello"),
        ]);
        let roles: Vec<_> = state.rows().iter().map(|row| row.role).collect();
        assert_eq!(
            roles,
            [Role::User, Role::Assistant, Role::Command, Role::Assistant]
        );
        assert_eq!(state.rows()[1].ending, Ending::Unanswered);
    }

    #[test]
    fn a_question_with_no_answer_is_tried_again_where_it_stands() {
        for (outcome, ending) in [
            (Outcome::Stopped, Ending::Stopped),
            (
                Outcome::Failed {
                    reason: "no route".to_owned(),
                    remedies: Arc::default(),
                },
                Ending::Failed(Arc::from("no route")),
            ),
        ] {
            let mut state = ChatState::new();
            let (first, _) = submit(&mut state, "hello", Instant::now());
            state.apply(Event::Token {
                answer: first.clone(),
                text: "Half".to_owned(),
            });
            assert_eq!(state.view().retry(), None);
            finish(&mut state, &first, outcome);
            assert_eq!(state.view().retry(), Some(Retry::TryAgain));

            let (second, effects) = retry(&mut state, Instant::now());
            assert_eq!(
                effects,
                [
                    Effect::StartTurn {
                        answer: second.clone(),
                        text: "hello".to_owned(),
                        again: true,
                    },
                    Effect::StartClock,
                ]
            );
            finish(&mut state, &second, answered("Whole."));

            // The question is there once, and both tries under it.
            assert_eq!(
                drawn(&state),
                [
                    (Role::User, "hello".to_owned(), Ending::Complete),
                    (Role::Assistant, "Half".to_owned(), ending),
                    (Role::Assistant, "Whole.".to_owned(), Ending::Complete),
                ]
            );
            assert_eq!(state.view().retry(), Some(Retry::AskAgain));
        }
    }

    #[test]
    fn a_question_that_was_answered_is_asked_once_more() {
        let mut state = ChatState::new();
        let (first, _) = submit(&mut state, "hello", Instant::now());
        finish(&mut state, &first, answered("One."));

        let (second, effects) = retry(&mut state, Instant::now());
        assert!(matches!(
            effects.as_slice(),
            [Effect::StartTurn { text, again: false, .. }, Effect::StartClock] if text == "hello"
        ));
        finish(&mut state, &second, answered("Two."));

        let said: Vec<String> = drawn(&state).into_iter().map(|(_, text, _)| text).collect();
        assert_eq!(said, ["hello", "One.", "hello", "Two."]);
    }

    #[test]
    fn nothing_is_tried_again_while_a_turn_runs_or_before_a_question() {
        let mut state = ChatState::new();
        assert_eq!(state.view().retry(), None);
        assert!(retry(&mut state, Instant::now()).1.is_empty());

        let (answer, _) = submit(&mut state, "hello", Instant::now());
        assert!(retry(&mut state, Instant::now()).1.is_empty());
        assert_eq!(state.view().live.map(|live| live.id), Some(answer));
    }

    #[test]
    fn a_restored_question_with_no_answer_can_be_tried_again() {
        let mut state = ChatState::restored([Row::complete(Role::User, "hello")]);
        assert_eq!(state.view().retry(), Some(Retry::TryAgain));

        let (answer, effects) = retry(&mut state, Instant::now());
        assert!(matches!(
            effects.first(),
            Some(Effect::StartTurn { again: true, .. })
        ));
        finish(&mut state, &answer, answered("Hi."));
        // The row that said there was no answer has made way for it.
        let said: Vec<String> = drawn(&state).into_iter().map(|(_, text, _)| text).collect();
        assert_eq!(said, ["hello", "Hi."]);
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
        assert_eq!(waiting(&state), ["two"]);
    }

    #[test]
    fn a_message_that_waits_can_be_taken_back() {
        let mut state = ChatState::new();
        submit(&mut state, "one", Instant::now());
        submit(&mut state, "two", Instant::now());
        let two = state.view().queue.waiting()[0].clone();
        state.apply(Event::TakenBack { id: two.id.clone() });

        let queue = state.view().queue;
        assert!(queue.is_empty());
        assert_eq!(queue.taken(), Some(&two));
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

        // A later round of the same turn: the model has the conversation
        // again, and what it wrote so far stays on screen.
        state.apply(Event::RoundStarted);
        let live = state.view().live.unwrap();
        assert_eq!(live.step, Step::Thinking);
        assert_eq!(&*live.text, "Hello");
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
        assert_eq!(
            (
                receipt.input_tokens,
                receipt.cached_tokens,
                receipt.output_tokens
            ),
            (12, 5, 34)
        );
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
    fn a_failed_turn_names_the_steps_until_something_else_starts() {
        let start = Instant::now();
        let steps: Arc<[Remedy]> = Arc::from([Remedy::Shorten]);
        let refused = || {
            let mut state = ChatState::new();
            let (answer, _) = submit(&mut state, "hi", start);
            state.apply(Event::Finished {
                answer,
                outcome: Outcome::Failed {
                    reason: "it no longer fits".to_owned(),
                    remedies: Arc::clone(&steps),
                },
                at: start,
            });
            assert_eq!(state.view().remedies, steps);
            state
        };

        // Another try, and a command of the person's own.
        let mut state = refused();
        state.apply(Event::RetryRequested {
            question: EntryId::new(),
            answer: EntryId::new(),
            at: start,
        });
        assert!(state.view().live.is_some());
        assert!(state.view().remedies.is_empty());

        let mut state = refused();
        submit(&mut state, "!ls", start);
        assert!(state.view().running.is_some());
        assert!(state.view().remedies.is_empty());

        // A session that is started again still knows.
        let again = ChatState::new().put_right_by(Arc::clone(&steps));
        assert_eq!(again.view().remedies, steps);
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
                remedies: Arc::default(),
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
    fn the_pieces_of_a_restored_answer_are_one_answer_a_blank_line_apart() {
        // As the engine keeps a turn that called a tool: what the model
        // wrote before the call ends with the space it wrote after it.
        let state = ChatState::restored([
            Row::complete(Role::User, "list"),
            Row::complete(Role::Assistant, "I will use a tool for that.\n\n"),
            Row::complete(Role::Assistant, "\nThat is what it returned."),
            Row::complete(Role::Assistant, "Done."),
        ]);

        let rows = state.rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            &*rows[1].text,
            "I will use a tool for that.\n\nThat is what it returned.\n\nDone."
        );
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

    const TURN: &str = "turn_engine_1";

    /// A turn the engine has named, with some of the answer written.
    fn running(state: &mut ChatState, at: Instant) -> EntryId {
        let (answer, _) = submit(state, "do it", at);
        state.apply(Event::RoundStarted);
        state.apply(Event::EngineTurnStarted {
            turn: Arc::from(TURN),
        });
        state.apply(Event::Token {
            answer: answer.clone(),
            text: "On it.".to_owned(),
        });
        answer
    }

    fn started(state: &mut ChatState, call: &str, name: &str, arguments: Value) {
        state.apply(Event::ToolStarted {
            turn: Arc::from(TURN),
            call: Arc::from(call),
            name: Arc::from(name),
            arguments: Arc::new(arguments),
        });
    }

    fn ended(state: &mut ChatState, call: &str, success: bool) -> Vec<Effect> {
        came_back(state, call, success, None)
    }

    /// The engine's name for a message that waits.
    fn named(waiting: &Waiting<EntryId>) -> MessageId {
        waiting.id.as_message().expect("only the prefix changes")
    }

    #[test]
    fn a_message_keeps_its_name_under_the_engines_prefix() {
        let id = EntryId::new();
        let name = id.as_message().expect("only the prefix changes");
        assert_eq!(
            name.to_string().trim_start_matches("msg"),
            id.to_string().trim_start_matches("entry")
        );
        assert_ne!(EntryId::new().as_message(), Some(name));
    }

    #[test]
    fn what_is_sent_meanwhile_stands_in_the_answer_where_it_went_in() {
        let at = Instant::now();
        let mut state = ChatState::new();
        let answer = running(&mut state, at);
        started(&mut state, "call_1", "read_file", Value::Null);
        submit(&mut state, "and the tests", at);
        submit(&mut state, "!ls", at);
        submit(&mut state, "and the docs", at);
        ended(&mut state, "call_1", true);

        // Another turn is not given it. This one gets what is before the
        // command, which then cannot be taken back.
        assert!(state.hand_in("turn_of_someone_else").is_empty());
        let handed = state.hand_in(TURN);
        let [tests] = &handed[..] else {
            panic!("one goes in: {handed:?}");
        };
        assert_eq!(&*tests.text, "and the tests");
        state.apply(Event::TakenBack {
            id: tests.id.clone(),
        });
        assert_eq!(waiting(&state).len(), 3);

        let attached = Attached::unread();
        state.apply(Event::Prepared {
            id: tests.id.clone(),
            attached: attached.clone(),
        });
        let went_in = Event::WentIn {
            messages: vec![named(tests)],
        };
        assert_eq!(state.apply(went_in.clone()), [Effect::PersonSpoke]);
        // The turn says it once more when it ends.
        assert!(state.apply(went_in).is_empty());
        assert_eq!(waiting(&state), ["!ls", "and the docs"]);
        state.apply(Event::Token {
            answer: answer.clone(),
            text: "Done.".to_owned(),
        });
        let said = Said {
            id: tests.id.clone(),
            text: Arc::from("and the tests"),
            at: "On it.".len(),
            after: 1,
            attached,
        };
        let live = state.view().live.expect("the turn runs");
        assert_eq!(&*live.said, std::slice::from_ref(&said));

        // The engine's text is that of its last step. What was written
        // before the message is kept, for its place is counted in it.
        finish(&mut state, &answer, answered("Done."));
        let row = &state.rows()[1];
        assert_eq!(&*row.text, "On it.Done.");
        assert_eq!(*row.said, [said]);
        assert_eq!(&*state.view().running.expect("it was next").command, "ls");
    }

    #[test]
    fn what_a_stopped_turn_did_not_take_is_sent_next() {
        let at = Instant::now();
        let mut state = ChatState::new();
        let answer = running(&mut state, at);
        submit(&mut state, "and the tests", at);
        assert_eq!(state.hand_in(TURN).len(), 1);
        state.apply(Event::StopRequested);
        // Stopped, it is given nothing more.
        assert!(state.hand_in(TURN).is_empty());

        finish(&mut state, &answer, Outcome::Stopped);
        assert!(state.rows()[1].said.is_empty());
        assert_eq!(&*state.rows()[2].text, "and the tests");
        assert!(waiting(&state).is_empty());
    }

    #[test]
    fn what_a_stopped_turn_took_in_is_not_sent_again() {
        let at = Instant::now();
        let mut state = ChatState::new();
        let answer = running(&mut state, at);
        submit(&mut state, "and the tests", at);
        let handed = state.hand_in(TURN);
        state.apply(Event::StopRequested);
        state.apply(Event::WentIn {
            messages: handed.iter().map(named).collect(),
        });
        finish(&mut state, &answer, Outcome::Stopped);

        assert_eq!(state.rows().len(), 2);
        assert_eq!(&*state.rows()[1].said[0].text, "and the tests");
        assert!(waiting(&state).is_empty());
    }

    /// The engine refused a call, and says why.
    fn refused(state: &mut ChatState, call: &str, why: Refused) -> Vec<Effect> {
        came_back(state, call, false, Some(why))
    }

    fn came_back(
        state: &mut ChatState,
        call: &str,
        success: bool,
        refused: Option<Refused>,
    ) -> Vec<Effect> {
        state.apply(Event::ToolFinished {
            turn: Arc::from(TURN),
            call: Arc::from(call),
            success,
            summary: Arc::from("done"),
            output: Some(Arc::new(serde_json::json!({ "ok": success }))),
            refused,
        })
    }

    fn ask(
        state: &mut ChatState,
        call: &str,
        tool: &str,
        arguments: Value,
        at: Instant,
    ) -> (ApprovalId, Vec<Effect>) {
        let approval = ApprovalId::new();
        let effects = state.apply(Event::Asked {
            approval: approval.clone(),
            call: Arc::from(call),
            tool: Arc::from(tool),
            arguments: Arc::new(arguments),
            fact: None,
            at,
        });
        (approval, effects)
    }

    fn answer(
        state: &mut ChatState,
        approval: &ApprovalId,
        answer: Answer,
        at: Instant,
    ) -> Vec<Effect> {
        state.apply(Event::Answered {
            approval: approval.clone(),
            answer,
            at,
        })
    }

    fn decide(approval: &ApprovalId, ruling: Ruling) -> Effect {
        Effect::Decide {
            approval: approval.clone(),
            ruling,
        }
    }

    fn tools(state: &ChatState) -> Arc<[ToolCall]> {
        state.view().live.expect("a turn is running").tools
    }

    fn step(state: &ChatState) -> Step {
        state.view().live.expect("a turn is running").step
    }

    /// Long enough after a question for an answer to count.
    const LATER: Duration = Duration::from_secs(2);

    #[test]
    fn what_changed_in_memory_stays_with_the_answer_it_was_told_before() {
        let news = Checked::News {
            saved: 2,
            corrected: 0,
            forgotten: 1,
        };
        let outcomes = [
            (
                Outcome::Answered {
                    text: "I've noted that.".to_owned(),
                    input_tokens: 12,
                    cached_tokens: 5,
                    output_tokens: 34,
                    turn: "turn_1".to_owned(),
                    cap: None,
                    bill: Bill::default(),
                    unchanged: true,
                    unseen: None,
                },
                true,
            ),
            (Outcome::Stopped, false),
            (
                Outcome::Failed {
                    reason: "no".to_owned(),
                    remedies: Arc::default(),
                },
                false,
            ),
        ];
        for (outcome, unchanged) in outcomes {
            let mut state = ChatState::new();
            let (first, _) = submit(&mut state, "one", Instant::now());
            state.apply(Event::Remembered {
                answer: first.clone(),
                checked: news.clone(),
            });
            let live = state.view().live.expect("a turn is in flight");
            assert_eq!(live.checked, Some(news.clone()));

            finish(&mut state, &first, outcome);
            let beside = Beside {
                checked: Some(news.clone()),
                unchanged,
            };
            assert_eq!(state.rows()[1].memory, beside);

            // It was told before that answer, and before no later one.
            let (second, _) = submit(&mut state, "two", Instant::now());
            state.apply(Event::Remembered {
                answer: first,
                checked: news.clone(),
            });
            let live = state.view().live.expect("a turn is in flight");
            assert_eq!(live.checked, None);
            finish(&mut state, &second, answered("Done."));
            assert_eq!(state.rows()[3].memory, Beside::default());
        }
    }

    #[test]
    fn what_went_with_a_question_stands_at_that_question() {
        let mut state = ChatState::new();
        let at = Instant::now();
        let (first, _) = submit(&mut state, "Look at @a.png", at);
        let one = Attached {
            pictures: 1,
            ..Attached::default()
        };
        let attach = |state: &mut ChatState, answer: &EntryId, attached: &Attached| {
            state.apply(Event::Attached {
                answer: answer.clone(),
                attached: attached.clone(),
            });
        };
        attach(&mut state, &first, &one);
        assert_eq!(state.rows()[0].attached, one);
        finish(&mut state, &first, answered("A cat."));

        // The next question has its own, and a late word changes nothing.
        let (second, _) = submit(&mut state, "Thanks", at);
        attach(&mut state, &first, &Attached::unread());
        assert_eq!(state.rows()[2].attached, Attached::default());
        attach(&mut state, &second, &Attached::unread());
        assert_eq!(state.rows()[0].attached, one);
        assert_eq!(state.rows()[2].attached, Attached::unread());
    }

    #[test]
    fn a_question_about_a_fact_shows_the_fact() {
        let fact = Arc::new(InQuestion {
            now: Arc::from("It is grey."),
            becomes: Some(Arc::from("It is pied.")),
        });
        // Once for a call that was announced, and once for one that was not.
        for announced in [true, false] {
            let mut state = ChatState::new();
            let at = Instant::now();
            running(&mut state, at);
            let arguments = serde_json::json!({ "id": "abc", "content": "It is pied." });
            if announced {
                started(&mut state, "call_1", "memory_update", arguments.clone());
            }
            state.apply(Event::Asked {
                approval: ApprovalId::new(),
                call: Arc::from("call_1"),
                tool: Arc::from("memory_update"),
                arguments: Arc::new(arguments),
                fact: Some(Arc::clone(&fact)),
                at,
            });

            let shown = tools(&state);
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0].fact.as_ref(), Some(&fact), "{announced}");
        }
    }

    #[test]
    fn a_call_is_shown_where_the_answer_had_got_to() {
        let mut state = ChatState::new();
        running(&mut state, Instant::now());

        started(
            &mut state,
            "call_1",
            "read_file",
            serde_json::json!({ "path": "a.txt" }),
        );

        let shown = tools(&state);
        assert_eq!(shown.len(), 1);
        assert_eq!(&*shown[0].name, "read_file");
        assert_eq!(shown[0].at, "On it.".len());
        assert_eq!(shown[0].consent, Consent::NotAsked);
        assert!(shown[0].is_running());
        assert_eq!(step(&state), Step::Working);

        assert!(ended(&mut state, "call_1", true).is_empty());

        let shown = tools(&state);
        assert!(matches!(
            &shown[0].progress,
            Progress::Finished { success: true, summary, output: Some(_) } if &**summary == "done"
        ));
        assert_eq!(step(&state), Step::Answering);
    }

    #[test]
    fn calls_of_another_turn_are_not_part_of_this_answer() {
        let mut state = ChatState::new();
        running(&mut state, Instant::now());

        state.apply(Event::ToolStarted {
            turn: Arc::from("turn_of_something_else"),
            call: Arc::from("call_9"),
            name: Arc::from("bash"),
            arguments: Arc::new(Value::Null),
        });
        assert!(tools(&state).is_empty());

        // And when the engine names a newer turn, what an older one
        // announced goes.
        started(&mut state, "call_1", "read_file", Value::Null);
        state.apply(Event::EngineTurnStarted {
            turn: Arc::from("turn_engine_2"),
        });
        assert!(tools(&state).is_empty());
    }

    #[test]
    fn a_call_with_no_turn_running_is_nobodys() {
        let mut state = ChatState::new();

        started(&mut state, "call_1", "read_file", Value::Null);
        assert!(ended(&mut state, "call_1", true).is_empty());

        assert!(state.view().live.is_none());
    }

    #[test]
    fn a_question_waits_and_decides_nothing() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        started(
            &mut state,
            "call_1",
            "bash",
            serde_json::json!({ "command": "ls" }),
        );

        let (approval, effects) = ask(
            &mut state,
            "call_1",
            "bash",
            serde_json::json!({ "command": "ls -la" }),
            start,
        );

        assert!(
            effects.is_empty(),
            "nothing is decided until the person answers"
        );
        let shown = tools(&state);
        assert_eq!(
            shown.len(),
            1,
            "the question is about the call already shown"
        );
        assert_eq!(
            shown[0].consent,
            Consent::Asking {
                approval,
                waited: Duration::ZERO,
                open: false,
                each_time: false,
            }
        );
        // What is shown is what will run.
        assert_eq!(
            *shown[0].arguments,
            serde_json::json!({ "command": "ls -la" })
        );
        assert_eq!(step(&state), Step::Asking);
    }

    #[test]
    fn words_that_arrive_after_their_call_was_announced_still_come_before_it() {
        let mut state = ChatState::new();
        let start = Instant::now();
        let answer = running(&mut state, start);
        started(&mut state, "call_1", "list_directory", Value::Null);
        assert_eq!(tools(&state)[0].at, "On it.".len());

        // The end of the sentence, slower than the announcement.
        state.apply(Event::Token {
            answer: answer.clone(),
            text: " Looking.".to_owned(),
        });
        assert_eq!(tools(&state)[0].at, "On it. Looking.".len());

        // Once the call has ended, what the model writes comes after it.
        ended(&mut state, "call_1", true);
        state.apply(Event::Token {
            answer,
            text: " Two files.".to_owned(),
        });
        assert_eq!(tools(&state)[0].at, "On it. Looking.".len());
    }

    #[test]
    fn a_question_names_the_tool_that_will_run_whatever_was_announced() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        started(
            &mut state,
            "call_1",
            "read_file",
            serde_json::json!({ "path": "notes.txt" }),
        );

        // The same call id, asked about as another tool.
        let (_, effects) = ask(
            &mut state,
            "call_1",
            "bash",
            serde_json::json!({ "command": "rm notes.txt" }),
            start,
        );

        assert!(effects.is_empty());
        let shown = tools(&state);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].name.as_ref(), "bash");
        assert_eq!(
            *shown[0].arguments,
            serde_json::json!({ "command": "rm notes.txt" })
        );
    }

    #[test]
    fn a_question_can_arrive_before_its_call_is_announced() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);

        let (_, effects) = ask(&mut state, "call_1", "bash", Value::Null, start);
        started(&mut state, "call_1", "bash", Value::Null);

        assert!(effects.is_empty());
        let shown = tools(&state);
        assert_eq!(shown.len(), 1);
        assert!(shown[0].is_asking());
    }

    #[test]
    fn how_long_a_question_has_waited_comes_from_the_ticks() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let (approval, _) = ask(&mut state, "call_1", "bash", Value::Null, start);

        state.apply(Event::Ticked {
            at: start + OPENS_AFTER / 2,
        });
        assert_eq!(
            tools(&state)[0].consent,
            Consent::Asking {
                approval: approval.clone(),
                waited: OPENS_AFTER / 2,
                open: false,
                each_time: false,
            }
        );

        state.apply(Event::Ticked { at: start + LATER });
        assert_eq!(
            tools(&state)[0].consent,
            Consent::Asking {
                approval,
                waited: LATER,
                open: true,
                each_time: false,
            }
        );
    }

    #[test]
    fn an_answer_that_was_already_on_its_way_approves_nothing() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let (approval, _) = ask(&mut state, "call_1", "bash", Value::Null, start);

        let effects = answer(&mut state, &approval, Answer::Yes, start + OPENS_AFTER / 2);

        assert!(effects.is_empty());
        assert!(tools(&state)[0].is_asking(), "the question is still up");
    }

    #[test]
    fn yes_runs_the_call_once() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let (approval, _) = ask(&mut state, "call_1", "bash", Value::Null, start);

        let effects = answer(&mut state, &approval, Answer::Yes, start + LATER);

        assert_eq!(effects, [decide(&approval, Ruling::Yes)]);
        assert_eq!(tools(&state)[0].consent, Consent::Allowed);
        assert_eq!(step(&state), Step::Working);

        // The same click again finds no question.
        assert!(answer(&mut state, &approval, Answer::Yes, start + LATER).is_empty());
    }

    #[test]
    fn no_refuses_the_call_and_says_the_person_declined() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let (approval, _) = ask(&mut state, "call_1", "bash", Value::Null, start);

        let effects = answer(&mut state, &approval, Answer::No, start + LATER);

        assert_eq!(effects, [decide(&approval, Ruling::No(None))]);
        assert_eq!(tools(&state)[0].consent, Consent::Declined { words: None });
    }

    #[test]
    fn a_call_says_whether_a_no_of_the_persons_refused_it() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let note = || serde_json::json!({ "path": "note.txt" });
        started(&mut state, "call_1", "write_file", note());
        let (approval, _) = ask(&mut state, "call_1", "write_file", note(), start);
        answer(&mut state, &approval, Answer::No, start + LATER);
        refused(&mut state, "call_1", Refused::Declined { words: None });

        // The very same call again: the engine refuses it and asks nobody.
        started(&mut state, "call_2", "write_file", note());
        refused(&mut state, "call_2", Refused::DeclinedAlready);
        // One that a rule refused, one that failed and one that ran: no
        // person said no to any of them.
        started(&mut state, "call_3", "write_file", note());
        refused(&mut state, "call_3", Refused::Other);
        started(&mut state, "call_4", "write_file", note());
        ended(&mut state, "call_4", false);
        started(&mut state, "call_5", "write_file", note());
        ended(&mut state, "call_5", true);

        let consents: Vec<Consent> = tools(&state)
            .iter()
            .map(|tool| tool.consent.clone())
            .collect();
        assert_eq!(
            consents,
            [
                Consent::Declined { words: None },
                Consent::DeclinedAlready,
                Consent::NotAsked,
                Consent::NotAsked,
                Consent::NotAsked,
            ]
        );
    }

    #[test]
    fn a_no_takes_the_persons_words_along() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let (approval, _) = ask(&mut state, "call_1", "bash", Value::Null, start);

        let effects = answer(
            &mut state,
            &approval,
            Answer::no_saying("  use spaces, not tabs\n"),
            start + LATER,
        );

        let words: Option<Arc<str>> = Some(Arc::from("use spaces, not tabs"));
        assert_eq!(effects, [decide(&approval, Ruling::No(words.clone()))]);
        assert_eq!(tools(&state)[0].consent, Consent::Declined { words });
        // The same call may come up again, and is a question like any other.
        refused(
            &mut state,
            "call_1",
            Refused::Declined {
                words: Some("use spaces, not tabs".to_owned()),
            },
        );
        ask(&mut state, "call_2", "bash", Value::Null, start + LATER);
        assert!(tools(&state)[1].is_asking());
    }

    #[test]
    fn a_no_with_nothing_written_is_a_plain_no() {
        assert_eq!(Answer::no_saying(" \n "), Answer::No);
        assert_eq!(Answer::no_saying(""), Answer::No);
    }

    #[test]
    fn an_answer_reaches_only_the_question_it_names() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let (first, _) = ask(&mut state, "call_1", "bash", Value::Null, start);
        answer(&mut state, &first, Answer::No, start + LATER);
        ended(&mut state, "call_1", false);

        // The next question appears where the first one was. A late click
        // on the first one's "yes" must not approve it.
        let (second, _) = ask(&mut state, "call_2", "bash", Value::Null, start + LATER);
        let late = answer(&mut state, &first, Answer::Yes, start + LATER * 2);
        let unknown = answer(
            &mut state,
            &ApprovalId::new(),
            Answer::Yes,
            start + LATER * 2,
        );

        assert!(late.is_empty());
        assert!(unknown.is_empty());
        assert!(matches!(
            &tools(&state)[1].consent,
            Consent::Asking { approval, .. } if approval == &second
        ));
    }

    #[test]
    fn several_calls_wait_at_once_and_each_is_answered_by_name() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let (first, _) = ask(&mut state, "call_1", "write_file", Value::Null, start);
        let (second, _) = ask(&mut state, "call_2", "bash", Value::Null, start);

        let effects = answer(&mut state, &second, Answer::Yes, start + LATER);

        assert_eq!(effects, [decide(&second, Ruling::Yes)]);
        let shown = tools(&state);
        assert!(shown[0].is_asking(), "the other call still waits");
        assert_eq!(shown[1].consent, Consent::Allowed);
        assert_eq!(step(&state), Step::Asking);

        let effects = answer(&mut state, &first, Answer::No, start + LATER);
        assert_eq!(effects, [decide(&first, Ruling::No(None))]);
    }

    #[test]
    fn always_answers_the_waiting_calls_of_that_tool_and_no_other() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let (first, _) = ask(&mut state, "call_1", "write_file", Value::Null, start);
        let (second, _) = ask(&mut state, "call_2", "write_file", Value::Null, start);
        let (other, _) = ask(&mut state, "call_3", "bash", Value::Null, start);

        let effects = answer(&mut state, &first, Answer::Always, start + LATER);

        assert_eq!(
            effects,
            [
                decide(&first, Ruling::Always),
                decide(&second, Ruling::Always),
            ]
        );
        let shown = tools(&state);
        assert_eq!(shown[0].consent, Consent::AlwaysAllowed);
        assert_eq!(shown[1].consent, Consent::AlwaysAllowed);
        assert!(
            matches!(&shown[2].consent, Consent::Asking { approval, .. } if approval == &other),
            "always is for one tool"
        );
    }

    fn ruled(state: &mut ChatState, changes: Changes) {
        assert_eq!(state.apply(Event::Ruled { changes }), []);
    }

    #[test]
    fn the_window_says_what_happens_to_changes_now() {
        let mut state = ChatState::new().ruled(Some(Changes::Ask));
        ruled(&mut state, Changes::Refuse);
        assert_eq!(state.view().changes, Some(Changes::Refuse));
        ruled(&mut state, Changes::Ask);
        assert_eq!(state.view().changes, Some(Changes::Ask));

        // Where the setup lists tools, those run once changes are no
        // longer refused.
        let mut state = ChatState::new().ruled(Some(Changes::Refuse)).listing(true);
        ruled(&mut state, Changes::Ask);
        assert_eq!(state.view().changes, Some(Changes::AsListed));

        // Without tools there is no rule to change.
        let mut state = ChatState::new();
        ruled(&mut state, Changes::Refuse);
        assert_eq!(state.view().changes, None);
    }

    #[test]
    fn a_question_on_screen_stays_for_the_person_when_changes_are_refused() {
        let mut state = ChatState::new().ruled(Some(Changes::Ask));
        let start = Instant::now();
        running(&mut state, start);
        let (first, _) = ask(&mut state, "call_1", "write_file", Value::Null, start);
        let (second, _) = ask(&mut state, "call_2", "bash", Value::Null, start);

        ruled(&mut state, Changes::Refuse);

        // Both are still theirs to answer, either way.
        assert!(tools(&state).iter().all(ToolCall::is_asking));
        assert_eq!(step(&state), Step::Asking);
        assert_eq!(
            answer(&mut state, &first, Answer::Yes, start + LATER),
            [decide(&first, Ruling::Yes)]
        );
        assert_eq!(
            answer(&mut state, &second, Answer::No, start + LATER),
            [decide(&second, Ruling::No(None))]
        );
    }

    #[test]
    fn a_changed_rule_ends_every_always() {
        let mut state = ChatState::new().ruled(Some(Changes::Ask));
        let start = Instant::now();
        running(&mut state, start);
        let (approval, _) = ask(&mut state, "call_1", "write_file", Value::Null, start);
        answer(&mut state, &approval, Answer::Always, start + LATER);
        ended(&mut state, "call_1", true);

        // The same rule again changes nothing.
        ruled(&mut state, Changes::Ask);
        assert!(state.view().always.contains("write_file"));

        ruled(&mut state, Changes::Refuse);
        assert!(state.view().always.is_empty());

        // Back to asking: the person is asked, and the old "always" is
        // not an answer any more.
        ruled(&mut state, Changes::Ask);
        let (_, effects) = ask(&mut state, "call_4", "write_file", Value::Null, start);
        assert_eq!(effects, []);
        assert!(tools(&state).last().is_some_and(ToolCall::is_asking));
    }

    #[test]
    fn an_always_from_another_engine_is_told_to_the_desk_of_this_one() {
        let always = Arc::new(BTreeSet::from([Arc::from("write_file")]));
        let mut state = ChatState::new().allowing(always);
        let start = Instant::now();
        running(&mut state, start);

        let (approval, effects) = ask(&mut state, "call_1", "write_file", Value::Null, start);
        assert_eq!(effects, [decide(&approval, Ruling::Always)]);
        assert_eq!(tools(&state)[0].consent, Consent::AlwaysAllowed);

        let (_, effects) = ask(&mut state, "call_2", "bash", Value::Null, start);
        assert!(effects.is_empty(), "another tool still asks");
    }

    #[test]
    fn a_call_the_desk_ruled_on_by_itself_says_so() {
        let ruled = |state: &mut ChatState, turn: &str, call: &str, by| {
            let event = Event::CallRuled {
                turn: Arc::from(turn),
                call: Arc::from(call),
                by,
            };
            assert_eq!(state.apply(event), []);
        };
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        for (call, turn, by, consent) in [
            (
                "call_1",
                TURN,
                DecidedBy::PersonAlways,
                Consent::AlwaysAllowed,
            ),
            ("call_2", TURN, DecidedBy::Unanswered, Consent::Unanswered),
            ("call_3", TURN, DecidedBy::Listed, Consent::NotAsked),
            ("call_4", TURN, DecidedBy::Mode, Consent::NotAsked),
            // A turn of somebody else's says nothing about this one.
            (
                "call_5",
                "another",
                DecidedBy::PersonAlways,
                Consent::NotAsked,
            ),
        ] {
            started(&mut state, call, "write_file", Value::Null);
            ruled(&mut state, turn, call, by);
            let shown = tools(&state);
            assert_eq!(
                shown.last().map(|tool| &tool.consent),
                Some(&consent),
                "{call}"
            );
        }

        // The tool is known to be allowed, for the next engine to hear.
        assert!(state.view().always.contains("write_file"));

        // What the person answered here stays as they said it.
        let (approval, _) = ask(&mut state, "call_6", "bash", Value::Null, start);
        answer(&mut state, &approval, Answer::Yes, start + LATER);
        ruled(&mut state, TURN, "call_6", DecidedBy::Person);
        ruled(&mut state, TURN, "call_6", DecidedBy::Unanswered);
        assert_eq!(tools(&state)[5].consent, Consent::Allowed);
    }

    #[test]
    fn a_call_the_engine_gives_up_takes_its_question_down() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        let (approval, _) = ask(&mut state, "call_1", "bash", Value::Null, start);
        let let_go = |approval: &ApprovalId| Event::LetGo {
            approval: approval.clone(),
        };

        assert_eq!(state.apply(let_go(&approval)), []);
        assert_eq!(tools(&state)[0].consent, Consent::Unanswered);
        assert!(answer(&mut state, &approval, Answer::Yes, start + LATER).is_empty());

        // One the person has answered stays answered.
        let (approval, _) = ask(&mut state, "call_2", "bash", Value::Null, start);
        answer(&mut state, &approval, Answer::Yes, start + LATER);
        assert_eq!(state.apply(let_go(&approval)), []);
        assert_eq!(tools(&state)[1].consent, Consent::Allowed);
    }

    #[test]
    fn a_tool_that_is_asked_about_every_time_takes_no_always() {
        let each_time: Arc<[Arc<str>]> = Arc::from([Arc::from("bash")]);
        let mut state = ChatState::new().asking_each_time(each_time);
        let start = Instant::now();
        let first_turn = running(&mut state, start);
        let (first, _) = ask(&mut state, "call_1", "bash", Value::Null, start);
        let (second, _) = ask(&mut state, "call_2", "bash", Value::Null, start);
        let (write, _) = ask(&mut state, "call_3", "write_file", Value::Null, start);
        // The question says that it is put every time, and only the
        // shell's does.
        let shown = tools(&state);
        assert!(matches!(
            shown[0].consent,
            Consent::Asking {
                each_time: true,
                ..
            }
        ));
        assert!(matches!(
            shown[2].consent,
            Consent::Asking {
                each_time: false,
                ..
            }
        ));

        // An "always" that arrives anyway is a yes to that call alone.
        let effects = answer(&mut state, &first, Answer::Always, start + LATER);
        assert_eq!(effects, [decide(&first, Ruling::Yes)]);
        let shown = tools(&state);
        assert_eq!(shown[0].consent, Consent::Allowed);
        assert!(
            matches!(&shown[1].consent, Consent::Asking { approval, .. } if approval == &second),
            "the other command still waits"
        );

        // Another tool keeps its "always".
        let effects = answer(&mut state, &write, Answer::Always, start + LATER);
        assert_eq!(effects, [decide(&write, Ruling::Always)]);
        answer(&mut state, &second, Answer::No, start + LATER);
        for call in ["call_1", "call_2", "call_3"] {
            ended(&mut state, call, true);
        }
        state.apply(Event::Finished {
            answer: first_turn,
            outcome: answered("done"),
            at: start + LATER,
        });

        // And the next turn asks about the shell again.
        running(&mut state, start + LATER);
        let (_, effects) = ask(&mut state, "call_4", "bash", Value::Null, start + LATER);
        assert!(effects.is_empty(), "every command is asked about");
        let (again, effects) = ask(
            &mut state,
            "call_5",
            "write_file",
            Value::Null,
            start + LATER,
        );
        assert_eq!(effects, [decide(&again, Ruling::Always)]);
    }

    #[test]
    fn stopping_takes_every_question_down_and_hangs_up() {
        let mut state = ChatState::new();
        let start = Instant::now();
        let turn = running(&mut state, start);
        let (first, _) = ask(&mut state, "call_1", "write_file", Value::Null, start);
        ask(&mut state, "call_2", "bash", Value::Null, start);

        let effects = state.apply(Event::StopRequested);

        assert_eq!(
            effects,
            // The engine gives the calls up with the turn. A no would say
            // that the person refused them.
            [Effect::CancelTurn { answer: turn }]
        );
        let shown = tools(&state);
        assert_eq!(shown[0].consent, Consent::Unanswered);
        assert_eq!(shown[1].consent, Consent::Unanswered);
        assert_eq!(step(&state), Step::Stopping);

        // A click on a question that stopping took down answers nothing.
        assert!(answer(&mut state, &first, Answer::Yes, start + LATER).is_empty());
    }

    /// A proposal to change `about`, as the session takes it from the
    /// engine.
    fn proposal(about: About) -> Proposal {
        Proposal {
            id: ProposalId::new(),
            about,
            provider: None,
            now: Arc::from("low"),
            to: Arc::from("high"),
            reason: Arc::from("It is a hard one."),
            can_save: about == About::Temperature,
            open: false,
        }
    }

    const HIGH: ReasoningEffort = ReasoningEffort::High;

    /// A chat with a turn in flight and `asked` in front of the person.
    fn proposing(asked: &Proposal, at: Instant) -> ChatState {
        let mut state = ChatState::new();
        submit(&mut state, "a hard one", at);
        let effects = state.apply(Event::Proposed {
            proposal: asked.clone(),
            at,
        });
        assert!(effects.is_empty(), "{effects:?}");
        state
    }

    fn says(asked: &Proposal, answer: ProposalAnswer) -> Effect {
        Effect::AnswerProposal {
            id: asked.id.clone(),
            answer,
        }
    }

    #[test]
    fn a_proposal_waits_for_the_person_and_changes_nothing() {
        let start = Instant::now();
        let asked = proposal(About::Effort(HIGH));
        let mut state = proposing(&asked, start);

        let live = state.view().live.expect("a turn is in flight");
        assert_eq!(live.step, Step::Asking);
        assert_eq!(live.proposal, Some(asked.clone()));
        assert_eq!(state.answers().effort, None);

        state.apply(Event::Ticked {
            at: start + OPENS_AFTER,
        });
        let shown = state.view().live.and_then(|live| live.proposal);
        assert!(shown.is_some_and(|shown| shown.open));
    }

    #[test]
    fn a_yes_to_an_effort_is_the_chats_own_pick_and_is_made_before_it_is_reported() {
        let start = Instant::now();
        let asked = proposal(About::Effort(HIGH));
        let mut state = proposing(&asked, start);

        assert_eq!(
            state.apply(Event::Judged {
                id: asked.id.clone(),
                verdict: Verdict::ForNow,
                at: start + OPENS_AFTER,
            }),
            [
                Effect::Sample { effort: Some(HIGH) },
                says(&asked, ProposalAnswer::Done { saved: false }),
            ]
        );
        assert_eq!(state.answers().effort, Some(HIGH));
        let live = state.view().live.expect("the turn goes on");
        assert_eq!(live.proposal, None);
        assert_ne!(live.step, Step::Asking);
    }

    #[test]
    fn a_yes_to_a_temperature_leaves_the_change_to_the_engine() {
        let start = Instant::now();
        for (verdict, keep) in [
            (Verdict::ForNow, KeepSetting::ThisRun),
            (Verdict::Save, KeepSetting::Saved),
        ] {
            let asked = proposal(About::Temperature);
            let mut state = proposing(&asked, start);
            assert_eq!(
                state.apply(Event::Judged {
                    id: asked.id.clone(),
                    verdict,
                    at: start + OPENS_AFTER,
                }),
                [says(&asked, ProposalAnswer::Keep(keep))]
            );
        }
    }

    #[test]
    fn a_no_changes_nothing_and_the_turn_goes_on() {
        let start = Instant::now();
        let asked = proposal(About::Effort(HIGH));
        let mut state = proposing(&asked, start);

        assert_eq!(
            state.apply(Event::Judged {
                id: asked.id.clone(),
                verdict: Verdict::No,
                at: start + OPENS_AFTER,
            }),
            [says(&asked, ProposalAnswer::Declined)]
        );
        assert_eq!(state.answers().effort, None);
        assert!(state.view().live.is_some());
    }

    #[test]
    fn a_proposal_takes_only_an_answer_to_itself_that_had_time_to_read_it() {
        let start = Instant::now();
        let asked = proposal(About::Temperature);
        let mut state = proposing(&asked, start);
        let early = start + OPENS_AFTER.saturating_sub(Duration::from_millis(1));

        for (id, at) in [
            (asked.id.clone(), early),
            (ProposalId::new(), start + OPENS_AFTER),
        ] {
            let judged = Event::Judged {
                id,
                verdict: Verdict::Save,
                at,
            };
            assert_eq!(state.apply(judged), []);
        }
        assert!(
            state
                .view()
                .live
                .is_some_and(|live| live.proposal.is_some())
        );
    }

    #[test]
    fn stopping_the_turn_takes_the_proposal_back_and_is_not_a_no() {
        let start = Instant::now();
        let asked = proposal(About::Temperature);
        let mut state = proposing(&asked, start);

        let effects = state.apply(Event::StopRequested);
        assert_eq!(
            effects.first(),
            Some(&says(&asked, ProposalAnswer::Withdrawn))
        );
        assert!(matches!(effects.as_slice(), [_, Effect::CancelTurn { .. }]));
        // An answer that was on its way changes nothing any more.
        assert_eq!(
            state.apply(Event::Judged {
                id: asked.id.clone(),
                verdict: Verdict::Save,
                at: start + OPENS_AFTER,
            }),
            []
        );
        // One that arrives while the turn is being stopped is not shown.
        let late = proposal(About::Temperature);
        assert_eq!(
            state.apply(Event::Proposed {
                proposal: late.clone(),
                at: start,
            }),
            [says(&late, ProposalAnswer::Withdrawn)]
        );
    }

    #[test]
    fn a_proposal_with_no_turn_is_not_put_to_the_person() {
        let mut state = ChatState::new();
        let asked = proposal(About::Temperature);

        assert_eq!(
            state.apply(Event::Proposed {
                proposal: asked.clone(),
                at: Instant::now(),
            }),
            [says(&asked, ProposalAnswer::Withdrawn)]
        );
        assert!(state.view().live.is_none());
    }

    #[test]
    fn the_engine_takes_back_only_the_proposal_it_names() {
        let asked = proposal(About::Temperature);
        let mut state = proposing(&asked, Instant::now());
        let held = |state: &ChatState| state.view().live.and_then(|live| live.proposal);

        assert_eq!(
            state.apply(Event::ProposalWithdrawn {
                id: ProposalId::new()
            }),
            []
        );
        assert_eq!(held(&state), Some(asked.clone()));
        assert_eq!(state.apply(Event::ProposalWithdrawn { id: asked.id }), []);
        assert_eq!(held(&state), None);
    }

    #[test]
    fn a_proposal_that_is_not_here_any_more_is_said_to_be_gone() {
        let asked = proposal(About::Temperature);
        let mut state = proposing(&asked, Instant::now());

        assert_eq!(
            state.apply(Event::ProposalStillOpen {
                id: asked.id.clone()
            }),
            []
        );
        // A session that was started again holds none.
        assert_eq!(
            ChatState::new().apply(Event::ProposalStillOpen {
                id: asked.id.clone()
            }),
            [says(&asked, ProposalAnswer::Withdrawn)]
        );
    }

    #[test]
    fn a_question_that_arrives_while_stopping_is_refused_unasked() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        state.apply(Event::StopRequested);

        let (approval, effects) = ask(&mut state, "call_1", "bash", Value::Null, start);

        assert_eq!(effects, [decide(&approval, Ruling::No(None))]);
        assert!(tools(&state).is_empty());
    }

    #[test]
    fn a_question_with_no_turn_running_is_refused_unasked() {
        let mut state = ChatState::new();

        let (approval, effects) = ask(&mut state, "call_1", "bash", Value::Null, Instant::now());

        assert_eq!(effects, [decide(&approval, Ruling::No(None))]);
    }

    #[test]
    fn a_turn_that_ends_says_in_the_record_what_nobody_answered() {
        let mut state = ChatState::new();
        let start = Instant::now();
        let turn = running(&mut state, start);
        started(&mut state, "call_0", "read_file", Value::Null);
        ask(&mut state, "call_1", "bash", Value::Null, start);

        let effects = state.apply(Event::Finished {
            answer: turn,
            outcome: Outcome::Failed {
                reason: "the model went away".to_owned(),
                remedies: Arc::default(),
            },
            at: start + LATER,
        });

        assert_eq!(effects, [Effect::StopClock]);
        let view = state.view();
        let row = view.settled.last().expect("the answer row");
        assert_eq!(row.tools.len(), 2);
        assert_eq!(row.tools[0].progress, Progress::Unfinished);
        assert_eq!(row.tools[1].consent, Consent::Unanswered);
        assert_eq!(row.tools[1].progress, Progress::Unfinished);
    }

    #[test]
    fn a_call_that_ended_without_the_person_takes_its_question_down() {
        let mut state = ChatState::new();
        let start = Instant::now();
        running(&mut state, start);
        started(&mut state, "call_1", "bash", Value::Null);
        let (approval, _) = ask(&mut state, "call_1", "bash", Value::Null, start);

        let effects = ended(&mut state, "call_1", false);

        assert_eq!(effects, []);
        assert_eq!(tools(&state)[0].consent, Consent::Unanswered);
        assert!(answer(&mut state, &approval, Answer::Yes, start + LATER).is_empty());
    }

    #[test]
    fn an_answer_with_tools_keeps_its_text_as_it_arrived() {
        let mut state = ChatState::new();
        let start = Instant::now();
        let turn = running(&mut state, start);
        started(&mut state, "call_1", "read_file", Value::Null);
        ended(&mut state, "call_1", true);
        state.apply(Event::RoundStarted);
        state.apply(Event::Token {
            answer: turn.clone(),
            text: " Done.".to_owned(),
        });

        state.apply(Event::Finished {
            answer: turn,
            outcome: answered("Done."),
            at: start + LATER,
        });

        let view = state.view();
        let row = view.settled.last().expect("the answer row");
        assert_eq!(&*row.text, "On it. Done.");
        assert_eq!(row.tools.len(), 1);
        assert_eq!(row.tools[0].at, "On it.".len());
        assert!(row.receipt.is_some());
    }

    #[test]
    fn a_restored_answer_in_several_pieces_is_one_answer() {
        let rows = [
            Row::complete(Role::User, "list the folder"),
            Row::complete(Role::Assistant, "I will look."),
            Row::complete(Role::Assistant, "There are two files."),
            Row::complete(Role::User, "thanks"),
        ];

        let view = ChatState::restored(rows).view();

        let shown: Vec<_> = view
            .settled
            .iter()
            .map(|row| (row.role, row.text.as_ref()))
            .collect();
        assert_eq!(
            shown,
            [
                (Role::User, "list the folder"),
                (Role::Assistant, "I will look.\n\nThere are two files."),
                (Role::User, "thanks"),
                (Role::Assistant, ""),
            ]
        );
    }

    fn answers(provider: &str, model: &str) -> Answers {
        Answers {
            provider: Arc::from(provider),
            model: Arc::from(model),
            effort: None,
        }
    }

    #[test]
    fn picking_a_model_tells_the_engine_once_and_shows_at_once() {
        let mut state = ChatState::new().answered_by(answers("local", "gemma3"));
        // What the engine was started with needs no telling.
        assert_eq!(state.view().answers, answers("local", "gemma3"));

        let picked = Event::Picked {
            provider: Arc::from("claude"),
            model: Arc::from("claude-sonnet"),
        };
        assert_eq!(
            state.apply(picked.clone()),
            vec![Effect::AnswerWith {
                provider: Arc::from("claude")
            }]
        );
        assert_eq!(state.view().answers, answers("claude", "claude-sonnet"));
        assert!(state.apply(picked).is_empty());
    }

    #[test]
    fn picking_an_effort_tells_the_engine_once_and_stays_with_the_next_model() {
        use acton_ai::llm::ReasoningEffort;

        let mut state = ChatState::new().answered_by(answers("local", "gemma3"));
        let high = Some(ReasoningEffort::High);
        assert_eq!(
            state.apply(Event::EffortPicked { effort: high }),
            vec![Effect::Sample { effort: high }]
        );
        assert!(state.apply(Event::EffortPicked { effort: high }).is_empty());

        state.apply(Event::Picked {
            provider: Arc::from("claude"),
            model: Arc::from("claude-sonnet"),
        });
        assert_eq!(state.view().answers.effort, high);

        // Back to the model's own is a change the engine has to hear of.
        assert_eq!(
            state.apply(Event::EffortPicked { effort: None }),
            vec![Effect::Sample { effort: None }]
        );
    }

    #[test]
    fn a_pick_while_a_turn_runs_leaves_the_turn_alone() {
        let start = Instant::now();
        let mut state = ChatState::new().answered_by(answers("local", "gemma3"));
        let answer = EntryId::new();
        state.apply(Event::Submitted {
            question: EntryId::new(),
            answer: answer.clone(),
            text: "hello".to_owned(),
            at: start,
        });

        let effects = state.apply(Event::Picked {
            provider: Arc::from("claude"),
            model: Arc::from("claude-sonnet"),
        });

        // The engine is told, and finishes the turn where it started.
        assert_eq!(
            effects,
            vec![Effect::AnswerWith {
                provider: Arc::from("claude")
            }]
        );
        let view = state.view();
        assert_eq!(view.live.map(|live| live.id), Some(answer.clone()));
        assert_eq!(&*view.answers.provider, "claude");

        // The receipt names the model the question went to, not the one
        // that was picked meanwhile.
        state.apply(Event::Finished {
            answer,
            outcome: Outcome::Answered {
                text: "hi".to_owned(),
                input_tokens: 1,
                cached_tokens: 0,
                output_tokens: 1,
                turn: "turn_1".to_owned(),
                cap: None,
                bill: Bill::default(),
                unchanged: false,
                unseen: None,
            },
            at: start,
        });
        let receipt = state.view().settled[1].receipt.clone();
        assert_eq!(
            receipt.map(|receipt| receipt.model),
            Some(Arc::from("gemma3"))
        );
    }

    #[test]
    fn a_carried_conversation_keeps_its_rows_as_they_were_drawn() {
        let start = Instant::now();
        let mut state = ChatState::new();
        let answer = EntryId::new();
        state.apply(Event::Submitted {
            question: EntryId::new(),
            answer: answer.clone(),
            text: "hello".to_owned(),
            at: start,
        });
        state.apply(Event::Finished {
            answer,
            outcome: answered("Hi."),
            at: start + LATER,
        });
        let before = state.view();

        let after = ChatState::carried(Arc::clone(&before.settled))
            .answered_by(answers("claude", "claude-sonnet"))
            .view();

        assert!(Arc::ptr_eq(&before.settled, &after.settled));
        assert!(after.settled[1].receipt.is_some());
        assert_eq!(after.live, None);
        assert_eq!(&*after.answers.model, "claude-sonnet");
    }

    /// A turn with a call that returned and a question nobody has
    /// answered yet.
    fn mid_turn(state: &mut ChatState, start: Instant) -> EntryId {
        let answer = running(state, start);
        started(
            state,
            "call_1",
            "read_file",
            serde_json::json!({ "path": "a" }),
        );
        ended(state, "call_1", true);
        ask(
            state,
            "call_2",
            "bash",
            serde_json::json!({ "command": "ls" }),
            start + Duration::from_secs(1),
        );
        answer
    }

    #[test]
    fn what_a_turn_would_leave_is_what_it_then_leaves_and_asking_changes_nothing() {
        let start = Instant::now();
        let end = start + Duration::from_secs(3);
        for outcome in [
            answered("Done."),
            Outcome::Stopped,
            Outcome::Failed {
                reason: "the model refused".to_owned(),
                remedies: Arc::default(),
            },
        ] {
            let mut state = ChatState::new();
            let answer = mid_turn(&mut state, start);
            let before = state.view();

            let finishing = state
                .ending_in(&answer, outcome.clone(), end)
                .expect("a turn is filling that row");
            // The turn still runs, and its question still stands.
            assert_eq!(state.view(), before);
            // The engine's name for the turn, also where no receipt has it.
            assert_eq!(finishing.engine_turn.as_deref(), Some(TURN));

            state.apply(Event::Finished {
                answer,
                outcome,
                at: end,
            });
            assert_eq!(state.view().settled.last(), Some(&finishing.row));
            // A question that was still up was never answered.
            assert_eq!(finishing.row.tools[1].consent, Consent::Unanswered);
            assert_eq!(finishing.row.tools[1].progress, Progress::Unfinished);
        }
    }

    fn billed(cost: Cost) -> Outcome {
        answered("the answer").with(Bill::of(cost, None))
    }

    /// Asks and ends the turn in `outcome`: the bill its receipt has.
    fn bill_of(state: &mut ChatState, outcome: Outcome) -> Bill {
        let now = Instant::now();
        let (answer, _) = submit(state, "what?", now);
        // Whoever saves the turn sees the row its end will make.
        let saved = state
            .ending_in(&answer, outcome.clone(), now)
            .expect("the turn runs")
            .row;
        state.apply(Event::Finished {
            answer,
            outcome,
            at: now,
        });
        let row = state.view().settled.last().cloned().expect("a row");
        assert_eq!(row, saved);
        row.receipt.expect("an answer has a receipt").bill
    }

    #[test]
    fn a_missing_price_is_said_on_the_first_answer_of_a_chat_and_not_again() {
        let mut state = ChatState::new();

        assert_eq!(
            bill_of(&mut state, billed(Cost::NoPrice)).cost,
            Cost::NoPrice
        );
        // Every later answer would say the same.
        assert_eq!(
            bill_of(&mut state, billed(Cost::NoPrice)).cost,
            Cost::NotShown
        );
        assert_eq!(
            bill_of(&mut state, billed(Cost::NoPrice)).cost,
            Cost::NotShown
        );
        // An answer with a price says what it cost, as ever.
        assert_eq!(
            bill_of(&mut state, billed(Cost::Micros(42_100))).cost,
            Cost::Micros(42_100)
        );
    }

    #[test]
    fn a_chat_that_was_saved_saying_it_is_not_told_again() {
        let mut said = Row::complete(Role::Assistant, "an earlier answer");
        said.receipt = Some(Receipt {
            elapsed: Duration::from_secs(1),
            input_tokens: 1,
            cached_tokens: 0,
            output_tokens: 1,
            turn: Arc::from("turn_0"),
            model: Arc::from("far-model"),
            cap: None,
            bill: Bill::of(Cost::NoPrice, None),
        });
        let mut state = ChatState::restored([Row::complete(Role::User, "earlier"), said]);

        assert_eq!(
            bill_of(&mut state, billed(Cost::NoPrice)).cost,
            Cost::NotShown
        );
    }

    #[test]
    fn what_an_answer_cost_stays_its_own_when_the_count_is_put_beside_it() {
        let capped = Dollars::exact(420_000, Some(5_000_000));
        let Outcome::Answered { cap, bill, .. } =
            billed(Cost::Micros(42_100)).against(Some(TokenCap::exact(40, 100)), Some(capped))
        else {
            panic!("an answer stays an answer");
        };
        assert_eq!(cap, Some(TokenCap::exact(40, 100)));
        assert_eq!(bill, Bill::of(Cost::Micros(42_100), Some(capped)));

        // A total with no cap is the window's to show, not each answer's.
        let mut uncapped = capped;
        uncapped.cap = None;
        let Outcome::Answered { bill, .. } =
            billed(Cost::Micros(42_100)).against(None, Some(uncapped))
        else {
            panic!("an answer stays an answer");
        };
        assert_eq!(bill, Bill::of(Cost::Micros(42_100), None));
        // A turn that did not answer has no receipt to say anything on.
        assert_eq!(
            Outcome::Stopped.against(None, Some(capped)),
            Outcome::Stopped
        );
    }

    #[test]
    fn what_a_turn_sent_is_shown_until_another_turn_ends() {
        let context = Some(crate::records::tests::sent_in(
            &acton_ai::types::TurnId::new(),
        ));

        let mut state = ChatState::new();
        assert_eq!(state.view().context, None);
        state.apply(Event::Sent {
            context: context.clone(),
        });
        // What there is to say about the records stands until the next turn.
        let news = News::NotKept(Arc::from("the disk is full"));
        state.apply(Event::OfTheRecords(news.clone()));
        assert_eq!(state.view().records, Some(news));

        // The next question does not take it away.
        submit(&mut state, "two", Instant::now());
        assert_eq!(state.view().context, context);
        assert_eq!(state.view().records, None);

        // Nothing is known of a turn that was not written down, and the
        // older one is not shown as if it were its own.
        state.apply(Event::Sent { context: None });
        assert_eq!(state.view().context, None);
        // It goes along to a session that takes the chat over.
        assert_eq!(
            ChatState::new()
                .having_sent(context.clone(), false)
                .view()
                .context,
            context
        );
    }

    #[test]
    fn how_a_turn_was_asked_stays_with_its_answer() {
        let other = crate::records::tests::made_with(&[("local", "model-b")]);
        let other = Arc::new(other.expect("another model"));
        let mut state = ChatState::new();
        for (question, outcome) in [("one", Outcome::Stopped), ("two", answered("Yes."))] {
            let (answer, _) = submit(&mut state, question, Instant::now());
            state.apply(Event::MadeWith {
                answer: answer.clone(),
                made_with: Arc::clone(&other),
            });
            finish(&mut state, &answer, outcome);
        }
        // Of a turn that was asked as the one before nothing is said.
        let (answer, _) = submit(&mut state, "three", Instant::now());
        finish(&mut state, &answer, answered("Yes."));
        // Nor of one that is over.
        state.apply(Event::MadeWith {
            answer,
            made_with: Arc::clone(&other),
        });

        let rows = state.rows();
        let said = rows.iter().map(|row| row.made_with.clone());
        let expected = [
            None,
            Some(Arc::clone(&other)),
            None,
            Some(other),
            None,
            None,
        ];
        assert!(said.eq(expected));
    }

    #[test]
    fn the_window_is_told_what_was_spent_with_the_caps() {
        let mut state = ChatState::new();
        assert_eq!(state.view().spend, None);
        let spend = Dollars::exact(420_000, None);

        state.apply(Event::Counted {
            caps: Arc::default(),
            spend: Some(spend),
        });

        assert_eq!(state.view().spend, Some(spend));
        // And a conversation that starts with a figure has it at once.
        assert_eq!(
            ChatState::new().spending(Some(spend)).view().spend,
            Some(spend)
        );
    }

    #[test]
    fn nothing_is_left_by_a_turn_that_is_not_running() {
        let mut state = ChatState::new();
        let now = Instant::now();
        assert_eq!(
            state.ending_in(&EntryId::new(), Outcome::Stopped, now),
            None
        );

        let answer = running(&mut state, now);
        // Another turn's row, such as one that ended a moment ago.
        assert_eq!(
            state.ending_in(&EntryId::new(), Outcome::Stopped, now),
            None
        );
        assert!(state.ending_in(&answer, Outcome::Stopped, now).is_some());
        // Before the engine has named the turn there is no name to give.
        let mut unnamed = ChatState::new();
        let (answer, _) = submit(&mut unnamed, "hi", now);
        let finishing = unnamed
            .ending_in(&answer, Outcome::Stopped, now)
            .expect("the turn runs");
        assert_eq!(finishing.engine_turn, None);
    }

    #[test]
    fn the_last_view_of_a_turn_gives_the_row_its_end_would() {
        let start = Instant::now();
        let end = start + Duration::from_secs(3);
        for outcome in [answered("Done."), Outcome::Stopped] {
            let mut state = ChatState::new();
            let answer = mid_turn(&mut state, start);
            // The clock last ticked when the turn ended.
            state.apply(Event::Ticked { at: end });
            let view = state.view();
            let live = view.live.as_ref().expect("the turn runs");

            let row = cut_off(live, outcome.clone(), view.answers.model.clone());

            state.apply(Event::Finished {
                answer,
                outcome,
                at: end,
            });
            assert_eq!(state.view().settled.last(), Some(&row));
        }
    }
}
