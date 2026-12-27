//! A saved chat goes from one engine to the next.
//!
//! The store of the saved chats runs in a runtime of its own and stays,
//! while engines come and go: another model or another folder starts a new
//! one. Everything here is the engine's own (its store, its claim on a chat
//! and its chat session), and the test holds what this app builds on: a
//! chat is closed before its engine stops, and the next engine opens the
//! same chat with everything that was said.

use std::path::Path;
use std::time::Duration;

use acton_ai::approval::desk::Approvals;
use acton_ai::memory::{InitMemoryStore, MemoryStore, PersistenceConfig};
use acton_ai::prelude::*;
use acton_ai::safe_defaults::SafeDefaults;
use acton_ai::session::chat::{CLOSE_LIMIT, Submit};
use acton_ai::session::open::{OpenChat, OpenErrorKind};
use acton_ai::session::row::{Question, What};
use acton_ai::session::sessions::{OpenSession, Session, Sessions};
use acton_ai_testkit::{MockServer, Round};

type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

const NAME: &str = "a chat";

/// The engine's store on `file`, in the runtime it is given.
async fn store_on(file: &Path, runtime: &mut ActorRuntime) -> Outcome<ActorHandle> {
    let store = MemoryStore::spawn(runtime).await;
    let config = PersistenceConfig::new(file.to_string_lossy());
    store.ask(InitMemoryStore { config }).await?.result?;
    Ok(store)
}

/// An engine that answers with `model`, with its tools in `folder`.
async fn engine_for(model: &MockServer, folder: &Path) -> Outcome<(ActonAI, ActorHandle)> {
    let config = acton_ai::config::from_str(&format!(
        "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n",
        model.provider_toml("local", "small")
    ))?;
    let defaults = SafeDefaults::new(folder).ask_through(&Approvals::as_configured());
    let ai = ActonAI::builder()
        .app_name("chat-changes-engines")
        .config_records_in(folder.join("records"))
        .with_safe_defaults(config, defaults)?
        .launch()
        .await?;
    let sessions = Sessions::start(&ai).await;
    Ok((ai, sessions))
}

/// Opens the chat, which is made when there is none of its name.
async fn open(ai: &ActonAI, sessions: &ActorHandle, store: &ActorHandle) -> Outcome<Session> {
    let opened = OpenChat::named(NAME).or_create().ask(store).await?;
    assert_eq!(opened.unprotected, None);
    let conversation = opened.conversation(ai).build().await;
    let rows = opened.rows(store).await?;
    let session = OpenSession::new(ai, &conversation)
        .saved_as(&opened, store)
        .with_rows(rows)
        .ask(sessions)
        .await?;
    Ok(session)
}

/// Asks, and waits until the answer is there and saved.
async fn ask(session: &Session, text: &str, rows: usize) -> Outcome {
    let running = session.running().await.ok_or("it runs no more")?;
    running.ask(Submit::new(Question::new(text))).await?;
    let mut views = session.watch();
    let answered = views.wait_for(|view| {
        view.turn.is_none() && view.unsaved.rows.is_empty() && view.rows.len() == rows
    });
    tokio::time::timeout(PATIENCE, answered).await??;
    Ok(())
}

/// Everything the chat shows, as text.
fn said(session: &Session) -> Vec<String> {
    session
        .view()
        .rows
        .iter()
        .filter_map(|row| match &row.what {
            What::Question(question) => Some(question.text.to_string()),
            What::Answer(answer) => Some(answer.text.to_string()),
            _ => None,
        })
        .collect()
}

/// Whether the store lets nobody else have the chat, and if so, whether it
/// is held in this process and by this store.
async fn held(store: &ActorHandle) -> Outcome<Option<bool>> {
    match OpenChat::named(NAME).ask(store).await {
        Ok(_) => Ok(None),
        Err(error) => match *error.kind {
            OpenErrorKind::Open { here, .. } => Ok(Some(here)),
            other => Err(format!("{other:?}").into()),
        },
    }
}

#[tokio::test]
async fn the_next_engine_goes_on_with_a_chat_that_was_closed_before_its_engine_stopped() -> Outcome
{
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let mut kept = ActonApp::launch_async().await;
    let store = store_on(&file, &mut kept).await?;
    // Another window of the app, on the same chats.
    let mut other = ActonApp::launch_async().await;
    let elsewhere = store_on(&file, &mut other).await?;
    let model = MockServer::start(vec![Round::text("One."), Round::text("Two.")]).await;

    let (first, sessions) = engine_for(&model, folder.path()).await?;
    let session = open(&first, &sessions, &store).await?;
    ask(&session, "first?", 2).await?;
    assert_eq!(held(&store).await?, Some(true));
    assert_eq!(held(&elsewhere).await?, Some(false));

    let left = session.close(CLOSE_LIMIT).await;
    assert!(left.unsaved.rows.is_empty());
    first.shutdown().await?;

    let (second, sessions) = engine_for(&model, folder.path()).await?;
    let session = open(&second, &sessions, &store).await?;
    assert_eq!(said(&session), ["first?", "One."]);
    ask(&session, "second?", 4).await?;
    assert_eq!(said(&session), ["first?", "One.", "second?", "Two."]);
    // The model was given what was said with the engine before.
    let asked = model.requests().last().ok_or("it was asked")?.to_string();
    assert!(asked.contains("One."), "{asked}");

    session.close(CLOSE_LIMIT).await;
    second.shutdown().await?;
    kept.shutdown_all().await?;
    other.shutdown_all().await?;
    Ok(())
}

#[tokio::test]
async fn an_engine_that_stops_with_its_chat_open_does_not_let_go_of_it() -> Outcome {
    let folder = tempfile::tempdir()?;
    let mut kept = ActonApp::launch_async().await;
    let store = store_on(&folder.path().join("chats.db"), &mut kept).await?;
    let model = MockServer::start(vec![Round::text("One.")]).await;

    let (engine, sessions) = engine_for(&model, folder.path()).await?;
    let session = open(&engine, &sessions, &store).await?;
    ask(&session, "first?", 2).await?;
    engine.shutdown().await?;

    // The claim is the store's, which still runs. This is why the app
    // closes the chat first.
    assert_eq!(held(&store).await?, Some(true));
    kept.shutdown_all().await?;
    Ok(())
}
