//! Cutting an actor off for real, for the tests of what goes on after that.
//!
//! A supervisor that cannot keep its worker running cancels itself, and
//! gets to none of its last words. So the actor under test is made one.

use std::fmt::Debug;
use std::time::Duration;

use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::runtime::time::timeout;
use acton_reactive::prelude::*;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

#[acton_actor]
struct Worker;

/// Starts an actor with the state that `sets` gives it, and cuts it off. It
/// has ended when this returns, and `before_stop` has not run.
pub(crate) async fn cut_off<S: Default + Debug + Send + 'static>(
    app: &mut ActorRuntime,
    sets: impl FnOnce(&mut S),
) -> anyhow::Result<()> {
    let config = ActorConfig::new_with_name("cut-off")?
        .with_supervision_strategy(SupervisionStrategy::OneForOne)
        .with_escalation(Escalation::StopSupervisor);
    let mut actor = app.new_supervisor_with_config::<S>(config);
    sets(&mut actor.model);
    let (last_words, had_them) = watch::channel(false);
    actor.before_stop(move |_| {
        last_words.send_replace(true);
        Reply::ready()
    });
    let actor = actor.start().await;
    let config = ActorConfig::for_supervised_child("worker", (*actor).clone(), None)?
        .with_restart_policy(RestartPolicy::Permanent)
        .with_restart_limiter(RestartLimiterConfig {
            max_restarts: 0,
            ..RestartLimiterConfig::default()
        });
    let mut worker = actor
        .supervise_with::<Worker, _>(app, config, |_| {})
        .await?;
    let running = timeout(PATIENCE, worker.wait_running()).await??;

    running.stop().await?;

    timeout(PATIENCE, actor.tracker().wait()).await?;
    anyhow::ensure!(!*had_them.borrow(), "it was to be cut off");
    Ok(())
}
