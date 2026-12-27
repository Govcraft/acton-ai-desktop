//! Starts and stops everything behind the window.
//!
//! This is wiring only: the engine, the actors and the bridge are connected
//! here and nothing is decided here.

use std::collections::BTreeSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::agreements::Agreements;
use acton_ai::attention::Attention;
use acton_ai::chatgpt::ChatGpt;
use acton_ai::config::tool::{Proposable, SettingsTool, StartedSettingsTool, Unasked};
use acton_ai::config::{ActonAIConfig, SandboxFileConfig};
use acton_ai::conversation::Conversation;
use acton_ai::instructions::{InstructionFiles, InstructionFilesConfig, InstructionsView};
use acton_ai::kept_files::DEFAULT_KEPT_LIMIT_MB;
use acton_ai::launch::LaunchEvent;
use acton_ai::memory::facts::window_holds_memory;
use acton_ai::memory::{FactStoreConfig, MemoryTools};
use acton_ai::messages::Message;
use acton_ai::prelude::{ActonAI, ActonAIBuilder, ProviderConfig};
use acton_ai::providers::ProviderInfo;
use acton_ai::record::{ContextAt, DEFAULT_RECORDS_LIMIT_MB, MemoryUse};
use acton_ai::safe_defaults::{SafeStart, WorkFolder};
use acton_ai::session::note;
use acton_ai::shell::{Shell, ShellOptions};
use acton_ai::types::{ConversationId, TurnId};
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::sync::{oneshot, watch};

use crate::account::{Choice, Effort, Plan, Remembered};
use crate::bridge::{self, Bridge, Inbound, Inlet, Intents};
use crate::calling::{self, Caller};
use crate::caps::{Books, Counted};
use crate::catalog::{self, Catalog};
use crate::chat::gate::Gate;
use crate::chat::proposal::{self, Asker};
use crate::chat::session::{self, Session};
use crate::chat::state::Answers;
use crate::chat::{ChatView, Leaving, Queue, Row, WasSent, command, noted};
use crate::copies::Copies;
use crate::instructions::{self, Wanted};
use crate::library::{ChatId, NotBack, OpenChat, Reopened, Shelf};
use crate::memory::desk::{self, FactsBridge};
use crate::memory::{self, ForChat, MemoryView, Remembering};
use crate::mention;
use crate::missing::Missing;
use crate::models::{self, Running};
use crate::records::{self, Recording};
use crate::roster::Roster;
use crate::scripted::{self, Pace, ScriptedModel};
use crate::servers::{self, Server};
use crate::settings::{self, SettingsView};
use crate::setup::{self, Candidate, Origin, Problem, Setup, Using, Via};
use crate::skills::{self, Skill};
use crate::spent::{self, Keeper, Spent};
use crate::trust::{self, Changes, Closed, Folder, NoFolder, Safeguards, Sandbox, Tools};

/// What the model is told it is, where the person says nothing about it.
const ROLE: &str = "You are a helpful assistant in a desktop app.";

/// What the model is told about where its answers appear.
const SHOWN_AS: &str = "Your answers are shown as formatted Markdown: headings, lists, tables \
and code blocks.";

/// What the model is told: the person's `own` instructions in place of the
/// app's few words on what it is, then what is true of this chat whatever
/// they say, which is how its answers are shown, that it has tools, and
/// `of_skills` when it has skills as well.
fn system_prompt(own: Option<&str>, tools: &ToolSetup, of_skills: Option<&str>) -> String {
    let base = own.map_or_else(
        || format!("{ROLE} {SHOWN_AS}"),
        |own| format!("{own}\n\nYou answer in a desktop app. {SHOWN_AS}"),
    );
    let told = match tools {
        ToolSetup::Off(_) => base,
        ToolSetup::In { folder, .. } => format!(
            "{base} You have tools that read and change files and run commands in the \
             folder {}. Use paths inside that folder. The person sees every call, and approves \
             each one that changes something before it runs.",
            folder.display()
        ),
    };
    match of_skills {
        Some(skills) => format!("{told} {skills}"),
        None => told,
    }
}

/// What the model is told about a setting that only the person can change:
/// where in the window they do it. The engine has said before this that
/// nothing changed and that the person was not asked.
///
/// `key` is the setting's place in a setup file, and empty for a name the
/// engine does not know.
fn where_to_change(key: &[&str]) -> String {
    let place = match key {
        // Which model answers, and how much it reasons, is picked where
        // the next message is written.
        ["default_provider"]
        | ["providers", _, "model" | "reasoning_effort"]
        | ["providers", _, "models", _, "reasoning_effort"] => {
            "They pick the model and its effort under the message box."
        }
        _ => {
            "The Settings page, at the foot of the sidebar, lists every setting and says how each \
             one is changed."
        }
    };
    format!("Tell them where it is done. {place}")
}

/// Starts the tool a model looks up its settings with and proposes changes
/// to them.
///
/// The provider is left out of what it may propose: which one answers
/// decides where the chat is sent, and the window asks about that itself.
async fn settings_tool(ai: &ActonAI, asker: &SupervisedChild) -> Option<StartedSettingsTool> {
    let asker = asker.current()?;
    Some(
        SettingsTool::for_runtime(ai)
            .asker(asker)
            .may_propose([Proposable::Effort, Proposable::Temperature])
            .for_the_person(|unasked: &Unasked| {
                let key: Vec<&str> = unasked.key.iter().flatten().map(String::as_str).collect();
                where_to_change(&key)
            })
            .start()
            .await,
    )
}

/// What an engine has of the `AGENTS.md` files.
struct Steering {
    /// The way to them for a turn. `None` for an engine that uses none.
    guided: Option<session::Guided>,
    /// Where a window reads them.
    files: instructions::Feed,
    /// Where a window answers about them.
    answered: instructions::Intents,
}

/// Starts what finds the `AGENTS.md` files of a chat whose tools work in
/// `folder`, and has the person asked about them. `base` is what the model
/// is told before any of them, and what `memory` told it stands after them.
async fn steer(
    runtime: &mut ActorRuntime,
    workspace: &SupervisorHandle,
    wanted: Wanted,
    folder: Option<PathBuf>,
    base: Arc<str>,
    memory: Option<Remembering>,
) -> anyhow::Result<Steering> {
    let (answered, inlet) = instructions::intents();
    let places = match wanted {
        Wanted::On(places) => places,
        Wanted::Off(why) => {
            return Ok(Steering {
                guided: None,
                files: instructions::Feed::none(why),
                answered,
            });
        }
    };
    let (published, files) = watch::channel(InstructionsView::default());
    let agreements = Agreements::spawn(runtime, places.answers).await;
    let mut chat = InstructionFilesConfig::new(agreements).publishing_to(published);
    if let Some(folder) = folder {
        chat = chat.for_folder(folder);
    }
    if let Some(own) = places.own {
        chat = chat.with_own_file(own);
    }
    let config = ActorConfig::for_supervised_child(
        "instructions",
        (**workspace).clone(),
        Some(runtime.broker()),
    )
    .context("the instructions could not be named")?;
    let by = workspace
        .supervise_with::<InstructionFiles, _>(runtime, config, move |files| {
            InstructionFiles::configure(files, &chat);
        })
        .await
        .context("the instructions did not start")?;
    // Tracked by the workspace, so it is part of its shutdown.
    drop(
        workspace
            .tracker()
            .spawn(instructions::carry(inlet, by.clone())),
    );
    Ok(Steering {
        guided: Some(session::Guided { by, base, memory }),
        files: instructions::Feed::of(files),
        answered,
    })
}

/// Opens what is remembered about the project the tools of a chat work in,
/// or says why the chat goes without. A chat never fails to open for want
/// of its memory.
async fn remember(
    runtime: &mut ActorRuntime,
    ai: &ActonAI,
    wanted: memory::Wanted,
    folder: Option<&Path>,
    saved: Option<&OpenChat>,
) -> Result<Remembering, memory::Off> {
    let facts = match wanted {
        memory::Wanted::On(facts) => facts,
        memory::Wanted::Barred(_) => return Err(memory::Off::Setup),
        memory::Wanted::Off(why) => return Err(why),
    };
    let folder = folder.ok_or(memory::Off::NoFolder)?;
    let window = ai.context_window_for(ai.default_provider_name());
    let tokens = window.as_ref().map(|window| window.config().max_tokens);
    if let Some(tokens) = tokens.filter(|_| !window_holds_memory(tokens)) {
        return Err(memory::Off::SmallWindow(tokens));
    }
    let chat = ForChat {
        session: saved.map(|chat| chat.id().to_string()),
        sessions: match saved {
            Some(chat) => chat.store().await,
            None => None,
        },
        window,
    };
    memory::open(
        runtime,
        &facts,
        ai.secret_source(),
        ai.time_source().clone(),
        folder,
        chat,
    )
    .await
    .map_err(|why| {
        tracing::warn!(%why, "the chat goes on without project memory");
        memory::Off::Unopened(Arc::from(why))
    })
}

/// Starts what the person goes through the project's facts with. `None`
/// where there is no project or no place for facts. A chat that has no
/// memory of its own can still show them.
async fn facts_of(
    runtime: &ActorRuntime,
    workspace: &SupervisorHandle,
    ai: &ActonAI,
    kept: Option<FactStoreConfig>,
    folder: Option<&Path>,
    remembering: Option<&Remembering>,
) -> Option<FactsBridge> {
    let store = match remembering {
        Some(memory) => desk::Store::Held(memory.store().clone()),
        None => desk::Store::At(kept?, ai.secret_source(), ai.time_source().clone()),
    };
    desk::start(runtime, workspace, folder?, store)
        .await
        .inspect_err(|error| tracing::warn!(%error, "the project's facts cannot be shown"))
        .ok()
}

/// Starts what finds the project's files for an `@`, and reads the pictures
/// a message names. `None` where the model works in no folder: it could
/// read none of them.
async fn files_of(
    runtime: &ActorRuntime,
    workspace: &SupervisorHandle,
    ai: &ActonAI,
    folder: Option<&Path>,
) -> Option<(mention::Files, mention::Bridge)> {
    folder?;
    mention::start(runtime, workspace, ai.project_files())
        .await
        .inspect_err(|error| tracing::warn!(%error, "no file can be named with an @"))
        .ok()
}

