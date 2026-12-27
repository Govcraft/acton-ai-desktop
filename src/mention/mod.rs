//! Pointing at the files of the project with `@`, and the pictures that go
//! with a message.
//!
//! The engine has every rule about it: what counts as a mention, which
//! files the tools may read, which of them fit what was typed, and which
//! pictures a text names. It does the looking too, in an actor of its own
//! ([`ProjectFiles`]). What is here connects that actor to a front end and
//! to the turns:
//!
//! - A front end says with an [`Intent`] what is typed behind an `@`, and
//!   reads the files that fit from a [`Feed`]. [`Picker`] knows, without
//!   drawing anything, when a list of them is open, which one is chosen and
//!   what a pick puts in the text.
//! - A turn asks [`Files`] for the message as it is sent, with the pictures
//!   the text names. [`Attached`] says what went along and what did not.
//!
//! A mention is ordinary text, so a message that waits or is saved needs
//! nothing besides its text. The pictures are read when it goes out.

mod attached;
mod picker;

use std::sync::Arc;
use std::time::Duration;

use acton_ai::mention::{
    FilesFound, FindFiles, MessagePrepared, PrepareMessage, ProjectFiles, ProjectFilesConfig,
    StopFinding,
};
use acton_ai::messages::Content;
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::mpsc;
use runtime::sync::watch;

pub use attached::Attached;
pub use picker::{Pick, Picker, Way};

/// How many files a list has at most. More of them are found by typing on.
pub const LISTED: usize = 8;

/// How long the pictures of a message get to be read before it goes out
/// without them.
const READ_WAIT: Duration = Duration::from_secs(10);

/// What a front end says about the mention that is being typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    /// The files that fit what was `typed` after the `@` are wanted.
    Find {
        /// What was typed.
        typed: Arc<str>,
    },
    /// No list is open any more.
    Stop,
}

/// What travels to the actor.
#[derive(Debug)]
enum Inbound {
    Intent(Intent),
    Closed,
}

/// Where a front end says what is typed. Saying it never waits.
#[derive(Clone, Debug)]
pub struct Intents(mpsc::UnboundedSender<Inbound>);

impl Intents {
    /// Says it.
    pub fn send(&self, intent: Intent) {
        self.deliver(Inbound::Intent(intent));
    }

    /// Nothing more will be said.
    pub(crate) fn close(&self) {
        self.deliver(Inbound::Closed);
    }

    fn deliver(&self, inbound: Inbound) {
        // Fails only when the engine is going away.
        let _ = self.0.send(inbound);
    }
}

/// The files that fit, as a front end reads them. It always gives the
/// newest answer, and none before the first.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<Option<FilesFound>>);

impl Feed {
    /// The newest answer.
    pub fn latest(&mut self) -> Option<FilesFound> {
        self.0.borrow_and_update().clone()
    }

    /// Waits for one that was not read yet. `false` once there will be no
    /// more.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// A front end's ends of the project's files.
#[derive(Clone, Debug)]
pub struct Bridge {
    /// Where it says what is typed.
    pub intents: Intents,
    /// Where it reads what fits.
    pub feed: Feed,
}

/// The way to the project's files for a turn, across restarts of the actor
/// that reads them.
#[derive(Clone, Debug)]
pub struct Files(SupervisedChild);

impl Files {
    /// `text` as it is sent: the pictures it names, then the text. The text
    /// always goes, whatever becomes of the pictures.
    pub async fn prepare(&self, text: &str) -> (Content, Attached) {
        let request = PrepareMessage {
            text: text.to_owned(),
        };
        let asked = match self.0.current() {
            Some(files) => files
                .ask_with_timeout(request, READ_WAIT)
                .await
                .map_err(|error| error.to_string()),
            None => Err("no actor is running to read them".to_owned()),
        };
        match asked {
            Ok(MessagePrepared {
                content, left_out, ..
            }) => {
                let attached = Attached {
                    left_out: left_out.into(),
                    ..Attached::with(&content)
                };
                (content, attached)
            }
            Err(why) => {
                tracing::warn!(%why, "the question goes out without the pictures it may name");
                (text.into(), Attached::unread())
            }
        }
    }
}

/// Publishes what the engine finds as the newest answer.
#[acton_actor(no_default)]
struct Listener {
    found: watch::Sender<Option<FilesFound>>,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            found: watch::Sender::new(None),
        }
    }
}

fn configure(
    listener: &mut ManagedActor<Idle, Listener>,
    found: &watch::Sender<Option<FilesFound>>,
) {
    listener.model.found = found.clone();
    listener.act_on_sync::<FilesFound>(|actor, ctx| {
        actor.model.found.send_replace(Some(ctx.message().clone()));
    });
}

