//! Where the model comes from.
//!
//! The app reads the same kind of file as the `acton-ai` command, and looks
//! in two places: its own file first, then the command's file in the
//! person's own configuration folder. Someone who has set up the command
//! therefore has a working app at once, and someone who wants the app on a
//! different model writes the app's own file.
//!
//! The command also reads an `acton-ai.toml` in the folder it is started in.
//! The app does not. A setup names the server the conversation is sent to,
//! switches the sandbox, and lists tools that run without a question, and a
//! folder is something a person opens: a cloned repository, an unpacked
//! archive. What comes with a folder must not decide any of that. The app
//! says when it found such a file and left it unread, and the person who
//! wants it copies it into a file of their own.
//!
//! The app only reads these files. It takes the providers, the spend cap, the
//! rules for the tools and the MCP servers from them and leaves the rest.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::config::{
    ActonAIConfig, ActonAIDefaults, CliFileConfig, NamedProviderConfig, model_name,
};
use acton_ai::kept_files::DEFAULT_KEPT_LIMIT_MB;
use acton_ai::record::DEFAULT_RECORDS_LIMIT_MB;

use crate::account::{Choice, Further};
use crate::models::plan_provider;
use crate::trust::Changes;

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

/// Whose file a setup is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The app's own file.
    Own,
    /// The file of the `acton-ai` command, in the person's own
    /// configuration folder.
    Shared,
    /// A file in the folder the app was started in. It came with the
    /// folder, so it is never read.
    Folder,
}

impl Origin {
    /// Whether a file of this origin is the person's own, and so read.
    #[must_use]
    pub const fn is_read(self) -> bool {
        match self {
            Self::Own | Self::Shared => true,
            Self::Folder => false,
        }
    }
}

/// A file the app looks in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Whose file it is.
    pub origin: Origin,
    /// Where it is.
    pub file: PathBuf,
}

/// The files the app knows of, in order: its own under `config_dir`, then
/// the ones the `acton-ai` command reads.
///
/// The command names its files the way it finds them: the one in the
/// person's configuration folder by its full path, and the one in the
/// folder it is started in by its bare name. A bare name is therefore a file
/// that comes with the folder. It is listed, so the window can say it was
/// found, and marked as one the app does not read.
#[must_use]
pub fn candidates(
    config_dir: Option<&Path>,
    commands: &[PathBuf],
    started_in: Option<&Path>,
) -> Vec<Candidate> {
    let own = config_dir.map(|dir| Candidate {
        origin: Origin::Own,
        file: dir.join(APP).join(OWN_FILE),
    });
    let commands = commands.iter().map(|file| {
        if file.is_absolute() {
            Candidate {
                origin: Origin::Shared,
                file: file.clone(),
            }
        } else {
            Candidate {
                origin: Origin::Folder,
                file: started_in.map_or_else(|| file.clone(), |folder| folder.join(file)),
            }
        }
    });
    own.into_iter().chain(commands).collect()
}

/// The files the app knows of on this machine.
#[must_use]
pub fn candidates_here() -> Vec<Candidate> {
    candidates(
        dirs::config_dir().as_deref(),
        &acton_ai::config::search_paths(),
        std::env::current_dir().ok().as_deref(),
    )
}

/// The first of the person's own files that exists. A file that came with
/// the folder is passed over, wherever it stands in the list.
pub fn first_existing(
    candidates: &[Candidate],
    exists: impl Fn(&Path) -> bool,
) -> Option<&Candidate> {
    candidates
        .iter()
        .find(|candidate| candidate.origin.is_read() && exists(&candidate.file))
}

/// The setup file that came with the folder, when there is one. The app
/// does not read it, and says so.
pub fn left_unread(candidates: &[Candidate], exists: impl Fn(&Path) -> bool) -> Option<&Candidate> {
    candidates
        .iter()
        .find(|candidate| !candidate.origin.is_read() && exists(&candidate.file))
}

/// Keeps what a chat needs from a setup: the providers, which one is the
/// default, how a long history is cut to fit the model, the spend cap, the
/// person's own rules for the tools, the MCP servers, which service searches
/// the web, and where the person keeps skills.
///
/// The cap is kept because leaving it out would let someone spend past a
/// limit they set and never know. The sandbox and the tool rules are kept
/// for the same reason: a tool the person denied in writing, or a sandbox
/// they made stricter, must not come back looser in the window.
///
/// The limits of a turn are kept too: how many times it may call tools, how
/// often it may repeat itself, and how long one tool may take. Someone who
/// set one expects it to count. So is whether the model is told the date.
/// The rest of `[defaults]` is left out: the window always counts what is
/// used.
///
/// Of the `acton-ai` command's own settings, `[cli]`, what the person said
/// about chats of any kind is kept: whether they are called back to one,
/// whether a record of each turn is kept and how much room the records may
/// take, the same for the copies of changed files, and whether a model is
/// asked for suggestions.
///
/// The jobs are kept because one of them can be what a project's kept
/// questions are asked by. A chat has no use for them.
///
/// Everything else is left out on purpose. The rest of `[cli]` is the
/// command's. Four of those settings are read on their own: what the
/// window does about a change ([`Changes::in_setup`]), whether `AGENTS.md`
/// files are used ([`agents_md`]), whether a chat has project memory
/// ([`memory`]), and the person's own instructions
/// ([`own_instructions`]). Saved sessions, audit
/// records and telemetry belong to the `acton-ai` command's own folders,
/// which the app does not write to.
#[must_use]
pub fn chat_only(config: ActonAIConfig) -> ActonAIConfig {
    ActonAIConfig {
        providers: config.providers,
        default_provider: config.default_provider,
        context: config.context,
        budget: config.budget,
        sandbox: config.sandbox,
        tool_policy: config.tool_policy,
        mcp_servers: config.mcp_servers,
        web_search: config.web_search,
        skills: config.skills,
        jobs: config.jobs,
        defaults: config.defaults.and_then(|defaults| of_a_turn(&defaults)),
        cli: config.cli.and_then(|cli| of_chats(&cli)),
        ..ActonAIConfig::default()
    }
}

