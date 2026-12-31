//! Engines of several folders, side by side, with what they share.
//!
//! Real engines on a model server of the test's own, launched the way the
//! app launches one, each beside the same [`Home`]. What the person set up
//! for all of their work has to be there once: what one folder uses counts
//! in the other, and a setting that is changed in one holds in both.
//!
//! The sandbox is off, because it runs each call in a copy of the program
//! that started it, and a test program cannot be one.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::attention::Standing as WorkStanding;
use acton_ai::messages::Usage;
use acton_ai::session::note::TokenCap;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Ending, Intent as ChatIntent};
use acton_ai_desktop::engine::{Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::home::{Home, Shared};
use acton_ai_desktop::open_chats::{Chat, OpenNow, Seen, Stands};
use acton_ai_desktop::settings::{
    self, APPROVAL, Came, Entry, ForEyes, Keep, Listing, SettingsView, Standing,
};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::spent::{self, Keeper, Spent};
use acton_ai_desktop::trust::{Changes, NoFolder, Sandbox};
use acton_ai_testkit::{MockServer, Round, tool_results};
use anyhow::Context as _;
use serde_json::json;

/// How long a test waits for the actors before it fails.
const PATIENCE: Duration = Duration::from_secs(60);

/// What the server reports for each round: thirty tokens in and ten out.
const EACH: u64 = 40;

fn hello() -> Round {
    Round::text("Hi.").with_usage(30, 10)
}

/// What a person set up once: a model, and a cap of `cap` tokens on it.
struct Rig {
    model: MockServer,
    config: tempfile::TempDir,
}

impl Rig {
    async fn start(rounds: Vec<Round>, cap: u64, rest: &str) -> anyhow::Result<Self> {
        let model = MockServer::start_looping(rounds).await;
        let config = tempfile::tempdir()?;
        std::fs::write(
            config.path().join("config.toml"),
            format!(
                "default_provider = \"local\"\n\n{}\n[budget]\nallow_unpriced = true\n\n\
                 [budget.provider_tokens]\nlocal = {cap}\n\n[sandbox]\nenabled = false\n\n{rest}",
                model.provider_toml("local", "a-local-model"),
            ),
        )?;
        Ok(Self { model, config })
    }

    /// A launch on the setup file as it is now, with these tools. Its count
    /// is `spent`'s.
    fn launch(&self, tools: ToolSetup, spent: &Keeper) -> anyhow::Result<Launch> {
        let setup = setup::read(&[Candidate {
            origin: Origin::Own,
            file: self.config.path().join("config.toml"),
        }])
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
        Ok(Launch {
            source: Some(setup.source),
            spent: Some(spent.clone()),
            ..Launch::new(Model::Configured(Box::new(setup.config)), tools)
        })
    }

    /// What the model was last told about its calls.
    fn last_results(&self) -> Vec<String> {
        self.model.requests().last().map_or_else(Vec::new, |last| {
            tool_results(last).into_iter().map(str::to_owned).collect()
        })
    }
}

fn without_tools() -> ToolSetup {
    ToolSetup::Off(NoFolder::Home)
}

/// A folder of the person's, with an engine of its own beside `home`.
struct Folder {
    here: PathBuf,
    engine: Engine,
    bridge: Bridge,
    settings: settings::Feed,
    turns: usize,
    _folder: tempfile::TempDir,
}

impl Folder {
    /// Opens one that starts with this rule about changes.
    async fn open(
        rig: &Rig,
        home: &Shared,
        spent: &Keeper,
        changes: Changes,
    ) -> anyhow::Result<Self> {
        let folder = tempfile::tempdir()?;
        let here = folder.path().canonicalize()?;
        let tools = ToolSetup::of(Ok(here.clone()), changes, Sandbox::AsSetUp);
        let launch = Launch {
            home: Some(home.clone()),
            ..rig.launch(tools, spent)?
        };
        let (engine, bridge) = Engine::launch(launch).await?;
        let mut opened = Self {
            here,
            settings: engine.settings(),
            engine,
            bridge,
            turns: 0,
            _folder: folder,
        };
        opened
            .lists("the settings", |view| view.listing == Listing::Listed)
            .await?;
        Ok(opened)
    }

    /// Asks once and waits for the turn to end, whichever way.
    async fn ask(&mut self) -> anyhow::Result<ChatView> {
        self.bridge.intents.send(ChatIntent::Submit {
            text: "Hello?".to_owned(),
        });
        self.turns += 1;
        let rows = self.turns * 2;
        self.shows("the end of the turn", |view| {
            view.live.is_none() && view.settled.len() == rows
        })
        .await
    }

    /// Waits until the chat looks the way `seen` says.
    async fn shows(
        &mut self,
        what: &str,
        seen: impl Fn(&ChatView) -> bool,
    ) -> anyhow::Result<ChatView> {
        let feed = &mut self.bridge.feed;
        let waiting = async {
            loop {
                let view = feed.latest();
                if seen(&view) {
                    return Ok(view);
                }
                anyhow::ensure!(feed.changed().await, "the chat closed before {what}");
            }
        };
        tokio::time::timeout(PATIENCE, waiting)
            .await
            .with_context(|| format!("the chat never showed {what}"))?
    }

    /// Waits until the settings page looks the way `seen` says.
    async fn lists(
        &mut self,
        what: &str,
        seen: impl Fn(&SettingsView) -> bool,
    ) -> anyhow::Result<SettingsView> {
        let feed = &mut self.settings;
        let waiting = async {
            loop {
                let view = feed.latest();
                if seen(&view) {
                    return Ok(view);
                }
                anyhow::ensure!(feed.changed().await, "the settings closed before {what}");
            }
        };
        tokio::time::timeout(PATIENCE, waiting)
            .await
            .with_context(|| format!("the settings never showed {what}"))?
    }

    /// Waits until the chat and the settings page both say this rule, and
    /// returns the page's line.
    async fn goes_by(&mut self, changes: Changes) -> anyhow::Result<Entry> {
        self.shows("the rule", |view| view.changes == Some(changes))
            .await?;
        let view = self
            .lists("the rule", |view| {
                rule(view).is_some_and(|rule| *rule.shown == *changes.label())
            })
            .await?;
        rule(&view).cloned().context("the rule is listed")
    }

    /// The person picks `word` for the rule about changes, for now.
    fn choose(&self, word: &str) {
        self.engine
            .settings_intents()
            .send(settings::Intent::Change {
                key: Arc::from(APPROVAL),
                written: Arc::from(word),
                keep: Keep::ThisRun,
            });
    }
}

fn rule(view: &SettingsView) -> Option<&Entry> {
    view.entries.iter().find(|entry| &*entry.key == APPROVAL)
}

/// Where the setup's one provider stands in what the window was last told.
fn standing(view: &ChatView) -> Option<TokenCap> {
    view.caps.get("local").copied()
}

/// A cap is on all of the person's work. What was used before the folders
/// were opened is in it, and what each of them uses is, and the run has
/// each request once when all of them are closed.
#[tokio::test(flavor = "multi_thread")]
async fn what_one_folder_uses_counts_in_the_other() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], 100, "").await?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
    let stands = |used| Some(TokenCap::exact(used, 100));
    // A run that used something already, with an engine of its own.
    let (engine, bridge) = Engine::launch(rig.launch(without_tools(), &keeper)?).await?;
    let before = tempfile::tempdir()?;
    let mut alone = Folder {
        here: before.path().to_owned(),
        settings: engine.settings(),
        engine,
        bridge,
        turns: 0,
        _folder: before,
    };
    assert_eq!(standing(&alone.ask().await?), stands(EACH));
    alone.engine.shutdown().await?;

    let home = Home::launch(&rig.launch(without_tools(), &keeper)?).await?;
    let mut one = Folder::open(&rig, &home.shared(), &keeper, Changes::Ask).await?;
    let mut two = Folder::open(&rig, &home.shared(), &keeper, Changes::Ask).await?;
    assert_eq!(standing(&two.bridge.feed.latest()), stands(EACH));

    assert_eq!(standing(&one.ask().await?), stands(2 * EACH));
    assert_eq!(standing(&two.ask().await?), stands(3 * EACH));

    // That was past the cap, so the first folder cannot ask any more, and
    // nor can one that is opened now.
    let sent = rig.model.request_count();
    let refused = one.ask().await?;
    assert!(
        matches!(&refused.settled[3].ending, Ending::Failed(why) if why.contains("token")),
        "{:?}",
        refused.settled[3].ending
    );
    one.engine.shutdown().await?;
    let mut three = Folder::open(&rig, &home.shared(), &keeper, Changes::Ask).await?;
    let refused = three.ask().await?;
    assert!(matches!(refused.settled[1].ending, Ending::Failed(_)));
    assert_eq!(rig.model.request_count(), sent);

    two.engine.shutdown().await?;
    three.engine.shutdown().await?;
    home.shutdown().await?;
    let used = Usage {
        input_tokens: 90,
        output_tokens: 30,
        ..Usage::default()
    };
    assert_eq!(
        keeper.so_far().await,
        Spent::new().with_provider("local", used)
    );
    closing.close().await;
    Ok(())
}

