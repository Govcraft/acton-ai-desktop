//! The `AGENTS.md` files that steer the model, and what the person said
//! about each.
//!
//! A project's file comes from whoever wrote the project, and its text goes
//! to the model with every message. So the app shows such a file first and
//! asks. The engine's library finds and reads the files, and it keeps the
//! answers ([`acton_ai::agreements`]). The person's own
//! `~/.agents/AGENTS.md` is theirs, and it is used without a question.
//!
//! - [`state`] decides, as a pure function of what was read and answered,
//!   which files are in force and which ones the person is asked about.
//! - [`actor`] is the one owner of that state. It looks at the files again
//!   before each question to the model, so a file that has changed is not
//!   used until the person has seen the change.
//!
//! Nothing here says how the question looks: a front end draws the
//! [`InstructionsView`] and sends an [`Intent`].

use std::path::{Path, PathBuf};

use acton_ai::instructions::{AgentInstructions, InstructionScope, InstructionsError};

use crate::library::Place;
use crate::trust::{self, Reach};

pub mod actor;
pub mod state;

pub use actor::{Feed, InForceNow, Intent, Intents, Start, configure};
pub use state::{File, InForce, InstructionsView, Standing};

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
    /// The person's answers are kept where the model's tools work, so a
    /// tool could give an answer in the person's place.
    InReach,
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

    /// The same, unless the answers are where the tools in `folder` work.
    #[must_use]
    pub fn out_of_reach(self, folder: Option<&Path>) -> Self {
        let Self::On(places) = &self else {
            return self;
        };
        let kept: Vec<PathBuf> = places.kept_in().map(Path::to_owned).into_iter().collect();
        match folder.map(|folder| trust::reach(folder, &kept)) {
            None | Some(Reach::Apart) => self,
            Some(Reach::Inside | Reach::Holds) => Self::Off(Off::InReach),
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

/// What a run that keeps its chats in `place` uses, for a person whose
/// home folder is `home`.
///
/// The answers are kept beside the chats. So the rule for the chats holds
/// for them too: a run that is not the person's own never writes to the
/// person's folder.
#[must_use]
pub fn wanted(place: &Place, home: Option<&Path>) -> Wanted {
    place
        .answers()
        .map_or(Wanted::Off(Off::NoPlace), |answers| {
            Wanted::On(Places {
                answers,
                own: home.map(|home| home.join(OWN[0]).join(OWN[1])),
            })
        })
}

/// Reads the files for a chat whose tools work in `folder`: the project's,
/// from its root down to the folder, and then the person's `own`.
///
/// A chat with no folder has no project, and gets the person's own file
/// alone.
///
/// # Errors
///
/// When the folder cannot be resolved.
pub fn read(
    folder: Option<&Path>,
    own: Option<&Path>,
) -> Result<Option<AgentInstructions>, InstructionsError> {
    if let Some(folder) = folder {
        // The engine's own rule for where a project starts.
        let root = AgentInstructions::discover(folder)?;
        return AgentInstructions::discover_with_root(folder, root.workspace_root(), own).map(Some);
    }
    let Some((own, beside)) = own.and_then(|own| Some((own, own.parent()?))) else {
        return Ok(None);
    };
    if !beside.is_dir() {
        return Ok(None);
    }
    // The file is looked for by its place, and the folder it is in is no
    // project.
    AgentInstructions::discover_with_root(beside, beside, Some(own))
        .map(|found| Some(found.keeping(|layer| layer.scope == InstructionScope::User)))
}

/// The prompt a question is sent with: what the app says, and then the
/// files in force.
#[must_use]
pub fn prompt_with(base: &str, fragment: &str) -> String {
    if fragment.is_empty() {
        base.to_owned()
    } else {
        format!("{base}\n\n{fragment}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::place::Unsaved;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn places(answers: &Path) -> Places {
        Places {
            answers: answers.to_owned(),
            own: None,
        }
    }

    #[test]
    fn the_answers_are_kept_beside_the_chats_or_nowhere() {
        let home = Path::new("/home/dana");
        let kept = Place::File(PathBuf::from("/data/acton-ai-desktop/chats.db"));

        assert_eq!(
            wanted(&kept, Some(home)),
            Wanted::On(Places {
                answers: PathBuf::from("/data/acton-ai-desktop/agreed-files.jsonl"),
                own: Some(PathBuf::from("/home/dana/.agents/AGENTS.md")),
            })
        );
        assert_eq!(
            wanted(&Place::Memory(Unsaved::Driven), Some(home)),
            Wanted::Off(Off::NoPlace)
        );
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

    #[test]
    fn answers_the_tools_could_write_are_not_trusted() -> Outcome {
        let data = tempfile::tempdir()?;
        let project = tempfile::tempdir()?;
        let app = data.path().join("app");
        std::fs::create_dir(&app)?;
        let on = Wanted::On(places(&app.join("agreed-files.jsonl")));

        assert_eq!(on.clone().out_of_reach(None), on);
        assert_eq!(on.clone().out_of_reach(Some(project.path())), on);
        for folder in [data.path(), app.as_path()] {
            assert_eq!(
                on.clone().out_of_reach(Some(folder)),
                Wanted::Off(Off::InReach)
            );
        }
        Ok(())
    }

    #[test]
    fn a_chat_with_no_folder_gets_the_persons_own_file_alone() -> Outcome {
        let home = tempfile::tempdir()?;
        let own = home.path().join("AGENTS.md");
        assert!(read(None, Some(&own))?.is_some_and(|found| found.is_empty()));
        std::fs::write(&own, "Be brief.")?;

        let found = read(None, Some(&own))?.ok_or("the file is there")?;

        let scopes: Vec<_> = found.layers().iter().map(|layer| layer.scope).collect();
        assert_eq!(scopes, [InstructionScope::User]);
        assert!(read(None, None)?.is_none());
        assert!(read(None, Some(Path::new("/no/such/AGENTS.md")))?.is_none());
        Ok(())
    }

    #[test]
    fn a_project_is_read_from_its_root_down() -> Outcome {
        let project = tempfile::tempdir()?;
        let inner = project.path().join("inner");
        std::fs::create_dir_all(project.path().join(".git"))?;
        std::fs::create_dir(&inner)?;
        std::fs::write(project.path().join("AGENTS.md"), "Of the project.")?;
        std::fs::write(inner.join("AGENTS.md"), "Of the folder.")?;

        let found = read(Some(&inner), None)?.ok_or("there is a folder")?;

        let texts: Vec<_> = found
            .layers()
            .iter()
            .map(|layer| layer.content.as_str())
            .collect();
        assert_eq!(texts, ["Of the project.", "Of the folder."]);
        Ok(())
    }

    #[test]
    fn a_prompt_with_no_files_is_the_apps_own() {
        assert_eq!(prompt_with("Base.", ""), "Base.");
        assert_eq!(prompt_with("Base.", "## More"), "Base.\n\n## More");
    }
}
