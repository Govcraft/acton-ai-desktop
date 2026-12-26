//! The actor that owns which instruction files are in force.
//!
//! It never waits in a handler. A look at the files is a task of its own:
//! it reads them off the scheduler's threads, asks the engine's keeper of
//! answers about each, and sends one message back with all of it. Keeping
//! an answer is a task too. Somebody who asks what is in force gets the
//! reply when a look has come back that was started after the question.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::agreements::{Answer, CheckAgreement, FileShown, RecordAnswer};
use acton_ai::instructions::InstructionScope;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{CancellationToken, watch};
use acton_reactive::prelude::*;

use super::state::{Effect, Event, Found, InForce, InstructionsState, InstructionsView};

/// How long the keeper of answers gets to say something. It reads a small
/// file, so this passes only when it has stopped.
const ANSWER_DEADLINE: Duration = Duration::from_secs(2);

/// What a front end says about the files.
#[acton_message]
pub enum Intent {
    /// The person answered about a file they were shown.
    Answer {
        /// The file, as they were shown it.
        shown: FileShown,
        /// What they said.
        answer: Answer,
    },
    /// The person wants to be asked again about a file they left out.
    AskAgain {
        /// The file.
        shown: FileShown,
    },
    /// The files may have changed: look at them.
    Look,
}

/// What travels from a front end to the actor.
#[derive(Debug)]
pub enum Inbound {
    /// Something the person did.
    Intent(Intent),
    /// The engine is stopping. Nothing after this is carried.
    Closed,
}

/// A front end's end for saying what the person does about the files.
/// Sending never waits.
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
        // An error means nobody listens: the actors have stopped, or this
        // engine uses no such file.
        let _ = self.0.send(inbound);
    }
}

/// The actors' end of [`Intents`].
pub type Inlet = mpsc::UnboundedReceiver<Inbound>;

/// Opens the way from a front end to the actor.
#[must_use]
pub fn intents() -> (Intents, Inlet) {
    let (intents, inlet) = mpsc::unbounded_channel();
    (Intents(intents), inlet)
}

/// Carries what the person does from the queue to the actor, until the
/// queue is closed. It follows the actor across a restart.
pub async fn carry(mut inlet: Inlet, instructions: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match instructions.current() {
            Some(instructions) => instructions.send(intent).await,
            None => tracing::warn!("no actor is running to take what was said about a file"),
        }
    }
}

/// A front end's end for reading what there is.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<InstructionsView>);

impl Feed {
    /// A feed of what `publish` says.
    #[must_use]
    pub fn of(publish: &watch::Sender<InstructionsView>) -> Self {
        Self(publish.subscribe())
    }

    /// The files as they stand now.
    #[must_use]
    pub fn latest(&mut self) -> InstructionsView {
        self.0.borrow_and_update().clone()
    }

