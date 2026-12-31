//! What a chat costs, through the real engine and the real actors, with
//! no window.
//!
//! The prices are the setup file's and the arithmetic is the engine's.
//! These tests start real engines one after another, the way the window
//! does for each new chat, on model servers of the test's own, and read
//! what the window is told: what each answer cost on its receipt, and what
//! the run has spent.
//!
//! The servers are on this machine, so a model without a price is one that
//! runs here: it shows no dollars and is not said to miss a price. No chat
//! here is saved, so no turn leaves a record. What an answer says of its
//! cost by the record is in `tests/turn_records.rs`.

use std::path::Path;
use std::time::Duration;

use acton_ai::session::note::{Bill, Cost, Dollars};
use acton_ai_desktop::bridge::{Bridge, Feed};
use acton_ai_desktop::chat::{ChatView, Ending, Intent};
use acton_ai_desktop::engine::{self, Opened, Opening, Shutdown, Source};
use acton_ai_desktop::setup::{Candidate, Origin};
use acton_ai_desktop::spent::{self, Keeper};
use acton_ai_desktop::trust::{Folder, NoFolder};
use acton_ai_testkit::{MockServer, Round};

/// How long a test waits for the actors before it fails.
const PATIENCE: Duration = Duration::from_secs(20);

/// The setup's prices for the model that has them: three dollars for a
/// million tokens in and fifteen for a million out.
const PRICES: &str = "input_per_mtok = 3.0\noutput_per_mtok = 15.0\n";

/// What each answer costs at those prices, in millionths of a dollar:
/// thirty thousand tokens in and ten thousand out.
const EACH: u64 = 240_000;

fn reporting() -> Round {
    Round::text("Hi.").with_usage(30_000, 10_000)
}

/// An answer from a server that does not say what it used.
fn silent() -> Round {
    Round::text("Hi.")
}

/// These tests are about the count, and the model gets no tools.
fn no_tools() -> Folder {
    Err(NoFolder::Home)
}

