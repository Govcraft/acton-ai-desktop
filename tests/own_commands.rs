//! A command the person runs themself with a `!`, through the real engine,
//! the real shell, the real actors and the real store, with no window. The
//! model is a script.

use std::path::Path;
use std::time::Duration;

use acton_ai::session::row;
use acton_ai::shell::Ending;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::drawing::finished;
use acton_ai_desktop::chat::{ChatView, Intent, Retry, Role, Row};
use acton_ai_desktop::engine::{self, Carried, Opened};
use acton_ai_desktop::library::{self, LibraryFeed, LibraryView, OpenChat, Place};
use acton_ai_desktop::own_command::{LINES_MAX, Ran};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_testkit::{MockServer, Round};
use serde_json::Value;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// The key the setup file has for the model's server. Made up.
const KEY: &str = "sk-made-up-0123456789";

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

/// Everything that stands in the person's place in a request to the model.
fn from_the_person(request: &Value) -> Vec<&str> {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "user")
        .filter_map(|message| message["content"].as_str())
        .collect()
}

fn at_rest(rows: usize) -> impl Fn(&ChatView) -> bool {
    move |view| view.live.is_none() && view.running.is_none() && view.settled.len() == rows
}

fn send(bridge: &Bridge, text: &str) {
    bridge.intents.send(Intent::Submit {
        text: text.to_owned(),
    });
}

fn ran(row: &Row) -> Fallible<&Ran> {
    row.ran
        .as_deref()
        .ok_or_else(|| "the row is no command".into())
}

