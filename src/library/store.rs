//! The one place where the app's saved chats meet the engine's store.
//!
//! Everything the library asks of the store is written here, and so is
//! everything it reads from an answer: the list, a chat's session with
//! its folder, a turn, a title and a deletion. So is the one thing the app
//! does to the file itself, which is the copy it takes before a newer
//! engine changes how the chats are kept.
//!
//! The store can keep a note of the app's own with each turn. Nothing is
//! written into it yet. When the app saves what the person saw of a turn
//! (the tools it called, its receipt), [`save`] is where the note is made
//! and the chat's reading is where it comes back.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use acton_ai::memory::persistence::open_database;
use acton_ai::memory::{
    CreateSession, DeleteSession, ListSessionSummaries, PersistenceConfig, PersistenceError,
    SaveSessionTurn, SchemaState, SessionSummary, SessionSummaryList, SessionTurn, SetSessionTitle,
    schema_state,
};
use acton_ai::types::{AgentId, ConversationId};

use super::id::ChatId;
use super::place::Place;
use super::state::{Listed, Turn};

/// Where the store opens its database.
pub(super) fn config(place: &Place) -> PersistenceConfig {
    match place {
        Place::File(file) => PersistenceConfig::new(file.to_string_lossy()),
        Place::Memory(_) => PersistenceConfig::in_memory(),
    }
}

/// Why the store could not do something, for showing.
pub(super) fn why(error: &PersistenceError) -> Arc<str> {
    Arc::from(error.to_string())
}

/// What opening the file would do to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Opening {
    /// Nothing the person could lose: the file is new, or this version of
    /// the engine wrote it.
    AsItIs,
    /// An older engine wrote it, at this version of its layout. Opening
    /// it changes the layout for good.
    Changes(u32),
}

/// Looks at the file without changing it, and says what opening it would
/// do.
///
/// A file a newer engine wrote is [`Opening::AsItIs`] here: the store
/// refuses to open it and changes nothing, and its own words say so.
///
/// # Errors
///
/// When the file is there and cannot be read. It is then not opened: a
/// file that cannot be looked at must not be taken for one with nothing
/// to lose.
pub(super) async fn opening(file: &Path) -> Result<Opening, Arc<str>> {
    let config = PersistenceConfig::new(file.to_string_lossy());
    match schema_state(&config).await {
        Ok(SchemaState::Behind { found }) => Ok(Opening::Changes(found)),
        Ok(_) => Ok(Opening::AsItIs),
        Err(error) => Err(why(&error)),
    }
}

/// Copies every chat in `file` into `copy`, which is there and empty.
///
/// The database writes the copy itself, so it is whole even when part of
/// the chats is still in the journal beside the file. `file` is read and
/// not changed.
///
/// # Errors
///
/// When the file cannot be opened or the copy cannot be written.
pub(super) async fn copy(file: &Path, copy: &Path) -> Result<(), Arc<str>> {
    let said = |error: &dyn std::fmt::Display| -> Arc<str> { Arc::from(error.to_string()) };
    let config = PersistenceConfig::new(file.to_string_lossy());
    let database = open_database(&config).await.map_err(|error| said(&error))?;
    let connection = database.connect().map_err(|error| said(&error))?;
    connection
        .execute("VACUUM INTO ?1", [copy.to_string_lossy().into_owned()])
        .await
        .map(drop)
        .map_err(|error| said(&error))
}

/// The request for the list of sessions, as a sidebar shows them.
pub(super) const fn list() -> ListSessionSummaries {
    ListSessionSummaries
}

/// A session of the store as a chat in the list. `None` for a session the
/// app did not make: it is not shown, and so it can never be deleted here.
pub(super) fn listed(session: SessionSummary) -> Option<Listed> {
    let id = ChatId::of_session(&session.name)?;
    Some(Listed {
        id,
        conversation: session.conversation_id,
        title: session.title.map(Arc::from),
        opening: session.opening.map(Arc::from),
        folder: session.project.map(Arc::from),
        created: Arc::from(session.created_at),
        last_active: Arc::from(session.last_active),
        messages: session.message_count,
    })
}

/// The request for a chat's session. The session is named after the chat,
/// and its folder is stored as it is given.
pub(super) fn create(chat: &ChatId, prompt: &str, folder: Option<&str>) -> CreateSession {
    CreateSession {
        name: chat.to_string(),
        agent_id: AgentId::new(),
        system_prompt: Some(prompt.to_owned()),
        metadata: None,
        project: folder.map(str::to_owned),
    }
}

