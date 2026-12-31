//! What stands in the message box and was not sent is there again when the
//! chat is opened after the app was closed: through the real engine and the
//! real library, with no window. The model is a script.

use std::path::Path;
use std::slice;
use std::time::Duration;

use acton_ai::input::Unsent;
use acton_ai::messages::Image;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Intent, Stands};
use acton_ai_desktop::engine::{self, Carried, Engine, Opened};
use acton_ai_desktop::library::{self, LibraryBridge, LibraryView, Listed, OpenChat, Place};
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

/// The chat of `view` whose first question begins with `opening`.
fn chat_of(view: &LibraryView, opening: &str) -> Fallible<Listed> {
    let begins = |chat: &&Listed| {
        let first = chat.opening.as_deref();
        first.is_some_and(|first| first.starts_with(opening))
    };
    let chat = view.chats.iter().find(begins);
    Ok(chat.ok_or("the chat is not in the list")?.clone())
}

/// Everything in the files of `folder`.
fn all_in(folder: &Path) -> Fallible<Vec<String>> {
    let files = std::fs::read_dir(folder)?;
    files
        .map(|file| Ok(std::fs::read_to_string(file?.path())?))
        .collect()
}

/// Keeps `text` as what the message box holds.
fn write(bridge: &Bridge, text: &str) {
    keep(bridge, Unsent::new(text));
}

fn keep(bridge: &Bridge, unsent: Unsent) {
    let unsent = Box::new(unsent);
    bridge.intents.send(Intent::Written { unsent });
}

/// The words that came back as the chat was opened.
fn came_back(bridge: &mut Bridge) -> Option<String> {
    let here = bridge.feed.latest().unsent.here;
    here.map(|saved| saved.unsent.text.clone())
}

/// Goes back to before the row `at`, after which `rows` are left.
async fn go_back(bridge: &mut Bridge, at: usize, rows: usize) -> Outcome {
    let at = bridge.feed.latest().settled[at].id.clone();
    bridge.intents.send(Intent::GoBack { at });
    until(bridge, |view| {
        let stands = view.back.as_ref().map(|back| &back.stands);
        matches!(stands, Some(Stands::Offered(_)))
    })
    .await?;
    bridge.intents.send(Intent::TakeTheChatBack);
    until(bridge, |view| {
        view.opening > 0 && view.settled.len() == rows
    })
    .await?;
    Ok(())
}

/// Opens the saved chat `picked` again.
async fn reopen(library: &LibraryBridge, picked: &Listed) -> Fallible<Carried> {
    let reopened = library.shelf.open(picked).await;
    Ok(Carried::from(reopened.map_err(|why| format!("{why:?}"))?))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_chat_that_was_begun_is_there_after_the_app_was_closed() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    assert_eq!(came_back(&mut bridge), None);
    write(&bridge, "Sort");
    let picture = Image::from_base64("image/png", "aGVsbG8=");
    let words = format!("Sort the notes with {KEY}");
    keep(&bridge, Unsent::new(words).with_pictures([picture.clone()]));
    // The window says it last as it closes.
    engine.shutdown().await?;
    drop(chat);
    let kept = all_in(&home.path().join("typed"))?.concat();
    assert!(!kept.contains(KEY), "{kept}");

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    let unsent = bridge.feed.latest().unsent;
    let here = unsent.here.ok_or("the words are gone")?;
    assert_eq!(here.unsent.text, "Sort the notes with [redacted]");
    assert_eq!(here.unsent.pictures, [picture]);
    assert!(here.lost.keys);
    assert_eq!(unsent.trouble, None);
    write(&bridge, "");
    engine.shutdown().await?;
    drop(chat);

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    assert_eq!(came_back(&mut bridge), None);
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn words_belong_to_the_chat_once_something_was_said_in_it() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    // They were written before anything was said, and stay in the box.
    write(&bridge, "By name");
    say(&mut bridge, "Sort the notes", 2).await?;
    engine.shutdown().await?;
    drop(chat);

    // They are not the next new chat's, which knows who has some.
    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    let view = listed(&library, |view| view.chats.len() == 1).await?;
    let picked = chat_of(&view, "Sort")?;
    let unsent = bridge.feed.latest().unsent;
    assert_eq!(unsent.here, None);
    assert_eq!(&*unsent.elsewhere, slice::from_ref(&picked.conversation));
    engine.shutdown().await?;
    drop(chat);

    let carried = reopen(&library, &picked).await?;
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), carried).await?;
    assert_eq!(came_back(&mut bridge).as_deref(), Some("By name"));
    assert!(bridge.feed.latest().unsent.elsewhere.is_empty());
    write(&bridge, "");
    let carried = engine.carried();
    engine.shutdown().await?;
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), carried).await?;
    assert_eq!(came_back(&mut bridge), None);

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// The person goes back with something else in the message box. It stays in
/// front of them, so it is no word of the chat that was set aside.
#[tokio::test(flavor = "multi_thread")]
async fn words_go_along_with_a_chat_that_goes_back() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    for (at, rows) in [(2, 2), (0, 0)] {
        let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let workers = tokio::runtime::Handle::current();
        let place = Place::File(home.path().join("chats.db"));
        let (library, closing) = library::begin(place, &workers);
        let chat = library.shelf.new_chat(None);
        let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
        say(&mut bridge, "Sort the notes", 2).await?;
        say(&mut bridge, "By name", 4).await?;
        write(&bridge, "By date");

        go_back(&mut bridge, at, rows).await?;
        engine.shutdown().await?;
        chat.leave().await;

        // Whichever chat the person is in now has them, and no other.
        let next = library.shelf.new_chat(None);
        let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&next)).await?;
        let unsent = bridge.feed.latest().unsent;
        if rows == 0 {
            assert_eq!(came_back(&mut bridge).as_deref(), Some("By date"));
            assert!(unsent.elsewhere.is_empty());
        } else {
            let view = listed(&library, |view| view.chats.len() == 2).await?;
            let went_on = view.chats.iter().find(|one| one.id == *chat.id());
            let went_on = went_on.ok_or("the chat is gone")?;
            assert_eq!(unsent.here, None);
            assert_eq!(&*unsent.elsewhere, slice::from_ref(&went_on.conversation));
        }
        engine.shutdown().await?;
        drop((chat, next));
        closing.close().await;
    }
    Ok(())
}