/// The root of the app's own actors. It starts each conversation's session
/// and starts it again if it ever ends by accident.
#[acton_actor]
struct Workspace;

/// Everything behind the window.
#[derive(Debug)]
pub struct Engine {
    ai: ActonAI,
    /// The engine's side of the chat: its history and what answers it.
    conversation: Conversation,
    /// Where the session publishes the chat as the window draws it.
    published: watch::Sender<ChatView>,
    /// What keeps the records of the turns, which has the last one written
    /// before the engine stops.
    recording: Recording,
    /// What has a copy made of each file a turn changes.
    copies: Option<Copies>,
    /// Where the settings actor publishes what the engine holds.
    settings: watch::Sender<SettingsView>,
    /// Where the window says what the person does on the settings page.
    changes_asked: settings::Intents,
    /// Where the catalog publishes the models each provider has.
    catalog: watch::Sender<Catalog>,
    /// Where the window says what the person does with them.
    models_asked: catalog::Intents,
    /// Where a window reads the `AGENTS.md` files.
    files: instructions::Feed,
    /// Where the window says what the person answers about them.
    files_answered: instructions::Intents,
    /// For telling the intent carrier that the app is closing.
    intents: Intents,
    /// The way to say whether the person is there, and to read what they
    /// are to be told.
    calls: calling::Bridge,
    /// The session, across its restarts.
    session: SupervisedChild,
    /// The settings actor, across its restarts.
    listing: SupervisedChild,
    /// The tool the model looks up its settings with, where it has tools.
    settings_tool: Option<StartedSettingsTool>,
    /// The root of the app's own actors, which stops before the engine.
    workspace: ActorHandle,
    /// What every call that can change something has to pass, when the
    /// window is the one that decides.
    gate: Option<Gate>,
    /// What the setup said about changes.
    changes: Option<Changes>,
    /// Why the model has no tools, when it has none.
    no_tools: Option<NoFolder>,
    /// What keeps a command from a sign-in saved inside the tools' folder.
    safeguards: Safeguards,
    /// The MCP servers this engine is connected to.
    servers: Arc<[Server]>,
    /// The skills this engine has read, where the setup says to look.
    skills: Option<Arc<[Skill]>>,
    /// What the setup names and this engine started without.
    missing: Missing,
    /// What is remembered about the project, or why this chat has none.
    memory: Result<Remembering, memory::Off>,
    /// The way to the project's facts, for the person to go through.
    facts: Option<FactsBridge>,
    /// The way to the project's files, for the person to name one in a
    /// message.
    mentions: Option<mention::Bridge>,
    /// What the person's setup has the model told with every message.
    own_instructions: Option<Arc<str>>,
    /// The saved chat this engine writes to, held open for as long as the
    /// engine or one that takes the chat over is there.
    saved: Option<OpenChat>,
    /// Where this run's count against the caps is kept between engines.
    /// It is told what this engine used when the engine stops.
    spent: Option<Keeper>,
}

/// Which model the engine answers with.
#[derive(Clone, Debug)]
pub enum Model {
    /// The model built into the app, answering at this pace. It reads no
    /// file and uses no network.
    Scripted(Pace),
    /// The providers of a setup that was read from a file.
    Configured(Box<ActonAIConfig>),
    /// The providers of a setup, with the ones that use the person's
    /// ChatGPT sign-in.
    Signed(Box<Signed>),
}

/// A setup together with the person's ChatGPT sign-in.
#[derive(Clone, Debug)]
pub struct Signed {
    /// The setup. It may name no provider at all.
    pub config: ActonAIConfig,
    /// The app's sign-in service. The engine sends the requests of every
    /// provider on the plan with it, and starts no sign-in of its own.
    pub service: ChatGpt,
    /// The models of the person's plan to have ready, each as a provider
    /// of its own.
    pub plan: Vec<String>,
    /// An empty folder of the app's own, named to the engine when the
    /// model has no tools. See [`Plan::apart`].
    pub apart: Option<PathBuf>,
}

/// The tools the model is to have.
#[derive(Clone, Debug)]
pub enum ToolSetup {
    /// None, and why.
    Off(NoFolder),
    /// The built-in tools, confined to a folder.
    In {
        /// The folder.
        folder: PathBuf,
        /// What happens to a call that can change something.
        changes: Changes,
        /// How commands and file writes are kept in.
        sandbox: Sandbox,
    },
}

impl ToolSetup {
    /// The built-in tools in `folder`, held back the way a setup with
    /// nothing to say about it holds them back.
    #[must_use]
    pub fn in_folder(folder: Folder) -> Self {
        Self::of(folder, Changes::Ask, Sandbox::AsSetUp)
    }

    /// The built-in tools in `folder`, or none when there is no folder.
    #[must_use]
    pub fn of(folder: Folder, changes: Changes, sandbox: Sandbox) -> Self {
        match folder {
            Ok(folder) => Self::In {
                folder,
                changes,
                sandbox,
            },
            Err(why) => Self::Off(why),
        }
    }

    /// What happens to a call that can change something, where the model
    /// has tools.
    #[must_use]
    pub const fn changes(&self) -> Option<Changes> {
        match self {
            Self::In { changes, .. } => Some(*changes),
            Self::Off(_) => None,
        }
    }

    /// The same tools, unless nothing would keep them out of
    /// one of `closed`: then none, with that reason. `lists` says whether
    /// the setup lists tools that run without a question. See
    /// [`trust::apart_from`].
    #[must_use]
    pub fn kept_from(self, closed: &Closed, lists: bool) -> Self {
        match self {
            Self::In {
                folder,
                changes,
                sandbox,
            } => Self::of(
                trust::apart_from(Ok(folder), closed, lists),
                changes,
                sandbox,
            ),
            off @ Self::Off(_) => off,
        }
    }

    /// The folder the tools work in, where the model has tools.
    #[must_use]
    pub fn folder(&self) -> Option<&Path> {
        match self {
            Self::In { folder, .. } => Some(folder),
            Self::Off(_) => None,
        }
    }

    /// The engine's safe start for these tools: what it closes to them
    /// besides what it closes by itself, and the settings `file` it lets
    /// them read and not change.
    ///
    /// The engine knows the folders of the ChatGPT sign-ins, what the
    /// person agreed to, and their settings in the usual places. The app
    /// names what is its own.
    ///
    /// Nobody is named here to ask. The engine refuses every call that
    /// could change something until it is given the app's [`Gate`], and
    /// that is given to the builder itself: the engine leaves out the one
    /// a start names where a setup lists tools, and a setup that lists
    /// tools and refuses changes would then run what it lists.
    fn start(&self, closed: &Closed, file: Option<&Path>) -> SafeStart {
        let start = match self {
            Self::In { folder, .. } => closed
                .own
                .iter()
                .fold(SafeStart::new(folder), SafeStart::own_files),
            // Without tools there is nothing to keep out of them.
            Self::Off(_) => SafeStart::without_tools(),
        };
        let start = closed.sign_ins.iter().fold(start, SafeStart::sign_in);
        file.into_iter().fold(start, SafeStart::settings_file)
    }
}

/// A chat that goes on behind another engine.
///
/// A provider is fixed when an engine starts, so a model the engine was
/// not started with needs a new engine. The chat is not ended for that:
/// its history goes to the new engine's conversation, and its rows to the
/// new session, as they were drawn.
#[derive(Clone, Debug, Default)]
pub struct Carried {
    /// The engine's history of the chat.
    pub messages: Vec<Message>,
    /// Those of the messages that the person added to the chat's last
    /// question while the model worked on it. The engine has to know them
    /// to find the question when it is tried again.
    pub added: Vec<Message>,
    /// The finished rows, as the window drew them.
    pub rows: Arc<[Row]>,
    /// What the person sent that waits for its turn. It goes on waiting
    /// behind the new engine, and goes when that has started.
    pub queue: Queue,
    /// What the last turn sent the model.
    pub context: Option<Arc<ContextAt>>,
    /// The saved chat it is, held open for writing. `None` for a chat
    /// that is not saved.
    pub saved: Option<OpenChat>,
    /// What is left to do for a chat that went back to an earlier message
    /// just now.
    pub earlier: Option<Earlier>,
}

/// What an engine does for a chat that goes on from an earlier message,
/// before its first turn.
#[derive(Clone, Debug)]
pub struct Earlier {
    /// The conversation the chat was until then. Its copies of files are
    /// taken over.
    pub from: ConversationId,
    /// The turns that are still part of the chat.
    pub turns: Vec<TurnId>,
    /// What the model is told of what it does not see any more.
    pub note: Option<String>,
    /// The tools the person answered "always" for.
    pub always: Arc<BTreeSet<Arc<str>>>,
}

impl Carried {
    /// Whether there is anything to carry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.queue.is_empty() && self.earlier.is_none()
    }
}

/// A saved chat the person opened: its rows are drawn anew, and nothing
/// waits in it.
impl From<Reopened> for Carried {
    fn from(reopened: Reopened) -> Self {
        let Reopened {
            chat,
            said,
            history,
            notes,
        } = reopened;
        Self {
            added: note::added_last(&history, &note::began_a_turn(&said, &notes)),
            messages: history,
            rows: noted::drawn(&said, &notes),
            queue: Queue::default(),
            context: None,
            saved: Some(chat),
            earlier: None,
        }
    }
}

