//! Going back to before a message: what that would do, and what became of
//! it.
//!
//! The engine's session of the chat does all of it
//! ([`acton_ai::session::back`]). It says what the turns from a message on
//! did, puts the files back and has the chat go on from there. What is here
//! is what the person is shown of that, as data, and what they pick, as a
//! message for the session. The words are the window's.
//!
//! Nothing goes back until the person picks it. What cannot be known is said
//! to be unknown: a turn without copies may have changed files.

use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::kept_files::FileChange;
use acton_ai::messages::Image;
use acton_ai::session::back::{
    ConversationBack, Done, FilesBack, GoBack, GoneBack, NotBack, Places, Work,
};
use acton_ai::session::row::Question;
use acton_ai::types::TurnId;

use super::state::EntryId;
use crate::library::ChatId;

/// The message the person thinks of going back to, and how far that is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Back {
    /// The message. The chat and its files go back to before it was sent.
    pub at: EntryId,
    /// How it stands.
    pub stands: Stands,
}

impl Back {
    /// What the card offers to undo.
    pub(super) const fn undo(&self) -> Option<&TurnId> {
        match &self.stands {
            Stands::Offered(offer) => offer.undo.as_ref(),
            Stands::Done { done, .. } => done.undo.as_ref(),
            _ => None,
        }
    }

    /// The same for a front that will not hear the engine's answer, because
    /// another one asked.
    pub(super) fn without_its_answer(self) -> Option<Self> {
        let stands = match self.stands {
            Stands::Looking => return None,
            Stands::Going => Stands::Unknown,
            stands => stands,
        };
        Some(Self { stands, ..self })
    }
}

/// How far a going back is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stands {
    /// The engine looks at what was changed.
    Looking,
    /// The person can pick. Nothing was done yet.
    Offered(Offer),
    /// It is being done.
    Going,
    /// The files are back, and the chat goes on where it is.
    Done {
        /// Which files.
        done: Done,
        /// After an undoing, which brings only files back: the chat that
        /// holds what was said before this one went back, if it did.
        earlier: Option<ChatId>,
    },
    /// Nothing was done, and why.
    Refused(NotBack),
    /// The engine did not say what was changed. Nothing was done.
    Unread,
    /// Nobody said in time which files went back. Some may have, and some
    /// may be on their way.
    Unknown,
}

/// What the person can pick from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    /// What the model did from the message on.
    pub work: Work,
    /// The engine's name for the last going back, while it can be undone.
    pub undo: Option<TurnId>,
    /// Why nothing is known of the files, when that failed.
    pub files_unknown: Option<Arc<str>>,
}

impl Offer {
    /// What there is to pick from at the message `at`. `None` when the chat
    /// has no such message of the person's.
    pub(super) fn of(places: Places, at: &EntryId) -> Option<Self> {
        let point = places.points.into_iter().find(|point| point.at == *at)?;
        Some(Self {
            work: point.since,
            undo: places.undo,
            files_unknown: places.files_unknown,
        })
    }

    /// What to ask the session for when the person wants the files put back,
    /// and `also` those of them that somebody else changed. With
    /// `set_aside_as` the chat goes back with them, and what it held is kept
    /// under that name. `None` when there is nothing to do.
    pub(super) fn put_back(
        &self,
        at: &EntryId,
        also: &[PathBuf],
        set_aside_as: Option<String>,
    ) -> Option<GoBack> {
        let named: Vec<&FileChange> = self
            .work
            .asks_for()
            .filter(|file| also.contains(&file.path))
            .collect();
        let any = !named.is_empty() || self.work.goes_back().next().is_some();
        let asked = match (any, set_aside_as) {
            (true, Some(name)) => GoBack::both(at.clone(), name),
            (true, None) => GoBack::files(at.clone()),
            (false, Some(name)) => GoBack::conversation(at.clone(), name),
            (false, None) => return None,
        };
        Some(named.into_iter().fold(asked, GoBack::naming))
    }
}

