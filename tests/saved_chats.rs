//! The saved chats, through the real library actor and the engine's real
//! store, with no window and no model.
//!
//! The test stands where a session and the window stand: it reports turns
//! through the shelf, sends intents, and reads the list from the feed. The
//! file is always one of the test's own.

use std::path::Path;
use std::time::Duration;

use acton_ai::memory::persistence::connect;
use acton_ai::memory::{
    BranchSession, CreateSession, InitMemoryStore, ListSessions, LoadConversation, MemoryStore,
    PersistenceConfig, SCHEMA_VERSION, SaveSessionTurn, SchemaState, SessionBranch, SessionTurn,
    schema_state,
};
use acton_ai::messages::{Message, MessageRole};
use acton_ai::prelude::ActorHost;
use acton_ai::session::note::{self, Sent};
use acton_ai::session::row;
use acton_ai::types::{AgentId, ConversationId};
use acton_ai_desktop::bridge::{Bridge, Feed};
use acton_ai_desktop::chat::drawing::finished;
use acton_ai_desktop::chat::{ChatView, Consent, Ending, Intent, Progress, Retry, Role, Row, Step};
use acton_ai_desktop::engine::{Carried, Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::library::{
    self, Held, Keeps, LibraryBridge, LibraryFeed, LibraryIntent, LibraryView, NotOpened, Notice,
    OpenChat, Place, Reopened, Unsaved,
};
use acton_ai_desktop::models;
use acton_ai_desktop::scripted::{self, Pace};
use acton_ai_desktop::trust::{Changes, Sandbox};
use acton_reactive::prelude::*;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// Waits until the list looks the way `seen` says.
async fn listed(
    feed: &mut LibraryFeed,
    what: &str,
    seen: impl Fn(&LibraryView) -> bool,
) -> Result<LibraryView, Box<dyn std::error::Error>> {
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
        Ok(None) => Err(format!("the library stopped before {what}").into()),
        Err(_) => Err(format!("the list never showed {what}").into()),
    }
}

/// Saves a turn of `chat` the way the engine's session does when one ends,
/// and says so. The chat is open from then on, until it is left.
///
/// Where there is no store, nothing is saved and nothing waits.
async fn turn(chat: &OpenChat, asked: &str, answered: Option<&str>) -> Outcome {
    let taken = match chat.take().await {
        Ok(taken) => taken,
        Err(NotOpened::Unread(_)) => return Ok(()),
        Err(why) => return Err(format!("{why:?}").into()),
    };
    let turn = SessionTurn::new(
        chat.id().to_string(),
        taken.opened.session.conversation_id,
        vec![Message::user(asked)],
        answered.map(Message::assistant).into_iter().collect(),
    );
    taken.store.ask(SaveSessionTurn { turn }).await?.result?;
    chat.was_saved().await;
    Ok(())
}

/// Has the store go on with `chat` from before the message `before`, which
/// has `keep` messages before it, and keep what it held as a chat of its
/// own. Nobody has either of them open afterwards.
async fn go_back(chat: &OpenChat, before: &str, keep: usize) -> Outcome {
    let taken = chat.take().await.map_err(|why| format!("{why:?}"))?;
    let aside = chat.another();
    let branch = SessionBranch::new(
        chat.id().to_string(),
        ConversationId::new(),
        keep,
        taken.opened.session.message_count,
        aside.id().to_string(),
    )
    .before_message(before);
    taken.store.ask(BranchSession { branch }).await?.result?;
    chat.leave().await;
    aside.leave().await;
    chat.was_saved().await;
    Ok(())
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .map(|message| message.text().into_owned())
        .collect()
}

/// What the engine's store itself says is in a file, by session name. The
/// library must be closed, so the file is not open twice.
async fn sessions_in(file: &Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    with_store(file, |store| async move {
        let listed = store.ask(ListSessions).await?.result?;
        Ok(listed.into_iter().map(|session| session.name).collect())
    })
    .await
}

