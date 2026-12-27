//! Tool calls and the question "may this run?", through the real engine and
//! the real actors, with no window.
//!
//! The test stands where the window stands: it sends intents into the bridge
//! and reads the conversation from the feed. The model is scripted, and its
//! tools are the engine's own, working in a folder made for the test. They
//! run in this process: the sandbox runs each call in a copy of the program
//! that started it, and a test program cannot be one.
//!
//! The rule under test is that no answer means no. A file that must not be
//! written is the witness in every case.

use std::path::{Path, PathBuf};
use std::time::Duration;

use acton_ai::approval::desk::Approvals;
use acton_ai::approval::refusal;
use acton_ai::policy::{ApprovalDecision, ToolInvocation};
use acton_ai::types::{CorrelationId, TurnId};
use acton_ai_desktop::bridge::{Bridge, Feed};
use acton_ai_desktop::chat::{
    Answer, ApprovalId, ChatView, Consent, Ending, Intent, Progress, Step, ToolCall,
};
use acton_ai_desktop::engine::{self, Engine, Launch, Model, Opening, Shutdown, Source, ToolSetup};
use acton_ai_desktop::scripted::{self, Pace};
use acton_ai_desktop::setup::{Candidate, Origin};
use acton_ai_desktop::trust::{Changes, Closed, Confinement, NoFolder, Safeguards, Sandbox, Tools};
use acton_reactive::prelude::*;
use serde_json::json;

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
    match tokio::time::timeout(PATIENCE, waiting).await {
        Ok(view) => view,
        Err(_) => panic!(
            "timed out waiting until {what}; it shows {}",
            summary(&feed.latest())
        ),
    }
}

