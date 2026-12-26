//! What happens when a command the person ran is over.
//!
//! The engine's shell runs the command and writes what the model is to
//! read about it. The session shows what it prints. What is left waits in a
//! task the session tracks: the note goes into the engine's conversation
//! and, as the engine keeps it there, to the saved chats. Only then does
//! the session hear that the command is over, so the next question always
//! comes after the note.

use std::sync::Arc;
use std::time::Instant;

use acton_ai::conversation::Conversation;
use acton_ai::shell::Ending;
use acton_reactive::prelude::*;

use super::state::EntryId;
use super::turn::{Guided, Saving, scrubbed, without};
use crate::library::TurnRecord;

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
    guided: Option<Guided>,
    note: Option<String>,
    over: Over,
) {
    if let (Some(conversation), Some(note)) = (conversation, note) {
        noted(&conversation, saving.as_ref(), &note).await;
        if let Some(guided) = &guided {
            guided.look_again().await;
        }
    }
    session.send(over).await;
}

/// Puts something the person did not say into the conversation, for the
/// next question, and saves it with the chat if the chat is saved.
pub(super) async fn noted(conversation: &Conversation, saving: Option<&Saving>, note: &str) {
    // A command can print anything, a token of the app's own sign-in
    // among it. A chat that is saved does not keep one, so its model is not
    // given one either.
    let tokens = match saving {
        Some(saving) => saving.tokens().await,
        None => Vec::new(),
    };
    let before = conversation.history().len();
    let note = without(note, &tokens).unwrap_or_else(|| note.to_owned());
    conversation.note(note).await;
    // The conversation takes the note in its own time. This is behind it
    // in its line.
    if let Err(error) = conversation.sync().await {
        tracing::warn!(%error, "the history was read before it had the note");
    }
    let Some(saving) = saving else {
        return;
    };
    let asked: Vec<_> = conversation
        .history()
        .into_iter()
        .skip(before)
        .map(|message| scrubbed(message, &tokens))
        .collect();
    if asked.is_empty() {
        return;
    }
    let record = TurnRecord {
        asked,
        again: false,
        compactions: Vec::new(),
        answered: Vec::new(),
        note: None,
    };
    saving
        .chat
        .turn_ended(Arc::clone(&saving.prompt), record)
        .await;
}
