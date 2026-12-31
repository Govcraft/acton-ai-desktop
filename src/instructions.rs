//! Whether a chat uses `AGENTS.md` files, and a front end's way to them.
//!
//! A project's file comes from whoever wrote the project, and its text goes
//! to the model with every message. So the app shows such a file first and
//! asks. The engine's library does the rest: [`InstructionFiles`] finds and
//! reads the files, knows what the person answered about each, and looks
//! again before each question to the model, so a file that has changed is
//! not used until the person has seen the change. The answers are kept by
//! [`acton_ai::agreements`]. The person's own `~/.agents/AGENTS.md` is
//! theirs, and it is used without a question.
//!
//! What is here is the app's: which files a run uses at all ([`Wanted`]),
//! and the two ends a front end has outside the actors, a [`Feed`] to read
//! and [`Intents`] to answer with. Nothing here says how the question
//! looks.
//!
//! [`InstructionFiles`]: acton_ai::instructions::InstructionFiles

use std::path::{Path, PathBuf};

use acton_ai::agreements::{Answer, FileShown};
use acton_ai::instructions::{
    AnswerAbout, AskAgain, DecideLater, InstructionsView, LeftOutNews, LeftOutTold, LookNow,
};
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::{ActorHandle, ActorHandleInterface as _, SupervisedChild};

/// The person's own file, in their home folder.
const OWN: [&str; 2] = [".agents", "AGENTS.md"];

/// Where an engine finds what it needs for the files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    /// The file the person's answers are kept in.
    pub answers: PathBuf,
    /// The person's own instructions, which need no answer.
    pub own: Option<PathBuf>,
}

/// Why an engine uses no `AGENTS.md` at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Off {
    /// This run was started without them.
    #[default]
    ThisRun,
    /// The setup file says `agents_md = false`.
    Setup,
    /// There is nowhere to keep the person's answers.
    NoPlace,
}

/// Whether an engine is to use the files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// It is, with these places.
    On(Places),
    /// It is not, and why.
    Off(Off),
}

impl Default for Wanted {
    fn default() -> Self {
        Self::Off(Off::default())
    }
}

impl Wanted {
    /// The same, unless the setup says no. A setup can only take the files
    /// away.
    #[must_use]
    pub fn allowed_by(self, setup: bool) -> Self {
        match self {
            Self::On(_) if !setup => Self::Off(Off::Setup),
            other => other,
        }
    }

    /// The folder the person's answers are kept in, where they are.
    #[must_use]
    pub fn kept_in(&self) -> Option<&Path> {
        match self {
            Self::On(places) => places.kept_in(),
            Self::Off(_) => None,
        }
    }
}

impl Places {
    /// The folder the answers are kept in.
    #[must_use]
    pub fn kept_in(&self) -> Option<&Path> {
        self.answers.parent()
    }
}

/// What a run that keeps the person's answers in the file `answers` uses,
/// for a person whose home folder is `home`.
///
/// Which file that is, [`crate::library::place::answers`] says.
#[must_use]
pub fn wanted(answers: Option<PathBuf>, home: Option<&Path>) -> Wanted {
    answers.map_or(Wanted::Off(Off::NoPlace), |answers| {
        Wanted::On(Places {
            answers,
            own: home.map(|home| home.join(OWN[0]).join(OWN[1])),
        })
    })
}

/// What a front end says about the files.
#[derive(Clone, Debug)]
pub enum Intent {
    /// The person answered about a file they were shown.
    Answer {
        /// The file, as they were shown it.
        shown: FileShown,
        /// What they said.
        answer: Answer,
    },
    /// The person wants to decide about a file later. This chat does not
    /// ask about it again, unless it changes.
    Later {
        /// The file, as they were shown it.
        shown: FileShown,
    },
    /// The person wants to be asked again about a file they left out or put
    /// off.
    AskAgain {
        /// The file.
        shown: FileShown,
    },
    /// The person has read which files cannot be used.
    Told {
        /// What they read.
        news: LeftOutNews,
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

/// Carries what the person does from the queue to the engine's actor for
/// the files, until the queue is closed. It follows the actor across a
/// restart.
///
/// Nobody waits for a reply here. What came of an answer, and why one is
/// not kept, is in the view the actor publishes.
pub async fn carry(mut inlet: Inlet, files: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        let Some(files) = files.current() else {
            tracing::warn!("no actor is running to take what was said about a file");
            continue;
        };
        tell(&files, intent).await;
    }
}

/// Tells the engine's actor for the files what the person said.
pub(crate) async fn tell(files: &ActorHandle, intent: Intent) {
    match intent {
        Intent::Answer { shown, answer } => files.send(AnswerAbout { shown, answer }).await,
        Intent::Later { shown } => files.send(DecideLater { shown }).await,
        Intent::AskAgain { shown } => files.send(AskAgain { shown }).await,
        Intent::Told { news } => files.send(LeftOutTold { news }).await,
        Intent::Look => files.send(LookNow).await,
    }
}

/// A front end's end for reading what there is.
#[derive(Clone, Debug)]
pub struct Feed {
    off: Option<Off>,
    files: watch::Receiver<InstructionsView>,
}

impl Feed {
    /// A feed of what is put in `files`.
    #[must_use]
    pub const fn of(files: watch::Receiver<InstructionsView>) -> Self {
        Self { off: None, files }
    }

    /// The feed of an engine that uses no such file. It has none, and that
    /// never changes.
    #[must_use]
    pub fn none(why: Off) -> Self {
        Self {
            off: Some(why),
            files: watch::channel(InstructionsView::default()).1,
        }
    }

    /// The files as they are published, for an actor that follows them.
    #[must_use]
    pub(crate) fn published(&self) -> watch::Receiver<InstructionsView> {
        self.files.clone()
    }

    /// Why there are no files, for an engine that uses none.
    #[must_use]
    pub const fn off(&self) -> Option<Off> {
        self.off
    }

    /// The files as they stand now.
    #[must_use]
    pub fn latest(&mut self) -> InstructionsView {
        self.files.borrow_and_update().clone()
    }

    /// Waits until something has changed since the files were last read
    /// here. Returns `false` once nothing ever will again.
    pub async fn changed(&mut self) -> bool {
        self.files.changed().await.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(answers: &Path) -> Places {
        Places {
            answers: answers.to_owned(),
            own: None,
        }
    }

    #[test]
    fn without_a_place_for_the_answers_no_file_is_used() {
        let home = Path::new("/home/dana");
        let answers = PathBuf::from("/config/agreed/files.jsonl");

        assert_eq!(
            wanted(Some(answers.clone()), Some(home)),
            Wanted::On(Places {
                answers,
                own: Some(PathBuf::from("/home/dana/.agents/AGENTS.md")),
            })
        );
        assert_eq!(wanted(None, Some(home)), Wanted::Off(Off::NoPlace));
    }

    #[test]
    fn a_setup_can_only_take_the_files_away() {
        let on = Wanted::On(places(Path::new("/data/agreed-files.jsonl")));

        assert_eq!(on.clone().allowed_by(true), on);
        assert_eq!(on.allowed_by(false), Wanted::Off(Off::Setup));
        assert_eq!(
            Wanted::Off(Off::NoPlace).allowed_by(true),
            Wanted::Off(Off::NoPlace)
        );
    }

    #[tokio::test]
    async fn an_engine_that_uses_no_file_says_why_and_nothing_follows() {
        let mut feed = Feed::none(Off::Setup);

        assert_eq!(feed.off(), Some(Off::Setup));
        assert_eq!(feed.latest(), InstructionsView::default());
        assert!(!feed.changed().await);
    }
}