/// The conversation in a few lines, for a test that gave up waiting.
fn summary(view: &ChatView) -> String {
    let tools = |tools: &[ToolCall]| {
        tools
            .iter()
            .map(|tool| {
                format!(
                    "{}({}) {:?} {:?}",
                    tool.name, tool.arguments, tool.consent, tool.progress
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    };
    let mut lines: Vec<String> = view
        .settled
        .iter()
        .map(|row| {
            format!(
                "{:?} {:?} {:?} [{}]",
                row.role,
                row.text,
                row.ending,
                tools(&row.tools)
            )
        })
        .collect();
    if let Some(live) = &view.live {
        lines.push(format!(
            "live {:?} {:?} [{}]",
            live.step,
            live.text,
            tools(&live.tools)
        ));
    }
    if !view.alone.is_empty() {
        lines.push(format!("alone [{}]", tools(&view.alone)));
    }
    lines.join("\n")
}

fn settled_turns(view: &ChatView, turns: usize) -> bool {
    view.live.is_none() && view.settled.len() == turns * 2
}

/// The engine on the scripted model, with the built-in tools in `folder`.
async fn launch(pace: Pace, folder: &Path, changes: Changes) -> anyhow::Result<(Engine, Bridge)> {
    Engine::launch(Launch::new(
        Model::Scripted(pace),
        ToolSetup::In {
            folder: folder.canonicalize()?,
            changes,
            sandbox: Sandbox::Off,
        },
    ))
    .await
}

fn ask(bridge: &Bridge, text: &str) {
    bridge.intents.send(Intent::Submit {
        text: text.to_owned(),
    });
}

fn reply(bridge: &Bridge, approval: &ApprovalId, answer: Answer) {
    bridge.intents.send(Intent::Answer {
        approval: approval.clone(),
        answer,
    });
}

/// The questions that are up and take an answer: those of the answer that
/// runs, of its agents, and of nothing the chat shows, each in the order
/// asked.
fn open_questions(view: &ChatView) -> Vec<(String, ApprovalId)> {
    view.live
        .iter()
        .flat_map(|live| live.tools.iter().chain(&*live.for_agents))
        .chain(&*view.alone)
        .filter_map(|tool| match &tool.consent {
            Consent::Asking {
                approval,
                open: true,
                ..
            } => Some((path_of(tool), approval.clone())),
            _ => None,
        })
        .collect()
}

fn path_of(tool: &ToolCall) -> String {
    tool.arguments["path"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// Waits until `count` questions are up and take an answer.
async fn questions(feed: &mut Feed, count: usize) -> Vec<(String, ApprovalId)> {
    let view = until(feed, "the questions were up", |view| {
        open_questions(view).len() == count
    })
    .await;
    open_questions(&view)
}

fn succeeded(tool: &ToolCall) -> bool {
    matches!(tool.progress, Progress::Finished { success: true, .. })
}

fn refused(tool: &ToolCall) -> bool {
    matches!(tool.progress, Progress::Finished { success: false, .. })
}

/// A call as the engine's hook is shown it.
fn invocation(tool: &str, arguments: serde_json::Value) -> ToolInvocation {
    ToolInvocation::new(
        tool,
        arguments,
        "call_from_the_test",
        CorrelationId::new(),
        TurnId::new(),
    )
}

/// Whether `notices` are what an engine with its sandbox off says where
/// no sign-in is inside its folder.
///
/// It says nothing on a machine that has no sign-in saved. On one that
/// has, anywhere, it says that only the question keeps a command from it.
/// The engine looks for the folders itself, so the test does too: whether
/// one is there, and nothing of what is in it.
fn as_the_sandbox_being_off_calls_for(notices: &[std::sync::Arc<str>]) -> bool {
    let saved_here = acton_ai::safe_defaults::sign_in_folders()
        .iter()
        .any(|folder| folder.is_dir());
    match notices {
        [] => !saved_here,
        [one] => saved_here && one.starts_with("The sandbox is off"),
        _ => false,
    }
}

fn a_write() -> ToolInvocation {
    invocation(
        "write_file",
        json!({ "path": "never.txt", "content": "no" }),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn the_engine_reports_the_folder_and_the_rule() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, _bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;

    let Tools::On {
        folder: reported,
        confinement,
        changes,
        safeguards,
        ..
    } = engine.tools()
    else {
        panic!("the model has no tools: {:?}", engine.tools());
    };
    assert_eq!(reported, folder.path().canonicalize()?);
    assert_eq!(confinement, Confinement::None);
    assert_eq!(changes, Changes::Ask);
    assert!(!safeguards.shell_each_time);
    assert!(
        as_the_sandbox_being_off_calls_for(&safeguards.notices),
        "{:?}",
        safeguards.notices
    );
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_with_no_folder_has_no_tools() -> anyhow::Result<()> {
    let (engine, mut bridge) = Engine::launch(Model::Scripted(Pace::INSTANT)).await?;
    assert!(matches!(engine.tools(), Tools::Off(_)));
    assert!(engine.approvals().is_none());

    // The scripted model calls a tool only when it is offered one.
    ask(&bridge, "write notes.txt");
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    assert!(view.settled[1].tools.is_empty());
    assert_eq!(view.settled[1].text.as_ref(), scripted::reply_for(1));
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_that_only_reads_runs_without_a_question() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("here.txt"), "x")?;
    let (engine, mut bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;

    ask(&bridge, "list");
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    let answer = &view.settled[1];
    assert_eq!(answer.ending, Ending::Complete);
    let [call] = answer.tools.as_ref() else {
        panic!("expected one call, got {:?}", answer.tools);
    };
    assert_eq!(call.name.as_ref(), "list_directory");
    assert_eq!(call.consent, Consent::NotAsked);
    assert!(succeeded(call), "got {:?}", call.progress);
    // The call sits in the answer where the model made it.
    assert_eq!(call.at, scripted::BEFORE_TOOLS.len());
    assert_eq!(
        answer.text.as_ref(),
        format!("{}{}", scripted::BEFORE_TOOLS, scripted::AFTER_TOOLS)
    );
    let Progress::Finished {
        output: Some(output),
        ..
    } = &call.progress
    else {
        panic!("the output was not kept: {:?}", call.progress);
    };
    assert!(output.to_string().contains("here.txt"));
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_waits_for_a_yes_and_then_runs() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("notes.txt");
    let (engine, mut bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;

    ask(&bridge, "write notes.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    assert_eq!(
        bridge.feed.latest().live.map(|live| live.step),
        Some(Step::Asking)
    );
    assert!(
        !file.exists(),
        "the file was written before anyone said yes"
    );

    reply(&bridge, &asked[0].1, Answer::Yes);
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    assert_eq!(std::fs::read_to_string(&file)?, scripted::WRITTEN);
    let [call] = view.settled[1].tools.as_ref() else {
        panic!("expected one call, got {:?}", view.settled[1].tools);
    };
    assert_eq!(call.name.as_ref(), "write_file");
    assert_eq!(call.consent, Consent::Allowed);
    assert!(succeeded(call), "got {:?}", call.progress);
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_keeps_the_call_from_running_and_the_turn_goes_on() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("notes.txt");
    let (engine, mut bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;

    ask(&bridge, "write notes.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    reply(&bridge, &asked[0].1, Answer::No);
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    assert!(!file.exists());
    let answer = &view.settled[1];
    // The model was told, and answered.
    assert_eq!(answer.ending, Ending::Complete);
    assert!(answer.text.ends_with(scripted::AFTER_TOOLS));
    assert_eq!(answer.tools[0].consent, Consent::Declined { words: None });
    assert!(
        refused(&answer.tools[0]),
        "got {:?}",
        answer.tools[0].progress
    );
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_meant_for_another_question_approves_nothing() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("notes.txt");
    let (engine, mut bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;

    ask(&bridge, "write notes.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    // A yes that names a question which is not up, and then the real no.
    // The session takes them in this order, so a yes that leaked onto the
    // open question would have written the file before the no arrived.
    reply(&bridge, &ApprovalId::new(), Answer::Yes);
    reply(&bridge, &asked[0].1, Answer::No);
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    assert!(!file.exists());
    assert_eq!(
        view.settled[1].tools[0].consent,
        Consent::Declined { words: None }
    );
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn each_call_of_a_round_gets_its_own_question_and_its_own_answer() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;

    // The engine takes the calls of one round one after the other.
    ask(&bridge, "write first.txt second.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    assert_eq!(asked[0].0, "first.txt");
    reply(&bridge, &asked[0].1, Answer::No);

    let next = until(&mut bridge.feed, "the second question was up", |view| {
        open_questions(view)
            .iter()
            .any(|(path, _)| path == "second.txt")
    })
    .await;
    let next = open_questions(&next);
    assert!(!folder.path().join("first.txt").exists());
    assert!(!folder.path().join("second.txt").exists());
    // The first question's yes, late: it names a question that is gone.
    reply(&bridge, &asked[0].1, Answer::Yes);
    reply(&bridge, &next[0].1, Answer::Yes);

    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    assert!(!folder.path().join("first.txt").exists());
    assert!(folder.path().join("second.txt").exists());
    let consent = |file: &str| {
        view.settled[1]
            .tools
            .iter()
            .find(|tool| path_of(tool) == file)
            .map(|tool| tool.consent.clone())
    };
    assert_eq!(
        consent("first.txt"),
        Some(Consent::Declined { words: None })
    );
    assert_eq!(consent("second.txt"), Some(Consent::Allowed));
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn always_answers_for_that_tool_until_the_app_closes() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;

    ask(&bridge, "write first.txt second.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    reply(&bridge, &asked[0].1, Answer::Always);
    // The second call of the round is not asked about.
    let view = until(&mut bridge.feed, "the first turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    assert!(folder.path().join("first.txt").exists());
    assert!(folder.path().join("second.txt").exists());
    assert_eq!(view.settled[1].tools.len(), 2);
    assert!(
        view.settled[1]
            .tools
            .iter()
            .all(|tool| tool.consent == Consent::AlwaysAllowed)
    );

    // Nor is the next turn's.
    ask(&bridge, "write third.txt");
    let view = until(&mut bridge.feed, "the second turn ended", |view| {
        settled_turns(view, 2)
    })
    .await;
    assert!(folder.path().join("third.txt").exists());
    assert_eq!(view.settled[3].tools[0].consent, Consent::AlwaysAllowed);
    engine.shutdown().await
}

/// The engine on the scripted model with its tools in `folder`, told that
/// a ChatGPT sign-in is kept in `kept`. The sandbox is off, so nothing but
/// the person keeps a command from a file.
async fn launch_knowing(folder: &Path, kept: PathBuf) -> anyhow::Result<(Engine, Bridge)> {
    Engine::launch(Launch {
        closed: Closed {
            sign_ins: vec![kept],
            ..Closed::default()
        },
        ..Launch::new(
            Model::Scripted(Pace::INSTANT),
            ToolSetup::In {
                folder: folder.canonicalize()?,
                changes: Changes::Ask,
                sandbox: Sandbox::Off,
            },
        )
    })
    .await
}

fn safeguards(engine: &Engine) -> Safeguards {
    match engine.tools() {
        Tools::On { safeguards, .. } => safeguards,
        Tools::Off(why) => panic!("the model has no tools: {why:?}"),
    }
}

/// Whether the one question that is up is put every time.
fn asked_each_time(view: &ChatView) -> Vec<bool> {
    view.live
        .iter()
        .flat_map(|live| live.tools.iter())
        .filter_map(|tool| match &tool.consent {
            Consent::Asking { each_time, .. } => Some(*each_time),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_command_is_asked_about_where_a_sign_in_is_kept_inside_the_folder()
-> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let kept = folder.path().canonicalize()?.join("sign-in");
    std::fs::create_dir_all(&kept)?;
    std::fs::write(kept.join("token"), "not for a tool")?;
    let (engine, mut bridge) = launch_knowing(folder.path(), kept.clone()).await?;

    // The engine says so when it starts, and the window has its words.
    let held = safeguards(&engine);
    assert!(held.shell_each_time);
    assert_eq!(held.notices.len(), 1, "{:?}", held.notices);
    assert!(
        held.notices[0].contains("every shell command will be asked about"),
        "{:?}",
        held.notices
    );

    // A command is asked about, and "always" is a yes to it alone.
    ask(&bridge, "run touch first.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    assert_eq!(asked_each_time(&bridge.feed.latest()), [true]);
    reply(&bridge, &asked[0].1, Answer::Always);
    let view = until(&mut bridge.feed, "the first turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    assert!(folder.path().join("first.txt").exists());
    assert_eq!(view.settled[1].tools[0].consent, Consent::Allowed);

    // So the next one is asked about too.
    ask(&bridge, "run touch second.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    assert!(!folder.path().join("second.txt").exists());
    reply(&bridge, &asked[0].1, Answer::Yes);
    until(&mut bridge.feed, "the second turn ended", |view| {
        settled_turns(view, 2)
    })
    .await;
    assert!(folder.path().join("second.txt").exists());

    // Another tool keeps its "always".
    ask(&bridge, "write a.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    assert_eq!(asked_each_time(&bridge.feed.latest()), [false]);
    reply(&bridge, &asked[0].1, Answer::Always);
    until(&mut bridge.feed, "the third turn ended", |view| {
        settled_turns(view, 3)
    })
    .await;
    assert!(folder.path().join("a.txt").exists());

    // And no tool writes into the sign-in, allowed or not: the engine
    // refuses the folder itself.
    ask(&bridge, "write sign-in/planted.txt");
    let view = until(&mut bridge.feed, "the fourth turn ended", |view| {
        settled_turns(view, 4)
    })
    .await;
    let call = &view.settled[7].tools[0];
    assert_eq!(call.consent, Consent::AlwaysAllowed);
    assert!(refused(call), "{:?}", call.progress);
    assert!(!kept.join("planted.txt").exists());
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_would_be_inside_the_folder_counts_before_it_is_made() -> anyhow::Result<()>
{
    let folder = tempfile::tempdir()?;
    // Nobody has signed in: the folder is not there. The engine says where
    // it would be, because an "always" given now would outlive that.
    let kept = folder.path().canonicalize()?.join("sign-in");
    let (engine, mut bridge) = launch_knowing(folder.path(), kept).await?;

    let held = safeguards(&engine);
    assert!(held.shell_each_time);
    let Some((to_come, rest)) = held.notices.split_last() else {
        panic!("the engine said nothing");
    };
    assert!(
        to_come.starts_with("A sign-in would be kept in"),
        "{to_come}"
    );
    assert!(as_the_sandbox_being_off_calls_for(rest), "{rest:?}");
    ask(&bridge, "run touch ran.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    assert_eq!(asked_each_time(&bridge.feed.latest()), [true]);
    reply(&bridge, &asked[0].1, Answer::No);
    until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_beside_the_folder_leaves_the_shell_its_always() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let kept = home.path().canonicalize()?.join("sign-in");
    std::fs::create_dir_all(&kept)?;
    let project = home.path().join("project");
    std::fs::create_dir_all(&project)?;
    let (engine, mut bridge) = launch_knowing(&project, kept).await?;

    assert!(!safeguards(&engine).shell_each_time);
    ask(&bridge, "run touch first.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    assert_eq!(asked_each_time(&bridge.feed.latest()), [false]);
    reply(&bridge, &asked[0].1, Answer::Always);
    until(&mut bridge.feed, "the first turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    // The next command runs without a question.
    ask(&bridge, "run touch second.txt");
    let view = until(&mut bridge.feed, "the second turn ended", |view| {
        settled_turns(view, 2)
    })
    .await;
    assert_eq!(view.settled[3].tools[0].consent, Consent::AlwaysAllowed);
    assert!(project.join("second.txt").exists());
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_inside_a_sign_in_gets_no_tools() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let kept = home.path().canonicalize()?.join("sign-in");
    std::fs::create_dir_all(kept.join("accounts"))?;

    for folder in [kept.clone(), kept.join("accounts")] {
        let (engine, _bridge) = launch_knowing(&folder, kept.clone()).await?;
        assert_eq!(engine.tools(), Tools::Off(NoFolder::HoldsSignIn));
        engine.shutdown().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_of_tools_takes_them_from_a_folder_around_a_sign_in_also_while_changes_are_refused()
-> anyhow::Result<()> {
    // The settings page can take the refusal back while the engine runs,
    // and the list then runs its tools with nobody reading a command.
    let home = tempfile::tempdir()?;
    let home = home.path().canonicalize()?;
    let launched = |list: &str| -> anyhow::Result<Launch> {
        let setup = acton_ai::config::from_str(&format!(
            "[providers.local]\ntype = \"ollama\"\nmodel = \"a-model\"\n{list}"
        ))?;
        Ok(Launch {
            closed: Closed {
                sign_ins: vec![home.join("sign-in")],
                ..Closed::default()
            },
            ..Launch::new(
                Model::Configured(Box::new(setup)),
                ToolSetup::In {
                    folder: home.clone(),
                    changes: Changes::Refuse,
                    sandbox: Sandbox::Off,
                },
            )
        })
    };

    let (engine, _bridge) =
        Engine::launch(launched("[tool_policy]\nallow = [\"bash\"]\n")?).await?;
    assert_eq!(engine.tools(), Tools::Off(NoFolder::SignInUnasked));
    engine.shutdown().await?;

    // Without a list, what is not refused is asked about.
    let (engine, _bridge) = Engine::launch(launched("")?).await?;
    assert!(safeguards(&engine).shell_each_time);
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_tools_leave_the_setup_file_as_it_is() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let folder = folder.path().canonicalize()?;
    let file = folder.join("setup.toml");
    std::fs::write(&file, "")?;
    let (engine, mut bridge) = Engine::launch(Launch {
        source: Some(Candidate {
            origin: Origin::Shared,
            file: file.clone(),
        }),
        ..Launch::new(
            Model::Scripted(Pace::INSTANT),
            ToolSetup::In {
                folder: folder.clone(),
                changes: Changes::Ask,
                sandbox: Sandbox::Off,
            },
        )
    })
    .await?;

    ask(&bridge, "write setup.toml");
    let asked = questions(&mut bridge.feed, 1).await;
    reply(&bridge, &asked[0].1, Answer::Yes);
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    let call = &view.settled[1].tools[0];
    assert!(refused(call), "{:?}", call.progress);
    assert_eq!(std::fs::read_to_string(&file)?, "");
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_the_turn_is_a_no() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("notes.txt");
    let (engine, mut bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;

    ask(&bridge, "write notes.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    bridge.intents.send(Intent::Stop);
    // A yes that comes after the stop is too late.
    reply(&bridge, &asked[0].1, Answer::Yes);
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;
    assert_eq!(view.settled[1].ending, Ending::Stopped);
    assert_eq!(view.settled[1].tools[0].consent, Consent::Unanswered);

    // The engine has let go of the stopped turn when it takes the next one,
    // and that one looks into the folder.
    ask(&bridge, "list");
    let view = until(&mut bridge.feed, "the next turn ended", |view| {
        settled_turns(view, 2)
    })
    .await;
    let Progress::Finished {
        output: Some(listing),
        ..
    } = &view.settled[3].tools[0].progress
    else {
        panic!("the folder was not listed: {:?}", view.settled[3].tools);
    };
    assert!(!listing.to_string().contains("notes.txt"));
    assert!(!file.exists());
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_that_refuses_changes_never_asks_and_never_runs_them() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("notes.txt");
    let (engine, mut bridge) = launch(Pace::INSTANT, folder.path(), Changes::Refuse).await?;

    ask(&bridge, "write notes.txt");
    let view = until(&mut bridge.feed, "the turn ended", |view| {
        settled_turns(view, 1)
    })
    .await;

    assert!(!file.exists());
    let call = &view.settled[1].tools[0];
    assert_eq!(call.consent, Consent::NotAsked);
    assert!(refused(call), "got {:?}", call.progress);
    engine.shutdown().await
}

/// The engine's approval desk, which its tool calls go through.
fn desk(engine: &Engine) -> Approvals {
    let desk = engine.approvals();
    desk.expect("the model has tools in this setup").clone()
}

/// `call` as one of the chat that `engine` holds.
fn of_the_chat(engine: &Engine, mut call: ToolInvocation) -> ToolInvocation {
    call.conversation = Some(engine.session().conversation().clone());
    call
}

/// Puts a question to the engine's own approval desk while a turn runs, as
/// the engine does, and gives back the wait for its decision.
async fn asked_at_the_desk(
    engine: &Engine,
    bridge: &mut Bridge,
) -> tokio::task::JoinHandle<ApprovalDecision> {
    let desk = desk(engine);
    ask(bridge, "never answered");
    until(&mut bridge.feed, "the model had the question", |view| {
        view.live
            .as_ref()
            .is_some_and(|live| live.step == Step::Thinking)
    })
    .await;
    let call = of_the_chat(engine, a_write());
    let decision = tokio::spawn(async move { desk.decide(call).await });
    questions(&mut bridge.feed, 1).await;
    decision
}

/// The decision, which has to come soon and must not let the call run.
async fn a_no(waiting: tokio::task::JoinHandle<ApprovalDecision>) -> anyhow::Result<()> {
    let decision = tokio::time::timeout(PATIENCE, waiting).await??;
    assert!(
        matches!(
            decision,
            ApprovalDecision::Declined { .. } | ApprovalDecision::Deny { .. }
        ),
        "{decision:?}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_that_wait_at_once_are_asked_about_one_after_the_other() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = launch(SLOW, folder.path(), Changes::Ask).await?;
    let first = asked_at_the_desk(&engine, &mut bridge).await;
    // A second call asks while the first still waits.
    let desk = desk(&engine);
    let mut call = of_the_chat(&engine, a_write());
    call.tool_call_id = "another_call_from_the_test".to_owned();
    call.arguments = json!({ "path": "other.txt", "content": "no" });
    let second = tokio::spawn(async move { desk.decide(call).await });

    let asked = questions(&mut bridge.feed, 1).await;
    assert_eq!(asked[0].0, "never.txt");
    reply(&bridge, &asked[0].1, Answer::No);
    a_no(first).await?;

    let view = until(&mut bridge.feed, "the second question was up", |view| {
        open_questions(view)
            .iter()
            .any(|(path, _)| path == "other.txt")
    })
    .await;
    assert!(!second.is_finished(), "the other call still waits");
    reply(&bridge, &open_questions(&view)[0].1, Answer::Yes);
    assert_eq!(
        tokio::time::timeout(PATIENCE, second).await??,
        ApprovalDecision::Approve
    );
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_after_a_stopped_one_is_asked() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;
    ask(&bridge, "write first.txt");
    questions(&mut bridge.feed, 1).await;
    bridge.intents.send(Intent::Stop);
    until(&mut bridge.feed, "the turn was stopped", |view| {
        settled_turns(view, 1)
    })
    .await;

    // The desk asks one question at a time, so it has to have let go of
    // the one the stopped turn left open.
    ask(&bridge, "write second.txt");
    let asked = questions(&mut bridge.feed, 1).await;
    assert_eq!(asked[0].0, "second.txt");
    reply(&bridge, &asked[0].1, Answer::Yes);
    let view = until(&mut bridge.feed, "the second turn ended", |view| {
        settled_turns(view, 2)
    })
    .await;

    assert_eq!(view.settled[3].tools[0].consent, Consent::Allowed);
    assert!(!folder.path().join("first.txt").exists());
    assert!(folder.path().join("second.txt").exists());
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_the_engine_gives_up_goes_from_the_window() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = launch(SLOW, folder.path(), Changes::Ask).await?;
    let decision = asked_at_the_desk(&engine, &mut bridge).await;

    decision.abort();

    let view = until(&mut bridge.feed, "the question was gone", |view| {
        open_questions(view).is_empty()
    })
    .await;
    assert!(view.live.is_some(), "the turn goes on");
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_front_that_restarts_asks_the_open_question_again() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = launch(SLOW, folder.path(), Changes::Ask).await?;
    let decision = asked_at_the_desk(&engine, &mut bridge).await;
    let before = open_questions(&bridge.feed.latest());

    // The engine's session has the question, and it does not end with what
    // stands between it and the window.
    let mut front = engine.front();
    let previous = front.wait_running().await?;
    let next = front.status().generation().next();
    previous.stop().await?;
    tokio::time::timeout(PATIENCE, front.wait_generation(next)).await??;

    let view = until(&mut bridge.feed, "the question was up again", |view| {
        let open = open_questions(view);
        !open.is_empty() && open != before
    })
    .await;
    assert!(!decision.is_finished(), "the call still waits");
    let again = open_questions(&view);
    assert_eq!(again[0].0, "never.txt");
    // An answer to what the window showed before counts for nothing.
    reply(&bridge, &before[0].1, Answer::Yes);
    reply(&bridge, &again[0].1, Answer::No);
    a_no(decision).await?;
    engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_app_leaves_an_open_question_a_no() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, mut bridge) = launch(SLOW, folder.path(), Changes::Ask).await?;
    let decision = asked_at_the_desk(&engine, &mut bridge).await;

    engine.shutdown().await?;

    a_no(decision).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_with_no_turn_running_is_a_no_once_the_chat_closes() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, _bridge) = launch(Pace::INSTANT, folder.path(), Changes::Ask).await?;
    let desk = desk(&engine);

    let call = of_the_chat(&engine, a_write());
    let decision = tokio::spawn(async move { desk.decide(call).await });
    engine.shutdown().await?;
    a_no(decision).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_that_refuses_changes_lets_reading_through() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let (engine, _bridge) = launch(Pace::INSTANT, folder.path(), Changes::Refuse).await?;
    let desk = desk(&engine);

    assert_eq!(
        desk.decide(a_write()).await,
        ApprovalDecision::Deny {
            reason: refusal::by_mode("write_file")
        }
    );
    assert_eq!(
        desk.decide(invocation("grep", json!({ "pattern": "x" })))
            .await,
        ApprovalDecision::Approve
    );
    engine.shutdown().await
}

/// A setup with one model on this machine and the sandbox switched off.
/// Nothing is sent to the model: the engine only talks to a provider when a
/// question is asked. The sandbox is off because it runs each call in a copy
/// of the program that started it, and the engine refuses to start one in a
/// program that cannot be that copy, as a test program cannot.
const UNSANDBOXED: &str = r#"
default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"
base_url = "http://127.0.0.1:9"

[sandbox]
enabled = false
"#;

#[tokio::test(flavor = "multi_thread")]
async fn picking_a_folder_starts_the_engine_again_with_tools_in_it() -> anyhow::Result<()> {
    let workers = tokio::runtime::Handle::current();
    let config = tempfile::tempdir()?;
    let own = config.path().join("config.toml");
    std::fs::write(&own, UNSANDBOXED)?;
    let source = || {
        Source::Files(vec![Candidate {
            origin: Origin::Own,
            file: own.clone(),
        }])
    };
    // Started where the model gets no tools, as from a launcher.
    let Opening::Starting(starting) =
        engine::begin(source(), Err(NoFolder::Home), &workers, None, None)
    else {
        anyhow::bail!("the setup was refused");
    };
    let first = starting
        .engine
        .opened()
        .await
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
    assert_eq!(first.tools, Tools::Off(NoFolder::Home));

    let folder = tempfile::tempdir()?;
    let picked = folder.path().canonicalize()?;
    let Opening::Starting(starting) = engine::reopen(
        Shutdown::new(first.engine, workers),
        source(),
        Ok(picked.clone()),
        None,
    ) else {
        anyhow::bail!("the setup was refused the second time");
    };
    let mut second = starting
        .engine
        .opened()
        .await
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;

    assert!(
        matches!(&second.tools, Tools::On { folder, changes: Changes::Ask, .. } if folder == &picked),
        "got {:?}",
        second.tools
    );
    // A new chat: nothing of the first engine's conversation is in it.
    let view = until(&mut second.bridge.feed, "the new chat was shown", |view| {
        view.live.is_none()
    })
    .await;
    assert!(view.settled.is_empty());
    second.engine.shutdown().await
}
