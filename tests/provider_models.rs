//! Every model a provider has, and one more of them answering, through the
//! real engine and the real actors, with no window.
//!
//! The test stands where the window stands. The provider is a server of
//! the test's own on this machine, which says which models it has and
//! records every request it gets.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai_desktop::account::{Choice, Further, Remembered};
use acton_ai_desktop::bridge::{Bridge, Feed};
use acton_ai_desktop::catalog::{self, Catalog, Keeping, Typed, Wanted};
use acton_ai_desktop::chat::{ChatView, Intent};
use acton_ai_desktop::engine::{self, Opened};
use acton_ai_desktop::models::Place;
use acton_ai_desktop::settings::SettingsView;
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::trust::NoFolder;
use acton_ai_testkit::{MockServer, Round};

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// Waits until the models look the way `seen` says.
async fn shown(
    feed: &mut catalog::Feed,
    what: &str,
    seen: impl Fn(&Catalog) -> bool,
) -> Result<Catalog, Box<dyn std::error::Error>> {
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
        Ok(None) => Err(format!("the catalog stopped before {what}").into()),
        Err(_) => Err(format!("the catalog never showed {what}: {:?}", feed.latest()).into()),
    }
}

/// Waits for the answer to the chat's first question.
async fn answered(feed: &mut Feed) -> Result<ChatView, Box<dyn std::error::Error>> {
    let waited = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if view.live.is_none() && view.settled.len() == 2 {
                return Some(view);
            }
            if !feed.changed().await {
                return None;
            }
        }
    })
    .await?;
    waited.ok_or_else(|| "the chat stopped before the answer".into())
}

/// A provider with these models, and a setup file that names one of them.
struct Lab {
    server: MockServer,
    folder: tempfile::TempDir,
    origin: Origin,
}

impl Lab {
    async fn start(origin: Origin, answers: &[&str], models: &[&str]) -> std::io::Result<Self> {
        let script = answers.iter().map(|text| Round::text(text)).collect();
        let lab = Self {
            server: MockServer::start_with_models(script, models).await,
            folder: tempfile::tempdir()?,
            origin,
        };
        std::fs::write(lab.file(), lab.server.provider_toml("local", "main"))?;
        Ok(lab)
    }

    fn file(&self) -> PathBuf {
        self.folder.path().join("setup.toml")
    }

    /// The engine on what the file says now, answering with what was
    /// `picked`.
    async fn open(&self, picked: &Remembered) -> Result<Opened, Box<dyn std::error::Error>> {
        let setup = setup::read(&[Candidate {
            origin: self.origin,
            file: self.file(),
        }])
        .map_err(|problem| format!("{problem:?}"))?;
        engine::open_signed(Some(setup), picked, None, Err(NoFolder::Home), None)
            .await
            .map_err(|problem| format!("{problem:?}").into())
    }
}

fn wanted(model: &str) -> Wanted {
    Wanted {
        provider: Arc::from("local"),
        model: Arc::from(model),
    }
}

/// Whether the settings page has `value` for `key`.
fn has(view: &SettingsView, key: &str, value: &str) -> bool {
    let mut entries = view.entries.iter().filter(|entry| &*entry.key == key);
    entries.any(|entry| entry.value.as_deref() == Some(value))
}

/// The models of the only provider that the engine does not have.
fn more(view: &Catalog) -> Vec<&str> {
    view.services
        .first()
        .map(|service| view.more(service).map(|model| &*model.name).collect())
        .unwrap_or_default()
}

fn read(file: &Path) -> std::io::Result<String> {
    std::fs::read_to_string(file)
}