/// What to start the engine with.
#[derive(Clone, Debug)]
pub struct Launch {
    /// The models it can answer with.
    pub model: Model,
    /// The tools it has.
    pub tools: ToolSetup,
    /// The provider that answers first, by its name. `None` leaves it to
    /// the setup.
    pub answer_with: Option<String>,
    /// How much the model is asked to reason.
    pub effort: Effort,
    /// The chat to go on with, if this engine takes one over.
    pub carried: Option<Carried>,
    /// Folders the tools are kept from, besides the ones every run of the
    /// app knows of: the one of the sign-in this run was given, and the one
    /// the person's answers about a project's files are kept in.
    pub closed: Closed,
    /// The setup file the model's configuration was read from, and whose
    /// it is. `None` for an engine that was started from no file.
    pub source: Option<Candidate>,
    /// Where this run's count against the caps is kept between engines.
    /// The engine's caps start from what the engines before it used, and
    /// what it uses itself is added when it stops. With `None` its caps
    /// start at nothing and what it uses is kept nowhere.
    pub spent: Option<Keeper>,
    /// Whether the model is given `AGENTS.md` files, and where the
    /// person's answers about them are kept.
    pub instructions: Wanted,
    /// Whether the chat has project memory, and which facts it uses.
    pub memory: memory::Wanted,
    /// The person's own instructions, which the model is given with every
    /// message. `None` leaves it at the app's few words.
    pub own_instructions: Option<Arc<str>>,
}

impl Launch {
    /// A start on what the setup names, with a new chat.
    #[must_use]
    pub const fn new(model: Model, tools: ToolSetup) -> Self {
        Self {
            model,
            tools,
            answer_with: None,
            effort: None,
            carried: None,
            closed: Closed {
                sign_ins: Vec::new(),
                own: Vec::new(),
            },
            source: None,
            spent: None,
            instructions: Wanted::Off(instructions::Off::ThisRun),
            memory: memory::Wanted::Off(memory::Off::ThisRun),
            own_instructions: None,
        }
    }
}

/// What an engine's caps start from: what the engines before it in this
/// run used.
///
/// Nothing for a setup that keeps its count in a ledger file. The file
/// has what every engine before this one used, in this run and in earlier
/// ones, and the engine counts from the file alone. Giving it a count as
/// well would have it leave the count out and say so in the log at every
/// start.
async fn starts_with(spent: Option<&Keeper>, model: &Model) -> Spent {
    let ledger = match model {
        Model::Scripted(_) => None,
        Model::Configured(config) => setup::ledger(config),
        Model::Signed(signed) => setup::ledger(&signed.config),
    };
    match (spent, ledger) {
        (Some(keeper), None) => keeper.so_far().await,
        (None, _) | (_, Some(_)) => Spent::new(),
    }
}

/// The file the engine may write a saved setting to: the setup file, when
/// it is the app's own.
///
/// The engine's configuration keeper writes to the file it is told the
/// configuration came from. The app only reads the `acton-ai` command's
/// file, so the keeper is never told of that one, and an engine started
/// from it can change a setting for its own run and no further.
fn written_by_the_keeper(source: Option<&Candidate>) -> Option<&Path> {
    source
        .filter(|source| source.origin == Origin::Own)
        .map(|source| source.file.as_path())
}

/// Takes what the engine says while it starts.
///
/// What it says about a server or skills it starts without goes to the
/// window through `said`. What it says about a sign-in inside the tools'
/// folder is asked of the engine once it runs (`ActonAI::safeguards`).
/// The rest is written to the log, as the engine writes it when nobody
/// listens.
fn hearing(
    builder: ActonAIBuilder,
    said: runtime::mpsc::UnboundedSender<LaunchEvent>,
) -> ActonAIBuilder {
    builder.launch_reporter(move |event| match event {
        LaunchEvent::Safeguard { text } => tracing::warn!("{text}"),
        // The engine that started is the only one that reads these. One
        // that did not start has nobody to tell.
        //
        // Why it failed may name a key, so it is not logged from here.
        LaunchEvent::McpServerFailed { ref server, .. } => {
            tracing::warn!(server, "an MCP server did not start");
            let _ = said.send(event);
        }
        LaunchEvent::SkillPathFailed { ref path, .. } => {
            tracing::warn!(path = %path.display(), "a path for skills could not be read");
            let _ = said.send(event);
        }
        LaunchEvent::Waiting {
            provider,
            model,
            text,
        } => tracing::warn!(provider, model, "{text}"),
        LaunchEvent::Notice { provider, text } => tracing::warn!(provider, "{text}"),
        // The settings page says it beside the cap (`caps::Caps::waits`).
        LaunchEvent::BudgetNotice { text } => tracing::info!("{text}"),
        LaunchEvent::McpNotice { server, text } => tracing::info!(server, "{text}"),
        other => tracing::warn!(?other, "the engine said something while it started"),
    })
}

impl From<Model> for Launch {
    /// A model with no tools.
    fn from(model: Model) -> Self {
        Self::new(
            model,
            ToolSetup::Off(NoFolder::Unusable("no folder was given".to_owned())),
        )
    }
}

/// Gives the builder its models, and says which answers first.
fn with_model(
    builder: ActonAIBuilder,
    model: Model,
    tools: &ToolSetup,
    start: SafeStart,
    answer_with: Option<&str>,
) -> anyhow::Result<ActonAIBuilder> {
    let builder = with_providers(builder, model, tools, start)?;
    Ok(match answer_with {
        Some(provider) => builder.default_provider(provider),
        None => builder,
    })
}

/// Gives the builder every provider it can answer with.
fn with_providers(
    builder: ActonAIBuilder,
    model: Model,
    tools: &ToolSetup,
    start: SafeStart,
) -> anyhow::Result<ActonAIBuilder> {
    match model {
        // The built-in model reads no file. The engine is still told the
        // window's rule about changes, so the settings page can change it.
        Model::Scripted(pace) => Ok(configured(builder, ActonAIConfig::default(), tools, start)?
            .provider_client(
                scripted::PROVIDER,
                ProviderConfig::custom(scripted::MODEL),
                Arc::new(ScriptedModel::new(pace)),
            )),
        Model::Configured(config) => configured(builder, *config, tools, start),
        Model::Signed(signed) => {
            let Signed {
                config,
                service,
                plan,
                apart,
            } = *signed;
            let builder = configured(builder, config, tools, start)?.chatgpt_service(service);
            // A provider serves one model, so each of the plan's models is
            // a provider of its own.
            let builder = plan.into_iter().fold(builder, |builder, model| {
                builder.provider_named(
                    models::plan_provider(&model),
                    ProviderConfig::chatgpt_plan(model),
                )
            });
            Ok(match (tools, apart) {
                (ToolSetup::Off(_), Some(apart)) => builder.workspace(apart),
                _ => builder,
            })
        }
    }
}

/// Gives the builder the providers and the rules of a setup, and the
/// model its tools where it has any, by the engine's safe `start` for them:
/// confined to their folder, and in the default sandbox where the setup has
/// no `[sandbox]` section.
///
/// For a model without tools the start leaves out the setup's sandbox, its
/// rules for tools, its servers and its skills.
fn configured(
    builder: ActonAIBuilder,
    config: ActonAIConfig,
    tools: &ToolSetup,
    start: SafeStart,
) -> anyhow::Result<ActonAIBuilder> {
    let config = match tools {
        ToolSetup::In {
            folder,
            changes,
            sandbox,
        } => {
            // The engine is told the window's own rule about changes, the
            // one the gate starts with, so that the settings page can
            // change it while the engine runs. It is never told what the
            // file says.
            let config = setup::with_approval(config, *changes);
            let config = servers::started_in(config, folder);
            let config = skills::looked_for_in(config, folder);
            match sandbox {
                Sandbox::AsSetUp => config,
                Sandbox::Off => ActonAIConfig {
                    sandbox: Some(SandboxFileConfig {
                        enabled: Some(false),
                        ..SandboxFileConfig::default()
                    }),
                    ..config
                },
            }
        }
        ToolSetup::Off(_) => config,
    };
    builder
        .safe_start(config, start)
        .context("the setup could not be applied")
}

/// Gives the builder the gate every call that can change something has to
/// pass, where the model has tools.
fn with_gate(builder: ActonAIBuilder, tools: &ToolSetup) -> (ActonAIBuilder, Option<Gate>) {
    let ToolSetup::In { changes, .. } = tools else {
        return (builder, None);
    };
    // A setup that lists the tools that may run has approved them in
    // writing. The engine's own rules refuse every other call, and nobody
    // is asked. The gate is there all the same, for the person can refuse
    // changes on the settings page, and that comes before the list.
    //
    // In any other chat every command waits for the person, or is refused.
    // The engine's safe start counts on that: where nothing else keeps a
    // command from a sign-in saved inside the folder, it says so once it
    // has started, and the session then takes no "always" for the shell.
    let gate = Gate::new(*changes);
    let asked = gate.clone();
    let builder = builder.on_tool_approval(move |invocation| {
        let gate = asked.clone();
        async move { gate.decide(invocation).await }
    });
    (builder, Some(gate))
}