/// What `[cli]` says about chats of any kind, and nothing else of it.
/// `None` when it says nothing about them.
fn of_chats(cli: &CliFileConfig) -> Option<CliFileConfig> {
    let &CliFileConfig {
        notify,
        record_chat,
        record_chat_max_mb,
        keep_changes,
        keep_changes_max_mb,
        suggestions,
        ..
    } = cli;
    let any = [notify, record_chat, keep_changes, suggestions]
        .iter()
        .any(Option::is_some)
        || [record_chat_max_mb, keep_changes_max_mb]
            .iter()
            .any(Option::is_some);
    any.then(|| CliFileConfig {
        notify,
        record_chat,
        record_chat_max_mb,
        keep_changes,
        keep_changes_max_mb,
        suggestions,
        ..CliFileConfig::default()
    })
}

/// The most the records of the chats' turns may take together, in MB, as
/// the `acton-ai` command reads it: 0 for no limit. `None` under a setup
/// that wants no record of a chat.
#[must_use]
pub fn records_limit(config: &ActonAIConfig) -> Option<u64> {
    let cli = config.cli.as_ref();
    let wanted = cli.and_then(|cli| cli.record_chat).unwrap_or(true);
    wanted.then(|| {
        cli.and_then(|cli| cli.record_chat_max_mb)
            .unwrap_or(DEFAULT_RECORDS_LIMIT_MB)
    })
}

/// The most the copies of the files that chats change may take together, in
/// MB, as the `acton-ai` command reads it: 0 for no limit. `None` under a
/// setup that wants no copies.
#[must_use]
pub fn copies_limit(config: &ActonAIConfig) -> Option<u64> {
    let cli = config.cli.as_ref();
    let wanted = cli.and_then(|cli| cli.keep_changes).unwrap_or(true);
    wanted.then(|| {
        cli.and_then(|cli| cli.keep_changes_max_mb)
            .unwrap_or(DEFAULT_KEPT_LIMIT_MB)
    })
}

/// Whether a setup lets a chat call the person back when they have looked
/// away, as the `acton-ai` command reads it.
#[must_use]
pub fn calls_back(config: &ActonAIConfig) -> bool {
    config
        .cli
        .as_ref()
        .and_then(|cli| cli.notify)
        .unwrap_or(true)
}

/// Whether a setup lets a chat ask the model for suggestions, such as what
/// a right answer must have, as the `acton-ai` command reads it. Each is a
/// request of its own.
#[must_use]
pub fn suggests(config: &ActonAIConfig) -> bool {
    config
        .cli
        .as_ref()
        .and_then(|cli| cli.suggestions)
        .unwrap_or(true)
}

/// The limits of a turn and whether it carries the date, and nothing else
/// of `[defaults]`. `None` when the setup sets none of them.
fn of_a_turn(defaults: &ActonAIDefaults) -> Option<ActonAIDefaults> {
    let &ActonAIDefaults {
        max_tool_rounds,
        max_repeated_rounds,
        tool_timeout_secs,
        date_in_prompt,
        ..
    } = defaults;
    let any = max_tool_rounds.is_some()
        || max_repeated_rounds.is_some()
        || tool_timeout_secs.is_some()
        || date_in_prompt.is_some();
    any.then(|| ActonAIDefaults {
        max_tool_rounds,
        max_repeated_rounds,
        tool_timeout_secs,
        date_in_prompt,
        ..ActonAIDefaults::default()
    })
}

/// Whether a setup lets the model be given `AGENTS.md` files, as the
/// `acton-ai` command reads it.
#[must_use]
pub fn agents_md(whole: &ActonAIConfig) -> bool {
    whole
        .cli
        .as_ref()
        .and_then(|cli| cli.agents_md)
        .unwrap_or(true)
}

/// Whether a setup lets a chat have project memory, as the `acton-ai`
/// command reads it.
#[must_use]
pub fn memory(whole: &ActonAIConfig) -> bool {
    whole
        .cli
        .as_ref()
        .and_then(|cli| cli.memory)
        .unwrap_or(true)
}

/// The person's own instructions for the model, which the `acton-ai`
/// command gives it in place of its usual ones. `None` for a setup that
/// has none, or only blanks.
#[must_use]
pub fn own_instructions(whole: &ActonAIConfig) -> Option<Arc<str>> {
    whole
        .cli
        .as_ref()
        .and_then(|cli| cli.default_system_prompt.as_deref())
        .map(str::trim)
        .filter(|said| !said.is_empty())
        .map(Arc::from)
}

/// The `acton-ai` command's own configuration on this machine, for where
/// it keeps what both share. `Ok(None)` when it has none.
///
/// # Errors
///
/// Says that a file is there and cannot be read. What is wrong with it
/// goes to the log only as far as it names no line of the file.
pub fn of_the_command() -> Result<Option<ActonAIConfig>, Arc<str>> {
    let Some(file) = candidates_here()
        .into_iter()
        .find(|candidate| candidate.origin == Origin::Shared && candidate.file.exists())
        .map(|candidate| candidate.file)
    else {
        return Ok(None);
    };
    acton_ai::config::from_path(&file).map(Some).map_err(|_| {
        Arc::from(format!(
            "{} cannot be read, and it can say where the facts are",
            file.display()
        ))
    })
}

/// Tells the engine the window's own rule for a call that can change
/// something, beside what the setup says about calling the person back.
/// The engine is given no other setting of the `acton-ai` command.
///
/// The engine lists that setting and its keeper takes a change to it, so
/// the settings page can change the rule while the engine runs. What the
/// engine is told is the window's rule ([`Changes::mode`]) and never the
/// file's own word: a file that says `auto` reads `ask` here, because the
/// window asks.
#[must_use]
pub fn with_approval(config: ActonAIConfig, changes: Changes) -> ActonAIConfig {
    ActonAIConfig {
        cli: Some(CliFileConfig {
            approval: Some(changes.mode()),
            ..config.cli.unwrap_or_default()
        }),
        ..config
    }
}

