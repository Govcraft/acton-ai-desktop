//! The one place where the app's saved chats meet the engine's store.
//!
//! Everything the library asks of the store is written here, and so is
//! everything it reads from an answer: the list, a chat's session with its
//! folder, a title and a deletion. So is the one thing the app does to the
//! file itself, which is the copy it takes before a newer engine changes
//! how the chats are kept.
//!
//! What is said in a chat is not here: the engine's session of the chat
//! saves it.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use acton_ai::memory::persistence::open_database;
use acton_ai::memory::{
    AlsoIn, ClaimSession, CreateSession, DeleteSession, ListChats, ListSessionSummaries,
    ListedChat, OpenIn, PersistenceConfig, PersistenceError, ReleaseSession, ResolveSession,
    SchemaState, SessionInfo, SessionSummary, SessionSummaryList, SetSessionTitle, schema_state,
    session_entries,
};
use acton_ai::types::{AgentId, ConversationId};
use acton_reactive::prelude::*;

use super::id::ChatId;
use super::place::Place;
use super::state::{Aside, Findable, Listed, Shared};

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

/// The request for the chats of every folder, with who has each of them
/// open. It claims none.
pub(super) const fn list() -> ListChats {
    ListChats { project: None }
}

/// The request for the sessions alone, for [`empty`].
pub(super) const fn sessions() -> ListSessionSummaries {
    ListSessionSummaries
}

/// Whether nothing was ever said in a chat and nobody named it.
///
/// Such a chat is made with each engine, because the engine's session
/// saves into one that is there. It is not listed, and it is gone once it
/// is left.
const fn is_empty(messages: usize, title: Option<&String>) -> bool {
    messages == 0 && title.is_none()
}

/// Whether nothing was ever said in this session. See [`is_empty`].
pub(super) const fn says_nothing(session: &SessionInfo) -> bool {
    is_empty(session.message_count, session.title.as_ref())
}

/// The sessions of the store as the chats in the list. One the app did not
/// make is not among them, so it can never be deleted here, and neither is
/// a chat with nothing in it.
pub(super) fn listed(chats: Vec<ListedChat>) -> Vec<Listed> {
    let shown = chats.iter().map(|chat| (chat.session.clone(), chat.open));
    let mut listed = entries(shown);
    let mut found_by: HashMap<ChatId, Findable> = chats
        .into_iter()
        .filter_map(|chat| Some((ChatId::of_session(&chat.session.name)?, chat.session.into())))
        .collect();
    for chat in &mut listed {
        chat.findable = found_by.remove(&chat.id).unwrap_or_default();
    }
    listed
}

/// The same of each session and who had it open when the store looked.
fn entries(chats: impl IntoIterator<Item = (SessionSummary, OpenIn)>) -> Vec<Listed> {
    let (mut sessions, open): (Vec<_>, Vec<_>) = chats
        .into_iter()
        .map(|(session, open)| {
            let elsewhere = (open == OpenIn::Elsewhere).then(|| session.name.clone());
            (session, elsewhere)
        })
        .unzip();
    let elsewhere: BTreeSet<String> = open.into_iter().flatten().collect();
    // A chat is only under one that is listed itself, so the others go first.
    sessions.retain(|session| {
        !is_empty(session.message_count, session.title.as_ref())
            && ChatId::of_session(&session.name).is_some()
    });
    session_entries(&sessions)
        .into_iter()
        .filter_map(|entry| {
            let under = entry.under.map(|now| now.name.as_str());
            Some(Listed {
                under: under.and_then(ChatId::of_session),
                elsewhere: elsewhere.contains(&entry.session.name),
                ..chat_of(entry.session)?
            })
        })
        .collect()
}

/// A session as a chat that stands by itself. `None` when the app did not
/// make it.
fn chat_of(session: &SessionSummary) -> Option<Listed> {
    let text = |text: &String| Arc::from(text.as_str());
    Some(Listed {
        id: ChatId::of_session(&session.name)?,
        conversation: session.conversation_id.clone(),
        title: session.title.as_ref().map(text),
        opening: session.opening.as_ref().map(text),
        latest: session.latest.as_ref().map(text),
        findable: Findable::default(),
        folder: session.project.as_ref().map(text),
        created: text(&session.created_at),
        last_active: text(&session.last_active),
        messages: session.message_count,
        set_aside: session.set_aside.as_ref().map(|mark| Aside {
            by: mark.by.clone(),
            at: text(&mark.at),
            before: text(&mark.before),
        }),
        under: None,
        elsewhere: false,
    })
}

/// The request for a chat's session. The session is named after the chat,
/// its messages are saved as `conversation`, and its folder is stored as it
/// is given.
///
/// It has no prompt: each engine tells the model what is true of the chat
/// as it is then, and nothing reads what was true when it was made.
pub(super) fn create(
    chat: &ChatId,
    conversation: ConversationId,
    folder: Option<&str>,
) -> CreateSession {
    let session =
        CreateSession::named(chat.to_string(), AgentId::new()).for_conversation(conversation);
    match folder {
        Some(folder) => session.in_project(folder),
        None => session,
    }
}

/// The chats that have nothing in them, from the store's answer to
/// [`sessions`]: what an app that did not close in order left behind, and the
/// new chats of the windows that are open.
pub(super) fn empty(answer: &SessionSummaryList) -> Vec<ChatId> {
    answer
        .result
        .iter()
        .flatten()
        .filter(|session| is_empty(session.message_count, session.title.as_ref()))
        .filter_map(|session| ChatId::of_session(&session.name))
        .collect()
}

