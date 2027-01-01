//! Several chats open in one engine, through the real engine, the real
//! library and the real actors, with no window. The model is a script.

use std::time::{Duration, Instant};

use acton_ai::attention::{Presence, Standing, WorkEnd};
use acton_ai::input::Unsent;
use acton_ai::session::note;
use acton_ai_desktop::bridge::Feed;
use acton_ai_desktop::chat::{Answer, ApprovalId, ChatView, Consent, Ending, Intent};
use acton_ai_desktop::engine::{Carried, Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::library::{
    self, LibraryBridge, LibraryFeed, Listed, NotOpened, OpenChat, Place,
};
use acton_ai_desktop::open_chats::{Chat, Chats, OpenNow, Seen, Stands, Unopened};
use acton_ai_desktop::program_end::{ENDS_WITHIN, ProgramEnd};
use acton_ai_desktop::scripted::{self, Pace};
use acton_ai_desktop::trust::{Changes, Sandbox};
use acton_reactive::prelude::ActorHandleInterface as _;
use acton_reactive::prelude::runtime::sync::watch;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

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
    asked(view).is_some()
}

/// The question that is up and takes an answer.
fn asked(view: &ChatView) -> Option<ApprovalId> {
    let mut tools = view.live.iter().flat_map(|live| live.tools.iter());
    tools.find_map(|tool| match &tool.consent {
        Consent::Asking {
            approval,
            open: true,
            ..
        } => Some(approval.clone()),
        _ => None,
    })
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
    chats.person().is(Presence::Away);
    stands_at_a_question(&first).await?;
    let second = opened(&chats, &two).await?;
    assert_eq!(engine.chat().as_ref(), Some(one.id()));
    assert!(chats.show(second.id()).await);
    assert_eq!(engine.chat().as_ref(), Some(two.id()));
    assert_ne!(
        first.session().conversation(),
        second.session().conversation()
    );

    // It hears who else works in the folder, which can be the same files.
    let view = shown(&second, "the chat beside it", |view| {
        !view.others_at_work.is_empty()
    })
    .await?;
    assert_eq!(
        &*view.others_at_work,
        [first.session().conversation().clone()]
    );
    let now = chats.watch().borrow().clone();
    let held = now.holding(&view.others_at_work[0]);
    assert_eq!(held.map(|one| one.chat.id()), Some(first.id()));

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
    let view = answers(&second, "two").await?;
    assert!(view.others_at_work.is_empty());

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

/// Ends the session of a chat in the middle of a turn, each time it is
/// started again, until nobody does.
async fn fails_for_good(chat: &Chat) -> Outcome {
    let session = chat.session();
    let failing = async {
        while let Some(running) = session.running().await {
            running.stop().await?;
        }
        Ok(())
    };
    tokio::time::timeout(PATIENCE, failing).await?
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_session_fails_for_good_is_listed_as_failed_wherever_it_is() -> Outcome {
    let (folder, work) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let mut saved = library.feed.clone();
    let (one, two) = (library.shelf.new_chat(None), library.shelf.new_chat(None));
    let engine = engine_in(work.path(), &one).await?;
    let chats = engine.chats();
    let mut now = chats.watch();
    let (behind, front) = (chats.front(), opened(&chats, &two).await?);
    assert!(chats.show(front.id()).await);
    for chat in [&behind, &front] {
        // A chat is listed once something in it is saved.
        answers(chat, "one").await?;
        stands_at_a_question(chat).await?;
        say(chat, "Then sort them");
        write(chat, "By name");
        shown(chat, "the message", |view| !view.queue.is_empty()).await?;
    }
    chats.let_go(behind.id(), Seen::default()).await;

    for (chat, is) in [(&behind, &one), (&front, &two)] {
        fails_for_good(chat).await?;
        until(&mut now, "the failure", |now| {
            now.opened(chat.id())
                .is_some_and(|one| one.stands == Stands::Failed)
        })
        .await?;
        // It let go of the saved chat, so that one goes on from the store.
        let listed = listed(&mut saved, is).await?;
        let again = opened_again(&chats, &library, &listed).await?;
        assert_ne!(again.id(), chat.id());
        assert!(now.borrow().opened(chat.id()).is_none());
        // What waited does so until the person sends it, and is nowhere else.
        // The session may have taken it up before it failed for the last
        // time. Then it is in the chat, as a turn or added to the answer that
        // was under way, but only if the store has it.
        let view = again.bridge().feed.latest();
        let waits = view.queue.waiting().iter().map(|one| &*one.text);
        let stands = view.settled.iter().map(|turn| &*turn.text);
        let added = view.settled.iter().flat_map(|turn| turn.said.iter());
        let added = added.map(|one| &*one.text);
        let found = waits.chain(stands).chain(added);
        let found = found.filter(|text| *text == "Then sort them");
        assert_eq!(found.count(), 1, "in {view:?}");
        assert!(view.queue.is_empty() || view.queue.is_held());
        let here = view.unsent.here.ok_or("what was in the box is gone")?;
        assert_eq!(here.unsent.text, "By name");
        // Whoever shows the chat says when its queue may go on.
        again.bridge().intents.send(Intent::GoOn);
        let view = shown(&again, "that it goes on", |view| !view.queue.is_paused()).await?;
        assert!(view.live.is_none(), "it does not go by itself");
        say(&again, "and now?");
        shown(&again, "the answers", |view| {
            view.live.is_none() && view.queue.is_empty()
        })
        .await?;
    }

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
    let guard = end.guard(engine.chats().watch(), &tokio::runtime::Handle::current());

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

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_was_let_go_of_works_on_and_closes_once_it_is_done() -> Outcome {
    let (folder, work) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let mut saved = library.feed.clone();
    let (one, two) = (library.shelf.new_chat(None), library.shelf.new_chat(None));
    let engine = engine_in(work.path(), &one).await?;
    let chats = engine.chats();
    chats.person().is(Presence::Here);
    let mut now = chats.watch();
    let first = chats.front();
    stands_at_a_question(&first).await?;
    say(&first, "and then?");
    let second = opened(&chats, &two).await?;
    assert!(chats.show(second.id()).await);
    chats.let_go(first.id(), Seen::default()).await;

    // It waits for the person at its question, however long they are away.
    until(&mut now, "the question", |now| {
        now.opened(first.id()).is_some_and(|one| {
            one.stands == Stands::Behind && one.standing == Standing::NeedsAnswer
        })
    })
    .await?;
    answers(&second, "one").await?;
    assert!(asks(&first.bridge().feed.latest()));

    // They come back to the same chat, and it does not close under them.
    let again = opened(&chats, &one).await?;
    assert_eq!(again.id(), first.id());
    assert!(chats.show(first.id()).await);
    let stands = now.borrow().opened(first.id()).map(|one| one.stands);
    assert_eq!(stands, Some(Stands::Open));

    // What they do right before they leave still reaches it.
    let approval = asked(&first.bridge().feed.latest()).ok_or("the question is gone")?;
    first.bridge().intents.send(Intent::Answer {
        approval,
        answer: Answer::Yes,
    });
    say(&first, "and at last?");
    assert!(chats.show(second.id()).await);
    chats.let_go(first.id(), Seen::default()).await;
    let list = until(&mut now, "the close", |now| {
        now.opened(first.id()).is_none()
    })
    .await?;
    assert_eq!(list.in_front().map(Chat::id), Some(second.id()));
    let done = list.done(one.id()).ok_or("nothing is said of it")?;
    assert_eq!(done.ended, Some(WorkEnd::Finished));
    assert!(work.path().join("notes.txt").exists());

    // All of it is there, and the mark is gone once they look.
    let listed = listed(&mut saved, &one).await?;
    let again = opened_again(&chats, &library, &listed).await?;
    assert_ne!(again.id(), first.id());
    let view = again.bridge().feed.latest();
    // A turn that still runs takes in what is said meanwhile, so how many
    // turns there are depends on when each was said.
    let said: Vec<&str> = view.typed_before.iter().map(|said| &**said).collect();
    assert_eq!(said, [ASKS, "and then?", "and at last?"]);
    assert!(
        view.settled
            .iter()
            .all(|row| row.ending == Ending::Complete)
    );
    assert!(view.unsent.here.is_none(), "all of it was sent");
    assert_eq!(now.borrow().done, []);

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_with_nothing_to_do_closes_when_the_person_leaves_it() -> Outcome {
    let (folder, work) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let mut saved = library.feed.clone();
    let one = library.shelf.new_chat(None);
    let engine = engine_in(work.path(), &one).await?;
    let chats = engine.chats();
    let mut now = chats.watch();
    let first = chats.front();
    answers(&first, "one").await?;
    chats.let_go(first.id(), Seen::default()).await;
    let list = until(&mut now, "the close", |now| now.chats.is_empty()).await?;
    // They saw all there was.
    assert_eq!(list.done, []);
    assert!(list.in_front().is_none(), "nothing is sent to it any more");
    assert!(!chats.show(first.id()).await);

    // What it could not take after they left is told when they are back.
    let listed = listed(&mut saved, &one).await?;
    let second = opened_again(&chats, &library, &listed).await?;
    second.bridge().intents.send(Intent::AnswerWith {
        provider: "nobody".to_owned(),
        agreed: None,
    });
    chats.let_go(second.id(), Seen::default()).await;
    let list = until(&mut now, "the second close", |now| now.chats.is_empty()).await?;
    let done = list.done(one.id()).ok_or("nothing is said of the model")?;
    assert!(done.not_taken.is_some() && done.ended.is_none());
    let third = opened_again(&chats, &library, &listed).await?;
    assert!(third.bridge().feed.latest().not_taken.is_some());
    assert_eq!(now.borrow().done, []);

    // Somebody who wants it at once gets it, whether it had closed or not.
    for _ in 0..20 {
        let before = chats.watch().borrow().chats[0].chat.clone();
        chats.let_go(before.id(), Seen::default()).await;
        let again = opened_again(&chats, &library, &listed).await?;
        assert!(chats.show(again.id()).await);
        assert_eq!(now.borrow().chats.len(), 1);
    }
    let last = now.borrow().chats[0].chat.clone();
    answers(&last, "two").await?;

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_finishes_out_of_sight_is_marked_until_the_person_looks() -> Outcome {
    let (folder, work) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let place = Place::File(folder.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let (one, two) = (library.shelf.new_chat(None), library.shelf.new_chat(None));
    let engine = engine_in(work.path(), &one).await?;
    let chats = engine.chats();
    chats.person().is(Presence::Here);
    let mut now = chats.watch();
    let first = chats.front();
    let second = opened(&chats, &two).await?;
    assert!(chats.show(second.id()).await);

    let stands = |standing| {
        let id = first.id().clone();
        move |now: &OpenNow| now.opened(&id).is_some_and(|one| one.standing == standing)
    };
    answers(&first, "one").await?;
    until(&mut now, "the mark", stands(Standing::Finished)).await?;
    assert!(chats.show(first.id()).await);
    until(&mut now, "no mark", stands(Standing::Quiet)).await?;

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// Says what the message box of `chat` holds.
fn write(chat: &Chat, text: &str) {
    let unsent = Box::new(Unsent::new(text));
    chat.bridge().intents.send(Intent::Written { unsent });
}

/// What was not sent in a chat is on the disk also while nobody shows it: the
/// messages that wait in it, and what the person left in the box. A message
/// that has gone is not there any more, or it would be sent twice.
#[tokio::test(flavor = "multi_thread")]
async fn what_waits_in_a_chat_that_was_left_is_there_after_the_app_was_closed() -> Outcome {
    for goes in [false, true] {
        let (folder, work) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let place = Place::File(folder.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        let (one, two) = (library.shelf.new_chat(None), library.shelf.new_chat(None));
        let engine = engine_in(work.path(), &one).await?;
        let chats = engine.chats();
        let first = chats.front();
        stands_at_a_question(&first).await?;
        write(&first, "By name");
        say(&first, "Then sort them");
        let waits = shown(&first, "the message", |view| !view.queue.is_empty()).await?;

        let second = opened(&chats, &two).await?;
        assert!(chats.show(second.id()).await);
        chats.let_go(first.id(), Seen::default()).await;
        let has_waiting = || chats.watch().borrow().has_waiting(one.id());
        assert_eq!(has_waiting(), Some(true));
        if goes {
            let approval = asked(&waits).ok_or("nothing is asked")?;
            let answer = Answer::Yes;
            let intent = Intent::Answer { approval, answer };
            first.bridge().intents.send(intent);
            until(&mut chats.watch(), "the end of its work", |now| {
                now.saved(one.id()).is_none()
            })
            .await?;
            assert_eq!(has_waiting(), Some(false), "it was sent meanwhile");
        }
        engine.shutdown().await?;
        let picked = listed(&mut library.feed.clone(), &one).await?;
        drop((one, two, first, second));

        let next = library.shelf.new_chat(None);
        let engine = engine_in(work.path(), &next).await?;
        let again = opened_again(&engine.chats(), &library, &picked).await?;
        let view = again.bridge().feed.latest();
        let here = view.unsent.here.ok_or("the words are gone")?;
        let expected = if goes {
            "By name"
        } else {
            "Then sort them\n\nBy name"
        };
        assert_eq!(here.unsent.text, expected);
        assert!(view.queue.is_empty());
        engine.shutdown().await?;
        drop((again, next));
        closing.close().await;
    }
    Ok(())
}
