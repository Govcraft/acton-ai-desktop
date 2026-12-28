//! Checking an answer: what a right one must have, and keeping that with
//! the question as a case.
//!
//! A case is a line in `cases.jsonl` in the project's folder, the same file
//! the `acton-ai` command's `/case` writes to. `acton-ai eval` asks the
//! questions in it again and holds the answers to the checks, so that a
//! change to a prompt or a model shows what it breaks.
//!
//! The engine makes the cases ([`Cases`]) from the records of the turns
//! ([`crate::records`]), so a chat whose turns leave none has nothing to
//! check. What is here starts that for a chat's engine and asks it for one
//! turn at a time. The checks as a person writes them are [`draft`], and
//! asking a turn's question again is [`runs`], with [`compared`] for the runs
//! that are asked in two ways.

pub mod compared;
pub mod draft;
pub mod runs;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::again::SentWith;
use acton_ai::case::{
    Carried, Case, CaseError, CaseOptions, Cases, CasesConfig, CasesErrorKind, EarlierCalls,
    Expect, KeepWritten, Kept, Proposal, ProposeCheck, ReadCheck, SkipCheck,
};
use acton_ai::prelude::ActonAI;
use acton_ai::record::{ReadContext, ReadRecord, RecordsError, RunRecord};
use acton_ai::types::{ConversationId, TurnId};
use acton_reactive::prelude::runtime::sync::CancellationToken;
use acton_reactive::prelude::*;

use acton_ai::again::follow::NotPlanned;
use runs::{CasesFile, LaunchedWith, Planned, Runner, Shelf};

/// The dataset in the project's folder, as the `acton-ai` command names it.
pub const DATASET: &str = "cases.jsonl";

/// How long the engine gets to read a turn.
const READ_WAIT: Duration = Duration::from_secs(10);

/// How long it gets to add a case to the file. Work that takes longer goes
/// on, so what became of it is not known then.
const KEEP_WAIT: Duration = Duration::from_secs(30);

/// How long a model gets to propose a check. The person can skip it any
/// time before that, and it is not waited for much longer then.
const PROPOSE_WAIT: Duration = Duration::from_secs(600);

/// One asking of a model, for whoever may give it up.
#[derive(Clone, Debug)]
pub struct Asking {
    given_up: CancellationToken,
}

impl Asking {
    /// One that is given up with whoever asks, which `stopping` says.
    #[must_use]
    pub fn until(stopping: &CancellationToken) -> Self {
        Self {
            given_up: stopping.child_token(),
        }
    }

    /// Nobody waits for the answer any longer.
    pub fn give_up(&self) {
        self.given_up.cancel();
    }
}

/// The engine's actors that keep cases and run turns again, for the chat of
/// this engine.
#[derive(Clone, Debug)]
pub struct Desk {
    cases: ActorHandle,
    records: ActorHandle,
    dataset: Arc<Path>,
    asks_a_model: bool,
    runner: Runner,
}

impl Desk {
    /// Starts them over the engine's `records`, with the dataset in
    /// `workspace`. A model is asked for checks only where `asks_a_model`
    /// says so. Runs are launched `with` what the engine was, and go on
    /// `shelf`.
    pub async fn start(
        ai: &ActonAI,
        records: &ActorHandle,
        workspace: &Path,
        asks_a_model: bool,
        with: LaunchedWith,
        shelf: Shelf,
    ) -> Self {
        let dataset: PathBuf = workspace.join(DATASET);
        let config = CasesConfig::new(dataset.clone());
        let config = if asks_a_model {
            config
        } else {
            config.without_suggestions()
        };
        Self {
            cases: Cases::start(ai, records, config).await,
            records: records.clone(),
            dataset: Arc::from(dataset),
            asks_a_model,
            runner: Runner::start(ai, with, shelf).await,
        }
    }

    /// For the chat that is saved as `conversation`.
    #[must_use]
    pub fn of(&self, conversation: &ConversationId) -> Checker {
        Checker {
            desk: self.clone(),
            conversation: conversation.clone(),
        }
    }
}

/// A turn that can be checked, as its record has it.
#[derive(Clone, Debug)]
pub struct Turn {
    /// The turn.
    pub id: TurnId,
    /// What the person asked. `None` when the record does not say.
    pub message: Option<String>,
    /// All of its record. An answer is put to a check with it.
    pub record: Arc<RunRecord>,
    /// The turn before it on record.
    pub earlier: Option<TurnId>,
    /// The one after it.
    pub later: Option<TurnId>,
    /// The checks that were proposed or kept for it last, in this engine.
    pub checks: Option<Expect>,
    /// What a case of it takes along, or why it makes none.
    pub takes_along: Result<TakesAlong, CaseError>,
}

