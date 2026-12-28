//! The actor a front end has the kept questions asked through.
//!
//! It never waits in a handler. The engine prepares and runs the asking and
//! reports each answer as a message. The task that prepared it keeps hold of
//! it, and is waited for when this actor stops, so nothing goes on asking a
//! model after the chat it was started from is gone, and all of it is down
//! before the engine whose books it counts on.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::audit::ContextSource;
use acton_ai::config::{ActonAIConfig, CliFileConfig};
use acton_ai::eval::{
    DatasetFile, EvalSetup, Evaluation, EvaluationEnding, EvaluationError, EvaluationOver,
    EvaluationStarted, StartEvaluation, StopEvaluation, TrialFinished, TrialStarted,
};
use acton_ai::instructions::{AgentInstructions, InForceNow};
use acton_ai::job::{JobOverrides, JobSetup};
use acton_ai::llm::SamplingParams;
use acton_ai::prelude::ActonAI;
use acton_ai::project::Project;
use acton_ai::providers::ProviderLocation;
use acton_ai::record::{ContextAt, RunRecord};
use acton_ai::types::{EvalId, TurnId};
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{CancellationToken, watch};
use acton_reactive::prelude::*;
use anyhow::Context as _;

use super::came::{self, Trial};
use super::shelf::{self, Earlier, Shelf};
use super::state::{
    AskedAs, Choice, Effect, Ending, EvalsState, EvalsView, Event, Found, Over, Plan, Sent,
};
use crate::caps::{self, PaidBeside};
use crate::chat::state::{Answers, ChatView};
use crate::checks::DATASET;
use crate::checks::runs::LaunchedWith;
use crate::trust::Closed;

/// The engine's name for the chat among the jobs.
const CHAT: &str = "chat";

/// How many questions go at once to a model that is not on this machine.
/// One on this machine, or beside it, has its hands full with one.
const HOSTED_AT_ONCE: usize = 3;

/// How long the engine gets to say which `AGENTS.md` files are in force. It
/// reads them for it.
const IN_FORCE_WAIT: Duration = Duration::from_secs(2);

/// How long the tools of the questions that are being asked get to let go.
const LET_GO_WAIT: Duration = Duration::from_secs(5);

/// What a front end says about the kept questions.
#[acton_message]
pub enum Intent {
    /// The file with them may have changed.
    LookAgain,
    /// The person chose how to ask.
    Choose(Choice),
    /// They want to see what that would do. No model is asked for it.
    Plan,
    /// They said yes to this plan.
    Agree(EvalId),
    /// They want it to stop.
    Stop,
    /// They go back to choosing.
    Back,
    /// They look into this trial.
    Open(TurnId),
}

/// What travels from a front end to the actor.
#[derive(Debug)]
enum Inbound {
    Intent(Intent),
    /// The engine is stopping. Nothing after this is carried.
    Closed,
}

/// A front end's end for saying what the person does. Sending never waits.
#[derive(Clone, Debug)]
pub struct Intents(mpsc::UnboundedSender<Inbound>);

impl Intents {
    /// Sends an intent. Returns at once.
    pub fn send(&self, intent: Intent) {
        self.deliver(Inbound::Intent(intent));
    }

    /// Ends the queue: nothing sent after this is carried to the actor.
    pub(crate) fn close(&self) {
        self.deliver(Inbound::Closed);
    }

    fn deliver(&self, inbound: Inbound) {
        // An error means nobody listens: the actors have stopped.
        let _ = self.0.send(inbound);
    }
}

/// A front end's end for reading how it stands.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<EvalsView>);

impl Feed {
    /// How it stands now.
    #[must_use]
    pub fn latest(&mut self) -> EvalsView {
        self.0.borrow_and_update().clone()
    }

