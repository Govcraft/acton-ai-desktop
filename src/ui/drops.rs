//! Pictures that are dropped on the chat or pasted into the message box.
//!
//! What was dropped goes in the box as the paths of its files. The engine
//! says which of these texts are pictures, and a mention then takes the
//! text's place ([`acton_ai::mention::ReadPaste`]). Anything else stays the
//! text it is.

use std::path::PathBuf;

use acton_ai::mention::{PasteRead, Put, ReadPaste};
use gpui_kit::{ClipboardEntry, ClipboardItem};

/// What stands in the note about a copied picture that is no file.
pub(super) const NO_FILE: &str = "A copied picture that is no file can't go with a message. \
     Save it, and drop the file here or paste it.";

/// What was pasted, as far as the message box has to know.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Pasted {
    /// Text, which the box puts in by itself.
    Text,
    /// Files that were copied.
    Files(Vec<PathBuf>),
    /// A picture that is no file.
    Picture,
    /// Nothing the box could take.
    Nothing,
}

impl Pasted {
    /// What `item` is. Its text counts first, as it does for the box.
    pub(super) fn of(item: &ClipboardItem) -> Self {
        let mut files = Vec::new();
        let mut picture = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::String(text) if !text.text().is_empty() => return Self::Text,
                ClipboardEntry::String(_) => {}
                ClipboardEntry::ExternalPaths(paths) => files.extend_from_slice(paths.paths()),
                ClipboardEntry::Image(_) => picture = true,
            }
        }
        if !files.is_empty() {
            Self::Files(files)
        } else if picture {
            Self::Picture
        } else {
            Self::Nothing
        }
    }
}

/// `files` as they are put behind `before`: a line for each in a message,
/// and in a command the words a shell reads as their names.
pub(super) fn written(files: &[PathBuf], before: &str, in_command: bool) -> String {
    let names = files.iter().map(|file| file.to_string_lossy());
    let names = if in_command {
        names
            .map(|name| quoted(&name))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        names.collect::<Vec<_>>().join("\n")
    };
    let apart = !before.is_empty() && !before.ends_with(char::is_whitespace);
    if apart { format!(" {names}") } else { names }
}

/// `name` as one word of a command. A file's name is anybody's to choose, so
/// nothing in it may be read as more than a name.
fn quoted(name: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+,:@%".contains(c);
    if name.chars().all(plain) {
        name.to_owned()
    } else if cfg!(windows) {
        // No name holds this quote there.
        format!("\"{name}\"")
    } else {
        format!("'{}'", name.replace('\'', r"'\''"))
    }
}

/// The pastes of one message box that may be pictures.
#[derive(Debug, Default)]
pub(super) struct Drops {
    /// Those that nobody has read yet, each with where it stands in the
    /// box. One that came along with what was typed before stands nowhere.
    unread: Vec<(Option<usize>, ReadPaste)>,
    /// Those that are pictures, and the mentions of these.
    pictures: Vec<(ReadPaste, Vec<String>)>,
}

impl Drops {
    /// The engine is asked about `paste`, which stands at byte `at`.
    pub(super) fn asked(&mut self, at: Option<usize>, paste: ReadPaste) {
        self.unread.push((at, paste));
    }

    /// The engine has read a paste, and the box holds `text` with its cursor
    /// at byte `cursor`. Gives the change that puts mentions in the paste's
    /// place, if it is of pictures and still stands there.
    pub(super) fn read(&mut self, read: &PasteRead, text: &str, cursor: usize) -> Option<Put> {
        let asked = self
            .unread
            .iter()
            .position(|(_, paste)| paste.text == read.text)?;
        let (at, paste) = self.unread.remove(asked);
        if read.mentions.is_empty() {
            return None;
        }
        self.pictures.retain(|(known, _)| *known != paste);
        self.pictures.push((paste, read.mentions.clone()));
        let at = at?;
        let put = read.put(text, at, cursor)?;
        for later in self.unread.iter_mut().filter_map(|(at, _)| at.as_mut()) {
            if *later > at {
                *later = *later - put.range.len() + put.text.len();
            }
        }
        Some(put)
    }

    /// Nobody could say what `paste` is, so it stays the text it is.
    pub(super) fn unanswered(&mut self, paste: &ReadPaste) {
        if let Some(asked) = self.unread.iter().position(|(_, it)| it == paste) {
            self.unread.remove(asked);
        }
    }

    /// The pastes whose pictures `text` names. Another engine is asked about
    /// them again when the text goes there: it knows nothing of what the
    /// person dropped here.
    pub(super) fn named_in(&self, text: &str) -> Vec<ReadPaste> {
        self.pictures
            .iter()
            .filter(|(_, mentions)| mentions.iter().any(|mention| text.contains(mention)))
            .map(|(paste, _)| paste.clone())
            .collect()
    }

