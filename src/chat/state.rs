//! The conversation as a front end draws it.
//!
//! Nothing here knows about windows, actors or the model. What there is to
//! draw is a [`ChatView`], a whole snapshot that
//! [`Drawing`](super::drawing::Drawing) makes of what the engine's own chat
//! session publishes.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::agents::ChosenAgent;
use acton_ai::config::conversation::{ConversationChoice, NotChosen};
use acton_ai::llm::StoodIn;
use acton_ai::messages::Image;
use acton_ai::prelude::Remedy;
use acton_ai::projects::work::TasksReported;
use acton_ai::providers::ProviderLocation;
use acton_ai::record::{ContextAt, HistoryRoom, SetupNews};
use acton_ai::session::choices::ChatSettings;
use acton_ai::session::note::{Agents, AnsweredBy, Bill, Dollars, TokenCap, TurnSources};
use acton_ai::session::row::AskedBy;
use acton_ai::session::view::{Leaving, Without};
use acton_ai::skills::{SkillsTold, StartedSkill};
use acton_ai::types::{ConversationId, TurnId};

use super::Queue;
use super::back::{Back, Came, Stands};
use super::checking::Checking;
use super::look::WasSent;
use super::proposal::Proposal;
use super::tools::ToolCall;
use crate::account::Effort;
use crate::caps::Caps;
use crate::memory::{Beside, Checked};
use crate::mention::{Attached, Unseen};
use crate::moving::Own;
use crate::number::Finite;
use crate::opening::Again;
use crate::own_command::{Line, Output, Ran};
use crate::plan_first::Guard;
use crate::records::News;
use crate::trust::Changes;
use crate::typed::{Elsewhere, LeftUnsent};

/// How long a question has to be on screen before an answer to it counts.
///
/// A question appears when the model decides, not when the person looks. A
/// click that was already on its way to whatever stood there before must
/// not approve a call nobody has read.
pub const OPENS_AFTER: Duration = Duration::from_millis(500);

/// Names one row of the conversation, as the engine's chat session does.
///
/// A question and its answer each get their own. The answer's identifier is
/// made when the turn starts, so the row keeps it from the first streamed
/// token to the finished answer, and it also names the turn in flight.
///
/// Example: `row_01h455vb4pex5vsknk084sn02q`
pub use acton_ai::session::row::RowId as EntryId;

