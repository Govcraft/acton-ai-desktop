//! Whether a saved chat can go on in the folder it was started in.
//!
//! A chat's messages are about the files of one folder, so opening the chat
//! takes the tools there. The folder may be gone by then, or its path may
//! lead somewhere else. Whoever opens the chat hears of that before any tool
//! works in another place than the one the chat is about.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Where a saved chat was started, seen from where the tools work now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartedIn {
    /// In the folder the tools work in, or in none that is known.
    Here,
    /// In this other folder, which can be used.
    Elsewhere(PathBuf),
    /// In a folder that can't be used as it is.
    Lost(Lost),
}

/// A folder a chat was started in that can't be used as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lost {
    /// The folder, as it is kept with the chat.
    pub folder: PathBuf,
    /// What is the matter with it.
    pub why: Why,
}

/// Why a folder can't be used as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// Nothing is there any more.
    Gone,
    /// Something is there, and it is no folder.
    NoFolder,
    /// The path is now a link, or goes over one, and ends in this place.
    LeadsTo(PathBuf),
    /// The system does not let the app read it, and what it says.
    Unread(String),
}

impl StartedIn {
    /// Looks at the folder `started` that is kept with a chat, while the
    /// tools work in `here`.
    ///
    /// The path was written with every link followed
    /// ([`chat_folder`](crate::engine::chat_folder)). So one that leads
    /// anywhere but to itself was changed since, and the files there may be
    /// other ones. This reads the disk.
    #[must_use]
    pub fn of(started: Option<&str>, here: Option<&Path>) -> Self {
        let Some(started) = started.map(PathBuf::from) else {
            return Self::Here;
        };
        if here == Some(started.as_path()) {
            return Self::Here;
        }
        match usable(&started) {
            Ok(()) => Self::Elsewhere(started),
            Err(why) => Self::Lost(Lost {
                folder: started,
                why,
            }),
        }
    }

    /// What is known when the look at `started` did not end, and why. Nobody
    /// works in another folder without being asked, so the chat does not
    /// just open where the window is.
    #[must_use]
    pub fn unseen(started: Option<String>, why: String) -> Self {
        started.map_or(Self::Here, |folder| {
            Self::Lost(Lost {
                folder: PathBuf::from(folder),
                why: Why::Unread(why),
            })
        })
    }

    /// Looks again, because a question stood in between. This reads the
    /// disk.
    #[must_use]
    pub fn again(&self) -> Self {
        match self {
            Self::Here => Self::Here,
            Self::Elsewhere(folder) | Self::Lost(Lost { folder, .. }) => match usable(folder) {
                Ok(()) => Self::Elsewhere(folder.clone()),
                Err(why) => Self::Lost(Lost {
                    folder: folder.clone(),
                    why,
                }),
            },
        }
    }

    /// The other folder the chat goes on in. `None` when the tools stay
    /// where they are.
    #[must_use]
    pub fn elsewhere(&self) -> Option<&Path> {
        match self {
            Self::Elsewhere(folder) => Some(folder),
            Self::Here | Self::Lost(_) => None,
        }
    }
}

fn usable(folder: &Path) -> Result<(), Why> {
    let unread = |error: std::io::Error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => Why::Gone,
        _ => Why::Unread(error.to_string()),
    };
    let real = folder.canonicalize().map_err(unread)?;
    if real != folder {
        return Err(Why::LeadsTo(real));
    }
    if !real.is_dir() {
        return Err(Why::NoFolder);
    }
    fs::read_dir(&real).map(drop).map_err(unread)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder that is its own path with every link followed.
    fn place() -> (tempfile::TempDir, PathBuf) {
        let held = tempfile::tempdir().expect("a folder");
        let place = held.path().canonicalize().expect("it is there");
        (held, place)
    }

    #[test]
    fn a_folder_that_was_not_looked_at_is_asked_about() {
        let why = "the look was cut off".to_owned();
        assert_eq!(StartedIn::unseen(None, why.clone()), StartedIn::Here);
        assert_eq!(
            StartedIn::unseen(Some("/home/dana/project".to_owned()), why.clone()),
            StartedIn::Lost(Lost {
                folder: PathBuf::from("/home/dana/project"),
                why: Why::Unread(why),
            })
        );
    }

    fn started(folder: &Path, here: Option<&Path>) -> StartedIn {
        StartedIn::of(folder.to_str(), here)
    }

    fn why(folder: &Path) -> Why {
        match started(folder, None) {
            StartedIn::Lost(lost) => {
                assert_eq!(lost.folder, folder);
                lost.why
            }
            other => panic!("it can be used: {other:?}"),
        }
    }

    #[test]
    fn a_chat_goes_on_in_its_own_folder_when_that_is_there() {
        let (_held, place) = place();
        let ledger = place.join("ledger");
        fs::create_dir(&ledger).expect("a project");
        assert_eq!(started(&ledger, Some(&ledger)), StartedIn::Here);
        assert_eq!(StartedIn::of(None, Some(&ledger)), StartedIn::Here);
        let elsewhere = StartedIn::Elsewhere(ledger.clone());
        assert_eq!(started(&ledger, Some(&place)), elsewhere);
        // Tools that are off work in no folder.
        assert_eq!(started(&ledger, None), elsewhere);
    }

    #[test]
    fn a_folder_that_is_gone_is_not_used() {
        let (_held, place) = place();
        assert_eq!(why(&place.join("ledger")), Why::Gone);
        let file = place.join("file");
        fs::write(&file, "text").expect("a file");
        assert_eq!(why(&file), Why::NoFolder);
        assert_eq!(why(&file.join("ledger")), Why::Gone);
    }

    #[test]
    fn a_second_look_sees_what_became_of_the_folder() {
        let (_held, place) = place();
        let ledger = place.join("ledger");
        fs::create_dir(&ledger).expect("a project");
        let first = started(&ledger, None);
        assert_eq!(first.again(), first);
        assert_eq!(first.elsewhere(), Some(ledger.as_path()));
        fs::remove_dir(&ledger).expect("it goes");
        let gone = first.again();
        assert_eq!(gone, started(&ledger, None));
        assert_eq!(gone.elsewhere(), None);
        fs::create_dir(&ledger).expect("it is back");
        assert_eq!(gone.again(), first);
        assert_eq!(StartedIn::Here.again(), StartedIn::Here);
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_now_leads_elsewhere_is_told_with_where() {
        use std::os::unix::fs::symlink;

        let (_held, place) = place();
        let other = place.join("other");
        fs::create_dir_all(other.join("ledger")).expect("another project");
        let link = place.join("link");
        symlink(&other, &link).expect("a link");
        assert_eq!(why(&link), Why::LeadsTo(other.clone()));
        // Also when the link is on the way.
        assert_eq!(
            why(&link.join("ledger")),
            Why::LeadsTo(other.join("ledger"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_nobody_may_read_is_not_used() {
        use std::os::unix::fs::PermissionsExt as _;

        let (_held, place) = place();
        let ledger = place.join("ledger");
        fs::create_dir(&ledger).expect("a project");
        let allow = |mode| fs::set_permissions(&ledger, fs::Permissions::from_mode(mode));
        allow(0o000).expect("it is closed");
        // The system's administrator can read it all the same.
        let closed = fs::read_dir(&ledger).is_err();
        let seen = started(&ledger, None);
        allow(0o700).expect("it is open again");
        let unread = matches!(&seen, StartedIn::Lost(lost) if matches!(lost.why, Why::Unread(_)));
        assert_eq!(unread, closed, "{seen:?}");
    }
}
