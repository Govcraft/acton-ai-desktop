//! Skills: instructions kept in files, each for one kind of work. The model
//! can look through them and read one when a request calls for it, and the
//! person can start one by its name.
//!
//! The engine reads the files, gives the model its two tools for them and
//! keeps what the person said about a project's skills. It also says which
//! skills there are, which a name that is being typed fits, and what a line
//! does with them ([`SkillRegistry::all`], [`SkillRegistry::offered`] and
//! [`SkillRegistry::starts`]). What is here says where the files are looked
//! for, asks the engine to look again, and carries the person's answers to
//! it. A front end shows that in its own way.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::agreements::{Answer, FileShown};
use acton_ai::config::ActonAIConfig;
use acton_ai::instructions::{AnswerError, Standing};
use acton_ai::prelude::ActonAI;
use acton_ai::skills::{ProjectSkill, SkillFolders, SkillRegistry};
use tokio::sync::{mpsc, watch};

use crate::plan_first;

/// The person's own skills, in their home folder.
const OWN: [&str; 2] = [".agents", "skills"];

/// Where the skills are that no setup names: the person's own and those of
/// a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    /// The file with what the person answered about a project's files.
    pub answers: PathBuf,
    /// The folder of the person's own skills. `None` leaves them out.
    pub own: Option<PathBuf>,
}

impl Places {
    /// The folder the answers are kept in, which no tool may write to.
    #[must_use]
    pub fn kept_in(&self) -> Option<&Path> {
        self.answers.parent()
    }

    /// The folders the engine reads for a chat about `folder`.
    pub(crate) fn folders(&self, folder: &Path) -> SkillFolders {
        let folders = SkillFolders::new().with_project(folder, &self.answers);
        match &self.own {
            Some(own) => folders.with_own_in(own),
            None => folders,
        }
    }
}

/// Where a run that keeps the person's answers in the file `answers` finds
/// skills, for a person whose home folder is `home`. A run that keeps none
/// reads only the skills its setup names.
///
/// Which file that is, [`crate::library::place::answers`] says.
#[must_use]
pub fn wanted(answers: Option<PathBuf>, home: Option<&Path>) -> Option<Places> {
    answers.map(|answers| Places {
        answers,
        own: home.map(|home| home.join(OWN[0]).join(OWN[1])),
    })
}

/// Whether the app has a command of its own by this name, which a skill of
/// the same name would have to stand behind. Only what is said about a plan
/// is typed. Everything else that is a command in a terminal is a button
/// here.
#[must_use]
pub fn is_command(name: &str) -> bool {
    matches!(name, plan_first::PLAN | plan_first::GO)
}

/// The skills as a front end reads them.
#[derive(Clone, Debug, Default)]
pub struct SkillsView {
    /// What the engine has read. `None` where the chat has no skills: its
    /// model has no tools, or the setup wants none.
    pub read: Option<Arc<SkillRegistry>>,
    /// Whether the engine looks where the person and a project keep skills
    /// by custom, besides the places a setup names.
    pub by_custom: bool,
    /// Whether an answer of the person's is being kept.
    pub keeping: bool,
    /// Why the last answer was not kept.
    pub trouble: Option<Arc<str>>,
}

impl SkillsView {
    /// Whether there is a skill for the model.
    #[must_use]
    pub fn has_any(&self) -> bool {
        self.read.as_deref().is_some_and(|read| !read.is_empty())
    }

    /// The project's skill in this file, as the person was shown it.
    #[must_use]
    pub fn theirs(&self, shown: &FileShown) -> Option<&ProjectSkill> {
        let mut theirs = self.read.as_deref()?.of_project();
        theirs.find(|skill| skill.shown == *shown)
    }

    /// What became of the person's `answer` about the project's skill in
    /// this file. For a view that was published after they gave it.
    #[must_use]
    pub fn became(&self, shown: &FileShown, answer: Answer) -> Became {
        if self.keeping {
            return Became::Waits;
        }
        match self.theirs(shown).map(|theirs| theirs.standing) {
            None => Became::Gone,
            Some(_) if self.trouble.is_some() => Became::NotKept,
            Some(Standing::Answered(kept)) if kept == answer => Became::Kept,
            Some(_) => Became::Waits,
        }
    }
}

/// How far an answer about a project's skill is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Became {
    /// It is being kept.
    Waits,
    /// It counts from now on.
    Kept,
    /// It does not count. [`SkillsView::trouble`] says why.
    NotKept,
    /// The skill is not there any more as it was shown.
    Gone,
}