/// The words came back, and the person has not touched them: nobody says
/// again what stands in the message box.
#[tokio::test(flavor = "multi_thread")]
async fn words_that_came_back_go_along_as_well() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);

    // From the place of a new chat to its conversation.
    let chat = library.shelf.new_chat(None);
    let (engine, bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    write(&bridge, "By date");
    engine.shutdown().await?;
    drop(chat);
    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    assert_eq!(came_back(&mut bridge).as_deref(), Some("By date"));
    say(&mut bridge, "Sort the notes", 2).await?;
    say(&mut bridge, "By name", 4).await?;
    engine.shutdown().await?;
    chat.leave().await;

    // And on to the conversation it goes back to.
    let view = listed(&library, |view| view.chats.len() == 1).await?;
    let picked = chat_of(&view, "Sort the notes")?;
    let carried = reopen(&library, &picked).await?;
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), carried).await?;
    assert_eq!(came_back(&mut bridge).as_deref(), Some("By date"));
    go_back(&mut bridge, 2, 2).await?;
    engine.shutdown().await?;

    let view = listed(&library, |view| view.chats.len() == 2).await?;
    let went_on = view.chats.iter().find(|one| one.id == picked.id);
    let went_on = went_on.ok_or("the chat is gone")?;
    assert_ne!(went_on.conversation, picked.conversation);
    let next = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&next)).await?;
    let unsent = bridge.feed.latest().unsent;
    assert_eq!(unsent.here, None);
    assert_eq!(&*unsent.elsewhere, slice::from_ref(&went_on.conversation));
    engine.shutdown().await?;
    drop(next);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_person_hears_that_words_can_not_be_kept_until_they_can() -> Outcome {
    let model = MockServer::start_looping(vec![Round::text("Fine.")]).await;
    let (home, folder) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = open(&model, home.path(), folder.path(), with(&chat)).await?;
    say(&mut bridge, "Sort the notes", 2).await?;

    let typed = home.path().join("typed");
    std::fs::remove_dir_all(&typed)?;
    std::fs::write(&typed, "in the way")?;
    write(&bridge, "By name");
    let view = until(&mut bridge, |view| view.unsent.trouble.is_some()).await?;
    let trouble = view.unsent.trouble.ok_or("it was there")?;
    assert!(trouble.contains("could not be kept"), "{trouble}");

    std::fs::remove_file(&typed)?;
    write(&bridge, "By name");
    until(&mut bridge, |view| view.unsent.trouble.is_none()).await?;

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}
