//! The rule about changes that an engine goes by while it runs.
//!
//! The engine's approval desk owns it. What the settings list is what every
//! engine beside a [`Home`](crate::home::Home) has in common, and an engine
//! that was launched with a stricter rule goes by its own. So the window
//! shows what the desk says and not what is listed.

use acton_ai::approval::desk::Approvals;
use acton_ai::config::ApprovalMode;
use acton_reactive::prelude::runtime::sync::CancellationToken;
use acton_reactive::prelude::*;
use tokio::sync::watch;

use super::Changes;

/// What the desk of one engine rules by now, and each change to it.
#[derive(Clone, Debug)]
pub struct Rule(watch::Receiver<ApprovalMode>);

/// What happens to a call that can change something, from now on.
#[acton_message]
pub(crate) struct Ruled(pub(crate) Changes);

impl Rule {
    /// The rule of the desk that `approvals` opened. `None` before the
    /// engine has started, and once it has stopped.
    pub async fn of(approvals: &Approvals) -> Option<Self> {
        // The desk answers in its turn. So it has taken in by then what an
        // engine beside another one goes by, which it hears as it starts.
        approvals.mode().await?;
        approvals.watch_mode().map(Self)
    }

    /// The rule as it is now. A setup's list of tools is another matter: see
    /// [`Changes::with_list`].
    #[must_use]
    pub fn now(&self) -> Changes {
        Changes::under(*self.0.borrow())
    }

    /// Tells `actor` the rule as it is and each time it changes, in a task
    /// of its own that ends with the engine or once the actor is `stopping`.
    pub(crate) fn tell(mut self, actor: &ActorHandle, stopping: CancellationToken) {
        let to = actor.clone();
        drop(actor.tracker().spawn(async move {
            let telling = async {
                loop {
                    let ruled = Changes::under(*self.0.borrow_and_update());
                    to.send(Ruled(ruled)).await;
                    if self.0.changed().await.is_err() {
                        return;
                    }
                }
            };
            tokio::select! {
                biased;
                () = stopping.cancelled() => {}
                () = telling => {}
            }
        }));
    }
}
