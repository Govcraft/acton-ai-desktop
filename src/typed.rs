//! What the person typed in each saved chat, for finding it again, and what
//! they had typed and not sent when the chat was closed.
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
//!
//! What stands in a chat's message box is kept beside that, by the same
//! actor and just as private ([`KeepUnsent`]). Whoever has the box says what
//! it holds, and need not know where that goes. Words in a chat in which
//! something was said are its conversation's. A chat in which nothing was
//! said is not saved, so its words have a place of their own
//! ([`TakeNewChat`]), and the next new chat has them. They go over to the
//! conversation with the first message ([`Typing::has_begun`]).
//!
//! Messages that wait for their turn were not sent either. The chat's front
//! knows of them, also while nobody shows the chat, and has them kept in
//! front of what stands in the box ([`with_waiting`]).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::input::{
    KeepTyped, KeepUnsent, LeaveNewChat, ListUnsent, OpenTyped, ReadUnsent, SavedUnsent,
    TakeNewChat, TypedMessages, Unsent, UnsentError, Waiting, sent_in,
};
use acton_ai::prelude::ActonAI;
use acton_ai::session::row::{Question, Row};
use acton_ai::types::{ConversationId, NewChatId};
use acton_reactive::prelude::*;

use crate::chat::EntryId;
use crate::library::OpenChat;

/// How long the engine gets to say what is in a chat's file. Nothing else
/// goes wrong when it takes longer: a file that was empty stays so until the
/// person sends something.
const WAIT: Duration = Duration::from_secs(5);

/// What was typed in other chats, in the order they were asked for, each
/// with its messages, the oldest first.
pub type Elsewhere = Arc<[(ConversationId, Vec<String>)]>;

/// Starts what keeps the typed messages for the chats that `ai` runs, in the
/// place `chat` knows. It is the same one for every saved chat. `None` where
/// chats are saved nowhere.
pub async fn start(ai: &ActonAI, chat: &OpenChat) -> Option<ActorHandle> {
    let folder: PathBuf = chat.typed()?;
    Some(TypedMessages::start(ai.runtime(), folder, ai.secret_source()).await)
}

/// The typed messages of one chat, for whoever hears what the person sends.
#[derive(Clone, Debug, Default)]
pub struct Typing {
    keeping: Option<Keeping>,
    /// See [`Self::before`].
    before: Arc<[Arc<str>]>,
    unsent: LeftUnsent,
}

/// What there was of unsent words as the chat was opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LeftUnsent {
    /// What was written in this chat and not sent when it was last open.
    /// Whoever shows the chat puts it into the message box, unless they
    /// brought something newer.
    pub here: Option<Arc<SavedUnsent>>,
    /// The other conversations that have some.
    pub elsewhere: Arc<[ConversationId]>,
    /// Why some could not be read or kept, in the engine's words.
    pub trouble: Option<Arc<str>>,
}

/// What was said in a chat by the time it is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    /// Something. The chat is its conversation from then on.
    Something,
    /// Nothing yet.
    Nothing,
    /// Nothing any more: the chat went back to before its first message,
    /// and is still open in front of the person.
    NothingAnyMore,
}

/// Something for the engine's actor to keep, or to let go of.
#[derive(Clone, Debug)]
pub(crate) enum ToKeep {
    /// A message the person sent.
    Typed(KeepTyped),
    /// What stands in the message box.
    Unsent(KeepUnsent),
    /// The place of a new chat that is one no more.
    Leave(LeaveNewChat),
}

impl ToKeep {
    /// Sends it to `keeper`. How the unsent words fared is told to `from`.
    pub(crate) async fn go(self, keeper: &ActorHandle, from: &ActorHandle) {
        match self {
            Self::Typed(typed) => keeper.send(typed).await,
            Self::Unsent(unsent) => {
                let to = from.create_envelope(Some(keeper.reply_address()));
                to.send(unsent).await;
            }
            Self::Leave(leave) => keeper.send(leave).await,
        }
    }
}

#[derive(Clone, Debug)]
struct Keeping {
    typed: ActorHandle,
    /// The conversation the chat is saved as.
    conversation: ConversationId,
    /// Where unsent words go until something is said.
    begins: Begins,
}

