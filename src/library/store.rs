//! The one place where the app's saved chats meet the engine's store.
//!
//! Everything the library asks of the store is written here, and so is
//! everything it reads from an answer. The engine's store is gaining a
//! title, a folder and a note for each turn; when it has them, this is the
//! file that changes.

use std::sync::Arc;

use acton_ai::memory::{
    CreateSession, DeleteSession, PersistenceConfig, PersistenceError, SaveSessionTurn,
    SessionInfo, SessionTurn,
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

/// A session of the store as a chat in the list. `None` for a session the
/// app did not make: it is not shown, and so it can never be deleted here.
pub(super) fn listed(session: SessionInfo) -> Option<Listed> {
    let id = ChatId::of_session(&session.name)?;
    Some(Listed {
        id,
        conversation: session.conversation_id,
        title: None,
        opening: None,
        created: Arc::from(session.created_at),
        last_active: Arc::from(session.last_active),
        messages: session.message_count,
    })
}

/// The request for a chat's session. The session is named after the chat.
pub(super) fn create(chat: &ChatId, prompt: &str) -> CreateSession {
    CreateSession {
        name: chat.to_string(),
        agent_id: AgentId::new(),
        system_prompt: Some(prompt.to_owned()),
        metadata: None,
        project: None,
    }
}

/// The request that saves one turn, whole or not at all.
pub(super) fn save(conversation: ConversationId, turn: Turn) -> SaveSessionTurn {
    let Turn {
        chat,
        prompt: _,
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

    fn session(name: &str) -> SessionInfo {
        SessionInfo {
            name: name.to_owned(),
            conversation_id: ConversationId::new(),
            agent_id: AgentId::new(),
            system_prompt: None,
            created_at: "2026-12-25 10:00:00".to_owned(),
            last_active: "2026-12-25 10:05:00".to_owned(),
            message_count: 4,
            metadata: None,
            project: None,
            title: None,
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
            asked: vec![Message::user("hello")],
            compactions: Vec::new(),
            answered: Vec::new(),
        };

        let request = save(conversation.clone(), turn);
        assert_eq!(request.turn.session, chat.to_string());
        assert_eq!(request.turn.conversation_id, conversation);
        assert_eq!(request.turn.rows(), 1);

        assert_eq!(create(&chat, "Be brief.").name, chat.to_string());
        assert_eq!(delete(&chat).name, chat.to_string());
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