/// What came of taking the chat itself back. It is said until the person
/// puts it away or sends something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Came {
    /// The row of the message that was gone back to, as it was in the chat
    /// before. No two goings back have the same.
    pub at: EntryId,
    /// What the message said. After the chat went back it is the person's
    /// to change and send again.
    pub message: Arc<str>,
    /// The pictures the person gave with it that the text does not name.
    pub pictures: Vec<Image>,
    /// Whether the chat went back.
    pub went: Went,
    /// How many files went back and how many stayed as they are. `None`
    /// where files were not asked for or nothing is known of them.
    pub files: Option<(usize, usize)>,
    /// The engine's name for what [`Intent::Undo`](super::Intent::Undo)
    /// takes back from here. `None` where no file went, and where the card
    /// of the message is still there and has it.
    pub undo: Option<TurnId>,
    /// How far an undoing asked for from here is, and what came of the last
    /// one. The chat may have no message left that a card could stand under.
    pub undone: Option<Stands>,
}

impl Came {
    /// Whether the files are on their way.
    pub(super) fn is_undoing(&self) -> bool {
        self.undone == Some(Stands::Going)
    }

    /// Takes over how the undoing that was asked for ended.
    pub(super) fn hear(&mut self, stands: Stands) {
        match &stands {
            Stands::Done { done, .. } => self.undo.clone_from(&done.undo),
            // Nothing was done, so it can be asked for again.
            Stands::Refused(why) if !matches!(why, NotBack::CannotUndo | NotBack::LetGo) => {}
            _ => self.undo = None,
        }
        self.undone = Some(stands);
    }

    /// The same for a front that will not hear the engine's answer, because
    /// another one asked.
    pub(super) fn without_its_answer(mut self) -> Self {
        if self.is_undoing() {
            self.hear(Stands::Unknown);
        }
        self
    }
}

/// Whether the chat went back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Went {
    /// It goes on from before the message. What it held is kept as the
    /// chat named here, which is `None` only for one that is not the app's.
    Back(Option<ChatId>),
    /// It goes on as it was, and why. `None` when it was left because nobody
    /// knows which files went back.
    Stayed(Option<Arc<str>>),
    /// The engine did not say, and why. What the chat holds now shows it.
    Unknown(Arc<str>),
}

/// What there is to show once the engine has answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Outcome {
    /// How the going back stands, on the card of its message. `None` when
    /// the card is over.
    pub(super) stands: Option<Stands>,
    /// What came of taking the chat back, where that was asked for.
    pub(super) came: Option<Came>,
    /// Whether the session ended with it, so that the chat has to be opened
    /// again.
    pub(super) ended: bool,
}

impl Outcome {
    /// Of the answer about going back to `at`. `None` for an answer that
    /// never came: the files may be back or not.
    pub(super) fn of(at: &EntryId, answer: Option<Result<GoneBack, NotBack>>) -> Self {
        let gone = match answer {
            Some(Ok(gone)) => gone,
            Some(Err(why)) => return Self::standing(Stands::Refused(why)),
            None => return Self::standing(Stands::Unknown),
        };
        let GoneBack {
            message,
            files,
            conversation,
            earlier,
            ..
        } = gone;
        let counted = match &files {
            Some(FilesBack::Done(done)) => Some((done.files.len(), done.left.len())),
            _ => None,
        };
        let stands = files.map(|files| match files {
            FilesBack::Done(done) => Stands::Done {
                done,
                earlier: earlier.as_deref().and_then(ChatId::of_session),
            },
            _ => Stands::Unknown,
        });
        let (went, ended) = match conversation {
            None => return Self::standing(stands.unwrap_or(Stands::Unknown)),
            Some(ConversationBack::GoesOn { set_aside, .. }) => {
                (Went::Back(ChatId::of_session(&set_aside)), true)
            }
            Some(ConversationBack::Stays { why }) => (Went::Stayed(why), false),
            Some(ConversationBack::Unknown { why }) => (Went::Unknown(why), true),
            Some(_) => (Went::Stayed(None), false),
        };
        // Where the card goes on it has this itself.
        let undo = match &stands {
            Some(Stands::Done { done, .. }) if ended => done.undo.clone(),
            _ => None,
        };
        Self {
            // The card belongs to a message of the chat as it was.
            stands: stands.filter(|_| !ended),
            came: Some(Came {
                at: at.clone(),
                pictures: message.as_ref().map(Question::attached).unwrap_or_default(),
                message: message.map(|said| said.text).unwrap_or_default(),
                went,
                files: counted,
                undo,
                undone: None,
            }),
            ended,
        }
    }