    /// Waits until something has changed since it was last read here.
    /// Returns `false` once nothing ever will again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// A front end's ends of the kept questions.
#[derive(Clone, Debug)]
pub struct EvalsBridge {
    /// Where it says what the person does.
    pub intents: Intents,
    /// Where it reads what there is.
    pub feed: Feed,
}

/// What asking the questions takes from the chat's engine.
#[derive(Clone)]
pub(crate) struct Kit {
    /// The engine, whose books and caps the answers count on.
    pub(crate) ai: ActonAI,
    /// What it was launched with.
    pub(crate) with: LaunchedWith,
    /// The project's folder, which the tools work in.
    pub(crate) folder: PathBuf,
    /// What no tool may reach.
    pub(crate) closed: Closed,
    /// What the chat tells its model, for asking as the chat would.
    pub(crate) prompt: Arc<str>,
    /// Which `AGENTS.md` files the person said yes to. `None` where the
    /// chat uses none.
    pub(crate) instructions: Option<ActorHandle>,
    /// How the chat stands, and so what answers in it.
    pub(crate) chat: watch::Receiver<ChatView>,
    /// The folder for the results of all projects. `None` where nothing is
    /// kept.
    pub(crate) results: Option<PathBuf>,
}

impl fmt::Debug for Kit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Kit")
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

/// What every incarnation of the actor is started with.
#[derive(Clone, Debug)]
struct Start {
    kit: Arc<Kit>,
    shelf: Option<Shelf>,
    jobs: Arc<[Arc<str>]>,
    feed: watch::Sender<EvalsView>,
}

/// What the engine prepared.
#[derive(Clone, Debug)]
struct Made {
    plan: Arc<Plan>,
    /// The engine's actor that asks the questions.
    asks: ActorHandle,
    /// The `AGENTS.md` files the model is told, as the person agreed to
    /// them.
    told: Arc<[ContextSource]>,
}

/// What asking the questions would do, from the task that prepared it.
#[acton_message]
struct Prepared {
    attempt: u64,
    result: Result<Made, Arc<str>>,
}

/// Something the state is told, from the task that found it out.
#[acton_message]
struct FoundOut {
    event: Event,
}

/// The kept questions of one project, for one front end.
#[acton_actor(no_default)]
struct Desk {
    state: EvalsState,
    start: Option<Start>,
    /// What was prepared last.
    made: Option<Made>,
    /// Has the task that prepared it let go of it.
    holding: CancellationToken,
    /// Says to this incarnation's tasks that it is stopping.
    stopping: CancellationToken,
}

impl Default for Desk {
    fn default() -> Self {
        let stopping = CancellationToken::new();
        Self {
            state: EvalsState::default(),
            start: None,
            made: None,
            holding: stopping.child_token(),
            stopping,
        }
    }
}

/// An actor that is cut off never gets to `before_stop`, and a model that is
/// asked for nobody still costs money.
impl Drop for Desk {
    fn drop(&mut self) {
        self.stopping.cancel();
    }
}

/// Starts what a front end has the kept questions of the kit's project
/// asked through.
///
/// # Errors
///
/// Fails if the project cannot be found or the actor does not start.
pub(crate) async fn start(
    runtime: &ActorRuntime,
    supervisor: &SupervisorHandle,
    kit: Kit,
) -> anyhow::Result<EvalsBridge> {
    let project =
        Project::of_folder(&kit.folder).context("the project's folder could not be found")?;
    let results = kit.results.as_deref();
    let shelf = results.map(|all| Shelf::of_project(all, &project.key()));
    let jobs = jobs_of(&kit.with.config);
    let publish = watch::Sender::new(EvalsState::with_jobs(Arc::clone(&jobs)).view());
    let feed = Feed(publish.subscribe());
    let start = Start {
        kit: Arc::new(kit),
        shelf,
        jobs,
        feed: publish,
    };
    let config =
        ActorConfig::for_supervised_child("evals", (**supervisor).clone(), Some(runtime.broker()))
            .context("what asks the kept questions could not be named")?;
    let desk = supervisor
        .supervise_with::<Desk, _>(runtime, config, move |actor| configure(actor, &start))
        .await
        .context("what asks the kept questions did not start")?;
    let (intents, inlet) = mpsc::unbounded_channel();
    // Tracked by the supervisor, so it is part of its shutdown.
    drop(supervisor.tracker().spawn(carry(inlet, desk)));
    let intents = Intents(intents);
    // Whether there is anything to ask shows before anyone asks for it.
    intents.send(Intent::LookAgain);
    Ok(EvalsBridge { intents, feed })
}

/// The jobs of the setup by name. One that goes by the chat's own name is
/// left out: the questions asked as the chat would ask them go by it.
fn jobs_of(config: &ActonAIConfig) -> Arc<[Arc<str>]> {
    let mut names: Vec<Arc<str>> = config
        .jobs
        .iter()
        .flat_map(|jobs| jobs.keys())
        .filter(|name| *name != CHAT)
        .map(|name| Arc::from(name.as_str()))
        .collect();
    names.sort_unstable();
    Arc::from(names)
}

/// Carries what the person does from the queue to the actor, until the
/// queue is closed. It follows the actor across a restart.
async fn carry(mut inlet: mpsc::UnboundedReceiver<Inbound>, desk: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match desk.current() {
            Some(desk) => desk.send(intent).await,
            None => tracing::warn!("no actor is running to take what was said about a question"),
        }
    }
}

