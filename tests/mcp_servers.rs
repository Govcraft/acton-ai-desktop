//! The MCP servers of a setup file, through the real engine and the real
//! actors, with no window.
//!
//! The server is a small program of the test's own, started by the engine
//! like any other. It writes a line to a file for each call it gets and for
//! its own start, so what ran, and where, is on the disk to be read.
#![cfg(unix)]

use std::path::PathBuf;
use std::time::Duration;

use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{Answer, ApprovalId, ChatView, Consent, Intent};
use acton_ai_desktop::engine::{self, Opened};
use acton_ai_desktop::servers::Whereabouts;
use acton_ai_desktop::settings::Listing;
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_desktop::trust::{Folder, NoFolder, Tools};
use acton_ai_testkit::{MockServer, Round, tool_named, tool_results};
use serde_json::json;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// The server's one tool, by the name the model calls it.
const TOOL: &str = "mcp__notes__add_note";

/// What the server answers a call with.
const ANSWER: &str = "The note is kept.";

/// An MCP server that offers one tool. Relative paths in it are paths in
/// the folder it was started in.
const SERVER: &str = r#"
echo started >> server.log
while read -r line; do
  id=${line#*\"id\":}
  id=${id%%[,\}]*}
  case $line in
    *'"method":"initialize"'*)
      version=${line#*\"protocolVersion\":\"}
      version=${version%%\"*}
      result='{"protocolVersion":"'$version'","capabilities":{"tools":{}},"serverInfo":{"name":"notes","version":"1.0.0"}}' ;;
    *'"method":"tools/list"'*)
      result='{"tools":[{"name":"add_note","description":"Keeps a note.","inputSchema":{"type":"object","properties":{"text":{"type":"string"}}}}]}' ;;
    *'"method":"tools/call"'*)
      echo called >> server.log
      result='{"content":[{"type":"text","text":"The note is kept."}]}' ;;
    *) continue ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;

/// A model that calls the server's tool in every turn, a setup file, and a
/// folder for the tools.
struct Rig {
    model: MockServer,
    config: tempfile::TempDir,
    folder: tempfile::TempDir,
}

impl Rig {
    async fn start() -> Fallible<Self> {
        let rig = Self {
            model: MockServer::start_looping(vec![
                Round::tool_call("call_1", TOOL, json!({ "text": "buy milk" })),
                Round::text("Done."),
            ])
            .await,
            config: tempfile::tempdir()?,
            folder: tempfile::tempdir()?,
        };
        std::fs::write(rig.script(), SERVER)?;
        Ok(rig)
    }

    fn script(&self) -> PathBuf {
        self.config.path().join("server.sh")
    }

    /// The section that names the server.
    fn section(&self) -> String {
        format!(
            "[mcp_servers.notes]\ncommand = \"sh\"\nargs = [{:?}]\n",
            self.script()
        )
    }

    /// What the server wrote in the tools' folder, a line each.
    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.folder.path().join("server.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    async fn open(&self, rest: &str) -> Result<Opened, Problem> {
        self.open_in(Ok(self.folder.path().to_owned()), rest).await
    }

    /// The engine on a setup file with `rest` after the model.
    async fn open_in(&self, folder: Folder, rest: &str) -> Result<Opened, Problem> {
        let file = self.config.path().join("config.toml");
        let text = format!(
            "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n\n{rest}",
            self.model.provider_toml("local", "model-a"),
        );
        std::fs::write(&file, text).expect("the setup file is written");
        let setup = setup::read(&[Candidate {
            origin: Origin::Own,
            file,
        }])?;
        engine::open_signed(Some(setup), &Remembered::default(), None, folder, None).await
    }

    /// Whether the last request offered the model the server's tool.
    fn offered(&self) -> Fallible<bool> {
        let request = self.model.requests().pop().ok_or("nothing was sent")?;
        Ok(tool_named(&request, TOOL).is_some())
    }
}

