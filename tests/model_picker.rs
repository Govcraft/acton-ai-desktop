//! Changing what answers a chat, and how much it reasons, through the real
//! engine and the real actors, with no window.
//!
//! The test stands where the window stands: it sends intents into the
//! bridge and reads the conversation from the feed. The models are servers
//! of the test's own on this machine, which record every request they get.
//! What a request carried is the witness in every case.

use std::path::Path;
use std::time::Duration;

use acton_ai::llm::ReasoningEffort;
use acton_ai_desktop::account::{Choice, Remembered};
use acton_ai_desktop::bridge::{Bridge, Feed};
use acton_ai_desktop::chat::{ChatView, Ending, Intent};
use acton_ai_desktop::engine::{self, Opened};
use acton_ai_desktop::models::Place;
use acton_ai_desktop::moving::{LessRoom, Moves, Own, moving};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::trust::NoFolder;
use acton_ai_testkit::{MockServer, Round};
use serde_json::Value;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// Waits until the conversation looks the way `seen` says.
async fn said(
    feed: &mut Feed,
    what: &str,
    seen: impl Fn(&ChatView) -> bool,
) -> Result<ChatView, Box<dyn std::error::Error>> {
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

/// Waits for the answer to the chat's `turns`th question.
async fn answered(feed: &mut Feed, turns: usize) -> Result<ChatView, Box<dyn std::error::Error>> {
    said(feed, "the answer", |view| {
        view.live.is_none() && view.settled.len() == turns * 2
    })
    .await
}

/// Two models on this machine, `a` and `b`, and `a` is the setup's.
struct Two {
    a: MockServer,
    b: MockServer,
    folder: tempfile::TempDir,
}

impl Two {
    async fn start() -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self {
            a: MockServer::start_looping(vec![Round::text("From A.")]).await,
            b: MockServer::start_looping(vec![Round::text("From B.")]).await,
            folder: tempfile::tempdir()?,
        })
    }

    /// The app's own setup file, naming both, as the app reads it.
    fn setup(&self) -> Result<setup::Setup, Box<dyn std::error::Error>> {
        let text = format!(
            "default_provider = \"a\"\n\n{}\n{}",
            self.a.provider_toml("a", "model-a"),
            self.b.provider_toml("b", "model-b")
        );
        setup_file(self.folder.path(), &text)
    }

    /// The engine on that setup, answering with what was `picked`.
    async fn open(&self, picked: &Remembered) -> Result<Opened, Box<dyn std::error::Error>> {
        engine::open_signed(Some(self.setup()?), picked, None, Err(NoFolder::Home), None)
            .await
            .map_err(|problem| format!("{problem:?}").into())
    }
}

fn setup_file(folder: &Path, text: &str) -> Result<setup::Setup, Box<dyn std::error::Error>> {
    let file = folder.join("own.toml");
    std::fs::write(&file, text)?;
    setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(|problem| format!("{problem:?}").into())
}

fn ask(intents: &acton_ai_desktop::bridge::Intents, text: &str) {
    intents.send(Intent::Submit {
        text: text.to_owned(),
    });
}

/// What a request's messages said, in order, without the system prompt.
fn spoken(request: &Value) -> Vec<String> {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] != "system")
        .filter_map(|message| message["content"].as_str().map(str::to_owned))
        .collect()
}

