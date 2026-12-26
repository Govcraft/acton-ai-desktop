//! A change made on the settings page, through the real engine and the
//! real actors, with no window.
//!
//! The test stands where the window stands: it says what the person does
//! on the page, reads the settings and the chat from their feeds, and asks
//! the chat a question. The models are servers of the test's own on this
//! machine, which record every request they get. What a request carried is
//! the witness that a change counts.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::config::ReadSettings;
use acton_ai::llm::ReasoningEffort;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Feed as ChatFeed;
use acton_ai_desktop::chat::{ChatView, Intent as ChatIntent};
use acton_ai_desktop::engine::{self, Engine, Opened};
use acton_ai_desktop::settings::{
    Entry, Feed, Intent, Intents, Keep, Kept, Listing, Offer, SettingsView, Standing, offer,
};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::trust::NoFolder;
use acton_ai_testkit::{MockServer, Round};
use acton_reactive::prelude::*;
use serde_json::Value;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

const TEMPERATURE: &str = "providers.local.temperature";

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

/// Waits until the chat looks the way `seen` says.
async fn said(
    feed: &mut ChatFeed,
    what: &str,
    seen: impl Fn(&ChatView) -> bool,
) -> Result<ChatView, Box<dyn std::error::Error>> {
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
        Ok(None) => Err(format!("the chat stopped before {what}").into()),
        Err(_) => Err(format!("the chat never showed {what}").into()),
    }
}

/// Two models on this machine and a setup file that names them. `local`
/// is the setup's, with a temperature of 0.7. `other` has none.
struct Rig {
    local: MockServer,
    other: MockServer,
    folder: tempfile::TempDir,
}

impl Rig {
    async fn start() -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self {
            local: MockServer::start_looping(vec![Round::text("Hello.")]).await,
            other: MockServer::start_looping(vec![Round::text("From the other.")]).await,
            folder: tempfile::tempdir()?,
        })
    }

    fn file(&self) -> PathBuf {
        self.folder.path().join("config.toml")
    }

    fn text(&self) -> String {
        format!(
            "default_provider = \"local\"\n\n{}temperature = 0.7\n\n{}",
            self.local.provider_toml("local", "model-a"),
            self.other.provider_toml("other", "model-b"),
        )
    }

    /// The engine on that setup file, as the file of `origin`, and the
    /// ends a window would hold.
    async fn open(&self, origin: Origin) -> Result<Page, Box<dyn std::error::Error>> {
        let file = self.file();
        std::fs::write(&file, self.text())?;
        let setup =
            setup::read(&[Candidate { origin, file }]).map_err(|problem| format!("{problem:?}"))?;
        let Opened { engine, bridge, .. } = engine::open_signed(
            Some(setup),
            &Remembered::default(),
            None,
            Err(NoFolder::Home),
            None,
        )
        .await
        .map_err(|problem| format!("{problem:?}"))?;
        let mut settings = engine.settings();
        shown(&mut settings, "the keeper's list", |view| {
            view.listing == Listing::Listed
        })
        .await?;
        Ok(Page {
            changes: engine.settings_intents(),
            settings,
            chat: bridge.intents,
            said: bridge.feed,
            turns: 0,
            engine,
        })
    }

    fn written(&self) -> Result<String, Box<dyn std::error::Error>> {
        Ok(std::fs::read_to_string(self.file())?)
    }
}

/// What a window holds of a running engine.
struct Page {
    engine: Engine,
    changes: Intents,
    settings: Feed,
    chat: acton_ai_desktop::bridge::Intents,
    said: ChatFeed,
    turns: usize,
}

impl Page {
    /// The person types `written` for the temperature and keeps it so.
    fn change(&self, key: &str, written: &str, keep: Keep) {
        self.changes.send(Intent::Change {
            key: Arc::from(key),
            written: Arc::from(written),
            keep,
        });
    }

    /// Waits until the keeper has answered the change that was asked for,
    /// and returns the settings as they stand then.
    async fn answered(&mut self) -> Result<SettingsView, Box<dyn std::error::Error>> {
        shown(&mut self.settings, "the keeper's answer", |view| {
            view.asked
                .as_ref()
                .is_some_and(|asked| asked.standing != Standing::Asking)
        })
        .await
    }

    /// Waits until the settings show `key` holding `value`, and until
    /// everyone who listens to the engine has been told of the change.
    async fn holds(
        &mut self,
        key: &str,
        value: &str,
    ) -> Result<SettingsView, Box<dyn std::error::Error>> {
        let view = shown(&mut self.settings, "the changed value", |view| {
            setting(view, key).is_some_and(|entry| entry.value.as_deref() == Some(value))
                && view.record.iter().any(|change| &*change.key == key)
        })
        .await?;
        let broker = self
            .engine
            .config_keeper()
            .broker()
            .cloned()
            .ok_or("the engine's actors have a broker")?;
        broker.ask_with_timeout(FlushBroadcasts, PATIENCE).await?;
        Ok(view)
    }

