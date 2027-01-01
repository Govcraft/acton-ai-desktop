//! The limits a setup file sets for a turn, through the real engine and the
//! real actors, with no window. What counts is that a turn stops, or a tool
//! does, where the file says so.

use std::time::Duration;

use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{Answer, ChatView, Consent, Ending, Intent};
use acton_ai_desktop::engine::{self, Background, Opened};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_testkit::{MockServer, Round, tool_results};
use serde_json::json;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// One turn on a setup with these `defaults`, with a yes to every call.
async fn turn(model: &MockServer, defaults: &str) -> Fallible<ChatView> {
    let data = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    let file = data.path().join("config.toml");
    std::fs::write(
        &file,
        format!(
            "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n\n[defaults]\n{defaults}\n",
            model.provider_toml("local", "model-a"),
        ),
    )?;
    let setup = setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(|problem| format!("{problem:?}"))?;
    let Opened {
        engine, mut bridge, ..
    } = engine::open_counting(
        Some(setup),
        &Remembered::default(),
        None,
        Ok(project.path().to_owned()),
        None,
        None,
        Background::default(),
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;

    bridge.intents.send(Intent::Submit {
        text: "Go on.".to_owned(),
    });
    let view = tokio::time::timeout(PATIENCE, ended(&mut bridge)).await??;
    engine.shutdown().await?;
    Ok(view)
}

/// Waits until the turn is over and says yes to each call on the way.
async fn ended(bridge: &mut Bridge) -> Fallible<ChatView> {
    loop {
        let view = bridge.feed.latest();
        if view.live.is_none() && view.settled.len() == 2 {
            return Ok(view);
        }
        for tool in view.live.iter().flat_map(|live| live.tools.iter()) {
            if let Consent::Asking {
                approval,
                open: true,
                ..
            } = &tool.consent
            {
                bridge.intents.send(Intent::Answer {
                    approval: approval.clone(),
                    answer: Answer::Yes,
                });
            }
        }
        if !bridge.feed.changed().await {
            return Err("the chat stopped before the answer".into());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_repeats_itself_stops_where_the_file_says() -> Outcome {
    let same = || {
        MockServer::start_looping(vec![Round::tool_call(
            "call_1",
            "read_file",
            json!({ "path": "missing.txt" }),
        )])
    };

    let strict = same().await;
    let view = turn(&strict, "max_repeated_rounds = 2").await?;
    let Ending::Failed(reason) = &view.settled[1].ending else {
        return Err(format!("it ended as {:?}", view.settled[1].ending).into());
    };
    assert!(reason.contains("making no progress"), "{reason}");
    let asked = strict.requests().len();

    // Zero turns the check off, so that only the other limit is left.
    let loose = same().await;
    let view = turn(&loose, "max_repeated_rounds = 0\nmax_tool_rounds = 9").await?;
    let Ending::Failed(reason) = &view.settled[1].ending else {
        return Err(format!("it ended as {:?}", view.settled[1].ending).into());
    };
    assert!(
        reason.contains("stopped after 9 rounds of tool calls"),
        "{reason}"
    );
    assert!(loose.requests().len() > asked);
    Ok(())
}

/// Work on files takes more rounds than the library gives a bare prompt.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_has_many_rounds_where_the_file_names_no_number() -> Outcome {
    let rounds = (0..12).map(|round| {
        let sum = json!({ "expression": format!("{round} + 1") });
        Round::tool_call(&format!("call_{round}"), "calculate", sum)
    });
    let rounds = rounds.chain([Round::text("It is counted.")]).collect();
    let model = MockServer::start(rounds).await;

    let view = turn(&model, "").await?;

    assert_eq!(&*view.settled[1].text, "It is counted.");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_that_takes_too_long_is_stopped_where_the_file_says() -> Outcome {
    let model = MockServer::start(vec![
        Round::tool_call("call_1", "bash", json!({ "command": "sleep 600" })),
        Round::text("It took too long."),
    ])
    .await;

    let view = turn(&model, "tool_timeout_secs = 1").await?;

    assert_eq!(&*view.settled[1].text, "It took too long.");
    let last = model.requests().pop().ok_or("nothing was sent")?;
    let told = format!("{:?}", tool_results(&last));
    assert!(told.contains("timed out after 1 second"), "{told}");
    Ok(())
}