/// The app's own setup file: a model with prices on `priced`, one without
/// on `free` when there is one, and `budget` as the lines of the cap's
/// section, which is left out when there are none.
fn setup(
    folder: &Path,
    priced: &MockServer,
    free: Option<&MockServer>,
    budget: &str,
) -> std::io::Result<Source> {
    let file = folder.join("config.toml");
    std::fs::write(
        &file,
        format!(
            "default_provider = \"priced\"\n\n{}\n[providers.priced.pricing]\n{PRICES}\n{}\n{}",
            priced.provider_toml("priced", "a-priced-model"),
            free.map_or_else(String::new, |free| free
                .provider_toml("free", "a-model-here")),
            if budget.is_empty() {
                String::new()
            } else {
                format!("[budget]\n{budget}\n")
            },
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

/// Asks once and waits for the chat's turn number `turns` to end.
async fn ask(bridge: &mut Bridge, turns: usize) -> ChatView {
    bridge.intents.send(Intent::Submit {
        text: "Hello?".to_owned(),
    });
    until(&mut bridge.feed, "the turn ended", |view| {
        view.live.is_none() && view.settled.len() == turns * 2
    })
    .await
}

/// The bill on the receipt of the last answer.
fn billed(view: &ChatView) -> anyhow::Result<Bill> {
    let answer = view
        .settled
        .last()
        .ok_or_else(|| anyhow::anyhow!("no answer"))?;
    anyhow::ensure!(
        answer.ending == Ending::Complete,
        "the turn did not answer: {:?}",
        answer.ending
    );
    Ok(answer
        .receipt
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("an answer without a receipt"))?
        .bill)
}

/// What the window was last told the run has spent.
fn at_the_start(opened: &mut Opened) -> Option<Dollars> {
    opened.bridge.feed.latest().spend
}

#[tokio::test(flavor = "multi_thread")]
async fn each_answer_says_what_it_cost_and_the_runs_figure_goes_on_across_chats()
-> anyhow::Result<()> {
    let server = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    let source = setup(folder.path(), &server, None, "")?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
    let run = |spent| Some(Dollars::exact(spent, None));

    // Nothing asked yet in a run with no cap: no dollars, and no zero.
    let mut chat = first(&source, &keeper).await?;
    assert_eq!(at_the_start(&mut chat), None);
    // Every model that costs money has its price.
    assert!(
        chat.bridge.feed.latest().unpriced.is_empty(),
        "{:?}",
        chat.bridge.feed.latest().unpriced
    );

    // The receipt has the answer's own cost. With no cap to hold it
    // against, the run's total is the window's to show and is on no
    // receipt.
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(billed(&view)?, Bill::of(Cost::Micros(EACH), None));
    assert_eq!(view.spend, run(EACH));

    // The second answer cost what it cost, not what the chat has cost.
    let view = ask(&mut chat.bridge, 2).await;
    assert_eq!(billed(&view)?, Bill::of(Cost::Micros(EACH), None));
    assert_eq!(view.spend, run(2 * EACH));

    // A new chat is a new engine. The run's figure goes on from where the
    // last chat left it, and is there before anything is asked.
    let mut chat = next(chat, &source).await?;
    assert_eq!(at_the_start(&mut chat), run(2 * EACH));
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(billed(&view)?, Bill::of(Cost::Micros(EACH), None));
    assert_eq!(view.spend, run(3 * EACH));

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn against_a_spend_cap_each_receipt_says_where_the_cap_stands() -> anyhow::Result<()> {
    let server = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    let source = setup(folder.path(), &server, None, "total_usd = 0.60")?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
    let stands = |spent| Dollars::exact(spent, Some(600_000));

    // A cap stands at nothing before anything is asked, and says so.
    let mut chat = first(&source, &keeper).await?;
    assert_eq!(at_the_start(&mut chat), Some(stands(0)));

    // The answer's own cost, and beside it where the cap stood after it.
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(
        billed(&view)?,
        Bill::of(Cost::Micros(EACH), Some(stands(EACH)))
    );
    assert_eq!(view.spend, Some(stands(EACH)));

    // The cap counts on in the next chat.
    let mut chat = next(chat, &source).await?;
    assert_eq!(at_the_start(&mut chat), Some(stands(EACH)));
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(
        billed(&view)?,
        Bill::of(Cost::Micros(EACH), Some(stands(2 * EACH)))
    );

    // The third answer takes the count past the cap, and its receipt says
    // that the cap is reached.
    let view = ask(&mut chat.bridge, 2).await;
    let bill = billed(&view)?;
    assert_eq!(bill.spend, Some(stands(3 * EACH)));
    assert!(bill.spend.is_some_and(Dollars::reached));

    // So the engine refuses the next request, and nothing is sent.
    let sent = server.request_count();
    let view = ask(&mut chat.bridge, 3).await;
    assert!(
        matches!(view.settled[5].ending, Ending::Failed(_)),
        "{:?}",
        view.settled[5].ending
    );
    assert_eq!(server.request_count(), sent);
    assert_eq!(view.spend, Some(stands(3 * EACH)));

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_here_without_a_price_shows_no_dollars_and_keeps_the_runs_figure()
-> anyhow::Result<()> {
    let priced = MockServer::start_looping(vec![reporting()]).await;
    let free = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    let source = setup(folder.path(), &priced, Some(&free), "")?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());

    let mut chat = first(&source, &keeper).await?;
    // A model on this machine has no price and misses none.
    assert!(
        chat.bridge.feed.latest().unpriced.is_empty(),
        "{:?}",
        chat.bridge.feed.latest().unpriced
    );
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(billed(&view)?, Bill::of(Cost::Micros(EACH), None));
    assert_eq!(view.spend, Some(Dollars::exact(EACH, None)));

    // The model on this machine takes over. Its answer shows no dollars:
    // not a zero, and not a word about a price.
    chat.bridge.intents.send(Intent::AnswerWith {
        provider: "free".to_owned(),
        agreed: None,
    });
    let view = ask(&mut chat.bridge, 2).await;
    assert_eq!(free.request_count(), 1);
    assert_eq!(billed(&view)?, Bill::default());
    // What the run spent before is still what it spent, and the figure
    // says that the model without a price adds nothing to it.
    let stays = Some(Dollars::exact(EACH, None).partly());
    assert_eq!(view.spend, stays);

    // In the next chat too, before and after the priced model answers.
    let mut chat = next(chat, &source).await?;
    assert_eq!(at_the_start(&mut chat), stays);
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(billed(&view)?, Bill::of(Cost::Micros(EACH), None));
    assert_eq!(view.spend, Some(Dollars::exact(2 * EACH, None).partly()));

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_on_a_model_without_a_price_never_shows_a_zero() -> anyhow::Result<()> {
    let server = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    // The same setup with the prices left out.
    let file = folder.path().join("config.toml");
    std::fs::write(
        &file,
        format!(
            "default_provider = \"free\"\n\n{}\n",
            server.provider_toml("free", "a-model-here")
        ),
    )?;
    let source = Source::Files(vec![Candidate {
        origin: Origin::Own,
        file,
    }]);
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());

    let mut chat = first(&source, &keeper).await?;
    assert_eq!(at_the_start(&mut chat), None);
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(billed(&view)?, Bill::default());
    assert_eq!(view.spend, None);

    // Nor in the next chat, which is handed tokens and no dollars.
    let mut chat = next(chat, &source).await?;
    assert_eq!(at_the_start(&mut chat), None);
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(billed(&view)?, Bill::default());
    assert_eq!(view.spend, None);

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_whose_tokens_were_not_reported_is_not_shown_as_free() -> anyhow::Result<()> {
    let server = MockServer::start(vec![silent(), reporting()]).await;
    let folder = tempfile::tempdir()?;
    let source = setup(folder.path(), &server, None, "")?;
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());

    // The model has a price and its server reported no tokens. The
    // receipt says that, and not that the answer cost nothing.
    let mut chat = first(&source, &keeper).await?;
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(billed(&view)?, Bill::of(Cost::NotReported, None));
    // The run's figure counts the engine's estimate, and is about that.
    let run = view
        .spend
        .ok_or_else(|| anyhow::anyhow!("the estimate is in no figure"))?;
    assert!(run.estimated && run.spent > 0, "{run:?}");

    // An answer that was reported has its cost again.
    let view = ask(&mut chat.bridge, 2).await;
    assert_eq!(billed(&view)?, Bill::of(Cost::Micros(EACH), None));

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_another_provider_may_have_given_is_not_priced_at_the_first_ones_rates()
-> anyhow::Result<()> {
    // The one the turn is sent to does not answer, and its stand-in, at
    // a tenth of the price, does.
    let failing = MockServer::start_looping(vec![Round::server_error()]).await;
    let other = MockServer::start_looping(vec![reporting()]).await;
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("config.toml");
    std::fs::write(
        &file,
        format!(
            "default_provider = \"priced\"\n\n{}\nfailover = [\"other\"]\n\n\
             [providers.priced.pricing]\n{PRICES}\n{}\n[providers.other.pricing]\n\
             input_per_mtok = 0.3\noutput_per_mtok = 1.5\n",
            failing.provider_toml("priced", "a-priced-model"),
            other.provider_toml("other", "a-cheaper-model"),
        ),
    )?;
    let source = Source::Files(vec![Candidate {
        origin: Origin::Own,
        file,
    }]);
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());

    let mut chat = first(&source, &keeper).await?;
    let view = ask(&mut chat.bridge, 1).await;
    assert_eq!(other.request_count(), 1);
    // The chat is saved nowhere, so no record says which one answered, and
    // the receipt names no dollars. The run's figure is the engine's, at the
    // prices of the one that did.
    assert_eq!(billed(&view)?, Bill::default());
    assert_eq!(view.spend, Some(Dollars::exact(EACH / 10, None)));

    chat.engine.shutdown().await?;
    closing.close().await;
    Ok(())
}
