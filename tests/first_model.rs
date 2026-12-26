//! Choosing a first model, from the server's list to a setup an engine
//! starts from. The server is the test's own and the file is in a folder
//! of the test's own. Nothing here draws a window.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use acton_ai::first_model::{CreateError, Provider, ServerAnswer};
use acton_ai_desktop::engine::{self, Opening, Source};
use acton_ai_desktop::first_model::{self, Asked, Bridge, Feed, Intent, View, Writing};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_desktop::trust::NoFolder;

/// How long a test waits for the actors before it fails.
const PATIENCE: Duration = Duration::from_secs(20);

/// A server that answers every request with a list of two models.
fn listing() -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = format!("http://{}/v1", listener.local_addr()?);
    std::thread::spawn(move || {
        let body = r#"{"data": [{"id": "first-model"}, {"id": "second-model"}]}"#;
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
                 connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    Ok(address)
}

/// The app's own file, in `folder`.
fn own(folder: &Path) -> PathBuf {
    folder.join("acton-ai-desktop").join("config.toml")
}

fn only(file: &Path) -> Vec<Candidate> {
    vec![Candidate {
        origin: Origin::Own,
        file: file.to_owned(),
    }]
}

async fn until(feed: &mut Feed, what: &str, wanted: impl Fn(&View) -> bool) -> View {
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
        Err(_) => panic!("timed out waiting until {what}"),
    }
}

/// Asks the server at `address` and says who serves the models it lists.
async fn listed(bridge: &mut Bridge, address: &str) -> anyhow::Result<(Provider, Vec<String>)> {
    bridge.intents.send(Intent::Ask(address.to_owned()));
    let view = until(&mut bridge.feed, "the server answered", |view| {
        matches!(view.server, Asked::Answered { .. })
    })
    .await;
    let Asked::Answered {
        server,
        answer: ServerAnswer::Models(models),
    } = view.server
    else {
        anyhow::bail!("the server gave no list");
    };
    let names = models.into_iter().map(|model| model.name).collect();
    Ok((Provider::Server(server), names))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chosen_model_becomes_the_setup_the_app_starts_from() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = own(folder.path());
    let workers = tokio::runtime::Handle::current();
    let refused = setup::read(&only(&file)).map(|setup| setup.source);
    let Err(Problem::NoFile { own: Some(own), .. }) = refused else {
        anyhow::bail!("nothing is set up yet: {refused:?}");
    };

    let mut bridge = first_model::begin(own, &workers);
    until(&mut bridge.feed, "the machine was looked at", |view| {
        view.machine.is_some() && !view.looking
    })
    .await;
    let (provider, models) = listed(&mut bridge, &listing()?).await?;
    assert_eq!(models, ["first-model", "second-model"]);
    assert!(!file.exists(), "asking a server writes nothing");
    bridge.intents.send(Intent::Use {
        provider,
        model: "second-model".to_owned(),
    });
    until(&mut bridge.feed, "the setup was written", |view| {
        view.writing == Writing::Done
    })
    .await;

    let written = std::fs::read_to_string(&file)?;
    assert!(written.starts_with("# The setup of acton-ai-desktop"));
    assert!(written.contains("second-model"));
    let source = Source::Files(only(&file));
    let Opening::Starting(starting) =
        engine::begin(source, Err(NoFolder::Home), &workers, None, None)
    else {
        anyhow::bail!("the app does not read what it wrote");
    };
    let opened = starting
        .engine
        .opened()
        .await
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_appeared_meanwhile_is_not_written_over() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = own(folder.path());
    let workers = tokio::runtime::Handle::current();
    let mut bridge = first_model::begin(file.clone(), &workers);
    let (provider, _) = listed(&mut bridge, &listing()?).await?;

    std::fs::create_dir_all(folder.path().join("acton-ai-desktop"))?;
    std::fs::write(&file, "# mine\n")?;
    bridge.intents.send(Intent::Use {
        provider,
        model: "first-model".to_owned(),
    });

    let view = until(&mut bridge.feed, "the choice was refused", |view| {
        matches!(view.writing, Writing::Failed(_))
    })
    .await;
    assert_eq!(
        view.writing,
        Writing::Failed(CreateError::AlreadyThere(file.clone()))
    );
    assert_eq!(std::fs::read_to_string(&file)?, "# mine\n");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_actors_stop_when_the_front_end_lets_go() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let Bridge { intents, mut feed } = first_model::begin(own(folder.path()), &workers);

    drop(intents);

    // The feed closes once the actor that published it is gone.
    let closing = async { while feed.changed().await {} };
    tokio::time::timeout(PATIENCE, closing).await?;
    Ok(())
}
