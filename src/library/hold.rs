//! One chat is written from one window at a time.
//!
//! Two windows of the app can run on the same file of chats. If both
//! wrote to one chat, their turns would end up mixed in one history. So
//! whoever means to write to a chat, or to delete it, first takes a lock
//! on a file named after the chat, beside the chats' file, and keeps it
//! for as long as the chat is open. The operating system lets the lock go
//! when the app ends, however it ends, so an app that crashed leaves
//! nothing to clean up.
//!
//! The lock is a resource of the process, like an open file. Nothing is
//! shared through it: whoever holds the [`Hold`] has the chat.

use std::collections::HashSet;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};

use acton_reactive::prelude::runtime::task;

use super::id::ChatId;
use super::owner;
use super::place::Place;

/// The folder, beside the chats' file, with a lock file for each chat
/// that is or was open.
const FOLDER: &str = "chat-locks";

/// Where the chats of one file are locked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Locks {
    /// `None` when the chats are kept in memory: no other window can
    /// reach those.
    folder: Option<PathBuf>,
}

/// A chat held open by this app. Dropping it lets the chat go.
#[derive(Debug)]
pub struct Hold {
    /// Held for its lock, never read or written. `None` where there is
    /// nothing to lock.
    file: Option<(File, PathBuf)>,
}

/// The ending of a chat's lock file.
const ENDING: &str = ".lock";

/// How often a lock is tried again when its file was removed in between.
const TRIES: usize = 3;

/// What became of an attempt to take a chat.
#[derive(Debug)]
pub(super) enum Claim {
    /// This app has the chat until the hold is dropped.
    Held(Hold),
    /// A window has it open: another app's, or this one's.
    Open,
    /// The lock could not be taken for a reason that has nothing to do
    /// with another window: the folder cannot be written, or the file
    /// system does not lock files. The chat is not protected.
    Unprotected(String),
}

impl Locks {
    /// The locks for the chats kept at `place`.
    pub(super) fn of(place: &Place) -> Self {
        let folder = match place {
            Place::File(file) => Some(beside(file).join(FOLDER)),
            Place::Memory(_) => None,
        };
        Self { folder }
    }

    /// Tries to take `chat`, without waiting for whoever has it.
    ///
    /// This touches the disk, so it is called from a task and never from
    /// an actor's handler: see [`Locks::claim`].
    fn claim_now(&self, chat: &ChatId) -> Claim {
        let Some(folder) = &self.folder else {
            return Claim::Held(Hold { file: None });
        };
        if let Err(error) = owner::folder(folder) {
            return Claim::Unprotected(format!("the folder for chat locks: {error}"));
        }
        let path = folder.join(format!("{chat}{ENDING}"));
        for _ in 0..TRIES {
            let file = match owner::file(&path) {
                Ok(file) => file,
                Err(error) => {
                    return Claim::Unprotected(format!("the chat's lock file: {error}"));
                }
            };
            match file.try_lock() {
                // A lock file is removed by whoever holds it. One that
                // was removed between opening it and locking it is a
                // file nobody else will ever find, so its lock protects
                // nothing: the one that has the name now is taken.
                Ok(()) if !owner::is_at(&file, &path) => {}
                Ok(()) => {
                    return Claim::Held(Hold {
                        file: Some((file, path)),
                    });
                }
                Err(TryLockError::WouldBlock) => return Claim::Open,
                Err(TryLockError::Error(error)) => {
                    return Claim::Unprotected(format!("the chat's lock file: {error}"));
                }
            }
        }
        Claim::Unprotected("the chat's lock file kept being removed".to_owned())
    }

    /// Removes the lock files of chats that are not kept and that nobody
    /// has open, and says how many.
    ///
    /// Every new chat gets a lock file before anything is said in it, and
    /// a chat in which nothing was said is never saved. Its file would
    /// stay for good. A chat another window has open, saved or not, is
    /// held there and is left alone, and so is any file that is not named
    /// after a chat.
    fn clear_now(&self, kept: &HashSet<ChatId>) -> usize {
        let Some(folder) = &self.folder else {
            return 0;
        };
        let Ok(files) = fs::read_dir(folder) else {
            return 0;
        };
        let names = files
            .filter_map(Result::ok)
            .map(|file| file.file_name().to_string_lossy().into_owned());
        let mut cleared = 0;
        for chat in unkept(names, kept) {
            if let Claim::Held(hold) = self.claim_now(&chat) {
                hold.retire();
                cleared += 1;
            }
        }
        cleared
    }