/// Where the unsent words of a chat go before something is said in it.
#[derive(Clone, Debug)]
enum Begins {
    /// Something was said before it was opened, so to its conversation.
    Said,
    /// To the place of a new chat.
    New(NewChatId),
    /// Nowhere: there was no place to be had.
    Nowhere,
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
        said: Said,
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
        let mut unsent = LeftUnsent::default();
        let begins = match said {
            Said::Something => {
                unsent.finds(read(typed, conversation).await);
                Begins::Said
            }
            Said::Nothing | Said::NothingAnyMore => match place(typed, said).await {
                Ok((id, found)) => {
                    unsent.finds(Ok(found));
                    id.map_or(Begins::Nowhere, Begins::New)
                }
                Err(why) => {
                    unsent.finds(Err(why));
                    Begins::Nowhere
                }
            },
        };
        match list(typed).await {
            Ok(mut all) => {
                // What the chat went on from has no words of its own: they
                // are in front of the person, and go along.
                all.retain(|one| one != conversation && Some(one) != went_on_from);
                unsent.elsewhere = all.into();
            }
            Err(why) => unsent.finds(Err(why)),
        }
        Self {
            before: before.into_iter().map(Arc::from).collect(),
            keeping: Some(Keeping {
                typed: typed.clone(),
                conversation: conversation.clone(),
                begins,
            }),
            unsent,
        }
    }

    /// What there was of unsent words as the chat was opened.
    pub(crate) const fn left_unsent(&self) -> &LeftUnsent {
        &self.unsent
    }

    /// The same for a chat that comes with the messages that are `waiting`
    /// in it. What is kept of the chat has those too, so without this they
    /// would be there twice.
    pub(crate) fn beside(mut self, waiting: &[Waiting<EntryId>]) -> Self {
        self.unsent.here = self.unsent.here.and_then(|saved| {
            let written = without_waiting(waiting, &saved.unsent);
            let left = !written.is_empty();
            left.then(|| Arc::new(SavedUnsent::new(written, saved.lost.clone())))
        });
        self
    }

    /// `unsent` kept for this chat, and who keeps it. An empty one takes
    /// away what was kept. `said` is whether something was said in the chat
    /// by now. `None` where nothing is kept.
    pub(crate) fn keeps_unsent(&self, said: bool, unsent: Unsent) -> Option<(ActorHandle, ToKeep)> {
        let keeping = self.keeping.as_ref()?;
        let keep = match &keeping.begins {
            Begins::New(id) if !said => KeepUnsent::new(id.clone(), unsent),
            Begins::Nowhere if !said => return None,
            _ => KeepUnsent::new(keeping.conversation.clone(), unsent),
        };
        Some((keeping.typed.clone(), ToKeep::Unsent(keep)))
    }

    /// Something was said in the chat for the first time. What it takes for
    /// the words in its message box, which are `unsent`, to be the
    /// conversation's from then on. `None` where nobody knows of any: what is
    /// kept of the new chat then stays, for the next new one.
    pub(crate) fn has_begun(&self, unsent: Option<Unsent>) -> Vec<(ActorHandle, ToKeep)> {
        let Some(keeping) = &self.keeping else {
            return Vec::new();
        };
        let mut goes = Vec::new();
        match &keeping.begins {
            Begins::Said => return goes,
            Begins::New(id) => {
                if unsent.is_some() {
                    goes.extend(self.keeps_unsent(false, Unsent::default()));
                }
                let leave = ToKeep::Leave(LeaveNewChat::new(id.clone()));
                goes.push((keeping.typed.clone(), leave));
            }
            Begins::Nowhere => {}
        }
        goes.extend(unsent.and_then(|unsent| self.keeps_unsent(true, unsent)));
        goes
    }

    /// What was typed in the chat before it was opened, the oldest first.
    /// Nothing where that is not known.
    pub(crate) fn before(&self) -> Arc<[Arc<str>]> {
        Arc::clone(&self.before)
    }

    /// The message that has `text` kept, and whom to send it to. `None`
    /// where nothing is kept.
    pub(crate) fn keeps(&self, text: &str) -> Option<(ActorHandle, ToKeep)> {
        let keeping = self.keeping.as_ref()?;
        let keep = KeepTyped::new(keeping.conversation.clone(), text);
        Some((keeping.typed.clone(), ToKeep::Typed(keep)))
    }

    /// Whom to ask for what was typed in other chats. `None` where nothing
    /// is kept.
    pub(crate) fn keeper(&self) -> Option<&ActorHandle> {
        self.keeping.as_ref().map(|keeping| &keeping.typed)
    }
}

/// What stands between two messages in one message box.
const BETWEEN: &str = "\n\n";

/// The text of a box that gets a message back while something else is
/// typed in it. Neither is lost.
#[must_use]
pub fn joined(back: &str, typed: &str) -> String {
    match (back.trim().is_empty(), typed.trim().is_empty()) {
        (_, true) => back.to_owned(),
        (true, false) => typed.to_owned(),
        (false, false) => format!("{back}{BETWEEN}{typed}"),
    }
}

/// Everything that was not sent, as one message box would hold it: the
/// messages that wait, with their pictures, and then what is `written` in the
/// box. That is how it is there again after the chat has closed, and nothing
/// of it is sent until the person sends it.
#[must_use]
pub fn with_waiting(waiting: &[Waiting<EntryId>], mut written: Unsent) -> Unsent {
    written.text = waiting
        .iter()
        .rfold(written.text, |after, message| joined(&message.text, &after));
    let said = waiting.iter().cloned().map(Question::from);
    let mut pictures: Vec<_> = said.flat_map(|said| said.attached()).collect();
    pictures.append(&mut written.pictures);
    written.pictures = pictures;
    written
}

