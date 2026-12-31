//! What the window is shown of the engine's settings, through the real
//! engine and the real actors, with no window.
//!
//! The test stands where the window stands: it reads the settings from
//! the feed the engine hands out. A change is asked of the engine's own
//! configuration keeper, the way anything that changes a setting asks.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::config::{Caller, ChangeSettings, SettingChange, SettingsOutcome};
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::chat::state::Answers;
use acton_ai_desktop::engine::{self, Opened};
use acton_ai_desktop::missing::Missing;
use acton_ai_desktop::settings::{
    By, Entry, Feed, Kept, Listing, SettingsView, Was, grouped, here,
};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::trust::{Changes, Confinement, NoFolder, Safeguards, Tools};
use acton_ai_testkit::{MockServer, Round};
use acton_reactive::prelude::ActorHandleInterface as _;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// Stands in for a key. No provider ever sees it.
const CREDENTIAL: &str = "not-a-key-0123456789";

/// Waits until the settings look the way `seen` says.
async fn shown(
    feed: &mut Feed,
    what: &str,
    seen: impl Fn(&SettingsView) -> bool,
) -> Result<SettingsView, Box<dyn std::error::Error>> {
    let waited = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if seen(&view) {
                return Some(view);
            }
            if !feed.changed().await {
                return None;
            }
        }
    })
    .await;
    match waited {
        Ok(Some(view)) => Ok(view),
        Ok(None) => Err(format!("the settings stopped before {what}").into()),
        Err(_) => Err(format!("the settings never showed {what}").into()),
    }
}

/// One model on this machine and a setup file that names it.
struct Rig {
    model: MockServer,
    folder: tempfile::TempDir,
}

impl Rig {
    async fn start() -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self {
            model: MockServer::start_looping(vec![Round::text("Hello.")]).await,
            folder: tempfile::tempdir()?,
        })
    }

    fn file(&self) -> PathBuf {
        self.folder.path().join("config.toml")
    }

    fn text(&self) -> String {
        format!(
            "default_provider = \"local\"\n\n{}api_key = \"{CREDENTIAL}\"\ntemperature = 0.7\n",
            self.model.provider_toml("local", "model-a")
        )
    }

    /// The engine on that setup file, as the file of `origin`.
    async fn open(&self, origin: Origin) -> Result<Opened, Box<dyn std::error::Error>> {
        self.open_on(origin, &self.text()).await
    }

    /// The engine on a setup file that says `text`.
    async fn open_on(
        &self,
        origin: Origin,
        text: &str,
    ) -> Result<Opened, Box<dyn std::error::Error>> {
        let file = self.file();
        std::fs::write(&file, text)?;
        let setup =
            setup::read(&[Candidate { origin, file }]).map_err(|problem| format!("{problem:?}"))?;
        engine::open_signed(
            Some(setup),
            &Remembered::default(),
            None,
            Err(NoFolder::Home),
            None,
        )
        .await
        .map_err(|problem| format!("{problem:?}").into())
    }
}

fn setting<'a>(view: &'a SettingsView, key: &str) -> Option<&'a Entry> {
    view.entries.iter().find(|entry| &*entry.key == key)
}

/// What `key` holds, as a setup file writes it.
fn value<'a>(view: &'a SettingsView, key: &str) -> Option<&'a str> {
    setting(view, key).and_then(|entry| entry.value.as_deref())
}

/// What `key` holds, as the engine's list shows it.
fn reads<'a>(view: &'a SettingsView, key: &str) -> Option<&'a str> {
    setting(view, key).map(|entry| &*entry.shown)
}

