//! What happens when a command the person ran is over.
//!
//! The engine's shell runs the command and writes what the model is to
//! read about it. The session shows what it prints. What is left waits in a
//! task the session tracks: the note goes into the engine's conversation
//! and, as the engine keeps it there, to the saved chats. Only then does
//! the session hear that the command is over, so the next question always
//! comes after the note.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use acton_ai::conversation::Conversation;
use acton_ai::shell::Ending;
use acton_reactive::prelude::*;

use super::back::{Done, Going, NotDone};
use super::keys::Keys;
use super::state::EntryId;
use super::turn::{Before, Guided, Saving};
use crate::copies::Copies;

/// A command that has ended, for the task that puts it on record and then
/// for the session.
#[acton_message]
pub(super) struct Over {
    /// The row it will be.
    pub(super) id: EntryId,
    /// How it ended.
    pub(super) ending: Ending,
    /// How many lines of its output the model is not given.
    pub(super) left_out: usize,
    /// When it ended.
    pub(super) at: Instant,
}

/// What came of putting files back.
#[acton_message]
pub(super) struct WentBack {
    /// The files, or why there are none to name.
    pub(super) result: Result<Done, NotDone>,
}

/// Gives the model `note`, saves it with the chat if the chat is saved,
/// and tells the session that the command is over.
///
/// The note is for the next question, so no model hears of it now. A
/// command that never started has none. One that did may have changed a
/// file that steers the model, so those are looked at again.
pub(super) async fn put_on_record(
    session: ActorHandle,
    conversation: Option<Conversation>,
    saving: Option<Saving>,
    keys: Option<Keys>,
    guided: Option<Guided>,
    note: Option<String>,
    over: Over,
) {
    if let (Some(conversation), Some(note)) = (conversation, note) {
        noted(&conversation, saving.as_ref(), keys.as_ref(), &note).await;
        if let Some(guided) = &guided {
            guided.look_again().await;
        }
    }
    session.send(over).await;
}

/// Puts files back as the person picked it, tells the model, and tells the
/// session what came of it.
///
/// One of the files may be one that steers the model, so those are looked
/// at again.
pub(super) async fn put_back(
    session: ActorHandle,
    copies: Copies,
    going: Going,
    conversation: Option<Conversation>,
    saving: Option<Saving>,
    keys: Option<Keys>,
    guided: Option<Guided>,
) {
    let result = match copies.put_back(&going).await {
        Ok(restored) => {
            let did = going.did;
            // It looks at the disk. The files are back whatever becomes of it.
            tokio::task::spawn_blocking(move || Done::of(did, restored, Path::exists))
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "what went back could not be looked at");
                    NotDone::Unknown
                })
        }
        Err(why) => Err(why),
    };
    let note = match &result {
        Ok(done) => done.note(&going.message),
        Err(not_done) => not_done.note(&going),
    };
    if let (Some(conversation), Some(note)) = (conversation, note) {
        noted(&conversation, saving.as_ref(), keys.as_ref(), &note).await;
        if let Some(guided) = &guided {
            guided.look_again().await;
        }
    }
    session.send(WentBack { result }).await;
}

/// Puts something the person did not say into the conversation, for the
/// next question, and saves it with the chat if the chat is saved.
///
/// A command can print anything, a key the engine uses among it. The model
/// is not given one, and a saved chat does not keep one.
pub(crate) async fn noted(
    conversation: &Conversation,
    saving: Option<&Saving>,
    keys: Option<&Keys>,
    note: &str,
) {
    let secrets = Keys::known(keys).await;
    let note = secrets
        .taken_out_of(note)
        .unwrap_or_else(|| note.to_owned());
    let before = Before::found(&conversation.history(), &[], note.as_str(), false);
    conversation.note(note).await;
    // The conversation takes the note in its own time. This is behind it
    // in its line.
    if let Err(error) = conversation.sync().await {
        tracing::warn!(%error, "the history was read before it had the note");
    }
    let Some(saving) = saving else {
        return;
    };
    if let Some(record) = before.left(&conversation.history(), &[], &[], None, &secrets) {
        saving
            .chat
            .turn_ended(Arc::clone(&saving.prompt), record)
            .await;
    }
}
