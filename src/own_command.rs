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
//! A saved chat holds the note as a message of the person's, so whoever
//! goes through a chat's messages has to tell a note from a question:
//! [`is_note`] does, and [`read`] gives back the command it is about. The
//! engine is going to offer both. Until then this is the only place in the
//! app that knows how a note is written.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::shell::{Ending, MARK, NOTE_OPENING, OutputLine, Paint};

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

/// What a note about a command says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Noted {
    /// The command. Of one that was written on several lines this is the
    /// first: the note does not say where a command stops and its output
    /// begins.
    pub command: String,
    /// What came of it, as far as the note has it.
    pub ran: Ran,
}

/// How the engine opens the line that begins a note.
const OPENS: &str = "[note ";

/// How it opens the line that ends one.
const CLOSES: &str = "[end of note ";

/// How the name of a note begins.
const NAMED: &str = "note_";

/// The name a note's first line gives it, and what stands after the name.
fn named(text: &str) -> Option<(&str, &str)> {
    let (name, after) = text.strip_prefix(OPENS)?.split_once(']')?;
    let id = name.strip_prefix(NAMED)?;
    let is_id = !id.is_empty() && id.chars().all(|letter| letter.is_ascii_alphanumeric());
    is_id.then_some((name, after))
}

/// What a note says, without the two lines around it. `None` for a message
/// that is not one note from its first line to its last.
fn body(message: &str) -> Option<&str> {
    let (name, after) = named(message)?;
    let (_, rest) = after.split_once('\n')?;
    let rest = rest
        .trim_end()
        .strip_suffix(']')?
        .strip_suffix(name)?
        .strip_suffix(CLOSES)?;
    if rest.is_empty() {
        return Some(rest);
    }
    rest.strip_suffix('\n')
        .map(|body| body.strip_suffix('\r').unwrap_or(body))
}

/// Whether a message of the person's is a note the app gave the model, and
/// nothing they wrote. A note of a kind this app does not know is one too.
#[must_use]
pub fn is_note(message: &str) -> bool {
    body(message).is_some()
}

/// The command a note is about, and what came of it. `None` for a message
/// that is no note, and for a note about something else.
#[must_use]
pub fn read(message: &str) -> Option<Noted> {
    let mut lines: Vec<&str> = body(message)?
        .strip_prefix(NOTE_OPENING)?
        .strip_prefix('\n')?
        .lines()
        .collect();
    let ending = lines.last().and_then(|last| ending(last));
    if ending.is_some() {
        lines.pop();
    }
    let (command, printed) = lines.split_first()?;
    let command = command.strip_prefix("$ ")?.to_owned();
    let printed = if printed == [NOTHING_PRINTED] {
        &[]
    } else {
        printed
    };
    Some(Noted {
        command,
        ran: Ran {
            output: Output::plain(printed.iter().copied()),
            ending,
            left_out: 0,
            took: None,
        },
    })
}

/// What a note has in the place of output when there was none.
const NOTHING_PRINTED: &str = "(no output)";

/// How a command ended, from the last line of its note.
fn ending(line: &str) -> Option<Ending> {
    match line {
        "[ended by a signal]" => Some(Ending::Exited(None)),
        "[I stopped it before it finished]" => Some(Ending::Stopped),
        "[stopped: it needs a whole terminal, which it does not have here]" => {
            Some(Ending::NeedsTerminal)
        }
        _ => line
            .strip_prefix("[exit code ")?
            .strip_suffix(']')?
            .parse()
            .ok()
            .map(|code| Ending::Exited(Some(code))),
    }
}

