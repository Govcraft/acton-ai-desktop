//! What the window says of the chats that go on without the person.
//!
//! They have their marks in the list. A question in one of them waits, and
//! is answered only there, so a line over the message box leads to it. When
//! the window is not in use, the system tells the person instead.

use std::collections::HashMap;

use acton_ai::attention::{About, Standing};

use crate::library::ChatId;

/// What stands over the message box of a chat that cannot go on.
pub(super) const FAILED: &str =
    "This chat can't go on, because what runs it failed too often. What was saved of it is there.";

/// What is said while the chats named `asking` wait for an answer of the
/// person. `None` when none does.
pub(super) fn ask(asking: &[&str]) -> Option<String> {
    match asking {
        [] => None,
        [one] => Some(format!("\"{one}\" needs an answer.")),
        [one, other] => Some(format!("\"{one}\" and \"{other}\" need an answer.")),
        [one, rest @ ..] => Some(format!(
            "\"{one}\" and {} other chats need an answer.",
            rest.len()
        )),
    }
}

/// How a chat stands, as a part of what a button that opens it is called.
pub(super) const fn spoken(standing: Standing) -> &'static str {
    match standing {
        Standing::Working => ", which is working",
        Standing::NeedsAnswer => ", which needs an answer",
        Standing::Finished => ", which has finished",
        Standing::Failed => ", which has failed",
        _ => "",
    }
}

/// What to call the person for, when the other chats stood as in `before`
/// and stand as in `now`. A question comes before anything that ended.
pub(super) fn news(
    before: &HashMap<ChatId, Standing>,
    now: &HashMap<ChatId, Standing>,
) -> Option<About> {
    let is_new = |standing: Standing| {
        let mut chats = now.iter().filter(|(_, stands)| **stands == standing);
        chats.any(|(id, _)| before.get(id) != Some(&standing))
    };
    if is_new(Standing::NeedsAnswer) {
        Some(About::Question)
    } else if is_new(Standing::Failed) {
        Some(About::Failed)
    } else if is_new(Standing::Finished) {
        Some(About::Finished)
    } else {
        None
    }
}

/// What is said of a chat that failed before anything of it was saved.
pub(super) fn lost(name: &str) -> String {
    format!("The chat \"{name}\" failed before anything of it was saved. It can't be opened again.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_the_chats_that_ask() {
        assert_eq!(ask(&[]), None);
        let said = |asking: &[&str]| ask(asking).expect("somebody asks");
        assert_eq!(
            said(&["Sort the notes"]),
            "\"Sort the notes\" needs an answer."
        );
        assert_eq!(said(&["One", "Two"]), "\"One\" and \"Two\" need an answer.");
        assert_eq!(
            said(&["One", "Two", "Three"]),
            "\"One\" and 2 other chats need an answer."
        );
    }

    #[test]
    fn the_person_is_called_once_for_what_is_new() {
        let (one, other) = (ChatId::new(), ChatId::new());
        let stand = |chats: &[(&ChatId, Standing)]| -> HashMap<ChatId, Standing> {
            chats
                .iter()
                .map(|(id, how)| ((*id).clone(), *how))
                .collect()
        };
        let works = stand(&[(&one, Standing::Working), (&other, Standing::Working)]);
        assert_eq!(news(&HashMap::new(), &works), None);

        let asks = stand(&[(&one, Standing::NeedsAnswer), (&other, Standing::Finished)]);
        assert_eq!(news(&works, &asks), Some(About::Question));
        assert_eq!(news(&asks, &asks), None);

        let done = stand(&[(&one, Standing::Finished), (&other, Standing::Finished)]);
        assert_eq!(news(&asks, &done), Some(About::Finished));
        let failed = stand(&[(&one, Standing::Failed), (&other, Standing::Finished)]);
        assert_eq!(news(&done, &failed), Some(About::Failed));
        // It was opened, so it is not one of the others any more.
        assert_eq!(news(&failed, &stand(&[(&one, Standing::Failed)])), None);
    }
}
