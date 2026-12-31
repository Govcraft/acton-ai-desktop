//! What the person can do in the window, as messages.

use std::path::PathBuf;

use acton_ai::again::NeedsYes;
use acton_ai::agents::ChosenAgent;
use acton_ai::case::{EarlierCalls, Expect};
use acton_ai::input::Unsent;
use acton_ai::messages::Image;
use acton_ai::providers::ProviderLocation;
use acton_ai::types::{BatchId, ConversationId, ProposalId, TurnId};
use acton_reactive::prelude::*;

use super::checking::Which;
use super::proposal::Verdict;
#[cfg(doc)]
use super::state::ChatView;
use super::state::{EntryId, TakesOver};
use super::tools::{Answer, ApprovalId};
use crate::account::Effort;
use crate::number::Finite;
use crate::plan_first::Guard;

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
    /// Send a question with pictures that its text does not name, as ones
    /// that were copied and are no files. This is never a command, whatever
    /// the text starts with.
    SubmitWith {
        /// What they wrote. It may be nothing.
        text: String,
        /// The pictures, in order.
        pictures: Vec<Image>,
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
    ///
    /// The session takes no chat to a service it has not been sent to unless
    /// the person agreed. It says so in [`ChatView::not_taken`] then.
    ///
    /// [`ChatView::not_taken`]: super::ChatView::not_taken
    AnswerWith {
        /// The engine's name for the provider.
        provider: String,
        /// Where the person agreed that all of the chat goes. `None` when
        /// they were not asked.
        agreed: Option<ProviderLocation>,
    },
    /// Have the chat run as this agent from the next message on, or as none
    /// any more. A turn that runs goes on as it began. An agent can take the
    /// chat to another service, which needs the person's yes as with
    /// [`AnswerWith`](Self::AnswerWith).
    RunAs {
        /// The agent, as its file is now, and where that file is.
        agent: Option<Box<ChosenAgent>>,
        /// Where the person agreed that all of the chat goes. `None` when
        /// they were not asked.
        agreed: Option<ProviderLocation>,
    },
    /// The person leaves the chat before the model they picked could answer.
    /// It takes over when what runs is done, and then has what waits for it,
    /// which was [kept](Self::Pause) before this. `None` when they are back,
    /// and see to it themselves.
    TakeOver {
        /// The model.
        next: Option<Box<TakesOver>>,
    },
    /// Have the model reason this much from the next message on.
    Reason {
        /// How much. `None` leaves it to the model.
        effort: Effort,
    },
    /// Have the model vary its wording this much in this chat, from the next
    /// message on.
    Vary {
        /// The chat's own temperature. `None` leaves it to the setup and to
        /// the model.
        temperature: Option<Finite>,
    },
    /// Hold the chat to this from the next call on: a plan first, a question
    /// before each change, or neither. What was sent before it goes first.
    Guard {
        /// What to hold it to.
        guard: Guard,
    },
    /// Let the model begin with the plan that the last answer has in it.
    /// Does nothing where that answer was not to be a plan, or something
    /// was sent since.
    GoAhead {
        /// Whether to ask before each change of it.
        asks: bool,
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
    /// Have the answer of a turn at hand, to hold it to checks. The view has
    /// it once the turn's record is read.
    Check {
        /// The turn.
        which: Which,
    },
    /// Ask a model what a right answer to that turn's question must have.
    /// It is a request of its own.
    ProposeCheck,
    /// Do not wait for that any longer.
    SkipCheck,
    /// Keep the turn as a case with these checks.
    KeepCheck {
        /// The turn. Nothing is kept when another one is at hand by now.
        turn: TurnId,
        /// What a right answer must have.
        expect: Box<Expect>,
        /// What becomes of the tool work before the turn. `None` where
        /// there was none.
        earlier: Option<EarlierCalls>,
    },
    /// Find out what running the turn at hand again would do. No model is
    /// asked, and nothing is started.
    PlanRuns {
        /// How often. Where two ways of asking are compared, each of them.
        times: usize,
        /// Whether to ask it as often as the chat is set now as well, to
        /// compare the two.
        compare: bool,
        /// What each answer is held to. `None` where there is no check.
        expect: Option<Box<Expect>>,
    },
    /// Start the runs of a plan. This is what can cost money.
    StartRuns {
        /// The plan.
        batch: BatchId,
        /// What the plan asked a yes for, as the person was shown it.
        agreed: Vec<NeedsYes>,
    },
    /// Stop the runs that are out.
    StopRuns,
    /// Look at what going back to before a message would do. Nothing goes
    /// back yet. Does nothing while something runs.
    GoBack {
        /// The message.
        at: EntryId,
    },
    /// Put the files back as the view offers it. What is sent meanwhile
    /// waits. When the chat goes back too, the view has the shorter chat
    /// next, and what came of it ([`ChatView::came`]).
    PutBack {
        /// The files that go back although somebody else changed or
        /// removed them. Any other stays as it is then.
        also: Vec<PathBuf>,
        /// Whether the chat goes back with them, as with
        /// [`Self::TakeTheChatBack`].
        and_the_chat: bool,
    },
    /// Have the chat go on from before the message, and leave the files.
    /// The view has the shorter chat next, and what came of it
    /// ([`ChatView::came`]).
    TakeTheChatBack,
    /// Open the chat again that went back and could not be opened
    /// ([`ChatView::again`]).
    OpenAgain,
    /// Undo the last going back, which brings only files forward again. The
    /// card of the message has what comes of it. Where no card offers it,
    /// this is about what [`ChatView::came`] offers, which has it then.
    Undo,
    /// Read what the person typed in other chats, to find a message in it.
    /// The view has it once it is read ([`ChatView::typed_elsewhere`]). With no
    /// chats the view lets go of it.
    ReadTyped {
        /// The conversations of those chats.
        of: Vec<ConversationId>,
    },
    /// Keep what the message box holds, so that it is there again when the
    /// chat is opened after the app was closed. It takes the place of what
    /// the box held before, and an empty one leaves nothing. The messages
    /// that wait are not in it: the chat keeps those itself, in front of
    /// this. Send it as the person goes on writing, and once more before the
    /// chat is left. What went wrong is in [`ChatView::unsent`].
    Written {
        /// All of it, and what waits to be sent.
        unsent: Box<Unsent>,
    },
    /// Leave the files as they are, or put away what came of a going back.
    Stay,
}
