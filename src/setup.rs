//! Where the model comes from.
//!
//! The app reads the same kind of file as the `acton-ai` command, and looks
//! in two places: its own file first, then the command's. Someone who has set
//! up the command therefore has a working app at once, and someone who wants
//! the app on a different model writes the app's own file.
//!
//! The app only reads these files. It takes the providers, the spend cap and
//! the rules for the built-in tools from them and leaves the rest: the model
//! gets no MCP servers and no skills yet, and nothing is saved.

use std::path::{Path, PathBuf};

use acton_ai::config::ActonAIConfig;

use crate::trust::{Changes, Sandbox};

/// The app's name, for its own files and for the engine.
pub const APP: &str = "acton-ai-desktop";

/// The name of the app's own file inside its folder.
const OWN_FILE: &str = "config.toml";

/// A file that is a complete setup for a model on this machine. The window
/// shows it to someone who has no setup yet.
pub const EXAMPLE: &str = r#"default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"
base_url = "http://127.0.0.1:11434"
"#;

/// Whose file a setup was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The app's own file.
    Own,
    /// The file of the `acton-ai` command.
    Shared,
}

/// A file the app looks in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Whose file it is.
    pub origin: Origin,
    /// Where it is.
    pub file: PathBuf,
}

/// The files the app looks in, in order: its own under `config_dir`, then
/// the ones the `acton-ai` command reads.
#[must_use]
pub fn candidates(config_dir: Option<&Path>, shared: &[PathBuf]) -> Vec<Candidate> {
    let own = config_dir.map(|dir| Candidate {
        origin: Origin::Own,
        file: dir.join(APP).join(OWN_FILE),
    });
    let shared = shared.iter().map(|file| Candidate {
        origin: Origin::Shared,
        file: file.clone(),
    });
    own.into_iter().chain(shared).collect()
}

/// The files the app looks in on this machine, as full paths.
#[must_use]
pub fn candidates_here() -> Vec<Candidate> {
    let shared: Vec<PathBuf> = acton_ai::config::search_paths()
        .into_iter()
        .map(|file| std::path::absolute(&file).unwrap_or(file))
        .collect();
    candidates(dirs::config_dir().as_deref(), &shared)
}

/// The first candidate that exists.
pub fn first_existing(
    candidates: &[Candidate],
    exists: impl Fn(&Path) -> bool,
) -> Option<&Candidate> {
    candidates.iter().find(|candidate| exists(&candidate.file))
}

/// Keeps what a chat needs from a setup: the providers, which one is the
/// default, how a long history is cut to fit the model, the spend cap, and
/// the person's own rules for the built-in tools.
///
/// The cap is kept because leaving it out would let someone spend past a
/// limit they set and never know. The sandbox and the tool rules are kept
/// for the same reason: a tool the person denied in writing, or a sandbox
/// they made stricter, must not come back looser in the window.
///
/// Everything else is left out on purpose. MCP servers and skills wait for
/// their own place in the window. Saved sessions, audit records and
/// telemetry belong to the `acton-ai` command's own folders, which the app
/// does not write to.
#[must_use]
pub fn chat_only(config: ActonAIConfig) -> ActonAIConfig {
    ActonAIConfig {
        providers: config.providers,
        default_provider: config.default_provider,
        context: config.context,
        budget: config.budget,
        sandbox: config.sandbox,
        tool_policy: config.tool_policy,
        ..ActonAIConfig::default()
    }
}

/// The ledger file a setup keeps its spending in, if it has a cap that
/// lasts across restarts.
fn ledger(config: &ActonAIConfig) -> Option<&Path> {
    config.budget.as_ref()?.ledger.as_deref()
}

/// The ledger the app would have to write to but may not.
///
/// A cap with a ledger counts spending across restarts by writing each
/// request to that file. In the app's own setup the ledger is the app's to
/// write. In the `acton-ai` command's setup it is the command's, and the app
/// does not write to the command's files. Starting without the ledger would
/// quietly turn a lasting cap into one that starts from zero with every
/// window, so such a setup is refused instead.
#[must_use]
pub fn foreign_ledger(origin: Origin, config: &ActonAIConfig) -> Option<&Path> {
    match origin {
        Origin::Own => None,
        Origin::Shared => ledger(config),
    }
}