/// A change to the rule about changes is the person's word for all of their
/// work: the other folder's chat goes by it, and its page says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_that_is_changed_in_one_folder_holds_in_the_other() -> anyhow::Result<()> {
    let writes = json!({ "path": "note.txt", "content": "written" });
    let rounds = vec![Round::tool_call("call_1", "write_file", writes), hello()];
    let rig = Rig::start(rounds, 10_000, "").await?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
    let home = Home::launch(&rig.launch(without_tools(), &keeper)?).await?;
    let one = Folder::open(&rig, &home.shared(), &keeper, Changes::Ask).await?;
    let mut two = Folder::open(&rig, &home.shared(), &keeper, Changes::Ask).await?;
    two.goes_by(Changes::Ask).await?;

    one.choose("deny");
    let line = two.goes_by(Changes::Refuse).await?;
    assert_eq!(line.value.as_deref(), Some("\"deny\""));
    two.ask().await?;
    assert!(!two.here.join("note.txt").exists());
    let told = rig.last_results();
    assert!(
        told.iter().any(|told| told.contains("refuses every tool")),
        "{told:?}"
    );

    // One that is opened now goes by it from the start.
    let mut three = Folder::open(&rig, &home.shared(), &keeper, Changes::Ask).await?;
    assert_eq!(
        three.bridge.feed.latest().changes,
        Some(Changes::Refuse),
        "before anything is asked"
    );
    three.goes_by(Changes::Refuse).await?;

    for folder in [one, two, three] {
        folder.engine.shutdown().await?;
    }
    home.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// A folder that was opened with a stricter rule keeps it, and its page
