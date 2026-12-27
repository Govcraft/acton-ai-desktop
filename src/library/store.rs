//! The one place where the app's saved chats meet the engine's store.
//!
//! Everything the library asks of the store is written here, and so is
//! everything it reads from an answer: the list, a chat's session with
//! its folder, a turn, a title and a deletion. So is the one thing the app
//! does to the file itself, which is the copy it takes before a newer
//! engine changes how the chats are kept.
//!
//! The store keeps a note of the app's own with each turn: what the
//! window showed of the turn besides what was said. [`save`] is where a
//! note is written into a turn and [`notes`] is where the notes of a chat
//! are read. What a note says is [`super::note`]'s business.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use acton_ai::memory::persistence::open_database;
use acton_ai::memory::{
    AlsoIn, BranchSession, ConversationLoaded, CreateSession, DeleteSession, ListSessionSummaries,
    LoadConversation, LoadTurnNotes, PersistenceConfig, PersistenceError, ReleaseSession,
    ResolveSession, SaveSessionTurn, SchemaState, SessionBranch, SessionSummary,
    SessionSummaryList, SessionTurn, SetSessionTitle, TurnNote, schema_state,
};
use acton_ai::session::note::{self, Kept};
use acton_ai::types::{AgentId, ConversationId, TurnId};
use acton_reactive::prelude::*;

use super::id::ChatId;
use super::place::Place;
use super::state::{Aside, Branch, Listed, Noted, Shared, Turn, TurnRecord};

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
        set_aside: session.set_aside.map(|mark| Aside {
            by: mark.by,
            at: Arc::from(mark.at),
            before: Arc::from(mark.before),
            folded: mark.folded,
        }),
    })
}

/// The request for a chat's session. The session is named after the chat,
/// its messages are saved as `conversation`, and its folder is stored as it
/// is given.
pub(super) fn create(
    chat: &ChatId,
    conversation: ConversationId,
    prompt: &str,
    folder: Option<&str>,
) -> CreateSession {
    let session = CreateSession::named(chat.to_string(), AgentId::new())
        .for_conversation(conversation)
        .with_system_prompt(prompt);
    match folder {
        Some(folder) => session.in_project(folder),
        None => session,
    }
}

/// The request for everything the store holds of a conversation, for
/// counting its questions.
pub(super) const fn said(conversation: ConversationId) -> LoadConversation {
    LoadConversation {
        conversation_id: conversation,
    }
}

/// How many questions the store holds of a conversation, from its answer
/// to [`said`].
pub(super) fn questions(answer: &ConversationLoaded) -> Result<usize, Arc<str>> {
    answer
        .result
        .as_ref()
        .map(|said| note::questions(said))
        .map_err(why)
}

/// The request for the notes of a conversation's turns.
pub(super) const fn noted(conversation: ConversationId) -> LoadTurnNotes {
    LoadTurnNotes {
        conversation_id: conversation,
    }
}

/// The notes the store gave that this version of the app can read. One
/// it cannot read is left out, and its turn is drawn from its messages.
pub(super) fn notes(stored: Vec<TurnNote>) -> Vec<Kept> {
    stored
        .into_iter()
        .filter_map(|stored| note::read(&stored))
        .collect()
}

/// A turn's note as the store keeps it, for the question numbered
/// `question`.
///
/// The store keeps a note under the name of its turn. That is the
/// engine's own name where the engine gave one, and a new one for a turn
/// that ended before it did. `None` for a note the store would refuse
/// for its length: it would take the whole turn with it.
fn written(noted: &Noted, question: usize) -> Option<TurnNote> {
    let turn = noted
        .engine_turn
        .as_deref()
        .and_then(|turn| TurnId::parse(turn).ok())
        .unwrap_or_default();
    noted.note.for_turn(turn, question)
}