/// Runs `work` against the engine's store on `file`, with no library.
async fn with_store<Work, Doing, Found>(
    file: &Path,
    work: Work,
) -> Result<Found, Box<dyn std::error::Error>>
where
    Work: FnOnce(ActorHandle) -> Doing,
    Doing: Future<Output = Result<Found, Box<dyn std::error::Error>>>,
{
    let (host, mut runtime) = ActorHost::launch().await?;
    let store = MemoryStore::spawn(&mut runtime).await;
    store
        .ask(InitMemoryStore {
            config: PersistenceConfig::new(file.to_string_lossy()),
        })
        .await?
        .result?;
    let found = work(store).await;
    runtime.shutdown_all().await?;
    drop(host);
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_ended_is_in_the_file_when_the_app_starts_again() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats").join("chats.db");
    let workers = tokio::runtime::Handle::current();

    let (bridge, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut feed = bridge.feed.clone();
    assert_eq!(feed.latest().keeps, Keeps::Saved);
    let chat = bridge.shelf.new_chat(None);

    turn(&chat, "hello", Some("Hi.")).await?;
    let view = listed(&mut feed, "the chat", |view| view.chats.len() == 1).await?;
    assert_eq!(&view.chats[0].id, chat.id());
    assert_eq!(view.chats[0].messages, 2);
    assert_eq!(view.notice, None);

    // A turn that was stopped is a question with no answer.
    turn(&chat, "and then?", None).await?;
    let view = listed(&mut feed, "the second turn", |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 3)
    })
    .await?;
    let conversation = view.chats[0].conversation.clone();
    let chat = chat.id().clone();
    closing.close().await;

    // The file is its owner's alone.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&file)?.permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // The app starts again on the same file.
    let (bridge, closing) = library::begin(Place::File(file), &workers);
    let mut feed = bridge.feed.clone();
    let view = listed(&mut feed, "the saved chat", |view| view.chats.len() == 1).await?;
    assert_eq!(view.chats[0].id, chat);
    assert_eq!(view.chats[0].conversation, conversation);

    // It reads back as it was left, to go on with.
    let saved = bridge.shelf.saved(&conversation).await?;
    assert_eq!(texts(&saved), ["hello", "Hi.", "and then?"]);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_apps_own_chats_are_listed_and_only_they_can_be_deleted() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();

    // Something else wrote a session into the file.
    with_store(&file, |store| async move {
        store
            .ask(CreateSession::named("main", AgentId::new()))
            .await?
            .result?;
        Ok(())
    })
    .await?;

    let (bridge, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut feed = bridge.feed.clone();
    let chat = bridge.shelf.new_chat(None);
    let other = bridge.shelf.new_chat(None);
    turn(&chat, "one", Some("1")).await?;
    turn(&other, "two", Some("2")).await?;
    let view = listed(&mut feed, "both chats", |view| view.chats.len() == 2).await?;
    // The session something else made is not a chat.
    let ids: Vec<_> = view.chats.iter().map(|chat| &chat.id).collect();
    assert!(ids.contains(&chat.id()) && ids.contains(&other.id()));

    // A chat that is open stays, and says why.
    bridge
        .intents
        .send(LibraryIntent::Delete(chat.id().clone()));
    let view = listed(&mut feed, "the refusal", |view| view.notice.is_some()).await?;
    assert_eq!(view.notice, Some(Notice::StillOpen));
    assert_eq!(view.chats.len(), 2);
    bridge.intents.send(LibraryIntent::NoticeRead);
    listed(&mut feed, "the notice put away", |view| {
        view.notice.is_none()
    })
    .await?;

    // Closed, it can go.
    let (closed, other) = (chat.id().clone(), other.id().clone());
    chat.leave().await;
    bridge.intents.send(LibraryIntent::Delete(closed));
    let view = listed(&mut feed, "one chat fewer", |view| view.chats.len() == 1).await?;
    assert_eq!(view.chats[0].id, other);
    assert_eq!(view.notice, None);
    closing.close().await;

    // The store agrees, and what the app did not make is still there.
    let mut names = sessions_in(&file).await?;
    names.sort();
    let mut expected = vec!["main".to_owned(), other.to_string()];
    expected.sort();
    assert_eq!(names, expected);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn two_apps_on_the_same_chats_do_not_delete_what_the_other_has_open() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();

    // Two libraries on one file stand for two windows of the app.
    let (first, closing_first) = library::begin(Place::File(file.clone()), &workers);
    let mut first_feed = first.feed.clone();
    let chat = first.shelf.new_chat(None);
    turn(&chat, "hello", Some("Hi.")).await?;
    listed(&mut first_feed, "the chat", |view| view.chats.len() == 1).await?;

    let (second, closing_second) = library::begin(Place::File(file), &workers);
    let mut second_feed = second.feed.clone();
    listed(&mut second_feed, "the chat", |view| view.chats.len() == 1).await?;
    second
        .intents
        .send(LibraryIntent::Delete(chat.id().clone()));
    let view = listed(&mut second_feed, "the refusal", |view| {
        view.notice.is_some()
    })
    .await?;
    assert_eq!(view.notice, Some(Notice::StillOpen));

    // The first window still has all of it, and goes on.
    turn(&chat, "still there?", Some("Yes.")).await?;
    let view = listed(&mut first_feed, "the second turn", |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 4)
    })
    .await?;
    assert_eq!(view.notice, None);

    closing_second.close().await;
    closing_first.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_keeps_nothing_lists_its_chats_while_it_runs() -> Outcome {
    let workers = tokio::runtime::Handle::current();
    let (bridge, closing) = library::begin(Place::Memory(Unsaved::Driven), &workers);
    let mut feed = bridge.feed.clone();
    assert_eq!(feed.latest().keeps, Keeps::WhileOpen(Unsaved::Driven));

    let chat = bridge.shelf.new_chat(None);
    turn(&chat, "hello", Some("Hi.")).await?;
    let view = listed(&mut feed, "the chat", |view| view.chats.len() == 1).await?;
    let saved = bridge.shelf.saved(&view.chats[0].conversation).await?;
    assert_eq!(texts(&saved), ["hello", "Hi."]);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cannot_be_opened_is_said_and_nothing_is_saved() -> Outcome {
    let folder = tempfile::tempdir()?;
    // A folder where the file should be.
    let file = folder.path().join("chats.db");
    std::fs::create_dir(&file)?;
    let workers = tokio::runtime::Handle::current();

    let (bridge, closing) = library::begin(Place::File(file), &workers);
    let mut feed = bridge.feed.clone();
    let view = listed(&mut feed, "why", |view| view.notice.is_some()).await?;
    assert!(matches!(view.notice, Some(Notice::Closed(_))));
    assert!(view.chats.is_empty());

    // A turn that ends is not saved, and nothing waits for that.
    let chat = bridge.shelf.new_chat(None);
    turn(&chat, "hello", Some("Hi.")).await?;
    let nothing = acton_ai::types::ConversationId::new();
    assert!(bridge.shelf.saved(&nothing).await.is_err());
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_is_listed_with_how_it_begins_its_folder_and_its_title() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();

    let (bridge, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut feed = bridge.feed.clone();
    let older = bridge.shelf.new_chat(Some("/home/dana/project".into()));
    turn(&older, "How do I get to Lisbon?", Some("By train.")).await?;
    let newer = bridge.shelf.new_chat(None);
    turn(&newer, "And to Porto?", Some("Also by train.")).await?;

    let view = listed(&mut feed, "both chats", |view| view.chats.len() == 2).await?;
    let of = |view: &LibraryView, chat: &OpenChat| {
        view.chats
            .iter()
            .find(|listed| listed.id == *chat.id())
            .cloned()
            .expect("the chat is listed")
    };
    let lisbon = of(&view, &older);
    assert_eq!(lisbon.opening.as_deref(), Some("How do I get to Lisbon?"));
    assert_eq!(lisbon.folder.as_deref(), Some("/home/dana/project"));
    assert_eq!(lisbon.title, None);
    assert_eq!(of(&view, &newer).folder, None);

    // A title is the person's name for the chat. It is trimmed by the
    // store, and giving one is not a use of the chat: the chat keeps its
    // time, and so its place in the list.
    bridge.intents.send(LibraryIntent::Rename {
        chat: older.id().clone(),
        title: Some("  Trip to Lisbon ".into()),
    });
    let view = listed(&mut feed, "the title", |view| {
        view.chats.iter().any(|chat| chat.title.is_some())
    })
    .await?;
    let titled = of(&view, &older);
    assert_eq!(titled.title.as_deref(), Some("Trip to Lisbon"));
    assert_eq!(titled.last_active, lisbon.last_active);
    assert_eq!(titled.opening, lisbon.opening);

    // It is still there when the app starts again, and can be taken away.
    closing.close().await;
    drop((older, newer));
    let (bridge, closing) = library::begin(Place::File(file), &workers);
    let mut feed = bridge.feed.clone();
    let view = listed(&mut feed, "the saved title", |view| {
        view.chats.iter().any(|chat| chat.title.is_some())
    })
    .await?;
    let titled = view
        .chats
        .iter()
        .find(|chat| chat.title.is_some())
        .cloned()
        .expect("one chat has a title");
    bridge.intents.send(LibraryIntent::Rename {
        chat: titled.id.clone(),
        title: None,
    });
    listed(&mut feed, "no title", |view| {
        view.chats.iter().all(|chat| chat.title.is_none())
    })
    .await?;

    // A title the store refuses is said, and the chat keeps what it had.
    bridge.intents.send(LibraryIntent::Rename {
        chat: titled.id,
        title: Some("x".repeat(4096).into()),
    });
    let view = listed(&mut feed, "the refusal", |view| view.notice.is_some()).await?;
    assert!(matches!(view.notice, Some(Notice::NotRenamed(_))));
    assert!(view.chats.iter().all(|chat| chat.title.is_none()));
    closing.close().await;
    Ok(())
}

/// Makes the file look as an engine with another version of the layout
/// left it.
async fn written_at(file: &Path, version: u32) -> Outcome {
    let (database, connection) = connect(&PersistenceConfig::new(file.to_string_lossy())).await?;
    connection
        .execute("UPDATE schema_version SET version = ?1", [version])
        .await?;
    drop((connection, database));
    Ok(())
}

async fn layout_of(file: &Path) -> Result<SchemaState, Box<dyn std::error::Error>> {
    Ok(schema_state(&PersistenceConfig::new(file.to_string_lossy())).await?)
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_an_older_version_wrote_are_copied_before_they_are_changed() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();

    let (bridge, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut feed = bridge.feed.clone();
    let chat = bridge.shelf.new_chat(None);
    turn(&chat, "keep this", Some("Kept.")).await?;
    let view = listed(&mut feed, "the chat", |view| view.chats.len() == 1).await?;
    // This version wrote the file, so there was nothing to copy.
    assert_eq!(view.notice, None);
    closing.close().await;
    drop(chat);

    let older = SCHEMA_VERSION - 1;
    written_at(&file, older).await?;
    assert_eq!(
        layout_of(&file).await?,
        SchemaState::Behind { found: older }
    );

    let (bridge, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut feed = bridge.feed.clone();
    let view = listed(&mut feed, "the chat again", |view| view.chats.len() == 1).await?;
    let copy = folder
        .path()
        .join(format!("chats.before-upgrade-from-{older}.db"));
    assert_eq!(
        view.notice,
        Some(Notice::CopiedFirst(copy.to_string_lossy().as_ref().into()))
    );
    closing.close().await;

    // The copy is the file as it was, whole, and its owner's alone. The
    // file itself is now this version's.
    assert_eq!(
        layout_of(&copy).await?,
        SchemaState::Behind { found: older }
    );
    assert_eq!(layout_of(&file).await?, SchemaState::Current);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(&copy)?.permissions().mode() & 0o777,
            0o600
        );
    }
    let kept = sessions_in(&copy).await?;
    assert_eq!(kept.len(), 1);

    // A copy that is there is never written over.
    written_at(&file, older).await?;
    let (bridge, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut feed = bridge.feed.clone();
    let view = listed(&mut feed, "a second copy", |view| view.notice.is_some()).await?;
    let second = folder
        .path()
        .join(format!("chats.before-upgrade-from-{older}.2.db"));
    assert_eq!(
        view.notice,
        Some(Notice::CopiedFirst(
            second.to_string_lossy().as_ref().into()
        ))
    );
    closing.close().await;
    assert!(second.is_file());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_a_newer_version_wrote_are_not_opened_and_the_window_is_told() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let newer = SCHEMA_VERSION + 5;
    written_at(&file, newer).await?;

    let (bridge, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut feed = bridge.feed.clone();
    let view = listed(&mut feed, "why there are no chats", |view| {
        view.notice.is_some()
    })
    .await?;
    let Some(Notice::Closed(why)) = &view.notice else {
        return Err(format!("the list said {:?}", view.notice).into());
    };
    assert!(why.contains("newer version"), "{why}");
    assert!(view.chats.is_empty());

    // A turn that ends now is not saved, and nothing waits for it.
    let chat = bridge.shelf.new_chat(None);
    turn(&chat, "is this kept?", Some("No.")).await?;
    closing.close().await;

    // Nothing was changed, and nothing was copied: there was no change to
    // copy before.
    assert_eq!(layout_of(&file).await?, SchemaState::Ahead { found: newer });
    let beside: Vec<String> = std::fs::read_dir(folder.path())?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("before-upgrade"))
        .collect();
    assert!(beside.is_empty(), "{beside:?}");
    Ok(())
}

/// How many messages the engine's store itself says each session in a
/// file holds. The library must be closed.
async fn messages_in(file: &Path) -> Result<Vec<(String, usize)>, Box<dyn std::error::Error>> {
    with_store(file, |store| async move {
        let listed = store.ask(ListSessions).await?.result?;
        Ok(listed
            .into_iter()
            .map(|session| (session.name, session.message_count))
            .collect())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_asked_for_just_before_the_app_closed_is_done() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();

    let (bridge, closing) = library::begin(Place::File(file.clone()), &workers);
    let chat = bridge.shelf.new_chat(None);
    turn(&chat, "one", Some("1")).await?;
    turn(&chat, "two", Some("2")).await?;
    bridge.intents.send(LibraryIntent::Rename {
        chat: chat.id().clone(),
        title: Some("Counting".into()),
    });
    // Closed at once. Nothing waited for the list to show anything.
    let name = chat.id().to_string();
    drop(chat);
    closing.close().await;

    assert_eq!(messages_in(&file).await?, [(name, 4)]);
    let (bridge, closing) = library::begin(Place::File(file), &workers);
    let mut feed = bridge.feed.clone();
    let view = listed(&mut feed, "the chat", |view| view.chats.len() == 1).await?;
    assert_eq!(view.chats[0].title.as_deref(), Some("Counting"));
    closing.close().await;
    Ok(())
}

/// Waits until the conversation an engine publishes looks the way `seen`
/// says.
async fn shown(
    feed: &mut Feed,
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
        Ok(None) => Err(format!("the session stopped before {what}").into()),
        Err(_) => Err(format!("the chat never showed {what}").into()),
    }
}

/// An engine on the scripted model whose chat is `chat`, going on with
/// what `carried` holds.
fn saving(pace: Pace, chat: &OpenChat, carried: Option<Carried>) -> Launch {
    let carried = Carried {
        saved: Some(chat.clone()),
        ..carried.unwrap_or_default()
    };
    Launch {
        carried: Some(carried),
        ..Launch::from(Model::Scripted(pace))
    }
}

fn ask(text: &str) -> Intent {
    Intent::Submit {
        text: text.to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_turn_of_a_chat_is_saved_when_it_ends_however_it_ends() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);

    // Nothing is saved for a chat in which nothing was said.
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    assert!(chats.latest().chats.is_empty());

    bridge.intents.send(ask("one"));
    shown(&mut bridge.feed, "the first answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    let view = listed(&mut chats, "the chat", |view| view.chats.len() == 1).await?;
    assert_eq!(&view.chats[0].id, chat.id());
    assert_eq!(view.chats[0].messages, 2);
    let conversation = view.chats[0].conversation.clone();

    // The chat goes on behind another engine, as when a model takes over
    // that the first engine did not have. It stays the chat it is.
    let carried = engine.carried();
    engine.shutdown().await?;
    let slow = Pace {
        first: Duration::from_secs(600),
        between: Duration::ZERO,
    };
    let (engine, mut bridge) = Engine::launch(saving(slow, &chat, Some(carried))).await?;

    // A turn that is stopped leaves its question.
    bridge.intents.send(ask("two"));
    shown(&mut bridge.feed, "the model had the question", |view| {
        view.live
            .as_ref()
            .is_some_and(|live| live.step == Step::Thinking)
    })
    .await?;
    bridge.intents.send(Intent::Stop);
    let view = shown(&mut bridge.feed, "the stop", |view| {
        view.live.is_none() && view.settled.len() == 4
    })
    .await?;
    assert_eq!(view.settled[3].ending, Ending::Stopped);
    let view = listed(&mut chats, "the stopped turn", |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 3)
    })
    .await?;
    assert_eq!(view.chats.len(), 1);
    assert_eq!(view.notice, None);

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;

    // The app starts again, and the chat reads back as the engine held it.
    let (library, closing) = library::begin(Place::File(file), &workers);
    let saved = library.shelf.saved(&conversation).await?;
    assert_eq!(texts(&saved), ["one", scripted::reply_for(1), "two"]);

    // With each turn is what the window showed of it besides: how it
    // ended, what it took, and where it was answered.
    let mut notes = library.shelf.noted(&conversation).await?;
    notes.sort_by_key(|kept| kept.question);
    let turns: Vec<usize> = notes.iter().map(|kept| kept.question).collect();
    assert_eq!(turns, [0, 1]);
    assert_eq!(notes[0].note.ending, note::Ending::Complete);
    assert!(notes[0].note.receipt.is_some());
    assert_eq!(notes[1].note.ending, note::Ending::Stopped);
    // Nobody counted what the stopped one used, and its receipt says so.
    let stopped = notes[1].note.receipt.as_ref().ok_or("no receipt")?;
    assert!(stopped.incomplete, "{stopped:?}");
    assert_eq!((stopped.input_tokens, stopped.output_tokens), (0, 0));
    for kept in &notes {
        let by = kept.note.answered_by.as_ref().ok_or("nothing says who")?;
        assert_eq!(by.provider, scripted::PROVIDER);
        assert_eq!(by.model, scripted::MODEL);
        // The app's own model sends nothing anywhere. The engine has no
        // word for that, so the app says it when it reads the chat back.
        assert_eq!(by.place, Sent::Unknown);
        assert_eq!(models::went_to(by), Sent::BuiltIn);
    }
    closing.close().await;
    Ok(())
}

/// A question whose turn was stopped can be tried again. It is saved once,
/// with both tries under it, and the chat reads back as the window showed
/// it.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_that_is_tried_again_is_saved_once_with_every_try() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);

    let slow = Pace {
        first: Duration::from_secs(600),
        between: Duration::ZERO,
    };
    let (engine, mut bridge) = Engine::launch(saving(slow, &chat, None)).await?;
    // There is nothing to try again yet.
    bridge.intents.send(Intent::Retry);
    bridge.intents.send(ask("one"));
    shown(&mut bridge.feed, "the model had the question", |view| {
        view.live
            .as_ref()
            .is_some_and(|live| live.step == Step::Thinking)
    })
    .await?;
    bridge.intents.send(Intent::Stop);
    let view = shown(&mut bridge.feed, "the stop", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    assert_eq!(view.retry(), Some(Retry::TryAgain));
    let carried = engine.carried();
    engine.shutdown().await?;

    // The next try is answered by another engine, as when the person picks
    // another model because the first one hangs.
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, Some(carried))).await?;
    bridge.intents.send(Intent::Retry);
    let view = shown(&mut bridge.feed, "the answer", |view| {
        view.live.is_none() && view.settled.len() == 3
    })
    .await?;
    assert_eq!(view.settled[1].ending, Ending::Stopped);
    assert_eq!(view.settled[2].ending, Ending::Complete);
    assert_eq!(&*view.settled[2].text, scripted::reply_for(1));
    // The model was asked one question, not two.
    let listing = listed(&mut chats, "the answer", |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 2)
    })
    .await?;
    let conversation = listing.chats[0].conversation.clone();
    let said = library.shelf.said(&conversation).await?;
    assert_eq!(texts(&said), ["one", scripted::reply_for(1)]);
    let notes = library.shelf.noted(&conversation).await?;
    let turns: Vec<usize> = notes.iter().map(|kept| kept.question).collect();
    assert_eq!(turns, [0, 0]);
    let again = finished(&row::rows(&said, &notes));
    assert_eq!(
        again.iter().map(showing).collect::<Vec<_>>(),
        view.settled.iter().map(showing).collect::<Vec<_>>()
    );

    // It has its answer now, so another try asks it once more.
    assert_eq!(view.retry(), Some(Retry::AskAgain));
    bridge.intents.send(Intent::Retry);
    shown(&mut bridge.feed, "the second answer", |view| {
        view.live.is_none() && view.settled.len() == 5
    })
    .await?;
    listed(&mut chats, "the second answer", |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 4)
    })
    .await?;
    let said = library.shelf.said(&conversation).await?;
    assert_eq!(
        texts(&said),
        ["one", scripted::reply_for(1), "one", scripted::reply_for(2)]
    );
    let notes = library.shelf.noted(&conversation).await?;
    let turns: Vec<usize> = notes.iter().map(|kept| kept.question).collect();
    assert_eq!(turns, [0, 0, 1]);

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// What a row shows, apart from the name it happens to have. The time a
/// turn took is kept to the millisecond.
fn showing(row: &Row) -> impl PartialEq + std::fmt::Debug + '_ {
    let receipt = row.receipt.as_ref().map(|receipt| {
        (
            receipt.elapsed.as_millis(),
            receipt.input_tokens,
            receipt.cached_tokens,
            receipt.output_tokens,
            &*receipt.turn,
        )
    });
    (
        (row.role, &*row.text, &*row.tools, &row.ending),
        (&*row.asked_of, &row.stand_in),
        receipt,
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_opened_again_shows_its_turns_as_the_window_showed_them() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let work = tempfile::tempdir()?;
    std::fs::write(work.path().join("notes.txt"), "fourteen lines")?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);

    // A turn that calls a tool, one that only answers, and one whose
    // change the person declines.
    let tools = ToolSetup::In {
        folder: work.path().canonicalize()?,
        changes: Changes::Ask,
        sandbox: Sandbox::Off,
    };
    let (engine, mut bridge) = Engine::launch(Launch {
        carried: Some(Carried {
            saved: Some(chat.clone()),
            ..Carried::default()
        }),
        ..Launch::new(Model::Scripted(Pace::INSTANT), tools)
    })
    .await?;
    bridge.intents.send(ask("list"));
    shown(&mut bridge.feed, "the listing", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    bridge.intents.send(ask("two"));
    shown(&mut bridge.feed, "the second answer", |view| {
        view.live.is_none() && view.settled.len() == 4
    })
    .await?;
    bridge.intents.send(ask("write new.txt"));
    // A question takes an answer once it has been up for a moment.
    let open = |view: &ChatView| {
        view.live
            .iter()
            .flat_map(|live| live.tools.iter())
            .find_map(|tool| match &tool.consent {
                Consent::Asking {
                    approval,
                    open: true,
                    ..
                } => Some(approval.clone()),
                _ => None,
            })
    };
    let asking = shown(&mut bridge.feed, "the question about the write", |view| {
        open(view).is_some()
    })
    .await?;
    let approval = open(&asking).ok_or("no question is open")?;
    bridge.intents.send(Intent::Answer {
        approval,
        answer: acton_ai_desktop::chat::Answer::No,
    });
    let before = shown(&mut bridge.feed, "the third answer", |view| {
        view.live.is_none() && view.settled.len() == 6
    })
    .await?;
    // What this test is about is on screen: a call that returned, a
    // receipt, and a call that was declined.
    assert!(matches!(
        before.settled[1].tools.first().map(|tool| &tool.progress),
        Some(Progress::Finished {
            success: true,
            output: Some(_),
            ..
        })
    ));
    assert!(before.settled[3].receipt.is_some());
    assert_eq!(
        before.settled[5].tools.first().map(|tool| &tool.consent),
        Some(&Consent::Declined { words: None })
    );
    let listed_chat = listed(&mut chats, "all three turns", |view| {
        view.chats.first().is_some_and(|chat| chat.messages >= 6)
    })
    .await?
    .chats[0]
        .clone();
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;

    // The app starts again and the person picks the chat.
    let (library, closing) = library::begin(Place::File(file), &workers);
    let reopened = library
        .shelf
        .open(&listed_chat)
        .await
        .map_err(|why| format!("{why:?}"))?;
    let again = finished(&reopened.rows);
    assert_eq!(again.len(), before.settled.len());
    for (again, before) in again.iter().zip(before.settled.iter()) {
        assert_eq!(showing(again), showing(before));
    }

    // The engine keeps each turn's tool work in its history: what the
    // model asked for and what came back, between a question and its
    // answer. It is saved with the chat, it is not drawn as rows of its
    // own, and it is not counted as something the person asked.
    let tool_work = |messages: &[Message]| -> Vec<Message> {
        messages
            .iter()
            .filter(|message| message.role == MessageRole::Tool || message.tool_calls.is_some())
            .cloned()
            .collect()
    };
    let said = library.shelf.said(&listed_chat.conversation).await?;
    let kept = tool_work(&said);
    assert_eq!(
        kept.iter()
            .filter(|message| message.role == MessageRole::Tool)
            .count(),
        2,
        "the listing and the declined write each left a result"
    );
    assert_eq!(note::questions(&said), 3);
    // The model gets it back when the chat goes on.
    assert_eq!(tool_work(&reopened.taken.opened.history), kept);
    let history = reopened.taken.opened.history.clone();
    let stored = said.len();
    let chats_file = library.feed.clone();
    let (engine, mut bridge) = Engine::launch(Launch {
        carried: Some(Carried::from(reopened)),
        ..Launch::new(
            Model::Scripted(Pace::INSTANT),
            ToolSetup::In {
                folder: work.path().canonicalize()?,
                changes: Changes::Ask,
                sandbox: Sandbox::Off,
            },
        )
    })
    .await?;
    bridge.intents.send(ask("four"));
    shown(&mut bridge.feed, "the fourth answer", |view| {
        view.live.is_none() && view.settled.len() == 8
    })
    .await?;
    let went_on = engine.carried().messages;
    assert_eq!(went_on.get(..history.len()), Some(&history[..]));
    let mut chats = chats_file;
    listed(&mut chats, "the fourth turn", |view| {
        view.chats
            .first()
            .is_some_and(|chat| chat.messages >= stored + 2)
    })
    .await?;
    engine.shutdown().await?;

    // The fourth turn's note is on the fourth question, counted over what
    // the store holds, tool work and all.
    let mut notes = library.shelf.noted(&listed_chat.conversation).await?;
    notes.sort_by_key(|kept| kept.question);
    let turns: Vec<usize> = notes.iter().map(|kept| kept.question).collect();
    assert_eq!(turns, [0, 1, 2, 3]);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_ends_as_the_app_closes_is_still_saved() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;

    bridge.intents.send(ask("one"));
    shown(&mut bridge.feed, "the answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    // Closed at once, in the order the app closes: the engine, then the
    // saved chats. Nothing waited for the list to show the turn.
    engine.shutdown().await?;
    let name = chat.id().to_string();
    drop(chat);
    closing.close().await;

    // The turn itself is in the file, not only the chat's name.
    assert_eq!(messages_in(&file).await?, [(name, 2)]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_the_app_closes_on_is_saved_with_what_had_been_shown_of_it() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);
    let slow = Pace {
        first: Duration::from_secs(600),
        between: Duration::ZERO,
    };
    let (engine, mut bridge) = Engine::launch(saving(slow, &chat, None)).await?;

    bridge.intents.send(ask("one"));
    shown(&mut bridge.feed, "the model had the question", |view| {
        view.live
            .as_ref()
            .is_some_and(|live| live.step == Step::Thinking)
    })
    .await?;
    // The app closes while the model is still thinking. The session stops
    // the turn and saves what there is of it.
    engine.shutdown().await?;
    let view = listed(&mut chats, "the question", |view| view.chats.len() == 1).await?;
    let conversation = view.chats[0].conversation.clone();
    drop(chat);
    closing.close().await;

    let (library, closing) = library::begin(Place::File(file), &workers);
    let said = library.shelf.said(&conversation).await?;
    assert_eq!(texts(&said), ["one"]);
    let notes = library.shelf.noted(&conversation).await?;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].question, 0);
    assert_eq!(
        notes[0].note.ending,
        note::Ending::Left,
        "{:?}",
        notes[0].note
    );
    assert_eq!(
        notes[0].note.answered_by.as_ref().map(models::went_to),
        Some(Sent::BuiltIn)
    );
    // Opened again, it says that the person left, not that nothing is on
    // record.
    let rows = finished(&row::rows(&said, &notes));
    assert_eq!(rows[1].ending, Ending::Left);
    closing.close().await;
    Ok(())
}

