//! What the window says when opening a saved chat takes it to another
//! folder, or can't.

use std::path::Path;

use super::format;
use crate::trust::started::{Lost, Why};
use crate::trust::{Folder, Tools, shown};

/// The most of a folder's name that is shown on a button.
const ON_A_BUTTON: usize = 32;

/// The most of a path that is shown in a sentence.
const IN_A_SENTENCE: usize = 120;

/// What a question says of a folder that can be used again since it was
/// asked.
pub(super) const BACK: &str = "The folder of the chat you open can be used again.";

/// A folder's own name, and `~` for the home folder.
fn name(folder: &Path, home: Option<&Path>) -> String {
    let name = if home == Some(folder) {
        "~".to_owned()
    } else {
        format::file_name(folder)
    };
    shown::one_line(&name, ON_A_BUTTON)
}

fn whole(folder: &Path, home: Option<&Path>) -> String {
    shown::one_line(&format::folder(folder, home), IN_A_SENTENCE)
}

/// `folder` by its name, or by where it is when `other` has the same name.
fn apart(folder: &Path, other: Option<&Path>, home: Option<&Path>) -> String {
    let short = name(folder, home);
    if other.is_some_and(|other| name(other, home) == short) {
        whole(folder, home)
    } else {
        short
    }
}

/// The line in a chat that was opened in its own folder `now`, in a window
/// that came `from` another one.
pub(super) fn said(from: &Folder, now: &Tools, home: Option<&Path>) -> Option<String> {
    let came = from.as_deref().ok();
    match now {
        Tools::On { folder, .. } => {
            let works = apart(folder, came, home);
            let on = if came.is_none() {
                " Tools are on here."
            } else {
                ""
            };
            Some(format!(
                "This window now works in {works}, where this chat was started.{on}"
            ))
        }
        // The header says why.
        Tools::Off(_) => came.map(|_| "The model has no tools where this chat was started.".into()),
    }
}

/// What the button says that starts a chat where the window came from.
pub(super) fn back(from: &Folder, now: Option<&Path>, home: Option<&Path>) -> String {
    from.as_ref().map_or_else(
        |_| "New chat without tools".to_owned(),
        |from| format!("New chat in {}", apart(from, now, home)),
    )
}

/// What a question about opening a chat says when the window would then go
/// to the chat's own folder `to`.
pub(super) fn would_move(to: &Path, here: Option<&Path>, home: Option<&Path>) -> String {
    let to = apart(to, here, home);
    format!("This window then works in {to}, where the chat was started.")
}

/// What is the matter with the folder a chat was started in, and what opening
/// the chat `here` means.
pub(super) fn lost(lost: &Lost, here: Option<&Path>, home: Option<&Path>) -> [String; 2] {
    let was = whole(&lost.folder, home);
    let matter = match &lost.why {
        Why::Gone => "that folder is gone".to_owned(),
        Why::NoFolder => "that is not a folder any more".to_owned(),
        Why::LeadsTo(place) => format!("that now leads to {}", whole(place, home)),
        Why::Unread(error) => format!(
            "that can't be read: {}",
            shown::one_line(error, IN_A_SENTENCE)
        ),
    };
    let matter = format!("The chat you open was started in {was}, and {matter}.");
    let here = here.map_or_else(
        || "Here the model has no tools.".to_owned(),
        |here| {
            format!(
                "Here its tools would work in {}, with that folder's AGENTS.md and memory.",
                whole(here, home)
            )
        },
    );
    [matter, here]
}