impl Engine {
    /// Starts the engine with one conversation.
    ///
    /// The engine is given a model, its spend cap and, when there is a
    /// folder for them, the built-in tools and the setup's MCP servers. It
    /// gets no database, so it leaves the `acton-ai` command's own sessions
    /// alone.
    ///
    /// # Errors
    ///
    /// Fails if the engine or one of the actors cannot start.
    pub async fn launch(launch: impl Into<Launch>) -> anyhow::Result<(Self, Bridge)> {
        let Launch {
            model,
            tools,
            answer_with,
            effort,
            carried,
            closed,
            source,
            spent,
            instructions,
            memory: remembered,
            own_instructions,
        } = launch.into();
        // Whether the setup lists the tools that may run.
        let lists_tools = match &model {
            Model::Scripted(_) => false,
            Model::Configured(config) => trust::lists_tools(config),
            Model::Signed(signed) => trust::lists_tools(&signed.config),
        };
        // No engine's tools read a saved ChatGPT sign-in, whatever model
        // answers: its tokens are files. The engine's safe start keeps every
        // tool out of the folders those are in, and the tools are taken away
        // where that is not enough. Its file tools also refuse the app's own
        // files and what the person answered about a project's files, whether
        // or not this engine uses any: a later one does.
        let closed = closed_here().and(closed).and(Closed {
            own: instructions
                .kept_in()
                .map(Path::to_path_buf)
                .into_iter()
                .collect(),
            ..Closed::default()
        });
        let tools = tools.kept_from(&closed, lists_tools);
        let folder = tools.folder().map(Path::to_path_buf);
        // Nor do the file tools reach into the file of the facts. That is
        // no reason to take them away: the memory tools change the same
        // facts. So it is closed to them here, and not above.
        let start = tools.start(
            &closed.and(Closed {
                own: remembered.kept_in().into_iter().collect(),
                ..Closed::default()
            }),
            source.as_ref().map(|source| source.file.as_path()),
        );
        let builder = ActonAI::builder().app_name(setup::APP);
        // The models of the setup, for saying where each provider's turns
        // are sent.
        let offers = match &model {
            Model::Scripted(_) => vec![models::scripted()],
            Model::Configured(config) => models::of_setup(config),
            Model::Signed(signed) => models::of_setup(&signed.config),
        };
        // Where the setup says its MCP servers are, for saying who a call
        // is given to.
        let named = match &model {
            Model::Scripted(_) => Vec::new(),
            Model::Configured(config) => servers::named(config),
            Model::Signed(signed) => servers::named(&signed.config),
        };
        // Whether the setup wants the person called back to a chat they
        // have looked away from.
        let calls_back = match &model {
            Model::Scripted(_) => true,
            Model::Configured(config) => setup::calls_back(config),
            Model::Signed(signed) => setup::calls_back(&signed.config),
        };
        // How much room the records of the turns may take, where the setup
        // wants them kept.
        let records_limit = match &model {
            Model::Scripted(_) => Some(DEFAULT_RECORDS_LIMIT_MB),
            Model::Configured(config) => setup::records_limit(config),
            Model::Signed(signed) => setup::records_limit(&signed.config),
        };
        // How much room the copies of changed files may take, where the
        // setup wants them made.
        let copies_limit = match &model {
            Model::Scripted(_) => Some(DEFAULT_KEPT_LIMIT_MB),
            Model::Configured(config) => setup::copies_limit(config),
            Model::Signed(signed) => setup::copies_limit(&signed.config),
        };
        // The caps go on from where the engines before this one left
        // them. The engine prices what it is given at its own rates.
        let before = starts_with(spent.as_ref(), &model).await;
        let builder = if before.is_empty() {
            builder
        } else {
            builder.spend_carried(before)
        };
        let builder = with_model(builder, model, &tools, start, answer_with.as_deref())?;
        let builder = match written_by_the_keeper(source.as_ref()) {
            Some(file) => builder.config_file(file),
            None => builder,
        };
        let (builder, gate) = with_gate(builder, &tools);
        let (said, mut heard) = runtime::mpsc::unbounded_channel();
        let ai = hearing(builder, said)
            .start_without_what_failed()
            .launch()
            .await
            .context("the engine did not start")?;
        // The engine has started, so it has said all it will.
        let heard: Vec<LaunchEvent> = std::iter::from_fn(|| heard.try_recv().ok()).collect();
        let safeguards = Safeguards::of(&ai.safeguards());
        let secrets = ai.secrets().await;
        let missing = Missing::told_by(&heard, |text| secrets.taken_out_of(text));

        let servers = servers::connected(&ai, &named);
        let skills = skills::read(&ai);

        // Where the count stands as the engine starts: where the engines
        // before it in this run left it. One that keeps its count in a
        // file goes on from what the file says.
        let (books, counted) = Books::open(&ai).await.unzip();
        let Counted { caps, spend } = counted.unwrap_or_default();

        let Carried {
            messages,
            added,
            rows,
            queue,
            context,
            saved,
            earlier,
        } = carried.unwrap_or_default();
        let prompt = system_prompt(
            own_instructions.as_deref(),
            &tools,
            skills::told(skills.as_deref().unwrap_or_default()),
        );
        let saving = saved.clone().map(|chat| session::Saving {
            chat,
            prompt: Arc::from(prompt.as_str()),
        });

        let mut runtime = ai.runtime().clone();
        let workspace = runtime
            .new_supervisor_with_name::<Workspace>(
                "workspace".to_string(),
                SupervisionStrategy::OneForOne,
            )
            .start()
            .await;
        // The one the engine puts a model's proposals to. It is there
        // before the conversation, whose tool sends to it, and is told of
        // the session when there is one.
        let config = ActorConfig::for_supervised_child(
            "asker",
            (*workspace).clone(),
            Some(runtime.broker()),
        )
        .context("the asker could not be named")?
        // The engine holds the address of this one incarnation, so a
        // second would never be sent anything.
        .with_restart_policy(RestartPolicy::Temporary);
        let asker = workspace
            .supervise_with::<Asker, _>(&runtime, config, proposal::configure_asker)
            .await
            .context("the asker did not start")?;
        let settings_tool = match &tools {
            ToolSetup::In { .. } => settings_tool(&ai, &asker).await,
            ToolSetup::Off(_) => None,
        };

        // What earlier chats, here and in the terminal, found worth
        // keeping about the project. It is read anew by each engine and
        // never saved with the chat.
        let kept = remembered.kept().cloned();
        let memory = remember(
            &mut runtime,
            &ai,
            remembered,
            folder.as_deref(),
            saved.as_ref(),
        )
        .await;
        let remembering = memory.as_ref().ok();
        let facts = facts_of(
            &runtime,
            &workspace,
            &ai,
            kept,
            folder.as_deref(),
            remembering,
        )
        .await;

        let (pictures, mentions) = files_of(&runtime, &workspace, &ai, folder.as_deref())
            .await
            .unzip();

        // The files that steer the model, which every question asks for.
        let steering = steer(
            &mut runtime,
            &workspace,
            instructions,
            folder.clone(),
            Arc::from(prompt.as_str()),
            remembering.cloned(),
        )
        .await?;

        let (prompt, messages) = match remembering.map(Remembering::told) {
            Some(told) => (told.after(&prompt), told.resume(messages)),
            None => (prompt, messages),
        };
        let conversation = ai
            .conversation()
            .system(prompt)
            // Only a picked effort. The temperature is the provider's own,
            // from the start and after every change.
            .sampling(session::sampling(effort))
            .restore(messages)
            .restore_added(added);
        // A setup that lists the tools that may run is left as it is: the
        // engine does not offer this one to the model unless it is listed.
        let conversation = match &settings_tool {
            Some(tool) => tool
                .install(conversation)
                .context("the model could not be given its settings")?,
            None => conversation,
        };
        let conversation = match remembering {
            Some(memory) => MemoryTools::new(memory.handle().clone())
                .install(conversation)
                .context("the model could not be given its memory")?,
            None => conversation,
        };
        let conversation = conversation.build().await;
        let keys = session::Keys::of(&ai);
        let told = earlier.as_ref().and_then(|earlier| earlier.note.as_deref());
        if let Some(note) = told {
            command::noted(&conversation, saving.as_ref(), Some(&keys), note).await;
        }
        let told = told.is_some();
        // The rows stand for all of the history the session finds.
        let held = conversation.history().len();
        let carried = (held > 0).then_some((rows, held));
        let (bridge, inlet, publish) = bridge::open();
        let published = publish.clone();

        let roster = Roster::of(&ai, offers);
        let known = roster.known();
        // Runs what the person sends with a `!` in front, in the folder the
        // tools work in. Where the model has no tools the person's own
        // commands still run, in the folder the app was started in.
        let options = match &folder {
            Some(folder) => ShellOptions::new().dir(folder),
            None => ShellOptions::new(),
        };
        let shell = Shell::start(&mut runtime, options).await;
        let answering = ai.default_provider_name();
        let unpriced = roster.unpriced(&known);
        // Keeps a record of each turn of a saved chat, beside the chats.
        let about = records::About {
            workspace: folder
                .clone()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_default(),
            memory: remembering.map(|memory| MemoryUse::of(memory.told())),
            keeps_tool_work: conversation.keeps_tool_rounds(),
        };
        let recording = Recording::kept(&ai, saved.as_ref(), records_limit, about).await;
        // Only the tools change files, so a chat without them has no use
        // for copies.
        let copies = match &tools {
            ToolSetup::In { .. } => Copies::kept(&ai, saved.as_ref(), copies_limit).await,
            ToolSetup::Off(_) => None,
        };
        let always = match earlier {
            Some(earlier) => {
                if let Some(copies) = &copies {
                    copies.carry_over(&earlier.from, earlier.turns).await;
                }
                earlier.always
            }
            None => Arc::default(),
        };
        let start = session::Start {
            answers: Answers {
                provider: Arc::from(answering),
                model: Arc::from(known.models.get(answering).map_or("", String::as_str)),
                effort,
            },
            roster: Some(roster.clone()),
            carried,
            saving,
            each_time: if safeguards.shell_each_time {
                Arc::from([Arc::from(trust::SHELL)])
            } else {
                Arc::default()
            },
            books,
            recording: Some(recording.clone()),
            copies: copies.clone(),
            keys: Some(keys),
            caps: Arc::clone(&caps),
            spend,
            keeper: Some(ai.config_keeper().clone()),
            changes: tools.changes(),
            proposals: settings_tool.as_ref().map(|tool| tool.proposals().clone()),
            guided: steering.guided,
            memory: remembering.cloned(),
            pictures,
            shell: Some(shell),
        };
        // What answers, and a chat that came over, are on the bridge
        // before anybody can read it: the window is built from this, and
        // the session publishes the same when it has started.
        publish.send_replace(ChatView {
            settled: start
                .carried
                .as_ref()
                .map(|(rows, _)| Arc::clone(rows))
                .unwrap_or_default(),
            live: None,
            running: None,
            queue,
            answers: start.answers.clone(),
            caps,
            spend,
            unpriced,
            remedies: Arc::default(),
            changes: start.changes,
            sent: context.clone().map(WasSent::last),
            context,
            records: None,
            goes_back: start.copies.is_some(),
            saved: start.saving.is_some(),
            back: None,
            told,
            always,
        });

        let config = ActorConfig::for_supervised_child(
            "session",
            (*workspace).clone(),
            Some(runtime.broker()),
        )
        .context("the session could not be named")?;
        let chat = conversation.clone();
        let session = workspace
            .supervise_with::<Session, _>(&runtime, config, move |session| {
                session::configure(session, &chat, &publish, &start);
            })
            .await
            .context("the session did not start")?;
        // From here on a call that can change something has someone to ask.
        if let Some(gate) = &gate {
            gate.staff(session.clone());
            if let Some(memory) = remembering {
                gate.remember(memory.clone());
            }
        }
        // And a proposal has someone to be put to.
        if let Some(asker) = asker.current() {
            asker
                .send(proposal::Staffed {
                    session: session.clone(),
                })
                .await;
        }

        // What the engine holds, for the window to list: asked of the
        // engine's own keeper, which also announces every change to it.
        let (settings, _) = watch::channel(SettingsView::default());
        // A model a person adds is only ever written to the app's own file.
        let writes = written_by_the_keeper(source.as_ref()).is_some();
        let listing = settings::Start {
            keeper: ai.config_keeper().clone(),
            answer_within: settings::ANSWER_DEADLINE,
            source,
            lists_tools,
            feed: settings.clone(),
        };
        let config = ActorConfig::for_supervised_child(
            "settings",
            (*workspace).clone(),
            Some(runtime.broker()),
        )
        .context("the settings could not be named")?;
        let listed = workspace
            .supervise_with::<settings::actor::Settings, _>(&runtime, config, move |actor| {
                settings::configure(actor, &listing);
            })
            .await
            .context("the settings did not start")?;

        // Every model the setup's providers have, for the person to pick
        // one the setup does not name.
        let (catalog, _) = watch::channel(Catalog::default());
        let looking = catalog::Start {
            registry: ai.provider_registry().clone(),
            keeper: ai.config_keeper().clone(),
            asks: roster.asks(),
            roster,
            writes,
            feed: catalog.clone(),
        };
        let config = ActorConfig::for_supervised_child(
            "catalog",
            (*workspace).clone(),
            Some(runtime.broker()),
        )
        .context("the catalog could not be named")?;
        let looked = workspace
            .supervise_with::<catalog::actor::Models, _>(&runtime, config, move |actor| {
                catalog::configure(actor, &looking);
            })
            .await
            .context("the catalog did not start")?;

        // When the person is told something is the library's to decide. The
        // caller looks at what is published anyway and says what happened.
        let attention = Attention::start(&mut runtime).await;
        let (calls, calling) = calling::open(
            attention.handle().clone(),
            published.subscribe(),
            steering.files.published(),
            calls_back,
        );
        let config = ActorConfig::for_supervised_child(
            "caller",
            (*workspace).clone(),
            Some(runtime.broker()),
        )
        .context("the caller could not be named")?;
        workspace
            .supervise_with::<Caller, _>(&runtime, config, move |caller| {
                calling::configure(caller, &calling);
            })
            .await
            .context("the caller did not start")?;

        // Tracked by the workspace, so they are part of its shutdown.
        drop(
            workspace
                .tracker()
                .spawn(carry_intents(inlet, session.clone())),
        );
        let (changes_asked, asked) = settings::actor::intents();
        drop(
            workspace
                .tracker()
                .spawn(settings::actor::carry(asked, listed.clone())),
        );
        let (models_asked, asked) = catalog::actor::intents();
        drop(
            workspace
                .tracker()
                .spawn(catalog::actor::carry(asked, looked)),
        );

        let intents = bridge.intents.clone();
        let (changes, no_tools) = match tools {
            ToolSetup::In { changes, .. } => (Some(changes), None),
            ToolSetup::Off(why) => (None, Some(why)),
        };
        Ok((
            Self {
                ai,
                conversation,
                published,
                recording,
                copies,
                settings,
                changes_asked,
                catalog,
                models_asked,
                files: steering.files,
                files_answered: steering.answered,
                intents,
                calls,
                session,
                listing: listed,
                settings_tool,
                workspace: (*workspace).clone(),
                gate,
                changes,
                no_tools,
                safeguards,
                servers,
                skills,
                missing,
                memory,
                facts,
                mentions,
                own_instructions,
                saved,
                spent,
            },
            bridge,
        ))
    }

