//! Sign in with ChatGPT: the person's own plan as a source of models.
//!
//! The engine does the signing in. The app gives it a name and a folder,
//! and puts one actor in front of it:
//!
//! - [`state`] is the sign-in as a pure state machine.
//! - The account actor owns one such state and the engine's sign-in
//!   service, and is the only thing that talks to the service.
//! - [`choice`] remembers which model the person picked.
//!
//! The sign-in lives as long as the app does. The engine behind a chat is
//! started again whenever the folder or the model changes, so the sign-in
//! has actors of its own, beside the engine's, that are started once and
//! stopped when the app closes. Every engine gets its model client for the
//! plan from the account actor, so exactly one actor holds the sign-in
//! however many engines come and go.

mod actor;
pub mod choice;
pub mod service;
pub mod state;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::chatgpt::{ChatGpt, ChatGptApp};
use acton_ai::prelude::ActorHost;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{oneshot, watch};
use acton_reactive::prelude::*;

pub use actor::{AccountIntent, PlanService};
pub use choice::{Choice, EFFORTS, Effort, Remembered};
pub use service::Browser;
pub use state::{AccountView, Ended, Models, Notice, Phase, PlanModel, Who};

use actor::{Account, Parts, ServiceWanted};

/// The root of the actors that live as long as the app does. It starts the
/// account actor and starts it again if it ever ends by accident.
#[acton_actor]
struct Standing;

/// How long an engine waits for the sign-in service. The account actor answers
/// as soon as the saved sign-in is read, which is a file on this machine.
const SERVICE_WAIT: Duration = Duration::from_secs(20);

/// How long the sign-in's actors get to stop when the app closes.
const STOP_DEADLINE: Duration = Duration::from_secs(3);

/// What travels from the window to the account actor.
#[derive(Debug)]
enum Inbound {
    /// Something the person did.
    Intent(AccountIntent),
    /// The app is closing. Nothing after this is carried.
    Closed,
}

/// The window's end for sending what the person did about the sign-in.
#[derive(Clone, Debug)]
pub struct AccountIntents(mpsc::UnboundedSender<Inbound>);

impl AccountIntents {
    /// Sends an intent. Returns at once.
    pub fn send(&self, intent: AccountIntent) {
        // An error means the actors have already stopped, and then there
        // is nobody left to tell.
        let _ = self.0.send(Inbound::Intent(intent));
    }

    fn close(&self) {
        let _ = self.0.send(Inbound::Closed);
    }
}

/// The window's end for reading the sign-in.
#[derive(Clone, Debug)]
pub struct AccountFeed(watch::Receiver<AccountView>);

impl AccountFeed {
    /// The sign-in as it stands now.
    #[must_use]
    pub fn latest(&mut self) -> AccountView {
        self.0.borrow_and_update().clone()
    }

    /// Waits until the sign-in has changed since it was last read. Returns
    /// `false` once the actors have stopped and it never will again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// Where the account actor is, for whoever has to reach it.
#[derive(Clone, Debug)]
enum Whereabouts {
    /// It is being started.
    Starting,
    /// It runs. The handle follows it across a restart.
    Running(SupervisedChild),
    /// It could not be started, and why.
    Failed(Arc<str>),
}

/// An engine's way to the sign-in: it asks here for the service its plan
/// providers send their requests with.
#[derive(Clone, Debug)]
pub struct Plan {
    whereabouts: watch::Receiver<Whereabouts>,
    apart: Option<PathBuf>,
    credentials: Option<PathBuf>,
}

impl Plan {
    /// The engine's sign-in service.
    ///
    /// The answer comes when the saved sign-in has been read. The service
    /// is handed out whoever is signed in, and says whether somebody is:
    /// an engine started now works as soon as the person has signed in.
    ///
    /// # Errors
    ///
    /// Says why there is no service: the sign-in cannot be used on this
    /// machine, or the account actor did not answer.
    pub async fn service(&self) -> Result<PlanService, String> {
        let mut whereabouts = self.whereabouts.clone();
        let found = whereabouts
            .wait_for(|found| !matches!(found, Whereabouts::Starting))
            .await
            .map(|found| (*found).clone())
            .map_err(|_| "the sign-in stopped while it was starting".to_owned())?;
        let account = match found {
            Whereabouts::Running(account) => account,
            Whereabouts::Failed(why) => return Err(why.to_string()),
            Whereabouts::Starting => return Err("the sign-in is still starting".to_owned()),
        };
        let account = account
            .current()
            .ok_or_else(|| "the sign-in is not running".to_owned())?;
        account
            .ask_with_timeout(ServiceWanted, SERVICE_WAIT)
            .await
            .map_err(|error| format!("the sign-in did not answer: {error}"))?
            .0
    }