    /// Asks the chat a question and waits for its answer.
    async fn ask(&mut self, text: &str) -> Result<ChatView, Box<dyn std::error::Error>> {
        self.chat.send(ChatIntent::Submit {
            text: text.to_owned(),
        });
        self.turns += 1;
        let turns = self.turns;
        said(&mut self.said, "the answer", |view| {
            view.live.is_none() && view.settled.len() == turns * 2
        })
        .await
    }
}

fn setting<'a>(view: &'a SettingsView, key: &str) -> Option<&'a Entry> {
    view.entries.iter().find(|entry| &*entry.key == key)
}

/// The temperature a request asked for, if it asked for one.
fn temperature(request: &Value) -> Option<f64> {
    request.get("temperature").and_then(Value::as_f64)
}

/// Whether a request asked for the temperature `wanted`.
fn asked_for(request: &Value, wanted: f64) -> bool {
    temperature(request).is_some_and(|asked| (asked - wanted).abs() < 1e-6)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_temperature_changed_for_this_chat_goes_out_with_the_next_message() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;

    // The page offers the change for the model that answers, and for no
    // other.
    let view = page.settings.latest();
    let answers = page.said.latest().answers;
    let own = setting(&view, TEMPERATURE).ok_or("no temperature")?;
    assert_eq!(offer(own, &answers), Offer::Change);
    let others = setting(&view, "providers.other.temperature").ok_or("no temperature")?;
    assert_eq!(offer(others, &answers), Offer::WhenItAnswers);

    page.ask("first").await?;
    page.change(TEMPERATURE, "0.2", Keep::ThisRun);
    let view = page.answered().await?;
    let asked = view.asked.ok_or("nothing was asked")?;
    assert_eq!(asked.standing, Standing::Made { note: None });
    assert_eq!(asked.keep, Keep::ThisRun);

    let view = page.holds(TEMPERATURE, "0.2").await?;
    page.ask("second").await?;

    let requests = rig.local.requests();
    assert_eq!(requests.len(), 2);
    // The first went out with what the file gives the provider.
    assert!(asked_for(&requests[0], 0.7), "{:?}", requests[0]);
    // The second went out with the change.
    assert!(asked_for(&requests[1], 0.2), "{:?}", requests[1]);

    // The engine's own words say where the value is from, and what the
    // next start will have. The file is as it was.
    let changed = setting(&view, TEMPERATURE).ok_or("no temperature")?;
    let record = view.record.last().ok_or("nothing recorded")?;
    assert_eq!(record.kept, Kept::ThisRun);
    let listed = shown(&mut page.settings, "the keeper's list again", |view| {
        setting(view, TEMPERATURE).is_some_and(|entry| &*entry.source == "this run")
    })
    .await?;
    let listed = setting(&listed, TEMPERATURE).ok_or("no temperature")?;
    assert_eq!(&*listed.shown, "0.2");
    assert_eq!(
        listed.next.as_ref().map(|next| &*next.shown),
        Some("0.7"),
        "{changed:?}"
    );
    assert_eq!(rig.written()?, before);

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_temperature_is_written_to_the_apps_own_file_and_counts_at_once() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;
    assert_eq!(page.settings.latest().saves_to, Some(rig.file()));

    page.change(TEMPERATURE, "1.5", Keep::Saved);
    let view = page.answered().await?;
    let asked = view.asked.ok_or("nothing was asked")?;
    assert!(
        matches!(asked.standing, Standing::Made { .. }),
        "{:?}",
        asked.standing
    );

    let view = page.holds(TEMPERATURE, "1.5").await?;
    assert_eq!(
        view.record.last().map(|change| change.kept),
        Some(Kept::Saved)
    );
    page.ask("first").await?;

    assert!(
        asked_for(&rig.local.requests()[0], 1.5),
        "{:?}",
        rig.local.requests()[0]
    );
    let written = rig.written()?;
    assert!(written.contains("temperature = 1.5"), "{written}");
    // Nothing else of the file was touched.
    assert!(written.contains("model = \"model-a\""), "{written}");
    assert!(written.contains("[providers.other]"), "{written}");

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_value_that_is_refused_changes_nothing() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;

    // Not a number: the page says so itself, and the keeper is not asked.
    page.change(TEMPERATURE, "warm", Keep::Saved);
    let view = page.answered().await?;
    let Some(Standing::Refused(why)) = view.asked.map(|asked| asked.standing) else {
        return Err("what is not a number was not refused".into());
    };
    assert!(why.contains("\"warm\" is not a number"), "{why}");
    assert!(why.contains("from 0 to 2"), "{why}");
    assert_eq!(view.revision, 0);

    // Outside the range the engine lists for it. The engine's keeper
    // would take it, so the page holds it to the range and does not ask.
    page.change(TEMPERATURE, "5", Keep::Saved);
    let refused = shown(&mut page.settings, "the refusal", |view| {
        view.asked.as_ref().is_some_and(
            |asked| matches!(&asked.standing, Standing::Refused(why) if !why.contains("warm")),
        )
    })
    .await?;
    let Some(Standing::Refused(why)) = refused.asked.clone().map(|asked| asked.standing) else {
        return Err("a value out of range was not refused".into());
    };
    assert!(why.contains("5 is outside what it takes"), "{why}");
    assert!(why.contains("from 0 to 2"), "{why}");
    assert_eq!(refused.revision, 0);
    assert!(refused.record.is_empty());
    assert_eq!(
        setting(&refused, TEMPERATURE).and_then(|entry| entry.value.as_deref()),
        Some("0.7")
    );

    page.ask("first").await?;
    assert!(
        asked_for(&rig.local.requests()[0], 0.7),
        "{:?}",
        rig.local.requests()[0]
    );
    assert_eq!(rig.written()?, before);

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_not_the_apps_own_is_never_written() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Shared).await?;
    let before = rig.written()?;
    assert_eq!(page.settings.latest().saves_to, None);

    // The page offers no saving. A request for it is refused before the
    // keeper hears of it.
    page.change(TEMPERATURE, "0.2", Keep::Saved);
    let view = page.answered().await?;
    let Some(Standing::Refused(why)) = view.asked.map(|asked| asked.standing) else {
        return Err("saving to another's file was not refused".into());
    };
    assert!(why.contains("no file of the app's own"), "{why}");
    assert_eq!(view.revision, 0);

    // For this chat it is changed all the same.
    page.change(TEMPERATURE, "0.2", Keep::ThisRun);
    page.holds(TEMPERATURE, "0.2").await?;
    page.ask("first").await?;
    assert!(
        asked_for(&rig.local.requests()[0], 0.2),
        "{:?}",
        rig.local.requests()[0]
    );
    assert_eq!(rig.written()?, before);

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn another_models_temperature_goes_out_when_that_model_answers() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;

    // The page does not offer this. The keeper takes it from anyone who
    // asks as the person, so the session has to get it right as well.
    page.change("providers.other.temperature", "0.9", Keep::ThisRun);
    page.holds("providers.other.temperature", "0.9").await?;

    page.ask("first").await?;
    // The model that answers keeps its own.
    assert!(
        asked_for(&rig.local.requests()[0], 0.7),
        "{:?}",
        rig.local.requests()[0]
    );

    page.chat.send(ChatIntent::AnswerWith {
        provider: "other".to_owned(),
    });
    page.ask("second").await?;
    assert!(
        asked_for(&rig.other.requests()[0], 0.9),
        "{:?}",
        rig.other.requests()[0]
    );

    // And back: the first model is sent with its own again.
    page.chat.send(ChatIntent::AnswerWith {
        provider: "local".to_owned(),
    });
    page.ask("third").await?;
    assert!(
        asked_for(&rig.local.requests()[1], 0.7),
        "{:?}",
        rig.local.requests()[1]
    );

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_starts_again_goes_on_with_the_changed_temperature() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;

    page.change(TEMPERATURE, "0.2", Keep::ThisRun);
    page.holds(TEMPERATURE, "0.2").await?;

    // The session ends and its supervisor starts another, which has
    // heard of no change.
    let mut session = page.engine.session();
    let previous = session.wait_running().await?;
    let next = session.status().generation().next();
    previous.stop().await?;
    tokio::time::timeout(PATIENCE, session.wait_generation(next)).await??;

    // The new session asks the keeper what it holds as it starts. Once
    // it has handled a message it has asked, and once the keeper has
    // answered a question put after that, its answer to the session is
    // on its way ahead of the question that follows here.
    let high = Some(ReasoningEffort::High);
    page.chat.send(ChatIntent::Reason { effort: high });
    said(&mut page.said, "the effort", |view| {
        view.answers.effort == high
    })
    .await?;
    page.engine
        .config_keeper()
        .ask_with_timeout(ReadSettings, PATIENCE)
        .await?;

    page.ask("first").await?;
    let requests = rig.local.requests();
    assert!(asked_for(&requests[0], 0.2), "{:?}", requests[0]);
    // The effort that was picked went out with it, not in its place.
    assert_eq!(requests[0]["reasoning_effort"], "high");

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_keeper_never_answers_stops_waiting_and_says_so() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;

    // The engine's keeper is gone, as when it stopped between the page
    // being drawn and the person's change.
    page.engine.config_keeper().stop().await?;

    let asked = std::time::Instant::now();
    page.change(TEMPERATURE, "0.2", Keep::Saved);
    let view = page.answered().await?;

    // The page does not go on waiting, and does not say more than it
    // knows: not that the change was made, and not that it was not.
    assert_eq!(
        view.asked.map(|asked| asked.standing),
        Some(Standing::Unknown)
    );
    assert!(asked.elapsed() < PATIENCE);
    assert_eq!(rig.written()?, before);

    // It takes another change, which fares the same.
    page.change(TEMPERATURE, "0.3", Keep::ThisRun);
    let again = shown(&mut page.settings, "the second change", |view| {
        view.asked
            .as_ref()
            .is_some_and(|asked| asked.keep == Keep::ThisRun && asked.standing != Standing::Asking)
    })
    .await?;
    assert_eq!(
        again.asked.map(|asked| asked.standing),
        Some(Standing::Unknown)
    );

    page.engine.shutdown().await.ok();
    Ok(())
}
