//! The tool calls of a turn, as the conversation holds them.
//!
//! Plain data: the engine's session decides what happens to a call, and the
//! window draws it.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::approval::desk::WORDS_MAX_CHARS;
use acton_ai::session::note::TurnSources;
use acton_ai::stream::ExecutedToolCall;
use acton_ai::tools::builtins::{SetupHint, WEB_SEARCH_TOOL, setup_hint};
use mti::prelude::*;
use serde_json::Value;

use crate::memory::InQuestion;

/// Names one question put to the person: may this call run?
///
/// Each question gets its own, so an answer can only ever reach the question
/// it was given for. A click that arrives after its question has gone finds
/// nothing to answer.
///
/// Example: `approval_01h455vb4pex5vsknk084sn02q`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ApprovalId(MagicTypeId);

impl ApprovalId {
    /// The TypeID prefix for questions.
    pub const PREFIX: &'static str = "approval";

    /// A fresh, time-sortable identifier.
    #[must_use]
    pub fn new() -> Self {
        Self(Self::PREFIX.create_type_id::<V7>())
    }
}

impl Default for ApprovalId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ApprovalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// What the person answered. The choices and their meaning are the
/// `acton-ai` command's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Run this call.
    Yes,
    /// Begin with the plan this call shows, and ask before each change of
    /// it. For any other call it is a yes.
    YesAskingEach,
    /// Run this call, and stop asking about this tool until the app closes.
    /// For a tool the person is asked about every time, it runs this call
    /// and no more.
    Always,
    /// Do not run this call.
    No,
    /// Do not run this call, and tell the model this: why not, or what to
    /// do instead. It reads the words at once and goes on from them, and
    /// may then ask about the same call again.
    NoSaying(Arc<str>),
}

impl Answer {
    /// The most characters that go with a no, by the engine's rule.
    pub const WORDS_MAX: usize = WORDS_MAX_CHARS;

    /// A no with what the person wrote to go with it. Nothing written is a
    /// no and no more.
    #[must_use]
    pub fn no_saying(words: &str) -> Self {
        let words = words.trim();
        if words.is_empty() {
            Self::No
        } else {
            Self::NoSaying(Arc::from(words))
        }
    }

    /// How many characters of `words` are too many to go with a no.
    #[must_use]
    pub fn too_many(words: &str) -> usize {
        words.trim().chars().count().saturating_sub(Self::WORDS_MAX)
    }
}

/// Who let a call run, or did not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Consent {
    /// Nobody was asked: the tool only reads, or the setup settled it.
    NotAsked,
    /// The person is being asked now.
    Asking {
        /// The question's own name, which its answer carries.
        approval: ApprovalId,
        /// How long it has waited.
        waited: Duration,
        /// Whether an answer is taken yet. A question that has only just
        /// appeared is not answered by a click that was aimed at whatever
        /// was there before it.
        open: bool,
        /// Whether the person is asked about every call of this tool now,
        /// so that "always" is not one of the answers.
        each_time: bool,
    },
    /// The person said yes to this call.
    Allowed,
    /// The person said "always" for this tool, now or earlier.
    AlwaysAllowed,
    /// The person said no.
    Declined {
        /// What they said with it. A turn that was saved before a chat
        /// kept them has them only in what the model was told.
        words: Option<Arc<str>>,
    },
    /// The person had said no to this very call earlier in the turn, so
    /// the engine refused it without asking them again.
    DeclinedAlready,
    /// The person wants a plan first and had not agreed to one, so the
    /// engine refused a call that changes something without asking them.
    WaitsForPlan,
    /// Nobody answered: the turn ended first, or there was nobody to ask.
    Unanswered,
}

/// How far a call has come.
#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    /// It is waiting for a yes or it is running.
    Running,
    /// It ended.
    Finished {
        /// Whether the tool ran and returned a value.
        success: bool,
        /// One line on what came of it.
        summary: Arc<str>,
        /// Everything the tool returned, when the engine kept it.
        output: Option<Arc<Value>>,
    },
    /// The turn ended first, so what came of it is not known.
    Unfinished,
    /// The program ended while the turn ran, and there is no result. A call
    /// that ran by then may have done a part of its work.
    CutOff,
}

/// How much of a call a saved chat holds, when that is not all of it.
///
/// A chat keeps the arguments of a call and what it returned up to a
/// length, and the start of anything longer. A call of a turn that ran in
/// this window is whole, and so are most calls of a chat that was opened
/// again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shortened {
    /// How long the arguments were, in bytes, when only their start was
    /// kept. The call's arguments are then that start, as text.
    pub arguments: Option<usize>,
    /// How long what the call returned was, in bytes, when only its start
    /// was kept. Its output is then that start, as text.
    pub output: Option<usize>,
}

