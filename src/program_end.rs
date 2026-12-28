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
//! of a window: a front end hands it each engine it opens, and closes itself
//! when the end comes.
//!
//! Nothing is done in a signal handler. The handler is tokio's, which only
//! notes the signal, and a task on the workers does the rest.

use std::time::Duration;

use tokio::sync::watch;

use crate::engine::Engine;

/// How long the chats get to save what they have. A chat that can be saved
/// takes a moment. This passes only when the disk or the store is stuck.
const SAVES_WITHIN: Duration = Duration::from_secs(3);

/// How long the whole program may take to end once a signal came. After
/// that it ends without the parts that have not stopped.
///
/// Systems give a program between five seconds and a minute and a half
/// before they kill it. This stays under the shortest of them.
pub const ENDS_WITHIN: Duration = Duration::from_millis(4500);

/// Says when the program has to end, and which chats are still to save.
#[derive(Clone, Debug)]
pub struct ProgramEnd {
    /// Turns true once, and stays so.
    come: watch::Sender<bool>,
    /// Each open chat holds a receiver until it is saved, so this is closed
    /// when there is none left to wait for.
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

/// Saves the open chat of one engine when the program ends.
#[derive(Debug)]
pub struct Guard {
    come: watch::Receiver<bool>,
    saved: tokio::task::JoinHandle<()>,
}

impl Guard {
    /// Waits until the chat is saved, if the program is ending. Returns at
    /// once if it is not.
    ///
    /// Whoever stops the engine waits for this first. The chat then says
    /// that the app ended, not that the person left it.
    pub async fn saved(self) {
        if *self.come.borrow()
            && let Err(error) = self.saved.await
        {
            tracing::warn!(%error, "saving a chat as the program ends was interrupted");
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

    /// Has the chat of `engine` saved when the program ends, for as long as
    /// the engine runs. It follows the engine to a chat opened later.
    #[must_use]
    pub fn guard(&self, engine: &Engine, workers: &tokio::runtime::Handle) -> Guard {
        let mut come = self.come.subscribe();
        let mut standing = engine.standing();
        let open = self.open.subscribe();
        let saved = workers.spawn(async move {
            // Dropped when the chat is saved or its engine has stopped.
            let _open = open;
            let stopped = async { while standing.changed().await.is_ok() {} };
            let ends = tokio::select! {
                ends = come.wait_for(|come| *come) => ends.is_ok(),
                () = stopped => false,
            };
            if !ends {
                return;
            }
            let session = standing.borrow().open.session.clone();
            let left = session.cut_off(SAVES_WITHIN).await;
            if let Some(why) = &left.unsaved.why {
                tracing::warn!(%why, "the end of a chat is not saved");
            }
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
        match signals::Signals::listen() {
            Ok(signals) => drop(workers.spawn(end.ends_on(signals))),
            Err(error) => {
                tracing::warn!(%error, "the app cannot save an answer when the system ends it");
            }
        }
    }

    async fn ends_on(self, mut signals: signals::Signals) {
        let mut code = signals.next().await;
        tracing::info!(code, "the system ends the app");
        self.begin();
        tokio::select! {
            () = tokio::time::sleep(ENDS_WITHIN) => {
                tracing::warn!(?ENDS_WITHIN, "the app ends before everything has stopped");
            }
            again = signals.next() => code = again,
        }
        std::process::exit(code);
    }
}

/// The signals of a Unix system.
#[cfg(unix)]
mod signals {
    use tokio::signal::unix::{Signal, SignalKind, signal};

    /// What a program's exit code starts from when a signal ended it.
    const ENDED_BY: i32 = 128;

    /// The signals that end a program and that it listens to.
    pub(super) struct Signals {
        terminate: Signal,
        hang_up: Option<Signal>,
        interrupt: Option<Signal>,
    }

    impl Signals {
        pub(super) fn listen() -> std::io::Result<Self> {
            let ignored = std::fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|status| ignored(&status));
            // Listening to a signal takes back that it is ignored.
            let unless_ignored = |kind: SignalKind| {
                is_heard(ignored, kind.as_raw_value())
                    .then(|| signal(kind))
                    .transpose()
            };
            Ok(Self {
                terminate: signal(SignalKind::terminate())?,
                hang_up: unless_ignored(SignalKind::hangup())?,
                interrupt: unless_ignored(SignalKind::interrupt())?,
            })
        }

        /// Waits for the next signal and says with which code a program ends
        /// that it stopped.
        pub(super) async fn next(&mut self) -> i32 {
            let kind = tokio::select! {
                () = came(Some(&mut self.terminate)) => SignalKind::terminate(),
                () = came(self.hang_up.as_mut()) => SignalKind::hangup(),
                () = came(self.interrupt.as_mut()) => SignalKind::interrupt(),
            };
            ENDED_BY + kind.as_raw_value()
        }
    }

    async fn came(signal: Option<&mut Signal>) {
        let heard = match signal {
            Some(signal) => signal.recv().await,
            None => None,
        };
        if heard.is_none() {
            std::future::pending::<()>().await;
        }
    }

    /// The signals this program was started to ignore, one bit each, out of
    /// what Linux tells about a process.
    fn ignored(status: &str) -> Option<u64> {
        let bits = status
            .lines()
            .find_map(|line| line.strip_prefix("SigIgn:"))?;
        u64::from_str_radix(bits.trim(), 16).ok()
    }

    /// Whether to listen to a signal that a program can be started to
    /// ignore. `nohup` does that with the end of the terminal, and a shell
    /// with Ctrl+C for what it starts in the background. Where nothing says
    /// what is ignored, the signal keeps its usual effect.
    fn is_heard(ignored: Option<u64>, signal: i32) -> bool {
        let bit = u32::try_from(signal - 1)
            .ok()
            .and_then(|place| 1_u64.checked_shl(place));
        match (ignored, bit) {
            (Some(ignored), Some(bit)) => ignored & bit == 0,
            _ => false,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const HANG_UP: i32 = 1;
        const INTERRUPT: i32 = 2;

        #[test]
        fn what_a_program_was_started_to_ignore_is_left_ignored() {
            let under_nohup = "Name:\tapp\nSigBlk:\t0000000000000000\nSigIgn:\t0000000000001001\n";
            let ignored = ignored(under_nohup);
            assert_eq!(ignored, Some(0x1001));
            assert!(!is_heard(ignored, HANG_UP));
            assert!(is_heard(ignored, INTERRUPT));
        }

        #[test]
        fn a_signal_keeps_its_effect_where_nothing_says_what_is_ignored() {
            assert_eq!(ignored("Name:\tapp\n"), None);
            assert_eq!(ignored("SigIgn:\tnot a number\n"), None);
            assert!(!is_heard(None, HANG_UP));
        }
    }
}

/// Elsewhere only Ctrl+C in a console is known.
#[cfg(not(unix))]
mod signals {
    /// What a program ends with that Ctrl+C stopped.
    const INTERRUPTED: i32 = 130;

    pub(super) struct Signals;

    impl Signals {
        pub(super) fn listen() -> std::io::Result<Self> {
            Ok(Self)
        }

        pub(super) async fn next(&mut self) -> i32 {
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
            INTERRUPTED
        }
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