    const fn standing(stands: Stands) -> Self {
        Self {
            stands: Some(stands),
            came: None,
            ended: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::session::row::Question;
    use acton_ai::types::ConversationId;

    use super::*;

    fn gone(files: Option<FilesBack>, conversation: Option<ConversationBack>) -> GoneBack {
        let mut gone = GoneBack::default();
        gone.message = Some(Question::new("one"));
        gone.files = files;
        gone.conversation = conversation;
        gone
    }

    fn unknown() -> FilesBack {
        FilesBack::Unknown {
            why: Arc::from("no answer"),
        }
    }

    #[test]
    fn a_message_the_chat_does_not_have_offers_nothing() {
        assert_eq!(Offer::of(Places::default(), &EntryId::new()), None);
    }

    #[test]
    fn with_no_file_to_put_back_only_the_chat_can_go() {
        let (offer, at) = (Offer::default(), EntryId::new());
        let also = [PathBuf::from("/work/notes.txt")];
        // The file was never on the list.
        assert!(offer.put_back(&at, &also, None).is_none());
        assert!(
            offer
                .put_back(&at, &[], Some("before".to_owned()))
                .is_some()
        );
    }

    #[test]
    fn a_chat_that_went_back_is_opened_again_and_says_so_beside_the_box() {
        let (at, before) = (EntryId::new(), ChatId::new());
        let went = ConversationBack::GoesOn {
            conversation: ConversationId::new(),
            set_aside: before.to_string(),
        };
        let outcome = Outcome::of(&at, Some(Ok(gone(None, Some(went)))));
        assert_eq!((outcome.stands, outcome.ended), (None, true));
        let came = outcome.came.expect("the chat was asked for");
        assert_eq!((&came.at, &*came.message), (&at, "one"));
        assert_eq!((came.went, came.files), (Went::Back(Some(before)), None));
    }

    #[test]
    fn an_undoing_nobody_heard_of_is_not_asked_for_again() {
        let undo = Some(TurnId::new());
        let came = |undone| Came {
            at: EntryId::new(),
            message: Arc::from("one"),
            pictures: Vec::new(),
            went: Went::Back(None),
            files: Some((1, 0)),
            undo: undo.clone(),
            undone,
        };
        let lost = came(Some(Stands::Going)).without_its_answer();
        assert_eq!((lost.undone, lost.undo), (Some(Stands::Unknown), None));
        let kept = came(None).without_its_answer();
        assert_eq!((kept.undone, &kept.undo), (None, &undo));

        // What was only refused for now can be asked for again.
        let refused = |why| {
            let mut came = came(Some(Stands::Going));
            came.hear(Stands::Refused(why));
            came.undo
        };
        assert_eq!(refused(NotBack::Busy), undo);
        assert_eq!(refused(NotBack::CannotUndo), None);
    }

    #[test]
    fn a_chat_nobody_knows_of_is_opened_again_to_see() {
        let why: Arc<str> = Arc::from("the store did not say");
        let lost = ConversationBack::Unknown {
            why: Arc::clone(&why),
        };
        let outcome = Outcome::of(&EntryId::new(), Some(Ok(gone(None, Some(lost)))));
        assert!(outcome.ended && outcome.stands.is_none());
        assert_eq!(outcome.came.map(|came| came.went), Some(Went::Unknown(why)));
    }

    #[test]
    fn a_chat_that_stayed_keeps_the_card_with_what_became_of_the_files() {
        let stays = ConversationBack::Stays { why: None };
        let answer = Ok(gone(Some(unknown()), Some(stays)));
        let outcome = Outcome::of(&EntryId::new(), Some(answer));
        assert_eq!(outcome.stands, Some(Stands::Unknown));
        assert!(!outcome.ended);
        let went = outcome.came.map(|came| came.went);
        assert_eq!(went, Some(Went::Stayed(None)));
    }

    #[test]
    fn files_alone_are_told_of_on_the_card() {
        let at = EntryId::new();
        let outcome = Outcome::of(&at, Some(Ok(gone(Some(unknown()), None))));
        assert_eq!(outcome, Outcome::standing(Stands::Unknown));
        let refused = Outcome::of(&at, Some(Err(NotBack::Busy)));
        assert_eq!(refused, Outcome::standing(Stands::Refused(NotBack::Busy)));
        assert_eq!(Outcome::of(&at, None), Outcome::standing(Stands::Unknown));
    }
}