/// What was `written` in the message box, where `kept` is that with the
/// messages that wait in front of it. All of `kept` where they are not what
/// it begins with: to have words twice is better than to lose some.
#[must_use]
pub fn without_waiting(waiting: &[Waiting<EntryId>], kept: &Unsent) -> Unsent {
    let ahead = with_waiting(waiting, Unsent::default());
    let behind = kept.text.strip_prefix(&ahead.text).and_then(|behind| {
        if behind.is_empty() || ahead.text.is_empty() {
            Some(behind)
        } else {
            behind.strip_prefix(BETWEEN)
        }
    });
    let mut written = kept.clone();
    if let Some(behind) = behind
        && kept.pictures.starts_with(&ahead.pictures)
    {
        written.text = behind.to_owned();
        written.pictures.drain(..ahead.pictures.len());
    }
    written
}

impl LeftUnsent {
    /// Takes in what was found of the chat's own words. The first trouble is
    /// the one that is told.
    fn finds(&mut self, found: Result<Option<SavedUnsent>, String>) {
        match found {
            Ok(Some(saved)) => self.here = Some(Arc::new(saved)),
            Ok(None) => {}
            Err(why) => {
                tracing::warn!(%why, "it is not known what was written and not sent");
                self.trouble.get_or_insert_with(|| Arc::from(why));
            }
        }
    }
}

/// Asks the engine's actor `typed`, and gives why there is no answer as
/// text.
async fn ask<R: Request, T>(
    typed: &ActorHandle,
    request: R,
    result: impl FnOnce(R::Response) -> Result<T, UnsentError>,
) -> Result<T, String> {
    match typed.ask_with_timeout(request, WAIT).await {
        Ok(answer) => result(answer).map_err(|why| why.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

/// The unsent words of `conversation`.
async fn read(
    typed: &ActorHandle,
    conversation: &ConversationId,
) -> Result<Option<SavedUnsent>, String> {
    let asked = ReadUnsent::new(conversation.clone());
    ask(typed, asked, |read| read.result).await
}

/// The conversations with unsent words.
async fn list(typed: &ActorHandle) -> Result<Vec<ConversationId>, String> {
    ask(typed, ListUnsent::new(), |listed| listed.result).await
}

/// A place for the words of a chat in which nothing was said, and what a
/// new chat before it left there.
///
/// A chat that is open already has its own words in its message box. What
/// another one left is not for it, so it leaves that alone and has no place
/// then.
async fn place(
    typed: &ActorHandle,
    said: Said,
) -> Result<(Option<NewChatId>, Option<SavedUnsent>), String> {
    let new = ask(typed, TakeNewChat::new(), |taken| taken.result).await?;
    if said == Said::NothingAnyMore && new.found.is_some() {
        typed.send(LeaveNewChat::new(new.id)).await;
        return Ok((None, None));
    }
    Ok((Some(new.id), new.found))
}

#[cfg(test)]
mod tests {
    use acton_ai::messages::Image;

    use super::*;

    #[test]
    fn a_message_that_comes_back_goes_before_what_is_typed() {
        assert_eq!(joined("back", ""), "back");
        assert_eq!(joined("back", "typed"), "back\n\ntyped");
        assert_eq!(joined("", "typed"), "typed");
    }

    #[test]
    fn what_waits_is_kept_in_its_order_before_what_is_written() {
        let picture = |data: &str| Image::from_base64("image/png", data);
        let mut waiting = ["One.", "Two."].map(|text| Waiting::new(EntryId::new(), text));
        waiting[1].images = Arc::from([picture("dHdv")]);
        let written = Unsent::new("Three").with_pictures([picture("dGhyZWU=")]);

        let kept = with_waiting(&waiting, written.clone());
        assert_eq!(kept.text, "One.\n\nTwo.\n\nThree");
        assert_eq!(kept.pictures, [picture("dHdv"), picture("dGhyZWU=")]);

        let kept = with_waiting(&waiting, Unsent::default());
        assert_eq!(kept.text, "One.\n\nTwo.");
        assert_eq!(with_waiting(&[], written.clone()), written);
    }

    #[test]
    fn what_was_written_is_found_again_behind_what_waits() {
        let picture = |data: &str| Image::from_base64("image/png", data);
        let mut waiting = ["One.", "Two."].map(|text| Waiting::new(EntryId::new(), text));
        waiting[1].images = Arc::from([picture("dHdv")]);
        let nothing = Unsent::default();
        let words = Unsent::new("Three").with_pictures([picture("dGhyZWU=")]);
        let only_a_picture = Unsent::default().with_pictures([picture("dGhyZWU=")]);

        for written in [nothing, words, only_a_picture] {
            let kept = with_waiting(&waiting, written.clone());
            assert_eq!(without_waiting(&waiting, &kept), written);
            assert_eq!(without_waiting(&[], &written), written);
        }
        // They are not what is kept, so none of it is taken for them.
        let other = Unsent::new("One. Two. Three");
        assert_eq!(without_waiting(&waiting, &other), other);
        let longer = Unsent::new("One.\n\nTwo. And more");
        assert_eq!(without_waiting(&waiting, &longer), longer);
    }
}
