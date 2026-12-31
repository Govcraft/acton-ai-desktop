//! What the model was sent, through the real engine and the real actors,
//! with no window.

use std::path::Path;
use std::time::Duration;

use acton_ai::record::{ContextAt, ContextFigures, ContextSent};
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Intent, LiveView, Step};
use acton_ai_desktop::engine::{self, Background, Carried, Engine, Model, Opened};
use acton_ai_desktop::library::{self, Closing, OpenChat, Place};
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_testkit::{MockServer, Round};
use serde_json::json;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// What the last request of a turn carried.
fn figures(at: Option<&ContextAt>) -> Option<&ContextFigures> {
    match &at?.sent {
        ContextSent::Request(figures) => Some(figures),
        _ => None,
    }
}

/// A new chat of a library of its own. What a turn sent is read from the
/// record that is kept of it, and only a saved chat keeps any.
struct Saved {
    chat: OpenChat,
    closing: Closing,
    _data: tempfile::TempDir,
}

impl Saved {
    fn new() -> Fallible<Self> {
        let data = tempfile::tempdir()?;
        let workers = tokio::runtime::Handle::current();
        let place = Place::File(data.path().join("chats.db"));
        let (library, closing) = library::begin(place, &workers);
        Ok(Self {
            chat: library.shelf.new_chat(None),
            closing,
            _data: data,
        })
    }

    fn carried(&self) -> Carried {
        Carried {
            saved: Some(self.chat.clone()),
            ..Carried::default()
        }
    }

    /// An engine on the built-in model that goes on with the chat.
    async fn launch(&self, pace: Pace) -> anyhow::Result<(Engine, Bridge)> {
        Engine::launch(engine::Launch {
            carried: Some(self.carried()),
            ..engine::Launch::from(Model::Scripted(pace))
        })
        .await
    }

    async fn close(self) {
        drop(self.chat);
        self.closing.close().await;
    }
}

/// An engine on `model`, in `project`, that goes on with `chat` and has
/// these keys in its setup file. The model has a window of 32,000 tokens.
async fn open(model: &MockServer, project: &Path, context: &str, chat: &Saved) -> Fallible<Opened> {
    let data = tempfile::tempdir()?;
    let file = data.path().join("config.toml");
    std::fs::write(
        &file,
        format!(
            "default_provider = \"local\"\n\n{}context_window_tokens = 32000\n\n[sandbox]\nenabled = false\n\n[context]\n{context}\n",
            model.provider_toml("local", "model-a"),
        ),
    )?;
    let setup = setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(|problem| format!("{problem:?}"))?;
    engine::open_counting(
        Some(setup),
        &Remembered::default(),
        None,
        Ok(project.to_owned()),
        Some(chat.carried()),
        None,
        Background::default(),
    )
    .await
    .map_err(|problem| format!("{problem:?}").into())
}

