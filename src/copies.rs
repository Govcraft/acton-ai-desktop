//! A copy of each file a chat's tools change, as it was before.
//!
//! The engine makes the copies ([`KeptFiles`]), as it does for the
//! `acton-ai` command, before `write_file` or `edit_file` changes a file,
//! and forgets those of the oldest turns once all of them take more room
//! than the setup gives them. They are in a folder beside the saved chats,
//! under the name of the conversation a chat is saved as, and go when the
//! chat is deleted ([`crate::library`]). The engine's session of the chat
//! has them made, turn by turn. What is here starts the actor it asks.
//!
//! A copy holds what was in the file, keys included: cleaned, it could not
//! be put back. So only its owner can read it and no tool reaches the
//! folder. A chat that is saved nowhere leaves no copies either.
//!
//! What a command changes is not kept, because nobody knows beforehand
//! which files that will be. The engine counts such calls.

use acton_ai::kept_files::{KeptFiles, KeptFilesConfig};
use acton_ai::prelude::ActonAI;
use acton_reactive::prelude::*;

use crate::library::{CopiesPlace, OpenChat};

/// Starts what keeps the copies for the turns that `ai` runs, in the place
/// `chat` knows. It is the same one for every saved chat.
///
/// `limit_mb` is the most all copies may take, 0 for no limit. `None` is
/// returned where none are made: under a setup that wants none, and where
/// chats are saved nowhere. What their turns change is then not known.
pub async fn start(ai: &ActonAI, chat: &OpenChat, limit_mb: Option<u64>) -> Option<ActorHandle> {
    let CopiesPlace { folder, chats } = chat.copies()?;
    let config = KeptFilesConfig::new(folder).with_limit_mb(limit_mb?);
    // Every chat of the app is saved in the one store. Named here, the
    // copies of a chat that was never saved go at the next start.
    let config = match chat.store().await {
        Some(store) => config.with_sessions_in(&store, chats),
        None => config,
    };
    Some(KeptFiles::start(ai.runtime(), config).await)
}
