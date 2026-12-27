//! Pointing at the files of the project with `@`, and the pictures that go
//! with a message.
//!
//! The engine has every rule about it: what counts as a mention, which
//! files the tools may read, which of them fit what was typed, and which
//! pictures a text names. It does the looking too, in an actor of its own
//! ([`ProjectFiles`]). What is here connects that actor to a front end and
//! to the turns:
//!
//! - A front end keeps the engine's [`Picker`](acton_ai::mention::Picker), which knows when a list of
//!   files is open, which one is chosen and what a pick puts in the text.
//!   It passes on what the picker is [`Looking`] for, and gives it the files
//!   that fit from a [`Feed`].
//! - It asks about a paste that may be the path of a picture
//!   ([`Intents::read`]). Such a picture may be sent from then on, wherever
//!   it is, because the person chose it.
//! - A turn asks [`Files`] for the message as it is sent, with the pictures
//!   the text names. [`Attached`] says what went along and what did not.
//!
//! A mention is ordinary text, and the pictures it names are read when the
//! message goes out. A picture that was copied and is no file has nothing to
//! name it by. A front end reads it when it is pasted ([`acton_ai::mention::copied`]), shows it
//! beside the text ([`acton_ai::mention::small`]) and sends it with the text.

mod attached;

use std::path::Path;
use std::time::Duration;

use acton_ai::mention::{
    self as engine, FilesFound, FindFiles, Looking, MessagePrepared, PasteRead, PrepareMessage,
    ProjectFiles, ProjectFilesConfig, ReadPaste, StopFinding, WhyLeftOut,
};
use acton_ai::session::row::Question;
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::mpsc;
use runtime::sync::{oneshot, watch};

pub use attached::{Attached, Unseen};

use crate::pictures::NotShown;

/// How many files a list has at most. More of them are found by typing on.
pub const LISTED: usize = 8;

/// How long the pictures of a message get to be read before it goes out
/// without them.
const READ_WAIT: Duration = Duration::from_secs(10);

/// What travels to the actor.
#[derive(Debug)]
enum Inbound {
    Looking(Looking),
    Read(ReadPaste, oneshot::Sender<PasteRead>),
    Closed,
}

/// Where a front end says what its picker looks for and asks about a paste.
/// Saying either never waits.
#[derive(Clone, Debug)]
pub struct Intents(mpsc::UnboundedSender<Inbound>);

impl Intents {
    /// Says it, where there is something new to say.
    pub fn send(&self, looking: Looking) {
        if looking != Looking::AsBefore {
            self.deliver(Inbound::Looking(looking));
        }
    }

    /// Asks what `paste` stands for. It is asked at once, and what comes
    /// back is the answer, or `None` where nobody gives one.
    ///
    /// Ask only about what the person pasted or dropped: its pictures may be
    /// sent from then on.
    pub fn read(&self, paste: ReadPaste) -> impl Future<Output = Option<PasteRead>> + use<> {
        let (answer, read) = oneshot::channel();
        self.deliver(Inbound::Read(paste, answer));
        read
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
    /// Where it says what it looks for.
    pub intents: Intents,
    /// Where it reads what fits.
    pub feed: Feed,
}

/// The way to the project's files for a turn, across restarts of the actor
/// that reads them.
#[derive(Clone, Debug)]
pub struct Files(SupervisedChild);

impl Files {
    /// `said` as it is sent: with the pictures it has, and behind them the
    /// ones its text names. The text always goes, whatever becomes of the
    /// pictures.
    pub async fn prepare(&self, said: &Question) -> (Question, Attached) {
        let pictures = said.images.iter().cloned();
        let request = pictures
            .map(engine::Attached::Image)
            .fold(PrepareMessage::new(&*said.text), PrepareMessage::attach);
        match self.ask(request).await {
            Ok(MessagePrepared {
                content, left_out, ..
            }) => {
                let attached = Attached {
                    left_out: left_out.into(),
                    ..Attached::with(&content)
                };
                let images: Vec<_> = content.images().cloned().collect();
                (said.clone().with_images(images), attached)
            }
            Err(why) => {
                tracing::warn!(%why, "the question goes out without the pictures it may name");
                (said.clone(), Attached::unread(said))
            }
        }
    }