    /// An empty folder of the app's own, for an engine whose model has no
    /// tools.
    ///
    /// The engine refuses a sign-in whose folder its tools could read. An
    /// engine without tools reads nothing, but it is not told a folder
    /// either, and then the engine goes by the folder the app was started
    /// in, which is the person's home when the app is started from a menu.
    /// Naming this folder says what is true: nothing is in reach.
    #[must_use]
    pub fn apart(&self) -> Option<&std::path::Path> {
        self.apart.as_deref()
    }

    /// The folder this app's sign-in is kept in, which no model's tools
    /// may reach. `None` when the sign-in cannot be used at all.
    #[must_use]
    pub fn credentials(&self) -> Option<&std::path::Path> {
        self.credentials.as_deref()
    }
}

/// The window's ends of the sign-in, and the engine's.
#[derive(Clone, Debug)]
pub struct AccountBridge {
    /// For sending what the person did.
    pub intents: AccountIntents,
    /// For reading the sign-in.
    pub feed: AccountFeed,
    /// For an engine that answers with the plan.
    pub plan: Plan,
}

/// Stops the sign-in's actors when the app closes.
#[derive(Debug)]
pub struct Closing {
    intents: AccountIntents,
    closed: tokio::task::JoinHandle<()>,
}

impl Closing {
    /// Stops the actors and waits until they have stopped, or a few
    /// seconds if they have not.
    ///
    /// What the person did before closing is not lost: the actors stop
    /// only after everything sent before this call has reached the account
    /// actor, which handles it before it stops.
    pub async fn close(self) {
        self.intents.close();
        if tokio::time::timeout(STOP_DEADLINE, self.closed)
            .await
            .is_err()
        {
            tracing::warn!(?STOP_DEADLINE, "the sign-in was still stopping");
        }
    }
}

/// What the sign-in is started with.
#[derive(Debug)]
pub struct Setup {
    /// The app as it signs in, or why it cannot on this machine.
    pub app: Result<ChatGptApp, String>,
    /// Opens the sign-in page.
    pub browser: Browser,
    /// Where the person's choice of model is remembered.
    pub remembered: Option<PathBuf>,
    /// An empty folder of the app's own. See [`Plan::apart`].
    pub apart: Option<PathBuf>,
}

/// The name of the empty folder inside the app's data folder.
const APART: &str = "no-tools";

impl Setup {
    /// The sign-in of this machine: the app's own folder, the system's
    /// browser and the app's own file for the choice.
    #[must_use]
    pub fn here() -> Self {
        Self {
            app: service::app_here(),
            browser: Browser::system(),
            remembered: choice::file_here(),
            apart: dirs::data_dir().map(|dir| dir.join(crate::setup::APP).join(APART)),
        }
    }
}

/// Starts the sign-in on the workers and returns at once.
///
/// The window can draw from the returned feed straight away: it says that
/// the sign-in is being read until it has been.
#[must_use]
pub fn begin(setup: Setup, workers: &tokio::runtime::Handle) -> (AccountBridge, Closing) {
    let (intents, inlet) = mpsc::unbounded_channel();
    let (publish, feed) = watch::channel(AccountView::default());
    let (found, whereabouts) = watch::channel(Whereabouts::Starting);
    let intents = AccountIntents(intents);
    let apart = setup.apart.clone();
    let credentials = setup
        .app
        .as_ref()
        .ok()
        .map(|app| app.credential_dir().to_path_buf());
    let closed = workers.spawn(run(setup, publish, found, inlet));
    (
        AccountBridge {
            intents: intents.clone(),
            feed: AccountFeed(feed),
            plan: Plan {
                whereabouts,
                apart,
                credentials,
            },
        },
        Closing { intents, closed },
    )
}

/// Runs the sign-in's actors from the start of the app to its end.
async fn run(
    setup: Setup,
    publish: watch::Sender<AccountView>,
    found: watch::Sender<Whereabouts>,
    inlet: mpsc::UnboundedReceiver<Inbound>,
) {
    let failed = |why: String| {
        let why: Arc<str> = Arc::from(why);
        publish.send_replace(AccountView {
            phase: Phase::Unavailable(Arc::clone(&why)),
            notice: None,
        });
        found.send_replace(Whereabouts::Failed(why));
    };
    // The host's workers run the actors. It is kept until they have stopped.
    let (host, mut runtime) = match ActorHost::launch().await {
        Ok(started) => started,
        Err(error) => return failed(format!("its actors did not start: {error}")),
    };
    match start(setup, &publish, &mut runtime, inlet).await {
        Ok((account, carried)) => {
            found.send_replace(Whereabouts::Running(account));
            // Nothing more to do until the app closes, and then not before
            // everything the person did has been handed to the account
            // actor: it handles what is in its mailbox before it stops. An
            // error means the carrying ended some other way, which is as
            // good a moment to stop.
            let _ = carried.await;
        }
        Err(why) => failed(why),
    }
    if let Err(error) = runtime.shutdown_all().await {
        tracing::warn!(%error, "the sign-in did not stop cleanly");
    }
    drop(host);
}

/// Starts the engine's sign-in service and the account actor in front of it.
async fn start(
    setup: Setup,
    publish: &watch::Sender<AccountView>,
    runtime: &mut ActorRuntime,
    inlet: mpsc::UnboundedReceiver<Inbound>,
) -> Result<(SupervisedChild, oneshot::Receiver<()>), String> {
    let Setup {
        app,
        browser,
        remembered,
        apart: _,
    } = setup;
    // A sign-in that cannot be used is still shown: the account actor
    // starts without the service and says why.
    let service = match app {
        Ok(app) => ChatGpt::start(runtime, app)
            .await
            .map_err(|error| Arc::from(error.to_string())),
        Err(why) => Err(Arc::from(why)),
    };
    let parts = Parts {
        service,
        feed: publish.clone(),
        browser,
        remembered,
    };

    let standing = runtime
        .new_supervisor_with_name::<Standing>(
            "standing".to_string(),
            SupervisionStrategy::OneForOne,
        )
        .start()
        .await;
    let config =
        ActorConfig::for_supervised_child("account", (*standing).clone(), Some(runtime.broker()))
            .map_err(|error| format!("the account actor could not be named: {error}"))?;
    let account = standing
        .supervise_with::<Account, _>(runtime, config, move |account| {
            actor::configure(account, &parts);
        })
        .await
        .map_err(|error| format!("the account actor did not start: {error}"))?;

    // Tracked by the root, so it is part of the shutdown.
    let (carried, all_carried) = oneshot::channel();
    drop(
        standing
            .tracker()
            .spawn(carry(inlet, account.clone(), carried)),
    );
    Ok((account, all_carried))
}

/// Carries what the person did from the window to the account actor, in
/// order. It follows the actor across a restart, because a handle names
/// only one incarnation. It says so when the app is closing and all of it
/// has been handed over.
async fn carry(
    mut inlet: mpsc::UnboundedReceiver<Inbound>,
    account: SupervisedChild,
    carried: oneshot::Sender<()>,
) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match account.current() {
            Some(account) => account.send(intent).await,
            None => tracing::warn!("no account actor is running to take an intent"),
        }
    }
    // Nobody waiting means the actors are already stopping.
    let _ = carried.send(());
}
