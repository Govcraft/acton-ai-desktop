//! Checking the answers of a saved chat and keeping them as cases, through
//! the real engine, the real library and the real files, with no window.

use std::path::Path;
use std::time::Duration;

use acton_ai::case::{CasesErrorKind, EarlierCalls, Expect, Observed};
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Checking, Intent, Keeping, Proposing, Which};
use acton_ai_desktop::checks::draft::{Kind, Line};
use acton_ai_desktop::checks::{Not, Turn};
use acton_ai_desktop::engine::{Carried, Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::library::{self, OpenChat, Place};
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::setup;
use acton_ai_desktop::trust::{Changes, Sandbox};
use acton_ai_testkit::{MockServer, Round};
use serde_json::{Value, json};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// A chat on a model whose setup says this about the command's chats. Its
/// tools work in `project`.
fn chat_on(
    model: &MockServer,
    about_chats: &str,
    chat: Option<&OpenChat>,
    project: &Path,
) -> Fallible<Launch> {
    let text = format!(
        "default_provider = \"local\"\n\n{}\n[cli]\n{about_chats}\n",
        model.provider_toml("local", "model-a"),
    );
    let config = acton_ai::config::from_str(&text)?;
    let tools = ToolSetup::In {
        folder: project.canonicalize()?,
        changes: Changes::Ask,
        sandbox: Sandbox::Off,
    };
    let model = Model::Configured(Box::new(setup::chat_only(config)));
    Ok(Launch {
        carried: Some(Carried {
            saved: chat.cloned(),
            ..Carried::default()
        }),
        ..Launch::new(model, tools)
    })
}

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

/// Asks, and waits until `turns` turns have ended.
async fn ask(bridge: &mut Bridge, text: &str, turns: usize) -> Fallible<ChatView> {
    bridge.intents.send(Intent::Submit {
        text: text.to_owned(),
    });
    until(bridge, |view| {
        view.live.is_none() && view.settled.len() == turns * 2
    })
    .await
}

/// What the page has once `wanted` is so.
async fn checking(bridge: &mut Bridge, wanted: impl Fn(&Checking) -> bool) -> Fallible<Checking> {
    let view = until(bridge, |view| view.check.as_ref().is_some_and(&wanted)).await?;
    view.check.ok_or_else(|| "it was there".into())
}

/// Opens the page with `which`, and gives the turn it shows.
async fn open(bridge: &mut Bridge, which: Which) -> Fallible<std::sync::Arc<Turn>> {
    bridge.intents.send(Intent::Check {
        which: which.clone(),
    });
    let page = checking(bridge, |page| {
        page.reading.is_none()
            && page.turn.as_ref().is_some_and(|turn| match &which {
                Which::Last => turn.later.is_none(),
                Which::Turn(id) => turn.id == *id,
            })
    })
    .await?;
    page.turn.ok_or_else(|| "it was there".into())
}

fn contains(text: &str) -> Fallible<Expect> {
    let read = Line::new(Kind::Contains, text).read();
    read.map_err(|why| format!("{why:?}"))?
        .ok_or_else(|| "the line is not blank".into())
}

fn keep(bridge: &Bridge, turn: &Turn, expect: &Expect, earlier: Option<EarlierCalls>) {
    bridge.intents.send(Intent::KeepCheck {
        turn: turn.id.clone(),
        expect: Box::new(expect.clone()),
        earlier,
    });
}

/// The cases in the file, a line for each.
fn cases_in(project: &Path) -> Fallible<Vec<Value>> {
    std::fs::read_to_string(project.join("cases.jsonl"))?
        .lines()
        .map(|line| Ok(serde_json::from_str(line)?))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_is_kept_with_what_the_person_wrote() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Three."), Round::text("Four.")]).await;
    let launch = chat_on(&server, "", Some(&chat), project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;

    // Before anything was asked there is a page, and nothing on it.
    bridge.intents.send(Intent::Check { which: Which::Last });
    let page = checking(&mut bridge, |page| page.not_there.is_some()).await?;
    assert_eq!(page.not_there, Some(None));

    ask(&mut bridge, "How many?", 1).await?;
    ask(&mut bridge, "And now?", 2).await?;
    let last = open(&mut bridge, Which::Last).await?;
    assert_eq!(last.message.as_deref(), Some("And now?"));
    assert_eq!(Observed::of(&last.record).answer, "Four.");
    assert_eq!(last.checks, None);
    let earlier = last.earlier.clone().ok_or("there is one before it")?;
    let first = open(&mut bridge, Which::Turn(earlier)).await?;
    assert_eq!(first.message.as_deref(), Some("How many?"));
    assert_eq!(first.later.as_ref(), Some(&last.id));

    let three = contains("Three")?;
    // Another turn than the one that is shown is not kept.
    keep(&bridge, &last, &three, None);
    keep(&bridge, &first, &three, None);
    let page = checking(&mut bridge, |page| {
        matches!(page.keeping, Keeping::Done { .. })
    })
    .await?;
    let Keeping::Done { with, kept } = page.keeping else {
        return Err("it was done".into());
    };
    assert_eq!(with, three);
    assert_eq!((&kept.turn, kept.case.cases), (&first.id, 1));
    assert_eq!(
        kept.dataset,
        project.path().canonicalize()?.join("cases.jsonl")
    );
    let cases = cases_in(project.path())?;
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0]["id"], json!(kept.case.id));
    assert_eq!(cases[0]["input"], json!("How many?"));
    assert_eq!(cases[0]["expect"], serde_json::to_value(&three)?);

    // The page of the turn has the checks when the person comes back.
    let page = open(&mut bridge, Which::Last).await?;
    assert_eq!(page.checks, None);
    let again = open(&mut bridge, Which::Turn(first.id.clone())).await?;
    assert_eq!(again.checks, Some(three));

    // Nobody was asked for a check.
    assert_eq!(server.request_count(), 2);
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_proposes_checks_only_when_the_person_asks() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let proposal = json!({ "id": "how many", "expect": { "contains": "Three" } }).to_string();
    let server = MockServer::start(vec![
        Round::text("Three."),
        Round::text("I would rather not."),
        Round::text(&proposal).with_usage(40, 9),
    ])
    .await;
    let launch = chat_on(&server, "", Some(&chat), project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    let turn = open(&mut bridge, Which::Last).await?;
    assert_eq!(server.request_count(), 1);

    // An answer that is no check is said, and the person can ask again.
    bridge.intents.send(Intent::ProposeCheck);
    let page = checking(&mut bridge, |page| {
        matches!(page.proposing, Proposing::None(_))
    })
    .await?;
    let Proposing::None(Not::Because(CasesErrorKind::NoCheck(_))) = page.proposing else {
        return Err(format!("{:?}", page.proposing).into());
    };

    bridge.intents.send(Intent::ProposeCheck);
    let page = checking(&mut bridge, |page| {
        matches!(page.proposing, Proposing::Came(_))
    })
    .await?;
    let Proposing::Came(came) = page.proposing else {
        return Err("it came".into());
    };
    assert_eq!(came.expect, contains("Three")?);
    assert_eq!((came.usage.input_tokens, came.usage.output_tokens), (40, 9));
    assert_eq!(came.failures, Vec::new());
    // Nothing is kept until the person says so.
    assert!(!project.path().join("cases.jsonl").exists());

    // What they keep is theirs, under the name the model gave it.
    let own = contains("hree")?;
    keep(&bridge, &turn, &own, None);
    checking(&mut bridge, |page| {
        matches!(page.keeping, Keeping::Done { .. })
    })
    .await?;
    let cases = cases_in(project.path())?;
    assert_eq!(cases[0]["id"], json!("how-many"));
    assert_eq!(cases[0]["expect"], serde_json::to_value(&own)?);
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_has_to_wait_for_a_model_that_thinks_of_checks() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Three."), Round::text("Four.")]).await;
    let launch = chat_on(&server, "", Some(&chat), project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    ask(&mut bridge, "And now?", 2).await?;
    let carried = engine.carried();
    engine.shutdown().await?;

    // The chat goes on with a model that takes its time.
    let slow = Pace {
        first: Duration::from_secs(600),
        between: Duration::ZERO,
    };
    let launch = Launch {
        carried: Some(Carried {
            saved: Some(chat.clone()),
            ..carried
        }),
        ..Launch::from(Model::Scripted(slow))
    };
    let (engine, mut bridge) = Engine::launch(launch).await?;
    let last = open(&mut bridge, Which::Last).await?;
    let is_asked = |page: &Checking| page.proposing == Proposing::Asked;
    bridge.intents.send(Intent::ProposeCheck);
    checking(&mut bridge, is_asked).await?;
    bridge.intents.send(Intent::SkipCheck);
    checking(&mut bridge, |page| page.proposing == Proposing::No).await?;

    // Going to another turn asks no longer either.
    bridge.intents.send(Intent::ProposeCheck);
    checking(&mut bridge, is_asked).await?;
    let earlier = last.earlier.clone().ok_or("there is one before it")?;
    open(&mut bridge, Which::Turn(earlier)).await?;
    checking(&mut bridge, |page| page.proposing == Proposing::No).await?;

    // And one that is still asked does not keep the app open.
    bridge.intents.send(Intent::ProposeCheck);
    checking(&mut bridge, is_asked).await?;
    tokio::time::timeout(PATIENCE, engine.shutdown()).await??;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_person_says_what_of_the_earlier_tool_work_goes_along() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    std::fs::write(project.path().join("notes.txt"), "the word is heron\n")?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let notes = project.path().canonicalize()?.join("notes.txt");
    let server = MockServer::start(vec![
        Round::tool_call("call_1", "read_file", json!({ "path": notes })),
        Round::text("I read it."),
        Round::text("It is a heron."),
    ])
    .await;
    let launch = chat_on(&server, "", Some(&chat), project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "Read the notes", 1).await?;
    ask(&mut bridge, "What is the word?", 2).await?;

    let turn = open(&mut bridge, Which::Last).await?;
    let along = turn.takes_along.as_ref().map_err(ToString::to_string)?;
    assert_eq!(along.calls.len(), 1);
    assert_eq!(along.calls[0].tool, "read_file");
    assert!(along.bytes() > 0);

    // A front end that does not say what is to go along keeps nothing.
    let heron = contains("heron")?;
    keep(&bridge, &turn, &heron, None);
    let page = checking(&mut bridge, |page| {
        matches!(page.keeping, Keeping::Failed(_))
    })
    .await?;
    let Keeping::Failed(Not::Because(CasesErrorKind::CarriesCalls(asks))) = &page.keeping else {
        return Err(format!("{:?}", page.keeping).into());
    };
    assert_eq!(asks.carries, along.calls);
    assert!(!project.path().join("cases.jsonl").exists());

    let is_kept = |cases: usize| move |page: &Checking| matches!(&page.keeping, Keeping::Done { kept, .. } if kept.case.cases == cases);
    keep(&bridge, &turn, &heron, Some(EarlierCalls::WithoutResults));
    checking(&mut bridge, is_kept(1)).await?;
    keep(&bridge, &turn, &heron, Some(EarlierCalls::Keep));
    let page = checking(&mut bridge, is_kept(2)).await?;
    let Keeping::Done { kept, .. } = page.keeping else {
        return Err("it was done".into());
    };
    assert_eq!(kept.made.earlier_calls, 1);

    let holds_the_note = |case: &Value| case["history"].to_string().contains("the word is heron");
    let cases = cases_in(project.path())?;
    assert_eq!(
        cases.iter().map(holds_the_note).collect::<Vec<_>>(),
        [false, true]
    );
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_can_have_no_model_asked_and_no_answers_checked() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);

    // The checks a person writes need no model.
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Three.")]).await;
    let launch = chat_on(&server, "suggestions = false", Some(&chat), project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    let turn = open(&mut bridge, Which::Last).await?;
    bridge.intents.send(Intent::ProposeCheck);
    keep(&bridge, &turn, &contains("Three")?, None);
    let page = checking(&mut bridge, |page| {
        matches!(page.keeping, Keeping::Done { .. })
    })
    .await?;
    assert!(!page.asks_a_model);
    assert_eq!(page.proposing, Proposing::No);
    assert_eq!(server.request_count(), 1);
    engine.shutdown().await?;

    // Without records there is nothing to make a case of, and neither is
    // there for a chat that is saved nowhere.
    let another = library.shelf.new_chat(None);
    for (about, chat) in [("record_chat = false", Some(&another)), ("", None)] {
        let server = MockServer::start(vec![Round::text("Three.")]).await;
        let launch = chat_on(&server, about, chat, project.path())?;
        let (engine, mut bridge) = Engine::launch(launch).await?;
        let view = ask(&mut bridge, "How many?", 1).await?;
        assert_eq!(view.check, None);
        engine.shutdown().await?;
    }
    drop((chat, another));
    closing.close().await;
    Ok(())
}
