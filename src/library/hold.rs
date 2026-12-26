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
        let path = folder.join(format!("{chat}.lock"));
        let file = match owner::file(&path) {
            Ok(file) => file,
            Err(error) => return Claim::Unprotected(format!("the chat's lock file: {error}")),
        };
        match file.try_lock() {
            Ok(()) => Claim::Held(Hold {
                file: Some((file, path)),
            }),
            Err(TryLockError::WouldBlock) => Claim::Open,
            Err(TryLockError::Error(error)) => {
                Claim::Unprotected(format!("the chat's lock file: {error}"))
            }
        }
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