impl Row {
    /// A row that ran to its end, with a fresh identifier.
    #[must_use]
    pub fn complete(role: Role, text: &str) -> Self {
        Self {
            id: EntryId::new(),
            role,
            text: Arc::from(text),
            by: AskedBy::ThePerson,
            tools: Arc::default(),
            for_agents: Arc::default(),
            sources: Arc::default(),
            ending: Ending::Complete,
            receipt: None,
            ran: None,
            memory: Beside::default(),
            skills: None,
            tasks: None,
            without: Arc::default(),
            attached: Attached::default(),
            skill: None,
            unseen: None,
            made_with: None,
            asked_of: Arc::default(),
            agent: None,
            stand_in: None,
            news_of_stand_ins: Arc::default(),
            elapsed: None,
            truncated: false,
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
    /// The chat was closed while the turn ran, with the app or with the
    /// engine it was open in. The text is what had arrived by then.
    Left,
    /// The app, or whichever program had the chat open, ended while the turn
    /// ran: it was killed or it crashed. What the turn did until then is
    /// here. The last of what the model wrote may not be.
    CutOff,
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
    /// Whether the turn used more tokens than the counts above say, as far
    /// as anybody can tell. All zeros mean then that nothing is known.
    pub incomplete: bool,
    /// The engine's own name for the turn, for finding its record later.
    pub turn: Arc<str>,
    /// Where the tokens of the provider that answered stood against the
    /// setup's cap on them when the turn had ended. `None` for a provider
    /// with no cap in tokens.
    pub cap: Option<TokenCap>,
    /// What the answer cost, and where the dollars stood against the
    /// setup's spend cap when the turn had ended.
    pub bill: Bill,
    /// Whether the tokens and the cost have in them what agents used that
    /// worked for the turn.
    pub agents: Agents,
}

/// Something the person said while the model worked on their question. It
/// went in between two steps of the turn, and the answer goes on after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    /// What they wrote.
    pub text: Arc<str>,
    /// How much of the answer's text stands before it, in bytes.
    pub at: usize,
    /// How many of the answer's calls stand before it.
    pub after: usize,
    /// The pictures that went with it, and the ones that did not.
    pub attached: Attached,
    /// The skill it started, with the text the model was given.
    pub skill: Option<Arc<StartedSkill>>,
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
    /// Who asked a question. Not each one is the person's: a project's check
    /// sends an agent back to work with one.
    pub by: AskedBy,
    /// The tools an answer called, in the order it called them. Each one
    /// says where in the text it was called.
    pub tools: Arc<[ToolCall]>,
    /// The calls the person was asked about for agents that worked for the
    /// answer, in order. Each says how much of the text stood there by then.
    pub for_agents: Arc<[ToolCall]>,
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
    /// Which skills came, changed or went before the question, as the model
    /// was told it, for an answer.
    pub skills: Option<Arc<SkillsTold>>,
    /// What became of tasks, as a project's coordinator was told it before
    /// it answered.
    pub tasks: Option<Arc<TasksReported>>,
    /// What else the question went to the model without, for an answer. It
    /// is not saved with the chat.
    pub without: Arc<[WentWithout]>,
    /// The pictures that went with a question, and the ones that did not.
    pub attached: Attached,
    /// The skill a question started, with the text the model was given.
    pub skill: Option<Arc<StartedSkill>>,
    /// The pictures an answer was given without. It is not saved with the
    /// chat.
    pub unseen: Option<Arc<Unseen>>,
    /// What there is to say of how the turn of an answer was asked: what of
    /// the setup changed since the turn before, and who took over. It is
    /// not saved with the chat.
    pub made_with: Option<Arc<SetupNews>>,
    /// The model an answer was asked of, however it ended. Empty where it
    /// is not known.
    pub asked_of: Arc<str>,
    /// The agent the chat ran as for an answer, by name.
    pub agent: Option<Arc<str>>,
    /// Who gave the answer in the place of that model, when its provider
    /// could not and the next one of its failover chain did.
    pub stand_in: Option<Arc<AnsweredBy>>,
    /// The providers that did not serve the turn of an answer and who
    /// answered instead, as far as the person has not been told before. It
    /// is not saved with the chat.
    pub news_of_stand_ins: Arc<[StoodIn]>,
    /// How long the turn of an answer took, however it ended. `None` where
    /// it is not known, as for a chat that was saved without it.
    pub elapsed: Option<Duration>,
    /// Whether the limit on what the model may write ended an answer before
    /// the model did.
    pub truncated: bool,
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
    /// The next request goes out by itself once others on their way have
    /// ended, of this chat or of others. Together they could cross a cap.
    WaitingForRoom,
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
            Self::WaitingForRoom => "Waiting for other requests",
            Self::Working => "Running a tool",
            Self::Asking => "Waiting on you",
            Self::Stopping => "Stopping",
        }
    }
}

/// Something a question went to the model without, although the chat has
/// it, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WentWithout {
    /// The project's instruction files. The model was given none of them.
    Instructions(Arc<str>),
    /// Copies of the files the turn changes, so nobody can put those back.
    KeptFiles(Arc<str>),
    /// A look at the skill folders. The model has the skills as they were
    /// known before, and the next question looks again.
    Skills(Arc<str>),
}