/// The request that gives a chat a title, or takes it away with `None`.
/// The store trims it, and refuses one that is too long.
pub(super) fn title(chat: &ChatId, title: Option<&str>) -> SetSessionTitle {
    SetSessionTitle {
        name: chat.to_string(),
        title: title.map(str::to_owned),
    }
}

/// The request for a chat's session, by its name.
pub(super) fn named(chat: &ChatId) -> ResolveSession {
    ResolveSession {
        name: chat.to_string(),
    }
}

/// The request to claim a chat, so that nobody else opens it.
pub(super) fn claim(chat: &ChatId) -> ClaimSession {
    ClaimSession {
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
            "latest": "And back?",
            "title": "Trip to Lisbon",
        }))
        .expect("a session summary as the engine writes it")
    }

    #[test]
    fn only_a_session_named_as_a_chat_is_listed() {
        let chat = ChatId::new();
        let own = session(&chat.to_string());
        let conversation = own.conversation_id.clone();

        // A session of the command line tool in the same file.
        let chats = stand(vec![session("main"), own]);
        let [listed_chat] = &chats[..] else {
            panic!("only the app's own session is a chat: {chats:?}");
        };
        assert_eq!(listed_chat.id, chat);
        assert_eq!(listed_chat.conversation, conversation);
        assert_eq!(listed_chat.messages, 4);
        assert_eq!(listed_chat.title.as_deref(), Some("Trip to Lisbon"));
        assert_eq!(
            listed_chat.opening.as_deref(),
            Some("How do I get to Lisbon")
        );
        assert_eq!(listed_chat.latest.as_deref(), Some("And back?"));
        assert_eq!(listed_chat.folder.as_deref(), Some("/home/dana/project"));
        assert_eq!(listed_chat.under, None);
    }

    /// What `session` holds is an earlier version of `now`.
    fn set_aside(mut session: SessionSummary, now: &SessionSummary) -> SessionSummary {
        session.set_aside = Some(
            serde_json::from_value(serde_json::json!({
                "by": now.conversation_id,
                "at": "2026-12-25 10:05:00",
                "before": "And back?",
                "folded": true,
            }))
            .expect("a mark as the engine writes it"),
        );
        session
    }

    /// The chats of these sessions, which nobody has open.
    fn stand(sessions: Vec<SessionSummary>) -> Vec<Listed> {
        entries(
            sessions
                .into_iter()
                .map(|session| (session, OpenIn::Nowhere)),
        )
    }

    #[test]
    fn only_a_chat_that_somebody_else_has_is_open_elsewhere() {
        let chats = [
            OpenIn::Elsewhere,
            OpenIn::Here,
            OpenIn::Nowhere,
            // The store could not tell, so nothing is said.
            OpenIn::Unknown,
        ]
        .map(|open| (session(&ChatId::new().to_string()), open));
        let elsewhere: Vec<_> = entries(chats)
            .into_iter()
            .map(|chat| chat.elsewhere)
            .collect();
        assert_eq!(elsewhere, [true, false, false, false]);
    }

    #[test]
    fn an_earlier_version_is_under_the_chat_that_goes_on_if_that_is_listed() {
        let [first, second, now, alone] = std::array::from_fn(|_| ChatId::new());
        let going_on = session(&now.to_string());
        let before = set_aside(session(&second.to_string()), &going_on);
        let earliest = set_aside(session(&first.to_string()), &before);
        // Of the command line tool, so it is no chat here.
        let elsewhere = session("main");
        let of_elsewhere = set_aside(session(&alone.to_string()), &elsewhere);

        let chats = stand(vec![going_on, before, earliest, elsewhere, of_elsewhere]);
        let under: Vec<_> = chats.iter().map(|chat| (&chat.id, &chat.under)).collect();
        let top = Some(now.clone());
        assert_eq!(
            under,
            [
                (&now, &None),
                (&second, &top),
                (&first, &top),
                (&alone, &None)
            ]
        );
        let mark = chats[1].set_aside.as_ref().expect("it was set aside");
        assert_eq!(&*mark.before, "And back?");
    }

    #[test]
    fn a_chat_with_nothing_in_it_is_not_listed_until_it_is_named() {
        let chat = ChatId::new();
        let empty_one = |title: Option<&str>| {
            let mut session = session(&chat.to_string());
            session.message_count = 0;
            session.title = title.map(str::to_owned);
            session
        };
        assert_eq!(stand(vec![empty_one(None)]), []);
        assert_eq!(stand(vec![empty_one(Some("Trip to Lisbon"))]).len(), 1);

        let mut of_the_command = session("main");
        of_the_command.message_count = 0;
        of_the_command.title = None;
        let answer = SessionSummaryList {
            result: Ok(vec![
                session(&ChatId::new().to_string()),
                empty_one(None),
                of_the_command,
            ]),
        };
        assert_eq!(empty(&answer), [chat]);
    }

    #[test]
    fn a_chats_session_carries_its_folder_as_it_is_given() {
        let chat = ChatId::new();
        let conversation = ConversationId::new();
        let folder = Some("/home/dana/project");
        let made = create(&chat, conversation.clone(), folder);
        assert_eq!(made.name, chat.to_string());
        // The records of its turns are kept under the same name.
        assert_eq!(made.conversation, Some(conversation.clone()));
        assert_eq!(made.project.as_deref(), Some("/home/dana/project"));
        assert_eq!(made.system_prompt, None);
        // A chat whose model has no tools has no folder.
        assert_eq!(create(&chat, conversation, None).project, None);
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
