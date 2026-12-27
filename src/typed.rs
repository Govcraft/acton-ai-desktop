//! What the person typed in each saved chat, for finding it again.
//!
//! The engine keeps it ([`TypedMessages`]), as it does for the `acton-ai`
//! command: a file for each conversation, in a folder beside the saved
//! chats, with known keys and sign-in tokens taken out. It holds what the
//! person wrote, so only they can read it and no tool reaches the folder,
//! and it goes when the chat is deleted ([`crate::library`]). A chat that is
//! saved nowhere leaves nothing here either.
//!
//! What is here starts the engine's actor for the chat of one engine, says
//! which chats a search looks through ([`searched`]), and writes down what
//! the file of a chat has to begin with: the messages from before the app
//! kept any, and those of the conversation a chat went on from.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::input::{KeepTyped, OpenTyped, ReadTyped, TypedMessages};
use acton_ai::prelude::ActonAI;
use acton_ai::session::row::{Row, What};
use acton_ai::shell::MARK;
use acton_ai::types::ConversationId;
use acton_reactive::prelude::*;

use crate::library::{ChatId, Listed, OpenChat};

/// How long the engine gets to say what is in a chat's file. Nothing else
/// goes wrong when it takes longer: a file that was empty stays so until the
/// person sends something.
const WAIT: Duration = Duration::from_secs(5);

/// How many other chats a search looks through, as with the `acton-ai`
/// command: those that were used last.
const CHATS_SEARCHED: usize = 50;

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
        let open = OpenTyped::new(conversation.clone());
        let there = match typed.ask_with_timeout(open, WAIT).await {
            Ok(opened) => opened.result.map_err(|why| why.to_string()),
            Err(error) => Err(error.to_string()),
        };
        match there {
            Ok(there) if there.is_empty() => {
                let before = match went_on_from {
                    Some(from) => typed_in(typed, from).await,
                    None => Vec::new(),
                };
                let begins_with = if before.is_empty() {
                    sent_in(rows)
                } else {
                    before
                };
                for text in begins_with {
                    typed.send(KeepTyped::new(conversation.clone(), text)).await;
                }
            }
            Ok(_) => {}
            // Each message is tried on its own, and the engine logs it.
            Err(why) => tracing::warn!(%why, "it is not known what was typed in the chat"),
        }
        Self {
            keeping: Some(Keeping {
                typed: typed.clone(),
                conversation: conversation.clone(),
            }),
        }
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

/// What was typed in the conversation `from`.
async fn typed_in(typed: &ActorHandle, from: &ConversationId) -> Vec<String> {
    let read = ReadTyped::new(vec![from.clone()]);
    match typed.ask_with_timeout(read, WAIT).await {
        Ok(read) => read.typed.into_iter().flat_map(|(_, sent)| sent).collect(),
        Err(error) => {
            tracing::warn!(%error, "it is not known what was typed before the chat went back");
            Vec::new()
        }
    }
}

/// What the person sent in `rows`, the oldest first, the way they would type
/// it.
fn sent_in(rows: &[Row]) -> Vec<String> {
    let sent = rows.iter().flat_map(|row| match &row.what {
        What::Question(question) => vec![question.text.to_string()],
        What::Command(command) => vec![format!("{MARK}{}", command.command)],
        What::Answer(answer) => answer
            .added
            .iter()
            .map(|added| added.said.text.to_string())
            .collect(),
        _ => Vec::new(),
    });
    sent.filter(|text| !text.trim().is_empty()).collect()
}

/// The chats a search looks through beside the open one, the one used last
/// first: those whose tools work in `folder`, and those that have no folder.
/// `chats` are in that order already.
#[must_use]
pub fn searched<'a>(
    chats: &'a [Listed],
    open: Option<&ChatId>,
    folder: Option<&str>,
) -> Vec<&'a Listed> {
    chats
        .iter()
        .filter(|chat| open != Some(&chat.id))
        .filter(|chat| chat.folder.is_none() || chat.folder.as_deref() == folder)
        .take(CHATS_SEARCHED)
        .collect()
}

#[cfg(test)]
mod tests {
    use acton_ai::session::row::Question;

    use super::*;
    use crate::library::Findable;

    fn chat(folder: Option<&str>) -> Listed {
        let time: Arc<str> = Arc::from("2026-12-25 10:00:00");
        Listed {
            id: ChatId::new(),
            conversation: ConversationId::new(),
            title: None,
            opening: None,
            latest: None,
            findable: Findable::default(),
            folder: folder.map(Arc::from),
            created: Arc::clone(&time),
            last_active: time,
            messages: 2,
            set_aside: None,
            under: None,
            elsewhere: false,
        }
    }

    fn ids(chats: &[&Listed]) -> Vec<ChatId> {
        chats.iter().map(|chat| chat.id.clone()).collect()
    }

    #[test]
    fn a_search_looks_through_the_chats_of_the_project_and_those_of_none() {
        let chats = [
            chat(Some("/work/one")),
            chat(Some("/work/two")),
            chat(None),
            chat(Some("/work/one")),
        ];
        let [open, _, none, one] = &chats;
        let here = searched(&chats, Some(&open.id), Some("/work/one"));
        assert_eq!(ids(&here), ids(&[none, one]));
        let nowhere = searched(&chats, None, None);
        assert_eq!(ids(&nowhere), ids(&[none]));
    }

    #[test]
    fn a_search_looks_through_the_chats_used_last() {
        let chats: Vec<Listed> = (0..CHATS_SEARCHED + 2).map(|_| chat(None)).collect();
        let open = &chats[0].id;
        let found = searched(&chats, Some(open), None);
        assert_eq!(found.len(), CHATS_SEARCHED);
        assert_eq!(found[0].id, chats[1].id);
    }

    #[test]
    fn a_question_that_is_only_a_picture_has_nothing_to_find() {
        let rows = ["one", " ", "two"].map(|text| Row::new(What::Question(Question::new(text))));
        assert_eq!(sent_in(&rows), ["one", "two"]);
    }
}