fn provider(name: &str) -> Choice {
    Choice::Provider {
        name: name.to_owned(),
        further: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_picked_mid_chat_gets_the_whole_chat_with_the_next_message() -> Outcome {
    let two = Two::start().await?;
    let opened = two.open(&Remembered::default()).await?;

    // Both models are ready in the one engine, and both are on this
    // machine as far as the window is told.
    let names: Vec<&str> = opened
        .running
        .providers
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(names, ["a", "b"]);
    assert!(
        opened
            .running
            .offers
            .iter()
            .all(|offer| offer.place == Place::Here)
    );

    let Bridge { intents, mut feed } = opened.bridge;
    let view = feed.latest();
    assert_eq!(&*view.answers.provider, "a");
    assert_eq!(&*view.answers.model, "model-a");

    ask(&intents, "first");
    let view = answered(&mut feed, 1).await?;
    assert_eq!(&*view.settled[1].text, "From A.");

    // The pick and the next question are sent one after the other, with
    // nothing awaited in between, as a window would.
    intents.send(Intent::AnswerWith {
        provider: "b".to_owned(),
        agreed: None,
    });
    ask(&intents, "second");
    let view = answered(&mut feed, 2).await?;

    assert_eq!(&*view.settled[3].text, "From B.");
    assert_eq!(&*view.answers.provider, "b");
    assert_eq!(&*view.answers.model, "model-b");
    // The chat was kept, and all of it went to the new model.
    assert_eq!(view.settled.len(), 4);
    let requests = two.b.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["model"], "model-b");
    assert_eq!(spoken(&requests[0]), ["first", "From A.", "second"]);
    // The first model was asked once, and not again.
    assert_eq!(two.a.request_count(), 1);

    opened.engine.shutdown().await?;
    Ok(())
}

/// A provider of the setup can have more models than its main one. Each is
/// offered after it, answers when it is picked, and is remembered.
#[tokio::test(flavor = "multi_thread")]
async fn a_further_model_of_a_provider_is_picked_like_any_other() -> Outcome {
    let two = Two::start().await?;
    let text = format!(
        "default_provider = \"a\"\n\n{}\n[providers.a.models.\"model/big\"]\n\n{}",
        two.a.provider_toml("a", "model-a"),
        two.b.provider_toml("b", "model-b")
    );
    let open = async |picked: Remembered| {
        let setup = setup_file(two.folder.path(), &text)?;
        engine::open_signed(Some(setup), &picked, None, Err(NoFolder::Home), None)
            .await
            .map_err(|problem| Box::<dyn std::error::Error>::from(format!("{problem:?}")))
    };

    let opened = open(Remembered::default()).await?;
    let offered: Vec<(&str, &str, Option<&str>)> = opened
        .running
        .offers
        .iter()
        .map(|offer| {
            (
                offer.provider.as_str(),
                offer.model.as_str(),
                offer.service.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        offered,
        [
            ("a", "model-a", None),
            ("a/model/big", "model/big", Some("a")),
            ("b", "model-b", None)
        ]
    );
    assert_eq!(opened.running.offers[1].place, Place::Here);

    let Bridge { intents, mut feed } = opened.bridge;
    intents.send(Intent::AnswerWith {
        provider: "a/model/big".to_owned(),
        agreed: None,
    });
    ask(&intents, "first");
    let view = answered(&mut feed, 1).await?;
    assert_eq!(&*view.answers.provider, "a/model/big");
    assert_eq!(&*view.answers.model, "model/big");
    assert_eq!(two.a.requests()[0]["model"], "model/big");
    opened.engine.shutdown().await?;

    // The next run starts on what was picked.
    let opened = open(Remembered {
        choice: provider("a/model/big"),
        effort: None,
    })
    .await?;
    assert_eq!(opened.using.model, "model/big");
    let Bridge { intents, mut feed } = opened.bridge;
    ask(&intents, "again");
    answered(&mut feed, 1).await?;
    assert_eq!(two.a.requests()[1]["model"], "model/big");
    opened.engine.shutdown().await?;
    Ok(())
}

/// Only a message that is sent before the engine refuses the model waits. One
/// that comes later is sent by somebody who sees which model answers, and
/// goes to that one. On a busy machine the refusal can be the faster of the
/// two, so this tries until a message was in time.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_for_a_model_the_engine_does_not_have_waits_for_the_person() -> Outcome {
    const TRIES: usize = 50;
    let two = Two::start().await?;
    let opened = two.open(&Remembered::default()).await?;
    let Bridge { intents, mut feed } = opened.bridge;

    let mut late = 0;
    loop {
        intents.send(Intent::AnswerWith {
            provider: "nobody".to_owned(),
            agreed: None,
        });
        ask(&intents, "first");
        let view = said(&mut feed, "what became of the message", |view| {
            let waits = view.queue.is_held() && !view.queue.is_empty();
            waits || (view.live.is_none() && view.settled.len() == (late + 1) * 2)
        })
        .await?;
        if !view.queue.is_empty() {
            break;
        }
        late += 1;
        assert!(late < TRIES, "no message waited");
    }
    assert_eq!(two.a.request_count(), late);

    // It goes to the model that answers once they send it all the same.
    intents.send(Intent::SendNext);
    let view = answered(&mut feed, late + 1).await?;

    // Nothing is shown as answering that cannot answer.
    assert_eq!(&*view.answers.provider, "a");
    assert_eq!(&*view.settled[late * 2 + 1].text, "From A.");
    assert_eq!(two.b.request_count(), 0);

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_effort_goes_out_with_the_next_message_and_can_be_taken_back() -> Outcome {
    let two = Two::start().await?;
    // The app remembered an effort from its last run.
    let opened = two
        .open(&Remembered {
            choice: Choice::Setup,
            effort: Some(ReasoningEffort::Low),
        })
        .await?;
    let Bridge { intents, mut feed } = opened.bridge;
    assert_eq!(feed.latest().answers.effort, Some(ReasoningEffort::Low));

    ask(&intents, "first");
    answered(&mut feed, 1).await?;

    intents.send(Intent::Reason {
        effort: Some(ReasoningEffort::High),
    });
    ask(&intents, "second");
    let view = answered(&mut feed, 2).await?;
    assert_eq!(view.answers.effort, Some(ReasoningEffort::High));

    // The effort stays with the chat when another model takes over.
    intents.send(Intent::AnswerWith {
        provider: "b".to_owned(),
        agreed: None,
    });
    ask(&intents, "third");
    answered(&mut feed, 3).await?;

    // Back to the model's own: nothing is sent.
    intents.send(Intent::Reason { effort: None });
    ask(&intents, "fourth");
    let view = answered(&mut feed, 4).await?;
    assert_eq!(view.answers.effort, None);

    let a = two.a.requests();
    assert_eq!(a[0]["reasoning_effort"], "low");
    assert_eq!(a[1]["reasoning_effort"], "high");
    let b = two.b.requests();
    assert_eq!(b[0]["reasoning_effort"], "high");
    assert_eq!(b[1].get("reasoning_effort"), None);

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_effort_picked_the_setup_files_own_is_what_is_sent() -> Outcome {
    let server = MockServer::start_looping(vec![Round::text("Hello.")]).await;
    let folder = tempfile::tempdir()?;
    let text = format!(
        "{}reasoning_effort = \"medium\"\n",
        server.provider_toml("a", "model-a")
    );
    let opened = engine::open(setup_file(folder.path(), &text)?, Err(NoFolder::Home))
        .await
        .map_err(|problem| format!("{problem:?}"))?;
    let Bridge { intents, mut feed } = opened.bridge;

    ask(&intents, "first");
    answered(&mut feed, 1).await?;
    // What the person picks in the window wins over the file.
    intents.send(Intent::Reason {
        effort: Some(ReasoningEffort::Minimal),
    });
    ask(&intents, "second");
    answered(&mut feed, 2).await?;

    let requests = server.requests();
    assert_eq!(requests[0]["reasoning_effort"], "medium");
    assert_eq!(requests[1]["reasoning_effort"], "minimal");

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_provider_that_was_picked_answers_the_next_start() -> Outcome {
    let two = Two::start().await?;

    let opened = two.open(&provider("b").into()).await?;
    let Bridge { intents, mut feed } = opened.bridge;
    assert_eq!(&*feed.latest().answers.provider, "b");
    ask(&intents, "first");
    let view = answered(&mut feed, 1).await?;
    assert_eq!(&*view.settled[1].text, "From B.");
    opened.engine.shutdown().await?;

    // A provider the setup no longer has is no pick: the setup's answers.
    let opened = two.open(&provider("gone").into()).await?;
    let Bridge { mut feed, .. } = opened.bridge;
    assert_eq!(&*feed.latest().answers.provider, "a");
    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_goes_on_behind_a_new_engine_as_it_was_drawn() -> Outcome {
    let two = Two::start().await?;
    let first = two.open(&Remembered::default()).await?;
    let Bridge { intents, mut feed } = first.bridge;
    ask(&intents, "first");
    let before = answered(&mut feed, 1).await?;
    assert!(before.settled[1].receipt.is_some());

    // The engine that runs is stopped for one that has what was picked,
    // and the chat is handed over between turns.
    let carried = first.engine.carried();
    assert!(!carried.is_empty());
    first.engine.shutdown().await?;
    let second = engine::open_signed(
        Some(two.setup()?),
        &provider("b").into(),
        None,
        Err(NoFolder::Home),
        Some(carried.for_another_model()),
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;

    let Bridge { intents, mut feed } = second.bridge;
    let view = said(&mut feed, "the chat that came over", |view| {
        view.settled.len() == 2
    })
    .await?;
    // The rows are the ones that were on screen, receipt and all.
    assert_eq!(view.settled, before.settled);
    assert_eq!(&*view.answers.provider, "b");

    ask(&intents, "second");
    let view = answered(&mut feed, 2).await?;
    assert_eq!(&*view.settled[3].text, "From B.");
    // The engine's side of the chat came over too.
    assert_eq!(spoken(&two.b.requests()[0]), ["first", "From A.", "second"]);

    second.engine.shutdown().await?;
    Ok(())
}

/// What the engine says of its own providers decides what the person is
/// asked, and what they agree to give up is what lets the chat go there.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_goes_to_a_smaller_model_once_it_gives_up_what_that_one_refuses() -> Outcome {
    let two = Two::start().await?;
    let small = "[providers.b]\ntype = \"anthropic\"\nmodel = \"claude-sonnet-4-5\"\n\
                 api_key = \"none\"\nbase_url = \"http://127.0.0.1:9\"\n\
                 context_window_tokens = 8192\n";
    let text = format!(
        "default_provider = \"a\"\n\n{}context_window_tokens = 32768\n\n{small}",
        two.a.provider_toml("a", "model-a"),
    );
    let setup = setup_file(two.folder.path(), &text)?;
    let opened = engine::open_signed(
        Some(setup),
        &Remembered::default(),
        None,
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    let Bridge { intents, mut feed } = opened.bridge;
    let next = opened
        .running
        .offers
        .iter()
        .find(|offer| offer.provider == "b")
        .ok_or("the setup has it")?;

    let effort = Some(ReasoningEffort::Minimal);
    intents.send(Intent::Reason { effort });
    ask(&intents, "first");
    let view = answered(&mut feed, 1).await?;
    let own = Own {
        effort: view.answers.effort,
        temperature: None,
    };
    let chat = |room, own| Moves {
        at: Some(&Place::Here),
        answering: Some("a"),
        has_turns: true,
        room,
        own,
    };
    let less = |too_long| {
        Some(LessRoom {
            from: 32_768,
            to: 8_192,
            too_long,
        })
    };
    let means = moving(&chat(view.room, own), next, &opened.running);
    // The one short turn fits, and is measured. The effort does not.
    assert!(view.room.is_some());
    assert_eq!(means.less_room, None);
    assert_eq!(means.refused, own);
    assert!(means.asks() && !means.elsewhere);
    let unknown = moving(&chat(None, Own::default()), next, &opened.running);
    assert_eq!(unknown.less_room, less(false));
    assert!(!unknown.asks());
    let long = view.room.map(|mut room| {
        room.used = 9_000;
        room
    });
    let too_long = moving(&chat(long, Own::default()), next, &opened.running);
    assert_eq!(too_long.less_room, less(true));

    // With its effort the chat stays where it is, and says so.
    let there = || Intent::AnswerWith {
        provider: "b".to_owned(),
        agreed: None,
    };
    intents.send(there());
    let view = said(&mut feed, "the refusal", |view| view.not_taken.is_some()).await?;
    assert_eq!(&*view.answers.provider, "a");
    // Without it the chat goes.
    intents.send(Intent::Reason { effort: None });
    intents.send(there());
    let moved = |view: &ChatView| &*view.answers.provider == "b";
    let view = said(&mut feed, "the other model", moved).await?;
    assert_eq!(view.answers.effort, None);

    opened.engine.shutdown().await?;
    Ok(())
}

/// An answer that the token limit ended is an answer, and is marked. A call
/// that was cut off never runs, and the turn says why it failed.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_token_limit_cut_off_is_not_taken_for_whole() -> Outcome {
    let cut = |id| Round::cut_off_tool_call(id, "read_file", "{\"path\": \"no");
    let server = MockServer::start_looping(vec![
        Round::text("All of it."),
        Round::text("Half of").with_finish_reason("length"),
        // The model is asked for a shorter call before the turn fails.
        cut("call-1"),
        cut("call-2"),
        cut("call-3"),
    ])
    .await;
    let folder = tempfile::tempdir()?;
    let text = server.provider_toml("a", "model-a");
    let opened = engine::open(setup_file(folder.path(), &text)?, Err(NoFolder::Home))
        .await
        .map_err(|problem| format!("{problem:?}"))?;
    let Bridge { intents, mut feed } = opened.bridge;

    ask(&intents, "first");
    ask(&intents, "second");
    let view = answered(&mut feed, 2).await?;
    assert!(!view.settled[1].truncated);
    let cut = &view.settled[3];
    assert_eq!(&*cut.text, "Half of");
    assert_eq!(cut.ending, Ending::Complete);
    assert!(cut.truncated && cut.receipt.is_some(), "{cut:?}");

    ask(&intents, "third");
    let view = answered(&mut feed, 3).await?;
    let failed = &view.settled[5];
    assert!(
        matches!(&failed.ending, Ending::Failed(why) if why.contains("max_tokens")),
        "{failed:?}"
    );

    opened.engine.shutdown().await?;
    Ok(())
}