/// The model is told of an answer that broke off with the next question. The
/// engine puts what it had written and the note about it before that
/// question, and the window shows neither: the answer's row has the text.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_was_left_while_it_was_answered_goes_on_with_what_was_written() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let chat = library.shelf.new_chat(None);
    let one_piece = Pace {
        first: Duration::ZERO,
        between: Duration::from_secs(600),
    };
    let (engine, mut bridge) = Engine::launch(saving(one_piece, &chat, None)).await?;
    bridge.intents.send(ask("one"));
    shown(&mut bridge.feed, "the first piece", |view| {
        view.live.as_ref().is_some_and(|live| !live.text.is_empty())
    })
    .await?;
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;

    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let reopened = the_only_chat(&library).await?;
    let (engine, mut bridge) = Engine::launch(Launch {
        carried: Some(Carried::from(reopened)),
        ..Launch::from(Model::Scripted(Pace::INSTANT))
    })
    .await?;
    let view = bridge.feed.latest();
    let left = view.settled[1].clone();
    assert_eq!(left.ending, Ending::Left);
    let begins = left.text.trim_end();
    assert!(!begins.is_empty() && scripted::reply_for(1).starts_with(begins));
    assert_eq!(view.retry(), Some(Retry::TryAgain));

    let drawn = answered(&mut bridge, "two", 2).await?;
    assert_eq!(drawn, ["one", &*left.text, "two", scripted::reply_for(2)]);
    engine.shutdown().await?;
    closing.close().await;

    // It reads back that way too, with the note in the messages.
    let (library, closing) = library::begin(Place::File(file), &workers);
    let reopened = the_only_chat(&library).await?;
    let again = finished(&reopened.rows);
    let again: Vec<&str> = again.iter().map(|row| &*row.text).collect();
    assert_eq!(again, drawn);
    closing.close().await;
    Ok(())
}

