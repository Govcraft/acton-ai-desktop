//! One turn through the real engine and the real actors, with no window.
//!
//! The test stands where the window stands: it sends intents into the bridge
//! and reads the conversation from the feed. Only the model is scripted.

use std::time::Duration;

use acton_ai_desktop::bridge::Feed;
use acton_ai_desktop::chat::{ChatView, Ending, Intent, Role, Step};
use acton_ai_desktop::engine::{Engine, Model};
use acton_ai_desktop::scripted::{self, Pace};

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// A model that takes a long time before its first word.
const SLOW: Pace = Pace {
    first: Duration::from_secs(600),
    between: Duration::ZERO,
};

/// Waits until the published conversation satisfies `wanted`.
async fn until(feed: &mut Feed, what: &str, wanted: impl Fn(&ChatView) -> bool) -> ChatView {
    let waiting = async {
        loop {
            let view = feed.latest();
            if wanted(&view) {
                return view;
            }
            assert!(feed.changed().await, "the session stopped before {what}");
        }
    };
    tokio::time::timeout(PATIENCE, waiting)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting until {what}"))
}

fn settled_turns(view: &ChatView, turns: usize) -> bool {
    view.live.is_none() && view.settled.len() == turns * 2
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_answered_piece_by_piece_and_gets_a_receipt() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;

    bridge.intents.send(Intent::Submit {
        text: "  what is this?  ".to_owned(),
    });
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    let [question, answer] = view.settled.as_ref() else {
        panic!("expected a question and an answer, got {view:?}");
    };
    assert_eq!(question.role, Role::User);
    assert_eq!(question.text.as_ref(), "what is this?");
    assert_eq!(answer.role, Role::Assistant);
    assert_eq!(answer.ending, Ending::Complete);
    assert_eq!(answer.text.as_ref(), scripted::reply_for(1));
    let receipt = answer
        .receipt
        .as_ref()
        .expect("a finished answer has a receipt");
    assert!(receipt.input_tokens > 0);
    assert_eq!(
        receipt.output_tokens,
        scripted::pieces(scripted::reply_for(1)).len() as u64
    );
    assert!(!receipt.turn.is_empty());

    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_conversation_carries_over_to_the_next_turn() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;

    bridge.intents.send(Intent::Submit {
        text: "one".to_owned(),
    });
    until(&mut bridge.feed, "the first turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    bridge.intents.send(Intent::Submit {
        text: "two".to_owned(),
    });
    let view = until(&mut bridge.feed, "the second turn ended", |view| {
        settled_turns(view, 2)
    })
    .await;

    // The scripted model answers by how many questions it was sent, so the
    // second reply proves the engine sent the first question along.
    assert_eq!(view.settled[3].text.as_ref(), scripted::reply_for(2));
    assert_ne!(view.settled[1].id, view.settled[3].id);

    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_can_be_stopped_while_the_model_is_silent() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(SLOW)).await?;

    bridge.intents.send(Intent::Submit {
        text: "one".to_owned(),
    });
    until(&mut bridge.feed, "the model had the question", |view| {
        view.live
            .as_ref()
            .is_some_and(|live| live.step == Step::Thinking)
    })
    .await;
    bridge.intents.send(Intent::Stop);
    let view = until(&mut bridge.feed, "the turn stopped", |view| {
        settled_turns(view, 1)
    })
    .await;

    assert_eq!(view.settled[1].ending, Ending::Stopped);
    assert!(view.settled[1].text.is_empty());
    assert!(view.settled[1].receipt.is_none());

    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_question_waits_and_goes_when_the_turn_is_stopped() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(SLOW)).await?;

    bridge.intents.send(Intent::Submit {
        text: "one".to_owned(),
    });
    bridge.intents.send(Intent::Submit {
        text: "two".to_owned(),
    });
    // The person stops the turn they see run.
    until(&mut bridge.feed, "the second question waited", |view| {
        view.live.is_some() && !view.queue.is_empty()
    })
    .await;
    bridge.intents.send(Intent::Stop);
    let view = until(&mut bridge.feed, "the second turn started", |view| {
        view.live.is_some() && view.settled.len() == 3
    })
    .await;

    assert_eq!(view.settled[0].text.as_ref(), "one");
    assert_eq!(view.settled[1].ending, Ending::Stopped);
    assert_eq!(view.settled[2].text.as_ref(), "two");
    assert!(view.queue.is_empty());

    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_with_a_turn_in_flight_does_not_wait_for_the_model() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(SLOW)).await?;

    bridge.intents.send(Intent::Submit {
        text: "one".to_owned(),
    });
    until(&mut bridge.feed, "the turn started", |view| {
        view.live.is_some()
    })
    .await;
    tokio::time::timeout(PATIENCE, engine.shutdown())
        .await
        .expect("the engine stopped while the model was still silent")
}
