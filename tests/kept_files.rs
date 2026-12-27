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
use acton_ai_desktop::chat::{Answer, ApprovalId, ChatView, Consent, Ending, Intent};
use acton_ai_desktop::engine::{self, Carried, Engine, Opened};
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
    let chat = library.shelf.new_chat(None);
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
    let chat = library.shelf.new_chat(None);

    // One engine after the other, each with the chat to itself.
    let (engine, mut bridge) = started(&model, home.path(), folder.path(), Some(&chat), "").await?;
    changed(&mut bridge).await?;
    let carried = engine.carried();
    engine.shutdown().await?;
    let file = home.path().join("config.toml");
    let (engine, mut bridge) = opened(file, folder.path(), carried).await?;
    changed(&mut bridge).await?;
    engine.shutdown().await?;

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
    let chat = library.shelf.new_chat(None);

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
    let chat = library.shelf.new_chat(None);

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
