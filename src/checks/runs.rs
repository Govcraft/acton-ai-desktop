//! Running a turn again, to see how often its answer comes out right.
//!
//! The engine makes the runs ([`RunsAgain`]) from the record of the turn,
//! each on a copy of the files and with a record of its own. It plans them
//! first, and nothing is sent to a model before the person has seen the
//! plan and said yes to what it asks for. What is here starts that for a
//! chat's engine and asks it for plans.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::again::{
    AgainErrorKind, NeedsYes, PlanRuns, RunPlan, RunsAgain, RunsConfig, SentWith, StartRuns,
    StopRuns,
};
use acton_ai::case::Expect;
use acton_ai::config::ActonAIConfig;
use acton_ai::facade::ActonAIBuilder;
use acton_ai::prelude::ActonAI;
use acton_ai::session::next::NotSaid;
use acton_ai::types::{BatchId, ConversationId};
use acton_reactive::prelude::runtime::sync::CancellationToken;
use acton_reactive::prelude::*;

use super::Turn;

/// How long the engine gets to plan runs. It copies the project's files
/// once to find out what the runs can do, and a project can be large.
const PLAN_WAIT: Duration = Duration::from_secs(600);

/// Puts into a builder what a configuration can't say.
type Adds = dyn Fn(ActonAIBuilder) -> ActonAIBuilder + Send + Sync;

/// What the runs of a chat are launched with: what its engine was.
#[derive(Clone)]
pub struct LaunchedWith {
    /// The engine's configuration.
    pub config: ActonAIConfig,
    /// The file that was read from.
    pub file: Option<PathBuf>,
    /// Adds the models that are not in the configuration.
    pub adds: Arc<Adds>,
}

impl fmt::Debug for LaunchedWith {
    /// Not derived: a configuration can hold a provider's key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaunchedWith")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

/// Where the runs of the chats go, and how much room they get.
#[derive(Clone, Debug)]
pub struct Shelf {
    /// The folder.
    pub folder: PathBuf,
    /// The most all of them may take, in MB. 0 for no limit.
    pub limit_mb: u64,
}

/// Why there is no plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotPlanned {
    /// The engine says why.
    Because(AgainErrorKind),
    /// The chat could not say how it is set now, which the runs were to be
    /// compared with, and why.
    Unsaid(NotSaid),
    /// It did not answer, and why.
    Unheard(Arc<str>),
}

/// The engine's actor that makes the runs of a chat.
#[derive(Clone, Debug)]
pub struct Runner {
    pub(super) runs: ActorHandle,
}

impl Runner {
    /// Starts it beside `ai`.
    pub(super) async fn start(ai: &ActonAI, with: LaunchedWith, shelf: Shelf) -> Self {
        let LaunchedWith { config, file, adds } = with;
        let how = RunsConfig::new(shelf.folder, config)
            .with_limit_mb(shelf.limit_mb)
            .building(move |builder| adds(builder));
        let how = match file {
            Some(file) => how.config_file(file),
            None => how,
        };
        Self {
            runs: RunsAgain::start(ai, how).await,
        }
    }

    /// Finds out what running `turn` again would do. No model is asked.
    ///
    /// With `now`, which is how the chat is set, there are as many runs that
    /// are sent the turn that way, to compare the two.
    pub(super) async fn plan(
        &self,
        conversation: ConversationId,
        turn: &Turn,
        times: usize,
        expect: Option<Expect>,
        now: Option<SentWith>,
    ) -> Result<RunPlan, NotPlanned> {
        let workspace = worked_in(turn).await.map_err(NotPlanned::Because)?;
        let record = Arc::clone(&turn.record);
        let plan = PlanRuns::new(conversation, turn.id.clone(), record, workspace, times);
        let plan = plan.checking(expect);
        let plan = match now {
            Some(now) => plan.compared_with(now),
            None => plan,
        };
        let planned = self.runs.ask_with_timeout(plan, PLAN_WAIT).await;
        let planned = planned.map_err(|error| {
            tracing::warn!(%error, "the engine did not say what running a turn again would do");
            NotPlanned::Unheard(Arc::from(error.to_string()))
        })?;
        planned
            .result
            .map_err(|error| NotPlanned::Because(error.kind))
    }

