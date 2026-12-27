//! Skills: instructions kept in files, each for one kind of work. The model
//! can look through them and read one when a request calls for it, and the
//! person can start one by its name.
//!
//! The engine reads the files, gives the model its two tools for them and
//! keeps what the person said about a project's skills. What is here says
//! where the files are looked for, which skills there are, what a line the
//! person typed does with them, and carries their answers to the engine. A
//! front end shows that in its own way.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::agreements::{Answer, FileShown};
use acton_ai::config::ActonAIConfig;
use acton_ai::instructions::{AnswerError, Standing};
use acton_ai::prelude::ActonAI;
use acton_ai::skills::{
    LoadedSkill, ProjectSkill, SkillFolders, SkillRegistry, SkillSource, StartedSkill, called,
};
use tokio::sync::{mpsc, watch};

/// The person's own skills, in their home folder.
const OWN: [&str; 2] = [".agents", "skills"];

/// What stands before a name to say that a skill is meant.
const BY_KIND: &str = "skill:";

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

/// A skill the engine has read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    /// What the model calls it, and the person types after a `/`.
    pub name: Arc<str>,
    /// What it is for, in the words of its file.
    pub description: Arc<str>,
    /// The file it was read from.
    pub file: Arc<Path>,
    /// Who keeps it there.
    pub source: SkillSource,
    /// What the person said about it, for one of the project.
    pub standing: Option<Standing>,
    /// The file as they are shown it, for one of the project.
    pub shown: Option<FileShown>,
    /// Whether some other apps would run commands while they read it. The
    /// engine never does: the model reads them as text.
    pub has_commands: bool,
}

impl Skill {
    fn of(read: &LoadedSkill, source: SkillSource) -> Self {
        Self {
            name: Arc::from(read.name()),
            description: Arc::from(read.description()),
            file: Arc::from(read.info.path.as_path()),
            source,
            standing: None,
            shown: None,
            has_commands: read.has_commands(),
        }
    }

    /// Whether the person is shown its text and asked before it is used.
    #[must_use]
    pub fn asks_first(&self) -> bool {
        self.standing.is_some_and(|standing| !standing.in_force())
    }
}

/// All there are, sorted by name: also those of the project that wait for
/// the person's word.
#[must_use]
pub fn all(read: &SkillRegistry) -> Vec<Skill> {
    let theirs = |skill: &ProjectSkill| Skill {
        standing: Some(skill.standing),
        shown: Some(skill.shown.clone()),
        ..Skill::of(&skill.skill, SkillSource::Project)
    };
    let others = read.iter().filter_map(|skill| {
        let source = read.source(skill.name())?;
        (source != SkillSource::Project).then(|| Skill::of(skill, source))
    });
    let mut all: Vec<Skill> = others.chain(read.of_project().map(theirs)).collect();
    all.sort_by(|one, other| one.name.cmp(&other.name));
    all
}

/// What a line that a person typed does with a skill.
#[derive(Clone, Debug)]
pub enum Starts<'a> {
    /// It starts this one.
    Skill(StartedSkill),
    /// It names one of the project's that the person has to say yes to
    /// first.
    Asks(&'a ProjectSkill),
}

/// The skill that `typed` starts, as `/name` or `/skill:name` with what is
/// said to it behind. `None` for any other text: a path that begins with a
/// `/` is one.
///
/// Only for what the person typed, never for a text a model or a tool
/// wrote.
#[must_use]
pub fn started<'a>(read: &'a SkillRegistry, typed: &str) -> Option<Starts<'a>> {
    let called = called(typed)?;
    if let Some(skill) = read.get(called.name) {
        return Some(Starts::Skill(StartedSkill::new(skill, called.arguments)));
    }
    let mut waiting = read.waiting();
    waiting
        .find(|theirs| theirs.skill.name() == called.name)
        .map(Starts::Asks)
}

