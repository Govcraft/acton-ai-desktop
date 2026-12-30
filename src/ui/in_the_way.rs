//! What the window says when a chat cannot be gone to yet.
//!
//! Each folder has an engine of its own. Where a chat needs another one than
//! the one that runs in its folder, that one is replaced, but not while
//! something in it would be lost with it. Then the person is told what that
//! is and what they can do about it.

use std::path::Path;

use super::format;
use crate::engines::Questions;
use crate::open_chats::AtStake;
use crate::setup::Problem;
use crate::trust::{Folder, shown};

/// The most of a folder that is shown in a line.
const IN_A_LINE: usize = 64;

/// What is said when it is not known what is in the way.
pub(super) const AT_WORK: &str = "The chat was not opened. Something in its folder went to work just \
     then, and it needs that folder's engine to start again. Try it again when that is done.";

/// The folder an engine is in, as a person writes it.
pub(super) fn folder(folder: &Folder, home: Option<&Path>) -> String {
    folder.as_ref().map_or_else(
        |_| "no folder".to_owned(),
        |folder| shown::one_line(&format::folder(folder, home), IN_A_LINE),
    )
}

/// What stands over the message box while an engine starts for another chat.
pub(super) fn starts(to: &Folder, home: Option<&Path>) -> String {
    match to {
        Ok(_) => format!("Opening a chat in {}.", folder(to, home)),
        Err(_) => "Opening a chat without tools.".to_owned(),
    }
}

/// Why the chat did not open for which an engine was to start.
pub(super) fn not_started(why: &Problem) -> String {
    let headline = why.headline().trim_end_matches('.');
    let says = format!("The chat was not opened: its folder's engine did not start. {headline}.");
    match why {
        Problem::Engine { reason } => format!("{says} {}", shown::one_line(reason, 200)),
        _ => says,
    }
}

/// What would be lost with the engine of `folder`: something in the `chats`,
/// each by its name, and what there is of the kept questions.
pub(super) fn said(folder: &str, chats: &[(String, AtStake)], kept: Option<Questions>) -> String {
    let chats = chats.iter().map(|(name, at)| {
        if at.leaving.questions > 0 {
            format!("\"{name}\" waits for your answer.")
        } else if at.is_at_work() {
            format!("\"{name}\" is still at work there.")
        } else {
            format!("You have not looked at the runs in \"{name}\" yet.")
        }
    });
    let kept = kept.map(|stand| {
        match stand {
            Questions::Asked => "The kept questions there are still being asked.",
            Questions::Answered => {
                "The result of the kept questions there would be lost. Clear it on their page \
                 when you are done with it."
            }
        }
        .to_owned()
    });
    let first =
        format!("The chat can't open yet: its model needs the engine of {folder} to start again.");
    let last = "Open it again after that.".to_owned();
    [first]
        .into_iter()
        .chain(chats)
        .chain(kept)
        .chain([last])
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use acton_ai::session::view::Leaving;

    use super::*;
    use crate::chat::EntryId;
    use crate::open_chats::Runs;
    use crate::trust::NoFolder;

    #[test]
    fn everything_that_is_in_the_way_is_named_with_the_way_on() {
        let mut works = Leaving::default();
        works.turn = Some(EntryId::new());
        let mut asks = works.clone();
        asks.questions = 1;
        let at = |leaving, runs| AtStake { leaving, runs };
        let chats = [
            ("Fix the header".to_owned(), at(works, None)),
            ("Sort the notes".to_owned(), at(asks, None)),
            (
                "Try it twice".to_owned(),
                at(Leaving::default(), Some(Runs::Over)),
            ),
        ];
        let said = said("~/site", &chats, Some(Questions::Asked));
        assert_eq!(
            said,
            "The chat can't open yet: its model needs the engine of ~/site to start again. \
             \"Fix the header\" is still at work there. \"Sort the notes\" waits for your \
             answer. You have not looked at the runs in \"Try it twice\" yet. The kept questions \
             there are still being asked. Open it again after that."
        );
    }

    #[test]
    fn a_result_that_is_in_the_way_says_how_to_clear_it() {
        let said = said("~/site", &[], Some(Questions::Answered));
        assert!(said.contains("Clear it on their page"), "{said}");
    }

    #[test]
    fn the_line_over_the_box_says_where_a_chat_opens() {
        let home = Some(Path::new("/home/dana"));
        let site = Ok("/home/dana/site".into());
        assert_eq!(starts(&site, home), "Opening a chat in ~/site.");
        let none = Err(NoFolder::Home);
        assert_eq!(starts(&none, home), "Opening a chat without tools.");
    }
}
