//! What went to the model with a question besides its text.

use std::sync::Arc;

use acton_ai::mention::LeftOut;
use acton_ai::messages::Content;
use acton_ai::prompt::ImagesLeftOut;
use acton_ai::session::row::Question;

/// The pictures of one question.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attached {
    /// How many went along.
    pub pictures: usize,
    /// The ones the text names that did not, and why.
    pub left_out: Arc<[LeftOut]>,
    /// Whether the files could not be looked at, so that none went that the
    /// text names.
    pub unread: bool,
}

impl Attached {
    /// What `content` holds besides its text. A question that comes back
    /// from the history or from a saved chat says no more than this.
    #[must_use]
    pub fn with(content: &Content) -> Self {
        Self {
            pictures: content.images().count(),
            ..Self::default()
        }
    }

    /// `said` went without a look at what its text names.
    #[must_use]
    pub fn unread(said: &Question) -> Self {
        Self {
            pictures: said.images.len(),
            unread: true,
            ..Self::default()
        }
    }

    /// How many things there are to say about it.
    #[must_use]
    pub fn says(&self) -> usize {
        usize::from(self.pictures > 0) + self.left_out.len() + usize::from(self.unread)
    }
}

/// The pictures an answer was given without, because the model's service
/// refuses them. They stay part of the chat, for a model that takes them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unseen {
    /// Whether the service said that the model takes no pictures at all.
    /// Otherwise it refused these, and may take others.
    pub takes_none: bool,
    /// The ones of this turn that have a name.
    pub names: Arc<[Arc<str>]>,
    /// How many of this turn have none. A tool gave the model these.
    pub unnamed: usize,
    /// How many of earlier turns the model was not shown either.
    pub earlier: usize,
}

impl Unseen {
    /// What there is to tell of what the engine left out. `None` when all
    /// of it was told under an earlier answer.
    #[must_use]
    pub fn of(left_out: &ImagesLeftOut) -> Option<Self> {
        let names: Arc<[Arc<str>]> = left_out
            .images
            .iter()
            .filter_map(|picture| picture.name.as_deref().map(Arc::from))
            .collect();
        let unseen = Self {
            takes_none: left_out.takes_none,
            unnamed: left_out.images.len() - names.len(),
            names,
            earlier: if left_out.known_before {
                0
            } else {
                left_out.earlier
            },
        };
        (unseen.count() > 0).then_some(unseen)
    }

    /// How many pictures it speaks of.
    #[must_use]
    pub fn count(&self) -> usize {
        self.names.len() + self.unnamed + self.earlier
    }
}
