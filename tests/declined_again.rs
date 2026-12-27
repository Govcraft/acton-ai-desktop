//! A call the person declined is not put to them twice in one turn,
//! through the real engine and the real actors, with no window.
//!
//! A model that is told no often sends the very same call again at once.
//! The engine's turn remembers a call the person said a plain no to, and
//! refuses the same call again without calling the hook. The window's gate
//! is that hook, so the person is asked once. A no with words is another
//! matter: the model reads them and may do as they say, so the same call
//! can come up again and is asked about.
//!
//! The model is a server of the test's own on this machine. In one turn it
//! asks to write `note.txt`, asks for the very same call again, asks to
//! write `other.txt`, and then says it is done.
//!
//! The sandbox is off, because it runs each call in a copy of the program
//! that started it, and a test program cannot be one.

use std::time::Duration;

use acton_ai::approval::refusal;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::{Bridge, Feed};
use acton_ai_desktop::chat::{Answer, ApprovalId, ChatView, Consent, Intent, Progress, ToolCall};
use acton_ai_desktop::engine::{self, Engine, Opened};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_testkit::{MockServer, Round, tool_results};
use serde_json::json;

type Outcome = Result<(), Box<dyn std::error::Error>>;
type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

const TOOL: &str = "write_file";

/// The key the setup file has for the model's server. Made up.
const KEY: &str = "sk-made-up-0123456789";

fn write(call: &str, path: &str) -> Round {
    Round::tool_call(call, TOOL, json!({ "path": path, "content": "written" }))
}

/// Waits until the chat looks the way `seen` says.
async fn said(feed: &mut Feed, what: &str, seen: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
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
        Ok(None) => Err(format!("the chat stopped before {what}").into()),
        Err(_) => Err(format!("the chat never showed {what}").into()),
    }
}

fn path_of(tool: &ToolCall) -> &str {
    tool.arguments["path"].as_str().unwrap_or_default()
}

/// The questions that are up and take an answer: the file each is about
/// and the name its answer carries.
fn questions(view: &ChatView) -> Vec<(String, ApprovalId)> {
    view.live
        .iter()
        .flat_map(|live| live.tools.iter())
        .filter_map(|tool| match &tool.consent {
            Consent::Asking {
                approval,
                open: true,
                ..
            } => Some((path_of(tool).to_owned(), approval.clone())),
            _ => None,
        })
        .collect()
}