/// shows that one and not the one the folders share. A person's change
/// counts there too.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_with_a_stricter_rule_says_its_own() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], 10_000, "").await?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
    let home = Home::launch(&rig.launch(without_tools(), &keeper)?).await?;
    let mut asks = Folder::open(&rig, &home.shared(), &keeper, Changes::Ask).await?;
    let mut refuses = Folder::open(&rig, &home.shared(), &keeper, Changes::Refuse).await?;

    // Home has no tools, and the page still says what the file says of the
    // sandbox that holds this folder's.
    let sandbox = (asks.settings.latest().entries.iter())
        .find(|entry| &*entry.key == "sandbox.enabled")
        .cloned()
        .context("the sandbox is listed")?;
    assert_eq!(sandbox.value.as_deref(), Some("false"));
    assert_eq!(sandbox.came, Came::File);

    asks.goes_by(Changes::Ask).await?;
    let line = refuses.goes_by(Changes::Refuse).await?;
    assert_eq!(line.value.as_deref(), Some("\"deny\""));
    assert_eq!(&*line.source, "from when this folder was opened");
    assert_eq!(line.back(), None);

    // It loosens this folder, so the engine wants the word first.
    refuses.choose("ask");
    let held = refuses
        .lists("the answer to the change", |view| {
            (view.asked.as_ref()).is_some_and(|asked| asked.standing != Standing::Asking)
        })
        .await?;
    match held.asked.map(|asked| asked.standing) {
        Some(Standing::Held(held)) => {
            refuses
                .engine
                .settings_intents()
                .send(settings::Intent::Confirm {
                    typed: ForEyes::new(Arc::clone(held.word.shown())),
                });
        }
        other => anyhow::bail!("it was not held: {other:?}"),
    }
    let line = refuses.goes_by(Changes::Ask).await?;
    assert_eq!(line.value.as_deref(), Some("\"ask\""));
    asks.goes_by(Changes::Ask).await?;

    asks.engine.shutdown().await?;
    refuses.engine.shutdown().await?;
    home.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// The model built into the app needs no setup, and a chat without tools has
