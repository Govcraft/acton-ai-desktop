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
use acton_ai::config::conversation::ConversationSettings;
use acton_ai::llm::ReasoningEffort;
use acton_ai::prelude::ActorHandleInterface;
use acton_ai_desktop::account::{Choice, Effort, Further, Remembered};
use acton_ai_desktop::between::{Agreed, Between, Goes};
use acton_ai_desktop::bridge::{Feed, Intents};
use acton_ai_desktop::chat::{Answer, ApprovalId, ChatView, Consent, Intent, TakesOver, Verdict};
use acton_ai_desktop::engine::{self, Carried, Engine, Next, Opened, Source};
use acton_ai_desktop::library::{self, ChatId, Closing, LibraryBridge, LibraryIntent, Place};
use acton_ai_desktop::moving::Own;
use acton_ai_desktop::number::Finite;
use acton_ai_desktop::open_chats::{Chat, Seen, Stands};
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
        self.start_on(self.setup(names)?, last, carried).await
    }

    /// The same on this setup.
    async fn start_on(&self, setup: Setup, last: &Remembered, carried: Carried) -> Fallible<Page> {
        let folder = Ok(self.folder.path().canonicalize()?);
        let opened = engine::open_signed(Some(setup), last, None, folder, Some(carried)).await;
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
            agreed: None,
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
    Ok(page.engine.chat().ok_or("the chat is not saved")?)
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

/// A model that was one of a provider's further ones, and is the one the
/// provider is set up with now, is still the chat's own.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_finds_its_model_when_that_became_its_providers_main_one() -> Outcome {
    let rig = Rig::start().await?;
    let (window, closing) = rig.library();
    let file = |model: &str, further: &str| {
        let first = rig.a.provider_toml("a", model);
        let other = rig.b.provider_toml("b", "model-b");
        let text = format!(
            "default_provider = \"b\"\n\n{first}\n{further}\n{other}\n[sandbox]\nenabled = false\n"
        );
        written(rig.home.path(), &text)
    };
    let high = Some(ReasoningEffort::High);
    let big = Remembered {
        choice: Choice::Provider {
            name: "a/big".to_owned(),
            further: Some(Further {
                provider: "a".to_owned(),
                model: "big".to_owned(),
            }),
        },
        effort: high,
    };
    let setup = file("model-a", "[providers.a.models.big]")?;
    let mut page = rig.start_on(setup, &big, new_chat(&window)).await?;
    page.asks("one").await?;
    assert_eq!(page.answers(), ("a/big".to_owned(), high));
    let id = id_of(&page)?;
    page.engine.shutdown().await?;

    let chat = saved(&window, &id).await?;
    let mut page = rig
        .start_on(file("big", "")?, &last("b", None), chat)
        .await?;
    assert_eq!(page.gone, None);
    assert_eq!(page.answers(), ("a".to_owned(), high));
    page.asks("two").await?;
    let sent = sent_last(&rig.a)?;
    assert_eq!(
        (&sent["model"], &sent["reasoning_effort"]),
        (&json!("big"), &json!("high"))
    );
    assert_eq!(rig.b.request_count(), 0);
    page.engine.shutdown().await?;
    closing.close().await;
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

/// Waits until a chat looks the way `seen` says.
async fn shown(chat: &Chat, what: &str, seen: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
    let mut feed = chat.bridge().feed;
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
    });
    let waited = waited
        .await
        .map_err(|_| format!("the chat never showed {what}"))?;
    waited.ok_or_else(|| format!("the chat stopped before {what}").into())
}

fn question(view: &ChatView) -> Option<ApprovalId> {
    let mut tools = view.live.iter().flat_map(|live| live.tools.iter());
    tools.find_map(|tool| match &tool.consent {
        Consent::Asking { approval, open, .. } => open.then(|| approval.clone()),
        _ => None,
    })
}

