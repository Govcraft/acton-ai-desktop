//! The count against a setup's cap, from one engine of a run to the next.
//!
//! The app starts an engine for each new chat, and a cap that every engine
//! counted from nothing would be a cap on one chat. These tests start real
//! engines one after another, the way the window does, on a model server of
//! the test's own, and read each engine's caps as the window reads them.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::messages::Usage;
use acton_ai::session::note::TokenCap;
use acton_ai_desktop::bridge::{Bridge, Feed};
use acton_ai_desktop::chat::{ChatView, Ending, Intent};
use acton_ai_desktop::engine::{self, Carried, Opened, Opening, Shutdown, Source};
use acton_ai_desktop::library::{self, Place};
use acton_ai_desktop::settings;
use acton_ai_desktop::setup::{Candidate, Origin, Problem};
use acton_ai_desktop::spent::{self, Keeper, Spent};
use acton_ai_desktop::trust::started::StartedIn;
use acton_ai_desktop::trust::{Folder, NoFolder, Tools};
use acton_ai_testkit::{MockServer, Round};

/// How long a test waits for the actors before it fails.
const PATIENCE: Duration = Duration::from_secs(60);

/// What the server reports for each answer in most of these tests: thirty
/// tokens in and ten out.
const EACH: u64 = 40;

fn reporting() -> Round {
    Round::text("Hi.").with_usage(30, 10)
}

/// These tests are about the count, and the model gets no tools.
fn no_tools() -> Folder {
    Err(NoFolder::Home)
}

/// The app's own setup file: one model on `server`, capped at `cap`
/// tokens, with `budget` as further lines of the cap's own section.
fn setup(folder: &Path, server: &MockServer, cap: u64, budget: &str) -> std::io::Result<Source> {
    let file = folder.join("config.toml");
    std::fs::write(
        &file,
        format!(
            "default_provider = \"local\"\n\n{}\n[budget]\nallow_unpriced = true\n{budget}\n\
             [budget.provider_tokens]\nlocal = {cap}\n",
            server.provider_toml("local", "a-local-model")
        ),
    )?;
    Ok(Source::Files(vec![Candidate {
        origin: Origin::Own,
        file,
    }]))
}

/// Waits for an engine that is starting.
async fn opened(opening: Opening) -> anyhow::Result<Opened> {
    let Opening::Starting(starting) = opening else {
        anyhow::bail!("the setup was refused before an engine saw it");
    };
    starting
        .engine
        .opened()
        .await
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))
}

/// The first engine of a run, as the app starts it.
async fn first(source: &Source, spent: &Keeper) -> anyhow::Result<Opened> {
    let workers = tokio::runtime::Handle::current();
    opened(engine::begin(
        source.clone(),
        no_tools(),
        &workers,
        None,
        Some(spent),
    ))
    .await
}

/// The next engine, as the window starts it for a new chat: the one that
/// runs is stopped, and another is started in its place.
async fn next(previous: Opened, source: &Source) -> anyhow::Result<Opened> {
    let workers = tokio::runtime::Handle::current();
    opened(engine::reopen(
        Shutdown::new(previous.engine, workers),
        source.clone(),
        no_tools(),
        None,
    ))
    .await
}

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
        Err(_) => panic!("timed out waiting until {what}"),
    }
}

/// Asks once and waits for the turn to end, whichever way.
async fn ask(bridge: &mut Bridge, turns: usize) -> ChatView {
    bridge.intents.send(Intent::Submit {
        text: "Hello?".to_owned(),
    });
    until(&mut bridge.feed, "the turn ended", |view| {
        view.live.is_none() && view.settled.len() == turns * 2
    })
    .await
}

/// Where the setup's one provider stands in what the window was last told.
fn standing(view: &ChatView) -> Option<TokenCap> {
    view.caps.get("local").copied()
}

/// Where it stands as an engine starts, before anything is asked.
fn at_the_start(opened: &mut Opened) -> Option<TokenCap> {
    standing(&opened.bridge.feed.latest())
}

