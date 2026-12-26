//! The actor that owns the choosing of a first model.
//!
//! What the person does and what the engine's [`FirstModel`] actor answers
//! come to one mailbox, and each is handled in a turn of its own. The
//! engine's actor does the looking, the asking and the writing. It is sent
//! a message and never waited for.
//!
//! [`FirstModel`]: acton_ai::first_model::FirstModel

use std::path::PathBuf;

use acton_ai::first_model::{
    CreateStarter, ListModels, LookAround, MachineFound, ModelsListed, Notes, Provider,
    StarterCreated,
};
use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::*;

use super::state::{Effect, Event, State, View};

/// What the person does about a first model.
#[acton_message]
pub enum Intent {
    /// Look at this machine, or look again.
    Look,
    /// Ask the server at this address for its models.
    Ask(String),
    /// Write the setup for this model.
    Use {
        /// Who serves it.
        provider: Provider,
        /// Its name.
        model: String,
    },
}

impl From<Intent> for Event {
    fn from(intent: Intent) -> Self {
        match intent {
            Intent::Look => Self::Look,
            Intent::Ask(typed) => Self::Ask(typed),
            Intent::Use { provider, model } => Self::Use { provider, model },
        }
    }
}

/// What the file says above its settings.
const ABOVE: &str = "\
# The setup of acton-ai-desktop, written when you chose a model in the app.
# It is yours to change. The app reads it when it starts.
# The acton-ai command does not read it: it has a file of its own.";

fn notes() -> Notes {
    Notes {
        above: ABOVE.to_owned(),
        ..Notes::default()
    }
}

/// The choosing of a first model.
#[acton_actor(no_default)]
pub(super) struct Choosing {
    state: State,
    feed: watch::Sender<View>,
    /// The engine's actor that looks, asks and writes.
    desk: Option<ActorHandle>,
}

impl Default for Choosing {
    fn default() -> Self {
        Self {
            state: State::default(),
            feed: watch::Sender::new(View::default()),
            desk: None,
        }
    }
}

/// Sets up the actor: its state and its handlers.
pub(super) fn configure(
    choosing: &mut ManagedActor<Idle, Choosing>,
    file: PathBuf,
    feed: watch::Sender<View>,
    desk: ActorHandle,
) {
    choosing.model.state = State::new(file);
    choosing.model.feed = feed;
    choosing.model.desk = Some(desk);
    choosing
        .mutate_on::<Intent>(|actor, ctx| Reply::pending(take(actor, ctx.message().clone().into())))
        .mutate_on::<MachineFound>(|actor, ctx| {
            Reply::pending(take(actor, Event::Found(ctx.message().0.clone())))
        })
        .mutate_on::<ModelsListed>(|actor, ctx| {
            let ModelsListed { server, answer } = ctx.message().clone();
            Reply::pending(take(actor, Event::Listed { server, answer }))
        })
        .mutate_on::<StarterCreated>(|actor, ctx| {
            let result = ctx.message().result.clone().map(drop);
            Reply::pending(take(actor, Event::Created(result)))
        });
}

/// Takes in what happened and shows it. The future it returns sends the
/// engine's actor what is to be done, whose answer comes back to this
/// actor's mailbox.
fn take(
    actor: &mut ManagedActor<Started, Choosing>,
    event: Event,
) -> impl Future<Output = ()> + Send + 'static {
    let effect = actor.model.state.on(event);
    actor
        .model
        .feed
        .send_replace(actor.model.state.view().clone());
    let desk = actor
        .model
        .desk
        .as_ref()
        .map(|desk| actor.handle().create_envelope(Some(desk.reply_address())));
    async move {
        let (Some(effect), Some(desk)) = (effect, desk) else {
            return;
        };
        match effect {
            Effect::Look => desk.send(LookAround).await,
            Effect::List(server) => desk.send(ListModels { server }).await,
            Effect::Create { file, starter } => {
                let notes = notes();
                desk.send(CreateStarter {
                    file,
                    starter,
                    notes,
                })
                .await;
            }
        }
    }
}
