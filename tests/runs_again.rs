//! Running a turn of a saved chat again, through the real engine, the real
//! library and the real files, with no window.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::again::follow::{Batch, NotPlanned, Planning, Stage, fits};
use acton_ai::again::{
    AgainErrorKind, Difference, NeedsYes, RunEnding, RunPlan, RunSet, RunsFinished,
};
use acton_ai::attention::{Presence, Standing};
use acton_ai::case::Expect;
use acton_ai::llm::ReasoningEffort;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Checking, Intent, Keeping, Stands, Which};
use acton_ai_desktop::checks::Turn;
use acton_ai_desktop::checks::draft::{Kind, Line};
use acton_ai_desktop::engine::{Carried, Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::library::{self, LibraryIntent, OpenChat, Place};
use acton_ai_desktop::open_chats::{OpenNow, OpenOne, Runs, Seen};
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::setup;
use acton_ai_desktop::trust::{Changes, Sandbox};
use acton_ai_testkit::{MockServer, Round};
use serde_json::Value;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// What a model costs that is paid for by use.
const PRICED: &str = "[providers.local.pricing]\ninput_per_mtok = 3.0\noutput_per_mtok = 15.0\n";

/// A chat on a model whose setup says `more` about it. Its tools work in
/// `project`.
fn chat_on(model: &MockServer, more: &str, chat: &OpenChat, project: &Path) -> Fallible<Launch> {
    let text = format!(
        "default_provider = \"local\"\n\n{}\n{more}\n",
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
            saved: Some(chat.clone()),
            ..Carried::default()
        }),
        ..Launch::new(model, tools)
    })
}

