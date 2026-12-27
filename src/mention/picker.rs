//! Picking a file for the `@` that is being typed.
//!
//! Nothing here draws or waits. A front end says what the text is and where
//! the cursor stands, passes on what was found, and asks what to show.

use std::ops::Range;
use std::sync::Arc;

use acton_ai::mention::{FilesFound, MatchKind, Mention, mention_at};
use acton_ai::shell::command_in;

use super::Intent;

/// A way through the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// To the one above.
    Up,
    /// To the one below.
    Down,
}

/// What a pick changes in the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    /// The bytes of the text that go.
    pub range: Range<usize>,
    /// What comes in their place. The cursor belongs behind it.
    pub insert: String,
}

/// Why no list is open though the cursor is in a mention.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shut {
    /// The person closed it. It stays closed for the mention that begins
    /// here.
    Left(usize),
    /// The text was put there whole, with the cursor in this mention. Going
    /// on with it opens the list.
    Resting(Mention),
}

impl Shut {
    fn holds_for(&self, mention: &Mention) -> bool {
        match self {
            Self::Left(start) => *start == mention.range.start,
            Self::Resting(rests) => rests == mention,
        }
    }
}

/// The list of files for the mention the cursor is in.
#[derive(Debug, Default)]
pub struct Picker {
    /// The mention, while a list is open for it.
    at: Option<Mention>,
    shut: Option<Shut>,
    /// The newest answer for this mention. It stays on screen until the
    /// answer to the next letter is there.
    found: Option<FilesFound>,
    chosen: usize,
    /// Whether the person chose, rather than leaving it at the first.
    stepped: bool,
}

/// The mention the cursor is in. A command of the person's own has none: it
/// goes to a shell as it is.
fn mention(text: &str, cursor: usize) -> Option<Mention> {
    if command_in(text.trim()).is_some() {
        return None;
    }
    mention_at(text, cursor)
}

impl Picker {
    /// The text or the cursor may have changed. Gives what is to be said
    /// about it to whoever finds the files, if anything.
    pub fn moved(&mut self, text: &str, cursor: usize) -> Option<Intent> {
        let now = mention(text, cursor);
        if let (Some(shut), Some(now)) = (&self.shut, &now)
            && shut.holds_for(now)
        {
            return self.close();
        }
        self.shut = None;
        let Some(now) = now else {
            return self.close();
        };
        let typed = Arc::from(now.typed.as_str());
        let before = self.at.replace(now);
        let (same, asked) = before
            .zip(self.at.as_ref())
            .map_or((false, false), |(was, is)| {
                let same = was.range.start == is.range.start;
                (same, same && was.typed == is.typed)
            });
        if !same {
            self.forget();
        }
        (!asked).then_some(Intent::Find { typed })
    }

    /// `text` was put in the box whole, with the cursor at `cursor`. A
    /// message that comes back opens no list by itself.
    pub fn rest(&mut self, text: &str, cursor: usize) -> Option<Intent> {
        self.shut = mention(text, cursor).map(Shut::Resting);
        self.close()
    }

    /// The person closed the list.
    pub fn leave(&mut self) -> Option<Intent> {
        if let Some(at) = &self.at {
            self.shut = Some(Shut::Left(at.range.start));
        }
        self.close()
    }

    fn close(&mut self) -> Option<Intent> {
        self.forget();
        self.at.take().map(|_| Intent::Stop)
    }

    fn forget(&mut self) {
        self.found = None;
        self.chosen = 0;
        self.stepped = false;
    }

    /// An answer came. One to something that is not typed any more is
    /// passed over. A second answer to the same keeps what the person chose.
    pub fn found(&mut self, found: FilesFound) {
        if self.at.as_ref().is_none_or(|at| at.typed != found.typed) {
            return;
        }
        let kept = self
            .found
            .as_ref()
            .filter(|before| self.stepped && before.typed == found.typed)
            .and_then(|before| before.matches.get(self.chosen))
            .and_then(|chosen| {
                found
                    .matches
                    .iter()
                    .position(|file| file.insert == chosen.insert)
            });
        self.chosen = kept.unwrap_or_default();
        self.stepped = kept.is_some();
        self.found = Some(found);
    }