/// How a chat is named after its first message, of which `opening` is the
/// start: a command as the person typed it, and anything else as it is.
/// `None` for a note of another kind, which names nothing.
#[must_use]
pub fn opening(opening: &str) -> Option<String> {
    let Some((_, after)) = named(opening) else {
        return Some(opening.to_owned());
    };
    let (_, said) = after.split_once('\n')?;
    let command = said
        .strip_prefix(NOTE_OPENING)?
        .strip_prefix("\n$ ")
        .filter(|command| !command.is_empty())?;
    // The store gives only the start of the message, which can end in the
    // middle of a long command.
    Some(command.split_once('\n').map_or_else(
        || format!("{MARK}{command}…"),
        |(command, _)| format!("{MARK}{command}"),
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A note as the engine writes it around `body`.
    pub(crate) fn note(body: &str) -> String {
        let name = "note_01h455vb4pex5vsknk084sn02q";
        format!("[note {name}] The app wrote this, not the person.\n{body}\n[end of note {name}]")
    }

    /// The note about a command.
    pub(crate) fn about(command: &str, printed: &str, ended: &str) -> String {
        note(&format!("{NOTE_OPENING}\n$ {command}\n{printed}\n{ended}"))
    }

    fn numbered(count: usize) -> impl Iterator<Item = Line> {
        (0..count).map(|number| Line::plain(&number.to_string()))
    }

    #[test]
    fn a_note_gives_back_the_command_and_what_came_of_it() {
        let read = read(&about("cargo test", "running\nok", "[exit code 101]")).expect("a command");
        assert_eq!(read.command, "cargo test");
        assert_eq!(read.ran.output.text(), "running\nok");
        assert_eq!(read.ran.ending, Some(Ending::Exited(Some(101))));
        assert_eq!(read.ran.took, None);
    }

    #[test]
    fn every_ending_the_engine_writes_is_read() {
        let ended = |line: &str| read(&about("x", "y", line)).expect("a command").ran.ending;
        assert_eq!(ended("[exit code 0]"), Some(Ending::Exited(Some(0))));
        assert_eq!(ended("[exit code -1]"), Some(Ending::Exited(Some(-1))));
        assert_eq!(ended("[ended by a signal]"), Some(Ending::Exited(None)));
        assert_eq!(
            ended("[I stopped it before it finished]"),
            Some(Ending::Stopped)
        );
        assert_eq!(
            ended("[stopped: it needs a whole terminal, which it does not have here]"),
            Some(Ending::NeedsTerminal)
        );
    }

    #[test]
    fn a_note_whose_end_was_left_out_does_not_say_how_the_command_ended() {
        let read = read(&about(
            "x",
            "y",
            "[... the rest of this note was left out ...]",
        ))
        .expect("a command");
        assert_eq!(read.ran.ending, None);
        assert_eq!(
            read.ran.output.text(),
            "y\n[... the rest of this note was left out ...]"
        );
    }

    #[test]
    fn a_command_that_printed_nothing_has_no_lines() {
        let read = read(&about("true", "(no output)", "[exit code 0]")).expect("a command");
        assert_eq!(read.ran.output, Output::default());
    }

    #[test]
    fn a_note_of_another_kind_is_a_note_and_no_command() {
        let other = note("The memory of this project changed.");
        assert!(is_note(&other));
        assert_eq!(read(&other), None);
        assert_eq!(opening(&other), None);
    }

    #[test]
    fn what_a_person_wrote_is_no_note() {
        for said in [
            "please fix the build",
            "[note to self] buy milk",
            "[note note_] x\ny\n[end of note note_]",
            "!ls",
            NOTE_OPENING,
        ] {
            assert!(!is_note(said), "{said}");
            assert_eq!(opening(said).as_deref(), Some(said));
        }
        // One that quotes a note and goes on is the person's own.
        let quoted = format!(
            "{}\nwhat does this mean?",
            about("ls", "a", "[exit code 0]")
        );
        assert!(!is_note(&quoted));
        assert!(!is_note(&format!(
            "look: {}",
            about("ls", "a", "[exit code 0]")
        )));
    }

    #[test]
    fn a_chat_that_begins_with_a_command_is_named_after_it() {
        let whole = about("git status", "clean", "[exit code 0]");
        assert_eq!(opening(&whole).as_deref(), Some("!git status"));
        // The store gives only the start of a message.
        let long = about(&"x".repeat(300), "", "[exit code 0]");
        let start: String = long.chars().take(200).collect();
        let name = opening(&start).expect("a name");
        assert!(name.starts_with("!xxx"), "{name}");
        assert!(name.ends_with('…'), "{name}");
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
