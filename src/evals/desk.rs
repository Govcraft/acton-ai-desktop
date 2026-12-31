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
use std::time::{Duration, Instant};

use acton_ai::audit::ContextSource;
use acton_ai::config::{ActonAIConfig, CliFileConfig};
use acton_ai::eval::{
    Candidate, CandidateFacts, CandidateOver, CandidateStarted, DatasetFile, EvalSetup, Evaluation,
    EvaluationEnding, EvaluationOver, EvaluationStarted, EvaluationWaits, Lineup, LineupOver,
    LineupSetup, LineupStarted, StartEvaluation, StartLineup, StopEvaluation, StopLineup,
    TrialFinished, TrialPutBack, TrialStarted, TrialUnanswered,
};
use acton_ai::instructions::{AgentInstructions, InForce, InForceNow};
use acton_ai::job::{JobFacts, JobOverrides, JobSetup};
use acton_ai::llm::SamplingParams;
use acton_ai::prelude::ActonAI;
use acton_ai::project::Project;
use acton_ai::providers::ProviderLocation;
use acton_ai::record::{ContextAt, RunRecord};
use acton_ai::session::note::{self, AnsweredBy, NewPlace};
use acton_ai::types::TurnId;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{CancellationToken, watch};
use acton_reactive::prelude::*;
use anyhow::Context as _;

use super::came::{self, Slow, Trial};
use super::plan::{self, AskedAs, AskingId, Asks, Choice, Picked, Plan, Whom};
use super::shelf::{self, Earlier, Shelf};
use super::state::{
    Effect, Ending, EvalsState, EvalsView, Event, Found, Over, Results, Sent, Wait,
};
use crate::caps::{self, PaidBeside};
use crate::chat::state::Answers;
use crate::checks::DATASET;
use crate::checks::runs::LaunchedWith;
use crate::models::{self, Offer};
use crate::open_chats::Chats;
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
    /// They let the questions go to this new place.
    SendThere(NewPlace),
    /// They want the models at this place left out.
    LeaveOut(NewPlace),
    /// They said yes to this plan.
    Agree(AskingId),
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
    /// The chats of the engine. The questions are asked as the one in front
    /// would be: by what answers in it, and with the `AGENTS.md` files the
    /// person said yes to there.
    pub(crate) chats: Chats,
    /// The folder for the results of all projects. `None` where nothing is
    /// kept.
    pub(crate) results: Option<PathBuf>,
}

impl Kit {
    /// What answers in the chat in front.
    fn answers(&self) -> Answers {
        self.chats.front().answers()
    }

    /// What has that chat's `AGENTS.md` files. `None` where it uses none.
    fn instructions(&self) -> Option<ActorHandle> {
        self.chats.front().steered_by().cloned()
    }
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
    offers: Arc<[Offer]>,
    feed: watch::Sender<EvalsView>,
}

impl Start {
    /// Nothing known yet but what could ask and what could answer.
    fn nothing_known(&self) -> EvalsState {
        EvalsState::new(Arc::clone(&self.jobs), Arc::clone(&self.offers))
    }
}

