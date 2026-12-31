//! What the person types is kept with each saved chat, so that it can be
//! found again from another one: through the real engine and the real
//! library, with no window. The model is a script.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::types::ConversationId;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Intent, Stands};
use acton_ai_desktop::engine::{self, Carried, Engine, Opened};
use acton_ai_desktop::library::{
    self, LibraryBridge, LibraryIntent, LibraryView, Listed, OpenChat, Place,
};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_testkit::{MockServer, Round};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// The key the setup file has for the model's server. Made up.
const KEY: &str = "sk-made-up-0123456789";

async fn until(bridge: &mut Bridge, seen: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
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

async fn listed(
    library: &LibraryBridge,
    seen: impl Fn(&LibraryView) -> bool,
) -> Fallible<LibraryView> {
    let mut feed = library.feed.clone();
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if seen(&view) {
                return Ok(view);
            }
            if !feed.changed().await {
                return Err("the library stopped first".into());
            }
        }
    })
    .await?
}

/// Sends `text` and waits until the chat has `rows` rows and rests.
async fn say(bridge: &mut Bridge, text: &str, rows: usize) -> Outcome {
    bridge.intents.send(Intent::Submit {
        text: text.to_owned(),
    });
    until(bridge, |view| {
        view.live.is_none() && view.running.is_none() && view.settled.len() == rows
    })
    .await?;
    Ok(())
}

/// What was typed in the chats `of`, as a search in this chat has it.
async fn typed(
    bridge: &mut Bridge,
    of: &[&ConversationId],
) -> Fallible<Vec<(ConversationId, Vec<String>)>> {
    let of = of.iter().map(|chat| (*chat).clone()).collect();
    bridge.intents.send(Intent::ReadTyped { of });
    let view = until(bridge, |view| view.typed_elsewhere.is_some()).await?;
    // Once the search is over the view lets go of it.
    bridge.intents.send(Intent::ReadTyped { of: Vec::new() });
    until(bridge, |view| view.typed_elsewhere.is_none()).await?;
    Ok(view.typed_elsewhere.ok_or("it was there")?.to_vec())
}

/// Opens the engine on a model that is a script, with what `carried` holds.
async fn open(
    model: &MockServer,
    home: &Path,
    folder: &Path,
    carried: Carried,
) -> Fallible<(Engine, Bridge)> {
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
    let Opened { engine, bridge, .. } = engine::open_signed(
        Some(setup),
        &Remembered::default(),
        None,
        Ok(folder.to_owned()),
        Some(carried),
    )
    .await
    .map_err(named)?;
    Ok((engine, bridge))
}

fn with(chat: &OpenChat) -> Carried {
    Carried {
        saved: Some(chat.clone()),
        ..Carried::default()
    }
}

/// The texts of a list, to compare them.
fn all(texts: &[Arc<str>]) -> Vec<&str> {
    texts.iter().map(AsRef::as_ref).collect()
}

/// The chat of `view` whose first question begins with `opening`.
fn chat_of(view: &LibraryView, opening: &str) -> Fallible<Listed> {
    let begins = |chat: &&Listed| {
        let first = chat.opening.as_deref();
        first.is_some_and(|first| first.starts_with(opening))
    };
    let chat = view.chats.iter().find(begins);
    Ok(chat.ok_or("the chat is not in the list")?.clone())
}