/// The whole way: the list is asked for, a model of it joins the engine
/// that runs, the chat goes to it, and the next start has it.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_the_setup_does_not_name_answers_and_is_there_at_the_next_start() -> Outcome {
    let models = ["main", "vendor/big:2", "small"];
    let lab = Lab::start(Origin::Own, &["From big.", "Again."], &models).await?;
    let opened = lab.open(&Remembered::default()).await?;
    let catalog::Bridge { intents, mut feed } = opened.engine.catalog();

    // Nobody is asked before the list is opened.
    let view = shown(&mut feed, "what the engine has", |view| {
        view.running.is_some()
    })
    .await?;
    assert_eq!(view.services.len(), 1);
    assert_eq!(view.services[0].at, None);

    intents.send(catalog::Intent::Look);
    let view = shown(&mut feed, "the list", |view| view.services[0].at.is_some()).await?;
    assert_eq!(more(&view), ["vendor/big:2", "small"]);

    intents.send(catalog::Intent::Add {
        ask: 1,
        wanted: wanted("vendor/big:2"),
    });
    let view = shown(&mut feed, "the model", |view| view.came.is_some()).await?;
    let came = view.came.as_ref().ok_or("nothing came")?;
    let name = &came.outcome.as_ref().map_err(ToString::to_string)?.name;
    assert_eq!(&**name, "local/vendor/big:2");
    // A window that is told that it came finds it among the engine's.
    let running = view.running.as_ref().ok_or("no list")?;
    assert!(running.providers.contains(&**name));
    let offer = running
        .offers
        .iter()
        .find(|offer| offer.provider == **name)
        .ok_or("no offer")?;
    assert_eq!(offer.model, "vendor/big:2");
    assert_eq!(offer.place, Place::Here);
    assert_eq!(more(&view), ["small"]);
    // It is not written before the person has it answer.
    assert_eq!(view.joined[name].1, Keeping::NotYet);
    let before = read(&lab.file())?;
    assert!(!before.contains("vendor/big"), "{before}");

    let Bridge {
        intents: chat,
        feed: mut turns,
    } = opened.bridge;
    chat.send(Intent::AnswerWith {
        provider: name.to_string(),
        agreed: None,
    });
    intents.send(catalog::Intent::Used {
        name: Arc::clone(name),
    });
    chat.send(Intent::Submit {
        text: "first".to_owned(),
    });
    let view = answered(&mut turns).await?;
    assert_eq!(&*view.answers.provider, "local/vendor/big:2");
    assert_eq!(&*view.answers.model, "vendor/big:2");
    assert_eq!(lab.server.requests()[0]["model"], "vendor/big:2");

    shown(&mut feed, "that it was written", |view| {
        view.joined[name].1 == Keeping::Written
    })
    .await?;
    opened.engine.shutdown().await?;

    let opened = lab
        .open(&Remembered {
            choice: Choice::Provider {
                name: name.to_string(),
                further: Some(Further {
                    provider: "local".to_owned(),
                    model: "vendor/big:2".to_owned(),
                }),
            },
            effort: None,
        })
        .await?;
    assert_eq!(opened.using.model, "vendor/big:2");
    let Bridge {
        intents: chat,
        feed: mut turns,
    } = opened.bridge;
    chat.send(Intent::Submit {
        text: "second".to_owned(),
    });
    answered(&mut turns).await?;
    assert_eq!(lab.server.requests()[1]["model"], "vendor/big:2");
    opened.engine.shutdown().await?;
    Ok(())
}

/// A model that was picked is there again behind the next engine, although
/// the `acton-ai` command's file does not name it. The start does not wait
/// for it, and the file stays as it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_picked_model_joins_again_where_the_file_is_the_commands() -> Outcome {
    let lab = Lab::start(Origin::Shared, &["From small."], &["main", "small"]).await?;
    let before = read(&lab.file())?;
    let picked = |model: &str| Remembered {
        choice: Choice::Provider {
            name: format!("local/{model}"),
            further: Some(Further {
                provider: "local".to_owned(),
                model: model.to_owned(),
            }),
        },
        effort: None,
    };

    let opened = lab.open(&picked("small")).await?;
    assert_eq!(opened.using.model, "main");
    let again = opened.joins_again.ok_or("nothing joins again")?;
    assert_eq!(again, wanted("small"));

    // What is sent before it is there waits for it.
    let Bridge {
        intents: chat,
        feed: mut turns,
    } = opened.bridge;
    chat.send(Intent::Pause);
    chat.send(Intent::Submit {
        text: "first".to_owned(),
    });
    let catalog::Bridge { intents, mut feed } = opened.engine.catalog();
    intents.send(catalog::Intent::Add {
        ask: 1,
        wanted: again,
    });
    let view = shown(&mut feed, "the model", |view| view.came.is_some()).await?;
    let came = view.came.as_ref().ok_or("nothing came")?;
    let name = &came.outcome.as_ref().map_err(ToString::to_string)?.name;
    assert_eq!(view.joined[name].1, Keeping::OnlyNow(None));
    assert!(lab.server.requests().is_empty());
    chat.send(Intent::AnswerWith {
        provider: name.to_string(),
        agreed: None,
    });
    chat.send(Intent::GoOn);
    answered(&mut turns).await?;
    assert_eq!(lab.server.requests()[0]["model"], "small");
    opened.engine.shutdown().await?;
    assert_eq!(read(&lab.file())?, before);

    // With no such pick, nothing is asked for.
    let opened = lab.open(&Remembered::default()).await?;
    assert_eq!(opened.joins_again, None);
    opened.engine.shutdown().await?;
    Ok(())
}