/// A setup the app can start from.
#[derive(Clone, Debug)]
pub struct Setup {
    /// The file it was read from.
    pub source: Candidate,
    /// What the chat needs of it.
    pub config: ActonAIConfig,
    /// What it says happens to a tool call that can change something.
    pub changes: Changes,
}

impl Setup {
    /// The sandbox the setup asks for.
    #[must_use]
    pub const fn sandbox(&self) -> Sandbox {
        Sandbox::in_setup(&self.config)
    }
}

/// Why no model could be started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// None of the files exists.
    NoFile {
        /// Where the app looked, in order.
        looked_in: Vec<PathBuf>,
    },
    /// A file exists but the app cannot start a model from it.
    Unusable {
        /// The file.
        file: PathBuf,
        /// What is wrong with it, in the engine's words.
        reason: String,
    },
    /// The `acton-ai` command's file sets a spend cap that is kept in a
    /// ledger, and the app may not write to the command's ledger.
    CapNeedsLedger {
        /// The command's file.
        file: PathBuf,
        /// The ledger it names.
        ledger: PathBuf,
        /// Where a file of the app's own would go, if the system has a
        /// place for one.
        own: Option<PathBuf>,
    },
    /// The engine did not start, and no file is to blame.
    Engine {
        /// What went wrong, in the engine's words.
        reason: String,
    },
}

impl Problem {
    /// The problem in one line.
    #[must_use]
    pub const fn headline(&self) -> &'static str {
        match self {
            Self::NoFile { .. } => "No model is set up yet",
            Self::Unusable { .. } => "The model setup could not be used",
            Self::CapNeedsLedger { .. } => "The spend cap cannot be kept from here",
            Self::Engine { .. } => "The engine did not start",
        }
    }
}

/// Finds the setup and reads it.
///
/// # Errors
///
/// Returns the [`Problem`] to show when there is no file, the file cannot be
/// read, it names no provider, or its spend cap needs a ledger the app may
/// not write to.
pub fn read(candidates: &[Candidate]) -> Result<Setup, Problem> {
    let source = first_existing(candidates, Path::exists)
        .cloned()
        .ok_or_else(|| Problem::NoFile {
            looked_in: candidates
                .iter()
                .map(|candidate| candidate.file.clone())
                .collect(),
        })?;
    let unusable = |reason: String| Problem::Unusable {
        file: source.file.clone(),
        reason,
    };
    let whole =
        acton_ai::config::from_path(&source.file).map_err(|error| unusable(error.to_string()))?;
    // Read from the whole file: the section that says so is not one a chat
    // keeps.
    let changes = Changes::in_setup(&whole);
    let config = chat_only(whole);
    if config.is_empty() {
        return Err(unusable("it names no provider".to_owned()));
    }
    if let Some(ledger) = foreign_ledger(source.origin, &config) {
        return Err(Problem::CapNeedsLedger {
            file: source.file.clone(),
            ledger: ledger.to_owned(),
            own: candidates
                .iter()
                .find(|candidate| candidate.origin == Origin::Own)
                .map(|candidate| candidate.file.clone()),
        });
    }
    Ok(Setup {
        source,
        config,
        changes,
    })
}

/// What answers in a window, for showing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Using {
    /// The model's name.
    pub model: String,
    /// Where the model is from: the scripted one, or a provider and its file.
    pub via: Via,
}