/// Everything in the files of `folder`, for each that holds something. The
/// others say which new chat is open.
fn all_in(folder: &Path) -> Fallible<Vec<String>> {
    let files = std::fs::read_dir(folder)?;
    let texts = files.map(|file| Ok(std::fs::read_to_string(file?.path())?));
    texts
        .filter(|text| !text.as_ref().is_ok_and(String::is_empty))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_typed_in_one_chat_is_found_from_another_without_the_keys_in_it() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    say(&mut bridge, "Sort the notes", 2).await?;
    say(&mut bridge, &format!("!echo key={KEY}"), 3).await?;
    say(&mut bridge, "Thanks\nfor that", 5).await?;
    engine.shutdown().await?;
    drop(chat);

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    say(&mut bridge, "Something else", 2).await?;
    let view = listed(&library, |view| view.chats.len() == 2).await?;
    let first = chat_of(&view, "Sort")?.conversation;
    let second = chat_of(&view, "Something")?.conversation;

    let there = typed(&mut bridge, &[&second, &first]).await?;
    let sent = |texts: &[&str]| texts.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(
        there,
        [
            (second, sent(&["Something else"])),
            (
                first,
                sent(&["Sort the notes", "!echo key=[redacted]", "Thanks\nfor that"])
            ),
        ]
    );
    let kept = all_in(&home.path().join("typed"))?;
    assert_eq!(kept.len(), 2);
    assert!(kept.iter().all(|text| !text.contains(KEY)), "{kept:?}");

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_typed_goes_with_the_chat_when_it_is_deleted() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    say(&mut bridge, "Sort the notes", 2).await?;
    engine.shutdown().await?;
    drop(chat);
    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    say(&mut bridge, "Something else", 2).await?;
    let view = listed(&library, |view| view.chats.len() == 2).await?;
    let first = chat_of(&view, "Sort")?;

    library.intents.send(LibraryIntent::Delete(first.id));
    listed(&library, |view| view.chats.len() == 1).await?;
    // The engine removes it on its own, after the chat is gone from the
    // list.
    tokio::time::timeout(PATIENCE, async {
        while !typed(&mut bridge, &[&first.conversation]).await?.is_empty() {}
        Fallible::Ok(())
    })
    .await??;
    let kept = all_in(&home.path().join("typed"))?.concat();
    assert!(!kept.contains("Sort the notes"), "{kept}");

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// The app kept none of it at first, so an older chat begins with what its
/// turns show when it is opened again.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_from_before_begins_with_the_questions_it_has() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    say(&mut bridge, "Sort the notes", 2).await?;
    say(&mut bridge, "!echo done", 3).await?;
    engine.shutdown().await?;
    drop(chat);
    std::fs::remove_dir_all(home.path().join("typed"))?;

    let view = listed(&library, |view| view.chats.len() == 1).await?;
    let picked = chat_of(&view, "Sort")?;
    let reopened = library.shelf.open(&picked).await;
    let carried = Carried::from(reopened.map_err(|why| format!("{why:?}"))?);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), carried).await?;
    say(&mut bridge, "Thanks", 5).await?;
    let there = typed(&mut bridge, &[&picked.conversation]).await?;
    assert_eq!(there.len(), 1);
    assert_eq!(there[0].1, ["Sort the notes", "!echo done", "Thanks"]);

    // Opened once more, it does not begin a second time.
    let carried = engine.carried();
    engine.shutdown().await?;
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), carried).await?;
    let there = typed(&mut bridge, &[&picked.conversation]).await?;
    assert_eq!(there[0].1, ["Sort the notes", "!echo done", "Thanks"]);

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// A chat that goes back is another conversation from then on. What was
/// typed after the message it went back to can still be found in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_goes_back_keeps_all_that_was_typed_in_it() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    say(&mut bridge, "Sort the notes", 2).await?;
    say(&mut bridge, "By name", 4).await?;
    let view = listed(&library, |view| view.chats.len() == 1).await?;
    let before = view.chats[0].conversation.clone();

    let at = bridge.feed.latest().settled[2].id.clone();
    bridge.intents.send(Intent::GoBack { at });
    until(&mut bridge, |view| {
        let stands = view.back.as_ref().map(|back| &back.stands);
        matches!(stands, Some(Stands::Offered(_)))
    })
    .await?;
    bridge.intents.send(Intent::TakeTheChatBack);
    until(&mut bridge, |view| {
        view.opening > 0 && view.settled.len() == 2
    })
    .await?;
    say(&mut bridge, "By date", 4).await?;

    let view = listed(&library, |view| view.chats.len() == 2).await?;
    let goes_on = view.chats.iter().find(|one| one.id == *chat.id());
    let after = goes_on.ok_or("the chat is gone")?.conversation.clone();
    assert_ne!(before, after);
    let there = typed(&mut bridge, &[&after, &before]).await?;
    assert_eq!(there[0].1, ["Sort the notes", "By name", "By date"]);
    assert_eq!(there[1].1, ["Sort the notes", "By name"]);
    // That is what the chat had before it went back.
    let before = bridge.feed.latest().typed_before;
    assert_eq!(all(&before), ["Sort the notes", "By name"]);
    engine.shutdown().await?;
    chat.leave().await;

    // Opened another day, the chat has only what it went on with. The Up
    // key still brings the rest back.
    let view = listed(&library, |view| view.chats.len() == 2).await?;
    let again = view.chats.iter().find(|one| one.id == *chat.id());
    let reopened = library.shelf.open(again.ok_or("the chat is gone")?).await;
    let carried = Carried::from(reopened.map_err(|why| format!("{why:?}"))?);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), carried).await?;
    let view = bridge.feed.latest();
    let typed = all(&view.typed_before);
    assert_eq!(typed, ["Sort the notes", "By name", "By date"]);
    assert_eq!(view.settled.len(), 4);

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// Nothing is kept of a chat that is saved nowhere, and a search in it does
/// not wait for what will not come.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_not_saved_keeps_nothing_that_was_typed() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let carried = Carried::default();
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), carried).await?;
    say(&mut bridge, "Sort the notes", 2).await?;
    assert_eq!(typed(&mut bridge, &[&ConversationId::new()]).await?, []);
    assert!(bridge.feed.latest().typed_before.is_empty());
    assert!(!home.path().join("typed").exists());
    engine.shutdown().await?;
    Ok(())
}