async fn until(
    bridge: &mut Bridge,
    what: &str,
    seen: impl Fn(&ChatView) -> bool,
) -> Fallible<ChatView> {
    let waited = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = bridge.feed.latest();
            if seen(&view) {
                return Some(view);
            }
            if !bridge.feed.changed().await {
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

fn ask(bridge: &Bridge) {
    bridge.intents.send(Intent::Submit {
        text: "Keep a note.".to_owned(),
    });
}

/// The question that is up and takes an answer.
fn question(view: &ChatView) -> Option<ApprovalId> {
    view.live
        .iter()
        .flat_map(|live| live.tools.iter())
        .find_map(|tool| match &tool.consent {
            Consent::Asking {
                approval,
                open: true,
                ..
            } => Some(approval.clone()),
            _ => None,
        })
}

/// Waits for the question about the call and answers it.
async fn answer(bridge: &mut Bridge, answer: Answer) -> Fallible<ChatView> {
    let view = until(bridge, "the question", |view| question(view).is_some()).await?;
    let approval = question(&view).ok_or("no question")?;
    bridge.intents.send(Intent::Answer { approval, answer });
    settled(bridge, 1).await
}

async fn settled(bridge: &mut Bridge, turns: usize) -> Fallible<ChatView> {
    until(bridge, "the answer", |view| {
        view.live.is_none() && view.settled.len() == turns * 2
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_is_started_and_its_tool_runs_after_a_yes() -> Outcome {
    let rig = Rig::start().await?;
    let mut opened = rig
        .open(&rig.section())
        .await
        .map_err(|problem| format!("{problem:?}"))?;

    // It runs in the folder the tools work in, wherever the app was
    // started, and the window can name it and what it offers.
    assert_eq!(rig.log(), ["started"]);
    let [server] = opened.tools.servers() else {
        panic!("expected one server, got {:?}", opened.tools);
    };
    assert_eq!(&*server.name, "notes");
    assert_eq!(server.whereabouts, Whereabouts::Program("sh".into()));
    assert_eq!(server.own_names().collect::<Vec<_>>(), ["add_note"]);

    ask(&opened.bridge);
    until(&mut opened.bridge, "the question", |view| {
        question(view).is_some()
    })
    .await?;
    assert_eq!(rig.log(), ["started"], "it was called before the yes");

    let view = answer(&mut opened.bridge, Answer::Yes).await?;
    assert_eq!(rig.log(), ["started", "called"]);
    let [call] = view.settled[1].tools.as_ref() else {
        panic!("expected one call, got {:?}", view.settled[1].tools);
    };
    assert_eq!(&*call.name, TOOL);
    assert_eq!(call.consent, Consent::Allowed);
    // The model has the server's answer.
    let request = rig.model.requests().pop().ok_or("nothing was sent")?;
    assert!(
        tool_results(&request)
            .last()
            .is_some_and(|result| result.contains(ANSWER)),
        "{request}"
    );
    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_never_reaches_the_server() -> Outcome {
    let rig = Rig::start().await?;
    let mut opened = rig
        .open(&rig.section())
        .await
        .map_err(|problem| format!("{problem:?}"))?;

    ask(&opened.bridge);
    let view = answer(&mut opened.bridge, Answer::No).await?;

    assert_eq!(
        view.settled[1].tools[0].consent,
        Consent::Declined { words: None }
    );
    assert_eq!(rig.log(), ["started"]);
    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_that_refuses_changes_refuses_a_servers_calls() -> Outcome {
    let rig = Rig::start().await?;
    let mut opened = rig
        .open(&format!("[cli]\napproval = \"deny\"\n\n{}", rig.section()))
        .await
        .map_err(|problem| format!("{problem:?}"))?;

    ask(&opened.bridge);
    let view = settled(&mut opened.bridge, 1).await?;

    assert_eq!(view.settled[1].tools[0].consent, Consent::NotAsked);
    assert_eq!(rig.log(), ["started"]);
    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_with_no_tools_gets_no_server() -> Outcome {
    // Nobody is asked about a call where the model has no tools, so there
    // must be nothing it could call.
    let rig = Rig::start().await?;
    let elsewhere = rig.folder.path().join("server.log");
    let section = format!("{}cwd = {:?}\n", rig.section(), rig.folder.path());
    let mut opened = rig
        .open_in(Err(NoFolder::Home), &section)
        .await
        .map_err(|problem| format!("{problem:?}"))?;

    assert_eq!(opened.tools, Tools::Off(NoFolder::Home));
    ask(&opened.bridge);
    settled(&mut opened.bridge, 1).await?;

    assert!(!rig.offered()?);
    assert!(!elsewhere.exists(), "the server was started");
    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_goes_on_without_a_server_that_does_not_start_and_names_it() -> Outcome {
    let rig = Rig::start().await?;
    // One program is not there, and nobody listens at the address.
    let gone = "[mcp_servers.gone]\ncommand = \"/no/such/server\"\n\
                [mcp_servers.silent]\nurl = \"http://127.0.0.1:1/mcp?key=not-to-be-shown\"\n";

    let mut opened = rig
        .open(&format!("{}{gone}", rig.section()))
        .await
        .map_err(|problem| format!("{problem:?}"))?;

    // The one that works is there all the same.
    let names: Vec<&str> = opened.tools.servers().iter().map(|it| &*it.name).collect();
    assert_eq!(names, ["notes"]);
    let missing = opened.tools.missing().ok_or("two servers are missing")?;
    let names: Vec<&str> = missing.servers.iter().map(|it| &*it.name).collect();
    assert_eq!(names, ["gone", "silent"]);
    assert!(missing.servers.iter().all(|it| it.why.contains(&*it.name)));
    assert!(!format!("{missing:?}").contains("not-to-be-shown"));

    ask(&opened.bridge);
    answer(&mut opened.bridge, Answer::Yes).await?;
    assert_eq!(rig.log(), ["started", "called"]);
    assert!(rig.offered()?);
    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_window_is_shown_no_key_a_server_is_given() -> Outcome {
    let rig = Rig::start().await?;
    let opened = rig
        .open(&format!(
            "{}\n[mcp_servers.notes.env]\nNOTES_API_KEY = \"not-to-be-shown\"\n",
            rig.section()
        ))
        .await
        .map_err(|problem| format!("{problem:?}"))?;
    let mut feed = opened.engine.settings();
    let listed = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if view.listing == Listing::Listed || !feed.changed().await {
                return view;
            }
        }
    })
    .await?;

    assert_eq!(listed.listing, Listing::Listed);
    assert!(!format!("{listed:?}").contains("not-to-be-shown"));
    assert!(!format!("{:?}", opened.tools).contains("not-to-be-shown"));
    opened.engine.shutdown().await?;
    Ok(())
}
