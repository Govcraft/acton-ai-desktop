//! Calling the person back to a chat they looked away from, through the
//! real engine and the real actors, with no window. The model is a script.

use std::time::Duration;

use acton_ai::attention::{About, Presence, Standing};
use acton_ai_desktop::calling::{Calls, Feed};
use acton_ai_desktop::chat::{Answer, ApprovalId, ChatView, Consent, Intent};
use acton_ai_desktop::engine::{Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::trust::{Changes, Sandbox};

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// Waits until what a front end is shown is as `wanted`.
async fn until(
    feed: &mut Feed,
    what: &str,
    wanted: impl Fn(Calls) -> bool,
) -> anyhow::Result<Calls> {
    let waiting = async {
        loop {
            let calls = feed.latest();
            if wanted(calls) {
                return Ok(calls);
            }
            anyhow::ensure!(feed.changed().await, "the caller stopped before {what}");
        }
    };
    tokio::time::timeout(PATIENCE, waiting)
        .await
        .map_err(|_| anyhow::anyhow!("timed out waiting until {what}: {:?}", feed.latest()))?
}

/// The question that is up and takes an answer.
fn open_question(view: &ChatView) -> Option<ApprovalId> {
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
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_who_looked_away_is_called_to_a_question_and_the_chat_is_marked()
-> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = Engine::launch(Launch::new(
        Model::Scripted(Pace::INSTANT),
        ToolSetup::In {
            folder: folder.path().canonicalize()?,
            changes: Changes::Ask,
            sandbox: Sandbox::Off,
        },
    ))
    .await?;
    let mut calls = engine.calls();
    assert_eq!(calls.feed.latest(), Calls::default());
    calls.here.is(Presence::Away);

    bridge.intents.send(Intent::Submit {
        text: "write notes.txt".to_owned(),
    });
    let told = until(&mut calls.feed, "the question was told", |calls| {
        calls.last.is_some()
    })
    .await?;
    assert_eq!(told.standing, Standing::NeedsAnswer);
    assert_eq!(told.last.map(|call| call.about), Some(About::Question));

    let asked = tokio::time::timeout(PATIENCE, async {
        loop {
            if let Some(approval) = open_question(&bridge.feed.latest()) {
                return Ok(approval);
            }
            anyhow::ensure!(bridge.feed.changed().await, "the session stopped first");
        }
    })
    .await??;
    bridge.intents.send(Intent::Answer {
        approval: asked,
        answer: Answer::Yes,
    });
    let finished = until(&mut calls.feed, "the chat was finished", |calls| {
        calls.standing == Standing::Finished
    })
    .await?;
    // It was over in a few seconds, which is not worth a call.
    assert_eq!(finished.last, told.last);

    // Looking at it takes the mark away.
    calls.here.is(Presence::Here);
    until(&mut calls.feed, "the mark was gone", |calls| {
        calls.standing == Standing::Quiet
    })
    .await?;

    // Nothing of the caller keeps the engine from stopping.
    engine.shutdown().await?;
    while calls.feed.changed().await {}
    Ok(())
}
