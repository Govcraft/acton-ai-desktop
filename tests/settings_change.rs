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

use acton_ai::config::{
    Caller, ChangeSettings, ConfirmChange, ListSettings, ReadSettings, SettingChange, SettingsList,
    SettingsOutcome, WithdrawChange,
};
use acton_ai::llm::ReasoningEffort;
use acton_ai::prelude::Remedy;
use acton_ai::session::note::{Cost, Dollars, TokenCap};
use acton_ai::types::SettingsTicket;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Feed as ChatFeed;
use acton_ai_desktop::chat::{ChatView, Intent as ChatIntent};
use acton_ai_desktop::engine::{self, Engine, Opened};
use acton_ai_desktop::models::ContextWindow;
use acton_ai_desktop::settings::actor::Settings;
use acton_ai_desktop::settings::{
    self, Back, By, Came, Entry, Feed, ForEyes, Found, GIVEN_BACK, Held, Intent, Intents, Keep,
    Kept, Listing, Offer, READ_AT_A_START, SettingsView, Standing, back, offer,
};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::trust::NoFolder;
use acton_ai_testkit::{MockServer, Round};
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::watch;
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
    /// The setup's section on caps, for a rig that caps a model.
    budget: String,
}

impl Rig {
    async fn start() -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self {
            local: MockServer::start_looping(vec![Round::text("Hello.")]).await,
            other: MockServer::start_looping(vec![Round::text("From the other.")]).await,
            folder: tempfile::tempdir()?,
            budget: String::new(),
        })
    }

    /// A rig whose setup caps `local` at `cap` tokens. Each answer of
    /// `local` reports [`EACH`] tokens.
    async fn capped(cap: u64) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self {
            local: MockServer::start_looping(vec![Round::text("Hello.").with_usage(30, 10)]).await,
            budget: format!(
                "\n[budget]\nallow_unpriced = true\n\n[budget.provider_tokens]\nlocal = {cap}\n"
            ),
            ..Self::start().await?
        })
    }

    /// A rig whose setup prices `local` and caps what the run may spend
    /// at `cap` dollars. Each answer of `local` costs [`COSTS`].
    async fn spending(cap: &str) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self {
            local: MockServer::start_looping(vec![
                Round::text("Hello.").with_usage(30_000, 10_000),
            ])
            .await,
            budget: format!(
                "\n[providers.local.pricing]\ninput_per_mtok = 3.0\noutput_per_mtok = 15.0\n\n\
                 [budget]\ntotal_usd = {cap}\nallow_unpriced = true\n"
            ),
            ..Self::start().await?
        })
    }

    fn file(&self) -> PathBuf {
        self.folder.path().join("config.toml")
    }

    fn text(&self) -> String {
        format!(
            "default_provider = \"local\"\n\n{}temperature = 0.7\n\n{}{}",
            self.local.provider_toml("local", "model-a"),
            self.other.provider_toml("other", "model-b"),
            self.budget,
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

impl Page {
    /// Asks for a cap of `written` tokens for this chat and waits for the
    /// keeper to hold the change for the person's word.
    async fn held(&mut self, written: &str) -> Result<Held, Box<dyn std::error::Error>> {
        self.held_for(CAP, written, Keep::ThisRun).await
    }

    /// Asks for `key` to be `written` and waits for the keeper to hold
    /// the change for the person's word.
    async fn held_for(
        &mut self,
        key: &str,
        written: &str,
        keep: Keep,
    ) -> Result<Held, Box<dyn std::error::Error>> {
        self.change(key, written, keep);
        // Whatever the page said of the change before this one, a held
        // change is this one's: the keeper holds one at a time.
        let view = shown(&mut self.settings, "the change held", |view| {
            view.asked
                .as_ref()
                .is_some_and(|asked| matches!(asked.standing, Standing::Held(_)))
        })
        .await?;
        match view.asked.map(|asked| asked.standing) {
            Some(Standing::Held(held)) => Ok(held),
            other => Err(format!("the change was not held: {other:?}").into()),
        }
    }

    /// The person takes what the file has for `key` out of it, and the
    /// keeper holds that for the word.
    async fn taking_away(&mut self, key: &str) -> Result<Held, Box<dyn std::error::Error>> {
        let view = self.settings.latest();
        let entry = setting(&view, key).ok_or("not listed")?;
        assert_eq!(back(entry), Some(Back::ToTheDefault), "{key}");
        self.changes.send(Intent::Back {
            key: Arc::from(key),
        });
        let view = self.answered().await?;
        match view.asked.map(|asked| asked.standing) {
            Some(Standing::Held(held)) => Ok(held),
            other => Err(format!("the change was not held: {other:?}").into()),
        }
    }

    /// The person types `typed` for the word and goes ahead.
    fn type_word(&self, typed: &str) {
        self.changes.send(Intent::Confirm {
            typed: ForEyes::new(Arc::from(typed)),
        });
    }

    /// Waits until the keeper has answered the word that was typed.
    async fn after_the_word(&mut self) -> Result<Standing, Box<dyn std::error::Error>> {
        let view = shown(&mut self.settings, "the answer to the word", |view| {
            view.asked.as_ref().is_some_and(|asked| {
                !matches!(asked.standing, Standing::Asking | Standing::Held(_))
            })
        })
        .await?;
        Ok(view.asked.ok_or("nothing was asked")?.standing)
    }

    /// Waits until the chat's count shows `local` capped at `cap`.
    async fn capped_at(&mut self, cap: u64) -> Result<TokenCap, Box<dyn std::error::Error>> {
        let view = said(&mut self.said, "the changed cap", |view| {
            view.caps
                .get("local")
                .is_some_and(|stands| stands.cap == cap)
        })
        .await?;
        Ok(*view.caps.get("local").ok_or("no cap")?)
    }

    /// Waits until the chat's figure is against a spend cap of `cap`, in
    /// millionths of a dollar.
    async fn may_spend(&mut self, cap: u64) -> Result<Dollars, Box<dyn std::error::Error>> {
        let view = said(&mut self.said, "the changed spend cap", |view| {
            view.spend.is_some_and(|spend| spend.cap == Some(cap))
        })
        .await?;
        view.spend.ok_or_else(|| "no figure".into())
    }

    /// What the keeper says to the word for `held`, asked directly. A
    /// change it no longer holds is refused whatever the word.
    async fn keeper_on(&self, held: &Held) -> Result<String, Box<dyn std::error::Error>> {
        let said = self
            .engine
            .config_keeper()
            .ask_with_timeout(
                ConfirmChange {
                    ticket: held.ticket().clone(),
                    word: held.word.shown().to_string(),
                },
                PATIENCE,
            )
            .await?;
        match said {
            SettingsOutcome::Refused { why } => Ok(why),
            SettingsOutcome::Changed { .. } => Ok("changed".to_owned()),
            _ => Ok("something else".to_owned()),
        }
    }

    /// What the keeper's list shows for the cap.
    fn cap(&mut self) -> Option<String> {
        setting(&self.settings.latest(), CAP)
            .and_then(|entry| entry.value.as_deref().map(str::to_owned))
    }
}

const CAP: &str = "budget.provider_tokens.local";

/// The key of what `local` costs.
const PRICE: &str = "providers.local.pricing";

/// The key of the setup's spend cap.
const SPEND: &str = "budget.total_usd";

/// A price for each of the two models. `local` has one for cached input.
const PRICES: &str = "\n[providers.local.pricing]\ninput_per_mtok = 3.0\noutput_per_mtok = 15.0\n\
                      cache_read_per_mtok = 0.3\n\n\
                      [providers.other.pricing]\ninput_per_mtok = 1.0\noutput_per_mtok = 2.0\n";

/// The key of the cap on what `local` alone may spend.
const ONE_SPENDS: &str = "budget.providers.local";

/// What each answer costs in [`Rig::spending`], in millionths of a
/// dollar.
const COSTS: u64 = 240_000;

/// What `local` reports for each answer in a capped rig.
const EACH: u64 = 40;

/// What the keeper says of a change it does not hold.
const NOT_WAITING: &str = "That change is no longer waiting. Nothing was changed.";

fn setting<'a>(view: &'a SettingsView, key: &str) -> Option<&'a Entry> {
    view.entries.iter().find(|entry| &*entry.key == key)
}

