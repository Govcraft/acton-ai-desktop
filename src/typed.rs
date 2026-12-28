//! What the person typed in each saved chat, for finding it again.
//!
//! The engine keeps it ([`TypedMessages`]), as it does for the `acton-ai`
//! command: a file for each conversation, in a folder beside the saved
//! chats, with known keys and sign-in tokens taken out. It holds what the
//! person wrote, so only they can read it and no tool reaches the folder,
//! and it goes when the chat is deleted ([`crate::library`]). A chat that is
//! saved nowhere leaves nothing here either.
//!
//! What is here starts the engine's actor for the chat of one engine, and
//! tells it what the file of a chat has to begin with: the messages from
//! before the app kept any, and those of the conversation a chat went on
//! from. Which chats a search looks through is the engine's to say too
//! ([`acton_ai::input::chats_searched`]).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::input::{KeepTyped, OpenTyped, TypedMessages, sent_in};
use acton_ai::prelude::ActonAI;
use acton_ai::session::row::Row;
use acton_ai::types::ConversationId;
use acton_reactive::prelude::*;

use crate::library::OpenChat;

/// How long the engine gets to say what is in a chat's file. Nothing else
/// goes wrong when it takes longer: a file that was empty stays so until the
/// person sends something.
const WAIT: Duration = Duration::from_secs(5);

/// What was typed in other chats, in the order they were asked for, each
/// with its messages, the oldest first.
pub type Elsewhere = Arc<[(ConversationId, Vec<String>)]>;

/// Starts what keeps the typed messages for the chat that `ai` runs. `None`
/// for a chat that is saved nowhere.
pub async fn start(ai: &ActonAI, chat: Option<&OpenChat>) -> Option<ActorHandle> {
    let folder: PathBuf = chat?.typed()?;
    Some(TypedMessages::start(ai.runtime(), folder, ai.secret_source()).await)
}

/// The typed messages of one chat, for whoever hears what the person sends.
#[derive(Clone, Debug, Default)]
pub struct Typing {
    keeping: Option<Keeping>,
    /// See [`Self::before`].
    before: Arc<[Arc<str>]>,
}

#[derive(Clone, Debug)]
struct Keeping {
    typed: ActorHandle,
    /// The conversation the chat is saved as.
    conversation: ConversationId,
}

impl Typing {
    /// Of the chat that is saved as `conversation`. A file with nothing in
    /// it begins with what was typed in the conversation the chat went on
    /// from, or else with what the person sent in `rows`.
    pub(crate) async fn of(
        typed: &ActorHandle,
        conversation: &ConversationId,
        went_on_from: Option<&ConversationId>,
        rows: &[Row],
    ) -> Self {
        let mut open = OpenTyped::new(conversation.clone()).sent_before(sent_in(rows));
        if let Some(from) = went_on_from {
            open = open.went_on_from(from.clone());
        }
        let before = match typed.ask_with_timeout(open, WAIT).await {
            Ok(opened) => opened.result.map_err(|why| why.to_string()),
            Err(error) => Err(error.to_string()),
        };
        let before = before.unwrap_or_else(|why| {
            // Each message is tried on its own, and the engine logs it.
            tracing::warn!(%why, "it is not known what was typed in the chat");
            Vec::new()
        });
        Self {
            before: before.into_iter().map(Arc::from).collect(),
            keeping: Some(Keeping {
                typed: typed.clone(),
                conversation: conversation.clone(),
            }),
        }
    }

    /// What was typed in the chat before it was opened, the oldest first.
    /// Nothing where that is not known.
    pub(crate) fn before(&self) -> Arc<[Arc<str>]> {
        Arc::clone(&self.before)
    }

    /// The message that has `text` kept, and whom to send it to. `None`
    /// where nothing is kept.
    pub(crate) fn keeps(&self, text: &str) -> Option<(ActorHandle, KeepTyped)> {
        let Keeping {
            typed,
            conversation,
        } = self.keeping.as_ref()?;
        Some((typed.clone(), KeepTyped::new(conversation.clone(), text)))
    }

    /// Whom to ask for what was typed in other chats. `None` where nothing
    /// is kept.
    pub(crate) fn keeper(&self) -> Option<&ActorHandle> {
        self.keeping.as_ref().map(|keeping| &keeping.typed)
    }
}
