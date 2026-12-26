//! Choosing a first model where none is set up.
//!
//! The engine's library does all of it: its [`FirstModel`] actor looks at
//! this machine, asks a server for its models and creates the setup file,
//! and its [`Chooser`] is the actor that keeps the choosing. Any front end
//! can use both. What is here is the app's part, and it knows no window:
//! the ends a front end holds, which file is written, and what the file
//! says above its settings.
//!
//! The actors run only while there is something to choose. They start when
//! a front end asks for them with [`begin`], and stop when it lets go of
//! the [`Bridge`].
//!
//! Only the app's own file is written, never the one of the `acton-ai`
//! command, and never one that exists. No key passes through here: a setup
//! names the variable its key is read from.
//!
//! [`Chooser`]: acton_ai::first_model::Chooser

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::first_model::{Choice, ChoosingView, FirstModel, Notes, Provider};
use acton_ai::prelude::ActorHost;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::watch;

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

/// What a front end shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    /// Where the choosing stands, as the engine's library keeps it.
    pub choosing: ChoosingView,
    /// Why nothing can be chosen here at all, when that is so.
    pub unavailable: Option<Arc<str>>,
}

impl From<ChoosingView> for View {
    fn from(choosing: ChoosingView) -> Self {
        Self {
            choosing,
            unavailable: None,
        }
    }
}

/// A front end's end for saying what the person does. Nothing here waits.
///
/// The file is not a front end's to name: a choice is written to the one
/// the choosing was started for.
#[derive(Clone, Debug)]
pub struct Intents {
    outlet: mpsc::UnboundedSender<Choice>,
    file: Arc<Path>,
}

impl Intents {
    /// Looks at this machine again.
    pub fn look(&self) {
        self.send(Choice::Look);
    }

    /// Asks the server at the address the person typed for its models.
    pub fn ask(&self, typed: String) {
        self.send(Choice::AskAt(typed));
    }

    /// Writes the setup for this model.
    pub fn choose(&self, provider: Provider, model: String) {
        self.send(Choice::Use {
            provider,
            model,
            file: self.file.to_path_buf(),
        });
    }

    fn send(&self, choice: Choice) {
        // An error means the actors did not start or have stopped, and the
        // view says so.
        let _ = self.outlet.send(choice);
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
    let (outlet, inlet) = mpsc::unbounded_channel();
    let mut looking = ChoosingView::default();
    looking.looking = true;
    let (publish, feed) = watch::channel(View::from(looking));
    workers.spawn(async move {
        if let Err(why) = run(&publish, inlet).await {
            tracing::warn!(%why, "a first model cannot be chosen");
            publish.send_replace(View {
                unavailable: Some(Arc::from(why)),
                ..View::default()
            });
        }
    });
    Bridge {
        intents: Intents {
            outlet,
            file: Arc::from(file),
        },
        feed: Feed(feed),
    }
}

/// The life of the actors: until the front end has let go. What the person
/// does goes to the engine's chooser, and what it shows comes back.
async fn run(
    publish: &watch::Sender<View>,
    mut inlet: mpsc::UnboundedReceiver<Choice>,
) -> Result<(), String> {
    // The host's workers run the actors. It is kept until they have stopped.
    let (host, mut runtime) = ActorHost::launch()
        .await
        .map_err(|error| format!("its actors did not start: {error}"))?;
    let chooser = FirstModel::start(&mut runtime)
        .await
        .chooser(&mut runtime, notes())
        .await;
    let mut view = chooser.view();

    chooser.send(Choice::Look).await;
    loop {
        tokio::select! {
            choice = inlet.recv() => match choice {
                Some(choice) => chooser.send(choice).await,
                None => break,
            },
            Ok(()) = view.changed() => {
                let now = view.borrow_and_update().clone();
                publish.send_replace(now.into());
            }
        }
    }
    // A file that is being written is finished before the actors stop.
    if let Err(error) = runtime.shutdown_all().await {
        tracing::warn!(%error, "the choosing of a first model did not stop cleanly");
    }
    drop(host);
    Ok(())
}
