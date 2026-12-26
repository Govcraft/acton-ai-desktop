//! Choosing a first model where none is set up.
//!
//! The engine's library knows how: its [`FirstModel`] actor looks at this
//! machine, asks a server for its models and creates the setup file. The
//! app adds the choosing itself, and knows no window:
//!
//! - [`state`] is the choosing as a pure state machine.
//! - One actor owns such a state. It sends the engine's actor what is to
//!   be done and gets the answers in its own mailbox.
//!
//! Both run only while there is something to choose. They start when a
//! front end asks for them with [`begin`], and stop when it lets go of the
//! [`Bridge`].
//!
//! Only the app's own file is written, never the one of the `acton-ai`
//! command, and never one that exists. No key passes through here: a setup
//! names the variable its key is read from.
//!
//! [`FirstModel`]: acton_ai::first_model::FirstModel

mod actor;
pub mod state;

use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::first_model::FirstModel;
use acton_ai::prelude::ActorHost;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::*;

pub use actor::Intent;
pub use state::{Asked, View, Writing};

use actor::Choosing;

/// A front end's end for saying what the person does. Sending never waits.
#[derive(Clone, Debug)]
pub struct Intents(mpsc::UnboundedSender<Intent>);

impl Intents {
    /// Sends an intent. Returns at once.
    pub fn send(&self, intent: Intent) {
        // An error means the actors did not start or have stopped, and the
        // view says so.
        let _ = self.0.send(intent);
    }
}

/// A front end's end for reading how far the choosing is.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<View>);

impl Feed {
    /// The choosing as it stands now.
    #[must_use]
    pub fn latest(&mut self) -> View {
        self.0.borrow_and_update().clone()
    }

    /// Waits until something has changed since it was last read. Returns
    /// `false` once nothing ever will again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// Both of a front end's ends. The actors stop when the last of its
/// [`Intents`] is dropped.
#[derive(Debug)]
pub struct Bridge {
    /// For saying what the person does.
    pub intents: Intents,
    /// For reading how far the choosing is.
    pub feed: Feed,
}

/// Starts the choosing on the workers and returns at once. This machine is
/// looked at straight away. The choice is written to `file`, which is the
/// app's own.
#[must_use]
pub fn begin(file: PathBuf, workers: &tokio::runtime::Handle) -> Bridge {
    let (intents, inlet) = mpsc::unbounded_channel();
    let (publish, feed) = watch::channel(View {
        looking: true,
        ..View::default()
    });
    workers.spawn(async move {
        if let Err(why) = run(file, publish.clone(), inlet).await {
            tracing::warn!(%why, "a first model cannot be chosen");
            publish.send_replace(View {
                unavailable: Some(Arc::from(why)),
                ..View::default()
            });
        }
    });
    Bridge {
        intents: Intents(intents),
        feed: Feed(feed),
    }
}

/// The life of the actors: until the front end has let go.
async fn run(
    file: PathBuf,
    publish: watch::Sender<View>,
    mut inlet: mpsc::UnboundedReceiver<Intent>,
) -> Result<(), String> {
    // The host's workers run the actors. It is kept until they have stopped.
    let (host, mut runtime) = ActorHost::launch()
        .await
        .map_err(|error| format!("its actors did not start: {error}"))?;
    let desk = FirstModel::start(&mut runtime).await;
    let mut choosing = runtime.new_actor_with_name::<Choosing>("first-model".to_string());
    actor::configure(&mut choosing, file, publish, desk.handle().clone());
    let choosing = choosing.start().await;

    choosing.send(Intent::Look).await;
    while let Some(intent) = inlet.recv().await {
        choosing.send(intent).await;
    }
    // A file that is being written is finished before the actors stop.
    if let Err(error) = runtime.shutdown_all().await {
        tracing::warn!(%error, "the choosing of a first model did not stop cleanly");
    }
    drop(host);
    Ok(())
}
