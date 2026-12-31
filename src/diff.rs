//! What differs in one file, read from the text that git writes of it.
//!
//! The lines are an agent's, so each is made safe to show
//! ([`make_safe`]). How many lines a part has is taken from its heading, so
//! that a line which looks like one of git's own is still a line of the
//! file.

use acton_ai::approval::make_safe;

/// What a line of the file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It stays.
    Same,
    Added,
    Removed,
    /// Stands for lines that stay and are not here.
    Gap,
}

/// One line, or what stands for several.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: Kind,
    /// Its number in the file as it will be, or as it was for a line that
    /// goes.
    pub number: Option<u32>,
    pub text: String,
}

/// What the lines alone do not say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// It can be run as a program from now on.
    Runs,
    /// It can't any more.
    RunsNoMore,
    /// Some lines that go and come look the same.
    LooksTheSame,
    /// The file ends without a line break, or did.
    NoLastBreak,
}

/// What differs in a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    pub rows: Vec<Row>,
    pub notes: Vec<Note>,
}

/// Where a part of the file begins and how many lines it has, before and
/// after.
struct Hunk {
    old: (u32, u32),
    new: (u32, u32),
}

impl Hunk {
    /// Reads `@@ -1,2 +3,4 @@ …`.
    fn read(line: &str) -> Option<Self> {
        let (old, rest) = line.strip_prefix("@@ -")?.split_once(" +")?;
        let (new, _) = rest.split_once(" @@")?;
        let place = |text: &str| {
            let (at, many) = text.split_once(',').unwrap_or((text, "1"));
            Some((at.parse().ok()?, many.parse().ok()?))
        };
        Some(Self {
            old: place(old)?,
            new: place(new)?,
        })
    }
}

