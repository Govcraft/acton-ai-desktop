//! The skills of a setup: instructions a person keeps in files, which the
//! model can look through and read when a request calls for one.
//!
//! The engine reads the files and gives the model two tools: one lists the
//! skills and one returns the text of a skill. What is here says where the
//! files are looked for and which skills were read, so that a front end can
//! show them.

use std::path::Path;
use std::sync::Arc;

use acton_ai::config::ActonAIConfig;
use acton_ai::prelude::ActonAI;
use acton_ai::skills::SkillInfo;

/// A skill the engine has read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    /// What the model calls it.
    pub name: Arc<str>,
    /// What it is for, in the words of its file.
    pub description: Arc<str>,
    /// The file it was read from.
    pub file: Arc<Path>,
}

impl From<SkillInfo> for Skill {
    fn from(read: SkillInfo) -> Self {
        Self {
            name: Arc::from(read.name),
            description: Arc::from(read.description),
            file: Arc::from(read.path),
        }
    }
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

/// The skills the engine has read, sorted by name. `None` when the setup
/// names no place to look, and none of them when nothing there was a skill.
#[must_use]
pub fn read(ai: &ActonAI) -> Option<Arc<[Skill]>> {
    ai.skills()
        .map(|read| read.list().into_iter().map(Skill::from).collect())
}

/// What the model is told when it has skills. The tools say what they do,
/// and this says when to use them.
#[must_use]
pub fn told(skills: &[Skill]) -> Option<&'static str> {
    (!skills.is_empty()).then_some(
        "The person keeps skills for you: written instructions for certain kinds of work. Look \
         at the list once, with `list_skills`, before the first request that one might cover. \
         When one fits, read it with `activate_skill` and follow it.",
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn skill() -> Skill {
        Skill {
            name: Arc::from("release-notes"),
            description: Arc::from("Write release notes."),
            file: Arc::from(Path::new("/home/dana/skills/release-notes/SKILL.md")),
        }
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
        assert_eq!(told(&[]), None);
        assert!(told(&[skill()]).is_some_and(|told| told.contains("list_skills")));
    }
}