/// The request that saves one turn, whole or not at all.
///
/// `question` is which question of its chat the turn is, counted from 0.
/// With `None` the turn is saved without its note, because a note has to
/// say which question it belongs to.
pub(super) fn save(
    conversation: ConversationId,
    turn: Turn,
    question: Option<usize>,
) -> SaveSessionTurn {
    let Turn {
        chat,
        // Which conversation it goes into is the store's own word.
        conversation: _,
        prompt: _,
        folder: _,
        record:
            TurnRecord {
                asked,
                again: _,
                earlier: _,
                compactions,
                answered,
                note,
            },
    } = turn;
    let note = note
        .zip(question)
        .and_then(|(noted, question)| written(&noted, question));
    let turn = SessionTurn::new(chat.to_string(), conversation, asked, answered)
        .with_compactions(compactions);
    SaveSessionTurn {
        turn: match note {
            Some(note) => turn.with_note(note),
            None => turn,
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

/// The request that has a chat go on from an earlier message.
///
/// The chat that is set aside gets no title: the person's own stays with
/// the chat that goes on, and the mark says what the other one is.
pub(super) fn branch(branch: Branch) -> BranchSession {
    let Branch {
        chat,
        from: _,
        conversation,
        keep,
        holding,
        questions: _,
        notes,
        aside,
        before,
    } = branch;
    let (chat, aside) = (chat.to_string(), aside.to_string());
    BranchSession {
        branch: SessionBranch::new(chat, conversation, keep, holding, aside)
            .with_notes(notes)
            .before_message(&*before),
    }
}

/// The request for a chat's session, by its name.
pub(super) fn named(chat: &ChatId) -> ResolveSession {
    ResolveSession {
        name: chat.to_string(),
    }
}

/// The request to let go of a chat the store claimed.
pub(super) fn release(chat: &ChatId) -> ReleaseSession {
    ReleaseSession {
        name: chat.to_string(),
    }
}

/// Asks the store which chats hold some of the same messages as `chat`. A
/// session that is no chat of this app is left out.
pub(super) async fn shared(store: &ActorHandle, chat: ChatId) -> Result<Shared, Arc<str>> {
    let asked = AlsoIn {
        session: chat.to_string(),
    };
    let found = store
        .ask(asked)
        .await
        .map_err(|error| Arc::from(error.to_string()))?;
    let names = found.result.map_err(|error| why(&error))?;
    Ok(Shared {
        also_in: names
            .iter()
            .filter_map(|name| ChatId::of_session(name))
            .collect(),
        chat,
    })
}

/// The request that deletes a chat and everything in it.
pub(super) fn delete(chat: &ChatId) -> DeleteSession {
    DeleteSession {
        name: chat.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::memory::MAX_TURN_NOTE_BYTES;
    use acton_ai::messages::Message;

    use super::*;

    fn session(name: &str) -> SessionSummary {
        // The engine builds these itself, so a test reads one the way
        // the engine writes it down.
        serde_json::from_value(serde_json::json!({
            "name": name,
            "conversation_id": ConversationId::new(),
            "project": "/home/dana/project",
            "created_at": "2026-12-25 10:00:00",
            "last_active": "2026-12-25 10:05:00",
            "message_count": 4,
            "opening": "How do I get to Lisbon",
            "title": "Trip to Lisbon",
        }))
        .expect("a session summary as the engine writes it")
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
            conversation: conversation.clone(),
            prompt: Arc::from("Be brief."),
            folder: None,
            record: TurnRecord {
                asked: vec![Message::user("hello")],
                ..TurnRecord::default()
            },
        };

        let request = save(conversation.clone(), turn, Some(0));
        assert_eq!(request.turn.session, chat.to_string());
        assert_eq!(request.turn.conversation_id, conversation);
        assert_eq!(request.turn.rows(), 1);
        assert_eq!(request.turn.note, None);

        assert_eq!(delete(&chat).name, chat.to_string());
    }

    fn noted_turn(engine_turn: Option<&str>, note: note::Note) -> Turn {
        Turn {
            chat: ChatId::new(),
            conversation: ConversationId::new(),
            prompt: Arc::from("Be brief."),
            folder: None,
            record: TurnRecord {
                asked: vec![Message::user("hello")],
                note: Some(Box::new(Noted {
                    engine_turn: engine_turn.map(Arc::from),
                    note,
                })),
                ..TurnRecord::default()
            },
        }
    }

    fn stopped() -> note::Note {
        note::Note::ended(note::Ending::Stopped)
    }

    #[test]
    fn a_turns_note_is_saved_under_the_engines_name_for_the_turn_and_read_back() {
        let engine_turn = TurnId::new();
        let turn = noted_turn(Some(&engine_turn.to_string()), stopped());

        let request = save(ConversationId::new(), turn, Some(4));
        let stored = request.turn.note.expect("the turn has its note");
        assert_eq!(stored.turn_id, engine_turn);

        // As the store gives them back, with one that is no such note
        // among them.
        let other = TurnNote::new(TurnId::new(), "the tools ran fine");
        let read = notes(vec![other, stored]);
        assert_eq!(read, [Kept::new(4, engine_turn, stopped())]);
    }

    #[test]
    fn a_note_this_app_wrote_under_its_own_name_is_still_read() {
        // As the app saved a turn before the format moved to the engine.
        let turn = TurnId::new();
        let text = r#"{"app":"acton-ai-desktop","v":1,"turn":2,"ending":"stopped"}"#;
        let read = notes(vec![TurnNote::new(turn.clone(), text)]);
        assert_eq!(read, [Kept::new(2, turn, stopped())]);

        // And it is saved under the engine's name from here on, which the
        // command reads as well.
        let request = save(ConversationId::new(), noted_turn(None, stopped()), Some(2));
        let stored = request.turn.note.expect("the turn has its note");
        assert!(
            stored
                .text
                .starts_with(r#"{"app":"acton-ai","v":1,"turn":2"#)
        );
    }

    #[test]
    fn a_turn_the_engine_never_named_still_keeps_its_note() {
        // Stopped before the engine said which turn it was, or named in a
        // way that is no turn's name.
        for engine_turn in [None, Some("not a turn")] {
            let request = save(
                ConversationId::new(),
                noted_turn(engine_turn, stopped()),
                Some(0),
            );
            let stored = request.turn.note.expect("the turn has its note");
            assert!(stored.turn_id.to_string().starts_with("turn_"));
        }
    }

    #[test]
    fn a_turn_whose_question_is_not_numbered_is_saved_without_its_note() {
        let request = save(ConversationId::new(), noted_turn(None, stopped()), None);
        assert_eq!(request.turn.note, None);
        assert_eq!(request.turn.rows(), 1);
    }

    #[test]
    fn a_note_the_store_would_refuse_is_left_out_and_the_turn_is_saved() {
        // A note is cut to size before it gets here. One that was not
        // must not take the turn with it.
        let mut long = stopped();
        long.shown = Some("a".repeat(MAX_TURN_NOTE_BYTES + 1));

        let request = save(ConversationId::new(), noted_turn(None, long), Some(0));
        assert_eq!(request.turn.note, None);
        assert_eq!(request.turn.rows(), 1);
    }

    #[test]
    fn the_questions_of_a_chat_are_counted_over_what_the_store_holds() {
        let conversation = ConversationId::new();
        let loaded = ConversationLoaded {
            conversation_id: conversation.clone(),
            result: Ok(vec![
                Message::system("Be brief."),
                Message::user("one"),
                Message::assistant("First."),
                acton_ai::memory::summary_message("They asked for one."),
                Message::user("two"),
            ]),
        };
        assert_eq!(questions(&loaded), Ok(2));
        assert_eq!(said(conversation.clone()).conversation_id, conversation);
        assert_eq!(noted(conversation.clone()).conversation_id, conversation);
    }

    #[test]
    fn a_chats_session_carries_its_folder_as_it_is_given() {
        let chat = ChatId::new();
        let conversation = ConversationId::new();
        let folder = Some("/home/dana/project");
        let made = create(&chat, conversation.clone(), "Be brief.", folder);
        assert_eq!(made.name, chat.to_string());
        // The records of its turns are kept under the same name.
        assert_eq!(made.conversation, Some(conversation.clone()));
        assert_eq!(made.project.as_deref(), Some("/home/dana/project"));
        assert_eq!(made.system_prompt.as_deref(), Some("Be brief."));
        // A chat whose model has no tools has no folder.
        assert_eq!(create(&chat, conversation, "Be brief.", None).project, None);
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