/// Sets up the actor. The supervisor calls this for every incarnation. What
/// an earlier one had asked went down with it, so nothing is carried over.
fn configure(desk: &mut ManagedActor<Idle, Desk>, start: &Start) {
    desk.model.state = EvalsState::with_jobs(Arc::clone(&start.jobs));
    start.feed.send_replace(desk.model.state.view());
    desk.model.start = Some(start.clone());

    desk.mutate_on::<Intent>(|actor, ctx| {
        let event = match ctx.message().clone() {
            Intent::LookAgain => Event::LookAgain,
            Intent::Choose(choice) => Event::Chose(choice),
            Intent::Plan => Event::PlanWanted,
            Intent::Agree(id) => Event::Agreed(id),
            Intent::Stop => Event::StopWanted,
            Intent::Back => Event::Back,
            Intent::Open(run) => Event::Opened(run),
        };
        advance(actor, event);
        Reply::ready()
    })
    .mutate_on::<FoundOut>(|actor, ctx| {
        advance(actor, ctx.message().event.clone());
        Reply::ready()
    })
    .mutate_on::<Prepared>(|actor, ctx| {
        let Prepared { attempt, result } = ctx.message().clone();
        // One that another took the place of is let go of already. It must
        // not push out what the person sees now.
        if !actor.model.state.awaits(attempt) {
            return Reply::ready();
        }
        let planned = result.map(|made| {
            let plan = Arc::clone(&made.plan);
            actor.model.made = Some(made);
            plan
        });
        advance(actor, Event::Planned(attempt, planned));
        Reply::ready()
    })
    .mutate_on::<EvaluationStarted>(|actor, ctx| {
        let EvaluationStarted { id, result, .. } = ctx.message().clone();
        advance(
            actor,
            match result {
                Ok(()) => Event::Begun(id),
                Err(error) => Event::NotBegun(id, Arc::from(error.to_string())),
            },
        );
        Reply::ready()
    })
    .mutate_on::<TrialStarted>(|actor, ctx| {
        let TrialStarted {
            id,
            case,
            trial,
            run,
            record,
            ..
        } = ctx.message().clone();
        let trial = Trial {
            number: trial,
            run: Some(run),
            record,
            ..Trial::default()
        };
        let case = Arc::from(case);
        advance(actor, Event::TrialBegan { id, case, trial });
        Reply::ready()
    })
    .mutate_on::<TrialFinished>(|actor, ctx| {
        let TrialFinished {
            id, case, result, ..
        } = ctx.message().clone();
        let (case, result) = (Arc::from(case), Arc::new(result));
        advance(actor, Event::TrialEnded { id, case, result });
        Reply::pending(paid_beside(actor))
    })
    .mutate_on::<EvaluationOver>(|actor, ctx| {
        let over = ctx.message();
        let id = over.id.clone();
        let over = Over {
            ending: ended(&over.ending),
            results: Some(over.results.clone()),
            file: over.file.clone(),
            not_written: over.not_written.as_deref().map(Arc::from),
        };
        advance(actor, Event::Ended(id, Arc::new(over)));
        Reply::pending(paid_beside(actor))
    });

    desk.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
}