/// no folder. Both have a home all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_without_a_setup_or_tools_is_at_home_too() -> anyhow::Result<()> {
    let model = Model::Scripted(acton_ai_desktop::scripted::Pace::INSTANT);
    let launch = Launch::new(model, without_tools());
    let home = Home::launch(&launch).await?;
    let beside = || Launch {
        home: Some(home.shared()),
        ..launch.clone()
    };
    let (one, _one) = Engine::launch(beside()).await?;
    let (two, _two) = Engine::launch(beside()).await?;
    assert_eq!(one.config_keeper(), two.config_keeper());
    one.shutdown().await?;
    two.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

/// The chats of all folders are in one list. One that works goes on while
/// the person is in another folder, and it is no matter to it when that one
/// is closed.
#[tokio::test(flavor = "multi_thread")]
async fn the_chats_of_all_folders_are_in_one_list() -> anyhow::Result<()> {
    let model = || Model::Scripted(acton_ai_desktop::scripted::Pace::INSTANT);
    let home = Home::launch(&Launch::new(model(), without_tools())).await?;
    let (here, there) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let open = |folder: &tempfile::TempDir| {
        let tools = ToolSetup::In {
            folder: folder.path().canonicalize().expect("it is there"),
            changes: Changes::Ask,
            sandbox: Sandbox::Off,
        };
        Engine::launch(Launch {
            home: Some(home.shared()),
            ..Launch::new(model(), tools)
        })
    };
    let (one, _) = open(&here).await?;
    let asks = one.chats().front();
    let mut now = one.chats().watch();
    asks.bridge().intents.send(ChatIntent::Submit {
        text: "write notes.txt".to_owned(),
    });
    let stands = |now: &OpenNow| now.opened(asks.id()).map(|one| (one.stands, one.standing));
    let waits = Some((Stands::Open, WorkStanding::NeedsAnswer));
    tokio::time::timeout(PATIENCE, now.wait_for(|now| stands(now) == waits)).await??;

    one.chats().let_go(asks.id(), Seen::default()).await;
    let (two, _) = open(&there).await?;
    let other = two.chats().front();
    assert_ne!(asks.engine(), other.engine());
    {
        let now = two.chats().watch().borrow().clone();
        assert_eq!(now.chats.len(), 2);
        assert_eq!(now.in_front().map(Chat::id), Some(other.id()));
        assert_eq!(
            stands(&now),
            Some((Stands::Behind, WorkStanding::NeedsAnswer))
        );
    }
    // Each engine still speaks of its own chat.
    assert_eq!(one.chats().front().id(), asks.id());

    two.shutdown().await?;
    assert_eq!(now.borrow().chats.len(), 1);
    assert!(one.chats().show(asks.id()).await, "it goes on");
    assert_eq!(stands(&now.borrow()), waits);
    assert_eq!(now.borrow().in_front().map(Chat::id), Some(asks.id()));

    one.shutdown().await?;
    assert!(now.borrow().chats.is_empty());
    home.shutdown().await?;
    Ok(())
}