/// How a line looks, whatever its spaces are.
fn look(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Rows {
    /// Reads what git wrote, from its `diff --git` line on. Text that is cut
    /// gives the lines there are.
    #[must_use]
    pub fn read(text: &str) -> Self {
        let mut read = Self::default();
        let mut lines = text.split('\n').peekable();
        while let Some(line) = lines.next_if(|line| !line.starts_with("@@ ")) {
            match line {
                "new mode 100755" | "new file mode 100755" => read.note(Note::Runs),
                "new mode 100644" => read.note(Note::RunsNoMore),
                _ => {}
            }
        }
        // The first line of the file that nothing was said of yet.
        let mut said_to = 1;
        while let Some(hunk) = lines.next().and_then(Hunk::read) {
            let (mut old, mut new) = (hunk.old.0, hunk.new.0);
            let (mut old_left, mut new_left) = (hunk.old.1, hunk.new.1);
            // A part without lines names the one before it.
            let begins = if new_left == 0 { new + 1 } else { new };
            read.gap(begins.saturating_sub(said_to));
            let from = read.rows.len();
            while old_left > 0 || new_left > 0 {
                let Some(line) = lines.next() else {
                    break;
                };
                let (kind, text) = match (line.as_bytes().first(), line.get(1..)) {
                    (Some(b'+'), Some(text)) => (Kind::Added, text),
                    (Some(b'-'), Some(text)) => (Kind::Removed, text),
                    (Some(b' '), Some(text)) => (Kind::Same, text),
                    (Some(b'\\'), _) => {
                        read.note(Note::NoLastBreak);
                        continue;
                    }
                    // The text was cut here.
                    _ => break,
                };
                let number = if kind == Kind::Removed { old } else { new };
                if kind != Kind::Added {
                    old += 1;
                    old_left = old_left.saturating_sub(1);
                }
                if kind != Kind::Removed {
                    new += 1;
                    new_left = new_left.saturating_sub(1);
                }
                let number = Some(number);
                let text = make_safe(text);
                read.rows.push(Row { kind, number, text });
            }
            while lines.next_if(|line| line.starts_with('\\')).is_some() {
                read.note(Note::NoLastBreak);
            }
            if read.has_twins(from) {
                read.note(Note::LooksTheSame);
            }
            said_to = if hunk.new.1 == 0 { begins } else { new };
        }
        read
    }

    fn note(&mut self, note: Note) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    fn gap(&mut self, many: u32) {
        let text = match many {
            0 => return,
            1 => "1 line that is the same".to_owned(),
            many => format!("{many} lines that are the same"),
        };
        self.rows.push(Row {
            kind: Kind::Gap,
            number: None,
            text,
        });
    }

    /// Whether a line that goes looks like one that comes, among those after
    /// `from`.
    fn has_twins(&self, from: usize) -> bool {
        let looks = |kind: Kind| {
            let rows = self.rows[from..].iter();
            rows.filter(move |row| row.kind == kind)
                .map(|row| look(&row.text))
        };
        let gone: std::collections::HashSet<String> = looks(Kind::Removed).collect();
        looks(Kind::Added).any(|line| !line.is_empty() && gone.contains(&line))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(rows: &Rows) -> Vec<String> {
        let sign = |kind| match kind {
            Kind::Same => ' ',
            Kind::Added => '+',
            Kind::Removed => '-',
            Kind::Gap => '~',
        };
        let rows = rows.rows.iter();
        rows.map(|row| {
            let number = row
                .number
                .map_or(String::new(), |number| number.to_string());
            format!("{}{number}|{}", sign(row.kind), row.text)
        })
        .collect()
    }

    #[test]
    fn every_line_has_its_number_and_what_is_left_out_is_counted() {
        let rows = Rows::read(
            "diff --git a/a b/a\nindex 1..2 100644\n--- a/a\n+++ b/a\n\
             @@ -3,3 +3,4 @@ fn one() {\n three\n-four\n+FOUR\n+more\n five\n\
             @@ -20,2 +21 @@\n-twenty\n twenty-one\n",
        );
        assert_eq!(
            drawn(&rows),
            [
                "~|2 lines that are the same",
                " 3|three",
                "-4|four",
                "+4|FOUR",
                "+5|more",
                " 6|five",
                "~|14 lines that are the same",
                "-20|twenty",
                " 21|twenty-one",
            ]
        );
        assert_eq!(rows.notes, []);
    }

    #[test]
    fn a_line_that_looks_like_gits_own_is_one_of_the_file() {
        let rows = Rows::read(
            "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n--- a/old\n-@@ -1 +1 @@\n\
             +++ b/new\n+diff --git a/x b/x\n",
        );
        assert_eq!(
            drawn(&rows),
            [
                "-1|-- a/old",
                "-2|@@ -1 +1 @@",
                "+1|++ b/new",
                "+2|diff --git a/x b/x"
            ]
        );
    }

    #[test]
    fn new_and_deleted_files_have_all_their_lines() {
        let new = Rows::read(
            "diff --git a/a b/a\nnew file mode 100755\nindex 0..1\n--- /dev/null\n+++ b/a\n\
             @@ -0,0 +1,2 @@\n+one\n+two\n\\ No newline at end of file\n",
        );
        assert_eq!(drawn(&new), ["+1|one", "+2|two"]);
        assert_eq!(new.notes, [Note::Runs, Note::NoLastBreak]);
        let gone = Rows::read(
            "diff --git a/a b/a\ndeleted file mode 100644\n--- a/a\n+++ /dev/null\n\
             @@ -1,2 +0,0 @@\n-one\n-two\n",
        );
        assert_eq!(drawn(&gone), ["-1|one", "-2|two"]);
    }

    #[test]
    fn what_does_not_show_is_said_or_made_to_show() {
        let rows = Rows::read(
            "diff --git a/a b/a\nold mode 100755\nnew mode 100644\n--- a/a\n+++ b/a\n\
             @@ -1,2 +1,2 @@\n-\tone\n+    one\n-two\n+\u{202e}owt\n",
        );
        assert_eq!(rows.notes, [Note::RunsNoMore, Note::LooksTheSame]);
        assert_eq!(rows.rows[3].text, "\u{fffd}owt");
    }

    #[test]
    fn text_that_ends_early_gives_what_there_is() {
        let rows =
            Rows::read("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,9 +1,9 @@\n one\n-two\n");
        assert_eq!(drawn(&rows), [" 1|one", "-2|two"]);
        assert_eq!(Rows::read(""), Rows::default());
        let binary = Rows::read("diff --git a/a b/a\nBinary files a/a and b/a differ\n");
        assert_eq!(binary, Rows::default());
    }
}