    /// Waits until something has changed since the files were last read
    /// here. Returns `false` once nothing ever will again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// Asks what the model is to be given with a question that is sent now.
#[acton_message]
pub struct InForceNow;

/// The answer to [`InForceNow`].
#[acton_message]
pub struct InForceSaid {
    /// The files in force, as they are on disk.
    pub given: InForce,
}

impl Request for InForceNow {
    type Response = InForceSaid;
}

/// What a look found, from the task that looked.
#[acton_message]
struct Looked {
    look: u64,
    found: Result<Found, Arc<str>>,
}

/// Whether an answer is kept, from the task that had it kept.
#[acton_message]
struct AnswerKept {
    kept: Result<(), Arc<str>>,
}

/// What every incarnation of the actor is started with.
#[derive(Clone, Debug)]
pub struct Start {
    /// The folder the chat's tools work in. `None` for a chat with none.
    pub folder: Option<PathBuf>,
    /// The person's own file.
    pub own: Option<PathBuf>,
    /// The engine's keeper of the person's answers.
    pub agreements: ActorHandle,
    /// Where a front end reads what there is.
    pub feed: watch::Sender<InstructionsView>,
}

/// The instruction files of one chat.
#[acton_actor(no_default)]
pub struct Instructions {
    state: InstructionsState,
    feed: watch::Sender<InstructionsView>,
    folder: Option<PathBuf>,
    own: Option<PathBuf>,
    agreements: Option<ActorHandle>,
    /// Who asked what is in force, each with the look that answers it.
    waiting: Vec<(u64, OutboundEnvelope)>,
    /// Says to this incarnation's tasks that it is stopping.
    stopping: CancellationToken,
}

impl Default for Instructions {
    fn default() -> Self {
        Self {
            state: InstructionsState::default(),
            feed: watch::Sender::new(InstructionsView::default()),
            folder: None,
            own: None,
            agreements: None,
            waiting: Vec::new(),
            stopping: CancellationToken::new(),
        }
    }
}

/// Sets up the actor: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation. Nothing is carried
/// from one to the next: the files and the answers are both on disk.
pub fn configure(instructions: &mut ManagedActor<Idle, Instructions>, start: &Start) {
    instructions.model.feed = start.feed.clone();
    instructions.model.folder.clone_from(&start.folder);
    instructions.model.own.clone_from(&start.own);
    instructions.model.agreements = Some(start.agreements.clone());

    instructions
        .mutate_on::<Intent>(|actor, ctx| {
            let event = match ctx.message().clone() {
                Intent::Answer { shown, answer } => Event::Answered { shown, answer },
                Intent::AskAgain { shown } => Event::AskAgain(shown),
                Intent::Look => Event::LookWanted,
            };
            advance(actor, event);
            Reply::ready()
        })
        .mutate_on::<InForceNow>(|actor, ctx| {
            let reply = ctx.reply_envelope();
            advance(actor, Event::LookWanted);
            let look = actor.model.state.latest_asked();
            actor.model.waiting.push((look, reply));
            Reply::ready()
        })
        .mutate_on::<Looked>(|actor, ctx| {
            let Looked { look, found } = ctx.message().clone();
            advance(actor, Event::Looked { look, found });
            let taken = actor.model.state.latest_taken();
            let (answered, waiting) = std::mem::take(&mut actor.model.waiting)
                .into_iter()
                .partition::<Vec<_>, _>(|(look, _)| *look <= taken);
            actor.model.waiting = waiting;
            let given = actor.model.state.in_force();
            Reply::pending(async move {
                for (_, reply) in answered {
                    let given = given.clone();
                    reply.send(InForceSaid { given }).await;
                }
            })
        })
        .mutate_on::<AnswerKept>(|actor, ctx| {
            advance(actor, Event::Kept(ctx.message().kept.clone()));
            Reply::ready()
        });

    instructions.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
    instructions.after_start(|actor| {
        // The first look, so that the person is asked before they write.
        let handle = actor.handle().clone();
        Reply::pending(async move { handle.send(Intent::Look).await })
    });
}

/// Feeds one event to the state, publishes the result and starts what the
/// event calls for.
fn advance(actor: &mut ManagedActor<Started, Instructions>, event: Event) {
    let effects = actor.model.state.apply(event);
    actor.model.feed.send_replace(actor.model.state.view());
    for effect in effects {
        match effect {
            Effect::Look(look) => start_look(actor, look),
            Effect::Keep { shown, answer } => start_keeping(actor, shown, answer),
        }
    }
}

/// Starts the task that looks at the files and sends back what it found.
///
/// The actor does not stop before its tasks have ended, so the task gives
/// up as soon as the actor is stopping.
fn start_look(actor: &ManagedActor<Started, Instructions>, look: u64) {
    let Some(agreements) = actor.model.agreements.clone() else {
        return;
    };
    let folder = actor.model.folder.clone();
    let own = actor.model.own.clone();
    let stopping = actor.model.stopping.clone();
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        tokio::select! {
            found = look_at(folder, own, &agreements) => back.send(Looked { look, found }).await,
            () = stopping.cancelled() => {}
        }
    }));
}

/// Reads the files, and what the person said about each of the project's.
async fn look_at(
    folder: Option<PathBuf>,
    own: Option<PathBuf>,
    agreements: &ActorHandle,
) -> Result<Found, Arc<str>> {
    let read =
        runtime::task::spawn_blocking(move || super::read(folder.as_deref(), own.as_deref()))
            .await
            .map_err(|error| Arc::from(error.to_string()))?
            .map_err(|error| Arc::from(error.to_string()))?;
    let files: Vec<FileShown> = read
        .iter()
        .flat_map(|read| read.layers())
        .filter(|layer| layer.scope == InstructionScope::Project)
        .map(FileShown::from)
        .collect();
    let mut said = Vec::with_capacity(files.len());
    for shown in files {
        let question = CheckAgreement {
            shown: shown.clone(),
        };
        let answer = match agreements.ask_with_timeout(question, ANSWER_DEADLINE).await {
            Ok(checked) => checked.result.map_err(|error| Arc::from(error.to_string())),
            Err(error) => Err(Arc::from(error.to_string())),
        };
        said.push((shown, answer));
    }
    Ok(Found { read, said })
}

/// Starts the task that has the person's answer kept and says whether it
/// is.
fn start_keeping(actor: &ManagedActor<Started, Instructions>, shown: FileShown, answer: Answer) {
    let Some(agreements) = actor.model.agreements.clone() else {
        return;
    };
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let question = RecordAnswer { shown, answer };
        let kept = match agreements.ask_with_timeout(question, ANSWER_DEADLINE).await {
            Ok(recorded) => recorded
                .result
                .map_err(|error| Arc::from(error.to_string())),
            Err(error) => Err(Arc::from(error.to_string())),
        };
        back.send(AnswerKept { kept }).await;
    }));
}