/// Says to whoever shows what is left of the caps that there is less now.
fn paid_beside(
    actor: &ManagedActor<Started, Desk>,
) -> impl Future<Output = ()> + Send + Sync + 'static {
    let broker = actor.broker().clone();
    async move { broker.broadcast(PaidBeside).await }
}

fn ended(ending: &EvaluationEnding) -> Ending {
    match ending {
        EvaluationEnding::Finished => Ending::Finished,
        EvaluationEnding::Capped(cap) => Ending::Capped(Arc::from(cap.to_string())),
        // Whatever else ends it is not the questions all being asked.
        _ => Ending::Stopped,
    }
}

/// Feeds one event to the state, publishes the result and starts what the
/// event calls for.
fn advance(actor: &mut ManagedActor<Started, Desk>, event: Event) {
    let effect = actor.model.state.apply(event);
    let Some(start) = actor.model.start.clone() else {
        return;
    };
    start.feed.send_replace(actor.model.state.view());
    match effect {
        Some(Effect::Look) => find_out(actor, async move { Event::Looked(look(&start.kit).await) }),
        Some(Effect::Prepare(attempt, choice)) => {
            let_go(actor);
            start_preparing(actor, start, attempt, choice);
        }
        Some(Effect::Check(id)) => {
            let told = made(actor, &id).map(|made| Arc::clone(&made.told));
            find_out(actor, async move {
                let holds = match told {
                    Some(told) => still_agreed(&start.kit, &told).await,
                    None => false,
                };
                Event::Checked(id, holds)
            });
        }
        Some(Effect::Begin(id)) => {
            let begin = StartEvaluation::new(actor.handle());
            tell(actor, &id, begin);
            watch_over(actor, id);
        }
        Some(Effect::Stop) => {
            if let Some(id) = actor.model.made.as_ref().map(|made| made.plan.id.clone()) {
                tell(actor, &id, StopEvaluation);
            }
        }
        Some(Effect::LetGo) => let_go(actor),
        Some(Effect::ReadSent(run, file)) => find_out(actor, async move {
            let sent = match read(file).await {
                Ok(record) => Sent::There(Arc::new(ContextAt::of(&run, &record))),
                Err(why) => Sent::Unreadable(why),
            };
            Event::SentRead(run, sent)
        }),
        Some(Effect::ReadRefused(run, file)) => find_out(actor, async move {
            let refused = match read(file).await {
                Ok(record) => came::refused(&record),
                Err(error) => {
                    tracing::warn!(%error, "whether calls were refused could not be read");
                    Arc::default()
                }
            };
            Event::RefusedRead(run, refused)
        }),
        None => {}
    }
}

/// Finds something out beside the actor and tells it.
fn find_out(
    actor: &ManagedActor<Started, Desk>,
    finds: impl Future<Output = Event> + Send + 'static,
) {
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let event = finds.await;
        back.send(FoundOut { event }).await;
    }));
}

/// What was prepared, if it is what goes by this name.
fn made<'a>(actor: &'a ManagedActor<Started, Desk>, id: &EvalId) -> Option<&'a Made> {
    let made = actor.model.made.as_ref()?;
    (made.plan.id == *id).then_some(made)
}

/// Tells the engine's actor something. What it answers comes here.
fn tell(actor: &ManagedActor<Started, Desk>, id: &EvalId, message: impl ActonMessage) {
    let Some(made) = made(actor, id) else {
        return;
    };
    let handle = actor.handle();
    let envelope = handle.create_envelope(Some(made.asks.reply_address()));
    drop(handle.tracker().spawn(async move {
        envelope.send(message).await;
    }));
}

