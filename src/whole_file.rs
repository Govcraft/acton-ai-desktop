//! Writing a file so that it is there as a whole, or as it was before.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::Path;

use mti::prelude::*;

/// Makes `text` the content of `file`. It is written to a new file in the
/// same folder and moved into place once all of it is on the disk, so a full
/// disk or a crash leaves an older file as it was, and never half of one.
///
/// # Errors
///
/// When the folder takes no new file, or the disk has no room.
pub fn put(file: &Path, text: &str) -> io::Result<()> {
    put_with(file, |new| new.write_all(text.as_bytes()))
}

fn put_with(file: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    // A link stays one: what it leads to is replaced.
    let place = fs::canonicalize(file).unwrap_or_else(|_| file.to_owned());
    let beside = place.with_file_name(format!(".{}", "new".create_type_id::<V7>()));
    let written = fill(&beside, &place, write).and_then(|()| fs::rename(&beside, &place));
    if written.is_err() {
        // It may never have been made. Why nothing was written is what counts.
        let _ = fs::remove_file(&beside);
    }
    written
}

/// Writes the new file `beside` the one it is to replace.
fn fill(
    beside: &Path,
    place: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let mut new = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(beside)?;
    if let Ok(old) = fs::metadata(place) {
        // Who may read it is not for this to change.
        fs::set_permissions(beside, old.permissions())?;
    }
    write(&mut new)?;
    new.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .expect("the folder is read")
            .map(|entry| entry.expect("an entry").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_new_file_and_one_that_is_replaced_have_the_whole_text() {
        let folder = tempfile::tempdir().expect("there is room for a folder");
        let file = folder.path().join("facts.json");
        put(&file, "a much longer text").expect("the file is written");
        put(&file, "short").expect("the file is written again");
        assert_eq!(fs::read_to_string(&file).expect("it is read"), "short");
        assert_eq!(names(folder.path()), ["facts.json"]);
    }

    #[test]
    fn a_write_that_fails_halfway_leaves_the_old_file_as_it_was() {
        let folder = tempfile::tempdir().expect("there is room for a folder");
        let file = folder.path().join("facts.json");
        put(&file, "the older export").expect("the file is written");
        let written = put_with(&file, |new| {
            new.write_all(b"half")?;
            Err(io::ErrorKind::StorageFull.into())
        });
        let why = written.expect_err("the disk is full").kind();
        assert_eq!(why, io::ErrorKind::StorageFull);
        let text = fs::read_to_string(&file).expect("it is read");
        assert_eq!(text, "the older export");
        assert_eq!(names(folder.path()), ["facts.json"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_and_who_may_read_the_file_stay() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let folder = tempfile::tempdir().expect("there is room for a folder");
        let (file, link) = (folder.path().join("a.json"), folder.path().join("b.json"));
        put(&file, "old").expect("the file is written");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("it is private");
        symlink(&file, &link).expect("the link is made");
        put(&link, "new").expect("the file is written through the link");
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(&file).expect("it is read"), "new");
        let mode = fs::metadata(&file)
            .expect("it is there")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
