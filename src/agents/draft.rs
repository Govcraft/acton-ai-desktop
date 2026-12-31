//! A file of an agent's that the person is changing.
//!
//! It can be changed as a form and as text. Both begin with the file as it
//! was when it was opened, and what is saved never writes over a change that
//! somebody made to the file since: the engine refuses that, and a window
//! can say so before.
//!
//! Pure functions. A front end has the fields.

use std::sync::Arc;

use acton_ai::agents::{
    AgentFile, AgentFileError, AgentList, AgentSource, FoundAgent, SaveAgentTo,
};
use acton_ai::agreements::FileShown;

/// The file a change begins with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    /// The file as it was read.
    pub shown: FileShown,
    /// All of its text.
    pub text: Arc<str>,
    /// Whose it is.
    pub source: AgentSource,
}

impl From<&FoundAgent> for Base {
    fn from(found: &FoundAgent) -> Self {
        Self {
            shown: found.shown.clone(),
            text: Arc::clone(&found.text),
            source: found.source,
        }
    }
}

impl Base {
    /// The name of an agent whose file sets none: the file's own.
    fn called(&self) -> String {
        let name = self.shown.path.file_stem();
        name.map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    /// The file's agent, when its text is one's.
    ///
    /// # Errors
    ///
    /// Says what is wrong with the text.
    pub fn agent(&self) -> Result<AgentFile, AgentFileError> {
        AgentFile::parse(&self.text, &self.called())
    }

    /// What its agent is called, or else the file.
    #[must_use]
    pub fn name(&self) -> String {
        self.agent()
            .map_or_else(|_| self.called(), |agent| agent.name)
    }

    /// The files of `list` that can be changed, with those that are no
    /// agent's yet.
    fn all(list: &AgentList) -> impl Iterator<Item = Self> + '_ {
        let broken = list.problems().iter().filter_map(|problem| {
            let (shown, text) = problem.read.clone()?;
            Some(Self {
                shown,
                text,
                source: problem.source,
            })
        });
        list.iter().map(Self::from).chain(broken)
    }

    /// How the file stands to this now that `list` was read.
    #[must_use]
    pub fn since(&self, list: &AgentList) -> Since {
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

/// The text a form has: `agent` in the file it was filled from, or as a new
/// file.
///
/// # Errors
///
/// Says what can't be.
pub fn text_of(agent: &AgentFile, base: Option<&Base>) -> Result<String, AgentFileError> {
    match base {
        Some(base) => agent.written_into(&base.text),
        None => agent.to_text(),
    }
}

/// The agent a text is, for a form. `base` is the file it began with.
///
/// # Errors
///
/// Says what is wrong with the text.
pub fn agent_of(text: &str, base: Option<&Base>) -> Result<AgentFile, AgentFileError> {
    let called = base.map(Base::called).unwrap_or_default();
    AgentFile::parse(text, &called)
}

/// Where a text is saved that began with `base`, for an agent of `source`
/// when it is a new one. A file that is `gone` meanwhile is made anew.
#[must_use]
pub fn goes_to(base: Option<&Base>, source: AgentSource, gone: bool) -> SaveAgentTo {
    match base {
        Some(base) if gone => SaveAgentTo::New(base.source),
        Some(base) => SaveAgentTo::Over(base.shown.clone()),
        None => SaveAgentTo::New(source),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "---\n# mine\ndescription: Looks for faults\ncolor: red\n---\nBe brief.\n";

    fn base(text: &str) -> Base {
        Base {
            shown: FileShown::new("/home/dana/.agents/agents/reviewer.md", text),
            text: Arc::from(text),
            source: AgentSource::Own,
        }
    }

    #[test]
    fn a_form_changes_only_what_was_changed_in_it() {
        let base = base(TEXT);
        let mut agent = base.agent().expect("it is an agent's");
        assert_eq!(agent.name, "reviewer");
        agent.provider = Some("local".to_owned());

        let text = text_of(&agent, Some(&base)).expect("it can be written");

        assert!(text.contains("# mine\n") && text.contains("color: red\n"));
        assert!(text.contains("provider: local\n"));
        assert_eq!(agent_of(&text, Some(&base)), Ok(agent));
    }

    #[test]
    fn an_agent_without_a_file_is_written_whole() {
        let agent = AgentFile::new("reviewer", "Looks for faults");
        let text = text_of(&agent, None).expect("it can be written");
        assert_eq!(agent_of(&text, None), Ok(agent));
        assert!(text_of(&AgentFile::new("", "Looks"), None).is_err());
    }

    #[test]
    fn a_file_that_is_gone_is_made_anew() {
        let base = base(TEXT);
        let list = AgentList::default();
        assert_eq!(base.since(&list), Since::Gone);

        let own = AgentSource::Own;
        let over = SaveAgentTo::Over(base.shown.clone());
        assert_eq!(goes_to(Some(&base), own, false), over);
        assert_eq!(goes_to(Some(&base), own, true), SaveAgentTo::New(own));
        let project = AgentSource::Project;
        assert_eq!(goes_to(None, project, false), SaveAgentTo::New(project));
    }
}