/// Has the desk hear of it when what asks the questions goes down without
/// saying that it is over. It is watched until it is let go of.
fn watch_over(actor: &ManagedActor<Started, Desk>, id: EvalId) {
    let Some(made) = made(actor, &id) else {
        return;
    };
    let gone = made.asks.tracker();
    let let_go = actor.model.holding.clone();
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        tokio::select! {
            () = let_go.cancelled() => {}
            () = gone.wait() => {
                let event = Event::WentQuiet(id);
                back.send(FoundOut { event }).await;
            }
        }
    }));
}

/// Has the task that prepared the last asking shut it down.
fn let_go(actor: &mut ManagedActor<Started, Desk>) {
    actor.model.holding.cancel();
    actor.model.made = None;
}

/// Starts the task that prepares an asking, and keeps hold of it until it
/// is let go of.
fn start_preparing(
    actor: &mut ManagedActor<Started, Desk>,
    start: Start,
    attempt: u64,
    choice: Choice,
) {
    actor.model.holding = actor.model.stopping.child_token();
    let let_go = actor.model.holding.clone();
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let (evaluation, made, folder) = match prepare(&start, &choice).await {
            Ok(prepared) => prepared,
            Err(why) => {
                let result = Err(why);
                back.send(Prepared { attempt, result }).await;
                return;
            }
        };
        let result = Ok(made);
        back.send(Prepared { attempt, result }).await;
        let_go.cancelled().await;
        shut_down(evaluation).await;
        if let Some(folder) = folder {
            put_away(folder).await;
        }
    }));
}

/// Stops whatever is still asked, and then what asked it.
async fn shut_down(evaluation: Evaluation) {
    if let Err(error) = evaluation.shutdown(LET_GO_WAIT).await.stopped {
        tracing::warn!(%error, "what asked the kept questions did not stop cleanly");
    }
}

/// Prepares asking the questions as they are chosen to be asked. No model
/// is asked for it.
async fn prepare(
    start: &Start,
    choice: &Choice,
) -> Result<(Evaluation, Made, Option<PathBuf>), Arc<str>> {
    let kit = &start.kit;
    let questions = match look(kit).await {
        Found::There(questions) => questions,
        Found::Unreadable(why) => return Err(why),
        Found::Nothing | Found::NotYet => {
            return Err(Arc::from("the project keeps no questions any more"));
        }
    };
    let job = match &choice.asked_as {
        AskedAs::Chat => CHAT,
        AskedAs::Job(name) => name,
    };
    let last = last(start, job, &questions).await;
    let folder = new_asking(start).await?;

    let answers = kit.chat.borrow().answers.clone();
    let asks = asks(&kit.with.config, choice, &answers);
    let location = kit
        .ai
        .provider_info(asks.unwrap_or_else(|| kit.ai.default_provider_name()))
        .map_or(ProviderLocation::Unknown, |provider| provider.location);
    let at_once = at_once(&location);
    let setup = {
        let setup = EvalSetup::new(DatasetFile::clone(&questions))
            .trials(choice.times)
            .at_once(at_once);
        let baseline = last.as_ref().filter(|_| choice.compares);
        let setup = match baseline.and_then(|last| last.as_baseline()) {
            Some(baseline) => setup.baseline(baseline),
            None => setup,
        };
        match &folder {
            Some(folder) => setup.out(folder),
            None => setup,
        }
    };
    let ready = with_agreed(kit, |told| {
        (job_setup(kit, choice, &answers, told), setup.clone())
    })
    .await;
    let (evaluation, told, leaves_out) = match ready {
        Ok(ready) => ready,
        Err(error) => {
            if let Some(folder) = folder {
                put_away(folder).await;
            }
            return Err(Arc::from(error.to_string()));
        }
    };
    let facts = evaluation.facts();
    let plan = Plan {
        id: evaluation.id().clone(),
        questions,
        works_in: (!facts.tools.is_empty()).then(|| facts.workspace.clone()),
        notices: evaluation.notices(),
        trials: evaluation.trials(),
        times: choice.times,
        at_once,
        location,
        priced: kit.ai.is_priced(&facts.provider),
        left: left_of_the_cap(&kit.ai).await,
        provider: Arc::from(facts.provider),
        model: facts.model.map(Arc::from),
        last,
        compares: choice.compares,
        leaves_out_instructions: leaves_out,
        keeps_results: folder.is_some(),
    };
    let made = Made {
        plan: Arc::new(plan),
        asks: evaluation.handle().clone(),
        told,
    };
    Ok((evaluation, made, folder))
}