/// The tables and top keys of a setup file that [`chat_only`] keeps whole.
const KEPT_WHOLE: [&str; 10] = [
    "providers",
    "default_provider",
    "context",
    "budget",
    "sandbox",
    "tool_policy",
    "mcp_servers",
    "web_search",
    "skills",
    "jobs",
];

/// The keys of `[defaults]` that [`chat_only`] keeps: the limits of a turn,
/// and whether the model is told the date.
const KEPT_DEFAULTS: [&str; 4] = [
    "max_tool_rounds",
    "max_repeated_rounds",
    "tool_timeout_secs",
    "date_in_prompt",
];

/// The keys of `[cli]` that [`chat_only`] keeps: what is said about chats
/// of any kind.
const KEPT_OF_THE_COMMAND: [&str; 5] = [
    "notify",
    "record_chat",
    "record_chat_max_mb",
    "keep_changes",
    "keep_changes_max_mb",
];

/// Whether the engine is given what a setup file says for `key`, the key
/// in parts as the engine names its settings.
///
/// The engine compares what it holds with its file. For a key that
/// [`chat_only`] leaves out, the engine never holds what the file says,
/// at this start or at any other, so whatever it concludes from the
/// comparison is not true of the app.
#[must_use]
pub fn handed_on<Part: AsRef<str>>(key: &[Part]) -> bool {
    match key {
        [table, ..] if KEPT_WHOLE.contains(&table.as_ref()) => true,
        [table, name] => match table.as_ref() {
            "defaults" => KEPT_DEFAULTS.contains(&name.as_ref()),
            "cli" => KEPT_OF_THE_COMMAND.contains(&name.as_ref()),
            _ => false,
        },
        _ => false,
    }
}

/// The keys of `[cli]` that the app reads on its own, without handing them
/// to the engine: see [`chat_only`].
const READ_HERE: [&str; 4] = ["approval", "agents_md", "memory", "default_system_prompt"];

/// Whether what a setup file says for `key` makes a difference to the app
/// at all, through the engine or without it.
#[must_use]
pub fn counts_here<Part: AsRef<str>>(key: &[Part]) -> bool {
    handed_on(key)
        || matches!(key, [table, name]
            if table.as_ref() == "cli" && READ_HERE.contains(&name.as_ref()))
}

/// The type a setup gives a provider that uses the person's ChatGPT plan.
const SIGNED_TYPE: &str = "chatgpt";

/// The further models a setup gives its provider `entry`, each by the name
/// the engine has for it as a provider and by its own.
///
/// A provider of a setup has a main model, and can have more of them in
/// tables of their own under `models`. The engine makes each a provider.
pub fn further_models<'a>(
    entry: &'a str,
    provider: &'a NamedProviderConfig,
) -> impl Iterator<Item = (String, &'a str)> {
    provider
        .models
        .keys()
        .map(move |model| (model_name(entry, model), model.as_str()))
}

/// Whether the engine has a provider called `name` with this setup: one of
/// the setup's own, or a further model of one.
fn has_provider(config: &ActonAIConfig, name: &str) -> bool {
    config.providers.contains_key(name)
        || config
            .providers
            .iter()
            .any(|(entry, provider)| further_models(entry, provider).any(|(own, _)| own == name))
}

/// The providers that send their requests with the ChatGPT sign-in, each
/// with its model: the ones the setup gives the type `chatgpt` with their
/// further models, and one for each of these models of the person's plan.
/// Sorted by name.
///
/// A model of the plan goes by the name [`plan_provider`] gives it. A
/// provider of that name in the setup gives way to it for this run.
#[must_use]
pub fn signed_providers(config: &ActonAIConfig, plan: &[String]) -> Vec<(String, String)> {
    let of_plan: Vec<(String, String)> = plan
        .iter()
        .map(|model| (plan_provider(model), model.clone()))
        .collect();
    let mut signed: Vec<_> = config
        .providers
        .iter()
        .filter(|(_, provider)| provider.provider_type.eq_ignore_ascii_case(SIGNED_TYPE))
        .flat_map(|(name, provider)| {
            std::iter::once((name.clone(), provider.model.clone())).chain(
                further_models(name, provider).map(|(further, model)| (further, model.to_owned())),
            )
        })
        .filter(|(name, _)| !of_plan.iter().any(|(taken, _)| taken == name))
        .collect();
    signed.extend(of_plan);
    signed.sort_by(|(a, _), (b, _)| a.cmp(b));
    signed
}

/// The name of the provider that answers: the plan's model or the setup's
/// provider the person picked, which can be a further model of one, and
/// otherwise the one the setup makes the default. A provider they picked
/// that the setup no longer has is no pick. `None` when the setup leaves
/// the default open, which the engine refuses.
#[must_use]
pub fn answering(config: &ActonAIConfig, choice: &Choice) -> Option<String> {
    match choice {
        Choice::Plan { model } => return Some(plan_provider(model)),
        Choice::Provider { name, .. } if has_provider(config, name) => {
            return Some(name.clone());
        }
        Choice::Provider { .. } | Choice::Setup => {}
    }
    config.default_provider.clone().or_else(|| {
        let mut names = config.providers.keys();
        match (names.next(), names.next()) {
            (Some(only), None) => Some(only.clone()),
            _ => None,
        }
    })
}

