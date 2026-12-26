//! The web search of a setup file, through the real engine and the real
//! actors, with no window and nothing asked of the web.
//!
//! The search service is a small one of the test's own on this computer. It
//! answers the way a SearXNG server does.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

use acton_ai::tools::builtins::{LATEST_RELEASE_TOOL, WEB_SEARCH_TOOL};
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Consent, Intent};
use acton_ai_desktop::engine::{self, Opened};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_desktop::trust::{Folder, NoFolder};
use acton_ai_testkit::{MockServer, Round, tool_named};
use serde_json::json;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// What the service finds, whatever it is asked.
const FOUND: &str = r#"{"results":[
  {"title":"Release notes","url":"https://notes.example/1.0","content":"What is new."},
  {"title":"A forum","url":"https://forum.example/t/7","content":"Somebody asks."}
]}"#;

/// A search service that gives every request the same answer. It lasts
/// until the test's process ends.
struct Service {
    address: String,
    asked: mpsc::Receiver<String>,
}

impl Service {
    fn start(status: &'static str, body: &'static str) -> Fallible<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let address = format!("http://{}", listener.local_addr()?);
        let (heard, asked) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let Ok(line) = reply(stream, status, body) else {
                    continue;
                };
                if heard.send(line).is_err() {
                    return;
                }
            }
        });
        Ok(Self { address, asked })
    }

    /// The first line of every request so far.
    fn asked(&self) -> Vec<String> {
        self.asked.try_iter().collect()
    }
}

/// Reads one request, answers it, and gives its first line.
fn reply(mut stream: TcpStream, status: &str, body: &str) -> std::io::Result<String> {
    let mut lines = BufReader::new(stream.try_clone()?).lines();
    let first = lines.next().transpose()?.unwrap_or_default();
    for line in lines {
        if line?.is_empty() {
            break;
        }
    }
    write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )?;
    Ok(first)
}

/// A model that searches in every turn, a setup file, and a folder for the
/// tools.
struct Rig {
    model: MockServer,
    config: tempfile::TempDir,
    folder: tempfile::TempDir,
}

impl Rig {
    async fn start() -> Fallible<Self> {
        Ok(Self {
            model: MockServer::start_looping(vec![
                Round::tool_call(
                    "call_1",
                    WEB_SEARCH_TOOL,
                    json!({ "query": "release notes" }),
                ),
                Round::text("Done."),
            ])
            .await,
            config: tempfile::tempdir()?,
            folder: tempfile::tempdir()?,
        })
    }

    /// The engine on a setup file with `rest` after the model.
    async fn open_in(&self, folder: Folder, rest: &str) -> Fallible<Opened> {
        let file = self.config.path().join("config.toml");
        let text = format!(
            "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n\n{rest}",
            self.model.provider_toml("local", "model-a"),
        );
        std::fs::write(&file, text)?;
        let named = |problem: Problem| format!("{problem:?}");
        let setup = setup::read(&[Candidate {
            origin: Origin::Own,
            file,
        }])
        .map_err(named)?;
        Ok(
            engine::open_signed(Some(setup), &Remembered::default(), None, folder, None)
                .await
                .map_err(named)?,
        )
    }

    async fn open(&self, rest: &str) -> Fallible<Opened> {
        self.open_in(Ok(self.folder.path().to_owned()), rest).await
    }

    /// Whether the last request offered the model `tool`.
    fn offered(&self, tool: &str) -> Fallible<bool> {
        let request = self.model.requests().pop().ok_or("nothing was sent")?;
        Ok(tool_named(&request, tool).is_some())
    }
}

/// The section that names `service`.
fn section(service: &Service) -> String {
    format!(
        "[web_search]\nprovider = \"searxng\"\nbase_url = {:?}\n",
        service.address
    )
}

/// Asks once and waits for the answer.
async fn answered(bridge: &mut Bridge) -> Fallible<ChatView> {
    bridge.intents.send(Intent::Submit {
        text: "What is new?".to_owned(),
    });
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = bridge.feed.latest();
            if view.live.is_none() && view.settled.len() == 2 {
                return Ok(view);
            }
            if !bridge.feed.changed().await {
                return Err("the chat stopped before the answer".into());
            }
        }
    })
    .await?
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_goes_to_the_service_the_setup_names_and_its_pages_are_listed() -> Outcome {
    let service = Service::start("200 OK", FOUND)?;
    let rig = Rig::start().await?;
    let mut opened = rig.open(&section(&service)).await?;

    let view = answered(&mut opened.bridge).await?;

    let asked = service.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("/search?q=release+notes"), "{asked:?}");
    let answer = &view.settled[1];
    let [call] = answer.tools.as_ref() else {
        panic!("expected one call, got {:?}", answer.tools);
    };
    // A search changes nothing, so nobody is asked about it.
    assert_eq!(call.consent, Consent::NotAsked);
    // Neither page was opened, and the list says so.
    assert!(answer.sources.pages.is_empty(), "{:?}", answer.sources);
    assert_eq!(answer.sources.excerpts, 2);
    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_the_service_refuses_tells_the_person_what_to_do() -> Outcome {
    let service = Service::start("403 Forbidden", "{}")?;
    let rig = Rig::start().await?;
    let mut opened = rig.open(&section(&service)).await?;

    let view = answered(&mut opened.bridge).await?;

    let answer = &view.settled[1];
    assert!(answer.sources.is_empty());
    let hint = answer.tools[0].setup_hint().ok_or("nothing is said")?;
    assert!(hint.what.contains("SearXNG"), "{hint:?}");
    assert!(hint.fix.contains("settings.yml"), "{hint:?}");
    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_can_take_the_release_lookup_away() -> Outcome {
    let service = Service::start("200 OK", FOUND)?;
    for (rest, offered) in [("", true), ("latest_release = false\n", false)] {
        let rig = Rig::start().await?;
        let mut opened = rig.open(&format!("{}{rest}", section(&service))).await?;
        answered(&mut opened.bridge).await?;

        assert!(rig.offered(WEB_SEARCH_TOOL)?);
        assert_eq!(rig.offered(LATEST_RELEASE_TOOL)?, offered);
        opened.engine.shutdown().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_with_no_tools_does_not_search() -> Outcome {
    let service = Service::start("200 OK", FOUND)?;
    let rig = Rig::start().await?;
    let mut opened = rig.open_in(Err(NoFolder::Home), &section(&service)).await?;

    answered(&mut opened.bridge).await?;

    assert!(!rig.offered(WEB_SEARCH_TOOL)?);
    assert_eq!(service.asked(), Vec::<String>::new());
    opened.engine.shutdown().await?;
    Ok(())
}