    /// Starts the runs that were planned as `batch`. The person has said
    /// yes to `agreed`, and to nothing else. `front` is answered, and hears
    /// of every run after that.
    ///
    /// A plan that compares needs `now`: the engine starts nothing when the
    /// chat is set otherwise than the plan says.
    ///
    /// The runs end with the front, which `stopping` says: they would ask a
    /// model for nobody. Runs that are over by then are left as they are.
    pub fn begin(
        &self,
        batch: BatchId,
        agreed: Vec<NeedsYes>,
        now: Option<SentWith>,
        front: &ActorHandle,
        stopping: CancellationToken,
    ) {
        let start = StartRuns::new(batch.clone(), front).agreeing_to(agreed);
        let start = match now {
            Some(now) => start.set_as(now),
            None => start,
        };
        let runs = front.create_envelope(Some(self.runs.reply_address()));
        drop(front.tracker().spawn(async move {
            runs.send(start).await;
            stopping.cancelled().await;
            runs.send(StopRuns::new(batch)).await;
        }));
    }

    /// Stops the runs of `batch`. What they had not answered is lost.
    pub fn stop(&self, batch: BatchId, front: &ActorHandle) {
        let runs = front.create_envelope(Some(self.runs.reply_address()));
        drop(front.tracker().spawn(async move {
            runs.send(StopRuns::new(batch)).await;
        }));
    }
}

/// The folder the tools of `turn` worked in, which its runs get copies of.
async fn worked_in(turn: &Turn) -> Result<PathBuf, AgainErrorKind> {
    let folder = turn.record.meta["settings"]["workspace"].as_str();
    let workspace = PathBuf::from(folder.ok_or(AgainErrorKind::NoWorkspace)?);
    match tokio::fs::metadata(&workspace).await {
        Ok(found) if found.is_dir() => Ok(workspace),
        _ => Err(AgainErrorKind::WorkspaceGone { workspace }),
    }
}

#[cfg(test)]
mod tests {
    use acton_reactive::prelude::runtime::mpsc;
    use acton_reactive::prelude::runtime::time::timeout;

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(20);

    #[acton_actor]
    struct Anyone;

    #[tokio::test(flavor = "multi_thread")]
    async fn runs_are_stopped_when_there_is_no_front_for_them_any_more() -> anyhow::Result<()> {
        let mut app = ActonApp::launch_async().await;
        let (said, mut hears) = mpsc::unbounded_channel();
        let stops = said.clone();
        let mut runs = app.new_actor::<Anyone>();
        runs.mutate_on_sync::<StartRuns>(move |_, ctx| {
            // The test reads it as long as it runs.
            let _ = said.send(("start", ctx.message().batch.clone()));
        })
        .mutate_on_sync::<StopRuns>(move |_, ctx| {
            let _ = stops.send(("stop", ctx.message().batch.clone()));
        });
        let runner = Runner {
            runs: runs.start().await,
        };
        let front = app.new_actor::<Anyone>().start().await;
        let stopping = CancellationToken::new();
        let batch = BatchId::new();

        runner.begin(batch.clone(), Vec::new(), None, &front, stopping.clone());
        let first = timeout(PATIENCE, hears.recv()).await?;
        assert_eq!(first, Some(("start", batch.clone())));
        assert!(hears.try_recv().is_err(), "nobody stopped them yet");
        stopping.cancel();

        let then = timeout(PATIENCE, hears.recv()).await?;
        assert_eq!(then, Some(("stop", batch)));
        app.shutdown_all().await
    }
}