fn read(file: &Path) -> Result<String, Box<dyn std::error::Error>> {
    Ok(std::fs::read_to_string(file)?)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_window_is_shown_what_the_engine_holds_and_no_credential() -> Outcome {
    let rig = Rig::start().await?;
    let opened = rig.open(Origin::Own).await?;
    let mut feed = opened.engine.settings();

    let view = shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;

    // The keeper's own list. Each value is held as a setup file writes
    // it, and read as the engine shows it.
    assert_eq!(value(&view, "default_provider"), Some("\"local\""));
    assert_eq!(reads(&view, "default_provider"), Some("local"));
    assert_eq!(value(&view, "providers.local.model"), Some("\"model-a\""));
    assert_eq!(value(&view, "providers.local.temperature"), Some("0.7"));
    // The engine's words for a setting, as they are.
    let temperature = setting(&view, "providers.local.temperature").ok_or("no temperature")?;
    assert_eq!(&*temperature.name, "temperature");
    assert_eq!(&*temperature.group, "Model");
    assert_eq!(&*temperature.source, "config file");
    assert_eq!(temperature.provider.as_deref(), Some("local"));
    assert_eq!(temperature.next, None);
    assert!(!temperature.about.is_empty());
    // A setting nothing sets is listed too, with what applies.
    let sandbox = setting(&view, "sandbox.enabled").ok_or("no sandbox")?;
    // The engine's choice, which is another on Windows.
    let applies = if cfg!(windows) { "false" } else { "true" };
    assert_eq!(sandbox.value.as_deref(), Some(applies));
    assert_eq!(&*sandbox.source, "default");
    assert_eq!(sandbox.provider, None);
    // Under the engine's headings, in its order.
    let headings: Vec<&str> = grouped(&view.entries)
        .iter()
        .map(|group| group.heading)
        .collect();
    assert_eq!(headings, ["Model", "Safety", "Context", "Chat"]);
    // That a key is set is said. The key is not, anywhere.
    let key = setting(&view, "providers.local.api_key").ok_or("no key line")?;
    assert_eq!(key.value, None);
    assert_eq!(&*key.shown, "set");
    let all = format!("{:?}", view.entries);
    assert!(
        !all.contains(CREDENTIAL),
        "a credential reached the window: {all}"
    );
    // The file is the app's own, so the engine may write to it.
    assert_eq!(
        view.source,
        Some(Candidate {
            origin: Origin::Own,
            file: rig.file(),
        })
    );
    assert_eq!(view.saves_to, Some(rig.file()));
    assert_eq!(view.revision, 0);
    assert!(view.record.is_empty());

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_made_while_the_engine_runs_is_listed_and_recorded() -> Outcome {
    let rig = Rig::start().await?;
    let opened = rig.open(Origin::Own).await?;
    let mut feed = opened.engine.settings();
    shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;

    // Nobody tells the settings actor: it hears of the change the way
    // every part of the engine does.
    let outcome = opened
        .engine
        .config_keeper()
        .ask(ChangeSettings::for_this_run(
            [SettingChange::set(
                ["providers", "local", "temperature"],
                0.2,
            )],
            Caller::Person,
        ))
        .await?;
    assert!(
        matches!(outcome, SettingsOutcome::Changed { revision: 1, .. }),
        "{outcome:?}"
    );

    // The keeper's list follows the change, and says how the setting
    // reads now, that it holds for this run, and what the next start has.
    let view = shown(&mut feed, "the change, as the keeper lists it", |view| {
        view.revision == 1
            && !view.record.is_empty()
            && setting(view, "providers.local.temperature")
                .is_some_and(|entry| &*entry.source == "this run")
    })
    .await?;
    assert_eq!(value(&view, "providers.local.temperature"), Some("0.2"));
    assert_eq!(reads(&view, "providers.local.temperature"), Some("0.2"));
    let next = setting(&view, "providers.local.temperature")
        .and_then(|entry| entry.next.as_ref())
        .ok_or("the next start has what the file says")?;
    assert_eq!(&*next.shown, "0.7");
    assert_eq!(&*next.source, "config file");
    assert_eq!(view.record.len(), 1);
    let change = &view.record[0];
    assert_eq!(&*change.key, "providers.local.temperature");
    assert_eq!(change.was, Was::Value("0.7".into()));
    assert_eq!(change.now.as_deref(), Some("0.2"));
    assert_eq!(change.kept, Kept::ThisRun);
    assert_eq!(change.by, By::Person);
    assert!(change.at > 0);
    // For this run only: the file is as it was.
    assert_eq!(read(&rig.file())?, rig.text());

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_change_is_written_to_the_apps_own_file() -> Outcome {
    let rig = Rig::start().await?;
    let opened = rig.open(Origin::Own).await?;
    let mut feed = opened.engine.settings();
    shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;

    let outcome = opened
        .engine
        .config_keeper()
        .ask(ChangeSettings::saved(
            [SettingChange::set(
                ["providers", "local", "temperature"],
                0.2,
            )],
            Caller::Person,
        ))
        .await?;
    assert!(
        matches!(outcome, SettingsOutcome::Changed { .. }),
        "{outcome:?}"
    );

    let view = shown(&mut feed, "the change", |view| !view.record.is_empty()).await?;
    assert_eq!(view.record[0].kept, Kept::Saved);
    assert_eq!(value(&view, "providers.local.temperature"), Some("0.2"));
    let written = read(&rig.file())?;
    assert!(written.contains("temperature = 0.2"), "{written}");
    // The rest of the file is the person's and stays, the key included.
    assert!(written.contains(CREDENTIAL), "{written}");
    assert!(
        written.contains("default_provider = \"local\""),
        "{written}"
    );

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_engine_only_reads_the_commands_file_so_nothing_writes_it() -> Outcome {
    let rig = Rig::start().await?;
    let opened = rig.open(Origin::Shared).await?;
    let mut feed = opened.engine.settings();

    let view = shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;
    // The window says whose file it is. The keeper has none to save to.
    assert_eq!(
        view.source,
        Some(Candidate {
            origin: Origin::Shared,
            file: rig.file(),
        })
    );
    assert_eq!(view.saves_to, None);
    assert_eq!(value(&view, "providers.local.temperature"), Some("0.7"));

    // Whatever asks, a change to keep is refused, and the file is as the
    // `acton-ai` command left it.
    let outcome = opened
        .engine
        .config_keeper()
        .ask(ChangeSettings::saved(
            [SettingChange::set(
                ["providers", "local", "temperature"],
                0.2,
            )],
            Caller::Person,
        ))
        .await?;
    assert!(
        matches!(outcome, SettingsOutcome::Refused { .. }),
        "{outcome:?}"
    );
    assert_eq!(read(&rig.file())?, rig.text());
    let view = feed.latest();
    assert!(view.record.is_empty());
    assert_eq!(value(&view, "providers.local.temperature"), Some("0.7"));

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_app_keeps_from_the_engine_reads_as_the_engines_default() -> Outcome {
    // The app starts the engine with the parts of a setup file a chat
    // uses. The command's own settings are not among them, so the engine
    // lists its defaults for them whatever the file says, and the window
    // says on each of those lines that it does not go by it.
    let rig = Rig::start().await?;
    let text = format!(
        "{}\n[cli]\napproval = \"deny\"\nagents_md = false\n\n[defaults]\nmax_tool_rounds = 3\n",
        rig.text()
    );
    let opened = rig.open_on(Origin::Own, &text).await?;
    let mut feed = opened.engine.settings();

    let view = shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;

    // How many times a turn may call tools is handed on, so it counts
    // and reads as the file says.
    let rounds = setting(&view, "defaults.max_tool_rounds").ok_or("no tool rounds")?;
    assert_eq!(rounds.value.as_deref(), Some("3"));
    assert_eq!(&*rounds.source, "config file");
    assert_eq!(
        here(rounds, &Answers::default(), &opened.engine.tools()),
        None
    );
    // A file that says nothing about today's date has the model told it,
    // and the list reads so.
    let date = setting(&view, "defaults.date_in_prompt").ok_or("no date line")?;
    assert!(opened.engine.tells_the_date());
    assert_eq!(&*date.shown, "on", "{date:?}");
    assert_eq!(date.next, None, "{date:?}");
    assert_eq!(
        here(date, &Answers::default(), &opened.engine.tools()),
        None
    );
    for key in ["cli.approval", "cli.agents_md"] {
        let entry = setting(&view, key).ok_or_else(|| format!("{key} is not listed"))?;
        assert_eq!(&*entry.source, "default", "{key}: {entry:?}");
        assert!(
            here(entry, &Answers::default(), &opened.engine.tools()).is_some(),
            "{key} is listed as if the window went by it"
        );
    }
    // What the window does about a change is its own rule, which it
    // takes from the file itself.
    let approval = setting(&view, "cli.approval").ok_or("no approval")?;
    let changes = setup::read(&[Candidate {
        origin: Origin::Own,
        file: rig.file(),
    }])
    .map_err(|problem| format!("{problem:?}"))?
    .changes;
    assert_eq!(changes, Changes::Refuse);
    let tools = Tools::On {
        folder: rig.folder.path().to_owned(),
        confinement: Confinement::System,
        changes,
        safeguards: Safeguards::default(),
        servers: Arc::default(),
        missing: Missing::default(),
    };
    let said = here(approval, &Answers::default(), &tools).ok_or("nothing said")?;
    assert!(said.contains("every change is refused"), "{said}");

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_keeps_the_date_from_the_model_is_followed() -> Outcome {
    let rig = Rig::start().await?;
    let text = format!("{}\n[defaults]\ndate_in_prompt = false\n", rig.text());
    let opened = rig.open_on(Origin::Own, &text).await?;
    let mut feed = opened.engine.settings();

    let view = shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;
    assert!(!opened.engine.tells_the_date());
    let date = setting(&view, "defaults.date_in_prompt").ok_or("no date line")?;
    assert_eq!(&*date.shown, "off", "{date:?}");
    assert_eq!(&*date.source, "config file");

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_says_auto_is_not_said_to_count_at_the_next_start() -> Outcome {
    // The engine compares what it holds with the file, and would say
    // that the next start has what the file says. For a key the app
    // never hands the engine that is false at every start, so the line
    // says nothing about a next start.
    let rig = Rig::start().await?;
    let text = format!(
        "{}\n[cli]\napproval = \"auto\"\nagents_md = false\n\n[defaults]\nmax_tool_rounds = 3\n",
        rig.text()
    );
    let opened = rig.open_on(Origin::Own, &text).await?;
    let mut feed = opened.engine.settings();

    let view = shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;
    // The keeper has the file, so it could compare.
    assert_eq!(view.saves_to, Some(rig.file()));

    for key in ["cli.approval", "cli.agents_md"] {
        let entry = setting(&view, key).ok_or_else(|| format!("{key} is not listed"))?;
        assert_eq!(&*entry.source, "default", "{key}");
        assert_eq!(entry.next, None, "{key}");
    }
    // The window asks, and says so on the line.
    let approval = setting(&view, "cli.approval").ok_or("no approval")?;
    let tools = Tools::On {
        folder: rig.folder.path().to_owned(),
        confinement: Confinement::System,
        changes: Changes::Ask,
        safeguards: Safeguards::default(),
        servers: Arc::default(),
        missing: Missing::default(),
    };
    let said = here(approval, &Answers::default(), &tools).ok_or("nothing said")?;
    assert!(said.contains("auto is not followed here"), "{said}");

    // A change for this run to a setting the engine was given still says
    // what the next start has.
    opened
        .engine
        .config_keeper()
        .ask(ChangeSettings::for_this_run(
            [SettingChange::set(["defaults", "max_tool_rounds"], 5)],
            Caller::Person,
        ))
        .await?;
    let view = shown(&mut feed, "the change, as the keeper lists it", |view| {
        setting(view, "defaults.max_tool_rounds").is_some_and(|entry| entry.next.is_some())
    })
    .await?;
    let next = setting(&view, "defaults.max_tool_rounds")
        .and_then(|entry| entry.next.as_ref())
        .ok_or("no next start")?;
    assert_eq!(&*next.source, "config file");

    opened.engine.shutdown().await?;
    Ok(())
}