/// The same chat behind the model that takes ten minutes to answer.
fn on_a_slow_one(carried: Carried, chat: &OpenChat, project: &Path) -> Fallible<Launch> {
    let slow = Pace {
        first: Duration::from_secs(600),
        between: Duration::ZERO,
    };
    let tools = ToolSetup::In {
        folder: project.canonicalize()?,
        changes: Changes::Ask,
        sandbox: Sandbox::Off,
    };
    Ok(Launch {
        carried: Some(Carried {
            saved: Some(chat.clone()),
            ..carried
        }),
        ..Launch::new(Model::Scripted(slow), tools)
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
async fn open(bridge: &mut Bridge, which: Which) -> Fallible<Arc<Turn>> {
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

/// Has the chat's model reason this much from now on.
async fn reason(bridge: &mut Bridge, effort: Option<ReasoningEffort>) -> Outcome {
    bridge.intents.send(Intent::Reason { effort });
    until(bridge, |view| view.answers.effort == effort).await?;
    Ok(())
}

fn contains(text: &str) -> Fallible<Expect> {
    let read = Line::new(Kind::Contains, text).read();
    read.map_err(|why| format!("{why:?}"))?
        .ok_or_else(|| "the line is not blank".into())
}

/// Asks what running the turn at hand again would do.
async fn plan(
    bridge: &mut Bridge,
    times: usize,
    expect: Option<&Expect>,
) -> Fallible<Arc<RunPlan>> {
    match look(bridge, times, false, expect).await? {
        Planning::There(plan) => Ok(plan),
        other => Err(format!("{other:?}").into()),
    }
}

/// The same, whatever comes of it. With `compare`, as the chat is set now as
/// well.
async fn look(
    bridge: &mut Bridge,
    times: usize,
    compare: bool,
    expect: Option<&Expect>,
) -> Fallible<Planning> {
    bridge.intents.send(Intent::PlanRuns {
        times,
        compare,
        expect: expect.cloned().map(Box::new),
    });
    let page = checking(bridge, |page| {
        matches!(
            page.running.planning,
            Planning::There(_) | Planning::None(_)
        )
    })
    .await?;
    Ok(page.running.planning)
}

/// Asks what running it both ways would do, and waits for a plan. One that
/// was refused before can still be on the page.
async fn plan_beside(
    bridge: &mut Bridge,
    times: usize,
    expect: Option<&Expect>,
) -> Fallible<Arc<RunPlan>> {
    bridge.intents.send(Intent::PlanRuns {
        times,
        compare: true,
        expect: expect.cloned().map(Box::new),
    });
    let is_there = |page: &Checking| matches!(page.running.planning, Planning::There(_));
    match checking(bridge, is_there).await?.running.planning {
        Planning::There(plan) => Ok(plan),
        other => Err(format!("{other:?}").into()),
    }
}

fn start(bridge: &Bridge, plan: &RunPlan, agreed: &[NeedsYes]) {
    bridge.intents.send(Intent::StartRuns {
        batch: plan.batch.clone(),
        agreed: agreed.to_vec(),
    });
}

/// The runs of `plan`, once `wanted` is so.
async fn runs(
    bridge: &mut Bridge,
    plan: &RunPlan,
    wanted: impl Fn(&Batch) -> bool,
) -> Fallible<Batch> {
    let is_so = |page: &Checking| {
        let batch = page.running.of(&plan.turn);
        batch.is_some_and(|batch| batch.plan.batch == plan.batch && wanted(batch))
    };
    let page = checking(bridge, is_so).await?;
    let batch = page.running.of(&plan.turn).ok_or("it was there")?;
    Ok(Batch::clone(batch))
}

fn over(batch: &Batch) -> Fallible<&RunsFinished> {
    match &batch.stage {
        Stage::Over(over) => Ok(over),
        other => Err(format!("{other:?}").into()),
    }
}

/// The folder the runs of a chat are kept in.
fn kept_runs(data: &Path, chat: &OpenChat) -> PathBuf {
    data.join("again").join(chat.conversation().to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_is_run_again_once_the_person_agreed_to_what_it_costs() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![
        Round::text("Three.").with_usage(100, 10),
        Round::text("Three.").with_usage(100, 10),
        Round::text("Four.").with_usage(100, 10),
        Round::text("Three, I think.").with_usage(100, 10),
    ])
    .await;
    let launch = chat_on(&server, PRICED, &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    let turn = open(&mut bridge, Which::Last).await?;
    let three = contains("Three")?;

    // Finding out what it would do asks no model and starts nothing.
    let planned = plan(&mut bridge, 3, Some(&three)).await?;
    assert_eq!((&planned.turn, planned.times), (&turn.id, 3));
    assert_eq!(planned.model, "model-a");
    assert!(planned.priced);
    assert!(planned.turn_cost_microusd.is_some());
    assert_eq!(planned.needs_yes, [NeedsYes::Cost]);
    assert!(fits(&planned, 3, Some(&three)));
    assert!(!fits(&planned, 4, Some(&three)));
    assert!(!fits(&planned, 3, None));
    assert_eq!(server.request_count(), 1);

    // A start without the yes starts nothing, and the plan still stands: it
    // is shown again, with what is missing.
    start(&bridge, &planned, &[]);
    let page = checking(&mut bridge, |page| {
        let planning = &page.running.planning;
        matches!(planning, Planning::There(still) if !Arc::ptr_eq(still, &planned))
    })
    .await?;
    let Planning::There(still) = &page.running.planning else {
        return Err(format!("{:?}", page.running.planning).into());
    };
    assert_eq!(still.needs_yes, [NeedsYes::Cost]);
    assert_eq!(page.running.of(&turn.id), None);
    assert_eq!(server.request_count(), 1);

    start(&bridge, &planned, &planned.needs_yes);
    let batch = runs(&mut bridge, &planned, |batch| !batch.is_out()).await?;
    let sums = over(&batch)?;
    let rate = sums.rate.ok_or("there were checks")?;
    assert_eq!((rate.passed, rate.of), (2, 3));
    assert_eq!(sums.tally().answered, 3);
    assert!(sums.tally().cost_microusd.is_some());
    assert_eq!(server.request_count(), 4);
    // The one that went wrong is the first to look at, and all of them
    // keep their own numbers.
    let shown = batch.in_order();
    assert!(matches!(shown[0].ending, RunEnding::Failed(_)));
    assert_eq!(shown[0].answer.as_deref(), Some("Four."));
    let mut numbers: Vec<_> = shown.iter().map(|run| run.number).collect();
    numbers.sort_unstable();
    assert_eq!(numbers, [1, 2, 3]);
    // The chat itself has not changed, and the turn has its runs when the
    // person comes back to it.
    let view = bridge.feed.latest();
    assert_eq!(view.settled.len(), 2);

    // Their records are the chat's, and go with it.
    let kept = kept_runs(data.path(), &chat);
    let record = shown[0].record.clone().ok_or("it has a record")?;
    assert!(record.starts_with(&kept), "{record:?}");
    assert!(record.exists());
    engine.shutdown().await?;
    let id = chat.id().clone();
    chat.leave().await;
    library.intents.send(LibraryIntent::Delete(id));
    // The library ends what it has begun before it closes.
    tokio::time::timeout(PATIENCE, closing.close()).await?;
    assert!(!record.exists());
    assert!(!kept.exists());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn another_model_needs_a_yes_and_its_runs_can_be_stopped() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Three."), Round::text("Four.")]).await;
    let launch = chat_on(&server, "", &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    ask(&mut bridge, "And now?", 2).await?;
    let carried = engine.carried();
    engine.shutdown().await?;

    let launch = on_a_slow_one(carried, &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    let last = open(&mut bridge, Which::Last).await?;
    let planned = plan(&mut bridge, 2, None).await?;
    assert!(planned.needs_yes.contains(&NeedsYes::AnotherModel));
    assert_eq!(planned.turn_asked.model.as_deref(), Some("model-a"));

    // A plan is for the turn it was made for.
    let earlier = last.earlier.clone().ok_or("there is one before it")?;
    open(&mut bridge, Which::Turn(earlier)).await?;
    let page = checking(&mut bridge, |page| page.running.planning == Planning::No).await?;
    assert_eq!(page.running.out(), None);
    start(&bridge, &planned, &planned.needs_yes);
    open(&mut bridge, Which::Last).await?;
    let planned = plan(&mut bridge, 2, None).await?;

    start(&bridge, &planned, &planned.needs_yes);
    runs(&mut bridge, &planned, |batch| batch.stage == Stage::Out).await?;
    // They go on while the person looks at another turn, and no others are
    // planned beside them.
    let earlier = last.earlier.clone().ok_or("there is one before it")?;
    open(&mut bridge, Which::Turn(earlier)).await?;
    bridge.intents.send(Intent::PlanRuns {
        times: 1,
        compare: false,
        expect: None,
    });
    bridge.intents.send(Intent::StopRuns);
    let batch = runs(&mut bridge, &planned, |batch| !batch.is_out()).await?;
    let sums = over(&batch)?;
    let tally = sums.tally();
    assert_eq!((tally.answered, tally.stopped), (0, 2));
    assert_eq!(sums.rate, None);
    assert_eq!(
        bridge.feed.latest().check.map(|page| page.running.planning),
        Some(Planning::No)
    );

    // Runs that are out do not keep the app open.
    open(&mut bridge, Which::Last).await?;
    let planned = plan(&mut bridge, 1, None).await?;
    start(&bridge, &planned, &planned.needs_yes);
    runs(&mut bridge, &planned, Batch::is_out).await?;
    tokio::time::timeout(PATIENCE, engine.shutdown()).await??;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_knows_whether_its_runs_find_the_kept_cases() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Three.")]).await;
    let launch = chat_on(&server, "", &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    let turn = open(&mut bridge, Which::Last).await?;
    let three = contains("Three")?;

    // No case was kept yet, so there is no file to come across.
    plan(&mut bridge, 2, Some(&three)).await?;
    let page = checking(&mut bridge, |_| true).await?;
    assert!(!page.runs_find_the_cases());

    // One that is kept while the plan stands is there for its runs.
    bridge.intents.send(Intent::KeepCheck {
        turn: turn.id.clone(),
        expect: Box::new(three.clone()),
        earlier: None,
    });
    let is_kept = |page: &Checking| matches!(page.keeping, Keeping::Done { .. });
    let page = checking(&mut bridge, is_kept).await?;
    assert!(matches!(page.running.planning, Planning::There(_)));
    assert!(page.runs_find_the_cases());

    // The next look finds it there.
    bridge.intents.send(Intent::PlanRuns {
        times: 3,
        compare: false,
        expect: Some(Box::new(three.clone())),
    });
    let is_new = |page: &Checking| {
        let planning = &page.running.planning;
        matches!(planning, Planning::There(plan) if fits(plan, 3, Some(&three)))
    };
    let page = checking(&mut bridge, is_new).await?;
    assert!(page.runs_find_the_cases());

    engine.shutdown().await?;
    chat.leave().await;
    tokio::time::timeout(PATIENCE, closing.close()).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_is_gone_is_said() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Three.")]).await;
    let launch = chat_on(&server, "", &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    open(&mut bridge, Which::Last).await?;
    let folder = project.path().canonicalize()?;
    project.close()?;

    bridge.intents.send(Intent::PlanRuns {
        times: 3,
        compare: false,
        expect: None,
    });
    let page = checking(&mut bridge, |page| {
        matches!(page.running.planning, Planning::None(_))
    })
    .await?;
    let gone = AgainErrorKind::WorkspaceGone { workspace: folder };
    assert_eq!(
        page.running.planning,
        Planning::None(NotPlanned::Because(gone))
    );
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// How the runs stand that have a record in `folder`, however deep.
fn stand(folder: &Path) -> Fallible<Vec<String>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            found.extend(stand(&path)?);
        } else if path.extension().is_some_and(|end| end == "json") {
            let record: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            let status = record.pointer("/meta/status").and_then(Value::as_str);
            found.extend(status.map(str::to_owned));
        }
    }
    Ok(found)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_goes_back_stops_its_runs() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let slow = Round::text_chunks(["Fo", "ur."]).paced(Duration::from_secs(600));
    let server = MockServer::start(vec![Round::text("Three."), Round::text("Four."), slow]).await;
    let launch = chat_on(&server, "", &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    let view = ask(&mut bridge, "And now?", 2).await?;
    open(&mut bridge, Which::Last).await?;
    let planned = plan(&mut bridge, 1, None).await?;
    start(&bridge, &planned, &planned.needs_yes);
    runs(&mut bridge, &planned, Batch::is_out).await?;
    let kept = kept_runs(data.path(), &chat);
    let begun = async {
        while server.request_count() < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, begun).await?;

    let at = view.settled[2].id.clone();
    bridge.intents.send(Intent::GoBack { at });
    until(&mut bridge, |view| {
        let stands = view.back.as_ref().map(|back| &back.stands);
        matches!(stands, Some(Stands::Offered(_)))
    })
    .await?;
    bridge.intents.send(Intent::TakeTheChatBack);
    let view = until(&mut bridge, |view| {
        view.opening > 0 && view.settled.len() == 2
    })
    .await?;
    let out = view.check.as_ref().and_then(|page| page.running.out());
    assert_eq!(out, None);

    // The engine goes on, and the run it was making has ended.
    let ended = async {
        loop {
            let stands = stand(&kept)?;
            if !stands.is_empty() && !stands.iter().any(|status| status == "running") {
                return Fallible::Ok(stands);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    assert_eq!(tokio::time::timeout(PATIENCE, ended).await??.len(), 1);
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_is_run_beside_the_chat_as_it_is_set_now() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let three = || Round::text("Three.").with_usage(100, 10);
    let server = MockServer::start(vec![
        three(),
        three(),
        three(),
        three(),
        // It had no room to say it.
        Round::text("Let me see")
            .with_usage(100, 10)
            .with_finish_reason("length"),
    ])
    .await;
    let launch = chat_on(&server, PRICED, &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    let turn = open(&mut bridge, Which::Last).await?;
    let expect = contains("Three")?;

    // Nothing changed since the turn, so there is nothing to compare.
    let same = look(&mut bridge, 2, true, Some(&expect)).await?;
    let nothing = NotPlanned::Because(AgainErrorKind::NothingDiffers);
    assert_eq!(same, Planning::None(nothing));

    reason(&mut bridge, Some(ReasoningEffort::High)).await?;
    let planned = plan_beside(&mut bridge, 2, Some(&expect)).await?;
    let beside = planned.compared.as_ref().ok_or("it compares")?;
    assert_eq!((planned.times, planned.runs()), (2, 4));
    assert!(
        matches!(&beside.differs[..], [Difference::Setting { name, from: None, to: Some(to) }]
            if name == "reasoning_effort" && to == "high"),
        "{:?}",
        beside.differs
    );
    assert!(beside.raises_effort());
    assert!(fits(&planned, 2, Some(&expect)));
    assert_eq!(server.request_count(), 1);

    start(&bridge, &planned, &planned.needs_yes);
    let batch = runs(&mut bridge, &planned, |batch| !batch.is_out()).await?;
    // Each way has its own runs, numbered from one.
    let places: Vec<_> = batch.runs.iter().map(|run| (run.set, run.number)).collect();
    let (then, now) = (RunSet::Recorded, RunSet::Now);
    assert_eq!(places, [(then, 1), (then, 2), (now, 1), (now, 2)]);
    let sets: Vec<_> = batch.in_order().iter().map(|run| run.set).collect();
    assert_eq!(sets, [then, then, now, now]);
    let efforts = |wanted: Option<&str>| {
        let requests = server.requests();
        let runs = requests.iter().skip(1);
        runs.filter(|request| request.get("reasoning_effort").and_then(Value::as_str) == wanted)
            .count()
    };
    assert_eq!((efforts(None), efforts(Some("high"))), (2, 2));

    // The answer that was cut off is in neither rate, whichever way it was
    // asked.
    let Stage::Over(over) = &batch.stage else {
        return Err(format!("{:?}", batch.stage).into());
    };
    assert_eq!(over.tally().cut_off, 1);
    let (before, after) = over
        .rate
        .zip(over.rate_now)
        .ok_or("each has a whole answer")?;
    assert_eq!((before.passed + after.passed, before.of + after.of), (3, 3));
    let change = over.change.as_ref().ok_or("both have a rate")?;
    assert!(!change.is_shown(), "{change:?}");
    assert_eq!(batch.plan.turn, turn.id);
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_set_anew_after_the_look_starts_nothing() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Three.")]).await;
    let launch = chat_on(&server, "", &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    open(&mut bridge, Which::Last).await?;
    reason(&mut bridge, Some(ReasoningEffort::High)).await?;
    let planned = plan_beside(&mut bridge, 1, None).await?;
    reason(&mut bridge, Some(ReasoningEffort::Low)).await?;

    start(&bridge, &planned, &planned.needs_yes);
    let page = checking(&mut bridge, |page| {
        matches!(page.running.planning, Planning::None(_))
    })
    .await?;
    let changed = NotPlanned::Because(AgainErrorKind::SetupChanged);
    assert_eq!(page.running.planning, Planning::None(changed));
    assert_eq!(page.running.of(&planned.turn), None);
    assert_eq!(server.request_count(), 1);
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// A person who leaves a chat while a turn of it is run again finds what the
/// runs came to when they return: nothing else has it to show.
#[tokio::test(flavor = "multi_thread")]
async fn runs_that_end_with_nobody_there_are_shown_when_the_person_returns() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let run = Round::text_chunks(["Fo", "ur."]).paced(Duration::from_millis(100));
    let slow = Round::text_chunks(["Fo", "ur."]).paced(Duration::from_secs(600));
    let server = MockServer::start(vec![Round::text("Four."), run, slow]).await;
    let launch = chat_on(&server, "", &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    let chats = engine.chats();
    chats.person().is(Presence::Here);
    ask(&mut bridge, "How many?", 1).await?;
    open(&mut bridge, Which::Last).await?;
    let planned = plan(&mut bridge, 1, None).await?;
    let id = chats.front().id().clone();
    let mut now = chats.watch();

    // They leave before the runs have begun.
    start(&bridge, &planned, &planned.needs_yes);
    chats.let_go(&id, Seen::default()).await;
    let is_over = |one: &OpenOne| one.runs == Some(Runs::Over);
    let ended = now.wait_for(|now| now.opened(&id).is_some_and(is_over));
    let ended = tokio::time::timeout(PATIENCE, ended).await??.clone();
    let one = ended.opened(&id).ok_or("it stays")?;
    assert_eq!(one.shows(), Standing::Finished);
    // Nothing works any more, but the result would go with the engine.
    let at = one.at_stake().ok_or("the result is at stake")?;
    assert_eq!((at.runs, at.is_at_work()), (Some(Runs::Over), false));

    assert!(chats.show(&id).await);
    let returned = now.borrow().opened(&id).cloned().ok_or("it is open")?;
    assert_eq!((returned.runs, returned.shows()), (None, Standing::Quiet));
    assert!(returned.at_stake().is_none());
    assert_eq!(returned.seen.runs.as_ref(), Some(&planned.turn));
    let batch = runs(&mut bridge, &planned, |batch| !batch.is_out()).await?;
    assert_eq!(over(&batch)?.runs.len(), 1);

    // Runs that are being made would stop with the engine.
    let planned = plan(&mut bridge, 1, None).await?;
    start(&bridge, &planned, &planned.needs_yes);
    chats.let_go(&id, Seen::default()).await;
    let works = |now: &OpenNow| {
        let one = now.opened(&id);
        one.is_some_and(|one| one.shows() == Standing::Working)
    };
    let at_work = tokio::time::timeout(PATIENCE, now.wait_for(works))
        .await??
        .clone();
    let one = at_work.opened(&id).ok_or("it stays")?;
    assert!(one.at_stake().is_some_and(|at| at.is_at_work()));

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// Once they have seen what the runs came to, the chat closes like any other.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_runs_were_seen_closes_when_the_person_leaves() -> Outcome {
    let (data, project) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(data.path().join("chats.db")), &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Four."), Round::text("Four.")]).await;
    let launch = chat_on(&server, "", &chat, project.path())?;
    let (engine, mut bridge) = Engine::launch(launch).await?;
    ask(&mut bridge, "How many?", 1).await?;
    open(&mut bridge, Which::Last).await?;
    let planned = plan(&mut bridge, 1, None).await?;
    start(&bridge, &planned, &planned.needs_yes);
    runs(&mut bridge, &planned, |batch| !batch.is_out()).await?;

    let chats = engine.chats();
    let id = chats.front().id().clone();
    chats.let_go(&id, Seen::default()).await;
    let mut now = chats.watch();
    let gone = now.wait_for(|now| now.opened(&id).is_none());
    tokio::time::timeout(PATIENCE, gone).await??;

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}
