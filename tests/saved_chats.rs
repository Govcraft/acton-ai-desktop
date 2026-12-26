//! The saved chats, through the real library actor and the engine's real
//! store, with no window and no model.
//!
//! The test stands where a session and the window stand: it reports turns
//! through the shelf, sends intents, and reads the list from the feed. The
//! file is always one of the test's own.

use std::path::Path;
use std::time::Duration;

use acton_ai::memory::{
    CreateSession, InitMemoryStore, ListSessions, MemoryStore, PersistenceConfig,
};
use acton_ai::messages::Message;
use acton_ai::prelude::ActorHost;
use acton_ai::types::AgentId;
use acton_ai_desktop::library::{
    self, Keeps, LibraryFeed, LibraryIntent, LibraryView, Notice, OpenChat, Place, Unsaved,
};
use acton_reactive::prelude::*;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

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

/// Reports a turn of `chat` the way a session does when one ends.
async fn turn(chat: &OpenChat, asked: &str, answered: Option<&str>) {
    chat.turn_ended(
        "Be brief.".into(),
        vec![Message::user(asked)],
        Vec::new(),
        answered.map(Message::assistant).into_iter().collect(),
    )
    .await;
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
    let chat = bridge.shelf.new_chat().await;

    turn(&chat, "hello", Some("Hi.")).await;
    let view = listed(&mut feed, "the chat", |view| view.chats.len() == 1).await?;
    assert_eq!(&view.chats[0].id, chat.id());
    assert_eq!(view.chats[0].messages, 2);
    assert_eq!(view.notice, None);

    // A turn that was stopped is a question with no answer.
    turn(&chat, "and then?", None).await;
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
            .ask(CreateSession {
                name: "main".to_owned(),
                agent_id: AgentId::new(),
                system_prompt: None,
                metadata: None,
                project: None,
            })
            .await?
            .result?;
        Ok(())
    })
    .await?;

    let (bridge, closing) = library::begin(Place::File(file.clone()), &workers);
    let mut feed = bridge.feed.clone();
    let chat = bridge.shelf.new_chat().await;
    let other = bridge.shelf.new_chat().await;
    turn(&chat, "one", Some("1")).await;
    turn(&other, "two", Some("2")).await;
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
    drop(chat);
    bridge.intents.send(LibraryIntent::Delete(closed));
    let view = listed(&mut feed, "one chat fewer", |view| view.chats.len() == 1).await?;
    assert_eq!(view.chats[0].id, other);
    assert_eq!(view.notice, None);
    closing.close().await;

    // Its lock file went with it. The other chat's stays for next time.
    let locks: Vec<String> = std::fs::read_dir(folder.path().join("chat-locks"))?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(locks, [format!("{other}.lock")]);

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
    let chat = first.shelf.new_chat().await;
    turn(&chat, "hello", Some("Hi.")).await;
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
    turn(&chat, "still there?", Some("Yes.")).await;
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

    let chat = bridge.shelf.new_chat().await;
    turn(&chat, "hello", Some("Hi.")).await;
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
    let chat = bridge.shelf.new_chat().await;
    turn(&chat, "hello", Some("Hi.")).await;
    let nothing = acton_ai::types::ConversationId::new();
    assert!(bridge.shelf.saved(&nothing).await.is_err());
    closing.close().await;
    Ok(())
}
