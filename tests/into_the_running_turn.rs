//! What the person says while the model works, which goes into the turn at
//! its next step, through the real engine, the real actors and the real
//! store, with no window. The model is a script.

use std::path::Path;
use std::time::Duration;

use acton_ai::session::{note, row};
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::drawing::finished;
use acton_ai_desktop::chat::{
    Answer, ApprovalId, ChatView, Consent, Ending, Intent, Retry, Role, Row,
};
use acton_ai_desktop::engine::{self, Carried, Opened};
use acton_ai_desktop::library::{self, Place};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_testkit::{MockServer, Round};
use serde_json::{Value, json};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// The first bytes of a PNG picture, which is all that is looked at.
const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n and the rest of it";

const ASKED: &str = "Write the notes.";
const FIRST: &str = "Keep them short.";
const SECOND: &str = "And look at @plan.png";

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

fn at_rest(rows: usize) -> impl Fn(&ChatView) -> bool {
    move |view| view.live.is_none() && view.running.is_none() && view.settled.len() == rows
}

/// Waits until the newest saved chat has as many messages as `enough` wants.
async fn saved(
    chats: &mut library::LibraryFeed,
    enough: impl Fn(usize) -> bool,
) -> Fallible<library::LibraryView> {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = chats.latest();
            if view.chats.first().is_some_and(|chat| enough(chat.messages)) {
                return Ok(view);
            }
            if !chats.changed().await {
                return Err("the library went away".into());
            }
        }
    })
    .await?
}

fn send(bridge: &Bridge, text: &str) {
    bridge.intents.send(Intent::Submit {
        text: text.to_owned(),
    });
}

/// The question about a call that waits for the person's answer.
fn asking(view: &ChatView) -> Option<ApprovalId> {
    let tools = &view.live.as_ref()?.tools;
    tools.iter().find_map(|tool| match &tool.consent {
        Consent::Asking {
            approval,
            open: true,
            ..
        } => Some(approval.clone()),
        _ => None,
    })
}

/// Who each message of a request is from, with the text of the person's
/// and how many pictures it has.
fn messages(request: &Value) -> Vec<(&str, String, usize)> {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] != "system")
        .map(|message| {
            let role = message["role"].as_str().unwrap_or_default();
            if role != "user" {
                return (role, String::new(), 0);
            }
            match &message["content"] {
                Value::Array(parts) => {
                    let texts = parts.iter().filter_map(|part| part["text"].as_str());
                    let pictures = parts.iter().filter(|part| part["type"] == "image_url");
                    (role, texts.collect(), pictures.count())
                }
                content => (role, content.as_str().unwrap_or_default().to_owned(), 0),
            }
        })
        .collect()
}

/// A row as the window draws it: its text, how many calls it has, how it
/// ended, and what was said meanwhile with its place and its pictures.
type Drawn = (
    Role,
    String,
    usize,
    Ending,
    Vec<(String, usize, usize, usize)>,
);

fn drawn(rows: &[Row]) -> Vec<Drawn> {
    rows.iter()
        .map(|row| {
            let said = row.said.iter().map(|said| {
                let pictures = said.attached.pictures;
                (said.text.to_string(), said.at, said.after, pictures)
            });
            (
                row.role,
                row.text.to_string(),
                row.tools.len(),
                row.ending.clone(),
                said.collect(),
            )
        })
        .collect()
}