    /// Removes the lock files of chats that are not kept and that nobody
    /// has open, on the pool for work that blocks. Says how many.
    pub(super) async fn clear(&self, kept: HashSet<ChatId>) -> usize {
        let locks = self.clone();
        task::spawn_blocking(move || locks.clear_now(&kept))
            .await
            .unwrap_or(0)
    }

    /// Tries to take `chat`, without waiting for whoever has it.
    ///
    /// The work on the disk is done on the actors' pool for work that
    /// blocks, so this can be awaited from a task of theirs and from the
    /// engine's start alike.
    pub(super) async fn claim(&self, chat: &ChatId) -> Claim {
        let (locks, chat) = (self.clone(), chat.clone());
        task::spawn_blocking(move || locks.claim_now(&chat))
            .await
            .unwrap_or_else(|error| Claim::Unprotected(format!("taking the lock: {error:?}")))
    }
}

/// The chats that have a lock file and are not among the kept ones. A
/// file that is not named after a chat is nobody's to touch.
fn unkept(names: impl Iterator<Item = String>, kept: &HashSet<ChatId>) -> Vec<ChatId> {
    names
        .filter_map(|name| ChatId::of_session(name.strip_suffix(ENDING)?))
        .filter(|chat| !kept.contains(chat))
        .collect()
}

impl Hold {
    /// Lets the chat go for good, because the chat is gone: its lock file
    /// goes with it.
    pub(super) fn retire(self) {
        if let Some((file, path)) = self.file {
            // Removed while still held, so nobody takes it in between.
            if let Err(error) = fs::remove_file(&path) {
                tracing::debug!(%error, "a deleted chat's lock file stays");
            }
            drop(file);
        }
    }
}

