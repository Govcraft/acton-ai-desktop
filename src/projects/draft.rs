//! A file of a project's that the person is changing.
//!
//! It can be changed as a form and as text. Both begin with the file as it
//! was when it was opened, and what is saved never writes over a change that
//! somebody made to the file since: the engine refuses that, and a window
//! can say so before.
//!
//! Pure functions. A front end has the fields.

use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::agreements::FileShown;
use acton_ai::projects::{FoundProject, ProjectFile, ProjectFileError, ProjectList, SaveProjectTo};

/// The file a change begins with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    /// The file as it was read.
    pub shown: FileShown,
    /// All of its text.
    pub text: Arc<str>,
}

impl From<&FoundProject> for Base {
    fn from(found: &FoundProject) -> Self {
        Self {
            shown: found.shown.clone(),
            text: Arc::clone(&found.text),
        }
    }
}

impl Base {
    /// The name of a project whose file sets none: the file's own.
    fn called(&self) -> String {
        let name = self.shown.path.file_stem();
        name.map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    /// The file's project, when its text is one's.
    ///
    /// # Errors
    ///
    /// Says what is wrong with the text.
    pub fn project(&self) -> Result<ProjectFile, ProjectFileError> {
        ProjectFile::parse(&self.text, &self.called())
    }

    /// What its project is called, or else the file.
    #[must_use]
    pub fn name(&self) -> String {
        self.project()
            .map_or_else(|_| self.called(), |project| project.name)
    }

    /// The files of `list` that can be changed, with those that are no
    /// project's yet.
    fn all(list: &ProjectList) -> impl Iterator<Item = Self> + '_ {
        let broken = list.problems().iter().filter_map(|problem| {
            let (shown, text) = problem.read.clone()?;
            Some(Self { shown, text })
        });
        list.iter().map(Self::from).chain(broken)
    }

    /// How the file stands to this now that `list` was read.
    #[must_use]
    pub fn since(&self, list: &ProjectList) -> Since {
        match Self::all(list).find(|now| now.shown.path == self.shown.path) {
            Some(now) if now.shown == self.shown => Since::Same,
            Some(now) => Since::Changed(Box::new(now)),
            None => Since::Gone,
        }
    }
}

/// What became of a file since it was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Since {
    /// It says what it said.
    Same,
    /// Somebody changed it. This is what it is now.
    Changed(Box<Base>),
    /// It is not there any more.
    Gone,
}

/// The text a form has: `project` in the file it was filled from, or as a
/// new file.
///
/// # Errors
///
/// Says what can't be.
pub fn text_of(project: &ProjectFile, base: Option<&Base>) -> Result<String, ProjectFileError> {
    match base {
        Some(base) => project.written_into(&base.text),
        None => project.to_text(),
    }
}

/// The project a text is, for a form. `base` is the file it began with.
///
/// # Errors
///
/// Says what is wrong with the text.
pub fn project_of(text: &str, base: Option<&Base>) -> Result<ProjectFile, ProjectFileError> {
    let called = base.map(Base::called).unwrap_or_default();
    ProjectFile::parse(text, &called)
}

/// Where a text is saved that began with `base`. A file that is `gone`
/// meanwhile is made anew.
#[must_use]
pub fn goes_to(base: Option<&Base>, gone: bool) -> SaveProjectTo {
    match base {
        Some(base) if !gone => SaveProjectTo::Over(base.shown.clone()),
        _ => SaveProjectTo::New,
    }
}

/// What the person saw in the file while they typed, for telling which of the
/// commands that check the tasks' work are theirs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Typing {
    /// The file's project in each version that they saw. Empty for one that
    /// they made.
    pub before: Vec<ProjectFile>,
    /// Their home folder.
    pub home: PathBuf,
}

impl Typing {
    /// What they saw in `had`. `None` when a version can't be read: a command
    /// of somebody else's may be in it, and then they are asked about all.
    #[must_use]
    pub fn over(had: &[&Base], home: PathBuf) -> Option<Self> {
        let before = had.iter().map(|base| base.project().ok());
        let before = before.collect::<Option<_>>()?;
        Some(Self { before, home })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_that_can_not_be_read_leaves_nothing_for_typed() {
        let home = PathBuf::from("/home/me");
        let (good, bad) = (base(TEXT), base("no project"));
        let typing = Typing::over(&[&good], home.clone()).expect("it is read");
        assert_eq!(typing.before, [good.project().expect("it is a project's")]);
        assert_eq!(Typing::over(&[&good, &bad], home.clone()), None);
        let made = Typing::over(&[], home).expect("there was nothing to read");
        assert!(made.before.is_empty());
    }

    const TEXT: &str = "---\n# mine\nproviders: [local]\ncolor: red\n---\nBe brief.\n";

    fn base(text: &str) -> Base {
        Base {
            shown: FileShown::new("/home/dana/.agents/projects/shop.md", text),
            text: Arc::from(text),
        }
    }

    #[test]
    fn a_form_changes_only_what_was_changed_in_it() {
        let base = base(TEXT);
        let mut project = base.project().expect("it is a project's");
        assert_eq!(project.name, "shop");
        project.goal = Some("Open in May".to_owned());

        let text = text_of(&project, Some(&base)).expect("it can be written");

        assert!(text.contains("# mine\n") && text.contains("color: red\n"));
        assert!(text.contains("goal: Open in May\n"));
        assert_eq!(project_of(&text, Some(&base)), Ok(project));
    }

    #[test]
    fn a_project_without_a_file_is_written_whole() {
        let project = ProjectFile::new("The shop");
        let text = text_of(&project, None).expect("it can be written");
        assert_eq!(project_of(&text, None), Ok(project));
        assert!(text_of(&ProjectFile::new(""), None).is_err());
    }

    #[test]
    fn a_file_that_is_gone_is_made_anew() {
        let base = base(TEXT);
        assert_eq!(base.since(&ProjectList::default()), Since::Gone);
        let over = SaveProjectTo::Over(base.shown.clone());
        assert_eq!(goes_to(Some(&base), false), over);
        assert_eq!(goes_to(Some(&base), true), SaveProjectTo::New);
        assert_eq!(goes_to(None, false), SaveProjectTo::New);
    }
}