/// Where the model in use is from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    /// The model built into the app.
    Script,
    /// A provider read from a file.
    Provider {
        /// The provider's name in the file.
        name: String,
        /// The file.
        file: PathBuf,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> Vec<PathBuf> {
        vec![
            PathBuf::from("/work/acton-ai.toml"),
            PathBuf::from("/home/dana/.config/acton-ai/config.toml"),
        ]
    }

    #[test]
    fn the_apps_own_file_comes_first() {
        let candidates = candidates(Some(Path::new("/home/dana/.config")), &shared());

        assert_eq!(
            candidates[0],
            Candidate {
                origin: Origin::Own,
                file: PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml"),
            }
        );
        assert_eq!(candidates.len(), 3);
        assert!(
            candidates[1..]
                .iter()
                .all(|candidate| candidate.origin == Origin::Shared)
        );
    }

    #[test]
    fn without_a_config_folder_only_the_shared_files_are_tried() {
        let candidates = candidates(None, &shared());

        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].origin, Origin::Shared);
    }

    #[test]
    fn the_first_file_that_exists_is_used() {
        let candidates = candidates(Some(Path::new("/home/dana/.config")), &shared());

        let found = first_existing(&candidates, |file| {
            file == Path::new("/home/dana/.config/acton-ai/config.toml")
        });
        assert_eq!(found, candidates.get(2));

        let found = first_existing(&candidates, |_| true);
        assert_eq!(found.map(|candidate| candidate.origin), Some(Origin::Own));

        assert_eq!(first_existing(&candidates, |_| false), None);
    }

    #[test]
    fn a_chat_takes_the_providers_and_leaves_the_servers() -> Result<(), Box<dyn std::error::Error>>
    {
        let full = acton_ai::config::from_str(
            r#"
default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"

[mcp_servers.files]
command = "some-server"

[cli]
approval = "auto"
"#,
        )?;
        assert!(!full.mcp_servers.is_empty());

        let chat = chat_only(full);

        assert_eq!(chat.default_provider.as_deref(), Some("local"));
        assert!(chat.providers.contains_key("local"));
        assert!(chat.mcp_servers.is_empty());
        assert!(chat.cli.is_none());
        assert!(chat.persistence.is_none());
        Ok(())
    }

    #[test]
    fn the_persons_own_tool_rules_are_never_dropped() -> Result<(), Box<dyn std::error::Error>> {
        let full = acton_ai::config::from_str(
            r#"
[providers.local]
type = "ollama"
model = "qwen3:8b"

[sandbox]
enabled = true

[tool_policy]
deny = ["bash"]
"#,
        )?;
        let rules = full.tool_policy.clone();
        assert!(rules.is_some());

        let chat = chat_only(full);

        assert_eq!(chat.sandbox.and_then(|sandbox| sandbox.enabled), Some(true));
        assert_eq!(chat.tool_policy, rules);
        Ok(())
    }

    const CAPPED: &str = r#"
[providers.paid]
type = "anthropic"
model = "a-model"

[providers.paid.pricing]
input_per_mtok = 3.0
output_per_mtok = 15.0

[budget]
total_usd = 5.0
"#;

    #[test]
    fn a_spend_cap_is_never_dropped() -> Result<(), Box<dyn std::error::Error>> {
        let full = acton_ai::config::from_str(CAPPED)?;
        let cap = full.budget.clone();
        assert!(cap.is_some());

        let chat = chat_only(full);

        assert_eq!(chat.budget, cap);
        assert!(chat.providers["paid"].pricing.is_some());
        Ok(())
    }

    #[test]
    fn only_the_commands_own_ledger_is_out_of_reach() -> Result<(), Box<dyn std::error::Error>> {
        let in_memory = acton_ai::config::from_str(CAPPED)?;
        let lasting = acton_ai::config::from_str(&format!("{CAPPED}ledger = \"spend.db\"\n"))?;

        assert_eq!(foreign_ledger(Origin::Shared, &in_memory), None);
        assert_eq!(foreign_ledger(Origin::Own, &lasting), None);
        assert_eq!(
            foreign_ledger(Origin::Shared, &lasting),
            Some(Path::new("spend.db"))
        );
        Ok(())
    }

    #[test]
    fn the_example_is_a_setup_the_engine_accepts() -> Result<(), Box<dyn std::error::Error>> {
        let example = acton_ai::config::from_str(EXAMPLE)?;

        assert_eq!(example.default_provider.as_deref(), Some("local"));
        assert_eq!(example.provider_count(), 1);
        Ok(())
    }

    #[test]
    fn no_file_anywhere_says_where_the_app_looked() {
        let candidates = candidates(None, &[PathBuf::from("/nowhere/acton-ai.toml")]);

        assert_eq!(
            read(&candidates).map(|setup| setup.source).unwrap_err(),
            Problem::NoFile {
                looked_in: vec![PathBuf::from("/nowhere/acton-ai.toml")],
            }
        );
    }
}
