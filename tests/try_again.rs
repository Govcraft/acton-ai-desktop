//! Another try at a question whose turn failed after it had used a tool,
//! through the real engine, the real actors and the real store, with no
//! window. The model is a script.

use std::time::Duration;

use acton_ai::messages::MessageRole;
use acton_ai::session::row;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::drawing::finished;
use acton_ai_desktop::chat::{ChatView, Ending, Intent, Retry};
use acton_ai_desktop::engine::{self, Carried, Opened};
use acton_ai_desktop::library::{self, LibraryFeed, LibraryView, Place};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_testkit::{MockServer, Round, tool_results};
use serde_json::{Value, json};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// Waits until the chat looks the way `seen` says.
async fn shown(bridge: &mut Bridge, seen: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = bridge.feed.latest();
            if seen(&view) {
                return Ok(view);
            }
            if !bridge.feed.changed().await {
                return Err("the chat stopped first".into());
            }
        }
    })
    .await?
}

/// Waits until the list of chats looks the way `seen` says.
async fn listed(
    chats: &mut LibraryFeed,
    seen: impl Fn(&LibraryView) -> bool,
) -> Fallible<LibraryView> {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = chats.latest();
            if seen(&view) {
                return Ok(view);
            }
            if !chats.changed().await {
                return Err("the library stopped first".into());
            }
        }
    })
    .await?
}

/// What the person said, as a request to the model has it.
fn questions(request: &Value) -> Vec<&str> {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "user")
        .filter_map(|message| message["content"].as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_takes_up_from_the_tool_work_of_the_try_before() -> Outcome {
    let model = MockServer::start(vec![
        Round::tool_call("call_1", "read_file", json!({ "path": "notes.txt" })),
        Round::server_error(),
        Round::server_error(),
        Round::text("It says hello."),
    ])
    .await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("notes.txt"), "hello from the notes")?;
    let file = home.path().join("config.toml");
    let text = format!(
        "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n",
        model.provider_toml("local", "model-a"),
    );
    std::fs::write(&file, text)?;
    let named = |problem: Problem| format!("{problem:?}");
    let setup = setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(named)?;

    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);
    let carried = Carried {
        saved: Some(chat.clone()),
        ..Carried::default()
    };
    let Opened {
        engine, mut bridge, ..
    } = engine::open_signed(
        Some(setup),
        &Remembered::default(),
        None,
        Ok(folder.path().to_owned()),
        Some(carried),
    )
    .await
    .map_err(named)?;

    // The first try reads the file and fails. The second fails at once.
    bridge.intents.send(Intent::Submit {
        text: "What do the notes say?".to_owned(),
    });
    let ended =
        |rows: usize| move |view: &ChatView| view.live.is_none() && view.settled.len() == rows;
    let view = shown(&mut bridge, ended(2)).await?;
    assert!(matches!(view.settled[1].ending, Ending::Failed(_)));
    assert_eq!(view.retry(), Some(Retry::TryAgain));

    // The engine drops a try that comes while the failed turn is still on
    // its way to the store. The chat has the list read again when a turn is
    // there: the first one with its three messages, and the second one with
    // nothing more, so that it only shows as a change.
    listed(&mut chats, |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 3)
    })
    .await?;
    bridge.intents.send(Intent::Retry);
    shown(&mut bridge, ended(3)).await?;
    assert!(tokio::time::timeout(PATIENCE, chats.changed()).await?);
    bridge.intents.send(Intent::Retry);
    let view = shown(&mut bridge, ended(4)).await?;
    assert_eq!(&*view.settled[3].text, "It says hello.");

    // Every request had the question once. The last two had what the first
    // try read, so the file was read once.
    let requests = model.requests();
    assert_eq!(requests.len(), 4);
    for request in &requests {
        assert_eq!(questions(request), ["What do the notes say?"]);
    }
    for request in &requests[1..] {
        let [read] = tool_results(request)[..] else {
            return Err("one result was sent".into());
        };
        assert!(read.contains("hello from the notes"));
    }

    // The store has the same, once.
    let listing = listed(&mut chats, |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 4)
    })
    .await?;
    let conversation = listing.chats[0].conversation.clone();
    let said = library.shelf.said(&conversation).await?;
    let roles: Vec<MessageRole> = said.iter().map(|message| message.role).collect();
    assert_eq!(
        roles,
        [
            MessageRole::User,
            MessageRole::Assistant,
            MessageRole::Tool,
            MessageRole::Assistant
        ]
    );

    // Opened again, the chat shows all three tries as the window did.
    let notes = library.shelf.noted(&conversation).await?;
    let again = finished(&row::rows(&said, &notes));
    let drawn = |rows: &[acton_ai_desktop::chat::Row]| -> Vec<(String, usize, Ending)> {
        rows.iter()
            .map(|row| (row.text.to_string(), row.tools.len(), row.ending.clone()))
            .collect()
    };
    assert_eq!(drawn(&again), drawn(&view.settled));
    assert_eq!(drawn(&again)[1].1, 1);

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}
