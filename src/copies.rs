//! A copy of each file a chat's tools change, as it was before.
//!
//! The engine makes the copies ([`KeptFiles`]), as it does for the
//! `acton-ai` command, before `write_file` or `edit_file` changes a file,
//! and forgets those of the oldest turns once all of them take more room
//! than the setup gives them. They are in a folder beside the saved chats,
//! under the name of the conversation a chat is saved as, and go when the
//! chat is deleted ([`crate::library`]).
//!
//! A copy holds what was in the file, keys included: cleaned, it could not
//! be put back. So only its owner can read it and no tool reaches the
//! folder. A chat that is saved nowhere leaves no copies either.
//!
//! What a command changes is not kept, because nobody knows beforehand
//! which files that will be. The engine counts such calls.

use std::sync::Arc;
use std::time::Duration;

use acton_ai::kept_files::{
    CopyKept, KeepFilesOf, KeepTurnFiles, KeptFiles, KeptFilesConfig, LetGoOfFiles, ListChanges,
    PutBack, Restored, TurnChanges, TurnFiles,
};
use acton_ai::prelude::ActonAI;
use acton_ai::types::{ConversationId, TurnId};
use acton_reactive::prelude::*;

use crate::chat::{Going, NotDone};
use crate::library::{CopiesPlace, OpenChat};

/// How long the engine gets to answer about the copies. A question waits
/// for it, so it may not be long.
const WAIT: Duration = Duration::from_secs(5);

/// How long it gets to read or write many files, which the person waits
/// for.
const WAIT_FOR_FILES: Duration = Duration::from_mins(1);

/// The copies of the files one chat's tools change.
#[derive(Clone, Debug)]
pub struct Copies {
    kept: ActorHandle,
    /// Held for as long as copies may be made, so that no other window
    /// deletes the chat and leaves the last of them behind.
    chat: OpenChat,
}

impl Copies {
    /// For the turns of `chat` that `ai` runs.
    ///
    /// `limit_mb` is the most all copies may take, 0 for no limit. `None`
    /// is returned where none are made: under a setup that wants none, in a
    /// chat that is saved nowhere, and when the engine cannot keep them. The
    /// chat goes on without, and what its turns change is then not known.
    pub async fn kept(
        ai: &ActonAI,
        chat: Option<&OpenChat>,
        limit_mb: Option<u64>,
    ) -> Option<Self> {
        let chat = chat?;
        let CopiesPlace { folder, chats } = chat.copies()?;
        let config = KeptFilesConfig::new(folder).with_limit_mb(limit_mb?);
        // Every chat of the app is saved in the one store. Named here, the
        // copies of a chat that was never saved go at the next start.
        let config = match chat.store().await {
            Some(store) => config.with_sessions_in(&store, chats),
            None => config,
        };
        let kept = KeptFiles::start(ai.runtime(), config).await;
        let keep = KeepFilesOf::new(chat.conversation().clone());
        let opened = match kept.ask_with_timeout(keep, WAIT).await {
            Ok(opened) => opened.result.map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        match opened {
            Ok(()) => Some(Self {
                kept,
                chat: chat.clone(),
            }),
            Err(why) => {
                tracing::warn!(%why, "no copies are made of the files this chat changes");
                None
            }
        }
    }

    /// What `turn` is given to have the files it changes copied, or why
    /// there will be no copies of them. The turn can go on without.
    ///
    /// The turn counts as running for as long as this is held.
    ///
    /// # Errors
    ///
    /// Says why when the engine cannot keep the turn's files, or does not
    /// answer in time.
    pub async fn of_turn(&self, turn: &TurnId) -> Result<TurnFiles, Arc<str>> {
        let begins = KeepTurnFiles::new(self.chat.conversation().clone(), turn.clone());
        self.kept
            .ask_with_timeout(begins, WAIT)
            .await
            .map_err(|error| Arc::from(error.to_string()))?
            .result
            .map_err(|error| Arc::from(error.to_string()))
    }

    /// What the turns of the chat changed, the oldest first, and how each
    /// file is now. A turn that is not there is one nobody kept: what it
    /// changed is not known.
    ///
    /// # Errors
    ///
    /// Says why when the engine cannot read its list, or does not answer
    /// in time.
    pub async fn changes(&self) -> Result<Vec<TurnChanges>, Arc<str>> {
        let list = ListChanges::new(self.chat.conversation().clone());
        self.kept
            .ask_with_timeout(list, WAIT_FOR_FILES)
            .await
            .map_err(|error| Arc::from(error.to_string()))?
            .result
            .map_err(|error| Arc::from(error.to_string()))
    }

    /// Puts files back, as the person picked it.
    ///
    /// # Errors
    ///
    /// Says why when nothing was tried. That is told apart from an engine
    /// that does not say in time what came of it: files may have gone back
    /// then, and looking at the changes once more shows it.
    pub async fn put_back(&self, going: &Going) -> Result<Restored, NotDone> {
        let back = PutBack::new(self.chat.conversation().clone(), going.before.clone());
        let back = going.also.iter().fold(back, PutBack::and);
        self.kept
            .ask_with_timeout(back, WAIT_FOR_FILES)
            .await
            .map_err(|error| unheard(&error))?
            .result
            .map_err(|error| NotDone::NotTried(Arc::from(error.to_string())))
    }

    /// Takes over the copies of `turns` from the conversation the chat was
    /// saved as before it went back to an earlier message.
    ///
    /// The chat goes on without them if that fails: it can still go back,
    /// and what those turns changed is then not known.
    pub async fn carry_over(&self, from: &ConversationId, turns: Vec<TurnId>) {
        let copy = CopyKept::new(from.clone(), self.chat.conversation().clone(), turns);
        let why = match self.kept.ask_with_timeout(copy, WAIT_FOR_FILES).await {
            Ok(copied) => match copied.result {
                Ok(_) => return,
                Err(error) => error.to_string(),
            },
            Err(error) => error.to_string(),
        };
        tracing::warn!(%why, "the copies of a chat's earlier turns were not taken over");
    }

    /// Lets go of the chat, for the engine that is about to stop. No turn of
    /// it runs any more.
    pub async fn let_go(self) {
        let Self { kept, chat } = self;
        let let_go = LetGoOfFiles::new(chat.conversation().clone());
        if let Err(error) = kept.ask_with_timeout(let_go, WAIT).await {
            tracing::warn!(%error, "the copies of a chat's files may still be held");
        }
    }
}

/// What no answer says about the files that were to go back. Only a request
/// that never reached the engine's actor is sure to have changed nothing.
fn unheard(error: &AskError) -> NotDone {
    match error {
        AskError::Undeliverable | AskError::Cancelled => {
            NotDone::NotTried(Arc::from(error.to_string()))
        }
        _ => {
            tracing::warn!(%error, "it is not known which files went back");
            NotDone::Unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_request_that_never_arrived_changed_nothing() {
        for error in [AskError::Undeliverable, AskError::Cancelled] {
            assert!(matches!(unheard(&error), NotDone::NotTried(_)));
        }
        let late = AskError::TimedOut {
            after: WAIT_FOR_FILES,
        };
        for error in [AskError::NoReply, late] {
            assert_eq!(unheard(&error), NotDone::Unknown);
        }
    }
}
