//! How the window calls the person back, and how it marks a chat.
//!
//! When there is something to tell, and how the chat stands, is said by
//! [`crate::calling`]. This has the words and the marks for it: a
//! notification of the system, the window's title, and a line in the card
//! of the open chat. A notification can show on a locked screen, so its
//! words are fixed ones and the last part of the folder's name.

use std::path::Path;

use acton_ai::attention::{About, Presence, Standing};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, SharedString, SystemNotification, Window, div};

use crate::open_chats::OpenOne;
use crate::theme::{Palette, Type, Typeset as _, space};

/// What the system knows the app as, for its notifications.
pub const APP_NAME: &str = "acton-ai";

/// The most of a folder's name that is shown, in characters.
const FOLDER_LENGTH: usize = 40;

/// The name every notification of this app goes by, so that a later one
/// takes the place of the one before where the system can do that. On Linux
/// GPUI cannot, and each stands until the desktop takes it away. Another
/// copy of the app that runs at the same time has its own name.
fn tag() -> SharedString {
    format!("chat-{}", std::process::id()).into()
}

/// The last part of a `folder` as the window writes it. `None` for the
/// person's home, whose name is often their own.
fn last_part(folder: &str) -> Option<String> {
    let name: String = Path::new(folder)
        .file_name()?
        .to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let name = name.trim();
    if name.is_empty() || name == "~" {
        return None;
    }
    let cut: String = name.chars().take(FOLDER_LENGTH).collect();
    Some(if cut.len() < name.len() {
        format!("{cut}…")
    } else {
        cut
    })
}

/// The words of a notification about a chat in `folder`: its headline, and
/// the line under it.
fn words(about: About, folder: &str) -> (&'static str, String) {
    let headline = match about {
        About::Question => "Your answer is needed",
        About::Finished => "The answer is ready",
        About::Failed => "It failed",
        // Something the library tells of that this window has no words for
        // yet. That there is something is still worth saying.
        _ => "There is something to look at",
    };
    let place = last_part(folder).map_or_else(
        || "In your chat".to_owned(),
        |name| format!("In your chat in {name}"),
    );
    (headline, place)
}

/// The window's title for a chat in `folder` that stands so, with the marks
/// the `acton-ai` command has for a terminal's tab.
pub fn title(standing: Standing, folder: &str) -> String {
    let mark = match standing {
        Standing::Working => "… ",
        Standing::NeedsAnswer => "? ",
        Standing::Finished => "✓ ",
        Standing::Failed => "✗ ",
        _ => "",
    };
    last_part(folder).map_or_else(
        || format!("{mark}{APP_NAME}"),
        |name| format!("{mark}{name} · {APP_NAME}"),
    )
}

/// How a chat stands, for whoever sees it in the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shows {
    /// How its work shows.
    pub standing: Standing,
    /// Whether that waits until other requests have ended, because together
    /// they could cross a cap.
    pub for_room: bool,
}

impl From<&OpenOne> for Shows {
    fn from(one: &OpenOne) -> Self {
        Self {
            standing: one.shows(),
            for_room: one.waits_for_room(),
        }
    }
}

/// How a chat stands, in words. `None` where nothing is to be said.
fn standing_words(shows: Shows) -> Option<&'static str> {
    match shows.standing {
        Standing::Working if shows.for_room => Some("Waits near a cap"),
        Standing::Working => Some("Working"),
        Standing::NeedsAnswer => Some("Waits on you"),
        Standing::Finished => Some("Finished"),
        Standing::Failed => Some("Failed"),
        _ => None,
    }
}

/// How a chat stands, as a part of what a button that opens it is called.
pub fn spoken(shows: Shows) -> &'static str {
    match shows.standing {
        Standing::Working if shows.for_room => {
            ", which waits near a cap for other requests to finish"
        }
        Standing::Working => ", which is working",
        Standing::NeedsAnswer => ", which needs an answer",
        Standing::Finished => ", which has finished",
        Standing::Failed => ", which has failed",
        _ => "",
    }
}