/// The skills whose name the person may be typing, sorted by name. None
/// once the name is over.
#[must_use]
pub fn offered(read: &SkillRegistry, typed: &str) -> Vec<Skill> {
    let Some(begun) = typed.strip_prefix('/') else {
        return Vec::new();
    };
    let begun = begun.strip_prefix(BY_KIND).unwrap_or(begun).to_lowercase();
    if begun.contains(char::is_whitespace) {
        return Vec::new();
    }
    let mut fits = all(read);
    fits.retain(|skill| {
        // One with a space in its name can't be called by it.
        !skill.name.contains(char::is_whitespace) && skill.name.to_lowercase().starts_with(&begun)
    });
    fits
}

/// What a person who began with `typed` types to start the skill `name`,
/// with room behind it for what they say to it.
#[must_use]
pub fn call(typed: &str, name: &str) -> String {
    let typed = typed.strip_prefix('/').unwrap_or_default();
    let kind = if typed.starts_with(BY_KIND) {
        BY_KIND
    } else {
        ""
    };
    format!("/{kind}{name} ")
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
    /// The engine is stopping. Nothing after this is carried.
    Closed,
}

/// A front end's end for saying what the person answers about a project's
/// skills. Sending never waits.
#[derive(Clone, Debug)]
pub struct Answers(mpsc::UnboundedSender<Inbound>);

impl Answers {
    /// Says what the person answered about the skill they were shown.
    pub fn send(&self, shown: FileShown, answer: Answer) {
        self.deliver(Inbound::Answer { shown, answer });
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
    /// For the person's answers.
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
    /// Hands each answer to the engine and publishes what came of it, until
    /// the queue is closed. The engine's own actor keeps the answers, one
    /// after the other, and decides which skills are in use.
    pub(crate) async fn carry(mut self, ai: ActonAI) {
        while let Some(Inbound::Answer { shown, answer }) = self.inlet.recv().await {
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
#[must_use]
pub fn told(read: Option<&SkillRegistry>) -> Option<&'static str> {
    read.is_some_and(|read| !read.is_empty()).then_some(
        "There are skills for you: written instructions for certain kinds of work. Look \
         at the list once, with `list_skills`, before the first request that one might cover. \
         When one fits, read it with `activate_skill` and follow it.",
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use acton_ai::skills::SkillInfo;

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

    fn names(read: &SkillRegistry, typed: &str) -> Vec<String> {
        let fits = offered(read, typed);
        fits.iter().map(|skill| skill.name.to_string()).collect()
    }

    #[test]
    fn the_names_that_fit_are_there_until_the_name_is_over() {
        let read = read(&["review", "release-notes", "deploy", "two words"]);
        assert_eq!(names(&read, "/"), ["deploy", "release-notes", "review"]);
        assert_eq!(names(&read, "/re"), ["release-notes", "review"]);
        assert_eq!(names(&read, "/skill:RE"), ["release-notes", "review"]);
        for typed in ["", "re", "/x", "/review ", "/review it", "see /re", " /re"] {
            assert!(names(&read, typed).is_empty(), "{typed:?}");
        }
        assert_eq!(call("/re", "review"), "/review ");
        assert_eq!(call("/skill:", "review"), "/skill:review ");
    }

    #[test]
    fn a_line_starts_the_skill_it_names_with_what_is_said_to_it() {
        let read = read(&["review"]);
        for typed in [
            "/review main.rs",
            "/skill:review main.rs",
            "  /review main.rs ",
        ] {
            let Some(Starts::Skill(started)) = started(&read, typed) else {
                panic!("{typed:?} starts one");
            };
            assert_eq!(&*started.name, "review");
            assert_eq!(&*started.text, "Look at main.rs first.");
        }
        for typed in [
            "review main.rs",
            "/usr/bin/review",
            "/Review",
            "/",
            "!/review",
        ] {
            assert!(started(&read, typed).is_none(), "{typed:?}");
        }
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
    fn the_model_is_told_of_skills_only_where_there_are_some() {
        assert_eq!(told(None), None);
        assert_eq!(told(Some(&SkillRegistry::default())), None);
        assert!(told(Some(&read(&["review"]))).is_some_and(|told| told.contains("list_skills")));
    }
}