impl PartialEq for Turn {
    /// The record of a turn that ended stays as it is, and can be large, so
    /// the turn's name stands for it.
    fn eq(&self, other: &Self) -> bool {
        let rest = |turn: &Self| {
            (
                turn.earlier.clone(),
                turn.later.clone(),
                turn.checks.clone(),
            )
        };
        self.id == other.id && rest(self) == rest(other)
    }
}

/// The tool work before a turn, which a case of it holds: the model was
/// sent that, so a case without it asks for something else. It can be the
/// person's files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TakesAlong {
    /// The calls, oldest first.
    pub calls: Vec<Carried>,
    /// How many of their results a line stands for, because all of them
    /// are too much for a case.
    pub replaced: usize,
}

impl TakesAlong {
    fn of(record: &RunRecord) -> Result<Self, CaseError> {
        let options = CaseOptions::new().earlier_calls(EarlierCalls::Keep);
        let made = Case::from_record(record, options)?;
        Ok(Self {
            calls: made.carries(),
            replaced: made.results_replaced,
        })
    }

    /// How many bytes the calls come to.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.calls.iter().map(|call| call.bytes).sum()
    }
}

/// Why the engine did not do what it was asked.
#[derive(Clone, Debug, PartialEq)]
pub enum Not {
    /// It says why.
    Because(CasesErrorKind),
    /// It did not answer, and why. What it was asked for may be done all
    /// the same.
    Unheard(Arc<str>),
}

impl Not {
    fn heard(error: &AskError) -> Self {
        tracing::warn!(%error, "the engine did not answer about a case");
        Self::Unheard(Arc::from(error.to_string()))
    }
}

/// Checks the turns of one chat.
#[derive(Clone, Debug)]
pub struct Checker {
    desk: Desk,
    /// The conversation the chat is saved as.
    conversation: ConversationId,
}

impl Checker {
    /// The file the cases go to.
    #[must_use]
    pub const fn dataset(&self) -> &Arc<Path> {
        &self.desk.dataset
    }

    /// Whether a model may be asked for a check.
    #[must_use]
    pub const fn asks_a_model(&self) -> bool {
        self.desk.asks_a_model
    }

    /// Who runs the chat's turns again.
    #[must_use]
    pub const fn runner(&self) -> &Runner {
        &self.desk.runner
    }

    /// Finds out what running `turn` again `times` times would do, holding
    /// each answer to `expect`. Nothing is sent to a model.
    ///
    /// # Errors
    ///
    /// When it cannot be run again, and why.
    pub async fn plan(
        &self,
        turn: &Turn,
        times: usize,
        expect: Option<Expect>,
        now: Option<SentWith>,
    ) -> Result<Planned, NotPlanned> {
        let of = self.conversation.clone();
        let plan = self.desk.runner.plan(of, turn, times, expect, now).await?;
        let cases = CasesFile::of(self.dataset(), &plan.workspace).await;
        Ok(Planned { plan, cases })
    }

    /// Reads `turn`, or the last one on record. `None` when there is none.
    ///
    /// # Errors
    ///
    /// Says why when the record cannot be read, or the engine does not
    /// answer.
    pub async fn turn(&self, turn: Option<TurnId>) -> Result<Option<Turn>, Arc<str>> {
        let records = &self.desk.records;
        let of = self.conversation.clone();
        let read = match turn {
            Some(turn) => ReadRecord::of(of, turn),
            None => ReadRecord::last(of),
        };
        let read = records.ask_with_timeout(read, READ_WAIT).await;
        let read = read.map_err(|error| unread(&error))?.result;
        let Some(stored) = read.map_err(|why: RecordsError| Arc::from(why.to_string()))? else {
            return Ok(None);
        };
        if stored.running {
            return Err(Arc::from("the turn still runs"));
        }
        // Without these the page still has its turn.
        let beside = ReadContext::of(self.conversation.clone(), stored.turn.clone());
        let beside = records.ask_with_timeout(beside, READ_WAIT).await;
        let beside = beside.map_err(|error| unread(&error)).ok();
        let beside = beside.and_then(|read| read.at);
        let checks = ReadCheck::new(self.conversation.clone(), stored.turn.clone());
        let checks = self.desk.cases.ask_with_timeout(checks, READ_WAIT).await;
        let checks = checks.map_err(|error| unread(&error)).ok();
        let (message, earlier, later) =
            beside.map_or((None, None, None), |at| (at.message, at.earlier, at.later));
        Ok(Some(Turn {
            takes_along: TakesAlong::of(&stored.record),
            id: stored.turn,
            message,
            record: stored.record,
            earlier,
            later,
            checks: checks.and_then(|read| read.expect),
        }))
    }

