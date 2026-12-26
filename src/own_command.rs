//! A command the person ran themself, by sending a line that starts with
//! `!`.
//!
//! The engine's own shell ([`acton_ai::shell`]) runs the command, turns what
//! it prints into lines that are safe to show, and writes the note the
//! model reads with the next question. What is left for the app is here: how
//! much of the output it keeps, and what a chat that is opened again says
//! about a command.
//!
//! Nothing here knows a window or an actor. It holds what a front end needs
//! to show a command, in no particular layout.
//!
//! A saved chat holds the note as a message of the person's. The engine
//! knows how one is written and reads it back
//! ([`acton_ai::memory::note::read`]); the app never takes one apart itself.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::shell::{Ending, OutputLine, Paint, RanCommand};

/// The most lines of one command's output that are kept to be shown.
pub const LINES_MAX: usize = 2_000;

/// The most text of one command's output that is kept to be shown, in
/// bytes.
pub const BYTES_MAX: usize = 256 * 1024;

/// One line a command printed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    /// Its text. Nothing in it is an instruction to a terminal.
    pub text: String,
    /// The parts of the text the command asked to look a certain way, by
    /// their place in bytes, in order. The rest looks like any other text.
    pub looks: Vec<(Range<usize>, Paint)>,
}

impl Line {
    /// A line with no look of its own.
    #[must_use]
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            looks: Vec::new(),
        }
    }
}

impl From<&OutputLine> for Line {
    fn from(line: &OutputLine) -> Self {
        line.spans.iter().fold(Self::default(), |mut line, span| {
            let from = line.text.len();
            line.text.push_str(&span.text);
            if span.paint != Paint::default() {
                line.looks.push((from..line.text.len(), span.paint));
            }
            line
        })
    }
}

/// What is kept of a command's output: its end, when there is more of it
/// than is worth keeping. Cheap to clone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// The lines, oldest first.
    pub lines: Arc<[Arc<Line>]>,
    /// How many lines before them were let go.
    pub dropped: usize,
}

impl Output {
    /// These lines, none of which has a look of its own.
    #[must_use]
    pub fn plain<'a>(lines: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            lines: lines
                .into_iter()
                .map(|line| Arc::new(Line::plain(line)))
                .collect(),
            dropped: 0,
        }
    }

    /// The same output with `more` after it.
    #[must_use]
    pub fn followed_by(&self, more: impl IntoIterator<Item = Line>) -> Self {
        let all: Vec<Arc<Line>> = self
            .lines
            .iter()
            .cloned()
            .chain(more.into_iter().map(Arc::new))
            .collect();
        let kept = kept(&all);
        let let_go = all.len() - kept;
        Self {
            lines: all.into_iter().skip(let_go).collect(),
            dropped: self.dropped + let_go,
        }
    }

    /// Everything that is kept, as text.
    #[must_use]
    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// How many of the last of these lines are kept. The last one always is.
fn kept(lines: &[Arc<Line>]) -> usize {
    lines
        .iter()
        .rev()
        .take(LINES_MAX)
        .scan(0, |bytes: &mut usize, line| {
            *bytes += line.text.len();
            Some(*bytes)
        })
        .enumerate()
        .take_while(|(place, bytes)| *place == 0 || *bytes <= BYTES_MAX)
        .count()
}

/// A command that is over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    /// What it printed.
    pub output: Output,
    /// How it ended. `None` for one of a saved chat whose note does not
    /// say.
    pub ending: Option<Ending>,
    /// How many lines of the output the model is not given.
    pub left_out: usize,
    /// How long it took. A saved chat does not say.
    pub took: Option<Duration>,
}

impl From<&RanCommand> for Ran {
    /// What the engine reads back from the note it keeps in a saved chat.
    /// The note says how much was left out in a line of its own.
    fn from(ran: &RanCommand) -> Self {
        Self {
            output: Output::default().followed_by(ran.printed.lines().map(Line::plain)),
            ending: ran.ending.clone(),
            left_out: 0,
            took: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use acton_ai::memory::note::{self, Noted};
    use acton_ai::messages::Message;
    use acton_ai::shell::NOTE_OPENING;

    fn numbered(count: usize) -> impl Iterator<Item = Line> {
        (0..count).map(|number| Line::plain(&number.to_string()))
    }

    #[test]
    fn a_command_of_a_saved_chat_has_the_lines_its_note_has() {
        let read = |printed: &str| {
            let name = "note_01h455vb4pex5vsknk084sn02q";
            let said = Message::user(format!(
                "[note {name}] The app wrote this.\n{NOTE_OPENING}\n$ cargo test\n{printed}\n\
                 [exit code 101]\n[end of note {name}]"
            ));
            let read = note::read(&said).expect("a message of the person's");
            let [Noted::Command(ran)] = read.notes.as_slice() else {
                panic!("a command: {read:?}");
            };
            Ran::from(ran)
        };

        let ran = read("running\nok");
        assert_eq!(ran.output.text(), "running\nok");
        assert_eq!(ran.output.lines.len(), 2);
        assert_eq!(ran.ending, Some(Ending::Exited(Some(101))));
        assert_eq!(ran.took, None);
        assert_eq!(read("(no output)").output, Output::default());
    }

    #[test]
    fn the_end_of_a_long_output_is_what_is_kept() {
        let output = Output::default().followed_by(numbered(LINES_MAX + 5));
        assert_eq!(output.lines.len(), LINES_MAX);
        assert_eq!(output.dropped, 5);
        assert_eq!(output.lines[0].text, "5");

        let more = output.followed_by(numbered(3));
        assert_eq!(more.lines.len(), LINES_MAX);
        assert_eq!(more.dropped, 8);
        assert_eq!(more.lines[LINES_MAX - 1].text, "2");
    }

    #[test]
    fn long_lines_are_let_go_by_their_length() {
        let long = || Line::plain(&"x".repeat(BYTES_MAX / 2));
        let output = Output::default().followed_by([long(), long(), long()]);
        assert_eq!((output.lines.len(), output.dropped), (2, 1));
        // One that is too long on its own is still shown.
        let huge = Line::plain(&"x".repeat(BYTES_MAX + 1));
        let output = output.followed_by([huge]);
        assert_eq!((output.lines.len(), output.dropped), (1, 3));
    }
}