/// What is left of the engine's spend cap, where it has one and says so.
async fn left_of_the_cap(ai: &ActonAI) -> Option<u64> {
    let spend = caps::spent(&caps::usage(ai).await?)?;
    spend.cap.map(|cap| cap.saturating_sub(spend.spent))
}

/// The provider that is asked, where the choice or the setup names one.
fn asks<'a>(config: &'a ActonAIConfig, choice: &Choice, answers: &'a Answers) -> Option<&'a str> {
    match &choice.asked_as {
        AskedAs::Chat => Some(&*answers.provider).filter(|name| !name.is_empty()),
        AskedAs::Job(name) => {
            let job = config.jobs.as_ref().and_then(|jobs| jobs.get(&**name));
            let named = job.and_then(|job| job.provider.as_deref());
            named.or(config.default_provider.as_deref())
        }
    }
}

/// How many questions a model there is asked at the same time.
const fn at_once(location: &ProviderLocation) -> usize {
    match location {
        ProviderLocation::Hosted { .. } => HOSTED_AT_ONCE,
        _ => 1,
    }
}

/// What the engine needs to ask the questions. `told` says whether the
/// model is told what the `AGENTS.md` files say.
fn job_setup(kit: &Kit, choice: &Choice, answers: &Answers, told: bool) -> JobSetup {
    let LaunchedWith { config, file, adds } = kit.with.clone();
    let name = match &choice.asked_as {
        AskedAs::Chat => CHAT,
        AskedAs::Job(name) => name,
    };
    let config = arranged(config, &choice.asked_as, &kit.prompt, told);
    let setup = JobSetup::new(config, name, &kit.folder).building(move |builder| adds(builder));
    let setup = match choice.asked_as {
        AskedAs::Chat => setup.overriding(as_the_chat(answers)),
        AskedAs::Job(_) => setup,
    };
    let setup = match file {
        Some(file) => setup.settings_file(file),
        None => setup,
    };
    let Closed { sign_ins, own } = kit.closed.clone();
    let setup = own.into_iter().fold(setup, JobSetup::own_files);
    sign_ins.into_iter().fold(setup, JobSetup::sign_in)
}

/// The setup's configuration as it is for one asking.
fn arranged(
    mut config: ActonAIConfig,
    asked_as: &AskedAs,
    prompt: &str,
    told: bool,
) -> ActonAIConfig {
    let cli = config.cli.get_or_insert_with(CliFileConfig::default);
    if !told {
        cli.agents_md = Some(false);
    }
    if *asked_as == AskedAs::Chat {
        cli.default_system_prompt = Some(prompt.to_owned());
        // A job by that name would be asked in the chat's place.
        if let Some(jobs) = &mut config.jobs {
            jobs.remove(CHAT);
        }
    }
    config
}

/// What the chat asks its model for, over what the setup says.
fn as_the_chat(answers: &Answers) -> JobOverrides {
    let sampling = SamplingParams {
        reasoning_effort: answers.effort,
        temperature: answers.temperature.map(crate::number::Finite::get),
        ..SamplingParams::default()
    };
    let over = JobOverrides::default().sampling(sampling);
    if answers.provider.is_empty() {
        over
    } else {
        over.provider(&*answers.provider)
    }
}