impl WentWithout {
    /// The same, as the engine says it. `None` for what is said elsewhere:
    /// the records have their own line, and so has the project's memory.
    pub(super) fn of(without: &Without) -> Option<Self> {
        match without {
            Without::Instructions(why) => Some(Self::Instructions(Arc::clone(why))),
            Without::KeptFiles(why) => Some(Self::KeptFiles(Arc::clone(why))),
            Without::Skills(why) => Some(Self::Skills(Arc::clone(why))),
            _ => None,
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
    /// The calls the person was asked about for agents that work for the
    /// answer, in order, with those that still wait for a yes.
    pub for_agents: Arc<[ToolCall]>,
    /// What the person said meanwhile that has gone in, in order.
    pub said: Arc<[Said]>,
    /// The change to one of its settings the model proposed, while it
    /// waits for the person. There is never more than one.
    pub proposal: Option<Proposal>,
    /// The look at the project's memory before the question went out,
    /// where there is something to say about it.
    pub checked: Option<Checked>,
    /// Which skills came, changed or went, as the model was told it with the
    /// question.
    pub skills_changed: Option<Arc<SkillsTold>>,
    /// What became of tasks, as a project's coordinator was told it.
    pub tasks: Option<Arc<TasksReported>>,
    /// What else the question went to the model without.
    pub without: Arc<[WentWithout]>,
    /// What the turn is doing.
    pub step: Step,
    /// How many of the agents that work for the answer wait as
    /// [`Step::WaitingForRoom`] says.
    pub agents_waiting: usize,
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
    /// The temperature this chat has for itself. `None` leaves it to what
    /// the setup says for the provider, and to the model.
    pub temperature: Option<Finite>,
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

/// A message of the person's that the chat does not have, to be given back
/// to them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Returned {
    /// The row it would have been.
    pub id: EntryId,
    /// What they typed.
    pub text: Arc<str>,
    /// The pictures they gave with it that the text does not name.
    pub pictures: Vec<Image>,
    /// Why it did not go.
    pub why: NotSent,
}

/// Why a message is given back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotSent {
    /// A picture in it can go to no model, and why.
    Picture(Arc<str>),
    /// The chat was going back to an earlier message.
    GoingBack,
    /// The chat has ended in this engine.
    Closed,
    /// The chat never said that it has the message. It may have been lost
    /// when the chat was started again.
    Unheard,
    /// It starts this skill of the project's, which the person has not said
    /// yes to.
    AsksFirst(Arc<str>),
    /// The chat did not take it.
    Refused,
}

/// What the person picked that the chat did not take. What answered before
/// goes on answering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotTaken {
    /// Tells two of them apart that say the same.
    pub nth: usize,
    /// The engine's reason.
    pub why: Arc<NotChosen>,
    /// Whom the chat would have gone on with. `None` for an effort or a
    /// temperature.
    pub pick: Option<GoOnWith>,
}

/// Whom the person picked for a chat to go on with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoOnWith {
    /// A model, by the engine's name for its provider.
    Model(Arc<str>),
    /// An agent, or none any more.
    Agent(Option<Arc<ChosenAgent>>),
}

impl GoOnWith {
    /// What was picked with `choice`. `None` for what changes nothing about
    /// whom a message is for.
    #[must_use]
    pub fn of(choice: ConversationChoice) -> Option<Self> {
        match choice {
            ConversationChoice::Provider(chosen) => {
                chosen.map(|chosen| Self::Model(chosen.name.into()))
            }
            ConversationChoice::Agent(agent) => {
                Some(Self::Agent(agent.map(|agent| Arc::from(*agent))))
            }
            _ => None,
        }
    }
}

