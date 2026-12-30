//! The one bridge between the window and the actors.
//!
//! GPUI owns the main thread and everything drawn on it. The actors run on
//! their own workers. Exactly two things cross between them, one in each
//! direction, and neither side ever waits for the other:
//!
//! - [`Intents`] carries what the person did, in order, from the window to
//!   the actors. Sending never blocks the main thread.
//! - [`Feed`] carries the newest [`ChatView`] from the actors to the window.
//!   It holds only the latest one: when pieces of an answer arrive
//!   faster than the window draws, the window skips straight to the newest
//!   and no backlog builds up.

use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{oneshot, watch};

use crate::chat::{ChatView, Intent};

/// What travels from the window to the actors.
#[derive(Debug)]
pub enum Inbound {
    /// Something the person did.
    Intent(Intent),
    /// Everything before this is carried. Whoever holds the other end is
    /// told so.
    Reached(oneshot::Sender<()>),
    /// The app is closing. Nothing after this is carried.
    Closed,
}

/// The window's end for sending what the person did.
#[derive(Clone, Debug)]
pub struct Intents(mpsc::UnboundedSender<Inbound>);

impl Intents {
    /// Sends an intent. Returns at once.
    pub fn send(&self, intent: Intent) {
        self.deliver(Inbound::Intent(intent));
    }

    /// Waits until everything that was sent before this has been handed to
    /// the chat. `false` when the queue has ended, and nothing is any more.
    pub(crate) async fn carried(&self) -> bool {
        let (reached, told) = oneshot::channel();
        self.deliver(Inbound::Reached(reached));
        told.await.is_some()
    }

    /// Ends the queue: nothing sent after this is carried to the chat.
    pub(crate) fn close(&self) {
        self.deliver(Inbound::Closed);
    }

    fn deliver(&self, inbound: Inbound) {
        // An error means the actors have already stopped, and then there is
        // nobody left to tell.
        let _ = self.0.send(inbound);
    }
}

/// The actors' end for receiving what the person did.
pub type Inlet = mpsc::UnboundedReceiver<Inbound>;

/// The window's end for reading the conversation.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<ChatView>);

impl Feed {
    /// The conversation as it is now.
    #[must_use]
    pub fn latest(&mut self) -> ChatView {
        self.0.borrow_and_update().clone()
    }

    /// What the conversation is published on, for reading it beside a
    /// window.
    pub(crate) const fn published(&self) -> &watch::Receiver<ChatView> {
        &self.0
    }

    /// Waits until the conversation has changed since it was last read.
    /// Returns `false` once the actors have stopped and it never will again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// Both of the window's ends.
#[derive(Clone, Debug)]
pub struct Bridge {
    /// For sending what the person did.
    pub intents: Intents,
    /// For reading the conversation.
    pub feed: Feed,
}

/// Opens the bridge.
///
/// Returns the window's ends, and the actors' ends: where intents arrive and
/// where the conversation is published as it is drawn.
#[must_use]
pub fn open() -> (Bridge, Inlet, watch::Sender<ChatView>) {
    let (intents, inlet) = mpsc::unbounded_channel();
    let (publish, feed) = watch::channel(ChatView::default());
    (
        Bridge {
            intents: Intents(intents),
            feed: Feed(feed),
        },
        inlet,
        publish,
    )
}