/// The file of the `acton-ai` command is read and never written: a model
/// that joined from it is there until the engine stops.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_is_never_written_to_the_commands_own_file() -> Outcome {
    let lab = Lab::start(Origin::Shared, &["From small."], &["main", "small"]).await?;
    let before = read(&lab.file())?;
    let opened = lab.open(&Remembered::default()).await?;
    let catalog::Bridge { intents, mut feed } = opened.engine.catalog();
    intents.send(catalog::Intent::Add {
        ask: 1,
        wanted: wanted("small"),
    });
    let name: Arc<str> = Arc::from("local/small");
    let view = shown(&mut feed, "the model", |view| view.came.is_some()).await?;
    assert_eq!(view.joined[&name].1, Keeping::OnlyNow(None));

    let Bridge {
        intents: chat,
        feed: mut turns,
    } = opened.bridge;
    chat.send(Intent::AnswerWith {
        provider: name.to_string(),
        agreed: None,
    });
    intents.send(catalog::Intent::Used { name });
    chat.send(Intent::Submit {
        text: "first".to_owned(),
    });
    answered(&mut turns).await?;
    assert_eq!(lab.server.requests()[0]["model"], "small");
    opened.engine.shutdown().await?;
    assert_eq!(read(&lab.file())?, before);
    Ok(())
}

/// Waits for what became of the model asked for under `ask`.
async fn joined(
    feed: &mut catalog::Feed,
    ask: u64,
) -> Result<catalog::Joined, Box<dyn std::error::Error>> {
    let view = shown(feed, "what came of the name", |view| {
        view.came.as_ref().is_some_and(|came| came.ask == ask)
    })
    .await?;
    let came = view.came.ok_or("nothing came")?;
    came.outcome.map_err(|why| why.to_string().into())
}

/// A name that is on no list goes to the service as it was typed, and the
/// person hears that the service does not list it.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_is_not_on_the_list_answers_all_the_same() -> Outcome {
    let lab = Lab::start(Origin::Own, &["From hidden."], &["main", "small"]).await?;
    let opened = lab.open(&Remembered::default()).await?;
    let catalog::Bridge { intents, mut feed } = opened.engine.catalog();
    intents.send(catalog::Intent::Look);
    let view = shown(&mut feed, "the list", |view| {
        view.running.is_some() && view.services[0].at.is_some()
    })
    .await?;
    let service = &view.services[0];
    assert_eq!(
        view.typed(service, " main "),
        Typed::Runs(Arc::from("local"))
    );
    assert_eq!(view.typed(service, "small"), Typed::Listed(wanted("small")));
    let Typed::Other(hidden) = view.typed(service, "vendor/hidden:1\n") else {
        return Err("the name is on no list".into());
    };
    assert_eq!(hidden, wanted("vendor/hidden:1"));

    intents.send(catalog::Intent::Add {
        ask: 1,
        wanted: hidden,
    });
    let came = joined(&mut feed, 1).await?;
    assert_eq!(&*came.name, "local/vendor/hidden:1");
    assert_eq!(came.listed, Some(false));
    let view = feed.latest();
    assert_eq!(
        view.typed(&view.services[0], "vendor/hidden:1"),
        Typed::Runs(Arc::clone(&came.name))
    );

    let Bridge {
        intents: chat,
        feed: mut turns,
    } = opened.bridge;
    chat.send(Intent::AnswerWith {
        provider: came.name.to_string(),
        agreed: None,
    });
    chat.send(Intent::Submit {
        text: "first".to_owned(),
    });
    answered(&mut turns).await?;
    assert_eq!(lab.server.requests()[0]["model"], "vendor/hidden:1");
    opened.engine.shutdown().await?;
    Ok(())
}

