//! Which model the app answers with, remembered from one start to the next.
//!
//! The setup files say which providers there are, and the app only reads
//! them. What the person picks in the window is the app's own to remember,
//! so it goes in a small file in the app's data folder.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::setup::APP;

/// The name of the file inside the app's data folder.
const FILE: &str = "answering.json";

/// The file a run against a stand-in keeps its choice in. A stand-in's
/// models are not the person's, so its choice must not become theirs.
const STAND_IN_FILE: &str = "answering-stand-in.json";

/// What the person picked to answer with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// The model the setup files name. This is what the app does when
    /// nobody picked anything.
    #[default]
    Setup,
    /// One of the models of the person's ChatGPT plan.
    Plan {
        /// The name a request for it is sent with.
        model: String,
    },
}

impl Choice {
    /// The plan's model, when one was picked.
    #[must_use]
    pub fn plan(&self) -> Option<&str> {
        match self {
            Self::Setup => None,
            Self::Plan { model } => Some(model),
        }
    }
}

/// Where the choice is kept, if the system has a place for the app's data.
/// A run against a stand-in has a file of its own.
#[must_use]
pub fn file(data_dir: Option<&Path>, stand_in: bool) -> Option<PathBuf> {
    let file = if stand_in { STAND_IN_FILE } else { FILE };
    data_dir.map(|dir| dir.join(APP).join(file))
}

/// Where this run of the app keeps the choice on this machine.
#[must_use]
pub fn file_here() -> Option<PathBuf> {
    file(
        dirs::data_dir().as_deref(),
        super::service::stand_in_here().is_some(),
    )
}

/// The choice as the file holds it.
#[must_use]
pub fn render(choice: &Choice) -> String {
    let value = match choice {
        Choice::Setup => json!({ "answer_with": "setup" }),
        Choice::Plan { model } => json!({ "answer_with": "plan", "model": model }),
    };
    format!("{value:#}\n")
}

/// Reads a choice back. A file that says anything else is no choice, and
/// the app answers with the setup files' model.
#[must_use]
pub fn parse(text: &str) -> Choice {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Choice::Setup;
    };
    match (value["answer_with"].as_str(), value["model"].as_str()) {
        (Some("plan"), Some(model)) if !model.trim().is_empty() => Choice::Plan {
            model: model.to_owned(),
        },
        _ => Choice::Setup,
    }
}

/// The remembered choice. No file, or one that cannot be read, is none.
#[must_use]
pub fn read(file: &Path) -> Choice {
    std::fs::read_to_string(file).map_or(Choice::Setup, |text| parse(&text))
}

/// Remembers a choice. The file is written beside its place and moved in,
/// so a crash leaves the old choice or the new one and never half of one.
///
/// # Errors
///
/// When the folder or the file cannot be written.
pub fn write(file: &Path, choice: &Choice) -> io::Result<()> {
    let folder = file
        .parent()
        .ok_or_else(|| io::Error::other("the choice has no folder to go in"))?;
    std::fs::create_dir_all(folder)?;
    let beside = file.with_extension("json.new");
    std::fs::write(&beside, render(choice))?;
    std::fs::rename(&beside, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(model: &str) -> Choice {
        Choice::Plan {
            model: model.to_owned(),
        }
    }

    #[test]
    fn a_choice_reads_back_as_it_was_written() {
        for choice in [Choice::Setup, plan("gpt-stand-in")] {
            assert_eq!(parse(&render(&choice)), choice);
        }
    }

    #[test]
    fn anything_else_is_no_choice() {
        for text in [
            "",
            "not json",
            "{}",
            r#"{"answer_with":"plan"}"#,
            r#"{"answer_with":"plan","model":"  "}"#,
            r#"{"answer_with":"something new","model":"m"}"#,
        ] {
            assert_eq!(parse(text), Choice::Setup, "{text}");
        }
    }

    #[test]
    fn the_file_is_the_apps_own() {
        let data = Some(Path::new("/home/dana/.local/share"));
        assert_eq!(
            file(data, false),
            Some(PathBuf::from(
                "/home/dana/.local/share/acton-ai-desktop/answering.json"
            ))
        );
        assert_eq!(file(None, false), None);
        // A stand-in's choice is kept apart from the person's.
        assert_eq!(
            file(data, true),
            Some(PathBuf::from(
                "/home/dana/.local/share/acton-ai-desktop/answering-stand-in.json"
            ))
        );
    }

    #[test]
    fn a_choice_survives_on_disk_and_a_missing_file_is_none() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let file = folder.path().join("deeper").join(FILE);
        assert_eq!(read(&file), Choice::Setup);

        write(&file, &plan("gpt-stand-in")).expect("the choice is written");
        assert_eq!(read(&file), plan("gpt-stand-in"));

        write(&file, &Choice::Setup).expect("the choice is written again");
        assert_eq!(read(&file), Choice::Setup);
        assert_eq!(Choice::Setup.plan(), None);
        assert_eq!(plan("m").plan(), Some("m"));
    }
}
