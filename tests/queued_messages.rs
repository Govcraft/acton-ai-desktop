//! Messages the person sends while the model works, through the real
//! engine, the real actors and the real shell, with no window. The model is
//! a script.

use std::path::Path;
use std::time::Duration;

use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Ending, Intent, Role};
use acton_ai_desktop::engine::{self, Carried, Opened};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_testkit::{MockServer, Round};
use serde_json::Value;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// Waits until the chat looks the way `seen` says.
async fn shown(bridge: &mut Bridge, seen: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = bridge.feed.latest();
            if seen(&view) {
                return Ok(view);
            }
            if !bridge.feed.changed().await {
                return Err("the chat stopped first".into());
            }
        }
    })
    .await?
}

fn at_rest(rows: usize) -> impl Fn(&ChatView) -> bool {
    move |view| view.live.is_none() && view.running.is_none() && view.settled.len() == rows
}

fn send(bridge: &Bridge, text: &str) {
    bridge.intents.send(Intent::Submit {
        text: text.to_owned(),
    });
}

fn rows(view: &ChatView) -> Vec<(Role, &str)> {
    view.settled
        .iter()
        .map(|row| (row.role, &*row.text))
        .collect()
}

fn waiting(view: &ChatView) -> Vec<&str> {
    let waiting = view.queue.waiting().iter();
    waiting.map(|message| &*message.text).collect()
}

/// The last thing in the person's place in a request to the model.
fn asked(request: &Value) -> Option<&str> {
    request["messages"]
        .as_array()?
        .iter()
        .rfind(|message| message["role"] == "user")?["content"]
        .as_str()
}

/// Opens the engine on a model that is a script.
async fn open(model: &MockServer, home: &Path, carried: Option<Carried>) -> Fallible<Opened> {
    let named = |problem: Problem| format!("{problem:?}");
    let file = home.join("config.toml");
    let text = format!(
        "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n",
        model.provider_toml("local", "model-a"),
    );
    std::fs::write(&file, text)?;
    let setup = setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(named)?;
    Ok(engine::open_signed(
        Some(setup),
        &Remembered::default(),
        None,
        Ok(home.to_owned()),
        carried,
    )
    .await
    .map_err(named)?)
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_go_one_after_another_and_so_does_a_command() -> Outcome {
    let model = MockServer::start(vec![Round::text("One."), Round::text("Two.")]).await;
    let home = tempfile::tempdir()?;
    let Opened {
        engine, mut bridge, ..
    } = open(&model, home.path(), None).await?;

    send(&bridge, "first");
    send(&bridge, "!echo hello");
    send(&bridge, "second");
    let view = shown(&mut bridge, at_rest(5)).await?;

    assert_eq!(
        rows(&view),
        [
            (Role::User, "first"),
            (Role::Assistant, "One."),
            (Role::Command, "echo hello"),
            (Role::User, "second"),
            (Role::Assistant, "Two."),
        ]
    );
    assert!(view.queue.is_empty());
    // The question after the command has what the command printed before
    // it, as it would if the person had waited to send it.
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    let second = asked(&requests[1]).ok_or("nothing was asked")?;
    assert!(second.ends_with("second"), "{second}");
    assert!(second.contains("$ echo hello\nhello"), "{second}");

    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_answer_holds_the_rest_until_the_person_sends_the_next() -> Outcome {
    let model = MockServer::start(vec![
        Round::server_error(),
        Round::text("Two."),
        Round::text("Three."),
    ])
    .await;
    let home = tempfile::tempdir()?;
    let Opened {
        engine, mut bridge, ..
    } = open(&model, home.path(), None).await?;

    send(&bridge, "first");
    send(&bridge, "second");
    send(&bridge, "third");
    let view = shown(&mut bridge, |view| {
        at_rest(2)(view) && view.queue.waiting().len() == 2
    })
    .await?;
    assert!(matches!(view.settled[1].ending, Ending::Failed(_)));
    assert!(view.queue.is_held());
    assert_eq!(waiting(&view), ["second", "third"]);
    assert_eq!(model.requests().len(), 1);

    bridge.intents.send(Intent::SendNext);
    let view = shown(&mut bridge, at_rest(6)).await?;
    assert_eq!(&*view.settled[3].text, "Two.");
    assert_eq!(&*view.settled[5].text, "Three.");

    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_waits_goes_with_the_chat_to_another_engine() -> Outcome {
    let first = MockServer::start(vec![Round::text("From the first.")]).await;
    let second = MockServer::start(vec![
        Round::text("From the second."),
        Round::text("And again."),
    ])
    .await;
    let home = tempfile::tempdir()?;
    let Opened {
        engine, mut bridge, ..
    } = open(&first, home.path(), None).await?;

    send(&bridge, "one");
    send(&bridge, "two");
    send(&bridge, "not this one");
    bridge.intents.send(Intent::Pause);
    let view = shown(&mut bridge, |view| view.queue.is_paused()).await?;
    let unwanted = view.queue.waiting().last().ok_or("three were sent")?;
    bridge.intents.send(Intent::TakeBack {
        id: unwanted.id.clone(),
    });
    shown(&mut bridge, at_rest(2)).await?;
    // Sent when the answer was over and the other model was not there yet.
    send(&bridge, "three");
    bridge.intents.send(Intent::HandOver);
    let view = shown(&mut bridge, |view| view.queue.is_handed_over()).await?;
    assert_eq!(waiting(&view), ["two", "three"]);
    let taken = view.queue.taken().ok_or("one was taken back")?;
    assert_eq!(&*taken.text, "not this one");
    let carried = engine.carried();
    engine.shutdown().await?;

    let Opened {
        engine, mut bridge, ..
    } = open(&second, home.path(), Some(carried)).await?;
    let view = shown(&mut bridge, |_| true).await?;
    assert_eq!(waiting(&view), ["two", "three"]);
    assert_eq!(second.requests().len(), 0);

    bridge.intents.send(Intent::GoOn);
    let view = shown(&mut bridge, at_rest(6)).await?;
    assert_eq!(&*view.settled[1].text, "From the first.");
    assert_eq!(&*view.settled[2].text, "two");
    assert_eq!(&*view.settled[3].text, "From the second.");
    assert_eq!(&*view.settled[4].text, "three");
    assert_eq!(first.requests().len(), 1);

    engine.shutdown().await?;
    Ok(())
}