/// Everything the model was told about its calls, over all its requests.
fn told(model: &MockServer) -> Vec<String> {
    let mut all: Vec<String> = model
        .requests()
        .iter()
        .flat_map(tool_results)
        .map(str::to_owned)
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// The engine on a setup file that names `model`, with tools in `folder`.
async fn open(model: &MockServer, folder: &std::path::Path) -> Fallible<(Engine, Bridge)> {
    let config = tempfile::tempdir()?;
    let file = config.path().join("config.toml");
    std::fs::write(
        &file,
        format!(
            "default_provider = \"local\"\n\n{}api_key = \"{KEY}\"\n\n[sandbox]\nenabled = false\n",
            model.provider_toml("local", "model-a"),
        ),
    )?;
    let setup = setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(|problem| format!("{problem:?}"))?;
    let Opened { engine, bridge, .. } = engine::open_signed(
        Some(setup),
        &Remembered::default(),
        None,
        Ok(folder.canonicalize()?),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    Ok((engine, bridge))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_declined_call_sent_again_is_refused_and_the_person_is_asked_once() -> Outcome {
    let model = MockServer::start_looping(vec![
        write("call_1", "note.txt"),
        // The very same call, right after the no.
        write("call_2", "note.txt"),
        // Another call: this one is asked about as usual.
        write("call_3", "other.txt"),
        Round::text("Done."),
    ])
    .await;
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = open(&model, folder.path()).await?;

    bridge.intents.send(Intent::Submit {
        text: "Write the note.".to_owned(),
    });
    let view = said(&mut bridge.feed, "the first question", |view| {
        !questions(view).is_empty()
    })
    .await?;
    let asked = questions(&view);
    let [(path, first)] = asked.as_slice() else {
        return Err(format!("one question was expected: {asked:?}").into());
    };
    assert_eq!(path, "note.txt");
    bridge.intents.send(Intent::Answer {
        approval: first.clone(),
        answer: Answer::No,
    });

    // The next question is about the other file. The same call sent again
    // was never put to the person.
    let view = said(
        &mut bridge.feed,
        "the question about the other file",
        |view| {
            let up = questions(view);
            assert!(
                up.iter()
                    .all(|(path, approval)| approval == first || path == "other.txt"),
                "the person was asked again about the call they declined: {up:?}"
            );
            up.iter().any(|(path, _)| path == "other.txt")
        },
    )
    .await?;
    let (_, second) = questions(&view)
        .into_iter()
        .find(|(path, _)| path == "other.txt")
        .ok_or("no question about the other file")?;
    bridge.intents.send(Intent::Answer {
        approval: second,
        answer: Answer::Yes,
    });

    let view = said(&mut bridge.feed, "the answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;

    // What ran is what the person said yes to.
    assert!(!folder.path().join("note.txt").exists());
    assert_eq!(
        std::fs::read_to_string(folder.path().join("other.txt"))?,
        "written"
    );
    // The model was told of the no, and then that nobody was asked again.
    let told = told(&model);
    assert!(
        told.iter()
            .any(|result| result.contains(&refusal::declined(TOOL))),
        "{told:?}"
    );
    assert!(
        told.iter()
            .any(|result| result.contains(&refusal::declined_already(TOOL))),
        "{told:?}"
    );
    // The transcript has all three calls, and says of each what happened.
    // The call that was sent again is a call the person declined: their
    // no is what refused it.
    let answer = view.settled.last().ok_or("no answer was settled")?;
    let calls: Vec<(&str, &Consent, bool)> = answer
        .tools
        .iter()
        .map(|tool| {
            (
                path_of(tool),
                &tool.consent,
                matches!(tool.progress, Progress::Finished { success: true, .. }),
            )
        })
        .collect();
    assert_eq!(
        calls,
        [
            ("note.txt", &Consent::Declined { words: None }, false),
            ("note.txt", &Consent::DeclinedAlready, false),
            ("other.txt", &Consent::Allowed, true),
        ]
    );

    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn words_with_a_no_reach_the_model_and_the_same_call_may_come_up_again() -> Outcome {
    const WORDS: &str = "keep a copy of the old note first, and leave out [redacted]";
    let model = MockServer::start_looping(vec![
        write("call_1", "note.txt"),
        // The very same call, once the person's words were seen to.
        write("call_2", "note.txt"),
        Round::text("Done."),
    ])
    .await;
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = open(&model, folder.path()).await?;

    bridge.intents.send(Intent::Submit {
        text: "Write the note.".to_owned(),
    });
    let view = said(&mut bridge.feed, "the first question", |view| {
        !questions(view).is_empty()
    })
    .await?;
    let (_, first) = questions(&view).remove(0);
    bridge.intents.send(Intent::Answer {
        approval: first.clone(),
        // The person names a key in it. The model is not given one.
        answer: Answer::no_saying(&WORDS.replace("[redacted]", KEY)),
    });

    let view = said(&mut bridge.feed, "the same question again", |view| {
        questions(view)
            .iter()
            .any(|(_, approval)| *approval != first)
    })
    .await?;
    assert!(!folder.path().join("note.txt").exists());
    let (path, second) = questions(&view).remove(0);
    assert_eq!(path, "note.txt");
    bridge.intents.send(Intent::Answer {
        approval: second,
        answer: Answer::Yes,
    });
    let view = said(&mut bridge.feed, "the answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;

    assert!(folder.path().join("note.txt").exists());
    let told = told(&model);
    assert!(told.iter().any(|result| result.contains(WORDS)), "{told:?}");
    assert!(!told.iter().any(|result| result.contains(KEY)), "{told:?}");
    let answer = view.settled.last().ok_or("no answer was settled")?;
    let consents: Vec<&Consent> = answer.tools.iter().map(|tool| &tool.consent).collect();
    assert_eq!(
        consents,
        [
            &Consent::Declined {
                words: Some(WORDS.into())
            },
            &Consent::Allowed
        ]
    );

    engine.shutdown().await?;
    Ok(())
}