/// The request that saves one turn, whole or not at all.
pub(super) fn save(conversation: ConversationId, turn: Turn) -> SaveSessionTurn {
    let Turn {
        chat,
        prompt: _,
        folder: _,
        asked,
        compactions,
        answered,
    } = turn;
    SaveSessionTurn {
        turn: SessionTurn {
            session: chat.to_string(),
            conversation_id: conversation,
            asked,
            compactions,
            answered,
            note: None,
        },
    }
}

/// The chats the store has, from its answer to [`list`]. `None` when it
/// could not list them.
pub(super) fn chats(answer: &SessionSummaryList) -> Option<HashSet<ChatId>> {
    let sessions = answer.result.as_ref().ok()?;
    Some(
        sessions
            .iter()
            .filter_map(|session| ChatId::of_session(&session.name))
            .collect(),
    )
}

/// The request that gives a chat a title, or takes it away with `None`.
/// The store trims it, and refuses one that is too long.
pub(super) fn title(chat: &ChatId, title: Option<&str>) -> SetSessionTitle {
    SetSessionTitle {
        name: chat.to_string(),
        title: title.map(str::to_owned),
    }
}

/// The request that deletes a chat and everything in it.
pub(super) fn delete(chat: &ChatId) -> DeleteSession {
    DeleteSession {
        name: chat.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::messages::Message;

    use super::*;

    fn session(name: &str) -> SessionSummary {
        SessionSummary {
            name: name.to_owned(),
            conversation_id: ConversationId::new(),
            project: Some("/home/dana/project".to_owned()),
            created_at: "2026-12-25 10:00:00".to_owned(),
            last_active: "2026-12-25 10:05:00".to_owned(),
            message_count: 4,
            opening: Some("How do I get to Lisbon".to_owned()),
            title: Some("Trip to Lisbon".to_owned()),
        }
    }

    #[test]
    fn only_a_session_named_as_a_chat_is_listed() {
        let chat = ChatId::new();
        let own = session(&chat.to_string());
        let conversation = own.conversation_id.clone();

        let listed_chat = listed(own).expect("the app's own session is a chat");
        assert_eq!(listed_chat.id, chat);
        assert_eq!(listed_chat.conversation, conversation);
        assert_eq!(listed_chat.messages, 4);
        assert_eq!(listed_chat.title.as_deref(), Some("Trip to Lisbon"));
        assert_eq!(
            listed_chat.opening.as_deref(),
            Some("How do I get to Lisbon")
        );
        assert_eq!(listed_chat.folder.as_deref(), Some("/home/dana/project"));

        // A session of the command line tool in the same file.
        assert_eq!(listed(session("main")), None);
    }

    #[test]
    fn a_turn_is_saved_under_its_chats_name_in_its_conversation() {
        let chat = ChatId::new();
        let conversation = ConversationId::new();
        let turn = Turn {
            chat: chat.clone(),
            prompt: Arc::from("Be brief."),
            folder: None,
            asked: vec![Message::user("hello")],
            compactions: Vec::new(),
            answered: Vec::new(),
        };

        let request = save(conversation.clone(), turn);
        assert_eq!(request.turn.session, chat.to_string());
        assert_eq!(request.turn.conversation_id, conversation);
        assert_eq!(request.turn.rows(), 1);
        assert_eq!(request.turn.note, None);

        assert_eq!(delete(&chat).name, chat.to_string());
    }

    #[test]
    fn a_chats_session_carries_its_folder_as_it_is_given() {
        let chat = ChatId::new();
        let made = create(&chat, "Be brief.", Some("/home/dana/project"));
        assert_eq!(made.name, chat.to_string());
        assert_eq!(made.project.as_deref(), Some("/home/dana/project"));
        assert_eq!(made.system_prompt.as_deref(), Some("Be brief."));
        // A chat whose model has no tools has no folder.
        assert_eq!(create(&chat, "Be brief.", None).project, None);
    }

    #[test]
    fn a_title_is_set_and_taken_away_under_the_chats_name() {
        let chat = ChatId::new();
        let set = title(&chat, Some("Trip to Lisbon"));
        assert_eq!(set.name, chat.to_string());
        assert_eq!(set.title.as_deref(), Some("Trip to Lisbon"));
        assert_eq!(title(&chat, None).title, None);
    }

    #[test]
    fn a_run_that_keeps_nothing_opens_no_file() {
        use super::super::place::Unsaved;

        assert!(config(&Place::Memory(Unsaved::Scripted)).is_in_memory());
        assert_eq!(
            config(&Place::File("/tmp/trial/chats.db".into())).db_path,
            "/tmp/trial/chats.db"
        );
    }
}
