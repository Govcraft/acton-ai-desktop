//! The end of the program that nobody asked for in the window.
//!
//! A system that shuts down, a session that is logged out of and a terminal
//! that is closed all end a program with a signal. The desktop itself can
//! also go away first, and then the window is gone at once. In each case
//! the words a person has already seen have to be in the saved chat.
//!
//! [`ProgramEnd`] is what the parts of the app share about it. It says that
//! the end has come, and it knows of every chat that is open, so that the
//! end can wait until each of them has saved what it had. It knows nothing
//! of a window: a front end hands it each list of chats there is, and closes
//! itself when the end comes.
//!
//! Nothing is done in a signal handler. The handler is tokio's, which only
//! notes the signal, and a task on the workers does the rest.

use std::time::Duration;

use acton_ai::ending::{EndSignal, EndSignals};
use acton_reactive::prelude::runtime;
use tokio::sync::watch;

use crate::open_chats::OpenNow;

/// How long the chats get to save what they have. A chat that can be saved
/// takes a moment. This passes only when the disk or the store is stuck.
const SAVES_WITHIN: Duration = Duration::from_secs(3);

/// How long the whole program may take to end once a signal came. After
/// that it ends without the parts that have not stopped.
///
/// Systems give a program between five seconds and a minute and a half
/// before they kill it. This stays under the shortest of them.
pub const ENDS_WITHIN: Duration = Duration::from_millis(4500);

/// The signals that end the app. One it was started to ignore stays ignored.
const LISTENED_FOR: [EndSignal; 3] = [
    EndSignal::Terminate,
    EndSignal::HangUp,
    EndSignal::Interrupt,
];

/// Says when the program has to end, and which chats are still to save.
#[derive(Clone, Debug)]
pub struct ProgramEnd {
    /// Turns true once, and stays so.
    come: watch::Sender<bool>,
    /// Each list of chats holds a receiver until they are saved, so this is
    /// closed when there is none left to wait for.
    open: watch::Sender<()>,
}

impl Default for ProgramEnd {
    fn default() -> Self {
        Self {
            come: watch::Sender::new(false),
            open: watch::Sender::new(()),
        }
    }
}

/// Saves the open chats of one list when the program ends.
#[derive(Debug)]
pub struct Guard {
    come: watch::Receiver<bool>,
    saved: tokio::task::JoinHandle<()>,
}

impl Guard {
    /// Waits until the chats are saved, if the program is ending. Returns at
    /// once if it is not.
    ///
    /// Whoever stops the engine waits for this first. The chats then say
    /// that the app ended, not that the person left them.
    pub async fn saved(self) {
        if *self.come.borrow()
            && let Err(error) = self.saved.await
        {
            tracing::warn!(%error, "saving the chats as the program ends was interrupted");
        }
    }
}

impl ProgramEnd {
    /// Says that the program has to end. Every open chat stops what runs
    /// and saves it from here on.
    pub fn begin(&self) {
        self.come.send_replace(true);
    }

    /// Ends when the program has to end.
    pub async fn has_come(&self) {
        // It cannot fail while `self` holds the sender.
        let _ = self.come.subscribe().wait_for(|come| *come).await;
    }

    /// Has every one of these `chats` saved that is open when the program
    /// ends, for as long as somebody keeps their list. All of them are saved
    /// side by side, so that many take no longer than one.
    #[must_use]
    pub fn guard(
        &self,
        mut chats: runtime::sync::watch::Receiver<OpenNow>,
        workers: &tokio::runtime::Handle,
    ) -> Guard {
        let mut come = self.come.subscribe();
        let open = self.open.subscribe();
        let saved = workers.spawn(async move {
            // Dropped when the chats are saved or nobody keeps their list.
            let _open = open;
            let stopped = async { while chats.changed().await.is_ok() {} };
            let ends = tokio::select! {
                ends = come.wait_for(|come| *come) => ends.is_ok(),
                () = stopped => false,
            };
            if !ends {
                return;
            }
            let open = chats.borrow().chats.clone();
            let saving = open.into_iter().map(|one| async move {
                let left = one.chat.session().cut_off(SAVES_WITHIN).await;
                if let Some(why) = &left.unsaved.why {
                    tracing::warn!(%why, "the end of a chat is not saved");
                }
            });
            futures::future::join_all(saving).await;
        });
        Guard {
            come: self.come.subscribe(),
            saved,
        }
    }

    /// Says that the program has to end and waits until every open chat is
    /// saved, or has had its time.
    pub async fn save_all(&self) {
        self.begin();
        let patience = SAVES_WITHIN + Duration::from_millis(500);
        if tokio::time::timeout(patience, self.open.closed())
            .await
            .is_err()
        {
            tracing::warn!(?patience, "the program ends before a chat was saved");
        }
    }

    /// Listens from here on for the signals that end a program. The first
    /// one [begins](Self::begin) the end. The program then has
    /// [`ENDS_WITHIN`] to end in order, and a second signal ends it at once.
    pub fn listen(&self, workers: &tokio::runtime::Handle) {
        let end = self.clone();
        // Registering needs the runtime, and happens before this returns,
        // so no signal is missed after it.
        let _on_workers = workers.enter();
        let signals = EndSignals::listen(&LISTENED_FOR);
        drop(workers.spawn(end.ends_on(signals)));
    }

    async fn ends_on(self, mut signals: EndSignals) {
        let mut signal = signals.next().await;
        tracing::info!(?signal, "the system ends the app");
        self.begin();
        tokio::select! {
            () = tokio::time::sleep(ENDS_WITHIN) => {
                tracing::warn!(?ENDS_WITHIN, "the app ends before everything has stopped");
            }
            again = signals.next() => signal = again,
        }
        std::process::exit(signal.exit_code());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_end_that_came_before_somebody_asked_is_still_heard() {
        let end = ProgramEnd::default();
        end.clone().begin();
        tokio::time::timeout(SAVES_WITHIN, end.has_come())
            .await
            .expect("the end had come");
    }

    #[tokio::test]
    async fn with_no_chat_open_there_is_nothing_to_wait_for() {
        let end = ProgramEnd::default();
        tokio::time::timeout(Duration::from_millis(500), end.save_all())
            .await
            .expect("nothing was open");
    }

    #[test]
    fn the_chats_are_saved_well_before_the_program_is_ended() {
        assert!(SAVES_WITHIN + Duration::from_secs(1) <= ENDS_WITHIN);
        // The shortest time a system is known to give.
        assert!(ENDS_WITHIN < Duration::from_secs(5));
    }
}
