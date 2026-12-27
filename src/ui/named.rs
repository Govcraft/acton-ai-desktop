//! What a text for the message box names behind an `@`, when it goes along
//! to another folder.
//!
//! Such a name is looked for in the folder the tools work in, so there it
//! means another file or none. A picture the person dropped is the same
//! picture everywhere: its name is written out as the full path, and the
//! engine of the other folder is asked about it as if it was dropped there.

use std::ops::Range;
use std::path::{Path, PathBuf};

use acton_ai::mention::{ReadPaste, mention_at};
use acton_ai::shell::command_in;

/// What can stand right behind a name and belong to the sentence.
const ENDS: &[char] = &['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '"'];

/// A text on its way to another folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Taken {
    /// The text, with the pictures as full paths.
    pub(super) text: String,
    /// These paths, each with the byte it stands at.
    pub(super) dropped: Vec<(Option<usize>, ReadPaste)>,
    /// What is still named as it was in the folder before.
    pub(super) names: Vec<String>,
}

/// Takes `text` out of `folder`, where its names were picked. `pictures` are
/// the names in it that are of pictures the person dropped.
///
/// Only what is there counts as named: an `@` stands in front of other words
/// too. So this reads the disk.
pub(super) fn taken(text: &str, pictures: &[String], folder: Option<&Path>) -> Taken {
    let mut taken = Taken::default();
    // A command names its files in the shell's way.
    let folder = folder.filter(|_| command_in(text.trim()).is_none());
    let mut copied = 0;
    for word in folder.map(|_| words(text)).unwrap_or_default() {
        let Some((name, file)) = folder.and_then(|folder| file_in(folder, &text[word.clone()]))
        else {
            continue;
        };
        let picture = pictures
            .iter()
            .any(|picture| picture == name)
            .then(|| file.to_str().and_then(ReadPaste::new))
            .flatten();
        if let Some(paste) = picture {
            taken.text.push_str(&text[copied..word.start]);
            copied = word.start + name.len();
            let at = taken.text.len();
            taken.text.push_str(&paste.text);
            taken.dropped.push((Some(at), paste));
        } else if !taken.names.iter().any(|known| known == name) {
            taken.names.push(name.to_owned());
        }
    }
    taken.text.push_str(&text[copied..]);
    taken
}

/// Whether `text` still names one of `names`.
pub(super) fn names_any(text: &str, names: &[String]) -> bool {
    !names.is_empty()
        && words(text).into_iter().any(|word| {
            let word = &text[word];
            names
                .iter()
                .any(|name| readings(word).any(|reading| reading == name))
        })
}

/// The words of `text` that begin with an `@` and name something.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    for (at, _) in text.match_indices('@') {
        if words.last().is_some_and(|last| at < last.end) {
            continue;
        }
        // Behind the `@` alone, so a quote that is still open is no name.
        let word = mention_at(text, at + 1).map(|mention| mention.range);
        words.extend(word.filter(|word| word.start == at && word.len() > 1));
    }
    words
}

/// The ways to read a word, with less and less of what ends a sentence.
fn readings(word: &str) -> impl Iterator<Item = &str> {
    // The quote at the end of a name in quotes is the name's own.
    let shortest = if word.starts_with("@\"") {
        word.len()
    } else {
        word.trim_end_matches(ENDS).len()
    };
    (shortest.max(2)..=word.len())
        .rev()
        .filter_map(|end| word.get(..end))
}

/// What `word` names in `folder`, as it is written and where that is.
fn file_in<'a>(folder: &Path, word: &'a str) -> Option<(&'a str, PathBuf)> {
    readings(word).find_map(|name| {
        let quoted = name.starts_with("@\"");
        let typed = mention_at(name, name.len() - usize::from(quoted))?.typed;
        let file = folder.join(typed);
        file.exists().then_some((name, file))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with a text, a picture and one with a space in its name.
    fn project() -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("a folder");
        for name in ["notes.md", "a.png", "my shot.png"] {
            std::fs::write(folder.path().join(name), "x").expect("a file");
        }
        folder
    }

    fn pictures() -> Vec<String> {
        vec!["@a.png".to_owned(), "@\"my shot.png\"".to_owned()]
    }

    #[test]
    fn a_picture_goes_along_by_its_full_path() {
        let folder = project();
        let at = |name: &str| folder.path().join(name).display().to_string();
        let text = "See @a.png, @\"my shot.png\" and @notes.md.";
        let taken = taken(text, &pictures(), Some(folder.path()));
        assert_eq!(
            taken.text,
            format!("See {}, {} and @notes.md.", at("a.png"), at("my shot.png"))
        );
        assert_eq!(taken.names, ["@notes.md"]);
        assert_eq!(taken.dropped.len(), 2);
        for (stands, paste) in &taken.dropped {
            let from = stands.expect("it stands in the text");
            assert!(taken.text[from..].starts_with(&paste.text));
        }
    }

    #[test]
    fn a_picture_that_was_only_named_stays_a_name() {
        let folder = project();
        let taken = taken("@a.png and @a.png", &[], Some(folder.path()));
        assert_eq!(taken.text, "@a.png and @a.png");
        assert_eq!(taken.names, ["@a.png"]);
        assert!(taken.dropped.is_empty());
    }

    #[test]
    fn what_was_named_two_folders_ago_is_still_told_of() {
        use crate::ui::window::Brought;

        let folder = project();
        let draft = "See @a.png, @notes.md and @older.md";
        let mut brought = Brought {
            draft: draft.to_owned(),
            names: vec!["@older.md".to_owned()],
            ..Brought::default()
        };
        brought.takes(taken(draft, &pictures(), Some(folder.path())));
        let picture = folder.path().join("a.png");
        assert_eq!(
            brought.draft,
            format!("See {}, @notes.md and @older.md", picture.display())
        );
        assert_eq!(brought.names, ["@notes.md", "@older.md"]);
        assert_eq!(brought.dropped.len(), 1);
    }

    #[test]
    fn an_at_sign_that_names_no_file_is_left_alone() {
        let folder = project();
        for text in ["ask @dana", "me@a.png", "@\"notes.md", "@", "!cat @a.png"] {
            let taken = taken(text, &pictures(), Some(folder.path()));
            assert_eq!(taken.text, text);
            assert_eq!(taken.names, <[String; 0]>::default(), "{text}");
            assert!(taken.dropped.is_empty(), "{text}");
        }
        // Without tools nothing was named.
        let nowhere = taken("@a.png", &pictures(), None);
        assert_eq!(nowhere.text, "@a.png");
        assert!(nowhere.names.is_empty() && nowhere.dropped.is_empty());
    }

    #[test]
    fn a_name_is_there_until_the_text_has_it_no_more() {
        let names = ["@notes.md".to_owned(), "@\"my shot.png\"".to_owned()];
        assert!(names_any("read @notes.md, please", &names));
        assert!(names_any("read @\"my shot.png\"", &names));
        assert!(!names_any("read @notes.mdx", &names));
        assert!(!names_any("read notes.md", &names));
        assert!(!names_any("read @notes.md", &[]));
    }
}