/// What travels from a front end to the engine.
#[derive(Debug)]
enum Inbound {
    /// The person answered about a skill whose text they were shown.
    Answer { shown: FileShown, answer: Answer },
    /// The person is about to see which skills there are.
    Look,
    /// The engine is stopping. Nothing after this is carried.
    Closed,
}

/// A front end's end for saying what the person answers about a project's
/// skills, and that they are about to see which there are. Sending never
/// waits.
#[derive(Clone, Debug)]
pub struct Answers(mpsc::UnboundedSender<Inbound>);

impl Answers {
    /// Says what the person answered about the skill they were shown.
    pub fn send(&self, shown: FileShown, answer: Answer) {
        self.deliver(Inbound::Answer { shown, answer });
    }

    /// Has the folders looked at again. What was added, changed or taken
    /// away since comes over the [`Feed`]. Say so when the person begins to
    /// type a name and when they open a list of the skills: nobody looks
    /// by themselves.
    pub fn look(&self) {
        self.deliver(Inbound::Look);
    }

    /// An end with nobody at the other.
    #[cfg(test)]
    pub(crate) fn to_nobody() -> Self {
        Self(mpsc::unbounded_channel().0)
    }

    /// Ends the queue: nothing sent after this is carried to the engine.
    pub(crate) fn close(&self) {
        self.deliver(Inbound::Closed);
    }

    fn deliver(&self, inbound: Inbound) {
        // An error means that the engine has stopped.
        let _ = self.0.send(inbound);
    }
}

/// A front end's end for reading which skills there are.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<SkillsView>);

impl Feed {
    /// The skills as they stand now.
    #[must_use]
    pub fn latest(&mut self) -> SkillsView {
        self.0.borrow_and_update().clone()
    }

    /// Waits until something has changed since they were last read here.
    /// Returns `false` once nothing ever will again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// The way between a front end and the engine about the skills.
#[derive(Clone, Debug)]
pub struct Bridge {
    /// For the person's answers, and for a look at the folders.
    pub answers: Answers,
    /// Which skills there are.
    pub feed: Feed,
}

/// The engine's end of a [`Bridge`].
pub(crate) struct Carrier {
    inlet: mpsc::UnboundedReceiver<Inbound>,
    view: watch::Sender<SkillsView>,
}

/// Opens the way about the skills that `ai` has read. `by_custom` is
/// [`SkillsView::by_custom`].
pub(crate) fn open(ai: &ActonAI, by_custom: bool) -> (Bridge, Carrier) {
    let (answers, inlet) = mpsc::unbounded_channel();
    let (view, published) = watch::channel(SkillsView {
        read: ai.skills(),
        by_custom,
        ..SkillsView::default()
    });
    let bridge = Bridge {
        answers: Answers(answers),
        feed: Feed(published),
    };
    (bridge, Carrier { inlet, view })
}

impl Carrier {
    /// Hands each answer to the engine and publishes what came of it, and
    /// each change of the skills, until the queue is closed. The engine's
    /// own actor keeps the answers, one after the other, looks at the
    /// folders and decides which skills are in use.
    pub(crate) async fn carry(mut self, ai: ActonAI) {
        let mut now = ai.watch_skills();
        loop {
            let inbound = tokio::select! {
                biased;
                inbound = self.inlet.recv() => inbound,
                read = next(&mut now) => {
                    self.publish(&read);
                    continue;
                }
            };
            match inbound {
                Some(Inbound::Answer { shown, answer }) => self.answer(&ai, shown, answer).await,
                Some(Inbound::Look) => look(&ai).await,
                Some(Inbound::Closed) | None => return,
            }
        }
    }

    /// Publishes these skills, unless they are the ones that are known.
    fn publish(&self, read: &Arc<SkillRegistry>) {
        self.view.send_if_modified(|view| {
            let known = view.read.as_ref();
            let is_new = known.is_none_or(|known| !Arc::ptr_eq(known, read));
            if is_new {
                view.read = Some(Arc::clone(read));
            }
            is_new
        });
    }

