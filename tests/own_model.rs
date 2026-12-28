//! What a chat keeps for itself, through the real engine, the real actors
//! and a real file of chats, with no window.
//!
//! The test stands where the window stands: it starts an engine on a chat
//! of the library, ends it, and opens the chat again in another engine. The
//! models are servers of the test's own on this machine. What a request
//! carried is the witness, and which of the two got it.

use std::path::Path;
use std::time::Duration;

use acton_ai::approval::SETTINGS_TOOL;
use acton_ai::config::conversation::{ConversationSettings, Finds, OpensOn};
use acton_ai::facade::ActonAI;
use acton_ai::llm::ReasoningEffort;
use acton_ai_desktop::account::{Choice, Effort, Remembered};
use acton_ai_desktop::between::{Agreed, Between, Goes};
use acton_ai_desktop::bridge::{Feed, Intents};
use acton_ai_desktop::chat::{ChatView, Intent, Verdict};
use acton_ai_desktop::engine::{self, Carried, Engine, Opened};
use acton_ai_desktop::library::{self, ChatId, Closing, LibraryBridge, LibraryIntent, Place};
use acton_ai_desktop::moving::Own;
use acton_ai_desktop::number::Finite;
use acton_ai_desktop::own_model::{self, Answering};
use acton_ai_desktop::setup::{self, Candidate, Origin, Setup};
use acton_ai_testkit::{MockServer, Round};
use serde_json::{Value, json};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// Two models on this machine, a folder for the tools, and a file of chats.
struct Rig {
    a: MockServer,
    b: MockServer,
    home: tempfile::TempDir,
    folder: tempfile::TempDir,
}

impl Rig {
    async fn start() -> Fallible<Self> {
        Self::with_a(vec![Round::text("From A.")]).await
    }

    async fn with_a(rounds: Vec<Round>) -> Fallible<Self> {
        Ok(Self {
            a: MockServer::start_looping(rounds).await,
            b: MockServer::start_looping(vec![Round::text("From B.")]).await,
            home: tempfile::tempdir()?,
            folder: tempfile::tempdir()?,
        })
    }

    fn library(&self) -> (LibraryBridge, Closing) {
        let file = self.home.path().join("chats.db");
        library::begin(Place::File(file), &tokio::runtime::Handle::current())
    }

    /// The app's own setup file with those of the two models it `names`.
    fn setup(&self, names: &[&str]) -> Fallible<Setup> {
        let providers: String = [(&self.a, "a", "model-a"), (&self.b, "b", "model-b")]
            .into_iter()
            .filter(|(_, name, _)| names.contains(name))
            .map(|(server, name, model)| server.provider_toml(name, model) + "\n")
            .collect();
        let first = names.first().ok_or("a setup names a model")?;
        let text =
            format!("default_provider = \"{first}\"\n\n{providers}\n[sandbox]\nenabled = false\n");
        written(self.home.path(), &text)
    }

    /// An engine on a setup that names those models, for `carried`, where
    /// the person picked `last` most recently.
    async fn open(&self, names: &[&str], last: &Remembered, carried: Carried) -> Fallible<Page> {
        let folder = Ok(self.folder.path().canonicalize()?);
        let setup = Some(self.setup(names)?);
        let opened = engine::open_signed(setup, last, None, folder, Some(carried)).await;
        let Opened {
            engine,
            bridge,
            gone,
            ..
        } = opened.map_err(|problem| format!("{problem:?}"))?;
        Ok(Page {
            engine,
            chat: bridge.intents,
            feed: bridge.feed,
            gone,
        })
    }
}

fn written(folder: &Path, text: &str) -> Fallible<Setup> {
    let file = folder.join("own.toml");
    std::fs::write(&file, text)?;
    let own = Candidate {
        origin: Origin::Own,
        file,
    };
    Ok(setup::read(&[own]).map_err(|problem| format!("{problem:?}"))?)
}

/// What a window holds of a running engine.
struct Page {
    engine: Engine,
    chat: Intents,
    feed: Feed,
    gone: Option<String>,
}