/// A model that joined in one folder can be in the file by the time another
/// folder's engine has it answer, with settings a person gave it there.
/// They stay, and nobody is told that the model was not saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_the_file_has_by_now_is_kept_as_the_file_has_it() -> Outcome {
    let lab = Lab::start(Origin::Own, &[], &["main", "small"]).await?;
    let opened = lab.open(&Remembered::default()).await?;
    let catalog::Bridge { intents, mut feed } = opened.engine.catalog();
    intents.send(catalog::Intent::Add {
        ask: 1,
        wanted: wanted("small"),
    });
    let name = joined(&mut feed, 1).await?.name;

    let edited = format!(
        "{}\n[providers.local.models.small]\ntemperature = 0.5\n",
        read(&lab.file())?
    );
    std::fs::write(lab.file(), &edited)?;
    let mut settings = opened.engine.settings();
    tokio::time::timeout(PATIENCE, async {
        let key = "providers.local.models.small.temperature";
        while !has(&settings.latest(), key, "0.5") {
            assert!(settings.changed().await, "the settings are shown");
        }
    })
    .await?;

    intents.send(catalog::Intent::Used {
        name: Arc::clone(&name),
    });
    let view = shown(&mut feed, "whether it is saved", |view| {
        !matches!(view.joined[&name].1, Keeping::NotYet | Keeping::Writing)
    })
    .await?;
    assert_eq!(view.joined[&name].1, Keeping::Written);
    opened.engine.shutdown().await?;
    assert_eq!(read(&lab.file())?, edited);
    Ok(())
}

/// The provider's own model has its name already. Asking for it by hand
/// writes no second entry for it into the setup.
#[tokio::test(flavor = "multi_thread")]
async fn the_providers_own_model_by_name_is_not_written_again() -> Outcome {
    let lab = Lab::start(Origin::Own, &[], &["main", "small"]).await?;
    let before = read(&lab.file())?;
    let opened = lab.open(&Remembered::default()).await?;
    let catalog::Bridge { intents, mut feed } = opened.engine.catalog();
    intents.send(catalog::Intent::Add {
        ask: 1,
        wanted: wanted("main"),
    });
    let came = joined(&mut feed, 1).await?;
    assert_eq!(&*came.name, "local");
    assert!(feed.latest().joined.is_empty());
    intents.send(catalog::Intent::Used { name: came.name });

    // The engine's own refusal is the answer to what is no name.
    intents.send(catalog::Intent::Add {
        ask: 2,
        wanted: wanted(" "),
    });
    assert!(joined(&mut feed, 2).await.is_err());
    opened.engine.shutdown().await?;
    assert_eq!(read(&lab.file())?, before);
    Ok(())
}

/// A service that has no list to give leaves the reason, and the engine
/// goes on. A model's name can be typed all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_service_without_a_list_says_why() -> Outcome {
    let mut lab = Lab::start(Origin::Own, &[], &[]).await?;
    lab.server = MockServer::start(vec![Round::text("Still here.")]).await;
    std::fs::write(lab.file(), lab.server.provider_toml("local", "main"))?;
    let opened = lab.open(&Remembered::default()).await?;
    let catalog::Bridge { intents, mut feed } = opened.engine.catalog();
    intents.send(catalog::Intent::Look);
    let view = shown(&mut feed, "why", |view| view.services[0].why.is_some()).await?;
    assert!(!view.services[0].asking);
    assert_eq!(view.services[0].at, None);
    assert!(more(&view).is_empty());
    intents.send(catalog::Intent::Add {
        ask: 6,
        wanted: wanted("small"),
    });
    let came = joined(&mut feed, 6).await?;
    assert_eq!((&*came.name, came.listed), ("local/small", None));

    // A provider the engine does not have is refused, with the reason.
    intents.send(catalog::Intent::Add {
        ask: 7,
        wanted: Wanted {
            provider: Arc::from("nowhere"),
            model: Arc::from("small"),
        },
    });
    assert!(joined(&mut feed, 7).await.is_err());
    assert_eq!(feed.latest().joined.len(), 1);

    let Bridge {
        intents: chat,
        feed: mut turns,
    } = opened.bridge;
    chat.send(Intent::Submit {
        text: "first".to_owned(),
    });
    answered(&mut turns).await?;
    opened.engine.shutdown().await?;
    Ok(())
}
