//! The model's file tools with the sandbox on, in a folder that holds the
//! app's own files, as a home folder does.
//!
//! The sandbox runs a tool call in a second copy of the running program, so
//! this program has to be able to be that copy. The usual test harness has
//! no place for the call that makes it so, and this file has a `main` of its
//! own instead, which answers the few questions `cargo nextest` asks.

use std::path::{Path, PathBuf};
use std::time::Duration;

use acton_ai::tools::sandbox::process::runner::run_if_sandbox_child;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{Answer, ApprovalId, ChatView, Consent, Intent};
use acton_ai_desktop::engine::{Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::trust::{Changes, Closed, Sandbox};

const NAME: &str = "a_file_can_be_made_beside_the_apps_own_files_and_not_among_them";

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

fn main() -> anyhow::Result<()> {
    // First, as in the app: a sandboxed call starts this program again.
    run_if_sandbox_child();
    let asked: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| asked.iter().any(|arg| arg == flag);
    if has("--list") {
        if !has("--ignored") {
            println!("{NAME}: test");
        }
        return Ok(());
    }
    tokio::runtime::Runtime::new()?.block_on(beside_and_among())
}

/// Nobody is signed in to ChatGPT here: the folder a sign-in would be kept
/// in is not there. Once it is, the engine's sandbox lets no tool create a
/// file directly in a folder around it.
async fn beside_and_among() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let home = home.path().canonicalize()?;
    let own = home.join("app");
    std::fs::create_dir(&own)?;
    let closed = Closed {
        sign_ins: vec![home.join(".config/app/chatgpt")],
        own: vec![own.clone()],
    };
    let (engine, mut bridge) = Engine::launch(Launch {
        closed,
        ..Launch::new(
            Model::Scripted(Pace::INSTANT),
            ToolSetup::In {
                folder: home.clone(),
                changes: Changes::Ask,
                sandbox: Sandbox::AsSetUp,
            },
        )
    })
    .await?;

    bridge.intents.send(Intent::Submit {
        text: "write app/chats.txt notes.txt".to_owned(),
    });
    let view = tokio::time::timeout(PATIENCE, answered(&mut bridge)).await??;

    let row = view.settled.last().expect("the turn left an answer");
    assert!(
        row.tools
            .iter()
            .all(|call| call.consent == Consent::Allowed),
        "the person said yes to both: {:?}",
        row.tools
    );
    assert_eq!(files(&own)?, Vec::<PathBuf>::new(), "{:?}", row.tools);
    assert!(home.join("notes.txt").is_file(), "{:?}", row.tools);
    engine.shutdown().await
}

fn files(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::read_dir(folder)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect()
}

/// Says yes to every call until the turn is over.
async fn answered(bridge: &mut Bridge) -> anyhow::Result<ChatView> {
    loop {
        let view = bridge.feed.latest();
        if view.live.is_none() && view.settled.len() == 2 {
            return Ok(view);
        }
        for approval in waiting(&view) {
            bridge.intents.send(Intent::Answer {
                approval,
                answer: Answer::Yes,
            });
        }
        anyhow::ensure!(bridge.feed.changed().await, "the chat stopped");
    }
}

/// The calls that wait for the person.
fn waiting(view: &ChatView) -> Vec<ApprovalId> {
    view.live
        .iter()
        .flat_map(|live| live.tools.iter())
        .filter_map(|tool| match &tool.consent {
            Consent::Asking {
                approval,
                open: true,
                ..
            } => Some(approval.clone()),
            _ => None,
        })
        .collect()
}