    /// What the engine asks before a call that can change something runs.
    /// `None` when the model has no tools.
    #[must_use]
    pub fn gate(&self) -> Option<Gate> {
        self.gate.clone()
    }

    /// The tools the model has, as the engine itself reports them: the
    /// folder it confines them to and whether its sandbox is in force.
    #[must_use]
    pub fn tools(&self) -> Tools {
        match (self.ai.workspace(), self.changes, &self.no_tools) {
            (Some(folder), Some(changes), _) => Tools::On {
                folder: folder.to_owned(),
                confinement: self.ai.safeguards().confinement,
                changes,
                safeguards: self.safeguards.clone(),
                servers: Arc::clone(&self.servers),
                skills: self.skills.clone(),
                missing: self.missing.clone(),
            },
            (_, _, Some(why)) => Tools::Off(why.clone()),
            _ => Tools::Off(NoFolder::Unusable(
                "the engine confined them to no folder".to_owned(),
            )),
        }
    }

    /// The provider that answers a new chat, and the model it serves.
    #[must_use]
    pub fn answering(&self) -> (String, String) {
        let provider = self.ai.default_provider_name();
        let model = self.ai.provider_model(provider).unwrap_or_default();
        (provider.to_owned(), model.to_owned())
    }

    /// The providers this engine can answer with, as the engine itself
    /// lists them for somebody who picks one: where a chat sent to each
    /// goes, and which reasoning efforts a request to it can carry.
    #[must_use]
    pub fn listed(&self) -> Vec<ProviderInfo> {
        self.ai.providers()
    }

    /// The names of the providers this engine can answer with.
    pub fn providers(&self) -> impl Iterator<Item = String> {
        self.ai.provider_names()
    }

    /// What the engine holds, as its configuration keeper lists it, for
    /// a window to read.
    #[must_use]
    pub fn settings(&self) -> settings::Feed {
        settings::Feed::of(&self.settings)
    }

    /// Where a window says what the person does on the settings page.
    #[must_use]
    pub fn settings_intents(&self) -> settings::Intents {
        self.changes_asked.clone()
    }

    /// Every model the setup's providers have, and the way to have one
    /// more of them answer, for a window.
    #[must_use]
    pub fn catalog(&self) -> catalog::Bridge {
        catalog::Bridge {
            intents: self.models_asked.clone(),
            feed: catalog::Feed::of(&self.catalog),
        }
    }

    /// The `AGENTS.md` files there are and where each stands, for a window
    /// to read.
    #[must_use]
    pub fn instructions(&self) -> instructions::Feed {
        self.files.clone()
    }

    /// Where a window says what the person answers about a file.
    #[must_use]
    pub fn instruction_intents(&self) -> instructions::Intents {
        self.files_answered.clone()
    }

    /// What the model was told of the project's memory as this engine
    /// started, or why the chat has none.
    #[must_use]
    pub fn memory(&self) -> MemoryView {
        match &self.memory {
            Ok(memory) => MemoryView::On(memory.given()),
            Err(why) => MemoryView::Off(why.clone()),
        }
    }

    /// The person's own instructions, as the model has them.
    #[must_use]
    pub fn own_instructions(&self) -> Option<Arc<str>> {
        self.own_instructions.clone()
    }

    /// The way to the facts of the chat's project, for a person to see and
    /// change them. `None` where there is no project or no place for them.
    #[must_use]
    pub fn facts(&self) -> Option<FactsBridge> {
        self.facts.clone()
    }

    /// The way to the project's files, for the person to name one in a
    /// message with `@`. `None` where the model can read none.
    #[must_use]
    pub fn mentions(&self) -> Option<mention::Bridge> {
        self.mentions.clone()
    }

    /// The engine's configuration keeper: the actor that holds what the
    /// engine runs on and makes every change to it.
    #[must_use]
    pub fn config_keeper(&self) -> &ActorHandle {
        self.ai.config_keeper()
    }

    /// The saved chat this engine writes to, if its chat is saved.
    #[must_use]
    pub fn chat(&self) -> Option<&ChatId> {
        self.saved.as_ref().map(OpenChat::id)
    }

    /// The chat as it stands, for an engine that takes it over: the
    /// history the engine holds, and the rows and the waiting messages the
    /// session last published. The messages go in the new engine with
    /// [`Intent::GoOn`](crate::chat::Intent::GoOn).
    ///
    /// Taken between turns. A turn in flight would be cut off by the stop
    /// that follows, and what it had written so far is not in the history.
    #[must_use]
    pub fn carried(&self) -> Carried {
        let (rows, queue, context) = {
            let view = self.published.borrow();
            (
                Arc::clone(&view.settled),
                view.queue.carried(),
                view.context.clone(),
            )
        };
        Carried {
            messages: self.conversation.history(),
            added: self.conversation.added_while_it_worked(),
            rows,
            queue,
            context,
            saved: self.saved.clone(),
            earlier: None,
        }
    }

    /// The way to say whether the person is at the window, and to read how
    /// the chat stands and what they are to be told.
    #[must_use]
    pub fn calls(&self) -> calling::Bridge {
        self.calls.clone()
    }

    /// The session as its supervisor sees it: whether it runs, and which
    /// incarnation of it. It follows the session across a restart.
    #[must_use]
    pub fn session(&self) -> SupervisedChild {
        self.session.clone()
    }

    /// The settings actor as its supervisor sees it. It follows the actor
    /// across a restart.
    #[must_use]
    pub fn settings_actor(&self) -> SupervisedChild {
        self.listing.clone()
    }

    /// Whether the model is told today's date with every question.
    #[must_use]
    pub fn tells_the_date(&self) -> bool {
        self.ai.default_date_in_prompt()
    }

    /// Whether a spend cap is in force for every request this engine sends.
    #[must_use]
    pub fn enforces_spend_cap(&self) -> bool {
        self.ai.is_budget_enforced()
    }