/// The model the engine has to take in once more after it has started: the
/// one the person picked, where it is a further one of a provider of the
/// command's setup and that file does not name it.
///
/// The app never writes to that file, so nothing else has the model there.
/// A model that the app's own file does not name was taken out of it, or
/// was never saved, and is no pick.
#[must_use]
pub fn joins_again<'a>(
    origin: Origin,
    config: &ActonAIConfig,
    choice: &'a Choice,
) -> Option<&'a Further> {
    match (origin, choice) {
        (
            Origin::Shared,
            Choice::Provider {
                name,
                further: Some(further),
            },
        ) if !has_provider(config, name) && config.providers.contains_key(&further.provider) => {
            Some(further)
        }
        _ => None,
    }
}

/// Whether a cap in the setup keeps the models of the plan's list out.
/// The app leaves the cap as it is.
///
/// A cap in dollars counts money and the plan has no prices, so the
/// engine refuses to start with both. It takes them together where the
/// setup says that requests without a price are all right, or where it
/// caps the ChatGPT sign-in in tokens, which holds every model that uses
/// it. The plan's models are offered only where the engine would take
/// them.
#[must_use]
pub fn plan_kept_out(config: &ActonAIConfig) -> bool {
    config.budget.as_ref().is_some_and(|budget| {
        (budget.total_usd.is_some() || !budget.providers.is_empty())
            && budget.allow_unpriced != Some(true)
            && budget.chatgpt_tokens.is_none()
    })
}

/// The tables the setup lacks where it caps dollars: one for the price of
/// each model that has none, as the file names it.
///
/// The engine does not start with such a cap, because it could not count
/// what those models cost. A provider that is capped in tokens is held by
/// that, and a setup can say that requests without a price are all right.
/// A model on a ChatGPT plan has no price to give: see [`plan_kept_out`].
#[must_use]
pub fn price_tables_missing(config: &ActonAIConfig) -> Vec<String> {
    let Some(budget) = &config.budget else {
        return Vec::new();
    };
    let counts_dollars = budget.total_usd.is_some() || !budget.providers.is_empty();
    if !counts_dollars || budget.allow_unpriced == Some(true) {
        return Vec::new();
    }
    let mut tables: Vec<String> = config
        .providers
        .iter()
        .filter(|(name, provider)| {
            provider.provider_type != SIGNED_TYPE && !budget.provider_tokens.contains_key(*name)
        })
        .flat_map(|(name, provider)| {
            let own = provider
                .pricing
                .is_none()
                .then(|| format!("[providers.{}.pricing]", toml_key(name)));
            let further = provider
                .models
                .iter()
                .filter(|(_, model)| model.pricing.is_none())
                .map(|(model, _)| {
                    format!(
                        "[providers.{}.models.{}.pricing]",
                        toml_key(name),
                        toml_key(model)
                    )
                });
            own.into_iter().chain(further).collect::<Vec<_>>()
        })
        .collect();
    tables.sort_unstable();
    tables
}