/// A model the person picked while an answer arrived. It answers what waits
/// in the chat, and what they send from then on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakesOver {
    /// The engine's name for its provider.
    pub provider: Arc<str>,
    /// What the person knows it as.
    pub name: Arc<str>,
    /// What the person agreed the chat gives up for it.
    pub gives_up: Own,
    /// Where they agreed that all of the chat goes for it, if they were
    /// asked.
    pub agreed: Option<ProviderLocation>,
    /// Whether it can do so while nobody is there: this engine has it, and
    /// the chat gives nothing up. Otherwise it waits for the person.
    pub by_itself: bool,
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
    /// The calls that wait for the person's yes and belong to no answer
    /// here: an agent asks that goes on working once the turn it was
    /// started in is over. Nothing in the chat waits for them.
    pub alone: Arc<[ToolCall]>,
    /// What the person sent meanwhile, which waits for its turn.
    pub queue: Queue,
    /// Whether the engine still looks up if a model or an effort the person
    /// picked can be had in this chat. Until then nothing goes to a model.
    pub choosing: bool,
    /// Why the chat did not move to the model the person picked, while
    /// messages are held that were meant for it.
    pub not_made: Option<Arc<NotChosen>>,
    /// The last thing the person picked that the chat did not take.
    pub not_taken: Option<NotTaken>,
    /// The messages the chat did not take, oldest first. It only grows, so
    /// a reader takes up what is behind the ones it knows.
    pub returned: Arc<[Returned]>,
    /// What answers the next message.
    pub answers: Answers,
    /// What the chat has for itself: the agent it runs as, and whom it was
    /// moved to.
    pub settings: ChatSettings,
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
    /// Whether the last turn failed before anything was sent to a provider,
    /// so that it cost nothing. `false` once something else was started.
    pub sent_nothing: bool,
    /// Who answers for now in the place of what the person chose, while its
    /// provider can't. `None` once that one has answered again, and once
    /// another was chosen.
    pub stand_in: Option<Arc<AnsweredBy>>,
    /// What happens now to a call that can change something. `None`
    /// where the engine asks the window about no call, and before a
    /// front has said.
    pub changes: Option<Changes>,
    /// What the last request of the last turn carried, and what the model
    /// no longer had by then. In a chat that was opened again it is the last
    /// turn on record. `None` before the first turn, and after one that
    /// nothing was written down of.
    pub context: Option<Arc<ContextAt>>,
    /// The same of the turn the person looks at, which is the last one
    /// until they go to another, and the turns beside it.
    pub sent: Option<WasSent>,
    /// How much of the model's room the chat took when the model was last
    /// asked, while a turn runs as well. `None` until the model that is to
    /// answer has been asked, and where the size of its window is not known.
    pub room: Option<HistoryRoom>,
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
    /// What came of taking the chat back to an earlier message, until the
    /// person puts it away or sends something.
    pub came: Option<Came>,
    /// How often the chat was opened again in this engine. The rows of each
    /// opening are its own.
    pub opening: usize,
    /// Whether the chat is being opened again, as it is once it went back.
    pub again: Again,
    /// Whether the model was told after the last question that files were
    /// put back.
    pub told: bool,
    /// What leaving the chat now would cut short or leave undone. `None`
    /// when it is nothing.
    pub leaving: Option<Leaving>,
    /// What the chat is held to beside its approvals: a plan first, or a
    /// question before each change.
    pub guard: Guard,
    /// Whether the last answer was to be a plan, and the model wrote it
    /// there and did not ask with it. Nobody can tell whether it is one.
    pub plan_in_answer: bool,
    /// How often the chat could not be held to what the person asked for.
    pub not_held: usize,
    /// The tools the person answered "always" for.
    pub always: Arc<BTreeSet<Arc<str>>>,
    /// What the person typed in this chat before it was opened here, the
    /// oldest first, also what is not part of the chat any more. Nothing
    /// for a chat that is saved nowhere, or where that is not known.
    pub typed_before: Arc<[Arc<str>]>,
    /// What the person typed in the other chats they look for a message in.
    /// `None` until that is read, and while they look for none.
    pub typed_elsewhere: Option<Elsewhere>,
    /// What was written and not sent when the chats were last open, in this
    /// one and in which others, and whether keeping that goes wrong.
    pub unsent: LeftUnsent,
    /// The turn the person holds to checks, and what came of that. `None`
    /// where no turn can be: its record is needed for it.
    pub check: Option<Checking>,
    /// Whether something the person did is still on its way to the chat's
    /// session, as a message whose pictures are being read. The session does
    /// not know of it yet, and says nothing about it.
    pub on_its_way: bool,
    /// The model that takes over when what runs is done, where the person
    /// left the chat before that. What they sent for it waits meanwhile.
    pub takes_over: Option<TakesOver>,
    /// The other chats of the engine in which something runs now, the one
    /// that began first in front. They work in the same folder, so they can
    /// change the same files.
    pub others_at_work: Arc<[ConversationId]>,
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
            || self.again != Again::No
            || self.queue.is_paused()
        {
            return None;
        }
        retry_of(&self.settled, self.told).map(|(retry, _)| retry)
    }

    /// Whether the person can have the model begin with the plan in its last
    /// answer.
    #[must_use]
    pub fn can_go_ahead(&self) -> bool {
        self.plan_in_answer && self.retry().is_some()
    }

    /// Whether the turn stands still until other requests have ended, as
    /// [`Step::WaitingForRoom`] says.
    #[must_use]
    pub fn waits_for_room(&self) -> bool {
        let live = self.live.as_ref();
        live.is_some_and(|live| live.step == Step::WaitingForRoom)
    }

    /// Whether something goes on in the chat that its session does not know
    /// of, so that nobody should let it close yet: what the person did is
    /// still on its way to it, a model they picked has not taken over yet,
    /// something goes back, or turns are run again beside it for a check.
    #[must_use]
    pub fn has_more_to_do(&self) -> bool {
        let checks = self.check.as_ref();
        self.on_its_way
            || self.takes_over.is_some()
            || self.is_putting_back()
            || checks.is_some_and(|check| check.running.left_out().is_some())
    }

    /// Whether files or the chat are on their way back. Nothing else runs
    /// meanwhile.
    #[must_use]
    pub fn is_putting_back(&self) -> bool {
        let goes = |back: &Back| back.stands == Stands::Going;
        self.back.as_ref().is_some_and(goes)
            || self.came.as_ref().is_some_and(Came::is_undoing)
            || self.again == Again::Opening
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::input::Waiting;

    use super::*;

    fn chat(rows: &[(Role, Ending)]) -> ChatView {
        let row = |(role, ending): &(Role, Ending)| Row {
            ending: ending.clone(),
            ..Row::complete(*role, "words")
        };
        ChatView {
            settled: rows.iter().map(row).collect(),
            ..ChatView::default()
        }
    }

    #[test]
    fn a_question_that_was_answered_is_asked_once_more_and_any_other_tried_again() {
        let asked = (Role::User, Ending::Complete);
        let ended = |ending| chat(&[asked.clone(), (Role::Assistant, ending)]).retry();
        assert_eq!(ended(Ending::Complete), Some(Retry::AskAgain));
        assert_eq!(ended(Ending::Stopped), Some(Retry::TryAgain));
        assert_eq!(ended(Ending::Left), Some(Retry::TryAgain));
        assert_eq!(ended(Ending::CutOff), Some(Retry::TryAgain));
        assert_eq!(ended(Ending::Failed("why".into())), Some(Retry::TryAgain));
        assert_eq!(
            chat(std::slice::from_ref(&asked)).retry(),
            Some(Retry::TryAgain)
        );
        // The model is to read what a command printed first.
        let command = (Role::Command, Ending::Complete);
        assert_eq!(chat(&[asked, command]).retry(), Some(Retry::AskAgain));
        assert_eq!(chat(&[]).retry(), None);
    }

    #[test]
    fn nothing_is_tried_again_while_the_chat_waits_for_another_model() {
        let mut view = chat(&[(Role::User, Ending::Complete)]);
        view.queue.push(Waiting::new(EntryId::new(), "later"));
        view.queue.pause();
        assert_eq!(view.retry(), None);
        view.queue.resume();
        assert_eq!(view.retry(), Some(Retry::TryAgain));
    }
}