    async fn answer(&self, ai: &ActonAI, shown: FileShown, answer: Answer) {
        self.view.send_modify(|view| {
            view.keeping = true;
            view.trouble = None;
        });
        let kept = ai.answer_about_skill(shown, answer).await;
        self.view.send_modify(|view| {
            view.read = ai.skills();
            view.keeping = false;
            view.trouble = kept.err().map(|error| not_kept(&error));
        });
    }
}

/// Has the engine look at the folders again. What it finds is in
/// [`ActonAI::skills`] once this is over. Without an answer in time the
/// skills are the ones known so far.
pub(crate) async fn look(ai: &ActonAI) {
    if let Err(error) = ai.look_at_skills().await {
        tracing::warn!(%error, "the skills are the ones known so far");
    }
}

/// The skills once they change. Never comes back where they can't.
async fn next(now: &mut Option<watch::Receiver<Arc<SkillRegistry>>>) -> Arc<SkillRegistry> {
    if let Some(now) = now
        && now.changed().await.is_ok()
    {
        return Arc::clone(&now.borrow_and_update());
    }
    std::future::pending().await
}

/// Why an answer does not count.
fn not_kept(error: &AnswerError) -> Arc<str> {
    tracing::warn!(%error, "an answer about a project's skill was not kept");
    Arc::from(error.to_string())
}

/// Has each path the setup writes without a folder in front looked for in
/// `folder`.
///
/// The `acton-ai` command looks in the folder the command itself was
/// started in, which is the folder the chat is about. A window is often
/// started from somewhere else and given its folder afterwards.
#[must_use]
pub fn looked_for_in(mut config: ActonAIConfig, folder: &Path) -> ActonAIConfig {
    if let Some(skills) = &mut config.skills {
        for path in &mut skills.paths {
            // An absolute path is not changed by this.
            *path = folder.join(&path);
        }
    }
    config
}

/// Whether `config` lets the engine look where skills are by custom.
#[must_use]
pub fn by_custom(config: &ActonAIConfig) -> bool {
    let skills = config.skills.as_ref();
    skills.and_then(|skills| skills.folders).unwrap_or(true)
}

/// What the model is told when it has skills. The tools say what they do,
/// and this says when to use them.
pub const TOLD: &str = "There are skills for you: written instructions for certain kinds of work. \
Look at the list once, with `list_skills`, before the first request that one might cover. When one \
fits, read it with `activate_skill` and follow it.";

#[cfg(test)]
pub(crate) mod tests {
    use acton_ai::skills::{LoadedSkill, SkillInfo};

    use super::*;

    /// The skills of these names, each kept by the setup's word.
    pub(crate) fn read(names: &[&str]) -> SkillRegistry {
        let mut read = SkillRegistry::default();
        for name in names {
            let info = SkillInfo {
                name: (*name).to_owned(),
                description: format!("What {name} is for."),
                path: PathBuf::from("/home/dana/skills").join(name),
                tags: Vec::new(),
            };
            read.add(LoadedSkill {
                info,
                content: "Look at $0 first.".to_owned(),
                triggers: Vec::new(),
                enabled_by_default: false,
            });
        }
        read
    }

    #[test]
    fn without_a_place_for_the_answers_only_the_setups_skills_are_read() {
        let home = Path::new("/home/dana");
        let answers = PathBuf::from("/config/agreed/files.jsonl");
        let places = wanted(Some(answers.clone()), Some(home)).expect("there is a place");
        assert_eq!(places.kept_in(), Some(Path::new("/config/agreed")));
        assert_eq!(
            places,
            Places {
                answers,
                own: Some(PathBuf::from("/home/dana/.agents/skills")),
            }
        );
        assert_eq!(wanted(None, Some(home)), None);
    }

    #[test]
    fn a_path_without_a_folder_is_looked_for_in_the_chats() {
        let config = acton_ai::config::from_str(
            "[skills]\npaths = [\"skills\", \"/srv/skills\", \"one.md\"]\n",
        )
        .expect("the test's setup parses");

        let config = looked_for_in(config, Path::new("/home/dana/work"));

        assert_eq!(
            config.skills.expect("the setup names skills").paths,
            [
                PathBuf::from("/home/dana/work/skills"),
                PathBuf::from("/srv/skills"),
                PathBuf::from("/home/dana/work/one.md"),
            ]
        );
    }

    #[test]
    fn a_setup_without_skills_stays_without() {
        let config = looked_for_in(ActonAIConfig::default(), Path::new("/home/dana/work"));

        assert!(config.skills.is_none());
    }

    #[test]
    fn a_chat_has_skills_once_one_was_read() {
        let view = |read| SkillsView {
            read,
            ..SkillsView::default()
        };
        assert!(!view(None).has_any());
        assert!(!view(Some(Arc::default())).has_any());
        assert!(view(Some(Arc::new(read(&["review"])))).has_any());
    }
}