    /// The picture at `path` in `folder`, which is the one the model's tools
    /// work in. The engine reads it by the rules for one the person names,
    /// so it is never a file the tools may not read. There is none in what
    /// comes back, and no reason either, where no picture file has that path.
    ///
    /// # Errors
    ///
    /// Says why the file was not read at all.
    pub(crate) async fn named(
        &self,
        folder: &Path,
        path: &Path,
    ) -> Result<MessagePrepared, NotShown> {
        // Only a name that is no text can't be written as a mention.
        let named = engine::mention_of(folder, &folder.join(path)).ok_or(NotShown::Missing)?;
        self.ask(PrepareMessage::new(named)).await.map_err(|why| {
            tracing::warn!(%why, "a picture of an answer could not be read");
            NotShown::Refused(WhyLeftOut::Unreadable { reason: why })
        })
    }

    async fn ask(&self, request: PrepareMessage) -> Result<MessagePrepared, String> {
        match self.0.current() {
            Some(files) => files
                .ask_with_timeout(request, READ_WAIT)
                .await
                .map_err(|error| error.to_string()),
            None => Err("no actor is running to read them".to_owned()),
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
    let carrier = carry(inlet, files.clone(), supervisor.clone());
    drop(supervisor.tracker().spawn(carrier));
    let bridge = Bridge {
        intents: Intents(intents),
        feed,
    };
    Ok((Files(files), bridge))
}

/// Carries what is typed and pasted from the queue to the actor, until the
/// queue is closed. It follows the actor across a restart. A paste is waited
/// for beside the queue, in a task that `supervisor` tracks: its pictures may
/// be on a slow disk.
async fn carry(
    mut inlet: mpsc::UnboundedReceiver<Inbound>,
    files: SupervisedChild,
    supervisor: SupervisorHandle,
) {
    while let Some(inbound) = inlet.recv().await {
        if matches!(inbound, Inbound::Closed) {
            break;
        }
        let Some(files) = files.current() else {
            tracing::warn!("no actor is running to find the project's files");
            continue;
        };
        match inbound {
            Inbound::Looking(Looking::For(typed)) => {
                let at_most = LISTED;
                files.send(FindFiles { typed, at_most }).await;
            }
            Inbound::Looking(Looking::Over) => files.send(StopFinding).await,
            Inbound::Read(paste, answer) => {
                drop(supervisor.tracker().spawn(read(files, paste, answer)));
            }
            Inbound::Looking(_) | Inbound::Closed => {}
        }
    }
}

/// Asks `files` what `paste` stands for. Without an answer it stays the text
/// it is.
async fn read(files: ActorHandle, paste: ReadPaste, answer: oneshot::Sender<PasteRead>) {
    match files.ask_with_timeout(paste, READ_WAIT).await {
        // Fails only when the window that asked is gone.
        Ok(read) => drop(answer.send(read)),
        Err(error) => tracing::warn!(%error, "it is not known whether a paste is a picture"),
    }
}

/// The engine's own answers about files made for a test: what it finds and
/// what it reads can be made by nothing else.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use crate::chat::ChatView;
    use crate::pictures::gallery;

    /// The first bytes of a PNG picture, which is all that is looked at.
    pub(crate) const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n and the rest of it";

    /// The files of a project, and what finds and reads them.
    pub(crate) struct Project {
        pub(crate) files: Files,
        pub(crate) bridge: Bridge,
        runtime: ActorRuntime,
        supervisor: SupervisorHandle,
        /// The folder goes away with this.
        folder: tempfile::TempDir,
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
                supervisor,
                folder,
            }
        }

        /// Where its files are.
        pub(crate) fn folder(&self) -> &Path {
            self.folder.path()
        }