    /// What to show, while a list is open and there is an answer for it.
    #[must_use]
    pub const fn list(&self) -> Option<&FilesFound> {
        self.found.as_ref()
    }

    /// Which of the files a pick takes, counted from 0.
    #[must_use]
    pub const fn chosen(&self) -> usize {
        self.chosen
    }

    /// Whether there is a file to step to or to pick.
    #[must_use]
    pub fn offers(&self) -> bool {
        self.list().is_some_and(|found| !found.matches.is_empty())
    }

    /// Chooses the next file that `way`, around the end of the list.
    pub fn step(&mut self, way: Way) {
        let count = self.list().map_or(0, |found| found.matches.len());
        if count == 0 {
            return;
        }
        self.chosen = match way {
            Way::Up => self.chosen.checked_sub(1).unwrap_or(count - 1),
            Way::Down => (self.chosen + 1) % count,
        };
        self.stepped = true;
    }

    /// Whether the chosen file stands in `text` already, written out. There
    /// is nothing left to pick then.
    #[must_use]
    pub fn is_written(&self, text: &str) -> bool {
        self.at
            .as_ref()
            .zip(self.list())
            // A list for what was typed before says nothing about this.
            .filter(|(at, found)| at.typed == found.typed)
            .and_then(|(at, found)| {
                let file = found.matches.get(self.chosen)?;
                Some(text.get(at.range.clone())? == file.insert)
            })
            .unwrap_or_default()
    }