    /// Stops the actors and the engine, in that order, and waits for them.
    ///
    /// # Errors
    ///
    /// Fails if something did not stop in time.
    pub async fn shutdown(self) -> anyhow::Result<()> {
        // Each carrier waits on a queue of the window's. Closing the queue
        // ends it, so the workspace that tracks it can stop.
        self.intents.close();
        self.changes_asked.close();
        self.models_asked.close();
        self.files_answered.close();
        if let Some(facts) = &self.facts {
            facts.intents.close();
        }
        if let Some(mentions) = &self.mentions {
            mentions.intents.close();
        }
        // The app's own actors stop while the engine still answers. The
        // session hangs up its turn and waits for the task that ran it,
        // which settles the history and hands the turn to the saved chats
        // as after any stop. Stopped side by side with the engine, the
        // turn could end with whatever error a provider that is going
        // away gave it, and be saved as a failure.
        if let Err(error) = self.workspace.stop().await {
            tracing::warn!(%error, "the app's own actors did not stop cleanly");
        }
        // The last turn is over, so its record can be finished. The chat is
        // let go of here: from now on it can be deleted, records and all.
        self.recording.let_go().await;
        if let Some(copies) = self.copies {
            copies.let_go().await;
        }
        if let Some(tool) = &self.settings_tool {
            tool.stop().await;
        }
        // No turn runs any more, so nothing asks it anything.
        if let Ok(memory) = &self.memory {
            memory.close().await;
        }
        let Some(keeper) = self.spent else {
            return self
                .ai
                .shutdown()
                .await
                .context("the engine did not stop cleanly");
        };
        // The session has stopped: no turn runs any more, and no new
        // request is sent. A request the person stopped is closed by its
        // provider a moment after the turn is, and the provider says what
        // it used as it closes it. The engine waits until none is open and
        // reads its count then, so the count has every request in it, once.
        // The count is read before the stop and stands however the stop
        // itself goes.
        let last = self.ai.shutdown_with_usage(SETTLE_DEADLINE).await;
        if !last.settled {
            tracing::warn!(
                ?SETTLE_DEADLINE,
                "a request was still open, so what it used may not be counted on"
            );
        }
        match last.usage {
            Some(usage) => keeper.used(spent::own(&usage)).await,
            None => tracing::warn!("the engine did not say what it used, so it is not counted on"),
        }
        last.stopped.context("the engine did not stop cleanly")
    }
}

/// A running engine with its window's end of the bridge.
#[derive(Debug)]
pub struct Opened {
    /// Everything behind the window.
    pub engine: Engine,
    /// The window's connection to it.
    pub bridge: Bridge,
    /// What answers, for showing.
    pub using: Using,
    /// The tools it has, for showing.
    pub tools: Tools,
    /// What it can answer with, for the picker.
    pub running: Running,
    /// The model that was picked and that the engine did not start with,
    /// because the setup does not name it and is not the app's to write.
    /// It is there once it is asked for again.
    pub joins_again: Option<catalog::Wanted>,
}

/// Starts the engine on the scripted model.
///
/// # Errors
///
/// Returns the [`Problem`] to show when the engine or one of the actors
/// cannot start.
pub async fn open_scripted(
    pace: Pace,
    folder: Folder,
    carried: Option<Carried>,
) -> Result<Opened, Problem> {
    let launch = Launch {
        carried,
        ..Launch::new(Model::Scripted(pace), ToolSetup::in_folder(folder))
    };
    let (engine, bridge) = Engine::launch(launch)
        .await
        .map_err(|error| Problem::Engine {
            reason: format!("{error:#}"),
        })?;
    let tools = engine.tools();
    let running = Running {
        offers: models::as_running(vec![models::scripted()], &engine.listed()),
        providers: engine.providers().collect(),
        capped_in: None,
        ledger: None,
        signs_in: false,
        file: None,
        unread: None,
    };
    Ok(Opened {
        engine,
        bridge,
        using: Using {
            model: scripted::MODEL.to_owned(),
            via: Via::Script,
        },
        tools,
        running,
        joins_again: None,
    })
}

/// Starts the engine on the model of a setup.
///
/// # Errors
///
/// Returns the [`Problem`] to show when the engine does not accept the setup.
pub async fn open(setup: Setup, folder: Folder) -> Result<Opened, Problem> {
    open_signed(Some(setup), &Remembered::default(), None, folder, None).await
}

/// Starts the engine with every model the person can use, answering with
/// the one they picked: a provider of the setup, or one of the models of
/// their ChatGPT plan.
///
/// The setup still gives the rules when the plan answers: its spend cap,
/// its sandbox and what it says about tools. With no setup at all the plan
/// answers under the app's own defaults. Every provider that uses the
/// sign-in gets its client from `account`.
///
/// The models of the plan are ready in the engine when somebody is signed
/// in with a plan and they were listed by the time it starts. One that was
/// not takes a new engine, which `carried` lets the chat go on behind.
///
/// # Errors
///
/// Returns the [`Problem`] to show: nobody is signed in for the model that
/// answers, the sign-in cannot be used, or the engine does not accept what
/// it was given.
pub async fn open_signed(
    setup: Option<Setup>,
    picked: &Remembered,
    account: Option<&Plan>,
    folder: Folder,
    carried: Option<Carried>,
) -> Result<Opened, Problem> {
    let background = Background::default();
    open_counting(setup, picked, account, folder, carried, None, background).await
}

/// [`open_signed`], for an engine whose caps go on from where the engines
/// before it in this run left them, `spent` keeping the count between
/// them, and whose model is given what the setup lets it have of the
/// `background`.
///
/// # Errors
///
/// As [`open_signed`].
pub async fn open_counting(
    setup: Option<Setup>,
    picked: &Remembered,
    account: Option<&Plan>,
    folder: Folder,
    carried: Option<Carried>,
    spent: Option<Keeper>,
    background: Background,
) -> Result<Opened, Problem> {
    let Background {
        instructions,
        memory,
    } = background;
    // Closed to the file tools also where the setup wants no such files.
    let answers = instructions.kept_in().map(Path::to_path_buf);
    let instructions = instructions.allowed_by(setup.as_ref().is_none_or(|setup| setup.agents_md));
    let memory = memory.allowed_by(setup.as_ref().is_none_or(|setup| setup.memory));
    let own_instructions = setup
        .as_ref()
        .and_then(|setup| setup.own_instructions.clone());
    let (config, source, changes, unread) = match setup {
        Some(setup) => (
            setup.config,
            Some(setup.source),
            setup.changes,
            setup.unread,
        ),
        None => (ActonAIConfig::default(), None, Changes::Ask, None),
    };
    // The sign-in this run uses is kept from the tools too, wherever it is.
    let closed = Closed {
        sign_ins: account
            .and_then(Plan::credentials)
            .map(Path::to_path_buf)
            .into_iter()
            .collect(),
        own: answers.into_iter().collect(),
    };
    // Decided here as the engine's start decides it, because a model of
    // the plan that has no tools is given an empty folder of its own.
    let everywhere = closed_here().and(closed.clone());
    let tools = ToolSetup::of(folder, changes, Sandbox::AsSetUp)
        .kept_from(&everywhere, trust::lists_tools(&config));
    let answering = setup::answering(&config, &picked.choice);
    let joins_again = source
        .as_ref()
        .and_then(|source| setup::joins_again(source.origin, &config, &picked.choice))
        .map(catalog::Wanted::from);
    let file = source.as_ref().map(|source| source.file.clone());
    let offers = models::of_setup(&config);
    let capped_in = file.clone().filter(|_| setup::plan_kept_out(&config));
    let ledger = setup::ledger(&config).map(Path::to_path_buf);

    // The model on the plan that answers, when the plan is what answers.
    let wanted: Vec<String> = picked
        .choice
        .plan()
        .map(str::to_owned)
        .into_iter()
        .collect();
    let signed = setup::signed_providers(&config, &wanted);
    let on_plan = signed
        .iter()
        .find(|(name, _)| answering.as_deref() == Some(name.as_str()))
        .map(|(_, model)| model.clone());
    let needs_sign_in = !signed.is_empty();
    let refused = |reason: String| Problem::Plan {
        model: on_plan
            .clone()
            .or_else(|| signed.first().map(|(_, first)| first.clone()))
            .unwrap_or_default(),
        reason,
        capped_in: None,
    };
    let granted = match account {
        Some(account) => match account.service().await {
            Ok(granted) => Some((account, granted)),
            Err(reason) if needs_sign_in => return Err(refused(reason)),
            // Nothing here needs the sign-in, so the setup's models
            // answer without it.
            Err(_) => None,
        },
        None if needs_sign_in => {
            return Err(refused("this run was started without the sign-in".into()));
        }
        None => None,
    };
    if let Some(model) = on_plan.clone()
        && !granted.as_ref().is_some_and(|(_, granted)| granted.on_plan)
    {
        return Err(Problem::SignIn { model });
    }
    let model = match granted {
        None => Model::Configured(Box::new(config)),
        Some((account, granted)) => {
            // The plan's models are ready where the engine takes them: a
            // spend cap that has no price for them keeps them out, and
            // only the one that was picked is tried, so that the engine
            // says why it will not start.
            let listed = granted
                .models
                .iter()
                .filter(|_| granted.on_plan && capped_in.is_none())
                .map(|model| model.slug.to_string());
            let mut plan = wanted;
            for model in listed {
                if !plan.contains(&model) {
                    plan.push(model);
                }
            }
            Model::Signed(Box::new(Signed {
                config,
                service: granted.service,
                plan,
                apart: apart_for(&tools, account).await,
            }))
        }
    };
    let launch = Launch {
        model,
        tools,
        answer_with: answering,
        effort: picked.effort,
        carried,
        closed,
        source,
        spent,
        instructions,
        memory,
        own_instructions,
    };
    let (engine, bridge) = Engine::launch(launch).await.map_err(|error| {
        let reason = format!("{error:#}");
        match (&on_plan, &file) {
            (Some(model), _) => Problem::Plan {
                model: model.clone(),
                reason,
                capped_in: capped_in.clone(),
            },
            (None, Some(file)) => Problem::Unusable {
                file: file.clone(),
                reason,
            },
            (None, None) => Problem::Engine { reason },
        }
    })?;
    let (name, model) = engine.answering();
    let tools = engine.tools();
    // The engine that runs has the last word on its own providers.
    let offers = models::as_running(offers, &engine.listed());
    let providers: BTreeSet<String> = engine.providers().collect();
    let running = Running {
        offers,
        providers,
        capped_in,
        ledger,
        signs_in: account.is_some(),
        file: file.clone(),
        unread: unread.clone(),
    };
    let via = match (on_plan, file) {
        (None, Some(file)) => Via::Provider { name, file, unread },
        // No file names the model, so the sign-in is where it is from.
        _ => Via::Plan,
    };
    Ok(Opened {
        engine,
        bridge,
        using: Using { model, via },
        tools,
        running,
        joins_again,
    })
}