/// `name` as a key in a TOML file: in quotes where it has to be.
fn toml_key(name: &str) -> String {
    let bare = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if bare {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// The ledger file a setup keeps its spending in, if it has a cap that
/// lasts across restarts.
#[must_use]
pub fn ledger(config: &ActonAIConfig) -> Option<&Path> {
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
        Origin::Shared | Origin::Folder => ledger(config),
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
    /// Whether it lets the model be given `AGENTS.md` files. It does
    /// unless it says `agents_md = false`.
    pub agents_md: bool,
    /// Whether it lets a chat have project memory. It does unless it says
    /// `memory = false`.
    pub memory: bool,
    /// The person's own instructions for the model.
    pub own_instructions: Option<Arc<str>>,
    /// A setup file that came with the folder and was not read.
    pub unread: Option<PathBuf>,
}

/// Why no model could be started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// None of the files exists.
    NoFile {
        /// Where the app looked, in order.
        looked_in: Vec<PathBuf>,
        /// A setup file that came with the folder, which the app does not
        /// read.
        unread: Option<PathBuf>,
        /// Where a file of the app's own goes, if the system has a place
        /// for one.
        own: Option<PathBuf>,
    },
    /// A file exists but the app cannot start a model from it.
    Unusable {
        /// The file.
        file: PathBuf,
        /// What is wrong with it, in the engine's words.
        reason: String,
    },
    /// The file caps dollars, and models in it have no price.
    NoPrice {
        /// The file.
        file: PathBuf,
        /// The tables it lacks, as [`price_tables_missing`] names them.
        tables: Vec<String>,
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
    /// The model that answers is on the person's ChatGPT plan, and nobody
    /// is signed in with permission to use it.
    SignIn {
        /// The model.
        model: String,
    },
    /// A model on the person's ChatGPT plan could not be started.
    Plan {
        /// The model.
        model: String,
        /// What went wrong, in the engine's words.
        reason: String,
        /// The setup file whose cap in dollars stands in the plan's way,
        /// if one does.
        capped_in: Option<PathBuf>,
    },
}

impl Problem {
    /// The problem in one line.
    #[must_use]
    pub const fn headline(&self) -> &'static str {
        match self {
            Self::NoFile { .. } => "No model is set up yet",
            Self::Unusable { .. } => "The model setup could not be used",
            Self::NoPrice { .. } => "The spend cap needs a price for every model",
            Self::CapNeedsLedger { .. } => "The spend cap cannot be kept from here",
            Self::Engine { .. } => "The engine did not start",
            Self::SignIn { .. } => "Sign in with ChatGPT to go on",
            Self::Plan { .. } => "The model on your ChatGPT plan did not start",
        }
    }

    /// The file to change, where one stands in the way.
    #[must_use]
    pub fn file(&self) -> Option<&Path> {
        match self {
            Self::Unusable { file, .. }
            | Self::NoPrice { file, .. }
            | Self::CapNeedsLedger { file, .. } => Some(file),
            Self::Plan { capped_in, .. } => capped_in.as_deref(),
            Self::NoFile { .. } | Self::Engine { .. } | Self::SignIn { .. } => None,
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
    let unread = left_unread(candidates, Path::exists).map(|candidate| candidate.file.clone());
    let own = || {
        candidates
            .iter()
            .find(|candidate| candidate.origin == Origin::Own)
            .map(|candidate| candidate.file.clone())
    };
    let source = first_existing(candidates, Path::exists)
        .cloned()
        .ok_or_else(|| Problem::NoFile {
            looked_in: candidates
                .iter()
                .filter(|candidate| candidate.origin.is_read())
                .map(|candidate| candidate.file.clone())
                .collect(),
            unread: unread.clone(),
            own: own(),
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
    let agents_md = agents_md(&whole);
    let memory = memory(&whole);
    let own_instructions = own_instructions(&whole);
    let config = chat_only(whole);
    if config.is_empty() {
        return Err(unusable("it names no provider".to_owned()));
    }
    if let Some(ledger) = foreign_ledger(source.origin, &config) {
        return Err(Problem::CapNeedsLedger {
            file: source.file.clone(),
            ledger: ledger.to_owned(),
            own: own(),
        });
    }
    Ok(Setup {
        source,
        config,
        changes,
        agents_md,
        memory,
        own_instructions,
        unread,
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
    /// The person's ChatGPT plan, through the app's sign-in.
    Plan,
    /// A provider read from a file.
    Provider {
        /// The provider's name in the file.
        name: String,
        /// The file.
        file: PathBuf,
        /// A setup file that came with the folder and was not read.
        unread: Option<PathBuf>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files the `acton-ai` command reads, named the way it names them.
    fn commands() -> Vec<PathBuf> {
        vec![
            PathBuf::from("acton-ai.toml"),
            PathBuf::from("/home/dana/.config/acton-ai/config.toml"),
        ]
    }

    fn known() -> Vec<Candidate> {
        candidates(
            Some(Path::new("/home/dana/.config")),
            &commands(),
            Some(Path::new("/work/cloned")),
        )
    }

    #[test]
    fn the_apps_own_file_comes_first() {
        let candidates = known();

        assert_eq!(
            candidates[0],
            Candidate {
                origin: Origin::Own,
                file: PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml"),
            }
        );
        assert_eq!(candidates.len(), 3);
        assert_eq!(
            candidates[2],
            Candidate {
                origin: Origin::Shared,
                file: PathBuf::from("/home/dana/.config/acton-ai/config.toml"),
            }
        );
    }

    #[test]
    fn a_file_in_the_folder_the_app_was_started_in_came_with_the_folder() {
        assert_eq!(
            known()[1],
            Candidate {
                origin: Origin::Folder,
                file: PathBuf::from("/work/cloned/acton-ai.toml"),
            }
        );
        assert!(!Origin::Folder.is_read());
    }

    #[test]
    fn without_a_config_folder_only_the_commands_files_are_known() {
        let candidates = candidates(None, &commands(), None);

        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].origin, Origin::Folder);
        assert_eq!(candidates[1].origin, Origin::Shared);
    }

    #[test]
    fn the_first_of_the_persons_own_files_that_exists_is_used() {
        let candidates = known();

        let found = first_existing(&candidates, |file| {
            file == Path::new("/home/dana/.config/acton-ai/config.toml")
        });
        assert_eq!(found, candidates.get(2));

        let found = first_existing(&candidates, |_| true);
        assert_eq!(found.map(|candidate| candidate.origin), Some(Origin::Own));

        assert_eq!(first_existing(&candidates, |_| false), None);
    }

    #[test]
    fn a_file_that_came_with_the_folder_is_never_the_one_used() {
        let candidates = known();
        let only_in_folder = |file: &Path| file == Path::new("/work/cloned/acton-ai.toml");

        assert_eq!(first_existing(&candidates, only_in_folder), None);
        assert_eq!(
            left_unread(&candidates, only_in_folder),
            candidates.get(1),
            "it is found, so the window can say it was left unread"
        );
        // With every file there, the person's own are used and the folder's
        // is still only reported.
        assert_eq!(
            first_existing(&candidates, |_| true).map(|found| found.origin),
            Some(Origin::Own)
        );
        assert_eq!(left_unread(&candidates, |_| false), None);
    }

    #[test]
    fn a_chat_takes_the_providers_and_the_servers() -> Result<(), Box<dyn std::error::Error>> {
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
        let chat = chat_only(full);

        assert_eq!(chat.default_provider.as_deref(), Some("local"));
        assert!(chat.providers.contains_key("local"));
        assert_eq!(
            chat.mcp_servers["files"].command.as_deref(),
            Some("some-server")
        );
        assert!(chat.cli.is_none());
        assert!(chat.persistence.is_none());
        Ok(())
    }

    #[test]
    fn a_setup_calls_the_person_back_unless_it_says_otherwise()
    -> Result<(), Box<dyn std::error::Error>> {
        let calls = |text: &str| {
            acton_ai::config::from_str(text).map(|whole| calls_back(&chat_only(whole)))
        };
        assert!(calls("")?);
        assert!(calls("[cli]\napproval = \"ask\"\n")?);
        assert!(calls("[cli]\nnotify = true\n")?);
        assert!(!calls("[cli]\nnotify = false\n")?);
        Ok(())
    }

    #[test]
    fn a_setup_has_the_model_suggest_checks_unless_it_says_otherwise()
    -> Result<(), Box<dyn std::error::Error>> {
        let suggests =
            |text: &str| acton_ai::config::from_str(text).map(|whole| suggests(&chat_only(whole)));
        assert!(suggests("")?);
        assert!(suggests("[cli]\nnotify = false\n")?);
        assert!(suggests("[cli]\nsuggestions = true\n")?);
        assert!(!suggests("[cli]\nsuggestions = false\n")?);
        Ok(())
    }

    #[test]
    fn a_setup_keeps_records_up_to_its_limit_unless_it_wants_none()
    -> Result<(), Box<dyn std::error::Error>> {
        let limit = |text: &str| {
            acton_ai::config::from_str(text).map(|whole| records_limit(&chat_only(whole)))
        };
        assert_eq!(limit("")?, Some(DEFAULT_RECORDS_LIMIT_MB));
        assert_eq!(limit("[cli]\nrecord_chat_max_mb = 50\n")?, Some(50));
        // No limit is a limit of nothing, as the command has it.
        assert_eq!(limit("[cli]\nrecord_chat_max_mb = 0\n")?, Some(0));
        assert_eq!(
            limit("[cli]\nrecord_chat = true\n")?,
            Some(DEFAULT_RECORDS_LIMIT_MB)
        );
        assert_eq!(
            limit("[cli]\nrecord_chat = false\nrecord_chat_max_mb = 50\n")?,
            None
        );
        Ok(())
    }

    #[test]
    fn a_setup_keeps_copies_up_to_its_limit_unless_it_wants_none()
    -> Result<(), Box<dyn std::error::Error>> {
        let limit = |text: &str| {
            acton_ai::config::from_str(text).map(|whole| copies_limit(&chat_only(whole)))
        };
        assert_eq!(limit("")?, Some(DEFAULT_KEPT_LIMIT_MB));
        assert_eq!(limit("[cli]\nkeep_changes_max_mb = 50\n")?, Some(50));
        assert_eq!(limit("[cli]\nkeep_changes_max_mb = 0\n")?, Some(0));
        assert_eq!(limit("[cli]\nkeep_changes = false\n")?, None);
        // Neither has a say in the records.
        assert_eq!(
            limit("[cli]\nrecord_chat = false\n")?,
            Some(DEFAULT_KEPT_LIMIT_MB)
        );
        Ok(())
    }

    #[test]
    fn instructions_of_only_blanks_are_none() -> Result<(), Box<dyn std::error::Error>> {
        let said = |line: &str| {
            acton_ai::config::from_str(&format!("[cli]\n{line}\n"))
                .map(|whole| own_instructions(&whole))
        };
        assert_eq!(said("")?, None);
        assert_eq!(said("default_system_prompt = \"  \\n\"")?, None);
        assert_eq!(
            said("default_system_prompt = \" Be brief.\\n\"")?.as_deref(),
            Some("Be brief.")
        );
        Ok(())
    }

    #[test]
    fn the_engine_is_told_the_windows_rule_and_nothing_else_of_the_commands()
    -> Result<(), Box<dyn std::error::Error>> {
        use acton_ai::config::ApprovalMode;

        let whole = acton_ai::config::from_str(
            "default_provider = \"local\"\n\n[providers.local]\ntype = \"ollama\"\n\
             model = \"a-model\"\n\n[cli]\napproval = \"auto\"\nagents_md = false\nmemory = false\n\
             default_session = \"main\"\nnotify = false\n",
        )?;
        // The file says auto. The window asks, and that is what is told.
        let changes = Changes::in_setup(&whole);
        assert_eq!(changes, Changes::Ask);

        let told = with_approval(chat_only(whole), changes);

        let cli = told.cli.ok_or("the engine is told no rule")?;
        assert_eq!(cli.approval, Some(ApprovalMode::Ask));
        assert_eq!(cli.notify, Some(false));
        assert_eq!(cli.agents_md, None);
        assert_eq!(cli.memory, None);
        assert_eq!(cli.default_session, None);
        assert_eq!(cli.default_system_prompt, None);
        // What a chat needs is as it was.
        assert_eq!(told.default_provider.as_deref(), Some("local"));
        assert!(told.providers.contains_key("local"));

        let refused = with_approval(ActonAIConfig::default(), Changes::Refuse);
        assert_eq!(
            refused.cli.and_then(|cli| cli.approval),
            Some(ApprovalMode::Deny)
        );
        Ok(())
    }

    #[test]
    fn what_is_said_to_be_handed_on_is_what_is_kept() -> Result<(), Box<dyn std::error::Error>> {
        let full = acton_ai::config::from_str(
            r#"
default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"

[context]
auto_compact = false

[budget]
total_usd = 5.0

[sandbox]
enabled = true

[tool_policy]
deny = ["bash"]

[defaults]
max_tool_rounds = 3
date_in_prompt = true

[cli]
approval = "auto"
notify = false

[mcp_servers.files]
command = "some-server"

[web_search]
provider = "searxng"
base_url = "http://localhost:8888"

[skills]
paths = ["skills"]

[jobs.review]
system_prompt = "Review it."
"#,
        )?;

        let kept = serde_json::to_value(chat_only(full))?;
        let kept = kept.as_object().ok_or("a setup is a table")?;
        let set = |table: &str| {
            kept.get(table).is_some_and(|value| {
                !value.is_null()
                    && value.as_object().is_none_or(|table| !table.is_empty())
                    && value.as_array().is_none_or(|list| !list.is_empty())
            })
        };

        // Every table said to be handed on whole is kept.
        for table in KEPT_WHOLE {
            assert!(set(table), "{table} was dropped");
            assert!(handed_on(&[table, "anything"]), "{table}");
        }
        // And nothing is kept that is not said to be handed on.
        for table in kept.keys().filter(|table| set(table)) {
            assert!(
                handed_on(&[table.as_str()]) || ["defaults", "cli"].contains(&table.as_str()),
                "{table} is kept and not said to be handed on"
            );
        }
        for key in KEPT_DEFAULTS {
            assert!(handed_on(&["defaults", key]), "{key}");
        }
        assert!(!handed_on(&["defaults", "usage_tracking"]));
        assert!(!handed_on(&["defaults"]));
        assert!(!handed_on(&["cli", "approval"]));
        for key in KEPT_OF_THE_COMMAND {
            assert!(handed_on(&["cli", key]), "{key}");
        }
        // What the app reads by itself counts too. The rest of the
        // command's own settings do not.
        assert!(counts_here(&["cli", "approval"]));
        assert!(counts_here(&["cli", "memory"]));
        assert!(counts_here(&["cli", "notify"]));
        assert!(counts_here(&["budget", "total_usd"]));
        assert!(!counts_here(&["cli", "theme"]));
        assert!(!counts_here(&["defaults", "approval"]));
        assert_eq!(kept["cli"]["notify"], false);
        assert!(kept["cli"].get("approval").is_none());
        assert!(handed_on(&["mcp_servers", "files", "command"]));
        assert!(!handed_on::<&str>(&[]));
        Ok(())
    }

    #[test]
    fn of_the_defaults_only_what_a_turn_goes_by_is_kept() -> Result<(), Box<dyn std::error::Error>>
    {
        let full = acton_ai::config::from_str(
            r#"
[providers.local]
type = "ollama"
model = "qwen3:8b"

[defaults]
max_tool_rounds = 3
max_repeated_rounds = 0
tool_timeout_secs = 45
date_in_prompt = true
usage_tracking = false
"#,
        )?;

        let chat = chat_only(full);
        let kept = chat.defaults.ok_or("the limits were dropped")?;

        assert_eq!(kept.max_tool_rounds, Some(3));
        // Zero is an answer of its own: it turns the check off.
        assert_eq!(kept.max_repeated_rounds, Some(0));
        assert_eq!(kept.tool_timeout_secs, Some(45));
        assert_eq!(kept.date_in_prompt, Some(true));
        assert_eq!(kept.usage_tracking, None);

        // A file that says nothing about them hands the engine no section.
        let plain = acton_ai::config::from_str(
            "[providers.local]\ntype = \"ollama\"\nmodel = \"qwen3:8b\"\n\n[defaults]\nusage_tracking = false\n",
        )?;
        assert!(chat_only(plain).defaults.is_none());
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
        let candidates = candidates(
            None,
            &[
                PathBuf::from("acton-ai.toml"),
                PathBuf::from("/nowhere/config.toml"),
            ],
            Some(Path::new("/nowhere/started-here")),
        );

        assert_eq!(
            read(&candidates).map(|setup| setup.source).unwrap_err(),
            Problem::NoFile {
                looked_in: vec![PathBuf::from("/nowhere/config.toml")],
                unread: None,
                own: None,
            }
        );
    }
    const TWO_PROVIDERS: &str = r#"
default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"

[providers.plan]
type = "ChatGPT"
model = "gpt-from-the-file"
"#;

    fn picked(model: &str) -> Choice {
        Choice::Plan {
            model: model.to_owned(),
        }
    }

    fn named(signed: &[(String, String)]) -> Vec<(&str, &str)> {
        signed
            .iter()
            .map(|(name, model)| (name.as_str(), model.as_str()))
            .collect()
    }

    fn plan(models: &[&str]) -> Vec<String> {
        models.iter().map(|model| (*model).to_owned()).collect()
    }

    #[test]
    fn a_provider_the_setup_gives_the_chatgpt_type_uses_the_sign_in()
    -> Result<(), Box<dyn std::error::Error>> {
        let config = acton_ai::config::from_str(TWO_PROVIDERS)?;

        let signed = signed_providers(&config, &[]);

        assert_eq!(named(&signed), [("plan", "gpt-from-the-file")]);
        assert_eq!(answering(&config, &Choice::Setup).as_deref(), Some("local"));
        Ok(())
    }

    #[test]
    fn each_model_of_the_plan_is_a_provider_beside_the_setups()
    -> Result<(), Box<dyn std::error::Error>> {
        let config = acton_ai::config::from_str(TWO_PROVIDERS)?;

        let signed = signed_providers(&config, &plan(&["gpt-picked", "gpt-other"]));

        assert_eq!(
            named(&signed),
            [
                ("chatgpt plan: gpt-other", "gpt-other"),
                ("chatgpt plan: gpt-picked", "gpt-picked"),
                ("plan", "gpt-from-the-file")
            ]
        );
        assert_eq!(
            answering(&config, &picked("gpt-picked")).as_deref(),
            Some("chatgpt plan: gpt-picked")
        );
        Ok(())
    }

    #[test]
    fn a_model_of_the_plan_takes_the_place_of_a_provider_of_its_name()
    -> Result<(), Box<dyn std::error::Error>> {
        let config = acton_ai::config::from_str(
            r#"
[providers."chatgpt plan: gpt-picked"]
type = "chatgpt"
model = "gpt-from-the-file"
"#,
        )?;

        assert_eq!(
            named(&signed_providers(&config, &plan(&["gpt-picked"]))),
            [("chatgpt plan: gpt-picked", "gpt-picked")]
        );
        // Left to the setup, its one provider answers.
        assert_eq!(
            named(&signed_providers(&config, &[])),
            [("chatgpt plan: gpt-picked", "gpt-from-the-file")]
        );
        assert_eq!(
            answering(&config, &Choice::Setup).as_deref(),
            Some("chatgpt plan: gpt-picked")
        );
        Ok(())
    }

    #[test]
    fn a_further_model_of_a_provider_is_one_the_setup_has() -> Result<(), Box<dyn std::error::Error>>
    {
        let config = acton_ai::config::from_str(&format!(
            "{TWO_PROVIDERS}\n[providers.plan.models.gpt-other]\n[providers.local.models.\"big/one\"]\n"
        ))?;

        assert_eq!(
            named(&signed_providers(&config, &[])),
            [
                ("plan", "gpt-from-the-file"),
                ("plan/gpt-other", "gpt-other")
            ]
        );
        let pick = |name: &str| Choice::Provider {
            name: name.to_owned(),
            further: None,
        };
        assert_eq!(
            answering(&config, &pick("local/big/one")).as_deref(),
            Some("local/big/one")
        );
        // A model that was taken out of the setup is no pick.
        assert_eq!(
            answering(&config, &pick("local/gone")).as_deref(),
            Some("local")
        );
        Ok(())
    }

    #[test]
    fn with_no_setup_at_all_the_plan_can_still_answer() {
        let none = ActonAIConfig::default();

        assert!(signed_providers(&none, &[]).is_empty());
        assert_eq!(answering(&none, &Choice::Setup), None);
        assert_eq!(
            named(&signed_providers(&none, &plan(&["gpt-picked"]))),
            [("chatgpt plan: gpt-picked", "gpt-picked")]
        );
    }

    #[test]
    fn a_provider_picked_in_the_window_answers_while_the_setup_has_it()
    -> Result<(), Box<dyn std::error::Error>> {
        let config = acton_ai::config::from_str(TWO_PROVIDERS)?;
        let provider = |name: &str| Choice::Provider {
            name: name.to_owned(),
            further: None,
        };

        assert_eq!(
            answering(&config, &provider("plan")).as_deref(),
            Some("plan")
        );
        // One the setup no longer has is no pick: its default answers.
        assert_eq!(
            answering(&config, &provider("gone")).as_deref(),
            Some("local")
        );
        Ok(())
    }

    #[test]
    fn a_further_model_joins_again_only_where_its_file_is_not_the_apps_to_write()
    -> Result<(), Box<dyn std::error::Error>> {
        let config = acton_ai::config::from_str(&format!(
            "{TWO_PROVIDERS}\n[providers.local.models.\"in/file\"]\n"
        ))?;
        let pick = |provider: &str, model: &str| Choice::Provider {
            name: format!("{provider}/{model}"),
            further: Some(Further {
                provider: provider.to_owned(),
                model: model.to_owned(),
            }),
        };
        let big = pick("local", "vendor/big");
        let again = |origin, choice: &Choice| joins_again(origin, &config, choice).is_some();

        assert_eq!(
            joins_again(Origin::Shared, &config, &big),
            Some(&Further {
                provider: "local".to_owned(),
                model: "vendor/big".to_owned(),
            })
        );
        // The engine starts with the setup's own model meanwhile.
        assert_eq!(answering(&config, &big).as_deref(), Some("local"));

        assert!(!again(Origin::Own, &big));
        // The file has it, or has nothing of its provider any more.
        assert!(!again(Origin::Shared, &pick("local", "in/file")));
        assert!(!again(Origin::Shared, &pick("gone", "big")));
        for other in [
            Choice::Setup,
            Choice::Plan {
                model: "gpt-picked".to_owned(),
            },
            Choice::Provider {
                name: "local/vendor/big".to_owned(),
                further: None,
            },
        ] {
            assert!(!again(Origin::Shared, &other));
        }
        Ok(())
    }

    #[test]
    fn a_cap_in_dollars_keeps_the_plan_out_where_nothing_else_holds_it()
    -> Result<(), Box<dyn std::error::Error>> {
        let kept_out = |budget: &str| {
            acton_ai::config::from_str(&format!("{TWO_PROVIDERS}\n{budget}"))
                .map(|config| plan_kept_out(&config))
        };

        for budget in [
            "[budget]\ntotal_usd = 5.0",
            "[budget]\ntotal_usd = 5.0\nallow_unpriced = false",
            "[budget.providers]\nlocal = 2.0",
            // A cap on one provider of the plan is not one on its list.
            "[budget]\ntotal_usd = 5.0\n[budget.provider_tokens]\nplan = 2000000",
        ] {
            assert!(kept_out(budget)?, "{budget}");
        }
        for budget in [
            "",
            "[budget]\ntotal_usd = 5.0\nallow_unpriced = true",
            "[budget]\ntotal_usd = 5.0\nchatgpt_tokens = 2000000",
            "[budget]\nchatgpt_tokens = 2000000",
            "[budget.provider_tokens]\nplan = 2000000",
        ] {
            assert!(!kept_out(budget)?, "{budget}");
        }
        Ok(())
    }

    #[test]
    fn a_cap_in_dollars_names_the_prices_the_file_lacks() -> Result<(), Box<dyn std::error::Error>>
    {
        const PROVIDERS: &str = r#"
[providers.near]
type = "ollama"
model = "small"

[providers.far]
type = "openai"
model = "large"
[providers.far.pricing]
input_per_mtok = 1.0
output_per_mtok = 2.0
[providers.far.models."v1.5"]

[providers."a b"]
type = "openai"
model = "other"

[providers.plan]
type = "chatgpt"
model = "gpt-stand-in"
"#;
        let missing = |budget: &str| {
            acton_ai::config::from_str(&format!("{PROVIDERS}\n{budget}"))
                .map(|config| price_tables_missing(&config))
        };
        let all = [
            "[providers.\"a b\".pricing]",
            "[providers.far.models.\"v1.5\".pricing]",
            "[providers.near.pricing]",
        ];
        assert_eq!(missing("[budget]\ntotal_usd = 5.0")?, all);
        assert_eq!(missing("[budget.providers]\nfar = 5.0")?, all);
        // A cap in tokens holds a provider, with every model of it.
        assert_eq!(
            missing("[budget]\ntotal_usd = 5.0\n[budget.provider_tokens]\nfar = 10\nnear = 10")?,
            all[..1]
        );
        for none in [
            "",
            "[budget]\ntotal_usd = 5.0\nallow_unpriced = true",
            "[budget.provider_tokens]\nfar = 10",
        ] {
            assert!(missing(none)?.is_empty(), "{none}");
        }
        Ok(())
    }

    #[test]
    fn several_providers_and_no_default_leave_the_answer_to_the_engine()
    -> Result<(), Box<dyn std::error::Error>> {
        let config = acton_ai::config::from_str(
            r#"
[providers.one]
type = "ollama"
model = "a"

[providers.two]
type = "ollama"
model = "b"
"#,
        )?;

        assert_eq!(answering(&config, &Choice::Setup), None);
        Ok(())
    }
}
