//! Files and folders that are their owner's alone.
//!
//! What the person said is in the chats' file, and which chats they have
//! is in the names beside it. Neither is for anyone else on the machine.

#[cfg(unix)]
mod system {
    use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
    use std::io;
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
    use std::path::Path;

    pub(in crate::library) fn folder(folder: &Path) -> io::Result<()> {
        if folder.is_dir() {
            return Ok(());
        }
        DirBuilder::new().recursive(true).mode(0o700).create(folder)
    }

    pub(in crate::library) fn file(file: &Path) -> io::Result<File> {
        let opened = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(file)?;
        // The mode above is only for a file this call makes.
        fs::set_permissions(file, Permissions::from_mode(0o600))?;
        Ok(opened)
    }

    pub(in crate::library) fn new_file(file: &Path) -> io::Result<File> {
        OpenOptions::new()
            .create_new(true)
            .append(true)
            .mode(0o600)
            .open(file)
    }

    pub(in crate::library) fn is_at(opened: &File, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        match (opened.metadata(), fs::metadata(path)) {
            (Ok(opened), Ok(named)) => opened.dev() == named.dev() && opened.ino() == named.ino(),
            _ => false,
        }
    }
}

#[cfg(not(unix))]
mod system {
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::path::Path;

    pub(in crate::library) fn folder(folder: &Path) -> io::Result<()> {
        fs::create_dir_all(folder)
    }

    pub(in crate::library) fn file(file: &Path) -> io::Result<File> {
        OpenOptions::new().create(true).append(true).open(file)
    }

    pub(in crate::library) fn new_file(file: &Path) -> io::Result<File> {
        OpenOptions::new().create_new(true).append(true).open(file)
    }

    pub(in crate::library) fn is_at(_opened: &File, path: &Path) -> bool {
        // A file that is open cannot be replaced under its name here.
        fs::metadata(path).is_ok()
    }
}

/// Makes the folder and whatever is missing above it. Only a folder this
/// call makes is closed to others: one that was there is the person's to
/// arrange.
pub(super) use system::folder;

/// Opens the file, making it if it is not there, and closes it to
/// everyone but its owner either way. Nothing in it is changed.
pub(super) use system::file;

/// Makes a file that is not there yet, for its owner alone. Fails when
/// one with that name is.
pub(super) use system::new_file;

/// Whether the name still leads to the file that was opened by it. It
/// does not once the file was removed, or removed and made again.
pub(super) use system::is_at;
