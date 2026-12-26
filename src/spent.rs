//! What the engines of one run of the app have used, kept between them.
//!
//! A setup file caps a provider, and the app starts an engine for each new
//! chat, each other model and each other folder. An engine counts from
//! what it is started with, so a cap that each engine counted from nothing
//! would be a cap on one chat. The count is therefore handed from each
//! engine to the next.
//!
//! One actor owns it for as long as the app runs. An engine that stops
//! tells it what the engine used itself, and an engine that starts asks
//! what was used so far and starts its caps from there. A start that fails
//! changes nothing, so the next one is given the same count.
//!
//! The count is the engine's own type and its own arithmetic: tokens by
//! provider, which the next engine prices at its own rates. The app adds
//! nothing up by itself.
//!
//! It is kept in memory and ends with the app. A setup that names a ledger
//! file has the count in that file instead, across chats and restarts, and
//! an engine of such a setup is given nothing from here.

use std::time::Duration;

use acton_ai::accounting::{SpendCarried, UsageSnapshot};
use acton_ai::prelude::ActorHost;
use acton_reactive::prelude::runtime::sync::{oneshot, watch};
use acton_reactive::prelude::*;

/// What engines used, by provider, in the engine's own form: what the next
/// engine's caps start from.
pub type Spent = SpendCarried;

/// How long an engine waits to hear what was used so far. The keeper holds
/// one value and answers at once.
const WAIT: Duration = Duration::from_secs(2);

/// How long the keeper's actor gets to stop when the app closes.
const STOP_DEADLINE: Duration = Duration::from_secs(3);

/// What an engine used itself, apart from what it was started with.
///
/// The engine's account holds both, and its own hand-over adds them up.
/// The keeper adds what each engine used to what it holds, so it is told
/// of the engine's own part only, and nothing is counted twice.
#[must_use]
pub fn own(usage: &UsageSnapshot) -> Spent {
    let mut own = usage.clone();
    own.carried = Spent::new();
    own.to_carry()
}

/// `held` and what one more engine used.
#[must_use]
pub fn with(held: Spent, used: &Spent) -> Spent {
    let estimated = held.estimated || used.estimated;
    let mut all = used.providers.iter().fold(held, |all, (provider, usage)| {
        all.with_provider(provider.clone(), *usage)
    });
    all.estimated = estimated;
    all
}

/// An engine has stopped, and this is what it used itself.
#[acton_message]
struct Used(Spent);

/// Asks what the engines of this run have used so far.
#[acton_message]
struct SoFar;

/// The keeper's answer to [`SoFar`].
#[acton_message]
struct Standing(Spent);

impl Request for SoFar {
    type Response = Standing;
}

/// Owns what the engines of this run have used so far.
#[acton_actor]
struct Tally {
    spent: Spent,
}

fn configure(tally: &mut ManagedActor<Idle, Tally>) {
    tally.mutate_on_sync::<Used>(|actor, ctx| {
        let held = std::mem::take(&mut actor.model.spent);
        actor.model.spent = with(held, &ctx.message().0);
    });
    // Answered in the actor's own turn, so an engine that asks hears of
    // everything an engine that stopped before it has told.
    tally.mutate_on::<SoFar>(|actor, ctx| {
        let reply = ctx.reply_envelope();
        let standing = Standing(actor.model.spent.clone());
        Reply::pending(async move { reply.send(standing).await })
    });
}

/// Where the keeper's actor is.
#[derive(Clone, Debug)]
enum Whereabouts {
    /// It is starting.
    Starting,
    /// It runs.
    Running(ActorHandle),
    /// It did not start, or the app is closing.
    Gone,
}

/// An engine's way to the count of this run.
///
/// Both calls wait for the keeper's actor, so they are made by a task and
/// never by an actor while it handles a message.
#[derive(Clone, Debug)]
pub struct Keeper {
    whereabouts: watch::Receiver<Whereabouts>,
}

impl Keeper {
    async fn tally(&self) -> Option<ActorHandle> {
        let mut whereabouts = self.whereabouts.clone();
        let found = whereabouts
            .wait_for(|found| !matches!(found, Whereabouts::Starting))
            .await
            .ok()?;
        match &*found {
            Whereabouts::Running(tally) => Some(tally.clone()),
            Whereabouts::Starting | Whereabouts::Gone => None,
        }
    }

    /// What the engines of this run have used so far.
    ///
    /// Nothing when the keeper does not answer, as while the app closes:
    /// the engine that asks then counts from nothing, as every engine did
    /// before the count was kept.
    pub async fn so_far(&self) -> Spent {
        let Some(tally) = self.tally().await else {
            tracing::warn!("nothing keeps this run's count, so the caps start at nothing");
            return Spent::new();
        };
        match tally.ask_with_timeout(SoFar, WAIT).await {
            Ok(Standing(spent)) => spent,
            Err(error) => {
                tracing::warn!(%error, "this run's count was not told, so the caps start at nothing");
                Spent::new()
            }
        }
    }

    /// Tells the keeper what an engine that stopped used itself.
    pub async fn used(&self, used: Spent) {
        if used.is_empty() {
            return;
        }
        match self.tally().await {
            Some(tally) => tally.send(Used(used)).await,
            None => {
                tracing::warn!("nothing keeps this run's count, so an engine's use is not kept")
            }
        }
    }
}

/// Stops the keeper's actor when the app closes.
#[derive(Debug)]
pub struct Closing {
    close: oneshot::Sender<()>,
    closed: tokio::task::JoinHandle<()>,
}