        /// The pictures that the answers of `chat` name.
        pub(crate) async fn gallery(&self, chat: watch::Receiver<ChatView>) -> gallery::Feed {
            let files = self.files.clone();
            gallery::start(
                &self.runtime,
                &self.supervisor,
                Some((self.folder(), files)),
                chat,
            )
            .await
            .expect("the pictures of the chat start")
        }

        /// What fits `typed`, once the whole project was looked through.
        pub(crate) async fn found(&mut self, typed: &str) -> FilesFound {
            self.bridge.intents.send(Looking::For(typed.to_owned()));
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
    use acton_ai::mention::{COPIED, WhyLeftOut, copied};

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
        let (said, attached) = project.files.prepare(&Question::new(text)).await;
        assert_eq!(said.images.len(), 1);
        assert_eq!(&*said.text, text);
        assert_eq!(attached.pictures, 1);
        assert!(!attached.unread);
        let [left] = &attached.left_out[..] else {
            panic!("one was left out: {attached:?}");
        };
        assert_eq!(left.shown, "fake.png");
        assert_eq!(left.why, WhyLeftOut::NotAPicture);

        // A text with no picture goes as it is, and nothing is said.
        let see = Question::new("See @notes.txt");
        let (said, attached) = project.files.prepare(&see).await;
        assert_eq!(said, see);
        assert_eq!(attached, Attached::default());
        project.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_picture_from_anywhere_may_be_sent_once_the_person_dropped_it() {
        let elsewhere = tempfile::tempdir().expect("there is room for a folder");
        let picture = elsewhere.path().join("my plan.png");
        std::fs::write(&picture, PICTURE).expect("the picture is written");
        let path = picture.to_str().expect("the path is text");
        let project = Project::with(&[]).await;
        let look = Question::new(format!("Look at @\"{path}\""));
        let (_, before) = project.files.prepare(&look).await;
        assert_eq!(before.pictures, 0);
        assert_eq!(before.left_out[0].why, WhyLeftOut::OutOfReach);

        let paste = ReadPaste::new(path).expect("it is a path");
        let read = project.bridge.intents.read(paste).await;
        let read = read.expect("the paste is read");
        assert_eq!(read.mentions, [format!("@\"{path}\"")]);
        let (_, after) = project.files.prepare(&look).await;
        assert_eq!(after.pictures, 1);
        assert!(after.left_out.is_empty());

        // Nobody answers any more, and nobody waits for it.
        let intents = project.bridge.intents.clone();
        project.close().await;
        let paste = ReadPaste::new(path).expect("it is a path");
        assert_eq!(intents.read(paste).await, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_text_goes_also_when_nothing_is_there_to_read_the_pictures() {
        let project = Project::with(&[("plan.png", PICTURE)]).await;
        let files = project.files.clone();
        project.close().await;
        let copied = copied(PICTURE).expect("it can go");
        let look = Question::new("Look at @plan.png").with_images([copied]);
        let (said, attached) = files.prepare(&look).await;
        assert_eq!(said, look);
        assert!(attached.unread);
        // The one that was copied needs no file.
        assert_eq!(attached.pictures, 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_copied_picture_goes_before_the_ones_the_text_names() {
        let project = Project::with(&[("plan.png", PICTURE)]).await;
        let copied = copied(&[PICTURE, b", another one"].concat()).expect("it can go");
        let look = Question::new("Is it the one in @plan.png?").with_images([copied.clone()]);
        let (said, attached) = project.files.prepare(&look).await;
        assert_eq!(attached.pictures, 2);
        let names: Vec<_> = said.images.iter().map(|it| it.name.as_deref()).collect();
        assert_eq!(names, [Some(COPIED), Some("plan.png")]);
        // The named one is read again by its name.
        assert_eq!(said.attached(), [copied]);

        // The same picture goes once.
        let look = Question::new("@plan.png")
            .with_images([acton_ai::mention::copied(PICTURE).expect("it can go")]);
        assert_eq!(project.files.prepare(&look).await.1.pictures, 1);
        project.close().await;
    }
}