/// What the button says that opens a chat whose own folder can't be used.
/// `leaves` is whether something stops here for it, and `sends` whether all
/// of the chat then goes somewhere new.
pub(super) fn open_here(
    here: Option<&Path>,
    leaves: bool,
    sends: bool,
    home: Option<&Path>,
) -> String {
    let open = here.map_or_else(
        || "open it without tools".to_owned(),
        |here| format!("open it in {}", name(here, home)),
    );
    let said = match (leaves, sends) {
        (false, false) => open,
        (true, false) => format!("leave and {open}"),
        (false, true) => format!("{open} and send it there"),
        (true, true) => format!("leave, {open} and send it there"),
    };
    let mut letters = said.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// The line under the message box while it names files that were picked in
/// another folder.
pub(super) fn names(tools: &Tools, home: Option<&Path>) -> String {
    match tools {
        Tools::On { folder, .. } => format!(
            "The names behind an @ now mean files in {}.",
            name(folder, home)
        ),
        Tools::Off(_) => "The names behind an @ mean no files here.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use acton_ai::safe_defaults::Confinement;

    use super::*;
    use crate::missing::Missing;
    use crate::trust::{Changes, NoFolder, Safeguards};

    const HOME: &str = "/home/dana";

    fn home() -> Option<&'static Path> {
        Some(Path::new(HOME))
    }

    fn at(folder: &str) -> PathBuf {
        Path::new(HOME).join(folder)
    }

    fn tools_in(folder: &str) -> Tools {
        Tools::On {
            folder: at(folder),
            confinement: Confinement::System,
            changes: Changes::Ask,
            safeguards: Safeguards::default(),
            servers: [].into(),
            skills: None,
            missing: Missing::default(),
        }
    }

    #[test]
    fn a_move_names_the_folder_and_says_when_it_turns_tools_on() {
        let now = tools_in("ledger");
        let said = |from: &Folder| said(from, &now, home());
        assert_eq!(
            said(&Ok(at("acton-ai"))).as_deref(),
            Some("This window now works in ledger, where this chat was started.")
        );
        assert_eq!(
            said(&Err(NoFolder::Home)).as_deref(),
            Some(
                "This window now works in ledger, where this chat was started. \
                 Tools are on here."
            )
        );
        // Two folders of one name are told apart by where they are.
        assert_eq!(
            said(&Ok(at("old/ledger"))).as_deref(),
            Some("This window now works in ~/ledger, where this chat was started.")
        );
    }

    #[test]
    fn the_way_back_goes_where_the_window_came_from() {
        let now = at("ledger");
        let back = |from: &Folder| back(from, Some(&now), home());
        assert_eq!(back(&Ok(at("acton-ai"))), "New chat in acton-ai");
        assert_eq!(back(&Ok(PathBuf::from(HOME))), "New chat in ~");
        assert_eq!(back(&Ok(at("old/ledger"))), "New chat in ~/old/ledger");
        assert_eq!(back(&Err(NoFolder::Home)), "New chat without tools");
    }

    #[test]
    fn a_question_says_where_the_window_goes() {
        let says = |here: Option<&Path>| would_move(&at("ledger"), here, home());
        let goes = "This window then works in ledger, where the chat was started.";
        assert_eq!(says(Some(&at("acton-ai"))), goes);
        // Whether tools are on there is known once the engine has started.
        assert_eq!(says(None), goes);
        assert_eq!(
            says(Some(&at("old/ledger"))),
            "This window then works in ~/ledger, where the chat was started."
        );
    }

    #[test]
    fn a_folder_that_is_lost_is_named_with_what_opening_the_chat_here_means() {
        let here = at("acton-ai");
        let said = |why| {
            let folder = at("ledger");
            lost(&Lost { folder, why }, Some(&here), home())
        };
        assert_eq!(
            said(Why::Gone),
            [
                "The chat you open was started in ~/ledger, and that folder is gone.",
                "Here its tools would work in ~/acton-ai, with that folder's AGENTS.md and memory.",
            ]
        );
        assert_eq!(
            said(Why::LeadsTo("/srv/other".into()))[0],
            "The chat you open was started in ~/ledger, and that now leads to /srv/other."
        );
        // The name of a folder can hold what would write over the line.
        let odd = said(Why::LeadsTo("/srv/a\nb\u{202e}".into()));
        assert!(odd[0].ends_with("/srv/a b\u{fffd}."), "{odd:?}");
    }

    #[test]
    fn the_button_says_all_that_a_yes_does() {
        let here = at("acton-ai");
        let says = |leaves, sends| open_here(Some(&here), leaves, sends, home());
        assert_eq!(says(false, false), "Open it in acton-ai");
        assert_eq!(says(true, false), "Leave and open it in acton-ai");
        assert_eq!(says(false, true), "Open it in acton-ai and send it there");
        assert_eq!(
            says(true, true),
            "Leave, open it in acton-ai and send it there"
        );
        assert_eq!(
            open_here(None, false, false, home()),
            "Open it without tools"
        );
    }
}