/// A first cap set in the second chat, on a setup that has none, counts
/// what the first chat used.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_cap_counts_the_chats_before_it() -> anyhow::Result<()> {
    let server = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    let source = setup(folder.path(), &server, 100, "")?;
    std::fs::write(
        folder.path().join("config.toml"),
        format!(
            "default_provider = \"local\"\n\n{}",
            server.provider_toml("local", "a-local-model")
        ),
    )?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());

    let mut chat = first(&source, &keeper).await?;
    assert_eq!(standing(&ask(&mut chat.bridge, 1).await), None);
    let mut chat = next(chat, &source).await?;
    // The page has nothing to change until the engine has listed it.
    let mut page = chat.engine.settings();
    tokio::time::timeout(PATIENCE, async {
        while page.latest().listing != settings::Listing::Listed {
            assert!(page.changed().await, "the settings closed before the list");
        }
    })
    .await?;
    chat.engine
        .settings_intents()
        .send(settings::Intent::Change {
            key: Arc::from("budget.provider_tokens.local"),
            written: Arc::from("100"),
            keep: settings::Keep::ThisRun,
        });
    let view = until(
        &mut chat.bridge.feed,
        "the cap is counted against",
        |view| standing(view).is_some(),
    )
    .await;
    assert_eq!(standing(&view), Some(TokenCap::exact(EACH, 100)));

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_chat_counts_on_from_where_the_last_one_stopped() -> anyhow::Result<()> {
    let server = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    let source = setup(folder.path(), &server, 100, "")?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
    let stands = |used| Some(TokenCap::exact(used, 100));

    // The first chat starts at nothing.
    let mut chat = first(&source, &keeper).await?;
    assert_eq!(at_the_start(&mut chat), stands(0));
    assert_eq!(standing(&ask(&mut chat.bridge, 1).await), stands(EACH));

    // A new chat is a new engine, and its cap starts where the first one
    // stopped: the picker says so before anything is asked.
    let mut chat = next(chat, &source).await?;
    assert_eq!(at_the_start(&mut chat), stands(EACH));
    assert_eq!(standing(&ask(&mut chat.bridge, 1).await), stands(2 * EACH));

    // The third one's request takes the count past the cap.
    let mut chat = next(chat, &source).await?;
    assert_eq!(at_the_start(&mut chat), stands(2 * EACH));
    assert_eq!(standing(&ask(&mut chat.bridge, 1).await), stands(3 * EACH));

    // So the fourth chat cannot ask at all: the engine refuses its first
    // request, and nothing is sent to the server.
    let mut chat = next(chat, &source).await?;
    assert_eq!(at_the_start(&mut chat), stands(3 * EACH));
    let sent = server.request_count();
    let view = ask(&mut chat.bridge, 1).await;
    let Ending::Failed(why) = &view.settled[1].ending else {
        anyhow::bail!("{:?}", view.settled[1].ending);
    };
    assert!(why.contains("token"), "{why}");
    assert_eq!(server.request_count(), sent);
    assert_eq!(standing(&view), stands(3 * EACH));

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// A saved chat of another folder takes the tools to its folder. What the
/// run used is counted on over the move, the chat keeps its folder, and
/// nothing waits in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_goes_on_in_its_own_folder_takes_the_count_along() -> anyhow::Result<()> {
    let server = MockServer::start_looping(vec![reporting()]).await;
    let home = tempfile::tempdir()?;
    let source = setup(home.path(), &server, 1_000, "")?;
    // A test program can't be the sandbox's second copy of the app.
    let config = home.path().join("config.toml");
    let written = std::fs::read_to_string(&config)?;
    std::fs::write(&config, format!("{written}\n[sandbox]\nenabled = false\n"))?;
    let workers = tokio::runtime::Handle::current();
    let (keeper, spending) = spent::begin(&workers);
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let stands = |used| Some(TokenCap::exact(used, 1_000));
    let (ledger, other) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let (ledger, other) = (ledger.path().canonicalize()?, other.path().canonicalize()?);
    let works_in = |opened: &Opened| match &opened.tools {
        Tools::On { folder, .. } => Some(folder.clone()),
        Tools::Off(_) => None,
    };

    // A chat in one folder, and then a new one in another.
    let mut chat = opened(engine::begin(
        source.clone(),
        Ok(ledger.clone()),
        &workers,
        Some(&library.shelf),
        Some(&keeper),
    ))
    .await?;
    assert_eq!(standing(&ask(&mut chat.bridge, 1).await), stands(EACH));
    let mut chat = opened(engine::reopen(
        Shutdown::new(chat.engine, workers.clone()),
        source.clone(),
        Ok(other.clone()),
        Some(&library.shelf),
    ))
    .await?;
    assert_eq!(works_in(&chat), Some(other.clone()));
    assert_eq!(standing(&ask(&mut chat.bridge, 1).await), stands(2 * EACH));

    // The first one is opened, which was started somewhere else.
    let mut chats = library.feed.clone();
    let listed = tokio::time::timeout(PATIENCE, async {
        loop {
            let listed = chats.latest().chats;
            let first = listed
                .iter()
                .find(|chat| chat.folder.as_deref() == ledger.to_str());
            if let Some(first) = first {
                return first.clone();
            }
            assert!(chats.changed().await, "the library closed before the list");
        }
    })
    .await?;
    let reopened = library
        .shelf
        .open(&listed)
        .await
        .map_err(|why| anyhow::anyhow!("{why:?}"))?;
    let started = StartedIn::of(reopened.chat.folder(), Some(&other));
    assert_eq!(started, StartedIn::Elsewhere(ledger.clone()));
    let mut chat = opened(engine::reopen_carrying(
        Shutdown::new(chat.engine, workers.clone()),
        source.clone(),
        engine::folder_here(started.elsewhere()),
        Carried::from(reopened),
    ))
    .await?;
    assert_eq!(works_in(&chat), Some(ledger.clone()));
    let view = chat.bridge.feed.latest();
    assert_eq!(view.settled.len(), 2);
    assert!(view.queue.is_empty());
    assert_eq!(standing(&view), stands(2 * EACH));
    assert_eq!(standing(&ask(&mut chat.bridge, 2).await), stands(3 * EACH));

    chat.engine.shutdown().await?;
    spending.close().await;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_started_apart_from_the_run_counts_from_nothing() -> anyhow::Result<()> {
    let server = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    let source = setup(folder.path(), &server, 100, "")?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());

    let mut chat = first(&source, &keeper).await?;
    ask(&mut chat.bridge, 1).await;
    chat.engine.shutdown().await?;

    // The count is in the keeper and nowhere else: an engine that is not
    // given the keeper knows nothing of it.
    let workers = tokio::runtime::Handle::current();
    let mut apart = opened(engine::begin(source, no_tools(), &workers, None, None)).await?;
    assert_eq!(at_the_start(&mut apart), Some(TokenCap::exact(0, 100)));
    apart.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_fails_leaves_the_count_for_the_next_one() -> anyhow::Result<()> {
    let server = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    let source = setup(folder.path(), &server, 100, "")?;
    let workers = tokio::runtime::Handle::current();
    let (keeper, closing) = spent::begin(&workers);

    let mut chat = first(&source, &keeper).await?;
    ask(&mut chat.bridge, 1).await;
    chat.engine.shutdown().await?;

    // A setup file that is not there: nothing starts.
    let missing = Source::Files(vec![Candidate {
        origin: Origin::Own,
        file: folder.path().join("missing.toml"),
    }]);
    assert!(matches!(
        engine::begin(missing, no_tools(), &workers, None, Some(&keeper)),
        Opening::Refused(Problem::NoFile { .. })
    ));
    // And one the engine refuses when it starts on it.
    let elsewhere = tempfile::tempdir()?;
    let refused = elsewhere.path().join("config.toml");
    std::fs::write(
        &refused,
        format!(
            "default_provider = \"gone\"\n\n{}",
            server.provider_toml("local", "a-local-model")
        ),
    )?;
    let refused = Source::Files(vec![Candidate {
        origin: Origin::Own,
        file: refused,
    }]);
    assert!(
        opened(engine::begin(
            refused,
            no_tools(),
            &workers,
            None,
            Some(&keeper)
        ))
        .await
        .is_err()
    );

    // The next engine that does start has the whole count.
    let mut chat = first(&source, &keeper).await?;
    assert_eq!(at_the_start(&mut chat), Some(TokenCap::exact(EACH, 100)));
    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_count_the_engine_estimated_is_still_an_estimate_in_the_next_chat() -> anyhow::Result<()>
{
    // This server says nothing about what a request used, as some do when
    // they stream. The engine counts such a request by its own estimate.
    let server = MockServer::start_looping(vec![Round::text("Hi.")]).await;
    let folder = tempfile::tempdir()?;
    let source = setup(folder.path(), &server, 1_000_000, "")?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());

    let mut chat = first(&source, &keeper).await?;
    assert_eq!(at_the_start(&mut chat), Some(TokenCap::exact(0, 1_000_000)));
    let after = standing(&ask(&mut chat.bridge, 1).await).expect("the provider is capped");
    assert!(after.used > 0);
    assert!(after.estimated, "{after:?}");

    // The next chat starts from the same count, and still says "about".
    let mut chat = next(chat, &source).await?;
    assert_eq!(at_the_start(&mut chat), Some(after));

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_was_stopped_is_counted_once_in_the_next_chat() -> anyhow::Result<()> {
    // An answer that arrives a word at a time, slowly enough to stop it.
    // The server reports no usage, so the engine estimates: the whole
    // question, and as much of the answer as had arrived.
    let words = "one two three four five six seven eight nine ten eleven twelve";
    let slowly = || Round::text_by_word(words).paced(Duration::from_millis(150));
    let folder = tempfile::tempdir()?;

    // What the whole answer counts for, from a run of its own.
    let whole = {
        let server = MockServer::start_looping(vec![slowly()]).await;
        let source = setup(folder.path(), &server, 1_000_000, "")?;
        let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
        let mut chat = first(&source, &keeper).await?;
        let whole = standing(&ask(&mut chat.bridge, 1).await).expect("the provider is capped");
        chat.engine.shutdown().await?;
        closing.close().await;
        whole.used
    };

    let server = MockServer::start_looping(vec![slowly()]).await;
    let source = setup(folder.path(), &server, 1_000_000, "")?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
    let mut chat = first(&source, &keeper).await?;
    chat.bridge.intents.send(Intent::Submit {
        text: "Hello?".to_owned(),
    });
    until(
        &mut chat.bridge.feed,
        "some of the answer arrived",
        |view| view.live.as_ref().is_some_and(|live| !live.text.is_empty()),
    )
    .await;
    chat.bridge.intents.send(Intent::Stop);
    let view = until(&mut chat.bridge.feed, "the turn was stopped", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await;
    assert_eq!(view.settled[1].ending, Ending::Stopped);

    // A new chat at once, while the provider may still be closing the
    // request: the engine that stops waits for that before it reads its
    // count.
    let mut chat = next(chat, &source).await?;
    let carried = at_the_start(&mut chat).expect("the provider is capped");
    assert!(carried.estimated, "{carried:?}");
    // The stopped request is in the count: its question, and the part of
    // the answer that arrived.
    assert!(carried.used > 0, "the stopped request was lost");
    assert!(carried.used <= whole, "{carried:?} of {whole}");
    // And it is in it once. The question is most of what a request this
    // short counts for, so twice the request would be more than the whole
    // answer counts for.
    assert!(carried.used * 2 > whole, "{carried:?} of {whole}");

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_with_a_ledger_counts_from_its_file_and_nothing_twice() -> anyhow::Result<()> {
    let server = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    let ledger = folder.path().join("spend.db");
    let kept_in_a_file = setup(
        folder.path(),
        &server,
        1_000_000,
        &format!("ledger = {:?}", ledger.to_string_lossy()),
    )?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
    let stands = |used| Some(TokenCap::exact(used, 1_000_000));

    let mut chat = first(&kept_in_a_file, &keeper).await?;
    assert_eq!(at_the_start(&mut chat), stands(0));
    assert_eq!(standing(&ask(&mut chat.bridge, 1).await), stands(EACH));

    // The file has the first chat's request, and the keeper has it too.
    // The second engine counts it once: from the file.
    let mut chat = next(chat, &kept_in_a_file).await?;
    assert_eq!(at_the_start(&mut chat), stands(EACH));
    assert_eq!(standing(&ask(&mut chat.bridge, 1).await), stands(2 * EACH));
    chat.engine.shutdown().await?;

    // The keeper was told of both, so a setup that stops naming the file
    // goes on from the same count.
    let used = Usage {
        input_tokens: 60,
        output_tokens: 20,
        ..Usage::default()
    };
    assert_eq!(
        keeper.so_far().await,
        Spent::new().with_provider("local", used)
    );
    let elsewhere = tempfile::tempdir()?;
    let kept_in_memory = setup(elsewhere.path(), &server, 1_000_000, "")?;
    let mut chat = first(&kept_in_memory, &keeper).await?;
    assert_eq!(at_the_start(&mut chat), stands(2 * EACH));

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}
