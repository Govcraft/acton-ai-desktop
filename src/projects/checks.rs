//! The commands that check the tasks' work, as a person types them: one for
//! every folder of a project, or one for each.
//!
//! Pure functions. A front end has the fields.

use std::path::{Path, PathBuf};

use acton_ai::projects::{CheckCommands, ProjectFile};

/// The commands as they are typed. An empty one is none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Typed {
    /// Whether each folder has its own.
    pub by_folder: bool,
    /// The one for every folder.
    pub one: String,
    /// The one of each folder that has a field, by the folder as the project
    /// writes it.
    pub each: Vec<(PathBuf, String)>,
}

impl Typed {
    /// The commands of `project` as somebody types them.
    #[must_use]
    pub fn of(project: &ProjectFile) -> Self {
        let own = |folder: &PathBuf| {
            let own = project.check_in(folder).unwrap_or_default();
            (folder.clone(), own.to_owned())
        };
        let each: Vec<_> = project.folders.iter().map(own).collect();
        let (by_folder, one) = match &project.check {
            None => (false, String::new()),
            Some(CheckCommands::One(command)) => (false, command.clone()),
            // With one folder there is one field.
            Some(_) => match each.as_slice() {
                [(_, command)] => (false, command.clone()),
                _ => (true, String::new()),
            },
        };
        Self {
            by_folder,
            one,
            each,
        }
    }

    /// The command for `folder`, as the project writes it.
    #[must_use]
    pub fn command_in(&self, folder: &Path) -> Option<&str> {
        let typed = if self.by_folder {
            let own = self.each.iter().find(|(of, _)| of == folder);
            own.map(|(_, command)| command.as_str())
        } else {
            Some(self.one.as_str())
        };
        typed.map(str::trim).filter(|command| !command.is_empty())
    }

    /// What the file of `project` says for them. It stays as it is where
    /// nothing else was typed.
    #[must_use]
    pub fn written_for(&self, project: &ProjectFile) -> Option<CheckCommands> {
        let folders = &project.folders;
        let had = Self::of(project);
        let same = folders
            .iter()
            .all(|folder| self.command_in(folder) == had.command_in(folder));
        if same && !folders.is_empty() && self.by_folder == had.by_folder {
            return project.check.clone();
        }
        if !self.by_folder {
            let one = self.one.trim();
            return (!one.is_empty()).then(|| CheckCommands::One(one.to_owned()));
        }
        let own = folders.iter().filter_map(|folder| {
            let command = self.command_in(folder)?;
            Some((named(folder, folders), command.to_owned()))
        });
        let own: Vec<_> = own.collect();
        (!own.is_empty()).then_some(CheckCommands::ByFolder(own))
    }
}

/// What the file calls `folder`: its own name, or all of it where another
/// has the same name.
fn named(folder: &Path, folders: &[PathBuf]) -> String {
    let name = folder.file_name();
    let alike = folders.iter().filter(|other| other.file_name() == name);
    match name {
        Some(name) if alike.count() == 1 => name.to_string_lossy().into_owned(),
        _ => folder.to_string_lossy().into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(folders: &[&str], check: Option<CheckCommands>) -> ProjectFile {
        let mut project = ProjectFile::new("Shop");
        project.folders = folders.iter().map(PathBuf::from).collect();
        project.check = check;
        project
    }

    #[test]
    fn a_file_stays_as_it_is_where_nothing_was_typed() {
        let by = |names: &[(&str, &str)]| {
            let own = names
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()));
            Some(CheckCommands::ByFolder(own.collect()))
        };
        for (folders, check) in [
            (&["~/server", "~/web"][..], by(&[("server", "cargo test")])),
            (&["~/server"], by(&[("server", "cargo test")])),
            (&["~/server"], Some(CheckCommands::One("make".to_owned()))),
            (&[], Some(CheckCommands::One("make".to_owned()))),
            (&["~/server"], None),
        ] {
            let project = project(folders, check.clone());
            assert_eq!(Typed::of(&project).written_for(&project), check);
        }
    }

    #[test]
    fn each_folder_can_have_its_own() {
        let project = project(&["~/a/web", "~/b/web", "~/server"], None);
        let mut typed = Typed::of(&project);
        typed.one = " make test ".to_owned();
        let one = CheckCommands::One("make test".to_owned());
        assert_eq!(typed.written_for(&project), Some(one));

        typed.by_folder = true;
        assert_eq!(typed.written_for(&project), None);
        typed.each[1].1 = "npm test".to_owned();
        typed.each[2].1 = "cargo test ".to_owned();
        let own = [("~/b/web", "npm test"), ("server", "cargo test")];
        let own = own.map(|(name, command)| (name.to_owned(), command.to_owned()));
        let written = Some(CheckCommands::ByFolder(own.to_vec()));
        assert_eq!(typed.written_for(&project), written);

        let mut again = project;
        again.check = written;
        let again = Typed::of(&again);
        assert!(again.by_folder);
        assert_eq!(again.command_in(Path::new("~/a/web")), None);
        assert_eq!(again.command_in(Path::new("~/b/web")), Some("npm test"));
    }
}
