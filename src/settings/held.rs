//! A change the engine's keeper holds until the person types a word.
//!
//! The keeper holds a change that loosens something, such as a cap that
//! is raised. It answers with a word and a sentence for each thing the
//! change loosens, for the person to read. The change is made once the
//! person has typed the word, and the keeper is the one who compares it.
//!
//! The word and the sentences are for the person's eyes. A model that
//! could read the word could ask for it to be sent. So they travel in
//! [`ForEyes`], which a log line or a failed assertion cannot print, and
//! they are kept nowhere but in what the page shows while the change
//! waits.

use std::fmt;
use std::sync::Arc;

use acton_ai::types::SettingsTicket;

/// Something only the person may read. It is shown on the page and never
/// printed: its `Debug` says nothing of what it holds.
#[derive(Clone, PartialEq, Eq)]
pub struct ForEyes<T>(T);

impl<T> ForEyes<T> {
    /// Wraps something for the person's eyes.
    pub const fn new(seen: T) -> Self {
        Self(seen)
    }

    /// What it holds, for drawing it on the page or handing it to the
    /// keeper. Nothing else calls this.
    pub const fn shown(&self) -> &T {
        &self.0
    }
}

impl<T> fmt::Debug for ForEyes<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(for the person's eyes)")
    }
}

/// A change the keeper holds for the person's word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// The keeper's name for the held change. It goes back to the keeper
    /// with the word, or alone to give the change back.
    pub(crate) ticket: SettingsTicket,
    /// The word the person types to go ahead.
    pub word: ForEyes<Arc<str>>,
    /// What the change means, a sentence for each thing it loosens.
    pub means: ForEyes<Arc<[Arc<str>]>>,
}

impl Held {
    /// The keeper's name for the held change. It is no secret: the keeper
    /// goes ahead only with the word as well.
    #[must_use]
    pub const fn ticket(&self) -> &SettingsTicket {
        &self.ticket
    }

    /// A held change as the keeper answered it.
    #[must_use]
    pub fn new(ticket: SettingsTicket, word: &str, means: &[String]) -> Self {
        Self {
            ticket,
            word: ForEyes::new(Arc::from(word)),
            means: ForEyes::new(
                means
                    .iter()
                    .map(|means| Arc::from(means.as_str()))
                    .collect(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_for_the_persons_eyes_is_never_printed() {
        let held = Held::new(
            SettingsTicket::new(),
            "raise",
            &["The cap on local goes from 100 to 200 tokens.".to_owned()],
        );

        let printed = format!("{held:?} {:?} {:#?}", held.word, held.means);

        assert!(!printed.contains("raise"), "{printed}");
        assert!(!printed.contains("The cap"), "{printed}");
        assert!(printed.contains("(for the person's eyes)"));
        // The page can still draw it.
        assert_eq!(&**held.word.shown(), "raise");
        assert_eq!(held.means.shown().len(), 1);
    }
}
