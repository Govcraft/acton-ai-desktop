//! Several chats open in one engine, through the real engine, the real
//! library and the real actors, with no window. The model is a script.

use std::time::{Duration, Instant};

use acton_ai::attention::{Presence, Standing};
use acton_ai::session::note;
use acton_ai_desktop::bridge::Feed;
use acton_ai_desktop::chat::{ChatView, Consent, Intent};
use acton_ai_desktop::engine::{Carried, Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::library::{
    self, LibraryBridge, LibraryFeed, Listed, NotOpened, OpenChat, Place,
};
use acton_ai_desktop::open_chats::{Chat, Chats, OpenNow, Stands, Unopened};
use acton_ai_desktop::program_end::{ENDS_WITHIN, ProgramEnd};
use acton_ai_desktop::scripted::{self, Pace};
use acton_ai_desktop::trust::{Changes, Sandbox};
use acton_reactive::prelude::ActorHandleInterface as _;
use acton_reactive::prelude::runtime::sync::watch;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// Has the scripted model ask before it writes a file, so that the turn
/// stands still until somebody answers.
const ASKS: &str = "write notes.txt";

/// Waits until a chat looks the way `seen` says.
async fn shown(chat: &Chat, what: &str, seen: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
    let mut feed: Feed = chat.bridge().feed;
    let waiting = async {
        loop {
            let view = feed.latest();
            if seen(&view) {
                return Ok(view);
            }
            if !feed.changed().await {
                return Err(format!("the chat stopped before {what}").into());
            }
        }
    };
    let waited = tokio::time::timeout(PATIENCE, waiting).await;
    waited.map_err(|_| format!("the chat never showed {what}"))?
}

/// Waits until the open chats are the way `wanted` says.
async fn until(
    chats: &mut watch::Receiver<OpenNow>,
    what: &str,
    wanted: impl FnMut(&OpenNow) -> bool + Send,
) -> Fallible<OpenNow> {
    let waited = tokio::time::timeout(PATIENCE, chats.wait_for(wanted)).await;
    let now = waited.map_err(|_| format!("it never came to {what}"))??;
    Ok(now.clone())
}

/// Waits until the list of saved chats has `chat` in it.
async fn listed(feed: &mut LibraryFeed, chat: &OpenChat) -> Fallible<Listed> {
    let waiting = async {
        loop {
            let view = feed.latest();
            if let Some(listed) = view.chats.iter().find(|listed| listed.id == *chat.id()) {
                return Ok(listed.clone());
            }
            if !feed.changed().await {
                return Err("the library stopped before the chat was listed".into());
            }
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?
}

fn say(chat: &Chat, text: &str) {
    chat.bridge().intents.send(Intent::Submit {
        text: text.to_owned(),
    });
}

/// Has a chat work until it needs an answer.
async fn stands_at_a_question(chat: &Chat) -> Outcome {
    say(chat, ASKS);
    shown(chat, "the question", asks).await?;
    Ok(())
}

fn asks(view: &ChatView) -> bool {
    let mut tools = view.live.iter().flat_map(|live| live.tools.iter());
    tools.any(|tool| matches!(tool.consent, Consent::Asking { open: true, .. }))
}

/// Has a chat answer a question.
async fn answers(chat: &Chat, text: &str) -> Fallible<ChatView> {
    let before = chat.bridge().feed.latest().settled.len();
    say(chat, text);
    shown(chat, "the answer", |view| {
        view.live.is_none() && view.settled.len() == before + 2
    })
    .await
}

fn saved_as(chat: &OpenChat) -> Carried {
    Carried {
        saved: Some(chat.clone()),
        ..Carried::default()
    }
}

/// Opens a new chat beside the others.
async fn opened(chats: &Chats, chat: &OpenChat) -> Fallible<Chat> {
    let opened = chats.open(saved_as(chat)).await;
    opened.map_err(|why| format!("a chat did not open: {why:?}").into())
}

/// Opens a chat as the store has it.
async fn opened_again(chats: &Chats, library: &LibraryBridge, chat: &Listed) -> Fallible<Chat> {
    let opened = chats.open_saved(&library.shelf, chat).await;
    opened.map_err(|why| format!("a chat did not open again: {why:?}").into())
}

/// An engine whose model may write in `folder` once it was allowed to.
async fn engine_in(folder: &std::path::Path, first: &OpenChat) -> Fallible<Engine> {
    let launch = Launch::new(
        Model::Scripted(Pace::INSTANT),
        ToolSetup::In {
            folder: folder.canonicalize()?,
            changes: Changes::Ask,
            sandbox: Sandbox::Off,
        },
    );
    let (engine, _) = Engine::launch(Launch {
        carried: Some(saved_as(first)),
        ..launch
    })
    .await?;
    Ok(engine)
}

#[tokio::test(flavor = "multi_thread")]
async fn two_chats_are_open_in_one_engine_and_neither_hears_the_other() -> Outcome {
    let (folder, work) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let (one, two) = (library.shelf.new_chat(None), library.shelf.new_chat(None));
    let engine = engine_in(work.path(), &one).await?;
    let chats = engine.chats();
    let first = chats.front();

    // The first goes on while another is opened and brought to the front.
    first.calls().here.is(Presence::Away);
    stands_at_a_question(&first).await?;
    let second = opened(&chats, &two).await?;
    assert_eq!(engine.chat().as_ref(), Some(one.id()));
    assert!(chats.show(second.id()).await);
    assert_eq!(engine.chat().as_ref(), Some(two.id()));
    assert_ne!(
        first.session().conversation(),
        second.session().conversation()
    );

    let view = answers(&second, "one").await?;
    assert_eq!(&*view.settled[1].text, scripted::reply_for(1));
    assert!(asks(&first.bridge().feed.latest()));
    let mut standing = first.calls().feed;
    let marked = async {
        while standing.latest().standing != Standing::NeedsAnswer && standing.changed().await {}
    };
    tokio::time::timeout(PATIENCE, marked).await?;
    assert_ne!(
        second.calls().feed.latest().standing,
        Standing::NeedsAnswer,
        "the question is the first chat's"
    );

    // A chat that is open is never opened a second time.
    let again = opened(&chats, &one).await?;
    assert_eq!(again.id(), first.id());
    assert_eq!(chats.watch().borrow().chats.len(), 2);

    // Closing one leaves the other as it is.
    chats.leave(first.id()).await;
    assert!(!chats.show(first.id()).await);
    assert_eq!(chats.watch().borrow().chats.len(), 1);
    answers(&second, "two").await?;

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_fails_in_a_turn_leaves_the_other_alone_and_opens_again() -> Outcome {
    let (folder, work) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let mut saved = library.feed.clone();
    let (one, two) = (library.shelf.new_chat(None), library.shelf.new_chat(None));
    let engine = engine_in(work.path(), &one).await?;
    let chats = engine.chats();
    let mut now = chats.watch();
    let first = chats.front();
    let second = opened(&chats, &two).await?;
    stands_at_a_question(&first).await?;
    stands_at_a_question(&second).await?;

    // It is ended each time it is started again, until nobody does.
    let mut front = first.front();
    while let Ok(running) = tokio::time::timeout(PATIENCE, front.wait_running()).await? {
        running.stop().await?;
    }
    until(&mut now, "the failure", |now| {
        now.opened(first.id())
            .is_some_and(|one| one.stands == Stands::Failed)
    })
    .await?;
    assert!(!chats.show(first.id()).await, "nobody answers in it");

    // The other never heard of it: it is the same one, at its question.
    assert!(asks(&second.bridge().feed.latest()));
    second.bridge().intents.send(Intent::Stop);
    shown(&second, "the stop", |view| view.live.is_none()).await?;
    answers(&second, "and now?").await?;
    let still = now.borrow().opened(second.id()).map(|one| one.stands);
    assert_eq!(still, Some(Stands::Open));

    // What was said in the one that failed is in the store, and it goes on
    // from there in the place of the failed one.
    let listed = listed(&mut saved, &one).await?;
    let again = opened_again(&chats, &library, &listed).await?;
    assert_ne!(again.id(), first.id());
    let list = now.borrow().clone();
    assert!(list.opened(first.id()).is_none());
    assert_eq!(
        list.saved(&listed.id).map(|one| one.stands),
        Some(Stands::Open)
    );
    let view = again.bridge().feed.latest();
    assert_eq!(&*view.settled[0].text, ASKS);
    answers(&again, "and now?").await?;

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// A model that never comes to an answer.
const STUCK: Pace = Pace {
    first: Duration::from_secs(600),
    between: Duration::ZERO,
};

/// Three chats, each in the middle of a turn.
async fn three_at_work(place: &LibraryBridge) -> Fallible<(Engine, Vec<Chat>)> {
    let first = place.shelf.new_chat(None);
    let (engine, _) = Engine::launch(Launch {
        carried: Some(saved_as(&first)),
        ..Launch::from(Model::Scripted(STUCK))
    })
    .await?;
    let chats = engine.chats();
    let mut open = vec![chats.front()];
    for _ in 0..2 {
        open.push(opened(&chats, &place.shelf.new_chat(None)).await?);
    }
    for chat in &open {
        say(chat, "one");
        shown(chat, "the turn", |view| view.live.is_some()).await?;
    }
    Ok((engine, open))
}

/// How the last turn of each chat ended, as the store has it.
async fn endings(library: &LibraryBridge, chats: &[Chat]) -> Fallible<Vec<note::Ending>> {
    let mut endings = Vec::new();
    for chat in chats {
        let notes = library.shelf.noted(chat.session().conversation()).await?;
        let last = notes.last().ok_or("no turn is saved")?;
        endings.push(last.note.ending);
    }
    Ok(endings)
}

#[tokio::test(flavor = "multi_thread")]
async fn three_chats_at_work_are_saved_and_closed_in_the_time_of_one() -> Outcome {
    let folder = tempfile::tempdir()?;
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let (engine, open) = three_at_work(&library).await?;
    let chats = engine.chats();

    let began = Instant::now();
    engine.shutdown().await?;
    assert!(began.elapsed() < ENDS_WITHIN, "{:?}", began.elapsed());

    assert_eq!(chats.watch().borrow().chats.len(), 0);
    let late = chats.open(Carried::default()).await;
    assert!(late.is_err(), "nothing opens in an engine that stopped");
    assert_eq!(
        endings(&library, &open).await?,
        [note::Ending::Left, note::Ending::Left, note::Ending::Left]
    );
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn every_chat_is_saved_when_the_program_ends() -> Outcome {
    let folder = tempfile::tempdir()?;
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let end = ProgramEnd::default();
    let (engine, open) = three_at_work(&library).await?;
    let guard = end.guard(&engine, &tokio::runtime::Handle::current());

    tokio::time::timeout(ENDS_WITHIN, end.save_all()).await?;

    guard.saved().await;
    assert_eq!(
        endings(&library, &open).await?,
        [
            note::Ending::CutOff,
            note::Ending::CutOff,
            note::Ending::CutOff
        ]
    );
    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_wanted_while_it_closes_opens_once_it_has() -> Outcome {
    let (folder, work) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let mut saved = library.feed.clone();
    let (one, two) = (library.shelf.new_chat(None), library.shelf.new_chat(None));
    let engine = engine_in(work.path(), &one).await?;
    let chats = engine.chats();
    let second = opened(&chats, &two).await?;
    answers(&second, "one").await?;
    let listed = listed(&mut saved, &two).await?;

    let (left, wanted, twice) = tokio::join!(
        chats.leave(second.id()),
        opened_again(&chats, &library, &listed),
        opened_again(&chats, &library, &listed),
    );
    let () = left;
    let (again, twice) = (wanted?, twice?);
    assert_ne!(again.id(), second.id());
    assert_eq!(again.id(), twice.id(), "it is opened once");
    assert_eq!(again.bridge().feed.latest().settled.len(), 2);
    assert_eq!(chats.watch().borrow().chats.len(), 2);
    answers(&again, "two").await?;

    // What the store does not have is said, and the others go on.
    let gone = Listed {
        id: library.shelf.new_chat(None).id().clone(),
        ..listed
    };
    let refused = chats.open_saved(&library.shelf, &gone).await;
    assert!(matches!(refused, Err(Unopened::Store(NotOpened::Gone))));
    assert_eq!(chats.watch().borrow().chats.len(), 2);

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}
