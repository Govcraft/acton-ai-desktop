//! What went to the model with a question besides its text.

use std::sync::Arc;

use acton_ai::mention::LeftOut;
use acton_ai::messages::Content;

/// The pictures of one question.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attached {
    /// How many went along.
    pub pictures: usize,
    /// The ones the text names that did not, and why.
    pub left_out: Arc<[LeftOut]>,
    /// Whether the files could not be looked at, so that only the text
    /// went, whatever it names.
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

    /// The text went without a look at what it names.
    #[must_use]
    pub fn unread() -> Self {
        Self {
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