/// Starts what finds the files of `project` under `supervisor`, for the
/// turns of a chat and for its front end.
///
/// # Errors
///
/// Fails if one of the two actors does not start.
pub async fn start(
    runtime: &ActorRuntime,
    supervisor: &SupervisorHandle,
    project: ProjectFilesConfig,
) -> anyhow::Result<(Files, Bridge)> {
    let named = |name: &str| {
        ActorConfig::for_supervised_child(name, (**supervisor).clone(), Some(runtime.broker()))
    };
    let published = watch::Sender::new(None);
    let feed = Feed(published.subscribe());
    let config = named("files-found")
        .context("the list of files could not be named")?
        // The engine holds the address of this one incarnation, so a
        // second would never be sent anything.
        .with_restart_policy(RestartPolicy::Temporary);
    let listener = supervisor
        .supervise_with::<Listener, _>(runtime, config, move |actor| configure(actor, &published))
        .await
        .context("the list of files did not start")?
        .current()
        .context("the list of files ended as it started")?;

    let project = project.showing_to(&listener);
    let config = named("project-files").context("the project's files could not be named")?;
    let files = supervisor
        .supervise_with::<ProjectFiles, _>(runtime, config, move |actor| {
            ProjectFiles::configure(actor, &project);
        })
        .await
        .context("the project's files did not start")?;

    let (intents, inlet) = mpsc::unbounded_channel();
    // Tracked by the supervisor, so it is part of its shutdown.
    drop(supervisor.tracker().spawn(carry(inlet, files.clone())));
    let bridge = Bridge {
        intents: Intents(intents),
        feed,
    };
    Ok((Files(files), bridge))
}

/// Carries what is typed from the queue to the actor, until the queue is
/// closed. It follows the actor across a restart.
async fn carry(mut inlet: mpsc::UnboundedReceiver<Inbound>, files: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        let Some(files) = files.current() else {
            tracing::warn!("no actor is running to find the project's files");
            continue;
        };
        match intent {
            Intent::Find { typed } => {
                let find = FindFiles {
                    typed: typed.to_string(),
                    at_most: LISTED,
                };
                files.send(find).await;
            }
            Intent::Stop => files.send(StopFinding).await,
        }
    }
}

/// The engine's own answers about files made for a test: what it finds and
/// what it reads can be made by nothing else.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// The first bytes of a PNG picture, which is all that is looked at.
    pub(crate) const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n and the rest of it";

    /// The files of a project, and what finds and reads them.
    pub(crate) struct Project {
        pub(crate) files: Files,
        pub(crate) bridge: Bridge,
        runtime: ActorRuntime,
        /// The folder goes away with this.
        _folder: tempfile::TempDir,
    }

    impl Project {
        /// A project with these files.
        pub(crate) async fn with(files: &[(&str, &[u8])]) -> Self {
            let folder = tempfile::tempdir().expect("there is room for a folder");
            for (name, content) in files {
                let file = folder.path().join(name);
                let parent = file.parent().expect("a file is in a folder");
                std::fs::create_dir_all(parent).expect("the folder is made");
                std::fs::write(file, content).expect("the file is written");
            }
            let mut runtime = ActonApp::launch_async().await;
            let supervisor = runtime
                .new_supervisor::<Listener>(SupervisionStrategy::OneForOne)
                .start()
                .await;
            let config = ProjectFilesConfig::new(folder.path());
            let (files, bridge) = start(&runtime, &supervisor, config)
                .await
                .expect("the project's files start");
            Self {
                files,
                bridge,
                runtime,
                _folder: folder,
            }
        }

        /// What fits `typed`, once the whole project was looked through.
        pub(crate) async fn found(&mut self, typed: &str) -> FilesFound {
            self.bridge.intents.send(Intent::Find {
                typed: Arc::from(typed),
            });
            tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    let found = self.bridge.feed.latest().filter(|found| {
                        found.typed == typed
                            && found.coverage != acton_ai::mention::Coverage::Walking
                    });
                    if let Some(found) = found {
                        return found;
                    }
                    assert!(self.bridge.feed.changed().await, "the files went away");
                }
            })
            .await
            .expect("the project is looked through in time")
        }

        /// Stops everything.
        pub(crate) async fn close(mut self) {
            self.bridge.intents.close();
            self.runtime.shutdown_all().await.expect("everything stops");
        }
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::mention::WhyLeftOut;

    use super::testing::{PICTURE, Project};
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_picture_the_text_names_goes_along_and_one_that_is_none_is_named() {
        let project = Project::with(&[
            ("plan.png", PICTURE),
            ("fake.png", b"only text"),
            ("notes.txt", b"hello"),
        ])
        .await;
        let text = "Is @plan.png like @fake.png and @notes.txt?";
        let (content, attached) = project.files.prepare(text).await;
        assert_eq!(content.images().count(), 1);
        assert_eq!(content.to_text(), text);
        assert_eq!(attached.pictures, 1);
        assert!(!attached.unread);
        let [left] = &attached.left_out[..] else {
            panic!("one was left out: {attached:?}");
        };
        assert_eq!(left.shown, "fake.png");
        assert_eq!(left.why, WhyLeftOut::NotAPicture);

        // A text with no picture goes as it is, and nothing is said.
        let (content, attached) = project.files.prepare("See @notes.txt").await;
        assert_eq!(content, Content::from("See @notes.txt"));
        assert_eq!(attached, Attached::default());
        project.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_text_goes_also_when_nothing_is_there_to_read_the_pictures() {
        let project = Project::with(&[("plan.png", PICTURE)]).await;
        let files = project.files.clone();
        project.close().await;
        let (content, attached) = files.prepare("Look at @plan.png").await;
        assert_eq!(content, Content::from("Look at @plan.png"));
        assert_eq!(attached, Attached::unread());
    }
}