/// One call the model made to a tool.
///
/// Cheap to clone: the texts are shared.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    /// The engine's name for the call.
    pub call: Arc<str>,
    /// The tool.
    pub name: Arc<str>,
    /// The arguments the model gave. For a call the person is asked about,
    /// these are the ones that will run.
    pub arguments: Arc<Value>,
    /// How much of the answer's text had arrived when the call was made, in
    /// bytes. The window draws the call at that place in the answer.
    pub at: usize,
    /// Who let it run.
    pub consent: Consent,
    /// How far it has come.
    pub progress: Progress,
    /// What a saved chat left out of it, for a call of a chat that was
    /// opened again.
    pub shortened: Shortened,
    /// The remembered fact it corrects or forgets, for a call the person
    /// was asked about while the chat was open.
    pub fact: Option<Arc<InQuestion>>,
    /// The agent that made it, for a call that is not the chat's own
    /// model's. What it returned went to the agent, so nothing here says
    /// what came of it.
    pub agent: Option<Arc<str>>,
}

impl ToolCall {
    /// The call as it stands when its turn ends: a question nobody
    /// answered stays unanswered, and a call that had not returned never
    /// did.
    #[must_use]
    pub fn settled(mut self) -> Self {
        if self.is_asking() {
            self.consent = Consent::Unanswered;
        }
        if self.is_running() {
            self.progress = Progress::Unfinished;
        }
        self
    }

    /// The call as it stands when the program ended while its turn ran.
    #[must_use]
    pub fn cut_off(mut self) -> Self {
        if self.progress == Progress::Unfinished {
            self.progress = Progress::CutOff;
        }
        self
    }

    /// Whether the person is being asked about this call now.
    #[must_use]
    pub const fn is_asking(&self) -> bool {
        self.asking().is_some()
    }

    /// The question the person is being asked about this call now.
    #[must_use]
    pub const fn asking(&self) -> Option<&ApprovalId> {
        match &self.consent {
            Consent::Asking { approval, .. } => Some(approval),
            _ => None,
        }
    }

    /// The call as the engine records one that returned. `None` for a
    /// call that has not returned, or never did, and for one of which
    /// nobody kept what it returned.
    #[must_use]
    fn executed(&self) -> Option<ExecutedToolCall> {
        let Progress::Finished {
            success,
            summary,
            output,
        } = &self.progress
        else {
            return None;
        };
        let result = if *success {
            Ok(output.as_deref()?.clone())
        } else {
            Err(summary.to_string())
        };
        Some(ExecutedToolCall {
            id: self.call.to_string(),
            name: self.name.to_string(),
            arguments: (*self.arguments).clone(),
            result,
        })
    }

    /// What the person can do about a web search that failed for a reason
    /// only they can remove, such as a key that was refused.
    ///
    /// The engine words the failure for the model, which may not pass it
    /// on, and gives these words for the person.
    #[must_use]
    pub fn setup_hint(&self) -> Option<SetupHint> {
        let Progress::Finished {
            success: false,
            summary,
            output,
        } = &self.progress
        else {
            return None;
        };
        if &*self.name != WEB_SEARCH_TOOL {
            return None;
        }
        // The summary is cut short. The whole error is the output.
        let error = output.as_deref().and_then(Value::as_str);
        setup_hint(error.unwrap_or(summary))
    }

    /// Whether the call is still on its way.
    #[must_use]
    pub const fn is_running(&self) -> bool {
        matches!(self.progress, Progress::Running)
    }
}

/// The web pages the calls of a turn drew on.
///
/// Nothing when a saved chat kept only the start of one of them: what a
/// page's call returned says how far it was read, and a list that is
/// wrong about that is worse than none.
#[must_use]
pub fn sources(tools: &[ToolCall]) -> TurnSources {
    if tools
        .iter()
        .any(|tool| tool.shortened != Shortened::default())
    {
        return TurnSources::default();
    }
    let returned: Vec<_> = tools.iter().filter_map(ToolCall::executed).collect();
    TurnSources::of(&returned)
}

/// How many calls of a turn the person approved themself.
#[must_use]
pub fn approved_by_person(tools: &[ToolCall]) -> usize {
    tools
        .iter()
        .filter(|tool| matches!(tool.consent, Consent::Allowed | Consent::AlwaysAllowed))
        .count()
}