/// Prepares it with the `AGENTS.md` files that the person said yes to, or
/// with none. The engine reads the files itself, so whether what it read is
/// what they agreed to is looked at afterwards.
///
/// With it come the files the model is told, and whether there is one that
/// it is not.
async fn with_agreed(
    kit: &Kit,
    setups: impl Fn(bool) -> (JobSetup, EvalSetup),
) -> Result<(Evaluation, Arc<[ContextSource]>, bool), EvaluationError> {
    let agreed = in_force(kit).await;
    if !agreed.is_empty() {
        let (job, setup) = setups(true);
        let evaluation = Evaluation::prepare_beside(job, setup, &kit.ai).await?;
        let told = evaluation.facts().instruction_files;
        if same(&told, &agreed) {
            return Ok((evaluation, Arc::from(told), false));
        }
        shut_down(evaluation).await;
    }
    let (job, setup) = setups(false);
    let evaluation = Evaluation::prepare_beside(job, setup, &kit.ai).await?;
    Ok((evaluation, Arc::default(), has_instructions(kit).await))
}

/// The `AGENTS.md` files the person said yes to, as they are now. None when
/// the engine does not say in time.
async fn in_force(kit: &Kit) -> Vec<ContextSource> {
    let Some(files) = &kit.instructions else {
        return Vec::new();
    };
    match files.ask_with_timeout(InForceNow, IN_FORCE_WAIT).await {
        Ok(said) => said.in_force.sources,
        Err(error) => {
            tracing::warn!(%error, "which AGENTS.md files are in force was not said");
            Vec::new()
        }
    }
}

/// Whether the files the model would be told are still the ones the person
/// said yes to.
async fn still_agreed(kit: &Kit, told: &[ContextSource]) -> bool {
    told.is_empty() || same(told, &in_force(kit).await)
}

/// Whether two lists name the same files with the same text.
fn same(one: &[ContextSource], other: &[ContextSource]) -> bool {
    one.len() == other.len() && one.iter().all(|source| other.contains(source))
}

/// Whether there is an `AGENTS.md` that the chat would use.
async fn has_instructions(kit: &Kit) -> bool {
    if kit.instructions.is_none() {
        return false;
    }
    let folder = kit.folder.clone();
    beside(move || {
        AgentInstructions::discover(&folder).is_ok_and(|found| !found.context_sources().is_empty())
    })
    .await
    .unwrap_or_default()
}

/// Reads the file with the project's kept questions.
async fn look(kit: &Kit) -> Found {
    let file = kit.folder.join(DATASET);
    beside(move || found(&file))
        .await
        .unwrap_or_else(Found::Unreadable)
}

fn found(file: &Path) -> Found {
    if !file.exists() {
        return Found::Nothing;
    }
    match DatasetFile::read(file) {
        Ok(questions) if questions.dataset.cases.is_empty() => Found::Nothing,
        Ok(questions) => Found::There(Arc::new(questions)),
        Err(error) => Found::Unreadable(Arc::from(error.to_string())),
    }
}

/// The last asking the next one can be compared with.
async fn last(start: &Start, job: &str, questions: &Arc<DatasetFile>) -> Option<Arc<Earlier>> {
    let shelf = start.shelf.clone()?;
    let (job, questions) = (job.to_owned(), Arc::clone(questions));
    let last = beside(move || {
        let cases = questions.dataset.cases.iter();
        let cases: Vec<&str> = cases.map(|case| case.id.as_str()).collect();
        shelf.last(&job, &cases)
    });
    last.await.ok()?.map(Arc::new)
}

/// Makes the folder for the results of an asking, where they are kept.
async fn new_asking(start: &Start) -> Result<Option<PathBuf>, Arc<str>> {
    let Some(shelf) = start.shelf.clone() else {
        return Ok(None);
    };
    beside(move || shelf.new_asking())
        .await?
        .map(Some)
        .map_err(|error| Arc::from(format!("no folder could be made for the results: {error}")))
}