    /// Asks a model what a right answer to the question of `turn` must
    /// have. That is a request of its own, which counts as every other.
    /// `asking` can give it up, which skips this request and no later one.
    ///
    /// # Errors
    ///
    /// When nothing was proposed, and why.
    pub async fn propose(&self, turn: TurnId, asking: Asking) -> Result<Proposal, Not> {
        if asking.given_up.is_cancelled() {
            return Err(Not::Because(CasesErrorKind::Skipped));
        }
        let propose = ProposeCheck::for_turn(self.conversation.clone(), turn);
        let skip = SkipCheck::new(self.conversation.clone()).only(propose.request.clone());
        let proposed = self.desk.cases.ask_with_timeout(propose, PROPOSE_WAIT);
        tokio::pin!(proposed);
        // The question is on its way before the skip can be: this looks at
        // it first.
        let proposed = tokio::select! {
            biased;
            proposed = &mut proposed => proposed,
            () = asking.given_up.cancelled() => {
                self.desk.cases.send(skip).await;
                tokio::time::timeout(READ_WAIT, proposed)
                    .await
                    .map_err(|_| Not::Because(CasesErrorKind::Skipped))?
            }
        };
        let proposed = proposed.map_err(|error| Not::heard(&error))?;
        proposed.result.map_err(|error| Not::Because(error.kind))
    }

    /// Keeps `turn` as a case with these checks. `earlier` says what becomes
    /// of the tool work before it, where there is any. A proposal that is
    /// open for the turn is over then, and gives the case its name.
    ///
    /// # Errors
    ///
    /// When it was not kept, and why.
    pub async fn keep(
        &self,
        turn: TurnId,
        with: &Expect,
        earlier: Option<EarlierCalls>,
    ) -> Result<Kept, Not> {
        let with =
            serde_json::to_value(with).map_err(|why| Not::Unheard(Arc::from(why.to_string())))?;
        let keep = KeepWritten::for_turn(self.conversation.clone(), turn, with);
        let keep = match earlier {
            Some(earlier) => keep.earlier_calls(earlier),
            None => keep,
        };
        let kept = self.desk.cases.ask_with_timeout(keep, KEEP_WAIT).await;
        let kept = kept.map_err(|error| Not::heard(&error))?;
        kept.result.map_err(|error| Not::Because(error.kind))
    }
}

fn unread(error: &AskError) -> Arc<str> {
    tracing::warn!(%error, "the engine did not say what is on record");
    Arc::from(error.to_string())
}

#[cfg(test)]
mod tests {
    use acton_reactive::prelude::runtime::mpsc;
    use acton_reactive::prelude::runtime::time::timeout;

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(20);

    /// Stands in for the engine's cases, and never has an answer.
    #[acton_actor]
    struct Asked {
        /// Kept, so that who asked goes on waiting.
        owed: Vec<OutboundEnvelope>,
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_model_is_asked_for_a_check_when_nobody_waits_for_it() -> anyhow::Result<()> {
        let mut app = ActonApp::launch_async().await;
        let (said, mut hears) = mpsc::unbounded_channel();
        let skips = said.clone();
        let mut cases = app.new_actor::<Asked>();
        cases
            .mutate_on_sync::<ProposeCheck>(move |actor, ctx| {
                actor.model.owed.push(ctx.reply_envelope());
                // The test reads it as long as it runs.
                let _ = said.send(("ask", Some(ctx.message().request.clone())));
            })
            .mutate_on_sync::<SkipCheck>(move |_, ctx| {
                let _ = skips.send(("skip", ctx.message().request.clone()));
            });
        let cases = cases.start().await;
        let checker = Checker {
            desk: Desk {
                cases: cases.clone(),
                records: cases.clone(),
                dataset: Arc::from(Path::new(DATASET)),
                asks_a_model: true,
                runner: Runner { runs: cases },
            },
            conversation: ConversationId::new(),
        };
        let stopping = CancellationToken::new();
        let asking = Asking::until(&stopping);
        let asked = tokio::spawn(async move { checker.propose(TurnId::new(), asking).await });

        let Some(("ask", request)) = timeout(PATIENCE, hears.recv()).await? else {
            anyhow::bail!("the model was to be asked first");
        };
        stopping.cancel();

        let then = timeout(PATIENCE, hears.recv()).await?;
        assert_eq!(then, Some(("skip", request)));
        asked.abort();
        app.shutdown_all().await
    }
}