/// The folders on this machine that no engine's tools get into: every one
/// a ChatGPT sign-in can be kept in, and those of the app's own files.
fn closed_here() -> Closed {
    Closed {
        sign_ins: acton_ai::safe_defaults::sign_in_folders(),
        own: crate::library::place::folders_here(),
    }
}

/// The empty folder to name to an engine that has no tools, made if it is
/// not there yet. `None` when the model has tools, which have a folder.
async fn apart_for(tools: &ToolSetup, account: &Plan) -> Option<PathBuf> {
    if !matches!(tools, ToolSetup::Off(_)) {
        return None;
    }
    let apart = account.apart()?.to_owned();
    let made = {
        let apart = apart.clone();
        tokio::task::spawn_blocking(move || std::fs::create_dir_all(apart)).await
    };
    match made {
        Ok(Ok(())) => Some(apart),
        Ok(Err(error)) => {
            tracing::warn!(%error, "the app's empty folder could not be made");
            None
        }
        Err(_) => None,
    }
}

/// What a model is given besides the chat, before the setup has its say.
/// By default it is given nothing.
#[derive(Clone, Debug, Default)]
pub struct Background {
    /// Whether it is given `AGENTS.md` files.
    pub instructions: Wanted,
    /// Whether its chats have project memory, and which facts they use.
    pub memory: memory::Wanted,
}

/// Which model to start the engine on.
#[derive(Clone, Debug)]
pub enum Source {
    /// The model built into the app.
    Script(Pace),
    /// The first setup file of these that exists.
    Files(Vec<Candidate>),
    /// What the person picked in the window: a provider of the first
    /// setup file that exists, or one of the models of their ChatGPT plan.
    Picked {
        /// The setup files the app knows of.
        files: Vec<Candidate>,
        /// What they picked.
        answer_with: Choice,
        /// How much they picked for it to reason.
        effort: Effort,
        /// Where the engine gets its client for the plan.
        account: Plan,
        /// What the model is given besides the chat.
        background: Box<Background>,
    },
}

impl Source {
    /// The same source, answering with something else. The scripted model
    /// and a run without the sign-in have nothing to pick from.
    #[must_use]
    pub fn answering_with(self, answer_with: Choice) -> Self {
        match self {
            Self::Picked {
                files,
                effort,
                account,
                background,
                ..
            } => Self::Picked {
                files,
                answer_with,
                effort,
                account,
                background,
            },
            other => other,
        }
    }

    /// The same source, asking for another effort.
    #[must_use]
    pub fn reasoning(self, effort: Effort) -> Self {
        match self {
            Self::Picked {
                files,
                answer_with,
                account,
                background,
                ..
            } => Self::Picked {
                files,
                answer_with,
                effort,
                account,
                background,
            },
            other => other,
        }
    }

    /// What the person picked to answer with, where there is a choice.
    #[must_use]
    pub const fn answer_with(&self) -> Option<&Choice> {
        match self {
            Self::Picked { answer_with, .. } => Some(answer_with),
            Self::Script(_) | Self::Files(_) => None,
        }
    }
}

/// The folder the tools of this run work in: the one named, or the one the
/// app was started in unless that is the home folder or the root.
pub fn folder_here(named: Option<&Path>) -> Folder {
    trust::folder(
        named,
        std::env::current_dir().ok().as_deref(),
        WorkFolder::of,
    )
}

/// What a window opens with: an engine on its way, or the reason there is
/// none.
pub enum Opening {
    /// No model can be started, and why. Nothing is running.
    Refused(Problem),
    /// The engine is starting on the workers.
    Starting(Starting),
}

/// What an engine starts from, for saying so while it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartsFrom {
    /// The model built into the app.
    Script,
    /// A setup file.
    File(PathBuf),
    /// A model of the person's ChatGPT plan.
    Plan(String),
}

/// An engine that is starting.
pub struct Starting {
    /// What it starts from.
    pub source: StartsFrom,
    /// The engine, when it has started.
    pub engine: Pending,
    /// The workers it runs on.
    pub workers: tokio::runtime::Handle,
}

/// An engine on its way.
pub struct Pending(tokio::task::JoinHandle<Result<Opened, Problem>>);

impl Pending {
    /// Waits for the engine.
    ///
    /// # Errors
    ///
    /// Returns the [`Problem`] to show when the engine did not start.
    pub async fn opened(self) -> Result<Opened, Problem> {
        self.0.await.unwrap_or_else(|error| {
            Err(Problem::Engine {
                reason: format!("it stopped while starting: {error}"),
            })
        })
    }
}

/// Starts the engine on the workers and returns at once.
///
/// Reading the setup is quick, so it happens here and a missing or refused
/// file is known before any window opens. Starting the engine can take a
/// minute when a server loads its model first, so nothing waits for it: the
/// window opens with [`Opening::Starting`] and says what it is waiting for.
///
/// With a `shelf` the engine's chat is a new saved chat: each of its turns
/// is saved when it ends. With `spent` its caps start from what the
/// engines before it in this run used, and what it uses is added to that
/// when it stops.
#[must_use]
pub fn begin(
    source: Source,
    folder: Folder,
    workers: &tokio::runtime::Handle,
    shelf: Option<&Shelf>,
    spent: Option<&Keeper>,
) -> Opening {
    begin_carrying(source, folder, workers, None, shelf, spent)
}

/// [`begin`], for an engine that goes on with a chat whose own engine has
/// already stopped. A chat that is saved stays the saved chat it is.
#[must_use]
pub fn begin_carrying(
    source: Source,
    folder: Folder,
    workers: &tokio::runtime::Handle,
    carried: Option<Carried>,
    shelf: Option<&Shelf>,
    spent: Option<&Keeper>,
) -> Opening {
    let kept_with = chat_folder(&folder);
    let first = on_shelf(std::future::ready(carried), shelf.cloned(), kept_with);
    start(source, folder, workers, first, spent.cloned())
}

/// The folder that is kept with a chat started now: the one its tools
/// work in, written the way the app resolved it, so the same folder is
/// always the same text. `None` when the model has no tools' folder.
#[must_use]
pub fn chat_folder(folder: &Folder) -> Option<Arc<str>> {
    folder
        .as_ref()
        .ok()
        .map(|folder| Arc::from(folder.to_string_lossy().as_ref()))
}

/// Gives the chat an engine starts with a place among the saved chats,
/// unless it has one: a new chat in `folder`, which the store hears of
/// when its first turn ends. With no shelf the chat is left as it is.
async fn on_shelf(
    first: impl Future<Output = Option<Carried>> + Send,
    shelf: Option<Shelf>,
    folder: Option<Arc<str>>,
) -> Option<Carried> {
    let carried = first.await;
    let Some(shelf) = shelf else {
        return carried;
    };
    let mut carried = carried.unwrap_or_default();
    if carried.saved.is_none() {
        carried.saved = Some(shelf.new_chat(folder).await);
    }
    Some(carried)
}

/// Stops an engine and starts another in its place, with its tools in
/// `folder`. The conversation of the first one ends with it.
///
/// This is how the person gives the model tools after the app was started
/// where it gets none: the folder is fixed when an engine starts, so a new
/// folder is a new engine. With a `shelf` the new engine's chat is a new
/// saved chat.
#[must_use]
pub fn reopen(
    previous: Shutdown,
    source: Source,
    folder: Folder,
    shelf: Option<&Shelf>,
) -> Opening {
    let workers = previous.workers.clone();
    let spent = previous.engine.spent.clone();
    // The stop is under way from here on, whatever becomes of the start.
    let stopped = previous.begin();
    let first = async move {
        stopped.await;
        None
    };
    let first = on_shelf(first, shelf.cloned(), chat_folder(&folder));
    start(source, folder, &workers, first, spent)
}

/// Stops an engine and starts another in its place that goes on with the
/// same chat.
///
/// This is how a model takes over that the engine was not started with:
/// one of the plan's models after a sign-in, for example. `carried` is the
/// chat as [`Shutdown::carried`] gave it, taken between turns.
#[must_use]
pub fn reopen_carrying(
    previous: Shutdown,
    source: Source,
    folder: Folder,
    carried: Carried,
) -> Opening {
    let workers = previous.workers.clone();
    let spent = previous.engine.spent.clone();
    let stopped = previous.begin();
    let first = async move {
        stopped.await;
        Some(carried)
    };
    start(source, folder, &workers, first, spent)
}

/// What came of taking a chat back to an earlier message, once the engine
/// it had has stopped.
#[derive(Clone, Debug)]
pub struct WentBack {
    /// The chat the next engine goes on with: the shorter one, the one it
    /// was where it did not go back, and a new one where nobody can say
    /// whether it did.
    pub chat: Carried,
    /// Whether the chat went back, and why not.
    pub went: Result<(), NotBack>,
}

/// Stops an engine, takes its chat back to before the message `leaving`
/// names, and starts another engine that goes on from there.
///
/// The engine is stopped first, so that all of the chat is saved and
/// nothing is added to it meanwhile. The other half of what is returned
/// says what the new engine goes on with, before that one starts: a front
/// end needs it when the engine does not start, for the chat it had is not
/// the one to go on with any more.
#[must_use]
pub fn reopen_earlier(
    previous: Shutdown,
    source: Source,
    folder: Folder,
    leaving: Leaving,
) -> (Opening, oneshot::Receiver<WentBack>) {
    let workers = previous.workers.clone();
    let spent = previous.engine.spent.clone();
    let carried = previous.carried();
    let always = Arc::clone(&previous.engine.published.borrow().always);
    let stopped = previous.begin();
    let (says, said) = oneshot::channel();
    let first = async move {
        stopped.await;
        let went = match taken_back(&carried, leaving, always).await {
            Ok(chat) => WentBack { chat, went: Ok(()) },
            Err(why) => {
                tracing::warn!(%why, "a chat was to go back to an earlier message");
                WentBack {
                    chat: left_with(carried, &why).await,
                    went: Err(why),
                }
            }
        };
        let chat = went.chat.clone();
        // A front end that is gone has no use for it.
        drop(says.send(went));
        Some(chat)
    };
    (start(source, folder, &workers, first, spent), said)
}