/// The temperature a request asked for, if it asked for one.
fn temperature(request: &Value) -> Option<f64> {
    request.get("temperature").and_then(Value::as_f64)
}

#[tokio::test(flavor = "multi_thread")]
async fn each_change_of_a_temperature_counts_and_one_taken_out_is_gone() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;
    // The effort goes out with every message, as the chat's own. A
    // temperature sent the same way would hide what the settings say
    // later.
    page.chat.send(ChatIntent::Reason {
        effort: Some(ReasoningEffort::High),
    });

    for written in ["0.2", "1.1"] {
        page.change(TEMPERATURE, written, Keep::ThisRun);
        page.holds(TEMPERATURE, written).await?;
        page.ask("again").await?;
    }

    let out = SettingChange::unset(["providers", "local", "temperature"]);
    let keeper = page.engine.config_keeper().clone();
    let outcome = keeper
        .ask_with_timeout(
            ChangeSettings::for_this_run([out], Caller::Person),
            PATIENCE,
        )
        .await?;
    assert!(matches!(outcome, SettingsOutcome::Changed { .. }));
    let broker = keeper.broker().cloned().ok_or("no broker")?;
    broker.ask_with_timeout(FlushBroadcasts, PATIENCE).await?;
    page.ask("and now").await?;

    let requests = rig.local.requests();
    assert_eq!(requests.len(), 3);
    assert!(asked_for(&requests[0], 0.2), "{:?}", requests[0]);
    assert!(asked_for(&requests[1], 1.1), "{:?}", requests[1]);
    assert_eq!(temperature(&requests[2]), None);
    assert!(
        requests
            .iter()
            .all(|request| request["reasoning_effort"] == "high"),
        "{requests:?}"
    );

    page.engine.shutdown().await?;
    Ok(())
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

    // The page offers the change for every model of the setup.
    let view = page.settings.latest();
    let answers = page.said.latest().answers;
    let own = setting(&view, TEMPERATURE).ok_or("no temperature")?;
    assert_eq!(offer(own, &answers, &page.engine.tools()), Offer::Change);
    let others = setting(&view, "providers.other.temperature").ok_or("no temperature")?;
    assert_eq!(offer(others, &answers, &page.engine.tools()), Offer::Change);

    page.ask("first").await?;
    page.change(TEMPERATURE, "0.2", Keep::ThisRun);
    let view = page.answered().await?;
    let asked = view.asked.ok_or("nothing was asked")?;
    assert_eq!(asked.standing, Standing::Made { note: None });
    assert_eq!(asked.keep, Some(Keep::ThisRun));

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

