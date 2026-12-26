//! What the window is shown of the engine's settings, through the real
//! engine and the real actors, with no window.
//!
//! The test stands where the window stands: it reads the settings from
//! the feed the engine hands out. A change is asked of the engine's own
//! configuration keeper, the way anything that changes a setting asks.

use std::path::{Path, PathBuf};
use std::time::Duration;

use acton_ai::config::{Caller, ChangeSettings, SettingChange, SettingsOutcome};
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::engine::{self, Opened};
use acton_ai_desktop::settings::{By, Feed, Kept, Listing, SettingsView, Was};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::trust::NoFolder;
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
        let file = self.file();
        std::fs::write(&file, self.text())?;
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

fn value<'a>(view: &'a SettingsView, key: &str) -> Option<&'a str> {
    view.entries
        .iter()
        .find(|entry| &*entry.key == key)
        .map(|entry| &*entry.value)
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

    // The keeper's own list, by name, as a setup file writes each value.
    assert_eq!(value(&view, "default_provider"), Some("\"local\""));
    assert_eq!(value(&view, "providers.local.model"), Some("\"model-a\""));
    assert_eq!(value(&view, "providers.local.temperature"), Some("0.7"));
    let keys: Vec<&str> = view.entries.iter().map(|entry| &*entry.key).collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    assert_eq!(keys, sorted);
    // That a key is set is said. The key is not.
    assert!(value(&view, "providers.local.api_key").is_some());
    assert!(
        view.entries
            .iter()
            .all(|entry| !entry.value.contains(CREDENTIAL)),
        "a credential reached the window: {:?}",
        view.entries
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

    let view = shown(&mut feed, "the change", |view| {
        view.revision == 1 && !view.record.is_empty()
    })
    .await?;
    assert_eq!(value(&view, "providers.local.temperature"), Some("0.2"));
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
async fn the_engine_is_never_told_of_the_commands_file_so_it_cannot_write_it() -> Outcome {
    let rig = Rig::start().await?;
    let opened = rig.open(Origin::Shared).await?;
    let mut feed = opened.engine.settings();

    let view = shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;
    // The window says whose file it is. The keeper has no file at all.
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