async fn until(bridge: &mut Bridge, wanted: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
    let waiting = async {
        loop {
            let view = bridge.feed.latest();
            if wanted(&view) {
                return Ok(view);
            }
            if !bridge.feed.changed().await {
                return Err("the chat stopped before that".into());
            }
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?
}

/// Asks, and waits until `turns` turns have ended.
async fn ask(bridge: &mut Bridge, text: &str, turns: usize) -> Fallible<ChatView> {
    bridge.intents.send(Intent::Submit {
        text: text.to_owned(),
    });
    until(bridge, |view| {
        view.live.is_none() && view.settled.len() == turns * 2
    })
    .await
}

fn reads_then_answers() -> Vec<Round> {
    vec![
        Round::tool_call("call_1", "read_file", json!({ "path": "notes.txt" })),
        Round::text("It says hello."),
        Round::text("Yes."),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_says_what_its_last_request_carried() -> Outcome {
    let project = tempfile::tempdir()?;
    std::fs::write(project.path().join("notes.txt"), "hello\n")?;
    let model = MockServer::start(reads_then_answers()).await;
    let chat = Saved::new()?;
    let Opened {
        engine, mut bridge, ..
    } = open(&model, project.path(), "", &chat).await?;
    assert!(bridge.feed.latest().context.is_none());

    let view = ask(&mut bridge, "What do the notes say?", 1).await?;
    let first = figures(view.context.as_deref()).ok_or("the first turn says what it sent")?;
    // It read the file, so it asked the model twice.
    assert_eq!(first.request, 2);
    assert_eq!(first.carried.tool_results.count, 1);
    assert!(first.carried.instructions.tokens > 0);
    assert!(first.carried.tools.count > 0);
    assert_eq!(first.lost.turns_without_tool_work, 0);

    let view = ask(&mut bridge, "Is that all?", 2).await?;
    let second = figures(view.context.as_deref()).ok_or("the second turn says what it sent")?;
    assert_ne!(second.turn, first.turn);
    assert_eq!(second.request, 1);
    assert!(second.carried.messages.count > first.carried.messages.count);

    engine.shutdown().await?;
    chat.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn how_full_the_chat_is_shows_while_a_turn_runs_and_not_for_another_model() -> Outcome {
    let project = tempfile::tempdir()?;
    let slow = Round::text_chunks(["a", "b"]).paced(Duration::from_secs(600));
    let model = MockServer::start(vec![slow, Round::text("Yes."), Round::text("Yes.")]).await;
    let chat = Saved::new()?;
    let large = format!(
        "\n{}context_window_tokens = 200000\n",
        model.provider_toml("large", "model-b"),
    );
    let Opened {
        engine, mut bridge, ..
    } = open(&model, project.path(), &large, &chat).await?;
    assert_eq!(bridge.feed.latest().room, None);

    bridge.intents.send(Intent::Submit {
        text: "Is it so?".to_owned(),
    });
    // The measure comes before the request, and the request has to be out
    // for the server to go on to its next answer.
    until(&mut bridge, |view| {
        let writes = |live: &LiveView| live.step == Step::Answering;
        view.live.as_ref().is_some_and(writes) && view.room.is_some()
    })
    .await?;
    bridge.intents.send(Intent::Stop);
    until(&mut bridge, |view| view.live.is_none()).await?;

    let view = ask(&mut bridge, "And now?", 2).await?;
    let small = view.room.ok_or("the chat was measured")?;
    let sent = figures(view.context.as_deref()).ok_or("the turn says what it sent")?;
    assert_eq!(sent.room, Some(small));

    bridge.intents.send(Intent::AnswerWith {
        provider: "large".to_owned(),
        agreed: None,
    });
    let view = until(&mut bridge, |view| &*view.answers.provider == "large").await?;
    assert_eq!(view.room, None, "that model was not asked yet");
    let view = ask(&mut bridge, "And there?", 3).await?;
    let large = view
        .room
        .ok_or("the chat was measured for the other model")?;
    assert!(large.available > small.available);

    engine.shutdown().await?;
    chat.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_work_is_said_to_be_gone_only_where_the_setup_drops_it() -> Outcome {
    let project = tempfile::tempdir()?;
    std::fs::write(project.path().join("notes.txt"), "hello\n")?;
    for (setting, gone) in [
        ("keep_tool_rounds = false", 1),
        ("keep_tool_rounds = true", 0),
    ] {
        let model = MockServer::start(reads_then_answers()).await;
        let chat = Saved::new()?;
        let Opened {
            engine, mut bridge, ..
        } = open(&model, project.path(), setting, &chat).await?;

        ask(&mut bridge, "What do the notes say?", 1).await?;
        let view = ask(&mut bridge, "Is that all?", 2).await?;

        let sent = figures(view.context.as_deref()).ok_or("the turn says what it sent")?;
        assert_eq!(sent.lost.turns_without_tool_work, gone, "{setting}");
        let results = sent.carried.tool_results.count;
        assert_eq!(results, 1 - gone, "{setting}");
        engine.shutdown().await?;
        chat.close().await;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_never_used_a_tool_lost_no_tool_work() -> Outcome {
    let chat = Saved::new()?;
    let (engine, mut bridge) = chat.launch(Pace::INSTANT).await?;

    ask(&mut bridge, "one", 1).await?;
    let view = ask(&mut bridge, "two", 2).await?;

    let sent = figures(view.context.as_deref()).ok_or("the turn says what it sent")?;
    assert_eq!(sent.lost.turns_without_tool_work, 0);
    engine.shutdown().await?;
    chat.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_turn_says_what_it_had_sent() -> Outcome {
    let slow = Pace {
        first: Duration::from_secs(600),
        between: Duration::ZERO,
    };
    let chat = Saved::new()?;
    let (engine, mut bridge) = chat.launch(slow).await?;

    bridge.intents.send(Intent::Submit {
        text: "one".to_owned(),
    });
    until(&mut bridge, |view| {
        view.live
            .as_ref()
            .is_some_and(|live| live.step == Step::Thinking)
    })
    .await?;
    bridge.intents.send(Intent::Stop);
    let view = until(&mut bridge, |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;

    let sent = figures(view.context.as_deref()).ok_or("the request had gone out")?;
    assert_eq!(sent.carried.messages.count, 1);
    // Nobody counted it, and that is not a zero.
    assert_eq!(sent.carried.counted, None);
    engine.shutdown().await?;
    chat.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn it_goes_along_to_the_engine_that_takes_the_chat_over() -> Outcome {
    let chat = Saved::new()?;
    let (engine, mut bridge) = chat.launch(Pace::INSTANT).await?;
    let sent = ask(&mut bridge, "one", 1).await?.context;
    assert!(sent.is_some());
    let carried: Carried = engine.carried();
    engine.shutdown().await?;

    let (engine, mut bridge) = Engine::launch(engine::Launch {
        carried: Some(carried),
        ..engine::Launch::from(Model::Scripted(Pace::INSTANT))
    })
    .await?;
    assert_eq!(bridge.feed.latest().context, sent);
    let view = ask(&mut bridge, "two", 2).await?;
    assert_ne!(view.context, sent);
    engine.shutdown().await?;
    chat.close().await;
    Ok(())
}