    /// How each of the pictures is named.
    pub(super) fn mentions(&self) -> Vec<String> {
        self.pictures
            .iter()
            .flat_map(|(_, mentions)| mentions)
            .cloned()
            .collect()
    }

    /// What the line under the box says while it names pictures that were
    /// dropped or pasted.
    pub(super) fn says(&self, text: &str) -> Option<String> {
        let named = self
            .pictures
            .iter()
            .flat_map(|(_, mentions)| mentions)
            .filter(|mention| text.contains(*mention))
            .count();
        match named {
            0 => None,
            1 => Some("The picture goes along with your message.".to_owned()),
            more => Some(format!("The {more} pictures go along with your message.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{ExternalPaths, Image, ImageFormat};

    use super::*;
    use crate::mention::testing::{PICTURE, Project};

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn copied_files_count_only_where_there_is_no_text() {
        let paths = || ClipboardEntry::ExternalPaths(ExternalPaths(files(&["/a", "/b"]).into()));
        let text = |text: &str| ClipboardEntry::String(text.to_owned().into());
        let picture = || {
            let image = Image::from_bytes(ImageFormat::Png, PICTURE.to_vec());
            ClipboardEntry::Image(image)
        };
        let of = |entries: Vec<ClipboardEntry>| Pasted::of(&ClipboardItem { entries });
        assert_eq!(of(vec![paths(), text("/a")]), Pasted::Text);
        assert_eq!(
            of(vec![picture(), paths()]),
            Pasted::Files(files(&["/a", "/b"]))
        );
        assert_eq!(of(vec![picture()]), Pasted::Picture);
        assert_eq!(of(vec![text("")]), Pasted::Nothing);
    }

    #[test]
    fn dropped_files_stand_apart_from_the_text_before_them() {
        let two = files(&["/a b.png", "/c.png"]);
        assert_eq!(written(&two, "", false), "/a b.png\n/c.png");
        assert_eq!(written(&two, "See ", false), "/a b.png\n/c.png");
        assert_eq!(written(&two, "See", false), " /a b.png\n/c.png");
    }

    #[cfg(not(windows))]
    #[test]
    fn a_name_in_a_command_is_one_word_whatever_it_holds() {
        let odd = files(&["/a.png", "/b c.png", "/it's;rm -rf $HOME.png"]);
        assert_eq!(
            written(&odd, "!ls ", true),
            r"/a.png '/b c.png' '/it'\''s;rm -rf $HOME.png'"
        );
        assert_eq!(quoted("/größe.png"), "'/größe.png'");
    }

    /// The pictures `a.png` and `b.png` and the text `c.txt`, in a folder of
    /// their own, and the engine's word about what is pasted.
    async fn reads(project: &Project, paste: &ReadPaste) -> PasteRead {
        let read = project.bridge.intents.read(paste.clone()).await;
        read.expect("the paste is read")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_mention_takes_the_place_of_a_picture_and_of_nothing_else() {
        let project = Project::with(&[
            ("a.png", PICTURE),
            ("b.png", PICTURE),
            ("c.txt", b"only text"),
        ])
        .await;
        let paste = |name: &str| {
            let path = project.folder().join(name);
            ReadPaste::new(path.to_str().expect("text")).expect("it is a path")
        };
        let (a, b, c) = (paste("a.png"), paste("b.png"), paste("c.txt"));
        let mut drops = Drops::default();
        let text = format!("See {} {} {}", a.text, b.text, c.text);
        let second = 5 + a.text.len();
        drops.asked(Some(4), a.clone());
        drops.asked(Some(second), b.clone());
        drops.asked(Some(second + 1 + b.text.len()), c.clone());

        // The second one is found where the first left it.
        let put = drops.read(&reads(&project, &a).await, &text, text.len());
        let text = put.expect("a picture").applied_to(&text);
        let put = drops.read(&reads(&project, &b).await, &text, text.len());
        let text = put.expect("a picture").applied_to(&text);
        assert_eq!(drops.read(&reads(&project, &c).await, &text, 0), None);
        assert_eq!(text, format!("See @a.png @b.png {}", c.text));
        assert!(drops.unread.is_empty());

        assert_eq!(drops.named_in(&text), [a, b.clone()]);
        assert_eq!(drops.named_in("See @b.png"), std::slice::from_ref(&b));
        assert!(drops.says(&text).is_some_and(|says| says.contains('2')));
        assert!(drops.says("See @b.png").is_some());
        assert_eq!(drops.says("See"), None);

        // The box holds something else by now, or never held it.
        drops.asked(Some(0), b.clone());
        assert_eq!(drops.read(&reads(&project, &b).await, "", 0), None);
        let mut next = Drops::default();
        next.asked(None, b.clone());
        assert_eq!(next.read(&reads(&project, &b).await, &b.text, 0), None);
        assert_eq!(next.named_in("See @b.png"), std::slice::from_ref(&b));

        next.asked(Some(0), c.clone());
        next.unanswered(&c);
        assert!(next.unread.is_empty());
        project.close().await;
    }
}