/// How a chat stands, for its card or its row in the sidebar.
pub fn mark(shows: Shows, palette: Palette) -> Option<Div> {
    let words = standing_words(shows)?;
    let color = match shows.standing {
        Standing::NeedsAnswer => palette.warn,
        Standing::Finished => palette.ok,
        Standing::Failed => palette.bad,
        _ => palette.mute,
    };
    Some(
        h_flex()
            .min_w_0()
            .gap(space::S2)
            .typeset(Type::META)
            .text_color(color)
            .child(div().flex_none().size(space::S2).rounded_full().bg(color))
            .child(div().min_w_0().truncate().child(words)),
    )
}

/// Whether the person is at `window`.
pub fn presence(window: &Window) -> Presence {
    if window.is_window_active() {
        Presence::Here
    } else {
        Presence::Away
    }
}

/// Tells the person through the system.
pub fn call(about: About, folder: &str, cx: &App) {
    let (title, body) = words(about, folder);
    cx.show_system_notification(SystemNotification {
        tag: tag(),
        title: title.into(),
        body: body.into(),
        actions: Vec::new(),
    });
}

/// Takes back what the person was told, now that they are here.
pub fn take_back(cx: &App) {
    cx.dismiss_system_notification(&tag()).detach();
}

/// Has a click on a notification bring `window` to the front.
pub fn bring_back(window: &Window, cx: &App) {
    let window = window.window_handle();
    cx.on_system_notification_response(move |_, cx| {
        cx.activate(true);
        // The window has closed since: there is nothing to come back to.
        let _ = window.update(cx, |_, window, _| window.activate_window());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_says_what_and_only_the_last_part_of_where() {
        assert_eq!(
            words(About::Question, "~/clients/stats"),
            ("Your answer is needed", "In your chat in stats".to_owned())
        );
        assert_eq!(words(About::Finished, "/work/a").0, "The answer is ready");
        assert_eq!(words(About::Failed, "/work/a").0, "It failed");
    }

    #[test]
    fn a_home_folder_is_not_named() {
        for folder in ["~", "/", ""] {
            assert_eq!(words(About::Finished, folder).1, "In your chat");
            assert_eq!(title(Standing::Quiet, folder), "acton-ai");
        }
    }

    #[test]
    fn a_long_name_is_cut_and_a_line_break_in_one_is_left_out() {
        let long = "x".repeat(FOLDER_LENGTH + 1);
        let cut = format!("{}…", "x".repeat(FOLDER_LENGTH));
        assert_eq!(last_part(&long), Some(cut));
        let fits = "é".repeat(FOLDER_LENGTH);
        assert_eq!(last_part(&fits), Some(fits.clone()));
        assert_eq!(last_part("/work/a\nb"), Some("ab".to_owned()));
    }

    #[test]
    fn the_title_has_the_marks_of_the_command() {
        let titled = |standing| title(standing, "~/clients/stats");
        assert_eq!(titled(Standing::Quiet), "stats · acton-ai");
        assert_eq!(titled(Standing::Working), "… stats · acton-ai");
        assert_eq!(titled(Standing::NeedsAnswer), "? stats · acton-ai");
        assert_eq!(titled(Standing::Finished), "✓ stats · acton-ai");
        assert_eq!(titled(Standing::Failed), "✗ stats · acton-ai");
    }

    #[test]
    fn a_quiet_chat_has_no_mark() {
        let words = |standing, for_room| standing_words(Shows { standing, for_room });
        assert_eq!(words(Standing::Quiet, false), None);
        assert_eq!(words(Standing::NeedsAnswer, false), Some("Waits on you"));
    }

    #[test]
    fn a_chat_that_waits_for_room_says_so_only_while_it_works() {
        let shows = |standing| Shows {
            standing,
            for_room: true,
        };
        let waits = shows(Standing::Working);
        assert_eq!(standing_words(waits), Some("Waits near a cap"));
        assert_eq!(
            spoken(waits),
            ", which waits near a cap for other requests to finish"
        );
        // A question of one of its agents comes first.
        let asks = shows(Standing::NeedsAnswer);
        assert_eq!(standing_words(asks), Some("Waits on you"));
        assert_eq!(spoken(asks), ", which needs an answer");
    }
}