/// The folder a file is in. The locks belong to the file and not to the
/// path it was reached by: a link to its folder shares the folder's locks.
fn beside(file: &Path) -> PathBuf {
    let folder = file
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::super::place::Unsaved;
    use super::*;

    fn locks() -> (tempfile::TempDir, Locks) {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let locks = Locks::of(&Place::File(folder.path().join("chats.db")));
        (folder, locks)
    }

    #[test]
    fn a_chat_is_held_once_and_free_again_when_let_go() {
        let (_folder, locks) = locks();
        let chat = ChatId::new();

        let Claim::Held(hold) = locks.claim_now(&chat) else {
            panic!("a chat nobody has open can be taken");
        };
        // A second window, or this one a second time.
        assert!(matches!(locks.claim_now(&chat), Claim::Open));
        // Another chat is nobody's business.
        assert!(matches!(locks.claim_now(&ChatId::new()), Claim::Held(_)));

        drop(hold);
        assert!(matches!(locks.claim_now(&chat), Claim::Held(_)));
    }

    #[test]
    fn two_apps_on_one_file_share_its_locks() {
        let (folder, locks) = locks();
        let other = Locks::of(&Place::File(folder.path().join("chats.db")));
        let chat = ChatId::new();

        let Claim::Held(_hold) = locks.claim_now(&chat) else {
            panic!("a chat nobody has open can be taken");
        };
        assert!(matches!(other.claim_now(&chat), Claim::Open));
    }

    #[test]
    fn the_locks_are_beside_the_chats_and_their_owners_alone() {
        let (folder, locks) = locks();
        let chat = ChatId::new();
        let Claim::Held(_hold) = locks.claim_now(&chat) else {
            panic!("a chat nobody has open can be taken");
        };

        let lock = folder
            .path()
            .canonicalize()
            .expect("the scratch folder is there")
            .join(FOLDER)
            .join(format!("{chat}.lock"));
        assert!(lock.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |path: &Path| {
                fs::metadata(path)
                    .expect("it was just made")
                    .permissions()
                    .mode()
                    & 0o777
            };
            assert_eq!(mode(&lock), 0o600);
            assert_eq!(mode(lock.parent().expect("it is in a folder")), 0o700);
        }
    }

    #[test]
    fn only_the_lock_files_of_chats_that_are_not_kept_are_cleared() {
        let (kept, gone) = (ChatId::new(), ChatId::new());
        let names = [
            format!("{kept}{ENDING}"),
            format!("{gone}{ENDING}"),
            "notes.txt".to_owned(),
            format!("main{ENDING}"),
            format!("{gone}"),
        ];
        let kept = HashSet::from([kept]);
        assert_eq!(unkept(names.into_iter(), &kept), [gone]);
    }

    #[test]
    fn a_chat_that_was_never_saved_leaves_no_lock_file() {
        let (folder, locks) = locks();
        let (saved, unsaved, open) = (ChatId::new(), ChatId::new(), ChatId::new());
        for chat in [&saved, &unsaved] {
            assert!(matches!(locks.claim_now(chat), Claim::Held(_)));
        }
        // An unsaved chat that a window still has open.
        let Claim::Held(_open) = locks.claim_now(&open) else {
            panic!("a chat nobody has open can be taken");
        };
        let stray = folder.path().join(FOLDER).join("notes.txt");
        fs::write(&stray, "not a lock").expect("the folder is there");

        let cleared = locks.clear_now(&HashSet::from([saved.clone()]));

        assert_eq!(cleared, 1);
        let mut left: Vec<String> = fs::read_dir(folder.path().join(FOLDER))
            .expect("the folder stays")
            .filter_map(Result::ok)
            .map(|file| file.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let mut expected = vec![
            format!("{saved}{ENDING}"),
            format!("{open}{ENDING}"),
            "notes.txt".to_owned(),
        ];
        expected.sort();
        assert_eq!(left, expected);
    }

    #[test]
    fn a_lock_file_that_was_removed_meanwhile_is_not_the_lock() {
        let (folder, locks) = locks();
        let chat = ChatId::new();
        let path = folder
            .path()
            .canonicalize()
            .expect("the scratch folder is there")
            .join(FOLDER)
            .join(format!("{chat}{ENDING}"));
        let Claim::Held(first) = locks.claim_now(&chat) else {
            panic!("a chat nobody has open can be taken");
        };
        // What a window that was slower would have in hand: the file as
        // it was before the first one removed it.
        let late = File::open(&path).expect("the lock file is there");
        first.retire();
        assert!(late.try_lock().is_ok());
        assert!(!owner::is_at(&late, &path));

        // Whoever comes now gets a file under the name, and is alone
        // with it.
        let Claim::Held(_now) = locks.claim_now(&chat) else {
            panic!("the chat is free");
        };
        assert!(matches!(locks.claim_now(&chat), Claim::Open));
    }

    #[test]
    fn a_deleted_chat_takes_its_lock_file_with_it() {
        let (folder, locks) = locks();
        let chat = ChatId::new();
        let Claim::Held(hold) = locks.claim_now(&chat) else {
            panic!("a chat nobody has open can be taken");
        };

        hold.retire();
        let left = fs::read_dir(folder.path().join(FOLDER))
            .expect("the folder stays")
            .count();
        assert_eq!(left, 0);
    }

    #[test]
    fn chats_kept_in_memory_need_no_lock_and_make_no_file() {
        let locks = Locks::of(&Place::Memory(Unsaved::Driven));
        let chat = ChatId::new();

        // Nobody else can reach them, so the same chat is free every time.
        assert!(matches!(locks.claim_now(&chat), Claim::Held(_)));
        assert!(matches!(locks.claim_now(&chat), Claim::Held(_)));
    }

    #[test]
    fn a_folder_that_cannot_be_made_leaves_the_chat_unprotected() {
        let folder = tempfile::tempdir().expect("a scratch folder");
        // A file where the folder of locks should be.
        fs::write(folder.path().join(FOLDER), b"").expect("the file is made");
        let locks = Locks::of(&Place::File(folder.path().join("chats.db")));

        assert!(matches!(
            locks.claim_now(&ChatId::new()),
            Claim::Unprotected(_)
        ));
    }
}
