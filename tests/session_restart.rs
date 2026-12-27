//! A front that ends is started again by its supervisor, and the new one
//! shows the conversation the engine's session still holds.
//!
//! The test stands where the window stands, as in `streamed_turn`: it sends
//! intents into the bridge and reads the conversation from the feed. It also
//! holds the supervisor's view of the front, to end one incarnation and to
//! know when the next one runs.

use std::time::Duration;

use acton_ai_desktop::bridge::Feed;
use acton_ai_desktop::chat::{ChatView, Ending, Intent, Step};
use acton_ai_desktop::engine::{Engine, Model};
use acton_ai_desktop::scripted::{self, Pace};
use acton_reactive::prelude::*;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// Waits until the published conversation satisfies `wanted`.
async fn until(feed: &mut Feed, what: &str, wanted: impl Fn(&ChatView) -> bool) -> ChatView {
    let waiting = async {
        loop {
            let view = feed.latest();
            if wanted(&view) {
                return view;
            }
            assert!(feed.changed().await, "the feed closed before {what}");
        }
    };
    tokio::time::timeout(PATIENCE, waiting)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting until {what}"))
}

fn settled_turns(view: &ChatView, turns: usize) -> bool {
    view.live.is_none() && view.settled.len() == turns * 2
}

/// Ends the running incarnation of the front and waits for the next one.
async fn restart(front: &mut SupervisedChild) -> anyhow::Result<()> {
    let previous = front.wait_running().await?;
    let next = front.status().generation().next();
    previous.stop().await?;
    tokio::time::timeout(PATIENCE, front.wait_generation(next)).await??;
    assert!(front.status().generation() >= next);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_front_shows_the_chat_the_engine_holds() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;
    bridge.intents.send(Intent::Submit {
        text: "first".to_owned(),
    });
    let before = until(&mut bridge.feed, "the first turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    assert!(before.settled[1].receipt.is_some());

    // The feed is the window's, and what a front publishes last stays on it.
    // So the test waits for a front to publish, not for the rows alone.
    let _ = bridge.feed.latest();
    restart(&mut engine.front()).await?;
    assert!(tokio::time::timeout(PATIENCE, bridge.feed.changed()).await?);

    // The chat is the engine's, so nothing of it was lost: not what the
    // turn took, and not the names of its rows.
    let after = until(&mut bridge.feed, "the new front showed the chat", |view| {
        settled_turns(view, 1)
    })
    .await;
    assert_eq!(after.settled, before.settled);

    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_front_takes_the_next_question() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;
    bridge.intents.send(Intent::Submit {
        text: "first".to_owned(),
    });
    until(&mut bridge.feed, "the first turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    restart(&mut engine.front()).await?;
    bridge.intents.send(Intent::Submit {
        text: "second".to_owned(),
    });

    let view = until(&mut bridge.feed, "the second turn ended", |view| {
        settled_turns(view, 2)
    })
    .await;
    assert_eq!(view.settled[2].text.as_ref(), "second");
    assert_eq!(view.settled[3].ending, Ending::Complete);
    // The scripted model answers by how many questions it was sent, so the
    // second reply proves the engine still held the first turn.
    assert_eq!(view.settled[3].text.as_ref(), scripted::reply_for(2));

    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_goes_on_while_its_front_is_restarted() -> anyhow::Result<()> {
    let pace = Pace {
        first: Duration::from_millis(300),
        between: Duration::ZERO,
    };
    let (engine, mut bridge) = Engine::launch(Model::Scripted(pace)).await?;
    bridge.intents.send(Intent::Submit {
        text: "first".to_owned(),
    });
    until(&mut bridge.feed, "the model had the question", |view| {
        view.live
            .as_ref()
            .is_some_and(|live| live.step == Step::Thinking)
    })
    .await;

    // The turn is the engine's. A front that dies takes nothing with it.
    restart(&mut engine.front()).await?;
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    assert_eq!(view.settled[0].text.as_ref(), "first");
    assert_eq!(view.settled[1].ending, Ending::Complete);
    assert_eq!(view.settled[1].text.as_ref(), scripted::reply_for(1));
    assert!(view.settled[1].receipt.is_some());

    engine.shutdown().await
}