/// The model that waits until the last answer is over.
fn next(provider: &str, by_itself: bool) -> Intent {
    Intent::TakeOver {
        next: Some(Box::new(TakesOver {
            agreed: None,
            provider: provider.into(),
            name: provider.into(),
            gives_up: Own::default(),
            by_itself,
        })),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_picked_in_a_chat_takes_over_there_after_the_person_has_left() -> Outcome {
    let writes = json!({ "path": "notes.txt", "content": "a note" });
    let rounds = vec![
        Round::tool_call("call-1", "write_file", writes),
        Round::text("From A."),
    ];
    let rig = Rig::with_a(rounds).await?;
    let (window, closing) = rig.library();
    let first = new_chat(&window);
    let id = first.saved.as_ref().ok_or("it is saved")?.id().clone();
    let page = rig.open(&["a", "b"], &Remembered::default(), first).await?;
    let chats = page.engine.chats();
    let front = chats.front();
    page.chat.send(Intent::Submit {
        text: "one".to_owned(),
    });
    let view = shown(&front, "the question", |view| question(view).is_some()).await?;
    let approval = question(&view).ok_or("the question is gone")?;

    // While A works they pick B, and go on to a chat that has B already.
    page.chat.send(Intent::Pause);
    page.chat.send(Intent::Submit {
        text: "two".to_owned(),
    });
    page.chat.send(next("b", true));
    let own = ConversationSettings::read(Some(r#"{"provider":"b"}"#));
    let beside = Carried {
        own,
        ..new_chat(&window)
    };
    let second = chats.open(beside).await.map_err(|why| format!("{why:?}"))?;
    assert!(chats.show(second.id()).await);
    chats.let_go(front.id(), Seen::default()).await;
    second.bridge().intents.send(Intent::Submit {
        text: "in the other".to_owned(),
    });
    shown(&second, "the answer", |view| view.settled.len() == 2).await?;
    assert_eq!(rig.b.request_count(), 1);
    let view = front.bridge().feed.latest();
    assert_eq!(&*view.answers.provider, "a", "the turn is still A's");

    // Nobody is there when A is done. B has what was sent for it.
    page.chat.send(Intent::Answer {
        approval,
        answer: Answer::Yes,
    });
    let mut now = chats.watch();
    let closed = now.wait_for(|now| now.opened(front.id()).is_none());
    drop(tokio::time::timeout(PATIENCE, closed).await??);
    assert_eq!(rig.a.request_count(), 2);
    assert_eq!(rig.b.request_count(), 2);
    let asked = sent_last(&rig.b)?;
    let last = asked["messages"]
        .as_array()
        .and_then(|said| said.last().cloned());
    assert_eq!(last.ok_or("nothing was said")?["content"], "two");

    // It has B from then on. One that another engine has waits for them.
    let mut feed = window.feed.clone();
    let listed = feed
        .latest()
        .chats
        .iter()
        .find(|chat| chat.id == id)
        .cloned();
    let listed = listed.ok_or("the chat is not in the list")?;
    let again = chats
        .open_saved(&window.shelf, &listed)
        .await
        .map_err(|why| format!("{why:?}"))?;
    let view = shown(&again, "the chat", |view| view.settled.len() == 4).await?;
    assert_eq!(&*view.answers.provider, "b");
    assert_eq!(view.takes_over, None);
    again.bridge().intents.send(Intent::Pause);
    again.bridge().intents.send(Intent::Submit {
        text: "three".to_owned(),
    });
    again.bridge().intents.send(next("elsewhere", false));
    chats.let_go(again.id(), Seen::default()).await;
    let back = chats
        .open_saved(&window.shelf, &listed)
        .await
        .map_err(|why| format!("{why:?}"))?;
    assert_eq!(back.id(), again.id(), "it stayed open");
    let view = shown(&back, "what waits", |view| view.queue.is_paused()).await?;
    let waits = view.takes_over.ok_or("the pick is lost")?;
    assert_eq!(&*waits.provider, "elsewhere");
    assert_eq!(rig.b.request_count(), 2);

    page.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// Ends the session of a chat each time it is started again, until nobody
/// does.
async fn fails_for_good(chat: &Chat) -> Outcome {
    let session = chat.session();
    let failing = async {
        while let Some(running) = session.running().await {
            running.stop().await?;
        }
        Ok(())
    };
    tokio::time::timeout(PATIENCE, failing).await?
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_failed_still_says_that_its_own_model_is_gone() -> Outcome {
    let rig = Rig::start().await?;
    let (window, closing) = rig.library();
    let first = new_chat(&window);
    let id = first.saved.as_ref().ok_or("it is saved")?.id().clone();
    let last = Remembered::default();
    let mut page = rig.open(&["b"], &last, first).await?;
    page.asks("one").await?;
    page.engine.shutdown().await?;

    // B is taken out of the setup, and the chat is opened beside another.
    let page = rig.open(&["a"], &last, new_chat(&window)).await?;
    let chats = page.engine.chats();
    assert!(chats.front().stood_in_for().is_none());
    let source = Source::Files(vec![Candidate {
        origin: Origin::Own,
        file: rig.home.path().join("own.toml"),
    }]);
    let missing = async |chat: &Chat| {
        let listed = page.engine.listed();
        let misses = Next::misses(chat, source.clone(), &listed).await;
        misses.and_then(|misses| misses.gone)
    };
    assert_eq!(missing(&chats.front()).await, None);
    let carried = saved(&window, &id).await?;
    let chat = chats.open(carried).await;
    let chat = chat.map_err(|why| format!("{why:?}"))?;
    assert_eq!(missing(&chat).await.as_deref(), Some("b"));

    // Nobody answers in it any more, so it is opened anew. A only stands in
    // there too, and whoever shows the chat hears of that again.
    let mut now = chats.watch();
    fails_for_good(&chat).await?;
    let failed = now.wait_for(|now| {
        now.opened(chat.id())
            .is_some_and(|one| one.stands == Stands::Failed)
    });
    drop(tokio::time::timeout(PATIENCE, failed).await??);
    let mut feed = window.feed.clone();
    let listed = feed
        .latest()
        .chats
        .iter()
        .find(|chat| chat.id == id)
        .cloned();
    let listed = listed.ok_or("the chat is not in the list")?;
    let again = chats.open_saved(&window.shelf, &listed).await;
    let again = again.map_err(|why| format!("{why:?}"))?;
    assert_ne!(again.id(), chat.id());
    assert_eq!(&*again.bridge().feed.latest().answers.provider, "a");
    assert_eq!(missing(&again).await.as_deref(), Some("b"));
    assert_eq!(rig.a.request_count(), 0);

    page.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}
