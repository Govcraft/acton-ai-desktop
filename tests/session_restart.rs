//! A session that ends is started again by its supervisor, and the new one
//! shows the conversation the engine still holds.
//!
//! The test stands where the window stands, as in `streamed_turn`: it sends
//! intents into the bridge and reads the conversation from the feed. It also
//! holds the supervisor's view of the session, to end one incarnation and to
//! know when the next one runs.

use std::time::Duration;

use acton_ai_desktop::bridge::Feed;
use acton_ai_desktop::chat::{ChatView, Ending, Intent, Role, Step};
use acton_ai_desktop::engine::{Engine, Model};
use acton_ai_desktop::scripted::{self, Pace};
use acton_reactive::prelude::*;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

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

/// Ends the running incarnation of the session and waits for the next one.
async fn restart(session: &mut SupervisedChild) -> anyhow::Result<()> {
    let previous = session.wait_running().await?;
    let next = session.status().generation().next();
    previous.stop().await?;
    tokio::time::timeout(PATIENCE, session.wait_generation(next)).await??;
    assert!(session.status().generation() >= next);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_session_shows_the_conversation_the_engine_holds() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;
    bridge.intents.send(Intent::Submit {
        text: "first".to_owned(),
    });
    let before = until(&mut bridge.feed, "the first turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    let answered = before.settled[1].text.clone();
    // A receipt belongs to the incarnation that ran the turn. Its absence
    // below is how the test knows the rows were rebuilt and not left over.
    assert!(before.settled[1].receipt.is_some());

    restart(&mut engine.session()).await?;

    let after = until(
        &mut bridge.feed,
        "the new session showed the history",
        |view| settled_turns(view, 1) && view.settled[1].receipt.is_none(),
    )
    .await;
    let [question, answer] = after.settled.as_ref() else {
        panic!("expected a question and an answer, got {after:?}");
    };
    assert_eq!(question.role, Role::User);
    assert_eq!(question.text.as_ref(), "first");
    assert_eq!(answer.role, Role::Assistant);
    assert_eq!(answer.text, answered);
    assert_eq!(answer.ending, Ending::Complete);
    assert_ne!(answer.id, before.settled[1].id);

    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_session_takes_the_next_question() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;
    bridge.intents.send(Intent::Submit {
        text: "first".to_owned(),
    });
    until(&mut bridge.feed, "the first turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    restart(&mut engine.session()).await?;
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
async fn a_session_restarted_mid_turn_shows_the_question_as_unanswered() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(SLOW)).await?;
    bridge.intents.send(Intent::Submit {
        text: "never answered".to_owned(),
    });
    // From here on the engine holds the question: it has sent it.
    until(&mut bridge.feed, "the model had the question", |view| {
        view.live
            .as_ref()
            .is_some_and(|live| live.step == Step::Thinking)
    })
    .await;

    // Stopping the session hangs up its turn. The engine keeps the question
    // and has no answer for it.
    restart(&mut engine.session()).await?;

    // Only a session that restored the conversation writes this ending. The
    // one that was stopped could at most have written `Stopped`.
    let view = until(
        &mut bridge.feed,
        "the new session showed the turn",
        |view| {
            view.settled
                .last()
                .is_some_and(|row| row.ending == Ending::Unanswered)
        },
    )
    .await;
    assert!(
        view.live.is_none(),
        "a restored session has no turn in flight"
    );
    let [question, answer] = view.settled.as_ref() else {
        panic!("expected the question and its missing answer, got {view:?}");
    };
    assert_eq!(question.text.as_ref(), "never answered");
    assert_eq!(answer.role, Role::Assistant);
    assert!(answer.text.is_empty());

    // The new session is ready: it takes the next question.
    bridge.intents.send(Intent::Submit {
        text: "asked again".to_owned(),
    });
    let view = until(&mut bridge.feed, "the next question was taken", |view| {
        view.live.is_some()
    })
    .await;
    assert_eq!(view.settled.len(), 3);
    assert_eq!(view.settled[2].text.as_ref(), "asked again");

    engine.shutdown().await
}
