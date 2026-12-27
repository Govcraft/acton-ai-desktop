//! Which model the app answers with and how hard it reasons, remembered
//! from one start to the next.
//!
//! The setup files say which providers there are, and the app only reads
//! them. What the person picks in the window is the app's own to remember,
//! so it goes in a small file in the app's data folder.

use std::io;
use std::path::{Path, PathBuf};

use acton_ai::llm::ReasoningEffort;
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
    /// One provider of the setup files, by the name it has there.
    Provider {
        /// The engine's name for it. For a further model of a provider that
        /// is a name of its own.
        name: String,
        /// Which model of which provider that is, where it is a further
        /// one. A setup that does not name the model can have it join
        /// again by this; it cannot be read from the engine's name.
        further: Option<Further>,
    },
    /// One of the models of the person's ChatGPT plan.
    Plan {
        /// The name a request for it is sent with.
        model: String,
    },
}

/// A model of a provider besides the one the provider is set up with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Further {
    /// The provider, by its name in the setup.
    pub provider: String,
    /// The model, as the provider's service calls it.
    pub model: String,
}

/// How much the model reasons before it answers. `None` leaves it to the
/// model and to what the setup file says for its provider.
pub type Effort = Option<ReasoningEffort>;

/// What the app remembers of what the person picked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Remembered {
    /// What answers.
    pub choice: Choice,
    /// How much it reasons.
    pub effort: Effort,
}

impl From<Choice> for Remembered {
    fn from(choice: Choice) -> Self {
        Self {
            choice,
            effort: None,
        }
    }
}

impl Choice {
    /// The plan's model, when one was picked.
    #[must_use]
    pub fn plan(&self) -> Option<&str> {
        match self {
            Self::Setup | Self::Provider { .. } => None,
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

/// What is remembered, as the file holds it.
#[must_use]
pub fn render(remembered: &Remembered) -> String {
    let mut value = match &remembered.choice {
        Choice::Setup => json!({ "answer_with": "setup" }),
        Choice::Provider { name, .. } => json!({ "answer_with": "provider", "provider": name }),
        Choice::Plan { model } => json!({ "answer_with": "plan", "model": model }),
    };
    if let Choice::Provider {
        further: Some(Further { provider, model }),
        ..
    } = &remembered.choice
    {
        value["of"] = json!(provider);
        value["model"] = json!(model);
    }
    if let Some(effort) = remembered.effort {
        value["effort"] = json!(effort);
    }
    format!("{value:#}\n")
}

/// Reads back what was remembered. A choice the file does not hold as this
/// app writes it is no choice, and the app answers with the setup files'
/// model. An effort it does not know is no effort, and the model decides.
#[must_use]
pub fn parse(text: &str) -> Remembered {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Remembered::default();
    };
    let named = |field: &str| {
        value[field]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .map(str::to_owned)
    };
    let choice = match value["answer_with"].as_str() {
        Some("plan") => named("model").map(|model| Choice::Plan { model }),
        Some("provider") => named("provider").map(|name| Choice::Provider {
            name,
            further: named("of")
                .zip(named("model"))
                .map(|(provider, model)| Further { provider, model }),
        }),
        _ => None,
    };
    Remembered {
        choice: choice.unwrap_or_default(),
        effort: serde_json::from_value(value["effort"].clone()).unwrap_or(None),
    }
}

/// What was remembered. No file, or one that cannot be read, is nothing.
#[must_use]
pub fn read(file: &Path) -> Remembered {
    std::fs::read_to_string(file).map_or_else(|_| Remembered::default(), |text| parse(&text))
}

/// Remembers a choice. The file is written beside its place and moved in,
/// so a crash leaves the old choice or the new one and never half of one.
///
/// # Errors
///
/// When the folder or the file cannot be written.
pub fn write(file: &Path, remembered: &Remembered) -> io::Result<()> {
    let folder = file
        .parent()
        .ok_or_else(|| io::Error::other("the choice has no folder to go in"))?;
    std::fs::create_dir_all(folder)?;
    let beside = file.with_extension("json.new");
    std::fs::write(&beside, render(remembered))?;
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

    fn provider(name: &str) -> Choice {
        Choice::Provider {
            name: name.to_owned(),
            further: None,
        }
    }

    fn further(name: &str, provider: &str, model: &str) -> Choice {
        Choice::Provider {
            name: name.to_owned(),
            further: Some(Further {
                provider: provider.to_owned(),
                model: model.to_owned(),
            }),
        }
    }

    #[test]
    fn a_choice_reads_back_as_it_was_written() {
        for choice in [
            Choice::Setup,
            plan("gpt-stand-in"),
            provider("local"),
            further("local/vendor/big:2", "local", "vendor/big:2"),
        ] {
            for effort in [
                None,
                Some(ReasoningEffort::None),
                Some(ReasoningEffort::High),
            ] {
                let remembered = Remembered {
                    choice: choice.clone(),
                    effort,
                };
                assert_eq!(parse(&render(&remembered)), remembered);
            }
        }
    }

    #[test]
    fn a_file_from_before_the_effort_was_remembered_still_reads() {
        assert_eq!(
            parse(r#"{"answer_with":"plan","model":"gpt-stand-in"}"#),
            Remembered::from(plan("gpt-stand-in"))
        );
    }

    #[test]
    fn every_level_is_written_the_way_a_setup_file_spells_it() {
        let spelled: Vec<String> = ReasoningEffort::ALL
            .iter()
            .map(|effort| {
                let text = render(&Remembered {
                    choice: Choice::Setup,
                    effort: Some(*effort),
                });
                parse(&text)
                    .effort
                    .map_or_else(String::new, |level| level.to_string())
            })
            .collect();
        assert_eq!(
            spelled,
            ["none", "minimal", "low", "medium", "high", "xhigh", "max"]
        );
    }

    #[test]
    fn anything_else_is_no_choice() {
        for text in [
            "",
            "not json",
            "{}",
            r#"{"answer_with":"plan"}"#,
            r#"{"answer_with":"plan","model":"  "}"#,
            r#"{"answer_with":"provider"}"#,
            r#"{"answer_with":"provider","provider":""}"#,
            r#"{"answer_with":"something new","model":"m"}"#,
            r#"{"answer_with":"setup","effort":"enormous"}"#,
            r#"{"answer_with":"setup","effort":7}"#,
        ] {
            assert_eq!(parse(text), Remembered::default(), "{text}");
        }
        // Half of what a further model is known by is not enough to have
        // it join again. The name is still the pick.
        for text in [
            r#"{"answer_with":"provider","provider":"local/big","of":"local"}"#,
            r#"{"answer_with":"provider","provider":"local/big","model":"big"}"#,
            r#"{"answer_with":"provider","provider":"local/big","of":" ","model":"big"}"#,
        ] {
            assert_eq!(parse(text), Remembered::from(provider("local/big")));
        }
        // An effort the app does not know costs only the effort.
        assert_eq!(
            parse(r#"{"answer_with":"provider","provider":"local","effort":"enormous"}"#),
            Remembered::from(provider("local"))
        );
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
        assert_eq!(read(&file), Remembered::default());

        let picked = Remembered {
            choice: plan("gpt-stand-in"),
            effort: Some(ReasoningEffort::Low),
        };
        write(&file, &picked).expect("the choice is written");
        assert_eq!(read(&file), picked);

        write(&file, &Remembered::default()).expect("the choice is written again");
        assert_eq!(read(&file), Remembered::default());
        assert_eq!(Choice::Setup.plan(), None);
        assert_eq!(provider("local").plan(), None);
        assert_eq!(plan("m").plan(), Some("m"));
    }
}