impl Closing {
    /// Stops the actor and waits until it has stopped, or a few seconds if
    /// it has not. The count ends here.
    pub async fn close(self) {
        // The other end is gone only when the actor never started.
        let _ = self.close.send(());
        if tokio::time::timeout(STOP_DEADLINE, self.closed)
            .await
            .is_err()
        {
            tracing::warn!(?STOP_DEADLINE, "this run's count was still stopping");
        }
    }
}

/// Starts the keeper on the workers and returns at once.
#[must_use]
pub fn begin(workers: &tokio::runtime::Handle) -> (Keeper, Closing) {
    let (found, whereabouts) = watch::channel(Whereabouts::Starting);
    let (close, closing) = oneshot::channel();
    let closed = workers.spawn(run(found, closing));
    (Keeper { whereabouts }, Closing { close, closed })
}

/// The life of the keeper's actor: from the start of the app to its end.
async fn run(found: watch::Sender<Whereabouts>, closing: oneshot::Receiver<()>) {
    // The host's workers run the actor. It is kept until that has stopped.
    let (host, mut runtime) = match ActorHost::launch().await {
        Ok(started) => started,
        Err(error) => {
            tracing::warn!(%error, "the keeper of this run's count did not start");
            found.send_replace(Whereabouts::Gone);
            return;
        }
    };
    let mut tally = runtime.new_actor_with_name::<Tally>("spent".to_string());
    configure(&mut tally);
    found.send_replace(Whereabouts::Running(tally.start().await));
    // Nothing more to do until the app closes. An error means the other
    // end was dropped, which is as good a moment to stop.
    let _ = closing.await;
    found.send_replace(Whereabouts::Gone);
    if let Err(error) = runtime.shutdown_all().await {
        tracing::warn!(%error, "the keeper of this run's count did not stop cleanly");
    }
    drop(host);
}

#[cfg(test)]
mod tests {
    use acton_ai::messages::Usage;

    use super::*;

    fn tokens(input: u64, output: u64) -> Usage {
        Usage {
            input_tokens: input,
            output_tokens: output,
            ..Usage::default()
        }
    }

    /// An engine's account, read the way the engine writes it: what it
    /// used itself for `local`, and what it was started with.
    fn account(own: Usage, estimated_requests: u64, carried: &Spent) -> UsageSnapshot {
        serde_json::from_value(serde_json::json!({
            "totals": own,
            "requests": 1,
            "cost": null,
            "providers": {
                "local": {
                    "usage": own,
                    "requests": 1,
                    "estimated_requests": estimated_requests,
                    "cost": null,
                    "models": {},
                },
            },
            "budget": null,
            "estimated_requests": estimated_requests,
            "carried": carried,
        }))
        .expect("the engine's account of what it used")
    }

    #[test]
    fn an_engines_own_use_leaves_out_what_it_was_started_with() {
        let before = Spent::new()
            .with_provider("local", tokens(100, 10))
            .with_provider("plan", tokens(7, 3));
        let usage = account(tokens(40, 4), 0, &before);

        // The engine's own hand-over holds both.
        assert_eq!(
            usage.to_carry(),
            Spent::new()
                .with_provider("local", tokens(140, 14))
                .with_provider("plan", tokens(7, 3))
        );
        assert_eq!(
            own(&usage),
            Spent::new().with_provider("local", tokens(40, 4))
        );
    }

    #[test]
    fn what_each_engine_used_adds_up_by_provider() {
        let first = Spent::new().with_provider("local", tokens(100, 10));
        let second = Spent::new()
            .with_provider("local", tokens(40, 4))
            .with_provider("plan", tokens(7, 3));

        assert_eq!(
            with(with(Spent::new(), &first), &second),
            Spent::new()
                .with_provider("local", tokens(140, 14))
                .with_provider("plan", tokens(7, 3))
        );
    }

    #[test]
    fn the_keeper_and_the_engines_own_hand_over_agree() {
        // An engine that was given what the keeper held hands on the same
        // as the keeper holds once it is told of the engine's own use.
        let held = Spent::new().with_provider("local", tokens(100, 10));
        let usage = account(tokens(40, 4), 0, &held);

        assert_eq!(with(held, &own(&usage)), usage.to_carry());
    }

    #[test]
    fn an_estimate_anywhere_makes_the_whole_count_one() {
        let exact = Spent::new().with_provider("local", tokens(100, 10));
        let guessed = own(&account(tokens(40, 4), 1, &Spent::new()));
        assert!(guessed.estimated);

        assert!(with(exact.clone(), &guessed).estimated);
        assert!(with(guessed, &exact).estimated);
        assert!(!with(exact.clone(), &exact).estimated);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_engine_that_starts_hears_what_the_ones_before_it_used() {
        let (keeper, closing) = begin(&tokio::runtime::Handle::current());
        assert!(keeper.so_far().await.is_empty());

        keeper
            .used(Spent::new().with_provider("local", tokens(100, 10)))
            .await;
        keeper
            .used(Spent::new().with_provider("local", tokens(40, 4)))
            .await;

        // A start that fails asks and tells nothing: the next is told the
        // same.
        let expected = Spent::new().with_provider("local", tokens(140, 14));
        assert_eq!(keeper.so_far().await, expected);
        assert_eq!(keeper.so_far().await, expected);
        closing.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_keeper_that_has_closed_says_nothing_was_used() {
        let (keeper, closing) = begin(&tokio::runtime::Handle::current());
        keeper
            .used(Spent::new().with_provider("local", tokens(100, 10)))
            .await;
        closing.close().await;

        assert!(keeper.so_far().await.is_empty());
        // And telling it more does nothing, and does not wait.
        keeper
            .used(Spent::new().with_provider("local", tokens(1, 1)))
            .await;
    }
}
