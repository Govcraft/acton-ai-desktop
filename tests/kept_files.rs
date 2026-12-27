//! The copies of the files a saved chat's tools change, through the real
//! engine, the real library and the real files, with no window. The model
//! is a script.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use acton_ai::kept_files::{
    FileNow, FileWas, KeptFiles, KeptFilesConfig, ListChanges, TurnChanges,
};
use acton_ai::prelude::ActorHost;
use acton_ai::types::ConversationId;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{
    Answer, ApprovalId, ChatView, Consent, Did, Done, Ending, Intent, Offer, Stands,
};
use acton_ai_desktop::engine::{
    self, Carried, Engine, Opened, Opening, Shutdown, Source, Starting, WentBack,
};
use acton_ai_desktop::library::{self, LibraryFeed, LibraryIntent, LibraryView, OpenChat, Place};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_testkit::{MockServer, Round};
use acton_reactive::prelude::*;
use serde_json::json;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

const BEFORE: &str = "what the person wrote\n";
const AFTER: &str = "what the model wrote\n";

async fn until(bridge: &mut Bridge, wanted: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
    let waiting = async {
        loop {
            let view = bridge.feed.latest();
            if wanted(&view) {
                return Ok(view);
            }
            if !bridge.feed.changed().await {
                return Err("the chat stopped before that".into());
            }
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?
}

async fn listed(
    feed: &mut LibraryFeed,
    wanted: impl Fn(&LibraryView) -> bool,
) -> Fallible<LibraryView> {
    let waiting = async {
        loop {
            let view = feed.latest();
            if wanted(&view) {
                return Ok(view);
            }
            if !feed.changed().await {
                return Err("the library stopped before that".into());
            }
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?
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

/// The two rounds of a turn that writes `file` and says so.
fn writes(file: &str) -> [Round; 2] {
    [
        Round::tool_call(
            "call_1",
            "write_file",
            json!({ "path": file, "content": AFTER }),
        ),
        Round::text("Written."),
    ]
}

/// The app at work in `folder` with this chat, under a setup whose `[cli]`
/// table says `about_chats`.
async fn started(
    model: &MockServer,
    home: &Path,
    folder: &Path,
    chat: Option<&OpenChat>,
    about_chats: &str,
) -> Fallible<(Engine, Bridge)> {
    let file = home.join("config.toml");
    let text = format!(
        "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n\n[cli]\n{about_chats}\n",
        model.provider_toml("local", "model-a"),
    );
    std::fs::write(&file, text)?;
    let carried = Carried {
        saved: chat.cloned(),
        ..Carried::default()
    };
    opened(file, folder, carried).await
}

/// The app at work in `folder` under the setup in `file`, going on with
/// what it carries.
async fn opened(file: PathBuf, folder: &Path, carried: Carried) -> Fallible<(Engine, Bridge)> {
    let named = |problem: Problem| format!("{problem:?}");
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

/// Asks for a change, says yes to it and waits for the end of the turn.
async fn changed(bridge: &mut Bridge) -> Fallible<ChatView> {
    let rows = bridge.feed.latest().settled.len() + 2;
    bridge.intents.send(Intent::Submit {
        text: "Write it.".to_owned(),
    });
    let view = until(bridge, |view| asking(view).is_some()).await?;
    bridge.intents.send(Intent::Answer {
        approval: asking(&view).ok_or("it was up")?,
        answer: Answer::Yes,
    });
    let view = until(bridge, |view| {
        view.live.is_none() && view.settled.len() == rows
    })
    .await?;
    assert_eq!(view.settled[rows - 1].ending, Ending::Complete);
    Ok(view)
}

/// What going back to before the message in the row `at` would do.
async fn offered(bridge: &mut Bridge, at: usize) -> Fallible<Offer> {
    let at = bridge.feed.latest().settled[at].id.clone();
    // An earlier look is put away, so that this one is not taken for it.
    bridge.intents.send(Intent::Stay);
    until(bridge, |view| view.back.is_none()).await?;
    bridge.intents.send(Intent::GoBack { at });
    let view = until(bridge, |view| {
        view.back
            .as_ref()
            .is_some_and(|back| !matches!(back.stands, Stands::Looking))
    })
    .await?;
    match view.back.map(|back| back.stands) {
        Some(Stands::Offered(offer)) => Ok(offer),
        other => Err(format!("{other:?}").into()),
    }
}

/// Sends what puts files back, and waits for what came of it.
async fn went(bridge: &mut Bridge, intent: Intent, did: Did) -> Fallible<Done> {
    bridge.intents.send(intent);
    let view = until(bridge, |view| {
        view.back.as_ref().is_some_and(|back| match &back.stands {
            Stands::Done(done) => done.did == did,
            Stands::Failed(_) | Stands::Unknown => true,
            _ => false,
        })
    })
    .await?;
    match view.back.map(|back| back.stands) {
        Some(Stands::Done(done)) => Ok(done),
        other => Err(format!("{other:?}").into()),
    }
}

/// The names of the files that went back, and whether each is there now.
fn put(done: &Done) -> Vec<(String, bool)> {
    done.files
        .iter()
        .map(|file| {
            let name = file.path.file_name().unwrap_or_default();
            (name.to_string_lossy().into_owned(), file.there)
        })
        .collect()
}

/// What the engine finds kept in `folder` for a conversation.
async fn changes(folder: &Path, conversation: &ConversationId) -> Fallible<Vec<TurnChanges>> {
    let (_host, mut runtime) = ActorHost::launch().await?;
    let kept = KeptFiles::start(&runtime, KeptFilesConfig::new(folder)).await;
    let found = kept
        .ask_with_timeout(ListChanges::new(conversation.clone()), PATIENCE)
        .await?
        .result;
    runtime.shutdown_all().await?;
    Ok(found?)
}

/// The names of the records of a conversation's turns, without their end.
fn recorded(folder: &Path) -> Fallible<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        names.extend(name.strip_suffix(".json").map(str::to_owned));
    }
    Ok(names)
}

/// Every file under a folder.
fn files_under(folder: &Path) -> Fallible<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            found.extend(files_under(&path)?);
        } else {
            found.push(path);
        }
    }
    Ok(found)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_file_is_copied_as_it_was_and_the_copy_goes_with_the_chat() -> Outcome {
    let [call, said] = writes("notes.txt");
    let model = MockServer::start(vec![call, said]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let notes = folder.path().join("notes.txt");
    std::fs::write(&notes, BEFORE)?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None).await;
    let kept = home.path().join("kept");
    let own = kept.join(chat.conversation().to_string());

    let (engine, mut bridge) = started(&model, home.path(), folder.path(), Some(&chat), "").await?;
    changed(&mut bridge).await?;
    engine.shutdown().await?;
    assert_eq!(std::fs::read_to_string(&notes)?, AFTER);
    listed(&mut chats, |view| {
        view.chats.first().is_some_and(|chat| chat.messages > 0)
    })
    .await?;

    // What is kept is under the turn's own name, the one its record has.
    let turns = changes(&kept, chat.conversation()).await?;
    let [turn] = turns.as_slice() else {
        return Err(format!("{turns:?}").into());
    };
    let records = home
        .path()
        .join("turns")
        .join(chat.conversation().to_string());
    assert_eq!(recorded(&records)?, [turn.turn.to_string()]);
    let [file] = turn.files.as_slice() else {
        return Err(format!("{:?}", turn.files).into());
    };
    assert_eq!(file.path.file_name(), notes.file_name());
    assert_eq!((file.was, file.now), (FileWas::There, FileNow::AsLeft));
    assert_eq!(turn.others, 0);

    // The copy is what the person wrote, and nobody else may read it.
    let mut copies = 0;
    for file in files_under(&own)? {
        copies += usize::from(std::fs::read(&file)? == BEFORE.as_bytes());
        assert_eq!(std::fs::metadata(&file)?.permissions().mode() & 0o077, 0);
    }
    assert_eq!(copies, 1);

    // The chat takes it along when it is deleted.
    let id = chat.id().clone();
    drop(chat);
    library.intents.send(LibraryIntent::Delete(id));
    let view = listed(&mut chats, |view| view.chats.is_empty()).await?;
    closing.close().await;
    assert_eq!(view.notice, None);
    assert!(!own.exists());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_after_the_engine_was_replaced_adds_to_the_copies() -> Outcome {
    let [first, first_said] = writes("notes.txt");
    let [second, second_said] = writes("new.txt");
    let model = MockServer::start(vec![first, first_said, second, second_said]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("notes.txt"), BEFORE)?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None).await;

    // One engine after the other, each with the chat to itself.
    for _ in 0..2 {
        let (engine, mut bridge) =
            started(&model, home.path(), folder.path(), Some(&chat), "").await?;
        changed(&mut bridge).await?;
        engine.shutdown().await?;
    }

    let turns = changes(&home.path().join("kept"), chat.conversation()).await?;
    let was: Vec<_> = turns
        .iter()
        .flat_map(|turn| turn.files.iter().map(|file| file.was))
        .collect();
    assert_eq!(turns.len(), 2);
    assert_eq!(was, [FileWas::There, FileWas::Absent]);
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn no_copies_are_made_where_the_setup_or_the_chat_wants_none() -> Outcome {
    let [one, one_said] = writes("notes.txt");
    let [two, two_said] = writes("notes.txt");
    let model = MockServer::start(vec![one, one_said, two, two_said]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None).await;

    // A setup that says so, and a chat that is saved nowhere.
    for (chat, about_chats) in [(Some(&chat), "keep_changes = false"), (None, "")] {
        let notes = folder.path().join("notes.txt");
        std::fs::write(&notes, BEFORE)?;
        let (engine, mut bridge) =
            started(&model, home.path(), folder.path(), chat, about_chats).await?;
        changed(&mut bridge).await?;
        engine.shutdown().await?;
        assert_eq!(std::fs::read_to_string(&notes)?, AFTER);
        assert!(!home.path().join("kept").exists());
    }
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_goes_on_where_no_copy_can_be_made() -> Outcome {
    let [call, said] = writes("notes.txt");
    let model = MockServer::start(vec![call, said]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    // Where the folder of the copies should be, there is a file.
    std::fs::write(home.path().join("kept"), "in the way")?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None).await;

    let (engine, mut bridge) = started(&model, home.path(), folder.path(), Some(&chat), "").await?;
    changed(&mut bridge).await?;
    engine.shutdown().await?;
    assert_eq!(
        std::fs::read_to_string(folder.path().join("notes.txt"))?,
        AFTER
    );
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn files_go_back_and_forth_and_the_model_is_told() -> Outcome {
    let [first, first_said] = writes("notes.txt");
    let [second, second_said] = writes("new.txt");
    let model = MockServer::start(vec![
        first,
        first_said,
        second,
        second_said,
        Round::text("I will read them."),
    ])
    .await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let notes = folder.path().join("notes.txt");
    let new = folder.path().join("new.txt");
    std::fs::write(&notes, BEFORE)?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None).await;
    let (engine, mut bridge) = started(&model, home.path(), folder.path(), Some(&chat), "").await?;
    assert!(bridge.feed.latest().goes_back);
    changed(&mut bridge).await?;
    changed(&mut bridge).await?;

    // From the second message on, only the second file is meant.
    let offer = offered(&mut bridge, 2).await?;
    assert_eq!(offer.goes_back().count(), 1);
    // Looking has changed nothing, and nothing was put back before.
    let offer = offered(&mut bridge, 0).await?;
    assert_eq!(offer.goes_back().count(), 2);
    assert_eq!((offer.work.unknown, offer.undo.as_ref()), (0, None));
    assert_eq!(std::fs::read_to_string(&notes)?, AFTER);
    assert!(new.exists());

    let back = Intent::PutBack {
        also: Vec::new(),
        and_the_chat: false,
    };
    let mut gone = put(&went(&mut bridge, back, Did::PutBack).await?);
    gone.sort();
    assert_eq!(
        gone,
        [
            ("new.txt".to_owned(), false),
            ("notes.txt".to_owned(), true)
        ]
    );
    assert_eq!(std::fs::read_to_string(&notes)?, BEFORE);
    assert!(!new.exists());

    // Undone, and that undone too. Each time the file that was made is
    // said to be what it is.
    for (did_restore, wanted) in [(true, AFTER), (false, BEFORE), (true, AFTER)] {
        let before = bridge.feed.latest().back;
        bridge.intents.send(Intent::Undo);
        let view = until(&mut bridge, |view| {
            view.back != before && !view.is_putting_back()
        })
        .await?;
        let Some(Stands::Done(done)) = view.back.map(|back| back.stands) else {
            return Err("it was not done".into());
        };
        assert_eq!(done.did, Did::Undid);
        assert!(done.left.is_empty(), "{:?}", done.left);
        assert!(put(&done).contains(&("new.txt".to_owned(), did_restore)));
        assert_eq!(new.exists(), did_restore);
        assert_eq!(std::fs::read_to_string(&notes)?, wanted);
    }
    assert!(bridge.feed.latest().told);

    // A later look offers to undo the last of them.
    assert!(offered(&mut bridge, 0).await?.undo.is_some());

    // The model hears of it with the next question, and not before.
    assert_eq!(model.requests().len(), 4);
    bridge.intents.send(Intent::Submit {
        text: "Go on.".to_owned(),
    });
    let view = until(&mut bridge, |view| {
        view.live.is_none() && view.settled.len() == 6
    })
    .await?;
    assert_eq!(view.back, None);
    assert!(!view.told);
    let last = model.requests().pop().ok_or("nothing was sent")?;
    let told = serde_json::to_string(&last["messages"])?;
    assert!(told.contains("The person put files back"), "{told}");
    assert!(told.contains("The person undid putting files back"));
    // What it was told is no message of the person's.
    let drawn: Vec<&str> = view.settled.iter().map(|row| &*row.text).collect();
    assert!(!drawn.iter().any(|text| text.contains("files back")));

    engine.shutdown().await?;
    listed(&mut chats, |view| {
        view.chats.first().is_some_and(|chat| chat.messages > 0)
    })
    .await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_somebody_else_changed_stays_unless_it_is_named() -> Outcome {
    const OWN: &str = "what the person wrote since\n";
    let [call, said] = writes("notes.txt");
    let model = MockServer::start(vec![call, said]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let notes = folder.path().join("notes.txt");
    std::fs::write(&notes, BEFORE)?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None).await;
    let (engine, mut bridge) = started(&model, home.path(), folder.path(), Some(&chat), "").await?;
    changed(&mut bridge).await?;
    std::fs::write(&notes, OWN)?;

    let offer = offered(&mut bridge, 0).await?;
    assert_eq!(offer.goes_back().count(), 0);
    let named: Vec<PathBuf> = offer.asks_for().map(|file| file.path.clone()).collect();
    assert_eq!(named.len(), 1);

    // Without its name nothing happens, and the card still asks.
    bridge.intents.send(Intent::PutBack {
        also: Vec::new(),
        and_the_chat: false,
    });
    offered(&mut bridge, 0).await?;
    assert_eq!(std::fs::read_to_string(&notes)?, OWN);

    // Changed once more after the person saw the list, it stays too.
    std::fs::write(&notes, "and once more\n")?;
    let back = Intent::PutBack {
        also: named.clone(),
        and_the_chat: false,
    };
    let done = went(&mut bridge, back, Did::PutBack).await?;
    assert!(done.files.is_empty());
    assert_eq!((done.left.len(), done.undo.as_ref()), (1, None));
    assert_eq!(std::fs::read_to_string(&notes)?, "and once more\n");
    assert!(!bridge.feed.latest().told);

    // Named as it is, it goes back, and what the person wrote can be had
    // again.
    offered(&mut bridge, 0).await?;
    went(
        &mut bridge,
        Intent::PutBack {
            also: named,
            and_the_chat: false,
        },
        Did::PutBack,
    )
    .await?;
    assert_eq!(std::fs::read_to_string(&notes)?, BEFORE);
    went(&mut bridge, Intent::Undo, Did::Undid).await?;
    assert_eq!(std::fs::read_to_string(&notes)?, "and once more\n");

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reopened_chat_goes_back_too_and_says_what_it_does_not_know() -> Outcome {
    let [first, first_said] = writes("notes.txt");
    let [second, second_said] = writes("new.txt");
    let model = MockServer::start(vec![first, first_said, second, second_said]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let notes = folder.path().join("notes.txt");
    std::fs::write(&notes, BEFORE)?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None).await;

    // One turn without copies.
    let about = "keep_changes = false";
    let (engine, mut bridge) =
        started(&model, home.path(), folder.path(), Some(&chat), about).await?;
    let view = changed(&mut bridge).await?;
    assert!(!view.goes_back);
    // The chat can go back without them. What it did to files is not known.
    let offer = offered(&mut bridge, 0).await?;
    assert_eq!((offer.goes_back().count(), offer.work.unknown), (0, 1));
    engine.shutdown().await?;
    drop(chat);

    // The next one with them, in the chat as it was saved.
    let file = home.path().join("config.toml");
    let text = std::fs::read_to_string(&file)?.replace(about, "");
    std::fs::write(&file, text)?;
    let mut turns = 1;
    for changes in [true, false] {
        let view = listed(&mut chats, |view| {
            view.chats
                .first()
                .is_some_and(|chat| chat.messages >= turns * 4)
        })
        .await?;
        let reopened = library
            .shelf
            .open(&view.chats[0])
            .await
            .map_err(|why| format!("{why:?}"))?;
        let (engine, mut bridge) =
            opened(file.clone(), folder.path(), Carried::from(reopened)).await?;
        if changes {
            changed(&mut bridge).await?;
            turns += 1;
        }
        let offer = offered(&mut bridge, 0).await?;
        // The first turn is not known, and that is said. The second is.
        assert_eq!((offer.goes_back().count(), offer.work.unknown), (1, 1));
        if !changes {
            // The model was told before the chat was closed.
            assert!(bridge.feed.latest().told);
        }
        went(
            &mut bridge,
            Intent::PutBack {
                also: Vec::new(),
                and_the_chat: false,
            },
            Did::PutBack,
        )
        .await?;
        assert!(!folder.path().join("new.txt").exists());
        assert_eq!(std::fs::read_to_string(&notes)?, AFTER);
        went(&mut bridge, Intent::Undo, Did::Undid).await?;
        engine.shutdown().await?;
    }
    closing.close().await;
    Ok(())
}

/// Lets the chat go back to before the message its session has given up on,
/// as a front end does it, and says what came of it.
async fn earlier(
    engine: Engine,
    bridge: &mut Bridge,
    home: &Path,
    folder: &Path,
) -> Fallible<(WentBack, Engine, Bridge)> {
    let view = until(bridge, |view| view.leaving().is_some()).await?;
    let leaving = view.leaving().cloned().ok_or("it was there")?;
    let source = Source::Files(vec![Candidate {
        origin: Origin::Own,
        file: home.join("config.toml"),
    }]);
    let (opening, said) = engine::reopen_earlier(
        Shutdown::new(engine, tokio::runtime::Handle::current()),
        source,
        Ok(folder.to_owned()),
        leaving,
    );
    let went = said.await.ok_or("the engine did not say")?;
    let Opening::Starting(Starting { engine, .. }) = opening else {
        return Err("it did not start".into());
    };
    let Opened { engine, bridge, .. } = engine
        .opened()
        .await
        .map_err(|problem| format!("{problem:?}"))?;
    Ok((went, engine, bridge))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chat_goes_back_and_leaves_the_files() -> Outcome {
    let [first, first_said] = writes("notes.txt");
    let [second, second_said] = writes("new.txt");
    let model = MockServer::start(vec![
        first,
        first_said,
        second,
        second_said,
        Round::text("I will look."),
    ])
    .await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let new = folder.path().join("new.txt");
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None).await;
    let (engine, mut bridge) = started(&model, home.path(), folder.path(), Some(&chat), "").await?;
    changed(&mut bridge).await?;
    changed(&mut bridge).await?;

    offered(&mut bridge, 2).await?;
    bridge.intents.send(Intent::TakeTheChatBack);
    let (went, engine, mut bridge) =
        earlier(engine, &mut bridge, home.path(), folder.path()).await?;
    assert_eq!(went.why_not, None);
    let view = bridge.feed.latest();
    let rows: Vec<&str> = view.settled.iter().map(|row| &*row.text).collect();
    assert_eq!(rows, ["Write it.", "Written."]);
    // The file the second turn made is still there, and the model is to
    // hear of it.
    assert!(new.exists());
    assert!(view.told);

    // What the first turn changed can still go back in the shorter chat.
    let offer = offered(&mut bridge, 0).await?;
    assert_eq!((offer.goes_back().count(), offer.work.unknown), (1, 0));
    bridge.intents.send(Intent::Stay);

    bridge.intents.send(Intent::Submit {
        text: "Go on.".to_owned(),
    });
    until(&mut bridge, |view| {
        view.live.is_none() && view.settled.len() == 4
    })
    .await?;
    let last = model.requests().pop().ok_or("nothing was sent")?;
    let told = serde_json::to_string(&last["messages"])?;
    assert!(told.contains("new.txt"), "{told}");
    assert!(!told.contains("notes.txt\" holds"), "{told}");

    // The chat as it was is kept under the one that goes on.
    let view = listed(&mut chats, |view| {
        view.chats.len() == 2 && view.chats.iter().any(|one| one.id == *chat.id())
    })
    .await?;
    let under: Vec<_> = library::entries(&view.chats)
        .into_iter()
        .filter_map(|entry| entry.under)
        .collect();
    assert_eq!(under, [chat.id()]);

    engine.shutdown().await?;
    drop((chat, went));
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chat_and_the_files_go_back_together() -> Outcome {
    let [first, first_said] = writes("notes.txt");
    let model = MockServer::start(vec![first, first_said, Round::text("Hello.")]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let notes = folder.path().join("notes.txt");
    std::fs::write(&notes, BEFORE)?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None).await;
    let (engine, mut bridge) = started(&model, home.path(), folder.path(), Some(&chat), "").await?;
    changed(&mut bridge).await?;

    offered(&mut bridge, 0).await?;
    bridge.intents.send(Intent::PutBack {
        also: Vec::new(),
        and_the_chat: true,
    });
    let (went, engine, mut bridge) =
        earlier(engine, &mut bridge, home.path(), folder.path()).await?;
    assert_eq!(went.why_not, None);
    assert_eq!(std::fs::read_to_string(&notes)?, BEFORE);
    let view = bridge.feed.latest();
    assert!(view.settled.is_empty());
    // Neither the chat nor the folder has a trace of the turn, so there is
    // nothing the model has to hear.
    assert!(!view.told);

    bridge.intents.send(Intent::Submit {
        text: "Hello.".to_owned(),
    });
    until(&mut bridge, |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    let last = model.requests().pop().ok_or("nothing was sent")?;
    assert!(!serde_json::to_string(&last["messages"])?.contains("notes.txt"));

    engine.shutdown().await?;
    drop((chat, went));
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_person_always_allows_stays_allowed_in_the_shorter_chat() -> Outcome {
    let [first, first_said] = writes("one.txt");
    let [second, second_said] = writes("two.txt");
    let model = MockServer::start(vec![first, first_said, second, second_said]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None).await;
    let (engine, mut bridge) = started(&model, home.path(), folder.path(), Some(&chat), "").await?;
    let ask = || Intent::Submit {
        text: "Write it.".to_owned(),
    };
    bridge.intents.send(ask());
    let view = until(&mut bridge, |view| asking(view).is_some()).await?;
    bridge.intents.send(Intent::Answer {
        approval: asking(&view).ok_or("it was up")?,
        answer: Answer::Always,
    });
    until(&mut bridge, |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;

    offered(&mut bridge, 0).await?;
    bridge.intents.send(Intent::TakeTheChatBack);
    let (went, engine, mut bridge) =
        earlier(engine, &mut bridge, home.path(), folder.path()).await?;
    assert_eq!(went.why_not, None);

    bridge.intents.send(ask());
    let view = until(&mut bridge, |view| {
        asking(view).is_some() || (view.live.is_none() && view.settled.len() == 2)
    })
    .await?;
    assert_eq!(asking(&view), None);
    assert!(folder.path().join("two.txt").exists());

    engine.shutdown().await?;
    drop((chat, went));
    closing.close().await;
    Ok(())
}