/// What there is to go on with when a chat did not go back. Where nobody
/// knows what is saved under its name, that is a new chat, with what the
/// person sent that still waits. The chat itself is let go, so that it can
/// be opened again as it is saved.
async fn left_with(chat: Carried, why: &NotBack) -> Carried {
    match (why, &chat.saved) {
        (NotBack::NotKnown(_), Some(saved)) => Carried {
            saved: Some(saved.another().await),
            queue: chat.queue.held(),
            ..Carried::default()
        },
        _ => chat,
    }
}

/// The chat as it goes on from before a message. What the person sent that
/// still waits goes along, and goes when they say so: it was written for
/// the chat as it was.
async fn taken_back(
    chat: &Carried,
    leaving: Leaving,
    always: Arc<BTreeSet<Arc<str>>>,
) -> Result<Carried, NotBack> {
    let saved = chat
        .saved
        .as_ref()
        .ok_or_else(|| "this chat is not saved".to_owned())?;
    let from = saved.conversation().clone();
    let message = Arc::clone(&leaving.message);
    let shorter = saved
        .go_back(message, |said, notes| {
            leaving.place(&noted::places(said, notes))
        })
        .await?;
    let earlier = Earlier {
        from,
        turns: shorter
            .notes
            .iter()
            .map(|kept| kept.turn_id.clone())
            .collect(),
        note: leaving.note.clone(),
        always,
    };
    Ok(Carried {
        queue: chat.queue.clone().held(),
        earlier: Some(earlier),
        ..Carried::from(shorter)
    })
}

/// Starts the engine on the workers once `first` has ended, with the chat
/// `first` hands over, if it hands one over.
///
/// `first` ends when the engine before this one has stopped, which is
/// after it has told `spent` what it used. So the new engine asks `spent`
/// only then, and its caps start from a count that has the old engine's
/// last turn in it, once.
fn start(
    source: Source,
    folder: Folder,
    workers: &tokio::runtime::Handle,
    first: impl Future<Output = Option<Carried>> + Send + 'static,
    spent: Option<Keeper>,
) -> Opening {
    let (files, picked, account, background) = match source {
        Source::Script(pace) => {
            let engine =
                workers.spawn(async move { open_scripted(pace, folder, first.await).await });
            return Opening::Starting(Starting {
                source: StartsFrom::Script,
                engine: Pending(engine),
                workers: workers.clone(),
            });
        }
        Source::Files(files) => (files, Remembered::default(), None, Box::default()),
        Source::Picked {
            files,
            answer_with,
            effort,
            account,
            background,
        } => (
            files,
            Remembered {
                choice: answer_with,
                effort,
            },
            Some(account),
            background,
        ),
    };
    let (setup, source) = match (setup::read(&files), picked.choice.plan()) {
        (Ok(setup), Some(model)) => (Some(setup), StartsFrom::Plan(model.to_owned())),
        (Ok(setup), None) => {
            let from = StartsFrom::File(setup.source.file.clone());
            (Some(setup), from)
        }
        // The plan needs no file: it answers under the app's own defaults.
        (Err(Problem::NoFile { .. }), Some(model)) => (None, StartsFrom::Plan(model.to_owned())),
        (Err(problem), _) => return Opening::Refused(problem),
    };
    let engine = workers.spawn(async move {
        let carried = first.await;
        let account = account.as_ref();
        open_counting(setup, &picked, account, folder, carried, spent, *background).await
    });
    Opening::Starting(Starting {
        source,
        engine: Pending(engine),
        workers: workers.clone(),
    })
}

/// How long the actors get to stop before the app quits without them.
const STOP_DEADLINE: Duration = Duration::from_secs(3);

/// How long an engine that stops waits for its open requests to end
/// before it reads its count. A provider closes a stopped request at once,
/// so this passes only when something is wrong, and the rest of the stop
/// still has its time.
pub const SETTLE_DEADLINE: Duration = Duration::from_secs(1);

/// Stops the engine on behalf of the window.
///
/// The window lives on the main thread and the engine on its own workers.
/// This starts the stop where the engine runs and hands back something the
/// window can wait on without blocking.
#[derive(Debug)]
pub struct Shutdown {
    engine: Engine,
    workers: tokio::runtime::Handle,
}

impl Shutdown {
    /// Pairs the engine with the workers it runs on.
    #[must_use]
    pub const fn new(engine: Engine, workers: tokio::runtime::Handle) -> Self {
        Self { engine, workers }
    }

    /// The chat as it stands, for an engine that takes it over. See
    /// [`Engine::carried`].
    #[must_use]
    pub fn carried(&self) -> Carried {
        self.engine.carried()
    }

    /// Starts stopping the engine. The returned future ends when the actors
    /// have stopped, or after a few seconds if they have not.
    pub fn begin(self) -> impl Future<Output = ()> + Send + 'static {
        let Self { engine, workers } = self;
        let stopping = workers
            .spawn(async move { tokio::time::timeout(STOP_DEADLINE, engine.shutdown()).await });
        async move {
            match stopping.await {
                Ok(Ok(Ok(()))) => tracing::debug!("the actors stopped"),
                Ok(Ok(Err(error))) => tracing::warn!(%error, "the engine did not stop cleanly"),
                Ok(Err(_)) => tracing::warn!(?STOP_DEADLINE, "the engine was still stopping"),
                Err(error) => tracing::warn!(%error, "stopping the engine was interrupted"),
            }
        }
    }
}

/// Carries what the person did from the window to the session, in order.
///
/// It follows the session across a restart, because a handle names only one
/// incarnation of an actor.
async fn carry_intents(mut inlet: Inlet, session: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match session.current() {
            Some(session) => session.send(intent).await,
            None => tracing::warn!(?intent, "no session is running to take this"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{self, Place, Unsaved};

    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_nobody_knows_the_state_of_is_let_go() {
        let (library, closing) = library::begin(
            Place::Memory(Unsaved::Scripted),
            &tokio::runtime::Handle::current(),
        );
        let chat = library.shelf.new_chat(Some("/work".into())).await;
        let id = chat.id().clone();
        let carried = Carried {
            messages: vec![Message::user("one")],
            saved: Some(chat),
            ..Carried::default()
        };

        // One that is as it was goes on.
        let same = left_with(carried.clone(), &NotBack::AsItWas("no room".into())).await;
        assert_eq!(same.messages.len(), 1);
        assert_eq!(same.saved.as_ref().map(OpenChat::id), Some(&id));

        let other = left_with(carried, &NotBack::NotKnown("no answer".into())).await;
        assert!(other.is_empty());
        let saved = other.saved.expect("a new chat that is saved");
        assert_ne!(*saved.id(), id);
        assert_eq!(saved.folder(), Some("/work"));
        drop((same, saved));
        closing.close().await;
    }

    #[test]
    fn the_persons_instructions_stand_first_and_leave_the_rest_true() {
        let tools = ToolSetup::Off(NoFolder::Home);
        let usual = system_prompt(None, &tools, Some("Skills."));
        assert!(usual.starts_with(ROLE), "{usual}");

        let own = system_prompt(Some("Answer in French."), &tools, Some("Skills."));
        assert!(own.starts_with("Answer in French.\n\n"), "{own}");
        assert!(!own.contains(ROLE), "{own}");
        for told in [&usual, &own] {
            assert!(told.contains(SHOWN_AS), "{told}");
            assert!(told.ends_with("Skills."), "{told}");
        }
    }

    #[test]
    fn the_model_can_say_where_the_person_changes_a_setting() {
        for picked in [
            &["default_provider"][..],
            &["providers", "local", "model"],
            &["providers", "local", "reasoning_effort"],
            &["providers", "local", "models", "big", "reasoning_effort"],
        ] {
            assert!(
                where_to_change(picked).contains("under the message box"),
                "{picked:?}"
            );
        }
        for listed in [&["cli", "approval"][..], &["sandbox", "enabled"], &[]] {
            assert!(
                where_to_change(listed).contains("Settings page"),
                "{listed:?}"
            );
        }
    }

    #[test]
    fn the_same_folder_is_kept_as_the_same_text() -> std::io::Result<()> {
        let work = tempfile::tempdir()?;
        let folder = trust::folder(Some(work.path()), None, WorkFolder::of);
        let kept = chat_folder(&folder).expect("the folder is usable");
        // Another way to spell the folder names the same one.
        let again = trust::folder(Some(&work.path().join(".")), None, WorkFolder::of);
        assert_eq!(chat_folder(&again), Some(kept));
        // A model with no tools' folder has no folder to keep.
        assert_eq!(chat_folder(&Err(NoFolder::Home)), None);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_an_engine_starts_keeps_the_tools_folder() {
        let workers = tokio::runtime::Handle::current();
        let (library, closing) = library::begin(Place::Memory(Unsaved::Scripted), &workers);
        let folder: Option<Arc<str>> = Some(Arc::from("/home/dana/project"));

        // A new chat gets the folder.
        let started = on_shelf(
            std::future::ready(None),
            Some(library.shelf.clone()),
            folder.clone(),
        )
        .await
        .and_then(|carried| carried.saved)
        .expect("the engine's chat is a saved chat");
        assert_eq!(started.folder(), folder.as_deref());

        // A chat that is carried over stays the chat it is, with the
        // folder it was started in, whatever folder this engine has.
        let carried = Carried {
            saved: Some(started.clone()),
            ..Carried::default()
        };
        let gone_on = on_shelf(
            std::future::ready(Some(carried)),
            Some(library.shelf.clone()),
            Some(Arc::from("/home/dana/elsewhere")),
        )
        .await
        .and_then(|carried| carried.saved)
        .expect("the chat is still a saved chat");
        assert_eq!(gone_on.id(), started.id());
        assert_eq!(gone_on.folder(), folder.as_deref());

        // With no shelf nothing is saved.
        assert!(
            on_shelf(std::future::ready(None), None, folder)
                .await
                .is_none()
        );
        drop((started, gone_on));
        closing.close().await;
    }
}