/// What waits of an edit to the file, once the page tells it.
async fn waits(
    page: &mut Page,
    what: &str,
) -> Result<(Vec<String>, Vec<String>), Box<dyn std::error::Error>> {
    let view = shown(&mut page.settings, what, |view| {
        matches!(
            view.file_news.as_ref().map(|news| &news.found),
            Some(Found::Waiting { .. })
        )
    })
    .await?;
    let Some(Found::Waiting { loosens, later }) = view.file_news.map(|news| news.found) else {
        return Err("nothing waits".into());
    };
    Ok((
        loosens.iter().map(|one| one.key.to_string()).collect(),
        later.iter().map(ToString::to_string).collect(),
    ))
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_to_the_setup_file_counts_from_the_next_message() -> Outcome {
    // The `acton-ai` command's file is followed as the app's own is.
    for origin in [Origin::Own, Origin::Shared] {
        let rig = Rig::start().await?;
        let mut page = rig.open(origin).await?;

        std::fs::write(
            rig.file(),
            rig.text().replace(
                "temperature = 0.7",
                "temperature = 1.5\nreasoning_effort = \"high\"",
            ),
        )?;
        let view = page.holds(TEMPERATURE, "1.5").await?;
        let change = view
            .record
            .iter()
            .find(|change| &*change.key == TEMPERATURE)
            .ok_or("the change is on record")?;
        assert_eq!(change.by, By::File);
        let view = page
            .holds("providers.local.reasoning_effort", "\"high\"")
            .await?;
        assert_eq!(view.effort_of("local"), Some(Some(ReasoningEffort::High)));
        assert_eq!(view.file_news, None, "all of the edit counts");
        page.ask("first").await?;

        assert!(
            asked_for(&rig.local.requests()[0], 1.5),
            "{:?}",
            rig.local.requests()[0]
        );
        page.engine.shutdown().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_edit_to_the_file_loosens_is_told_and_not_taken() -> Outcome {
    let rig = Rig::capped(100).await?;
    let mut page = rig.open(Origin::Own).await?;

    let edited = rig
        .text()
        .replace("local = 100", "local = 100000")
        .replace("model-b", "model-c");
    std::fs::write(rig.file(), edited)?;
    let (loosens, later) = waits(&mut page, "what the edit loosens").await?;

    assert_eq!(loosens, ["budget.provider_tokens.local"]);
    assert_eq!(later, ["providers.other.model"]);
    let view = page.settings.latest();
    let cap = setting(&view, "budget.provider_tokens.local").ok_or("the cap is listed")?;
    assert_eq!(cap.value.as_deref(), Some("100"));
    assert!(view.record.is_empty(), "{:?}", view.record);

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_can_no_longer_be_read_is_told_and_changes_nothing() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;

    std::fs::write(rig.file(), "temperature = = 1.5")?;
    let view = shown(&mut page.settings, "that the file is broken", |view| {
        view.file_news.is_some()
    })
    .await?;
    let found = view.file_news.map(|news| news.found);
    assert!(
        matches!(&found, Some(Found::Unusable(why)) if !why.is_empty()),
        "{found:?}"
    );
    assert!(view.record.is_empty(), "{:?}", view.record);
    page.ask("first").await?;
    assert!(
        asked_for(&rig.local.requests()[0], 0.7),
        "{:?}",
        rig.local.requests()[0]
    );

    // An edit that can be read, and counts whole, ends the notice.
    std::fs::write(
        rig.file(),
        rig.text().replace("temperature = 0.7", "temperature = 1.5"),
    )?;
    page.holds(TEMPERATURE, "1.5").await?;
    shown(&mut page.settings, "that the file is well again", |view| {
        view.file_news.is_none()
    })
    .await?;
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
        agreed: None,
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
        agreed: None,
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
    let mut session = page.engine.front();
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
        view.asked.as_ref().is_some_and(|asked| {
            asked.keep == Some(Keep::ThisRun) && asked.standing != Standing::Asking
        })
    })
    .await?;
    assert_eq!(
        again.asked.map(|asked| asked.standing),
        Some(Standing::Unknown)
    );

    page.engine.shutdown().await.ok();
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cap_that_is_lowered_counts_at_once_and_needs_no_word() -> Outcome {
    let rig = Rig::capped(1000).await?;
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;

    // The engine follows a change to the cap, so the page offers one.
    let view = page.settings.latest();
    let cap = setting(&view, CAP).ok_or("no cap")?;
    assert!(cap.at_once, "{cap:?}");
    assert_eq!(
        offer(cap, &page.said.latest().answers, &page.engine.tools()),
        Offer::Change
    );

    page.ask("first").await?;
    assert_eq!(page.capped_at(1000).await?.used, EACH);

    // Lowered: made without a word, and the count under the message box
    // is against the new cap.
    page.change(CAP, "500", Keep::ThisRun);
    let view = page.answered().await?;
    assert_eq!(
        view.asked.map(|asked| asked.standing),
        Some(Standing::Made { note: None })
    );
    page.holds(CAP, "500").await?;
    let stands = page.capped_at(500).await?;
    assert_eq!(stands.used, EACH);
    assert!(!stands.reached());
    assert_eq!(rig.written()?, before);

    // Lowered below what this run has used: the cap is reached, and the
    // engine refuses the next message before it reaches the model.
    page.change(CAP, "30", Keep::ThisRun);
    page.holds(CAP, "30").await?;
    assert!(page.capped_at(30).await?.reached());
    page.chat.send(ChatIntent::Submit {
        text: "second".to_owned(),
    });
    said(&mut page.said, "the refused message", |view| {
        view.live.is_none() && view.settled.len() > 2
    })
    .await?;
    assert_eq!(rig.local.requests().len(), 1);

    page.engine.shutdown().await?;
    Ok(())
}

/// A cap on what one provider may spend is set, counted and named like
/// the one on all spending, and holds only that provider.
#[tokio::test(flavor = "multi_thread")]
async fn a_cap_in_dollars_on_one_provider_holds_that_provider() -> Outcome {
    let rig = Rig::spending("5.0").await?;
    let mut page = rig.open(Origin::Own).await?;
    let view = page.settings.latest();
    let cap = setting(&view, ONE_SPENDS).ok_or("no line for the cap")?;
    assert_eq!(cap.value, None);
    assert_eq!(
        offer(cap, &page.said.latest().answers, &page.engine.tools()),
        Offer::Change
    );
    page.ask("first").await?;

    // Below what the provider has spent already, which a first cap counts.
    page.change(ONE_SPENDS, "0.10", Keep::Saved);
    page.answered().await?;
    let view = said(&mut page.said, "the provider's cap", |view| {
        view.caps.dollars.contains_key("local")
    })
    .await?;
    assert_eq!(
        view.caps.dollars.get("local"),
        Some(&Dollars::exact(COSTS, Some(100_000)))
    );
    assert!(!view.spend.is_some_and(Dollars::reached));
    assert!(rig.written()?.contains("[budget.providers]"));

    // The provider's next message is refused, by that cap's name.
    page.chat.send(ChatIntent::Submit {
        text: "second".to_owned(),
    });
    let view = said(&mut page.said, "the refused message", |view| {
        view.live.is_none() && view.settled.len() > 2
    })
    .await?;
    assert_eq!(rig.local.requests().len(), 1);
    assert_eq!(view.remedies[..], [raise(ONE_SPENDS)]);

    // The other provider goes on.
    page.chat.send(ChatIntent::AnswerWith {
        provider: "other".to_owned(),
        agreed: None,
    });
    page.chat.send(ChatIntent::Submit {
        text: "third".to_owned(),
    });
    said(&mut page.said, "the other's answer", |view| {
        view.live.is_none() && view.settled.len() > 4
    })
    .await?;
    assert_eq!(rig.other.requests().len(), 1);

    page.engine.shutdown().await?;
    Ok(())
}

/// A setup without a word on caps, and a first one set on the page: what
/// was used before counts, and the engine holds the next message to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_cap_in_tokens_counts_what_was_used_before_it() -> Outcome {
    let rig = Rig {
        budget: String::new(),
        ..Rig::capped(1000).await?
    };
    let mut page = rig.open(Origin::Own).await?;
    let view = page.settings.latest();
    let cap = setting(&view, CAP).ok_or("no line for the cap")?;
    assert_eq!(cap.value, None);
    assert_eq!(
        offer(cap, &page.said.latest().answers, &page.engine.tools()),
        Offer::Change
    );
    let view = page.ask("first").await?;
    assert!(view.caps.is_empty());

    // It loosens nothing, so no word is asked for.
    page.change(CAP, "30", Keep::Saved);
    let view = page.answered().await?;
    assert!(matches!(
        view.asked.map(|asked| asked.standing),
        Some(Standing::Made { .. })
    ));
    let stands = page.capped_at(30).await?;
    assert_eq!(stands.used, EACH);
    assert!(stands.reached());
    page.chat.send(ChatIntent::Submit {
        text: "second".to_owned(),
    });
    said(&mut page.said, "the refused message", |view| {
        view.live.is_none() && view.settled.len() > 2
    })
    .await?;
    assert_eq!(rig.local.requests().len(), 1);

    page.engine.shutdown().await?;
    // The next start has the cap from the file.
    let kept = acton_ai::config::from_str(&rig.written()?)?;
    let budget = kept.budget.ok_or("no cap was saved")?;
    assert_eq!(budget.provider_tokens.get("local").copied(), Some(30));
    Ok(())
}

/// A first cap in dollars holds where every model has a price, and the
/// engine says why not where one has none.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_spend_cap_is_taken_only_where_it_would_hold() -> Outcome {
    let priced = Rig::spending("5.0").await?;
    let priced = Rig {
        budget: format!(
            "\n[providers.other.pricing]\ninput_per_mtok = 3.0\noutput_per_mtok = 15.0\n{}",
            priced
                .budget
                .split("[budget]")
                .next()
                .ok_or("no prices in the setup")?
        ),
        ..priced
    };
    let mut page = priced.open(Origin::Own).await?;
    page.ask("first").await?;
    page.change(SPEND, "$1.50", Keep::ThisRun);
    page.answered().await?;
    let stands = page.may_spend(1_500_000).await?;
    assert_eq!(stands.spent, COSTS);
    page.engine.shutdown().await?;

    let unpriced = Rig::start().await?;
    let mut page = unpriced.open(Origin::Own).await?;
    page.change(SPEND, "5", Keep::ThisRun);
    let view = page.answered().await?;
    let Some(Standing::Refused(why)) = view.asked.map(|asked| asked.standing) else {
        return Err("a cap that would not hold was taken".into());
    };
    assert!(why.contains("prices"), "{why}");
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cap_that_is_raised_waits_for_the_word_the_person_types() -> Outcome {
    let rig = Rig::capped(1000).await?;
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;

    let held = page.held("2,000").await?;

    // The keeper's word and what the change means are there to show.
    assert!(!held.word.shown().is_empty());
    assert!(!held.means.shown().is_empty());
    // Nothing is changed while it waits.
    assert_eq!(page.cap().as_deref(), Some("1000"));
    assert_eq!(page.capped_at(1000).await?.cap, 1000);

    // The person types the word, with a space after it. It goes to the
    // keeper as typed.
    let typed = format!("{} ", held.word.shown());
    page.type_word(&typed);
    assert_eq!(page.after_the_word().await?, Standing::Made { note: None });
    page.holds(CAP, "2000").await?;
    assert_eq!(page.capped_at(2000).await?.cap, 2000);
    // For this chat only: the file is as it was.
    assert_eq!(rig.written()?, before);

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spend_cap_that_is_lowered_counts_at_once_and_needs_no_word() -> Outcome {
    let rig = Rig::spending("5.0").await?;
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;

    let view = page.settings.latest();
    let cap = setting(&view, SPEND).ok_or("no spend cap")?;
    assert_eq!(
        offer(cap, &page.said.latest().answers, &page.engine.tools()),
        Offer::Change
    );

    page.ask("first").await?;
    assert_eq!(page.may_spend(5_000_000).await?.spent, COSTS);

    // Lowered: made without a word, and the figure is against the new cap.
    page.change(SPEND, "$1.50", Keep::ThisRun);
    let view = page.answered().await?;
    assert_eq!(
        view.asked.map(|asked| asked.standing),
        Some(Standing::Made { note: None })
    );
    let stands = page.may_spend(1_500_000).await?;
    assert_eq!(stands.spent, COSTS);
    assert!(!stands.reached());
    assert_eq!(rig.written()?, before);

    // Lowered below what this run has spent: the engine refuses the next
    // message before it reaches the model.
    page.change(SPEND, "0.10", Keep::ThisRun);
    assert!(page.may_spend(100_000).await?.reached());
    page.chat.send(ChatIntent::Submit {
        text: "second".to_owned(),
    });
    said(&mut page.said, "the refused message", |view| {
        view.live.is_none() && view.settled.len() > 2
    })
    .await?;
    assert_eq!(rig.local.requests().len(), 1);
    // The chat names the setting that refused it, for the window to offer.
    assert_eq!(page.said.latest().remedies[..], [raise(SPEND)]);

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_price_counts_for_what_was_used_before_and_for_the_next_answer() -> Outcome {
    let rig = Rig {
        budget: String::new(),
        ..Rig::spending("5.0").await?
    };
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;

    let view = page.settings.latest();
    let price = setting(&view, PRICE).ok_or("no price is listed")?;
    assert_eq!(price.value, None);
    assert_eq!(
        offer(price, &page.said.latest().answers, &page.engine.tools()),
        Offer::Change
    );
    assert_eq!(page.ask("first").await?.spend, None);

    // Without a cap in dollars a price holds nothing back, so it is set
    // without a word.
    page.change(PRICE, "3/15", Keep::ThisRun);
    let view = page.answered().await?;
    assert_eq!(
        view.asked.map(|asked| asked.standing),
        Some(Standing::Made { note: None })
    );
    let view = said(&mut page.said, "the count at the price", |view| {
        view.spend.is_some()
    })
    .await?;
    assert_eq!(view.spend, Some(Dollars::exact(COSTS, None)));
    // The list says what the page shows and what its fields start with.
    let view = shown(&mut page.settings, "the price", |view| {
        setting(view, PRICE).is_some_and(|entry| entry.value.is_some())
    })
    .await?;
    let price = setting(&view, PRICE).ok_or("no price is listed")?;
    assert_eq!(price.value.as_deref(), Some("3/15"));

    let view = page.ask("second").await?;
    assert_eq!(view.spend, Some(Dollars::exact(2 * COSTS, None)));
    let receipt = view.settled[3].receipt.as_ref().ok_or("no receipt")?;
    assert_eq!(receipt.bill.cost, Cost::Micros(COSTS));
    assert_eq!(rig.written()?, before);

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_price_that_goes_down_under_a_cap_waits_for_the_word_the_person_types() -> Outcome {
    let rig = Rig::spending("5.0").await?;
    let mut page = rig.open(Origin::Own).await?;
    page.ask("first").await?;
    assert_eq!(page.may_spend(5_000_000).await?.spent, COSTS);

    let held = page.held_for(PRICE, "$0.30/$1.50", Keep::Saved).await?;
    assert!(!held.word.shown().is_empty());
    assert!(!held.means.shown().is_empty());
    assert_eq!(
        page.said.latest().spend.map(|spend| spend.spent),
        Some(COSTS)
    );

    let typed = held.word.shown().to_string();
    page.type_word(&typed);
    assert!(matches!(
        page.after_the_word().await?,
        Standing::Made { .. }
    ));
    // A tenth of the price is a tenth of what was spent.
    said(&mut page.said, "the count at the price", |view| {
        view.spend.is_some_and(|spend| spend.spent == COSTS / 10)
    })
    .await?;
    let written = rig.written()?;
    assert!(written.contains("input_per_mtok = 0.3"), "{written}");
    assert!(written.contains("output_per_mtok = 1.5"), "{written}");

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_with_no_price_is_named_until_it_has_one() -> Outcome {
    // Nothing is ever asked of it: the name leads nowhere.
    let rig = Rig {
        budget: "\n[providers.far]\ntype = \"openai\"\nmodel = \"model-c\"\n\
                 base_url = \"https://models.example.invalid/v1\"\n\
                 context_window_tokens = 32000\n"
            .to_owned(),
        ..Rig::start().await?
    };
    let mut page = rig.open(Origin::Own).await?;
    assert_eq!(&*page.said.latest().unpriced, ["far"]);

    page.change("providers.far.pricing", "3/15", Keep::ThisRun);
    said(&mut page.said, "that no price is missing", |view| {
        view.unpriced.is_empty()
    })
    .await?;

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spend_cap_that_is_raised_and_saved_waits_for_the_word_the_person_types() -> Outcome {
    let rig = Rig::spending("0.20").await?;
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;
    // The first answer takes the run past its cap.
    page.ask("first").await?;
    assert!(page.may_spend(200_000).await?.reached());

    // Not an amount: nothing is asked of the keeper.
    page.change(SPEND, "2,00", Keep::Saved);
    let view = page.answered().await?;
    assert!(
        matches!(
            view.asked.map(|asked| asked.standing),
            Some(Standing::Refused(_))
        ),
        "a comma is not a point"
    );

    // Raised: held, and nothing is changed or written while it waits.
    let held = page.held_for(SPEND, "2.00", Keep::Saved).await?;
    assert!(!held.word.shown().is_empty());
    assert!(!held.means.shown().is_empty());
    assert!(page.may_spend(200_000).await?.reached());
    assert_eq!(rig.written()?, before);

    let typed = held.word.shown().to_string();
    page.type_word(&typed);
    assert!(matches!(
        page.after_the_word().await?,
        Standing::Made { .. }
    ));
    assert!(!page.may_spend(2_000_000).await?.reached());
    // Written to the app's own file, and nothing else in it is changed.
    assert_eq!(
        rig.written()?,
        before.replace("total_usd = 0.20", "total_usd = 2.0")
    );
    // So the model answers again.
    page.ask("second").await?;
    assert_eq!(rig.local.requests().len(), 2);
    assert_eq!(page.may_spend(2_000_000).await?.spent, 2 * COSTS);

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_word_that_is_not_the_keepers_changes_nothing_and_spends_the_change() -> Outcome {
    let rig = Rig::capped(1000).await?;
    let mut page = rig.open(Origin::Own).await?;

    let held = page.held("2000").await?;
    page.type_word("yes");

    let Standing::Refused(why) = page.after_the_word().await? else {
        return Err("a wrong word was not refused".into());
    };
    // The keeper's sentence, and that the change has to be asked again.
    assert!(why.starts_with("That is not the word."), "{why}");
    assert!(
        why.ends_with("Ask for the change again if you still want it."),
        "{why}"
    );
    assert_eq!(page.cap().as_deref(), Some("1000"));
    // The keeper dropped the change: its real word is too late.
    assert_eq!(page.keeper_on(&held).await?, NOT_WAITING);
    assert_eq!(page.cap().as_deref(), Some("1000"));

    // Asked again, it is held again, as another change.
    let again = page.held("2000").await?;
    assert_ne!(again.ticket(), held.ticket());

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_change_the_person_leaves_is_given_back_to_the_keeper() -> Outcome {
    let rig = Rig::capped(1000).await?;
    let mut page = rig.open(Origin::Own).await?;

    // "Leave it as it is", or the page closes.
    let held = page.held("2000").await?;
    page.changes.send(Intent::Leave);
    shown(&mut page.settings, "the change let go", |view| {
        view.asked.is_none()
    })
    .await?;
    // The page is told before the change is on its way back. The actor
    // takes the next thing it is asked only once that is sent, so its
    // answer to one says that the keeper has the change back.
    page.change(CAP, "no number", Keep::ThisRun);
    page.answered().await?;
    // The keeper no longer holds it, whoever has the word.
    assert_eq!(page.keeper_on(&held).await?, NOT_WAITING);

    // Another change asked while one is held gives the held one back.
    let held = page.held("3000").await?;
    page.change(CAP, "900", Keep::ThisRun);
    page.holds(CAP, "900").await?;
    assert_eq!(page.keeper_on(&held).await?, NOT_WAITING);
    assert_eq!(page.cap().as_deref(), Some("900"));

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_settings_actor_that_starts_again_gives_back_a_held_change() -> Outcome {
    let rig = Rig::capped(1000).await?;
    let mut page = rig.open(Origin::Own).await?;
    let held = page.held("2000").await?;

    // The actor ends and its supervisor starts another.
    let mut settings = page.engine.settings_actor();
    let previous = settings.wait_running().await?;
    let next = settings.status().generation().next();
    previous.stop().await?;
    tokio::time::timeout(PATIENCE, settings.wait_generation(next)).await??;

    // The page says the change was given back, and no word is asked for.
    let view = shown(&mut page.settings, "the change given back", |view| {
        view.asked
            .as_ref()
            .is_some_and(|asked| asked.standing == Standing::Refused(Arc::from(GIVEN_BACK)))
            && view.listing == Listing::Listed
    })
    .await?;
    assert_eq!(
        setting(&view, CAP).and_then(|cap| cap.value.as_deref()),
        Some("1000")
    );
    // The new actor has listed, which it asked for after giving the
    // change back: the keeper has heard of both.
    assert_eq!(page.keeper_on(&held).await?, NOT_WAITING);

    // And the page goes on: a word typed now is for nothing.
    page.type_word(held.word.shown());
    let held = page.held("2000").await?;
    page.type_word(held.word.shown());
    assert_eq!(page.after_the_word().await?, Standing::Made { note: None });

    page.engine.shutdown().await?;
    Ok(())
}

/// A keeper that is slow to answer a change. It hands the question for
/// the list on to the engine's keeper, answers every change after a while
/// by holding it under `ticket`, and says which changes it was given back.
#[acton_actor]
struct SlowKeeper {
    engines: Option<ActorHandle>,
    settings: Option<ActorHandle>,
    ticket: Option<SettingsTicket>,
    given_back: Option<mpsc::UnboundedSender<SettingsTicket>>,
}

/// How long the slow keeper takes, and how long the page waits for it.
const SLOW: Duration = Duration::from_millis(300);
const WAITED: Duration = Duration::from_millis(30);

fn slow_keeper(keeper: &mut ManagedActor<Idle, SlowKeeper>) {
    keeper
        .act_on::<ListSettings>(|actor, ctx| {
            let asked = actor
                .model
                .engines
                .as_ref()
                .map(|engines| ctx.new_envelope(&engines.reply_address()));
            Reply::pending(async move {
                if let Some(asked) = asked {
                    asked.send(ListSettings).await;
                }
            })
        })
        .act_on::<SettingsList>(|actor, ctx| {
            let settings = actor.model.settings.clone();
            let list = ctx.message().clone();
            Reply::pending(async move {
                if let Some(settings) = settings {
                    settings.send(list).await;
                }
            })
        })
        .mutate_on::<ChangeSettings>(|actor, ctx| {
            let reply = ctx.reply_envelope();
            let held = actor
                .model
                .ticket
                .clone()
                .map(|ticket| SettingsOutcome::Held {
                    ticket,
                    word: "raise".to_owned(),
                    means: vec!["The cap goes up.".to_owned()],
                });
            Reply::pending(async move {
                runtime::time::sleep(SLOW).await;
                if let Some(held) = held {
                    reply.send(held).await;
                }
            })
        })
        .mutate_on_sync::<WithdrawChange>(|actor, ctx| {
            if let Some(given_back) = &actor.model.given_back {
                let _ = given_back.send(ctx.message().ticket.clone());
            }
        });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_keeper_holds_after_its_time_was_up_is_given_back() -> Outcome {
    let rig = Rig::capped(1000).await?;
    let page = rig.open(Origin::Own).await?;
    let ticket = SettingsTicket::new();
    let (given_back, mut givings) = mpsc::unbounded_channel();

    // A settings actor of the test's own, which gives its keeper less
    // time than the keeper takes.
    let mut app = ActonApp::launch_async().await;
    let mut keeper = app.new_actor::<SlowKeeper>();
    let mut actor = app.new_actor::<Settings>();
    keeper.model.engines = Some(page.engine.config_keeper().clone());
    keeper.model.settings = Some(actor.handle().clone());
    keeper.model.ticket = Some(ticket.clone());
    keeper.model.given_back = Some(given_back);
    slow_keeper(&mut keeper);
    let keeper = keeper.start().await;
    let (publish, _) = watch::channel(SettingsView::default());
    settings::configure(
        &mut actor,
        &settings::Start {
            keeper,
            answer_within: WAITED,
            source: None,
            lists_tools: false,
            rule: None,
            feed: publish.clone(),
        },
    );
    let actor = actor.start().await;
    let mut feed = Feed::of(&publish);
    shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;

    actor
        .send(Intent::Change {
            key: Arc::from(CAP),
            written: Arc::from("2000"),
            keep: Keep::ThisRun,
        })
        .await;

    // The page stops waiting and says that it does not know.
    shown(&mut feed, "that no answer came", |view| {
        view.asked
            .as_ref()
            .is_some_and(|asked| asked.standing == Standing::Unknown)
    })
    .await?;
    // The keeper then holds the change. Nobody was shown its word, so
    // the change goes back to it.
    let back = tokio::time::timeout(PATIENCE, givings.recv()).await?;
    assert_eq!(back, Some(ticket));
    // And the page never asked for a word.
    assert_eq!(
        feed.latest().asked.map(|asked| asked.standing),
        Some(Standing::Unknown)
    );

    app.shutdown_all().await?;
    page.engine.shutdown().await?;
    Ok(())
}

/// The step for a message that the cap under `key` refused.
fn raise(key: &str) -> Remedy {
    Remedy::RaiseCap {
        setting: key.split('.').map(str::to_owned).collect(),
    }
}

const ROUNDS: &str = "defaults.max_tool_rounds";
const WINDOW: &str = "providers.local.context_window_tokens";
const DATE: &str = "defaults.date_in_prompt";

/// What the page offers for `key` as it stands.
fn offered(page: &mut Page, key: &str) -> Result<Offer, Box<dyn std::error::Error>> {
    let view = page.settings.latest();
    let entry = setting(&view, key).ok_or_else(|| format!("{key} is not listed"))?;
    Ok(offer(
        entry,
        &page.said.latest().answers,
        &page.engine.tools(),
    ))
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_setup_file_says_is_listed_as_from_it_whosever_it_is() -> Outcome {
    for origin in [Origin::Own, Origin::Shared] {
        let rig = Rig::start().await?;
        let mut page = rig.open(origin).await?;
        let view = shown(&mut page.settings, "the list", |view| {
            view.listing == Listing::Listed
        })
        .await?;
        let came = |key: &str| setting(&view, key).map(|entry| entry.came);
        assert_eq!(came("default_provider"), Some(Came::File), "{origin:?}");
        assert_eq!(came("providers.local.model"), Some(Came::File));
        assert_eq!(came(TEMPERATURE), Some(Came::File), "{origin:?}");
        // The file says nothing about these.
        assert_eq!(came(ROUNDS), Some(Came::Default), "{origin:?}");
        assert_eq!(came(DATE), Some(Came::Elsewhere), "{origin:?}");
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_for_now_goes_back_to_what_the_setup_file_has() -> Outcome {
    for origin in [Origin::Own, Origin::Shared] {
        let rig = Rig::start().await?;
        let mut page = rig.open(origin).await?;
        for (key, written) in [
            (TEMPERATURE, "0.2"),
            (ROUNDS, "7"),
            (WINDOW, "32,000"),
            ("context.auto_compact", "off"),
        ] {
            assert_ne!(offered(&mut page, key)?, Offer::Nothing, "{origin:?} {key}");
            let before = setting(&page.settings.latest(), key)
                .ok_or("not listed")?
                .clone();

            page.change(key, written, Keep::ThisRun);
            let view = shown(&mut page.settings, "the change", |view| {
                setting(view, key).is_some_and(|entry| entry.came == Came::ThisRun)
            })
            .await?;
            let changed = setting(&view, key).ok_or("not listed")?;
            assert_ne!(changed.shown, before.shown, "{origin:?} {key}");
            assert_eq!(back(changed), Some(Back::ToWhatItWas), "{origin:?} {key}");
            let next = changed.next.as_ref().ok_or("nothing on the next start")?;
            assert_eq!(next.shown, before.shown, "{origin:?} {key}");
            page.answered().await?;

            page.changes.send(Intent::Back {
                key: Arc::from(key),
            });
            let view = shown(&mut page.settings, "the way back", |view| {
                setting(view, key).is_some_and(|entry| entry.shown == before.shown)
            })
            .await?;
            let there = setting(&view, key).ok_or("not listed")?;
            // The change ended, and with it all there was to say about it.
            assert_eq!(there, &before, "{origin:?} {key}");
            page.answered().await?;
        }
        // None of it is in the file.
        assert_eq!(rig.written()?, rig.text());
        page.engine.shutdown().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_of_models_follows_a_changed_context_window() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;
    let mut feed = page.engine.catalog().feed;

    page.change(WINDOW, "32,000", Keep::ThisRun);
    page.answered().await?;

    let known = ContextWindow {
        tokens: 32_000,
        guessed: false,
    };
    tokio::time::timeout(PATIENCE, async {
        while feed
            .latest()
            .running
            .is_none_or(|grown| grown.windows.get("local") != Some(&known))
        {
            if !feed.changed().await {
                return Err("the catalog stopped");
            }
        }
        Ok(())
    })
    .await??;
    // The other model has the window it had.
    let windows = feed.latest().running.ok_or("nothing runs")?.windows;
    assert!(windows.get("other").is_some_and(|window| window.guessed));
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_read_as_a_chat_opens_is_saved_and_counts_in_the_next_one() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;
    assert!(page.engine.tells_the_date());

    for (key, written) in [
        (DATE, "off"),
        ("cli.record_chat_max_mb", "0"),
        ("cli.keep_changes", "off"),
        ("cli.keep_changes_max_mb", "50"),
        ("cli.notify", "off"),
        ("providers.local.max_tokens", "900"),
    ] {
        assert_ne!(offered(&mut page, key)?, Offer::Nothing, "{key}");
        page.change(key, written, Keep::ThisRun);
        let refused = Standing::Refused(Arc::from(READ_AT_A_START));
        shown(&mut page.settings, "that it has to be saved", |view| {
            let asked = view.asked.as_ref();
            asked.is_some_and(|asked| &*asked.key == key && asked.standing == refused)
        })
        .await?;

        page.change(key, written, Keep::Saved);
        let view = shown(&mut page.settings, "the saved change", |view| {
            view.record.iter().any(|change| &*change.key == key)
                && view
                    .asked
                    .as_ref()
                    .is_some_and(|asked| matches!(asked.standing, Standing::Made { .. }))
        })
        .await?;
        assert!(view.record.iter().all(|change| change.kept == Kept::Saved));
    }
    // The chat that is open goes on with what it started with.
    assert!(page.engine.tells_the_date());
    page.engine.shutdown().await?;

    let file = rig.file();
    let written = rig.written()?;
    let setup = setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(|problem| format!("{problem:?}"))?;
    assert_eq!(setup::records_limit(&setup.config), Some(0), "{written}");
    assert_eq!(setup::copies_limit(&setup.config), None, "{written}");
    assert!(!setup::calls_back(&setup.config), "{written}");
    let Opened { engine, .. } = engine::open_signed(
        Some(setup),
        &Remembered::default(),
        None,
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    assert!(!engine.tells_the_date(), "{written}");
    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_value_is_taken_out_of_the_apps_own_file_to_go_back() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Own).await?;
    let before = setting(&page.settings.latest(), ROUNDS)
        .ok_or("not listed")?
        .clone();
    assert_eq!(back(&before), None);

    page.change(ROUNDS, "7", Keep::Saved);
    let view = shown(&mut page.settings, "the saved change", |view| {
        setting(view, ROUNDS).is_some_and(|entry| entry.came == Came::File)
    })
    .await?;
    assert!(rig.written()?.contains("max_tool_rounds = 7"));
    let saved = setting(&view, ROUNDS).ok_or("not listed")?;
    assert_eq!(back(saved), Some(Back::ToTheDefault));
    page.answered().await?;

    page.changes.send(Intent::Back {
        key: Arc::from(ROUNDS),
    });
    let view = shown(&mut page.settings, "the default", |view| {
        setting(view, ROUNDS).is_some_and(|entry| entry.came == Came::Default)
    })
    .await?;
    assert_eq!(
        setting(&view, ROUNDS).map(|entry| &entry.shown),
        Some(&before.shown)
    );
    assert!(!rig.written()?.contains("max_tool_rounds"));
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cap_in_tokens_is_taken_out_of_the_file_once_the_person_typed_the_word() -> Outcome {
    let rig = Rig {
        budget: format!("\n[budget.provider_tokens]\nlocal = {EACH}\nother = 900\n"),
        ..Rig::capped(EACH).await?
    };
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;
    page.ask("first").await?;
    assert!(page.capped_at(EACH).await?.reached());

    // Left as it is, the cap stands and the file has it.
    let held = page.taking_away(CAP).await?;
    assert!(!held.means.shown().is_empty());
    page.changes.send(Intent::Leave);
    shown(&mut page.settings, "nothing asked", |view| {
        view.asked.is_none()
    })
    .await?;
    assert_eq!(page.cap(), Some(EACH.to_string()));
    assert_eq!(rig.written()?, before);

    let held = page.taking_away(CAP).await?;
    assert_eq!(rig.written()?, before);
    let typed = held.word.shown().to_string();
    page.type_word(&typed);
    assert!(matches!(
        page.after_the_word().await?,
        Standing::Made { .. }
    ));
    said(&mut page.said, "no cap", |view| {
        view.caps.get("local").is_none()
    })
    .await?;
    assert_eq!(page.cap(), None);
    let written = rig.written()?;
    assert_eq!(written, before.replace("local = 40\n", ""));

    // The model the cap had stopped answers again.
    page.ask("second").await?;
    assert_eq!(rig.local.requests().len(), 2);
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spend_cap_is_taken_out_of_the_file_once_the_person_typed_the_word() -> Outcome {
    let rig = Rig {
        budget: format!("{PRICES}\n[budget]\ntotal_usd = 0.20\n"),
        ..Rig::spending("0.20").await?
    };
    let mut page = rig.open(Origin::Own).await?;
    let before = rig.written()?;
    page.ask("first").await?;
    assert!(page.may_spend(200_000).await?.reached());

    let held = page.taking_away(SPEND).await?;
    assert_eq!(rig.written()?, before);
    let typed = held.word.shown().to_string();
    page.type_word(&typed);
    assert!(matches!(
        page.after_the_word().await?,
        Standing::Made { .. }
    ));
    // What was spent is still told, against nothing.
    let view = said(&mut page.said, "no spend cap", |view| {
        view.spend.is_some_and(|spend| spend.cap.is_none())
    })
    .await?;
    assert_eq!(view.spend.map(|spend| spend.spent), Some(COSTS));
    // It was all the section had, so the section goes with it.
    let written = rig.written()?;
    assert!(!written.contains("budget"), "{written}");
    assert!(written.contains(PRICES.trim()), "{written}");
    page.ask("second").await?;
    assert_eq!(rig.local.requests().len(), 2);
    page.engine.shutdown().await?;
    Ok(())
}

/// The engine refuses a section on caps that has other keys and no cap.
/// What it says is on the page, and nothing is changed.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_cap_stays_while_the_file_says_something_else_about_caps() -> Outcome {
    let rig = Rig::spending("5.0").await?;
    let mut page = rig.open(Origin::Own).await?;
    page.changes.send(Intent::Back {
        key: Arc::from(SPEND),
    });
    let view = page.answered().await?;
    let Some(Standing::Refused(why)) = view.asked.map(|asked| asked.standing) else {
        return Err("the engine took a section without a cap".into());
    };
    assert!(why.contains("the last cap"), "{why}");
    assert!(why.contains("allow_unpriced"), "{why}");
    assert_eq!(rig.written()?, rig.text());
    assert_eq!(page.may_spend(5_000_000).await?.spent, 0);
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_price_is_taken_away_only_where_no_cap_needs_it() -> Outcome {
    // Under a cap in dollars the engine says why not.
    let rig = Rig {
        budget: format!("{PRICES}\n[budget]\ntotal_usd = 5.0\n"),
        ..Rig::start().await?
    };
    let mut page = rig.open(Origin::Own).await?;
    page.changes.send(Intent::Back {
        key: Arc::from(PRICE),
    });
    let view = page.answered().await?;
    let Some(Standing::Refused(why)) = view.asked.map(|asked| asked.standing) else {
        return Err("a price the cap needs was not kept".into());
    };
    assert!(why.contains("local"), "{why}");
    assert_eq!(rig.written()?, rig.text());
    page.engine.shutdown().await?;

    // With no cap nothing is loosened, so no word is asked for. What the
    // file says of cached input goes with the rest of the price.
    let rig = Rig {
        budget: PRICES.to_owned(),
        ..Rig::start().await?
    };
    let mut page = rig.open(Origin::Own).await?;
    page.changes.send(Intent::Back {
        key: Arc::from(PRICE),
    });
    let view = page.answered().await?;
    let standing = view.asked.map(|asked| asked.standing);
    assert!(
        matches!(standing, Some(Standing::Made { .. })),
        "{standing:?}"
    );
    shown(&mut page.settings, "no price", |view| {
        setting(view, PRICE).is_some_and(|entry| entry.value.is_none() && back(entry).is_none())
    })
    .await?;
    let written = rig.written()?;
    assert!(!written.contains("cache_read_per_mtok"), "{written}");
    assert!(written.contains("[providers.other.pricing]"), "{written}");
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cap_of_the_commands_file_is_not_taken_out_of_it() -> Outcome {
    let rig = Rig::capped(1000).await?;
    let mut page = rig.open(Origin::Shared).await?;
    let view = page.settings.latest();
    assert_eq!(setting(&view, CAP).ok_or("not listed").map(back)?, None);
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_file_of_the_apps_own_what_is_read_as_a_chat_opens_is_only_shown() -> Outcome {
    let rig = Rig::start().await?;
    let mut page = rig.open(Origin::Shared).await?;
    for key in [
        DATE,
        "cli.record_chat_max_mb",
        "cli.keep_changes",
        "cli.notify",
        "providers.local.max_tokens",
    ] {
        assert_eq!(offered(&mut page, key)?, Offer::Nothing, "{key}");
    }
    // What a running chat takes can be changed for now.
    for key in [ROUNDS, WINDOW, "context.auto_compact"] {
        assert_ne!(offered(&mut page, key)?, Offer::Nothing, "{key}");
    }
    page.engine.shutdown().await?;
    Ok(())
}