/// Takes the folder away again if nothing was written into it.
async fn put_away(folder: PathBuf) {
    // Whether it could be is said where it is tried.
    let _ = beside(move || shelf::put_away(&folder)).await;
}

/// Reads the record of a trial.
async fn read(file: PathBuf) -> Result<RunRecord, Arc<str>> {
    beside(move || {
        let bytes = std::fs::read(&file).map_err(|error| Arc::from(error.to_string()))?;
        serde_json::from_slice(&bytes).map_err(|error| Arc::from(error.to_string()))
    })
    .await?
}

/// Does what waits for a disk where that holds nothing up.
async fn beside<T: Send + 'static>(
    does: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Arc<str>> {
    tokio::task::spawn_blocking(does)
        .await
        .map_err(|error| Arc::from(error.to_string()))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use acton_reactive::prelude::runtime::time::timeout;

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(20);

    #[acton_actor]
    struct Worker;

    #[acton_message]
    struct WatchOver;

    #[tokio::test(flavor = "multi_thread")]
    async fn the_desk_hears_of_it_when_what_asks_goes_down_without_a_word() -> anyhow::Result<()> {
        let mut app = ActonApp::launch_async().await;
        let asks = app.new_actor::<Worker>().start().await;
        let plan = super::super::state::tests::plan(&["a"]);
        let id = plan.id.clone();
        let mut desk = app.new_actor::<Desk>();
        desk.model.made = Some(Made {
            plan,
            asks: asks.clone(),
            told: Arc::default(),
        });
        let (heard, mut hears) = mpsc::unbounded_channel();
        desk.mutate_on::<WatchOver>(|actor, _| {
            let id = actor.model.made.as_ref().map(|made| made.plan.id.clone());
            watch_over(actor, id.expect("something was prepared"));
            Reply::ready()
        })
        .mutate_on::<FoundOut>(move |_, ctx| {
            // The test reads it as long as it runs.
            let _ = heard.send(ctx.message().event.clone());
            Reply::ready()
        });
        let desk = desk.start().await;
        desk.send(WatchOver).await;

        asks.stop().await?;

        let event = timeout(PATIENCE, hears.recv()).await?;
        assert!(matches!(event, Some(Event::WentQuiet(quiet)) if quiet == id));
        app.shutdown_all().await
    }

    /// Cuts a desk off for real: as a supervisor that cannot keep its worker
    /// running it cancels itself, and gets to none of its last words.
    #[tokio::test(flavor = "multi_thread")]
    async fn what_is_asked_is_let_go_of_when_the_desk_is_cut_off() -> anyhow::Result<()> {
        let mut app = ActonApp::launch_async().await;
        let config = ActorConfig::new_with_name("desk")?
            .with_supervision_strategy(SupervisionStrategy::OneForOne)
            .with_escalation(Escalation::StopSupervisor);
        let mut desk = app.new_supervisor_with_config::<Desk>(config);
        let holding = desk.model.holding.clone();
        let (last_words, had_them) = watch::channel(false);
        desk.before_stop(move |_| {
            last_words.send_replace(true);
            Reply::ready()
        });
        let desk = desk.start().await;
        let config = ActorConfig::for_supervised_child("worker", (*desk).clone(), None)?
            .with_restart_policy(RestartPolicy::Permanent)
            .with_restart_limiter(RestartLimiterConfig {
                max_restarts: 0,
                ..RestartLimiterConfig::default()
            });
        let mut worker = desk
            .supervise_with::<Worker, _>(&app, config, |_| {})
            .await?;
        let running = timeout(PATIENCE, worker.wait_running()).await??;
        assert!(!holding.is_cancelled());

        running.stop().await?;

        timeout(PATIENCE, holding.cancelled()).await?;
        assert!(!*had_them.borrow(), "it was to be cut off");
        app.shutdown_all().await
    }
}