/// A chat is in the store from the moment an engine opens it. One in which
/// nothing was said goes when it is left, or at the next start when the app
/// did not get to that. One that another window has open stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_in_which_nothing_was_said_leaves_nothing_behind() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let took = |why| format!("{why:?}");

    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut list = library.feed.clone();
    let said = library.shelf.new_chat(None);
    let unsaid = library.shelf.new_chat(None);
    let left = library.shelf.new_chat(None);
    turn(&said, "one", Some("uno")).await?;
    unsaid.take().await.map_err(took)?;
    left.take().await.map_err(took)?;
    left.leave().await;
    library.intents.send(LibraryIntent::Refresh);
    let view = listed(&mut list, "the chat", |view| view.chats.len() == 1).await?;
    assert_eq!(view.chats[0].id, *said.id());
    // The app closes with two of them open, as when it is killed.
    closing.close().await;
    let mut names = sessions_in(&file).await?;
    names.sort();
    let mut both = vec![said.id().to_string(), unsaid.id().to_string()];
    both.sort();
    assert_eq!(names, both);

    // Another window has an empty chat open as this one starts.
    let (other, other_closing) = library::begin(Place::File(file.clone()), &workers);
    let new = other.shelf.new_chat(None);
    new.take().await.map_err(took)?;
    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut list = library.feed.clone();
    listed(&mut list, "the chat", |view| view.chats.len() == 1).await?;
    closing.close().await;
    turn(&new, "two", Some("dos")).await?;
    other_closing.close().await;

    let mut names = sessions_in(&file).await?;
    names.sort();
    let mut both = vec![said.id().to_string(), new.id().to_string()];
    both.sort();
    assert_eq!(names, both);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_chat_is_opened_again_and_goes_on_as_the_chat_it_is() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut chats = library.feed.clone();

    // Two chats, each with a turn, and the app closes.
    for question in ["one", "another"] {
        let chat = library.shelf.new_chat(None);
        let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
        bridge.intents.send(ask(question));
        shown(&mut bridge.feed, "the answer", |view| {
            view.live.is_none() && view.settled.len() == 2
        })
        .await?;
        engine.shutdown().await?;
    }
    listed(&mut chats, "both chats", |view| view.chats.len() == 2).await?;
    closing.close().await;

    // The next start lists them, and the person picks the first one.
    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut chats = library.feed.clone();
    let view = listed(&mut chats, "both chats again", |view| view.chats.len() == 2).await?;
    let mut picked = None;
    for chat in view.chats.iter() {
        let said = library.shelf.said(&chat.conversation).await?;
        if said.first().is_some_and(|first| first.text() == "one") {
            picked = Some(chat.clone());
        }
    }
    let picked = picked.ok_or("the first chat is not in the list")?;
    let reopened = library
        .shelf
        .open(&picked)
        .await
        .map_err(|why| format!("{why:?}"))?;
    assert_eq!(reopened.chat.id(), &picked.id);

    // It is drawn as it was said, before anything is asked.
    let (engine, mut bridge) = Engine::launch(Launch {
        carried: Some(Carried::from(reopened)),
        ..Launch::from(Model::Scripted(Pace::INSTANT))
    })
    .await?;
    assert_eq!(engine.chat().as_ref(), Some(&picked.id));
    let view = bridge.feed.latest();
    let drawn: Vec<(Role, &str)> = view
        .settled
        .iter()
        .map(|row| (row.role, &*row.text))
        .collect();
    assert_eq!(
        drawn,
        [
            (Role::User, "one"),
            (Role::Assistant, scripted::reply_for(1))
        ]
    );

    // The model has the chat too: this is its second question. The turn
    // goes into the same saved chat, and no third one is made.
    bridge.intents.send(ask("two"));
    let view = shown(&mut bridge.feed, "the second answer", |view| {
        view.live.is_none() && view.settled.len() == 4
    })
    .await?;
    assert_eq!(&*view.settled[3].text, scripted::reply_for(2));
    let view = listed(&mut chats, "the second turn", |view| {
        view.chats
            .iter()
            .any(|chat| chat.id == picked.id && chat.messages == 4)
    })
    .await?;
    assert_eq!(view.chats.len(), 2);
    // The chat that was used last is first in the list.
    assert_eq!(view.chats[0].id, picked.id);

    engine.shutdown().await?;
    let saved = library.shelf.said(&picked.conversation).await?;
    assert_eq!(
        texts(&saved),
        ["one", scripted::reply_for(1), "two", scripted::reply_for(2)]
    );
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_is_found_by_its_title_and_by_its_first_and_last_question() -> Outcome {
    let folder = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let file = folder.path().join("chats.db");
    let (library, closing) = library::begin(Place::File(file), &workers);
    let mut feed = library.feed.clone();

    let trip = library.shelf.new_chat(None);
    turn(&trip, "How do I get to Lisbon?", Some("By train.")).await?;
    turn(&trip, "What does that cost?", Some("A hundred.")).await?;
    turn(&trip, "And back from Porto?", Some("The same way.")).await?;
    let other = library.shelf.new_chat(None);
    turn(&other, "Explain this error", None).await?;
    library.intents.send(LibraryIntent::Rename {
        chat: trip.id().clone(),
        title: Some("Summer".into()),
    });
    let view = listed(&mut feed, "both chats and the title", |view| {
        view.chats.len() == 2 && view.chats.iter().any(|chat| chat.title.is_some())
    })
    .await?;

    let found = |words: &str| -> Vec<_> {
        let chats = view.chats.iter().filter(|chat| chat.is_found(words));
        chats.map(|chat| chat.id.clone()).collect()
    };
    for words in ["SUMMER", "lisbon", "porto", " porto  summer lisbon "] {
        assert_eq!(found(words), [trip.id().clone()], "{words}");
    }
    assert_eq!(found("error"), [other.id().clone()]);
    // A question in between, an answer, words of two chats, and the ID
    // that nobody sees.
    let id = trip.id().to_string();
    for words in ["cost", "hundred", "lisbon error", id.as_str()] {
        assert_eq!(found(words), [], "{words}");
    }
    assert_eq!(found("").len(), 2);

    // The question it was found by is there to be shown.
    let trip_listed = view.chats.iter().find(|chat| &chat.id == trip.id());
    let latest = trip_listed.and_then(|chat| chat.latest.as_deref());
    assert_eq!(latest, Some("And back from Porto?"));

    trip.leave().await;
    other.leave().await;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_is_open_in_one_window_at_a_time() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    // Two windows of the app on the same chats.
    let (here, here_closing) = library::begin(Place::File(file.clone()), &workers);
    let (there, there_closing) = library::begin(Place::File(file), &workers);

    let chat = here.shelf.new_chat(None);
    turn(&chat, "hello", Some("Hi.")).await?;
    // The other window reads the list when it is asked to, so it is asked
    // once the turn is in the file.
    let mut seen_here = here.feed.clone();
    listed(&mut seen_here, "the chat", |view| view.chats.len() == 1).await?;
    let mut seen_there = there.feed.clone();
    there.intents.send(LibraryIntent::Refresh);
    let view = listed(&mut seen_there, "the other window's chat", |view| {
        view.chats.len() == 1
    })
    .await?;
    let listed_there = view.chats[0].clone();
    // Its list says who has the chat. The first window's own does not call
    // it open elsewhere.
    assert!(listed_there.elsewhere);
    assert!(!seen_here.latest().chats[0].elsewhere);

    // The first window has it open, so the second one is refused, and
    // may ask as often as it likes.
    for _ in 0..2 {
        assert_eq!(
            there.shelf.open(&listed_there).await.map(|_| ()),
            Err(NotOpened::Elsewhere)
        );
    }

    // The first window lets it go, and the second one has it.
    chat.leave().await;
    there.intents.send(LibraryIntent::Refresh);
    listed(&mut seen_there, "that the chat is free", |view| {
        !view.chats[0].elsewhere
    })
    .await?;
    let reopened = there
        .shelf
        .open(&listed_there)
        .await
        .map_err(|why| format!("{why:?}"))?;
    assert_eq!(texts(&reopened.taken.opened.history), ["hello", "Hi."]);
    // Now the first one is refused.
    assert_eq!(
        here.shelf.open(&listed_there).await.map(|_| ()),
        Err(NotOpened::Elsewhere)
    );
    // Asked to delete it, the first one says no, and its list says why.
    here.intents
        .send(LibraryIntent::Delete(listed_there.id.clone()));
    let view = listed(&mut seen_here, "who has the chat", |view| {
        view.chats[0].elsewhere
    })
    .await?;
    assert_eq!(view.notice, Some(Notice::StillOpen));

    reopened.chat.leave().await;
    here_closing.close().await;
    there_closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_was_deleted_since_it_was_listed_is_said_to_be_gone() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (here, here_closing) = library::begin(Place::File(file.clone()), &workers);
    let (there, there_closing) = library::begin(Place::File(file), &workers);

    let chat = here.shelf.new_chat(None);
    turn(&chat, "hello", Some("Hi.")).await?;
    let mut seen_here = here.feed.clone();
    let view = listed(&mut seen_here, "the chat", |view| view.chats.len() == 1).await?;
    let stale = view.chats[0].clone();
    chat.leave().await;

    // The other window deletes it. This one still lists it.
    let mut seen_there = there.feed.clone();
    there.intents.send(LibraryIntent::Refresh);
    listed(&mut seen_there, "the chat", |view| view.chats.len() == 1).await?;
    there.intents.send(LibraryIntent::Delete(stale.id.clone()));
    listed(&mut seen_there, "no chat", |view| view.chats.is_empty()).await?;
    assert_eq!(seen_here.latest().chats.len(), 1);

    assert_eq!(
        here.shelf.open(&stale).await.map(|_| ()),
        Err(NotOpened::Gone)
    );
    // Nothing of it is held: it can be asked for again, with the same
    // answer, and the list says so once it is read again.
    assert_eq!(
        here.shelf.open(&stale).await.map(|_| ()),
        Err(NotOpened::Gone)
    );
    here.intents.send(LibraryIntent::Refresh);
    listed(&mut seen_here, "no chat", |view| view.chats.is_empty()).await?;

    here_closing.close().await;
    there_closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_goes_back_keeps_what_it_held_as_a_chat_of_its_own() -> Outcome {
    let folder = tempfile::tempdir()?;
    let place = Place::File(folder.path().join("chats.db"));
    let (bridge, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let mut feed = bridge.feed.clone();
    let chat = bridge.shelf.new_chat(None);
    for (asked, answered) in [("one", "1"), ("two", "2"), ("three", "3")] {
        turn(&chat, asked, Some(answered)).await?;
    }
    bridge.intents.send(LibraryIntent::Rename {
        chat: chat.id().clone(),
        title: Some("Counting".into()),
    });

    go_back(&chat, "two", 2).await?;

    // It goes on as the shorter one, under its own name.
    turn(&chat, "zwei", Some("2")).await?;
    chat.leave().await;
    let view = listed(&mut feed, "both chats", |view| {
        view.chats.len() == 2 && view.chats.iter().any(|chat| chat.messages == 4)
    })
    .await?;
    let (own, aside): (Vec<_>, Vec<_>) = view
        .chats
        .iter()
        .partition(|listed| listed.id == *chat.id());
    assert_eq!(own[0].title.as_deref(), Some("Counting"));
    assert_eq!(own[0].set_aside, None);
    assert_eq!(aside[0].messages, 6);
    let mark = aside[0].set_aside.as_ref().ok_or("it is not marked")?;
    assert_eq!(mark.by, own[0].conversation);
    assert_eq!(&*mark.before, "two");
    assert_eq!(aside[0].under.as_ref(), Some(chat.id()));
    assert_eq!(own[0].under, None);

    // Before either is deleted, the person hears that the other one has
    // some of the same messages.
    for (asked, other) in [(own[0], aside[0]), (aside[0], own[0])] {
        bridge
            .intents
            .send(LibraryIntent::ThinkOfDeleting(asked.id.clone()));
        let view = listed(&mut feed, "who shares", |view| {
            view.shared
                .as_ref()
                .is_some_and(|shared| shared.chat == asked.id)
        })
        .await?;
        let shared = view.shared.ok_or("it was there")?;
        assert_eq!(shared.also_in, std::slice::from_ref(&other.id));
    }

    // Nobody has the other one open, so it can be opened.
    let earlier = bridge
        .shelf
        .open(aside[0])
        .await
        .map_err(|why| format!("{why:?}"))?;
    assert_eq!(
        texts(&earlier.taken.opened.history),
        ["one", "1", "two", "2", "three", "3"]
    );
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_picked_from_an_older_list_is_opened_as_it_is_saved_now() -> Outcome {
    let folder = tempfile::tempdir()?;
    let place = Place::File(folder.path().join("chats.db"));
    let (bridge, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let mut feed = bridge.feed.clone();
    let chat = bridge.shelf.new_chat(None);
    turn(&chat, "one", Some("1")).await?;
    turn(&chat, "two", Some("2")).await?;
    let older = listed(&mut feed, "both turns", |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 4)
    })
    .await?;
    go_back(&chat, "two", 2).await?;

    let opened = bridge
        .shelf
        .open(&older.chats[0])
        .await
        .map_err(|why| format!("{why:?}"))?;
    assert_ne!(*opened.chat.conversation(), older.chats[0].conversation);
    assert_eq!(texts(&opened.taken.opened.history), ["one", "1"]);
    closing.close().await;
    Ok(())
}

/// Has the store refuse what is said in any chat, or take it again.
async fn refuse_messages(file: &Path, refuse: bool) -> Outcome {
    let (database, connection) = connect(&PersistenceConfig::new(file.to_string_lossy())).await?;
    let change = if refuse {
        "CREATE TRIGGER full BEFORE INSERT ON messages \
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END"
    } else {
        "DROP TRIGGER full"
    };
    connection.execute(change, ()).await?;
    drop((connection, database));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_the_store_refused_stays_on_screen_when_another_engine_goes_on() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    bridge.intents.send(ask("one"));
    shown(&mut bridge.feed, "the first answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    listed(&mut chats, "the chat", |view| view.chats.len() == 1).await?;

    refuse_messages(&file, true).await?;
    bridge.intents.send(ask("two"));
    shown(&mut bridge.feed, "the second answer", |view| {
        view.live.is_none() && view.settled.len() == 4
    })
    .await?;
    listed(&mut chats, "why it is not saved", |view| {
        matches!(view.notice, Some(Notice::NotSaved(_)))
    })
    .await?;
    let carried = engine.carried();
    engine.shutdown().await?;
    refuse_messages(&file, false).await?;

    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, Some(carried))).await?;
    bridge.intents.send(ask("three"));
    let view = shown(&mut bridge.feed, "the third answer", |view| {
        view.live.is_none() && view.settled.len() == 6
    })
    .await?;
    let on_screen: Vec<&str> = view.settled.iter().map(|row| &*row.text).collect();
    assert_eq!(
        (on_screen[0], on_screen[2], on_screen[4]),
        ("one", "two", "three")
    );
    let conversation = chat.conversation().clone();
    engine.shutdown().await?;

    // What was said went into the file with the next turn. What the window
    // showed beside it did not, so that turn has no receipt when the chat is
    // opened again, and the notes of the others are still where they belong.
    let said = library.shelf.said(&conversation).await?;
    assert_eq!(texts(&said), on_screen);
    let notes = library.shelf.noted(&conversation).await?;
    let questions: Vec<usize> = notes.iter().map(|kept| kept.question).collect();
    assert_eq!(questions, [0, 2]);
    drop(chat);
    closing.close().await;
    Ok(())
}

/// Asks `text` in an engine whose chat has `before` rows, and waits until
/// the answer is there. Gives what is on screen then.
async fn answered(
    bridge: &mut Bridge,
    text: &str,
    before: usize,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    bridge.intents.send(ask(text));
    let view = shown(&mut bridge.feed, "the answer", |view| {
        view.live.is_none() && view.settled.len() == before + 2
    })
    .await?;
    let texts = view.settled.iter().map(|row| row.text.to_string());
    Ok(texts.collect())
}

/// The only chat there is, as this window opens it now.
async fn the_only_chat(window: &LibraryBridge) -> Result<Reopened, Box<dyn std::error::Error>> {
    let mut feed = window.feed.clone();
    window.intents.send(LibraryIntent::Refresh);
    let view = listed(&mut feed, "the chat", |view| view.chats.len() == 1).await?;
    let opened = window.shelf.open(&view.chats[0]).await;
    Ok(opened.map_err(|why| format!("{why:?}"))?)
}

/// What was said in the chats of `file`, one text for each message, by the
/// name of the chat. The library must be closed.
async fn said_in(file: &Path) -> Result<Vec<(String, Vec<String>)>, Box<dyn std::error::Error>> {
    with_store(file, |store| async move {
        let sessions = store.ask(ListSessions).await?.result?;
        let mut chats = Vec::new();
        for session in sessions {
            let conversation_id = session.conversation_id;
            let said = store.ask(LoadConversation { conversation_id }).await?;
            chats.push((session.name, texts(&said.result?)));
        }
        Ok(chats)
    })
    .await
}

/// The two chats that came of one: `first` as another window left it, and
/// one of its own with `ours`. Neither has anything of the other.
async fn are_apart(file: &Path, first: &OpenChat, theirs: &[String], ours: &[String]) -> Outcome {
    let chats = said_in(file).await?;
    assert_eq!(chats.len(), 2, "{chats:?}");
    for (name, said) in chats {
        let expected = if name == first.id().to_string() {
            theirs
        } else {
            ours
        };
        assert_eq!(said, expected);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_another_window_went_on_with_between_two_engines_is_not_written_into() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (here, here_closing) = library::begin(Place::File(file.clone()), &workers);
    let (there, there_closing) = library::begin(Place::File(file.clone()), &workers);

    let chat = here.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    let first = answered(&mut bridge, "one", 0).await?;
    let carried = engine.carried();
    engine.shutdown().await?;

    // The other window has it for a moment, and adds to it.
    let theirs = the_only_chat(&there).await?.chat;
    turn(&theirs, "two, from there", Some("Yes.")).await?;
    theirs.leave().await;

    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, Some(carried))).await?;
    let mut feed = here.feed.clone();
    listed(&mut feed, "that they went apart", |view| {
        view.notice == Some(Notice::WentOnElsewhere)
    })
    .await?;
    assert!(engine.chat().is_some_and(|now| now != *chat.id()));
    let ours = answered(&mut bridge, "two", 2).await?;
    assert_eq!(ours[0], "one");

    // The engine after that goes on with the chat it is now.
    let own = engine.chat();
    let carried = engine.carried();
    engine.shutdown().await?;
    let (engine, mut bridge) = Engine::launch(Launch {
        carried: Some(carried),
        ..Launch::from(Model::Scripted(Pace::INSTANT))
    })
    .await?;
    assert_eq!(engine.chat(), own);
    let ours = answered(&mut bridge, "three", 4).await?;
    engine.shutdown().await?;
    here_closing.close().await;
    there_closing.close().await;

    let theirs = [first, vec!["two, from there".into(), "Yes.".into()]].concat();
    are_apart(&file, &chat, &theirs, &ours).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_another_window_had_open_for_a_while_is_not_written_into_later() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (here, here_closing) = library::begin(Place::File(file.clone()), &workers);
    let (there, there_closing) = library::begin(Place::File(file.clone()), &workers);

    let chat = here.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    answered(&mut bridge, "one", 0).await?;
    let carried = engine.carried();
    engine.shutdown().await?;

    // The other window has it open as the next engine starts, which goes
    // on without saving, and says why.
    let theirs = the_only_chat(&there).await?;
    let (window, mut said) = Engine::launch(Launch {
        carried: Some(Carried::from(theirs)),
        ..Launch::from(Model::Scripted(Pace::INSTANT))
    })
    .await?;
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, Some(carried))).await?;
    let mut feed = here.feed.clone();
    listed(&mut feed, "why nothing is saved", |view| {
        matches!(view.notice, Some(Notice::NotSaved(_)))
    })
    .await?;
    assert_eq!(engine.chat(), None);
    answered(&mut bridge, "two", 2).await?;
    let carried = engine.carried();
    engine.shutdown().await?;

    // Both have as many messages now. They are still not the same.
    let theirs = answered(&mut said, "two, from there", 2).await?;
    window.shutdown().await?;

    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, Some(carried))).await?;
    listed(&mut feed, "that they went apart", |view| {
        view.notice == Some(Notice::WentOnElsewhere)
    })
    .await?;
    let ours = answered(&mut bridge, "three", 4).await?;
    engine.shutdown().await?;
    here_closing.close().await;
    there_closing.close().await;

    are_apart(&file, &chat, &theirs, &ours).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_another_window_only_looked_at_goes_on_as_the_chat_it_is() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (here, here_closing) = library::begin(Place::File(file.clone()), &workers);
    let (there, there_closing) = library::begin(Place::File(file.clone()), &workers);

    let chat = here.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    answered(&mut bridge, "one", 0).await?;
    let carried = engine.carried();
    engine.shutdown().await?;
    let theirs = the_only_chat(&there).await?.chat;
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, Some(carried))).await?;
    answered(&mut bridge, "two", 2).await?;
    let carried = engine.carried();
    engine.shutdown().await?;
    theirs.leave().await;

    // What could not be saved then is saved now.
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, Some(carried))).await?;
    assert_eq!(engine.chat().as_ref(), Some(chat.id()));
    let on_screen = answered(&mut bridge, "three", 4).await?;
    engine.shutdown().await?;
    here_closing.close().await;
    there_closing.close().await;
    assert_eq!(said_in(&file).await?, [(chat.id().to_string(), on_screen)]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_another_window_went_back_in_is_not_written_into() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    let workers = tokio::runtime::Handle::current();
    let (here, here_closing) = library::begin(Place::File(file.clone()), &workers);
    let (there, there_closing) = library::begin(Place::File(file.clone()), &workers);

    let chat = here.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    let first = answered(&mut bridge, "one", 0).await?;
    let both = answered(&mut bridge, "two", 2).await?;
    let carried = engine.carried();
    engine.shutdown().await?;

    // Nothing was added there. The chat is shorter, and all of what it has
    // is known here.
    let theirs = the_only_chat(&there).await?.chat;
    go_back(&theirs, "two", 2).await?;

    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, Some(carried))).await?;
    assert!(engine.chat().is_some_and(|now| now != *chat.id()));
    let ours = answered(&mut bridge, "three", 4).await?;
    engine.shutdown().await?;
    here_closing.close().await;
    there_closing.close().await;

    let mut said: Vec<_> = said_in(&file).await?;
    said.sort_by_key(|(_, said)| said.len());
    assert_eq!(said[0], (chat.id().to_string(), first));
    assert_eq!((&said[1].1, &said[2].1), (&both, &ours));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_held_for_a_question_is_let_go_when_nobody_goes_on_with_it() -> Outcome {
    let folder = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);
    let mut feed = library.feed.clone();
    let chat = library.shelf.new_chat(None);
    turn(&chat, "hello", Some("Hi.")).await?;
    chat.leave().await;
    let only = listed(&mut feed, "the chat", |view| view.chats.len() == 1)
        .await?
        .chats[0]
        .clone();
    let open = async || {
        let opened = library.shelf.open(&only).await;
        let reopened = opened.map_err(|why| format!("{why:?}"))?;
        Ok::<_, String>(Held::new(reopened, library.intents.clone()))
    };

    // Somebody goes on with it, so it stays theirs and cannot be deleted.
    let taken = open().await?.go_on().ok_or("it was held")?;
    library.intents.send(LibraryIntent::Delete(only.id.clone()));
    let view = listed(&mut feed, "the refusal", |view| view.notice.is_some()).await?;
    assert_eq!(view.notice, Some(Notice::StillOpen));
    library.intents.send(LibraryIntent::NoticeRead);
    taken.chat.leave().await;

    // Nobody does, and what the window sends next finds it free.
    drop(open().await?);
    library.intents.send(LibraryIntent::Delete(only.id.clone()));
    let view = listed(&mut feed, "an empty list", |view| view.chats.is_empty()).await?;
    assert_eq!(view.notice, None);
    closing.close().await;
    Ok(())
}
