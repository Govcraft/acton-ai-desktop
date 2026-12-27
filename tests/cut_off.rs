//! What a chat shows of a turn whose program was killed while it ran,
//! through the real engine, the real library and the real files, with no
//! window. The program that is killed is this one, started once more.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Consent, Ending, Intent, Progress, Retry};
use acton_ai_desktop::engine::{self, Carried, Engine, Opened};
use acton_ai_desktop::library::{self, LibraryBridge, LibraryIntent, Place};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_testkit::{MockServer, Round, tool_results};
use serde_json::json;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(30);

/// Tells the program that is to be killed where its files are.
const PLACE: &str = "ACTON_AI_DESKTOP_TEST_CUT_OFF";

/// What it says once the turn is in the file as far as it came.
const SAVED: &str = "the turn is saved so far";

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

/// The app at work in `home`, where the model may read files and run
/// commands.
async fn opened(model: &MockServer, home: &Path, carried: Carried) -> Fallible<(Engine, Bridge)> {
    let named = |problem: Problem| format!("{problem:?}");
    let file = home.join("config.toml");
    let text = format!(
        "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n\n\
         [tool_policy]\nallow = [\"bash\", \"read_file\"]\n",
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
        Ok(home.join("work")),
        Some(carried),
    )
    .await
    .map_err(named)?;
    Ok((engine, bridge))
}

fn library_in(home: &Path) -> (LibraryBridge, library::Closing) {
    let place = Place::File(home.join("chats.db"));
    library::begin(place, &tokio::runtime::Handle::current())
}

/// The program that is killed. It does nothing in an ordinary run.
#[tokio::test(flavor = "multi_thread")]
async fn the_program_that_is_killed() -> Outcome {
    let Ok(home) = std::env::var(PLACE) else {
        return Ok(());
    };
    let home = Path::new(&home);
    let notes = home.join("work/notes.txt");
    let model = MockServer::start(vec![
        Round::text("Let me look. ").with_tool_call(
            "call_1",
            "read_file",
            json!({ "path": notes }),
        ),
        Round::text("Now the work. ").with_tool_call(
            "call_2",
            "bash",
            json!({ "command": "echo half > half.txt; sleep 20" }),
        ),
    ])
    .await;
    let (library, _closing) = library_in(home);
    let chat = library.shelf.new_chat(None);
    let conversation = chat.conversation().clone();
    let carried = Carried {
        saved: Some(chat),
        ..Carried::default()
    };
    let (_engine, mut bridge) = opened(&model, home, carried).await?;
    bridge.intents.send(Intent::Submit {
        text: "Do the work.".to_owned(),
    });
    until(&mut bridge, |view| {
        view.live.as_ref().is_some_and(|live| live.tools.len() == 2)
    })
    .await?;
    // Nothing tells of what is saved while a turn runs, so it is looked at.
    let mut again = tokio::time::interval(Duration::from_millis(20));
    let waiting = async {
        loop {
            again.tick().await;
            let notes = library.shelf.noted(&conversation).await?;
            let there = notes.last().is_some_and(|kept| kept.note.tools.len() == 2);
            if there && home.join("work/half.txt").exists() {
                return Fallible::Ok(());
            }
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await??;
    let mut out = std::io::stdout();
    writeln!(out, "\n{SAVED}")?;
    out.flush()?;
    // It is killed long before this is over.
    tokio::time::sleep(PATIENCE).await;
    Ok(())
}

/// Has another program run the turn in `home`, and kills it once the turn is
/// saved as far as it came.
fn cut_off_in(home: &Path) -> Outcome {
    let mut program = Command::new(std::env::current_exe()?)
        .args(["the_program_that_is_killed", "--exact", "--nocapture"])
        .env(PLACE, home)
        .stdout(Stdio::piped())
        .spawn()?;
    let out = BufReader::new(program.stdout.take().ok_or("it says nothing")?);
    let saved = out
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains(SAVED));
    program.kill()?;
    program.wait()?;
    assert!(saved, "the turn was never saved");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_whose_program_was_killed_comes_back_with_what_it_had_done() -> Outcome {
    let folder = tempfile::tempdir()?;
    let home = folder.path();
    std::fs::create_dir(home.join("work"))?;
    std::fs::write(home.join("work/notes.txt"), "a note\n")?;
    cut_off_in(home)?;

    let (library, closing) = library_in(home);
    let mut feed = library.feed.clone();
    library.intents.send(LibraryIntent::Refresh);
    let waiting = async {
        while feed.latest().chats.is_empty() {
            assert!(feed.changed().await, "the library stopped");
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?;
    let listed = feed.latest().chats[0].clone();
    let reopened = library.shelf.open(&listed).await;
    let reopened = reopened.map_err(|why| format!("{why:?}"))?;
    let model = MockServer::start(vec![Round::text("Done now.")]).await;
    let (engine, mut bridge) = opened(&model, home, Carried::from(reopened)).await?;

    let view = bridge.feed.latest();
    assert_eq!(view.settled.len(), 2);
    let row = &view.settled[1];
    assert_eq!(row.ending, Ending::CutOff);
    assert!(row.text.contains("Let me look."), "{}", row.text);
    let [looked, worked] = &*row.tools else {
        return Err(format!("{:?}", row.tools).into());
    };
    // One had ended, and one had begun.
    let Progress::Finished { success: true, .. } = looked.progress else {
        return Err(format!("{looked:?}").into());
    };
    assert_eq!(
        (&worked.consent, &worked.progress),
        (&Consent::NotAsked, &Progress::CutOff)
    );
    assert_eq!(view.retry(), Some(Retry::TryAgain));

    // Another try takes up from what the turn had done, and the model is
    // told of the call that may have done a part of its work.
    bridge.intents.send(Intent::Retry);
    let view = until(&mut bridge, |view| {
        let last = view.settled.last();
        view.live.is_none() && last.is_some_and(|last| last.ending == Ending::Complete)
    })
    .await?;
    let last = view.settled.last().map(|row| Arc::clone(&row.text));
    assert_eq!(last.as_deref(), Some("Done now."));
    let requests = model.requests();
    let told = tool_results(&requests[0]);
    assert_eq!(told.len(), 2);
    assert!(told[0].contains("a note"), "{told:?}");
    assert!(!told[1].contains("half"), "{told:?}");
    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}