    /// Takes the file at `place`, or the chosen one. A file is finished
    /// with a space. A folder is not finished: what is in it comes next,
    /// and the list stays until that is there.
    #[must_use]
    pub fn pick(&self, text: &str, place: Option<usize>) -> Option<Pick> {
        let mut range = self.at.as_ref()?.range.clone();
        let file = self
            .list()?
            .matches
            .get(place.unwrap_or(self.chosen))?
            .clone();
        let mut insert = file.insert;
        if file.kind != MatchKind::Folder {
            // A space that is there already is the one it is finished with.
            let next = text.get(range.end..).and_then(|rest| rest.chars().next());
            let space = next.filter(|next| next.is_whitespace());
            range.end += space.map_or(0, char::len_utf8);
            insert.push(space.unwrap_or(' '));
        }
        Some(Pick { range, insert })
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{PICTURE, Project};
    use super::*;

    const FILES: &[(&str, &[u8])] = &[
        ("src/main.rs", b"fn main() {}"),
        ("src/matter.rs", b""),
        ("my plan.png", PICTURE),
    ];

    fn find(typed: &str) -> Option<Intent> {
        Some(Intent::Find {
            typed: Arc::from(typed),
        })
    }

    /// The picker after `text` was typed and its answer came.
    async fn open(project: &mut Project, text: &str) -> Picker {
        let mut picker = Picker::default();
        let Some(Intent::Find { typed }) = picker.moved(text, text.len()) else {
            panic!("{text} asks for files");
        };
        picker.found(project.found(&typed).await);
        picker
    }

    fn names(picker: &Picker) -> Vec<&str> {
        picker
            .list()
            .into_iter()
            .flat_map(|found| &found.matches)
            .map(|file| file.shown.as_str())
            .collect()
    }

    /// `text` with the pick in it.
    fn picked(text: &str, pick: &Pick) -> String {
        let mut text = text.to_owned();
        text.replace_range(pick.range.clone(), &pick.insert);
        text
    }

    #[test]
    fn files_are_asked_for_once_for_what_is_typed_and_not_for_a_command() {
        let mut picker = Picker::default();
        assert_eq!(picker.moved("See ", 4), None);
        assert_eq!(picker.moved("See @", 5), find(""));
        assert_eq!(picker.moved("See @", 5), None);
        assert_eq!(picker.moved("See @m", 6), find("m"));
        // The cursor alone moved, and what stands before it is what counts.
        assert_eq!(picker.moved("See @m", 5), find(""));
        assert_eq!(picker.moved("See @m", 3), Some(Intent::Stop));
        assert_eq!(picker.moved("See @m", 3), None);
        for text in ["me@example.com", "!cat @m", "  !cat @m"] {
            assert_eq!(picker.moved(text, text.len()), None, "{text}");
        }
    }

    #[test]
    fn a_list_the_person_closed_stays_closed_for_that_mention() {
        let mut picker = Picker::default();
        picker.moved("See @m", 6);
        assert_eq!(picker.leave(), Some(Intent::Stop));
        assert_eq!(picker.leave(), None);
        assert_eq!(picker.moved("See @ma", 7), None);
        // The next one opens, and so does this one after going away.
        assert_eq!(picker.moved("See @ma @", 9), find(""));
        assert_eq!(picker.moved("See @ma @", 7), find("ma"));
    }

    #[test]
    fn a_text_that_comes_back_opens_no_list_until_it_is_gone_on_with() {
        let mut picker = Picker::default();
        assert_eq!(picker.rest("See @ma", 7), None);
        assert_eq!(picker.moved("See @ma", 7), None);
        assert_eq!(picker.moved("See @mai", 8), find("mai"));
        // One that takes the place of a text with a list closes it.
        assert_eq!(picker.rest("Hello", 5), Some(Intent::Stop));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pick_writes_the_file_out_and_goes_on_behind_it() {
        let mut project = Project::with(FILES).await;
        let text = "See @main";
        let picker = open(&mut project, text).await;
        assert_eq!(names(&picker), ["src/main.rs"]);
        let pick = picker.pick(text, None).expect("there is one to pick");
        assert_eq!(picked(text, &pick), "See @src/main.rs ");

        // A name with a space is quoted, and a space that is there is used.
        let text = "See @plan and say";
        let mut picker = Picker::default();
        picker.moved(text, 9);
        picker.found(project.found("plan").await);
        let pick = picker.pick(text, None).expect("there is one to pick");
        assert_eq!(picked(text, &pick), "See @\"my plan.png\" and say");
        assert_eq!(pick.range.end, 10);
        assert_eq!(picker.pick(text, Some(5)), None);
        project.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_goes_on_to_what_is_in_it() {
        let mut project = Project::with(FILES).await;
        let text = "See @src";
        let mut picker = open(&mut project, text).await;
        let folder = names(&picker)
            .iter()
            .position(|name| *name == "src/")
            .expect("the folder is listed");
        let pick = picker.pick(text, Some(folder)).expect("it can be picked");
        let text = picked(text, &pick);
        assert_eq!(text, "See @src/");
        assert_eq!(picker.moved(&text, text.len()), find("src/"));
        // The old list stands until the answer, and is no reason to send.
        assert!(picker.offers());
        assert!(!picker.is_written(&text));
        picker.found(project.found("src/").await);
        assert_eq!(names(&picker), ["src/main.rs", "src/matter.rs"]);
        project.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_choice_goes_around_and_stays_with_its_file() {
        let mut project = Project::with(FILES).await;
        let mut picker = open(&mut project, "@src/").await;
        assert_eq!(picker.chosen(), 0);
        picker.step(Way::Up);
        assert_eq!(picker.chosen(), 1);
        // The same answer once more leaves the choice where it is.
        picker.found(project.found("src/").await);
        assert_eq!(picker.chosen(), 1);
        picker.step(Way::Down);
        assert_eq!(picker.chosen(), 0);
        // An answer to something else is passed over.
        picker.found(project.found("plan").await);
        assert_eq!(names(&picker), ["src/main.rs", "src/matter.rs"]);
        // Another question starts at the first again.
        picker.step(Way::Down);
        picker.moved("@matter", 7);
        picker.found(project.found("matter").await);
        assert_eq!(picker.chosen(), 0);
        project.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_that_is_written_out_has_nothing_left_to_pick() {
        let mut project = Project::with(FILES).await;
        let picker = open(&mut project, "See @src/main.rs").await;
        assert!(picker.is_written("See @src/main.rs"));
        let picker = open(&mut project, "See @main").await;
        assert!(!picker.is_written("See @main"));
        // With nothing to pick, there is nothing to choose either.
        let mut picker = open(&mut project, "Ask @nobody-here").await;
        assert!(!picker.offers());
        picker.step(Way::Down);
        assert_eq!(picker.chosen(), 0);
        assert!(picker.list().is_some());
        project.close().await;
    }
}