/// What the engine prepared, for as long as it is held.
enum Held {
    One(Box<Evaluation>),
    Several(Box<Lineup>),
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
    let publish = watch::Sender::new(EvalsView::default());
    let feed = Feed(publish.subscribe());
    let start = Start {
        shelf,
        jobs,
        offers: offers_of(&kit),
        kit: Arc::new(kit),
        feed: publish,
    };
    start.feed.send_replace(start.nothing_known().view());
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

/// The models that can be compared: those of the setup that the engine has.
/// One that joined it later is not in the setup a comparison starts from.
fn offers_of(kit: &Kit) -> Arc<[Offer]> {
    let listed = kit.ai.providers();
    let offers = models::as_running(models::of_setup(&kit.with.config), &listed);
    let is_there = |offer: &Offer| listed.iter().any(|info| info.name == offer.provider);
    offers.into_iter().filter(is_there).collect()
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
    desk.model.state = start.nothing_known();
    start.feed.send_replace(desk.model.state.view());
    desk.model.start = Some(start.clone());

    desk.mutate_on::<Intent>(|actor, ctx| {
        let event = match ctx.message().clone() {
            Intent::LookAgain => Event::LookAgain,
            Intent::Choose(choice) => Event::Chose(begun(actor, choice)),
            Intent::Plan => Event::PlanWanted,
            Intent::SendThere(place) => Event::MaySend(place),
            Intent::LeaveOut(place) => Event::LeaveOut(place),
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
        advance(actor, started(id.into(), result));
        Reply::ready()
    })
    .mutate_on::<LineupStarted>(|actor, ctx| {
        let LineupStarted { id, result, .. } = ctx.message().clone();
        advance(actor, started(id.into(), result));
        Reply::ready()
    })
    .mutate_on::<CandidateStarted>(|actor, ctx| {
        advance(actor, Event::ModelBegan(ctx.message().evaluation.clone()));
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
    .mutate_on::<TrialPutBack>(|actor, ctx| {
        let TrialPutBack { id, case, run, .. } = ctx.message().clone();
        let case = Arc::from(case);
        advance(actor, Event::TrialPutBack { id, case, run });
        Reply::ready()
    })
    .mutate_on::<EvaluationWaits>(|actor, ctx| {
        let told = ctx.message();
        let wait = Wait {
            provider: Arc::from(told.provider.as_str()),
            // The engine counts from its message on.
            until: Instant::now() + told.time,
            number: told.wait,
            of: told.of,
        };
        advance(actor, Event::Waits(told.id.clone(), wait));
        Reply::ready()
    })
    .mutate_on::<TrialUnanswered>(|actor, ctx| {
        let told = ctx.message();
        let slow = Slow {
            after: told.after,
            limit: told.limit,
        };
        advance(actor, Event::TakesLong(told.run.clone(), slow));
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
            results: Some(Results::One(Box::new(over.results.clone()))),
            file: over.file.clone(),
            not_written: over.not_written.as_deref().map(Arc::from),
        };
        advance(actor, Event::Ended(id.into(), Arc::new(over)));
        Reply::pending(paid_beside(actor))
    })
    .mutate_on::<CandidateOver>(|actor, ctx| {
        let over = &ctx.message().over;
        let ended = Event::ModelEnded {
            id: over.id.clone(),
            file: over.file.clone(),
            not_written: over.not_written.as_deref().map(Arc::from),
        };
        advance(actor, ended);
        Reply::pending(paid_beside(actor))
    })
    .mutate_on::<LineupOver>(|actor, ctx| {
        let over = ctx.message();
        let id = over.id.clone();
        let over = Over {
            ending: if over.stopped {
                Ending::Stopped
            } else {
                Ending::Finished
            },
            results: Some(Results::Several(Box::new(over.results.clone()))),
            file: over.file.clone(),
            not_written: over.not_written.as_deref().map(Arc::from),
        };
        advance(actor, Event::Ended(id.into(), Arc::new(over)));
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

/// What became of having the questions asked.
fn started(id: AskingId, result: Result<(), impl fmt::Display>) -> Event {
    match result {
        Ok(()) => Event::Begun(id),
        Err(error) => Event::NotBegun(id, Arc::from(error.to_string())),
    }
}

/// The choice as the person starts with it: who turns to comparing models
/// finds the one there that answers now.
fn begun(actor: &ManagedActor<Started, Desk>, choice: Choice) -> Choice {
    let had_several = actor.model.state.compares_models();
    match &actor.model.start {
        Some(start) if choice.several && !had_several && choice.models.is_empty() => {
            let answers = start.kit.answers();
            let provider = alone(&start.kit, &choice, &answers);
            let picked = Picked {
                effort: match choice.asked_as {
                    AskedAs::Chat => answers.effort,
                    AskedAs::Job(_) => None,
                },
                provider: Arc::from(provider),
            };
            let is_offered = |offer: &Offer| *offer.provider == *picked.provider;
            let models = start.offers.iter().any(is_offered).then_some(picked);
            Choice {
                models: models.into_iter().collect(),
                ..choice
            }
        }
        _ => choice,
    }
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
            let desk = actor.handle();
            match &id {
                AskingId::One(_) => tell(actor, &id, StartEvaluation::new(desk)),
                AskingId::Several(_) => tell(actor, &id, StartLineup::new(desk)),
            }
            watch_over(actor, id);
        }
        Some(Effect::Stop) => {
            let asked = actor.model.made.as_ref().map(|made| made.plan.id.clone());
            match asked {
                Some(id @ AskingId::One(_)) => tell(actor, &id, StopEvaluation),
                Some(id @ AskingId::Several(_)) => tell(actor, &id, StopLineup),
                None => {}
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
fn made<'a>(actor: &'a ManagedActor<Started, Desk>, id: &AskingId) -> Option<&'a Made> {
    let made = actor.model.made.as_ref()?;
    (made.plan.id == *id).then_some(made)
}

/// Tells the engine's actor something. What it answers comes here.
fn tell(actor: &ManagedActor<Started, Desk>, id: &AskingId, message: impl ActonMessage) {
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
fn watch_over(actor: &ManagedActor<Started, Desk>, id: AskingId) {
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
        let (held, made, folder) = match prepare(&start, &choice).await {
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
        shut_down(held).await;
        if let Some(folder) = folder {
            put_away(folder).await;
        }
    }));
}

/// Stops whatever is still asked, and then what asked it.
async fn shut_down(held: Held) {
    let (usage, copies) = match held {
        Held::One(evaluation) => {
            let done = evaluation.shutdown(LET_GO_WAIT).await;
            (done.usage, done.copy_left)
        }
        Held::Several(lineup) => {
            let done = lineup.shutdown(LET_GO_WAIT).await;
            (done.usage, done.copies_left)
        }
    };
    if let Some(folder) = copies {
        let folder = folder.display();
        tracing::warn!(%folder, "copies of the project's files could not be removed");
    }
    if let Err(error) = usage.stopped {
        tracing::warn!(%error, "what asked the kept questions did not stop cleanly");
    }
}

/// Prepares asking the questions as they are chosen to be asked. No model
/// is asked for it.
async fn prepare(
    start: &Start,
    choice: &Choice,
) -> Result<(Held, Made, Option<PathBuf>), Arc<str>> {
    let kit = &start.kit;
    let questions = match look(kit).await {
        Found::There(questions) => questions,
        Found::Unreadable(why) => return Err(why),
        Found::Nothing | Found::NotYet => {
            return Err(Arc::from("the project keeps no questions any more"));
        }
    };
    let folder = new_asking(start).await?;
    let setup = EvalSetup::new(DatasetFile::clone(&questions)).trials(choice.times);
    let setup = match &folder {
        Some(folder) => setup.out(folder),
        None => setup,
    };
    let agreed = in_force(kit).await;
    let told: Arc<[ContextSource]> = Arc::from(agreed.sources.as_slice());
    let answers = kit.answers();
    let asking = Asking {
        start,
        choice,
        questions: &questions,
        job: job_setup(kit, choice, &answers).instructed_by(agreed),
        setup,
        answers,
    };
    let prepared = if choice.several {
        asking.several().await
    } else {
        asking.one().await
    };
    let ready = match prepared {
        Ok(ready) => ready,
        Err(why) => {
            if let Some(folder) = folder {
                put_away(folder).await;
            }
            return Err(why);
        }
    };
    let plan = Plan {
        id: ready.id,
        questions,
        whom: ready.whom,
        works_in: ready.has_tools.then(|| kit.folder.clone()),
        trials: ready.trials,
        times: choice.times,
        left: left_of_the_cap(&kit.ai).await,
        leaves_out_instructions: leaves_out(kit, &told).await,
        keeps_results: folder.is_some(),
    };
    let made = Made {
        plan: Arc::new(plan),
        asks: ready.asks,
        told,
    };
    Ok((ready.held, made, folder))
}

/// What an asking is prepared from.
struct Asking<'a> {
    start: &'a Start,
    choice: &'a Choice,
    questions: &'a Arc<DatasetFile>,
    job: JobSetup,
    setup: EvalSetup,
    /// What answers in the chat.
    answers: Answers,
}

/// What the engine says of what it prepared.
struct Ready {
    held: Held,
    id: AskingId,
    asks: ActorHandle,
    whom: Whom,
    trials: usize,
    has_tools: bool,
}

impl Asking<'_> {
    /// Has one model ready: the chat's, or that of the job.
    async fn one(self) -> Result<Ready, Arc<str>> {
        let kit = &self.start.kit;
        let compares = self.choice.compares;
        let provider = alone(kit, self.choice, &self.answers);
        let location = located(kit, &provider);
        let at_once = at_once(&location);
        let last = last(self.start, self.choice, self.questions, None).await;
        let baseline = last.as_ref().filter(|_| compares);
        let setup = self.setup.at_once(at_once);
        let setup = if self.choice.in_copies {
            setup.in_a_copy()
        } else {
            setup
        };
        let setup = match baseline.map(|last| last.baseline().clone()) {
            Some(baseline) => setup.baseline(baseline),
            None => setup,
        };
        let evaluation = Evaluation::prepare_beside(self.job, setup, &kit.ai)
            .await
            .map_err(|error| Arc::from(error.to_string()))?;
        let facts = evaluation.facts();
        let name = facts.model.as_deref().unwrap_or(&facts.provider);
        let model = Asks {
            id: evaluation.id().clone(),
            name: Arc::from(name),
            trials: evaluation.trials(),
            at_once,
            location,
            priced: kit.ai.is_priced(&facts.provider),
            provider: Arc::from(facts.provider.as_str()),
            model: facts.model.as_deref().map(Arc::from),
            last,
            new: None,
        };
        Ok(Ready {
            id: evaluation.id().clone().into(),
            asks: evaluation.handle().clone(),
            whom: Whom::One {
                model: Box::new(model),
                notices: evaluation.notices(),
                compares,
            },
            trials: evaluation.trials(),
            has_tools: !facts.tools.is_empty(),
            held: Held::One(Box::new(evaluation)),
        })
    }

    /// Has the picked models ready to answer side by side.
    async fn several(self) -> Result<Ready, Arc<str>> {
        let kit = &self.start.kit;
        // Those on this machine get one at a time from the engine.
        let setup = LineupSetup::new(self.setup.at_once(HOSTED_AT_ONCE));
        let setup = candidates(kit, &self.choice.models)
            .into_iter()
            .fold(setup, LineupSetup::candidate);
        let lineup = Lineup::prepare_beside(self.job, setup, &kit.ai)
            .await
            .map_err(|error| Arc::from(error.to_string()))?;
        let candidates = lineup.candidates();
        let provider = alone(kit, self.choice, &self.answers);
        let goes = kit.ai.provider_info(&provider);
        let goes = goes.map(|provider| AnsweredBy::of(&provider).place);
        let mut models = Vec::with_capacity(candidates.len());
        for facts in &candidates {
            let last = last(self.start, self.choice, self.questions, Some(&facts.job)).await;
            models.push(in_line(kit, facts, last, goes.as_ref()));
        }
        let temperature = match self.choice.asked_as {
            AskedAs::Chat => self.answers.temperature,
            AskedAs::Job(_) => None,
        };
        Ok(Ready {
            id: lineup.id().clone().into(),
            asks: lineup.handle().clone(),
            whom: Whom::Several {
                models,
                notices: lineup.notices().to_vec(),
                temperature,
            },
            trials: lineup.trials(),
            has_tools: candidates.iter().any(|facts| !facts.job.tools.is_empty()),
            held: Held::Several(Box::new(lineup)),
        })
    }
}

/// The picked models, each under a name of its own.
fn candidates(kit: &Kit, picked: &[Picked]) -> Vec<Candidate> {
    let served = |pick: &Picked| {
        let info = kit.ai.provider_info(&pick.provider);
        info.map_or_else(|| pick.provider.to_string(), |info| info.model)
    };
    let served: Vec<String> = picked.iter().map(served).collect();
    let each: Vec<_> = picked
        .iter()
        .zip(&served)
        .map(|(pick, model)| (&*pick.provider, model.as_str(), pick.effort))
        .collect();
    let names = plan::names(&each);
    names
        .iter()
        .zip(picked)
        .map(|(name, pick)| {
            let sampling = SamplingParams {
                reasoning_effort: pick.effort,
                ..SamplingParams::default()
            };
            Candidate::new(&**name)
                .provider(&*pick.provider)
                .sampling(sampling)
        })
        .collect()
}

/// One of several models, as the plan has it. `goes` is where the questions
/// go when one model answers them alone.
fn in_line(
    kit: &Kit,
    facts: &CandidateFacts,
    last: Option<Arc<Earlier>>,
    goes: Option<&note::Sent>,
) -> Asks {
    let provider = &facts.job.provider;
    let by = kit.ai.provider_info(provider);
    let by = by.map(|provider| AnsweredBy::of(&provider));
    Asks {
        id: facts.evaluation.clone(),
        name: Arc::from(facts.name.as_str()),
        provider: Arc::from(provider.as_str()),
        model: facts.job.model.as_deref().map(Arc::from),
        trials: facts.trials,
        at_once: facts.at_once,
        location: located(kit, provider),
        priced: kit.ai.is_priced(provider),
        last,
        new: by.and_then(|by| note::new_place(&by, goes)),
    }
}

/// Where a provider's model runs, as far as the engine knows.
fn located(kit: &Kit, provider: &str) -> ProviderLocation {
    let provider = kit.ai.provider_info(provider);
    provider.map_or(ProviderLocation::Unknown, |provider| provider.location)
}

/// The provider that answers when one model does.
fn alone(kit: &Kit, choice: &Choice, answers: &Answers) -> String {
    asks(&kit.with.config, choice, answers)
        .unwrap_or_else(|| kit.ai.default_provider_name())
        .to_owned()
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

/// What the engine needs to ask the questions, but for the `AGENTS.md`
/// files.
fn job_setup(kit: &Kit, choice: &Choice, answers: &Answers) -> JobSetup {
    let LaunchedWith { config, file, adds } = kit.with.clone();
    let name = job_of(choice);
    let config = arranged(config, &choice.asked_as, &kit.prompt);
    let setup = JobSetup::new(config, name, &kit.folder).building(move |builder| adds(builder));
    let setup = match choice.asked_as {
        AskedAs::Chat => setup.overriding(as_the_chat(choice, answers)),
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

/// The engine's name for what asks the questions.
fn job_of(choice: &Choice) -> &str {
    match &choice.asked_as {
        AskedAs::Chat => CHAT,
        AskedAs::Job(name) => name,
    }
}

/// The setup's configuration as it is for one asking.
fn arranged(mut config: ActonAIConfig, asked_as: &AskedAs, prompt: &str) -> ActonAIConfig {
    if *asked_as == AskedAs::Chat {
        let cli = config.cli.get_or_insert_with(CliFileConfig::default);
        cli.default_system_prompt = Some(prompt.to_owned());
        // A job by that name would be asked in the chat's place.
        if let Some(jobs) = &mut config.jobs {
            jobs.remove(CHAT);
        }
    }
    config
}

/// What the chat asks its model for, over what the setup says. Several
/// models are each asked for the effort they were picked with, so that none
/// answers with the chat's unsaid.
fn as_the_chat(choice: &Choice, answers: &Answers) -> JobOverrides {
    let sampling = SamplingParams {
        reasoning_effort: answers.effort.filter(|_| !choice.several),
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

/// The `AGENTS.md` files the person said yes to, as they are now. None when
/// the engine does not say in time.
async fn in_force(kit: &Kit) -> InForce {
    let Some(files) = kit.instructions() else {
        return InForce::default();
    };
    match files.ask_with_timeout(InForceNow, IN_FORCE_WAIT).await {
        Ok(said) => said.in_force,
        Err(error) => {
            tracing::warn!(%error, "which AGENTS.md files are in force was not said");
            InForce::default()
        }
    }
}

/// Whether the files the model would be told are still the ones the person
/// said yes to.
async fn still_agreed(kit: &Kit, told: &[ContextSource]) -> bool {
    told.is_empty() || same(told, &in_force(kit).await.sources)
}

/// Whether two lists name the same files with the same text.
fn same(one: &[ContextSource], other: &[ContextSource]) -> bool {
    one.len() == other.len() && one.iter().all(|source| other.contains(source))
}

/// Whether there is an `AGENTS.md` that the chat would use and that is none
/// of those the model is `told`.
async fn leaves_out(kit: &Kit, told: &Arc<[ContextSource]>) -> bool {
    if kit.instructions().is_none() {
        return false;
    }
    let (folder, told) = (kit.folder.clone(), Arc::clone(told));
    beside(move || {
        AgentInstructions::discover(&folder).is_ok_and(|found| {
            let sources = found.context_sources();
            sources.iter().any(|source| !told.contains(source))
        })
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

/// The last asking the next one can be compared with. Where only one of the
/// same model asked in the same way will do, `asked` says how that is.
async fn last(
    start: &Start,
    choice: &Choice,
    questions: &Arc<DatasetFile>,
    asked: Option<&JobFacts>,
) -> Option<Arc<Earlier>> {
    let shelf = start.shelf.clone()?;
    let (job, questions) = (job_of(choice).to_owned(), Arc::clone(questions));
    let asked = asked.cloned();
    let last = beside(move || {
        let cases = questions.dataset.cases.iter();
        let cases = cases.map(|case| case.id.as_str());
        match asked {
            Some(asked) => shelf.results().last_of(&asked, cases),
            None => shelf.results().last(&job, cases),
        }
    });
    last.await.ok()?.map(|found| Arc::new(found.into()))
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
    use crate::engine::Carried;
    use crate::hard_end::cut_off;
    use crate::open_chats::Chat;
    use crate::open_chats::actor::OpenList;
    use crate::open_chats::tests::ground;
    use acton_ai::llm::ReasoningEffort;

    const PATIENCE: Duration = Duration::from_secs(60);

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

    #[tokio::test(flavor = "multi_thread")]
    async fn what_is_asked_is_let_go_of_when_the_desk_is_cut_off() -> anyhow::Result<()> {
        let mut app = ActonApp::launch_async().await;
        let mut holding = CancellationToken::new();

        cut_off::<Desk>(&mut app, |desk| holding = desk.holding.clone()).await?;

        assert!(holding.is_cancelled());
        app.shutdown_all().await
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_questions_are_asked_as_the_chat_in_front_would_be() -> anyhow::Result<()> {
        // Chats that are told apart by how much is asked of the model. The
        // first two count as one engine's, and all are in one list.
        let (first, mut second, mut elsewhere) =
            (ground().await?, ground().await?, ground().await?);
        second.id = first.id.clone();
        second.answering.effort = Some(ReasoningEffort::High);
        elsewhere.answering.effort = Some(ReasoningEffort::Low);
        let list = OpenList::start(first.ai.runtime(), &first.workspace).await?;
        let engines = [&first, &second, &elsewhere].map(|ground| ground.ai.clone());
        let with = first.keeps.runs_with.clone();
        let chats = list
            .begin(Arc::new(first), Carried::default(), false)
            .await?;
        let kit = Kit {
            ai: engines[0].clone(),
            with,
            folder: PathBuf::new(),
            closed: Closed::default(),
            prompt: Arc::default(),
            chats: chats.clone(),
            results: None,
        };
        assert_eq!(kit.answers().effort, None);

        list.begin(Arc::new(second), Carried::default(), false)
            .await?;
        assert_eq!(kit.answers().effort, Some(ReasoningEffort::High));

        // A chat of another engine is no matter to this one's questions.
        let others = list.begin(Arc::new(elsewhere), Carried::default(), false);
        let others = others.await?;
        let in_front = chats.watch().borrow().in_front().cloned();
        assert_eq!(in_front.as_ref().map(Chat::id), Some(others.front().id()));
        assert_eq!(kit.answers().effort, Some(ReasoningEffort::High));

        others.leave_all().await;
        chats.leave_all().await;
        for engine in engines.into_iter().rev() {
            engine.shutdown().await?;
        }
        Ok(())
    }
}