/// Opens the engine on a model that is a script.
async fn open(
    model: &MockServer,
    home: &Path,
    folder: &Path,
    saved: Option<OpenChat>,
) -> Fallible<Opened> {
    let named = |problem: Problem| format!("{problem:?}");
    let file = home.join("config.toml");
    let text = format!(
        "default_provider = \"local\"\n\n{}api_key = \"{KEY}\"\n\n[sandbox]\nenabled = false\n",
        model.provider_toml("local", "model-a"),
    );
    std::fs::write(&file, text)?;
    let setup = setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(named)?;
    let carried = Carried {
        saved,
        ..Carried::default()
    };
    Ok(engine::open_signed(
        Some(setup),
        &Remembered::default(),
        None,
        Ok(folder.to_owned()),
        Some(carried),
    )
    .await
    .map_err(named)?)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_of_the_setup_stays_out_of_what_a_command_leaves_and_of_the_saved_chat() -> Outcome {
    let model = MockServer::start(vec![Round::text(&format!("Yours is {KEY}."))]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);
    let Opened {
        engine, mut bridge, ..
    } = open(&model, home.path(), folder.path(), Some(chat)).await?;

    send(&bridge, &format!("!echo key={KEY}"));
    shown(&mut bridge, at_rest(1)).await?;
    send(&bridge, "Which key is that?");
    shown(&mut bridge, at_rest(3)).await?;

    // The model reads what the command printed, and not the key in it.
    let requests = model.requests();
    let request = requests.first().ok_or("no request was sent")?;
    let said = from_the_person(request).join("\n");
    assert!(said.contains("key=[redacted]"), "{said}");
    assert!(!said.contains(KEY), "{said}");

    // Nor does the saved chat have it, in its words or in its notes.
    let listing = listed(&mut chats, |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 3)
    })
    .await?;
    let conversation = listing.chats[0].conversation.clone();
    let messages = library.shelf.said(&conversation).await?;
    let notes = library.shelf.noted(&conversation).await?;
    let kept = format!("{messages:?} {notes:?}");
    assert!(kept.contains("Yours is [redacted]."), "{kept}");
    assert!(!kept.contains(KEY), "{kept}");

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_reads_a_command_with_the_next_question_and_the_chat_keeps_it() -> Outcome {
    let model = MockServer::start(vec![Round::text("It holds one file.")]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("notes.txt"), "hello")?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);
    let Opened {
        engine, mut bridge, ..
    } = open(&model, home.path(), folder.path(), Some(chat.clone())).await?;

    send(&bridge, "!ls && exit 3");
    let view = shown(&mut bridge, at_rest(1)).await?;
    assert_eq!(view.settled[0].role, Role::Command);
    assert_eq!(&*view.settled[0].text, "ls && exit 3");
    let first = ran(&view.settled[0])?;
    assert_eq!(first.output.text(), "notes.txt");
    assert_eq!(first.ending, Some(Ending::Exited(Some(3))));
    assert_eq!(view.retry(), None);
    // No model heard of it yet, and the chat is saved under its name.
    assert_eq!(model.requests().len(), 0);
    let listing = listed(&mut chats, |view| !view.chats.is_empty()).await?;
    assert_eq!(listing.chats[0].opening.as_deref(), Some("!ls && exit 3"));

    send(&bridge, "What is in the folder?");
    let view = shown(&mut bridge, at_rest(3)).await?;
    assert_eq!(&*view.settled[2].text, "It holds one file.");
    let requests = model.requests();
    let [request] = &requests[..] else {
        return Err("one request was sent".into());
    };
    let said = from_the_person(request).join("\n");
    let place = |part: &str| {
        said.find(part)
            .ok_or_else(|| format!("no {part} in {said}"))
    };
    assert!(place("$ ls && exit 3")? < place("notes.txt")?);
    assert!(place("[exit code 3]")? < place("What is in the folder?")?);

    // Another command after an answer, of several lines: the question can
    // be asked again.
    send(&bridge, "!echo one\necho two");
    let view = shown(&mut bridge, at_rest(4)).await?;
    assert_eq!(&*view.settled[3].text, "echo one\necho two");
    assert_eq!(ran(&view.settled[3])?.output.text(), "one\ntwo");
    assert_eq!(view.retry(), Some(Retry::AskAgain));

    // Opened again, the chat shows the same rows.
    let listing = listed(&mut chats, |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 4)
    })
    .await?;
    let conversation = listing.chats[0].conversation.clone();
    let said = library.shelf.said(&conversation).await?;
    let notes = library.shelf.noted(&conversation).await?;
    let again = finished(&row::rows(&said, &notes));
    let drawn = |rows: &[Row]| -> Vec<(Role, String)> {
        rows.iter()
            .map(|row| (row.role, row.text.to_string()))
            .collect()
    };
    assert_eq!(drawn(&again), drawn(&view.settled));
    assert_eq!(ran(&again[0])?.output, ran(&view.settled[0])?.output);
    assert_eq!(ran(&again[0])?.ending, ran(&view.settled[0])?.ending);
    assert_eq!(ran(&again[3])?.output, ran(&view.settled[3])?.output);
    assert!(again[2].receipt.is_some());

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_prints_a_lot_is_shown_to_its_end() -> Outcome {
    let model = MockServer::start(vec![]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let Opened {
        engine, mut bridge, ..
    } = open(&model, home.path(), folder.path(), None).await?;

    send(&bridge, "!seq 1 5000");
    let view = shown(&mut bridge, at_rest(1)).await?;
    let ran = ran(&view.settled[0])?;
    assert_eq!(ran.output.lines.len(), LINES_MAX);
    assert_eq!(ran.output.dropped, 5000 - LINES_MAX);
    assert_eq!(ran.output.lines[LINES_MAX - 1].text, "5000");
    assert!(ran.left_out > 0);

    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_is_shown_while_it_runs_and_can_be_stopped() -> Outcome {
    let model = MockServer::start(vec![]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let Opened {
        engine, mut bridge, ..
    } = open(&model, home.path(), folder.path(), None).await?;

    send(&bridge, "!echo started; sleep 600");
    shown(&mut bridge, |view| {
        view.running
            .as_ref()
            .is_some_and(|running| running.output.text() == "started")
    })
    .await?;
    bridge.intents.send(Intent::Stop);
    let view = shown(&mut bridge, at_rest(1)).await?;
    assert_eq!(ran(&view.settled[0])?.ending, Some(Ending::Stopped));
    assert_eq!(ran(&view.settled[0])?.output.text(), "started");

    // Another runs after it.
    send(&bridge, "!echo again");
    let view = shown(&mut bridge, at_rest(2)).await?;
    assert_eq!(ran(&view.settled[1])?.output.text(), "again");
    assert_eq!(model.requests().len(), 0);

    engine.shutdown().await?;
    Ok(())
}