impl Page {
    async fn until(&mut self, what: &str, seen: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
        let waited = tokio::time::timeout(PATIENCE, async {
            loop {
                let view = self.feed.latest();
                if seen(&view) {
                    return Some(view);
                }
                if !self.feed.changed().await {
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

    async fn asks(&mut self, text: &str) -> Fallible<ChatView> {
        let rows = self.feed.latest().settled.len() + 2;
        self.chat.send(Intent::Submit {
            text: text.to_owned(),
        });
        self.until("the answer", |view| {
            view.live.is_none() && view.settled.len() == rows
        })
        .await
    }

    fn picks(&self, provider: &str) {
        self.chat.send(Intent::AnswerWith {
            provider: provider.to_owned(),
        });
    }

    /// Who answers the chat, and at which effort.
    fn answers(&mut self) -> (String, Effort) {
        let answers = self.feed.latest().answers;
        (answers.provider.to_string(), answers.effort)
    }
}

fn last(name: &str, effort: Effort) -> Remembered {
    let choice = Choice::Provider {
        name: name.to_owned(),
        further: None,
    };
    Remembered { choice, effort }
}

/// A chat of `window` that nothing was said in.
fn new_chat(window: &LibraryBridge) -> Carried {
    Carried {
        saved: Some(window.shelf.new_chat(None)),
        ..Carried::default()
    }
}

/// The saved chat `id`, as the list opens it.
async fn saved(window: &LibraryBridge, id: &ChatId) -> Fallible<Carried> {
    let mut feed = window.feed.clone();
    window.intents.send(LibraryIntent::Refresh);
    let listed = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if let Some(chat) = view.chats.iter().find(|chat| chat.id == *id) {
                return Some(chat.clone());
            }
            if !feed.changed().await {
                return None;
            }
        }
    });
    let listed = listed.await?.ok_or("the library stopped")?;
    let reopened = window.shelf.open(&listed).await;
    Ok(Carried::from(reopened.map_err(|why| format!("{why:?}"))?))
}

fn id_of(page: &Page) -> Fallible<ChatId> {
    Ok(page.engine.chat().ok_or("the chat is not saved")?.clone())
}

fn sent_last(server: &MockServer) -> Fallible<Value> {
    Ok(server.requests().pop().ok_or("nothing was sent")?)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_opened_again_has_the_model_and_the_effort_picked_in_it() -> Outcome {
    let rig = Rig::start().await?;
    let (window, closing) = rig.library();

    let mut page = rig
        .open(&["a", "b"], &Remembered::default(), new_chat(&window))
        .await?;
    page.asks("one").await?;
    page.picks("b");
    page.chat.send(Intent::Reason {
        effort: Some(ReasoningEffort::High),
    });
    page.asks("two").await?;
    let id = id_of(&page)?;
    page.engine.shutdown().await?;
    closing.close().await;

    // The next start of the app, after another pick in another chat.
    let (window, closing) = rig.library();
    let picked = last("a", Some(ReasoningEffort::Low));
    let mut page = rig
        .open(&["a", "b"], &picked, saved(&window, &id).await?)
        .await?;
    assert_eq!(page.gone, None);
    let own = ("b".to_owned(), Some(ReasoningEffort::High));
    assert_eq!(page.answers(), own);
    page.asks("three").await?;
    assert_eq!(rig.b.request_count(), 2);
    assert_eq!(sent_last(&rig.b)?["reasoning_effort"], "high");
    page.engine.shutdown().await?;

    // A new chat starts with the last pick.
    let mut page = rig.open(&["a", "b"], &picked, new_chat(&window)).await?;
    let picked = ("a".to_owned(), Some(ReasoningEffort::Low));
    assert_eq!(page.answers(), picked);
    page.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_keeps_what_it_was_started_with_when_another_is_picked_elsewhere() -> Outcome {
    let rig = Rig::start().await?;
    let (window, closing) = rig.library();

    // Nothing is picked in it: it was started with the last pick.
    let first = last("b", Some(ReasoningEffort::Low));
    let mut page = rig.open(&["a", "b"], &first, new_chat(&window)).await?;
    page.asks("one").await?;
    let id = id_of(&page)?;
    page.engine.shutdown().await?;

    let later = last("a", None);
    let mut page = rig
        .open(&["a", "b"], &later, saved(&window, &id).await?)
        .await?;
    let own = ("b".to_owned(), Some(ReasoningEffort::Low));
    assert_eq!(page.answers(), own);
    page.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_model_is_gone_says_so_and_keeps_it_until_the_person_picks() -> Outcome {
    let rig = Rig::start().await?;
    let (window, closing) = rig.library();
    let mut page = rig
        .open(&["a", "b"], &last("b", None), new_chat(&window))
        .await?;
    page.asks("one").await?;
    let id = id_of(&page)?;
    page.engine.shutdown().await?;

    // Opened and left again without a pick, twice over.
    for _ in 0..2 {
        let mut page = rig
            .open(&["a"], &last("a", None), saved(&window, &id).await?)
            .await?;
        assert_eq!(page.gone.as_deref(), Some("b"));
        assert_eq!(page.answers().0, "a");
        page.engine.shutdown().await?;
    }
    assert_eq!(rig.a.request_count(), 0);

    // It is back in the setup, and answers as if nothing had been.
    let page = rig
        .open(&["a", "b"], &last("a", None), saved(&window, &id).await?)
        .await?;
    assert_eq!(page.gone, None);
    page.engine.shutdown().await?;

    // Gone again, and the person says what answers from now on.
    let mut page = rig
        .open(&["a"], &last("a", None), saved(&window, &id).await?)
        .await?;
    page.picks("a");
    page.asks("two").await?;
    page.engine.shutdown().await?;
    let mut page = rig
        .open(&["a", "b"], &last("b", None), saved(&window, &id).await?)
        .await?;
    assert_eq!(
        (page.gone.clone(), page.answers().0),
        (None, "a".to_owned())
    );
    page.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_to_a_temperature_stays_with_the_chat_until_the_person_takes_it_back() -> Outcome {
    let proposes = Round::tool_call(
        "call_1",
        SETTINGS_TOOL,
        json!({ "propose": { "setting": "temperature", "value": 0.25, "reason": "Steadier." } }),
    );
    let rig = Rig::with_a(vec![proposes, Round::text("Done.")]).await?;
    let (window, closing) = rig.library();
    let names = ["a", "b"];

    let mut page = rig
        .open(&names, &Remembered::default(), new_chat(&window))
        .await?;
    page.chat.send(Intent::Submit {
        text: "be steady".to_owned(),
    });
    let open = |view: &ChatView| {
        let live = view.live.as_ref()?;
        live.proposal.clone().filter(|proposal| proposal.open)
    };
    let view = page
        .until("the proposal", |view| open(view).is_some())
        .await?;
    let asked = open(&view).ok_or("no proposal")?;
    page.chat.send(Intent::Judge {
        proposal: asked.id,
        verdict: Verdict::ForNow,
    });
    let view = page
        .until("the answer", |view| {
            view.live.is_none() && view.settled.len() == 2
        })
        .await?;
    assert_eq!(view.answers.temperature, Finite::new(0.25));
    let id = id_of(&page)?;
    page.engine.shutdown().await?;

    // It goes along to the model the person picks behind another engine.
    let carried = saved(&window, &id).await?.for_another_model();
    let mut page = rig.open(&names, &last("b", None), carried).await?;
    assert_eq!(page.answers().0, "b");
    page.asks("two").await?;
    assert_eq!(sent_last(&rig.b)?["temperature"], 0.25);

    page.chat.send(Intent::Vary { temperature: None });
    let view = page.asks("three").await?;
    assert_eq!(view.answers.temperature, None);
    assert_eq!(sent_last(&rig.b)?.get("temperature"), None);
    page.engine.shutdown().await?;

    let mut page = rig
        .open(&names, &Remembered::default(), saved(&window, &id).await?)
        .await?;
    let answers = page.feed.latest().answers;
    assert_eq!((&*answers.provider, answers.temperature), ("b", None));
    page.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// What a new chat keeps is put together in the app, in the engine's saved
/// form. The engine reads each part of it back: the model, where it runs,
/// the effort, and the temperature the chat had. A part it calls by another
/// name some day is missing here.
#[tokio::test(flavor = "multi_thread")]
async fn the_engine_reads_back_all_that_a_new_chat_keeps() -> Outcome {
    // Nothing is asked of it, so nothing is sent to that address.
    let config = acton_ai::config::from_str(
        "default_provider = \"far\"\n\n[providers.far]\ntype = \"openai\"\nmodel = \"large\"\n\
         base_url = \"https://api.example.com/v1\"\ncontext_window_tokens = 8000\n",
    )?;
    let records = tempfile::tempdir()?;
    let ai = ActonAI::builder()
        .app_name("own-model")
        .config_records_in(records.path())
        .apply_config(config)?
        .launch()
        .await?;
    let far = ai.provider_info("far").ok_or("no such provider")?;

    let before = ConversationSettings::read(Some(&json!({ "temperature": 0.25 }).to_string()));
    let high = Some(ReasoningEffort::High);
    let saved = |hosted_at| {
        let answering = Answering {
            name: "far",
            hosted_at,
        };
        let new = own_model::opened_with(&before, &answering, high, false);
        ConversationSettings::read(new.written().as_deref())
    };
    let read = saved(far.location.hosted_host());
    assert_eq!(
        read.opens_on(&Finds::new(std::slice::from_ref(&far))),
        OpensOn::Chosen("far".to_owned())
    );
    assert_eq!(read.sampling().reasoning_effort, high);
    assert_eq!(read.sampling().temperature, Some(0.25));
    // The engine goes on there unasked only where it reads the same place.
    assert!(read.agreed_to(&far));
    assert!(!saved(Some("elsewhere.example.com")).agreed_to(&far));
    assert!(!saved(None).agreed_to(&far));

    ai.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_chat_gives_up_for_a_model_is_gone_only_once_that_has_started() -> Outcome {
    let rig = Rig::start().await?;
    let (window, closing) = rig.library();
    let high = Some(ReasoningEffort::High);
    let mut page = rig
        .open(&["a", "b"], &last("b", high), new_chat(&window))
        .await?;
    page.chat.send(Intent::Vary {
        temperature: Finite::new(0.2),
    });
    page.asks("one").await?;
    let id = id_of(&page)?;
    let own = Own {
        effort: high,
        temperature: Finite::new(0.2),
    };

    // Nobody is signed in, so the plan's model does not start.
    let plan = Choice::Plan {
        model: "small".to_owned(),
    };
    let agreed = Agreed {
        choice: plan.clone(),
        gives_up: own,
    };
    let mut between = Between::new(page.engine.carried(), Some(agreed));
    page.engine.shutdown().await?;
    let Goes { chat, effort } = between.goes_to(&plan, high);
    assert_eq!(effort, None);
    let picked = Remembered {
        choice: plan,
        effort,
    };
    assert!(rig.open(&["a", "b"], &picked, chat).await.is_err());

    // The one that is picked next gets the chat as it was.
    let picked = last("a", None);
    let Goes { chat, effort } = between.goes_to(&picked.choice, high);
    let mut page = rig
        .open(&["a", "b"], &Remembered { effort, ..picked }, chat)
        .await?;
    assert_eq!(page.answers(), ("a".to_owned(), high));
    page.asks("two").await?;
    let sent = sent_last(&rig.a)?;
    assert_eq!(sent["reasoning_effort"], "high");
    assert_eq!(sent["temperature"], 0.2);

    // A model that does start has the chat without them, and so has the
    // chat when it is opened again.
    let picked = last("b", None);
    let agreed = Agreed {
        choice: picked.choice.clone(),
        gives_up: own,
    };
    let mut between = Between::new(page.engine.carried(), Some(agreed));
    page.engine.shutdown().await?;
    let Goes { chat, effort } = between.goes_to(&picked.choice, high);
    let mut page = rig
        .open(&["a", "b"], &Remembered { effort, ..picked }, chat)
        .await?;
    page.asks("three").await?;
    let sent = sent_last(&rig.b)?;
    assert!(sent.get("reasoning_effort").is_none(), "{sent}");
    assert!(sent.get("temperature").is_none(), "{sent}");
    page.engine.shutdown().await?;
    let mut page = rig
        .open(&["a", "b"], &last("a", high), saved(&window, &id).await?)
        .await?;
    assert_eq!(page.answers(), ("b".to_owned(), None));
    page.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}