/// Starts the app on this model, at work in `folder`, with the chat that
/// is carried.
async fn started(
    model: &MockServer,
    home: &Path,
    folder: &Path,
    carried: Carried,
) -> Fallible<Opened> {
    let file = home.join("config.toml");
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
    let picked = Remembered::default();
    let opened = engine::open_signed(
        Some(setup),
        &picked,
        None,
        Ok(folder.to_owned()),
        Some(carried),
    );
    Ok(opened.await.map_err(named)?)
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_said_meanwhile_is_read_at_the_next_step_and_stays_there() -> Outcome {
    let model = MockServer::start(vec![
        Round::tool_call(
            "call_1",
            "write_file",
            json!({ "path": "notes.txt", "content": "short" }),
        ),
        Round::server_error(),
        Round::text("Written."),
        Round::text("You are welcome."),
    ])
    .await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("plan.png"), PICTURE)?;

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
    } = started(&model, home.path(), folder.path(), carried).await?;

    // The model asks to write a file. Three things are sent before the yes.
    send(&bridge, ASKED);
    let view = shown(&mut bridge, |view| asking(view).is_some()).await?;
    let approval = asking(&view).ok_or("it was up")?;
    send(&bridge, FIRST);
    send(&bridge, SECOND);
    send(&bridge, "!echo done");
    let view = shown(&mut bridge, |view| view.queue.waiting().len() == 3).await?;
    assert!(view.live.is_some_and(|live| live.said.is_empty()));
    bridge.intents.send(Intent::Answer {
        approval,
        answer: Answer::Yes,
    });

    // The two questions went into the turn. It failed after that, so the
    // command is held.
    let view = shown(&mut bridge, at_rest(2)).await?;
    assert!(matches!(view.settled[1].ending, Ending::Failed(_)));
    let said = &view.settled[1].said;
    let shown_there: Vec<_> = said
        .iter()
        .map(|said| (&*said.text, said.after, said.attached.pictures))
        .collect();
    assert_eq!(shown_there, [(FIRST, 1, 0), (SECOND, 1, 1)]);
    let waiting: Vec<_> = view.queue.waiting().iter().map(|one| &*one.text).collect();
    assert_eq!(waiting, ["!echo done"]);
    assert!(view.queue.is_held());

    // The engine drops a try that comes while the failed turn is still on
    // its way to the store, so this waits until it is there: the question,
    // two of tool work, and the two that went in.
    saved(&mut chats, |messages| messages >= 5).await?;

    // Another try takes all of it up. Then the command goes.
    assert_eq!(view.retry(), Some(Retry::TryAgain));
    bridge.intents.send(Intent::Retry);
    let view = shown(&mut bridge, at_rest(4)).await?;
    assert_eq!(&*view.settled[2].text, "Written.");
    assert_eq!(&*view.settled[3].text, "echo done");

    send(&bridge, "Thanks.");
    let view = shown(&mut bridge, at_rest(6)).await?;

    let requests = model.requests();
    assert_eq!(requests.len(), 4);
    assert_eq!(messages(&requests[0]), [("user", ASKED.to_owned(), 0)]);
    let with_both = [
        ("user", ASKED.to_owned(), 0),
        ("assistant", String::new(), 0),
        ("tool", String::new(), 0),
        // The engine sends what follows each other as one message.
        ("user", format!("{FIRST}{SECOND}"), 1),
    ];
    assert_eq!(messages(&requests[1]), with_both);
    assert_eq!(messages(&requests[2]), with_both);

    // Opened again, the chat shows it as the window did.
    // It has the question, two of tool work, the two that went in, the
    // answer, the command's note, and the last question with its answer.
    let listing = saved(&mut chats, |messages| messages == 9).await?;
    let conversation = listing.chats[0].conversation.clone();
    let said = library.shelf.said(&conversation).await?;
    let notes = library.shelf.noted(&conversation).await?;
    let again = finished(&row::rows(&said, &notes));
    assert_eq!(drawn(&again), drawn(&view.settled));
    // The last question's note was not taken for one of the two.
    let turn = |rows: &[Row]| rows[5].receipt.as_ref().map(|receipt| receipt.turn.clone());
    assert!(turn(&again).is_some());
    assert_eq!(turn(&again), turn(&view.settled));
    assert!(note::latest(&said, &notes).is_some());

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// The app was closed after a turn that took a message in had failed. The
/// next start opens the chat, and another try takes up all that was said.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_that_took_more_in_is_tried_again_after_the_chat_was_opened_again() -> Outcome {
    let model = MockServer::start(vec![
        Round::tool_call(
            "call_1",
            "write_file",
            json!({ "path": "notes.txt", "content": "short" }),
        ),
        Round::server_error(),
        Round::text("Written."),
    ])
    .await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let mut chats = library.feed.clone();
    let carried = Carried {
        saved: Some(library.shelf.new_chat(None)),
        ..Carried::default()
    };
    let Opened {
        engine, mut bridge, ..
    } = started(&model, home.path(), folder.path(), carried).await?;
    send(&bridge, ASKED);
    let view = shown(&mut bridge, |view| asking(view).is_some()).await?;
    let approval = asking(&view).ok_or("it was up")?;
    send(&bridge, FIRST);
    shown(&mut bridge, |view| view.queue.waiting().len() == 1).await?;
    bridge.intents.send(Intent::Answer {
        approval,
        answer: Answer::Yes,
    });
    let before = shown(&mut bridge, at_rest(2)).await?;
    assert!(matches!(before.settled[1].ending, Ending::Failed(_)));
    engine.shutdown().await?;
    drop(bridge);

    // The question, two of tool work, and what went in.
    let listing = saved(&mut chats, |messages| messages == 4).await?;
    let reopened = library.shelf.open(&listing.chats[0]).await;
    let carried = Carried::from(reopened.map_err(|why| format!("{why:?}"))?);

    let Opened {
        engine, mut bridge, ..
    } = started(&model, home.path(), folder.path(), carried).await?;
    let view = shown(&mut bridge, at_rest(2)).await?;
    assert_eq!(drawn(&view.settled), drawn(&before.settled));
    assert_eq!(view.retry(), Some(Retry::TryAgain));
    bridge.intents.send(Intent::Retry);
    let view = shown(&mut bridge, at_rest(3)).await?;
    assert_eq!(&*view.settled[2].text, "Written.");

    // The model got the same as the try before, with nothing said twice.
    let requests = model.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(messages(&requests[2]), messages(&requests[1]));

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}
