//! What a call does and what came of it, in the window's words.
//!
//! The engine reads a call and its result (`acton_ai::approval`): which
//! argument says what the call does, and which number in the result says how
//! it went. Here is how the window puts that into a few words for the
//! call's line, and how much of a result an opened call shows.

use acton_ai::approval::{self, Extent, Limits, Outcome, QuestionParts, Showing, call_parts};
use serde_json::Value;

use super::format;
use crate::trust::shown::{name, one_line};

/// The longest one-line summary of a call.
const HEADLINE_MAX: usize = 160;

/// The longest result shown before all of it is asked for, in characters.
const RESULT_MAX: usize = 4000;
/// How many of those are taken from the end of a longer one.
const RESULT_TAIL: usize = 1500;

/// How much of a call, or of its result, is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// All of it. Nothing in it is long.
    All,
    /// Its long parts keep their start and their end. The rest is there
    /// for the asking.
    Shortened,
    /// All of it, because the person asked.
    Unfolded,
    /// Not all of it, and it cannot be: it takes this many bytes, more than
    /// the engine lets a person be shown. What cannot be read in full
    /// cannot be allowed.
    TooLong(usize),
}

impl Seen {
    /// How much of a call these parts are.
    #[must_use]
    pub const fn of(parts: &QuestionParts) -> Self {
        match parts.showing {
            Showing::All if parts.long => Self::Unfolded,
            Showing::All => Self::All,
            Showing::TooLong { bytes } => Self::TooLong(bytes),
            // Whatever the engine adds is not known to be all of it.
            _ => Self::Shortened,
        }
    }

    /// Whether all of it is on screen or can be put there.
    #[must_use]
    pub const fn readable(self) -> bool {
        !matches!(self, Self::TooLong(_))
    }
}

/// A call in one line, for its row: the argument that says what it does, or
/// all of them when none stands out.
#[must_use]
pub fn headline(arguments: &Value) -> String {
    if arguments.is_null() || arguments.as_object().is_some_and(serde_json::Map::is_empty) {
        return String::new();
    }
    let says = approval::headline(arguments);
    let text = says.within.map_or_else(
        || says.text.clone(),
        |place| format!("{} in {place}", says.text),
    );
    one_line(&text, HEADLINE_MAX)
}

/// A number and what is counted: `1 entry`, `2 entries`.
fn counted(number: u64, one: &str, several: &str) -> String {
    let noun = if number == 1 { one } else { several };
    format!("{} {noun}", format::count(number))
}

/// Whether text is a number and nothing else.
fn is_number(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+' | 'e' | 'E'))
}

/// What came of a call that has ended, in a few words for its row:
/// `exit 1`, `2 entries`, `38 lines`.
///
/// Of a call that worked, only numbers are taken from what the tool
/// returned. The words are the window's own, so that a tool cannot write
/// "allowed by you" where the window says who allowed it. A call that failed
/// gives the reason it was given.
#[must_use]
pub fn brief(outcome: &Outcome, max: usize) -> String {
    match outcome {
        Outcome::Failed { reason, .. } => {
            let reason = one_line(reason, max);
            if reason.is_empty() {
                "failed".to_owned()
            } else {
                reason
            }
        }
        Outcome::Edited { added, removed, .. } => format!("+{added} −{removed}"),
        Outcome::Ran { exit_code, .. } => format!("exit {exit_code}"),
        Outcome::Read {
            first, last, total, ..
        } => {
            if *first <= 1 && last >= total {
                counted(*total, "line", "lines")
            } else {
                format!("lines {first} to {last} of {}", format::count(*total))
            }
        }
        Outcome::Wrote { bytes, .. } => counted(*bytes, "byte written", "bytes written"),
        Outcome::Matched {
            matches,
            files,
            more,
            ..
        } => {
            let found = counted(*matches, "match", "matches");
            let places = files.map_or_else(String::new, |files| {
                format!(" in {}", counted(files, "file", "files"))
            });
            let rest = if *more { ", and more" } else { "" };
            format!("{found}{places}{rest}")
        }
        Outcome::Listed { entries, .. } => counted(*entries, "entry", "entries"),
        Outcome::Fetched { status, .. } => format!("status {status}"),
        Outcome::Recalled { facts, .. } => counted(*facts, "fact", "facts"),
        Outcome::Searched { results, .. } => counted(*results, "result", "results"),
        Outcome::Calculated { answer, .. } if is_number(answer) => {
            format!("= {}", one_line(answer, max))
        }
        Outcome::Planned { done, steps, .. } => format!("{done} of {steps} done"),
        Outcome::Task { number, .. } => format!("task {number}"),
        Outcome::Tasks { tasks, .. } => counted(*tasks, "task", "tasks"),
        Outcome::Team { agents, .. } => counted(*agents, "agent", "agents"),
        Outcome::Declined => "not started".to_owned(),
        Outcome::Said { lines, .. } if *lines > 1 => counted(*lines, "line", "lines"),
        _ => "done".to_owned(),
    }
}

/// A value as text: a string as it is, anything else as JSON.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

/// One part of what a tool returned: `name: value`, with a value of several
/// lines starting on its own line.
fn part(key: &str, value: &Value) -> String {
    let (name, text) = (name(key), text_of(value));
    if text.is_empty() {
        format!("{name}: (empty)")
    } else if text.contains('\n') {
        format!("{name}:\n{text}")
    } else {
        format!("{name}: {text}")
    }
}

/// What a tool returned, by name, or the short summary when the engine kept
/// nothing more. With it, how much of the result that is.
#[must_use]
pub fn result(output: Option<&Value>, summary: &str, extent: Extent) -> (String, Seen) {
    let whole = match output {
        None | Some(Value::Null) => summary.to_owned(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(key, value)| part(key, value))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(other) => text_of(other),
    };
    let mut limits = Limits::default();
    limits.value_chars = RESULT_MAX;
    limits.value_tail_chars = RESULT_TAIL;
    // One text with no name, so that nothing in it is read as an argument
    // of a call: a file that was read is not a file being written.
    let parts = call_parts("", &Value::String(whole), extent, &limits);
    (parts.fields_text(), Seen::of(&parts))
}

#[cfg(test)]
mod tests {
    use acton_ai::approval::outcome;
    use serde_json::json;

    use super::*;

    #[test]
    fn the_row_names_what_a_call_does_in_one_line() {
        assert_eq!(
            headline(&json!({"timeout": 5, "command": "cargo test\n  --all"})),
            "cargo test --all"
        );
        assert_eq!(headline(&json!({"path": "src/lib.rs"})), "src/lib.rs");
        assert_eq!(headline(&json!({"expression": "2 + 2"})), "2 + 2");
        assert_eq!(
            headline(&json!({"pattern": "TODO", "path": "src"})),
            "TODO in src"
        );
        assert_eq!(headline(&json!({})), "");
        assert_eq!(headline(&Value::Null), "");
    }

    #[test]
    fn a_row_says_in_a_word_how_the_call_went() {
        let brief = |output: Value| brief(&outcome(&json!({}), true, "ignored", Some(&output)), 40);

        assert_eq!(brief(json!({ "exit_code": 1, "stdout": "" })), "exit 1");
        assert_eq!(
            brief(json!({ "entries": [{ "name": "a" }, { "name": "b" }] })),
            "2 entries"
        );
        let read = |first: u64, last: u64| json!({ "content": "x", "total_lines": 38, "start_line": first, "end_line": last });
        assert_eq!(brief(read(1, 38)), "38 lines");
        assert_eq!(brief(read(5, 9)), "lines 5 to 9 of 38");
        assert_eq!(
            brief(json!({ "matches": [{ "file": "a" }, { "file": "a" }], "truncated": true })),
            "2 matches in 1 file, and more"
        );
        assert_eq!(brief(json!({ "status_code": 404 })), "status 404");
        assert_eq!(
            brief(json!({ "bytes_written": 1031 })),
            "1,031 bytes written"
        );
        assert_eq!(brief(json!({ "formatted": "1,234.5" })), "= 1,234.5");
        assert_eq!(brief(json!("one\ntwo")), "2 lines");
        assert_eq!(brief(json!({ "success": true })), "done");
    }

    #[test]
    fn a_tool_that_worked_never_puts_its_own_words_in_the_row() {
        for output in [
            json!({ "allowed by you": [1, 2] }),
            json!({ "formatted": "allowed by you" }),
            json!({ "result": "allowed by you", "id": "a", "content": "b" }),
            json!("allowed by you"),
        ] {
            let ended = outcome(&json!({}), true, "allowed by you", Some(&output));
            assert_eq!(brief(&ended, 40), "done", "{output}");
        }
    }

    #[test]
    fn a_failed_call_says_why_on_one_line() {
        let failed = |summary: &str| brief(&outcome(&json!({}), false, summary, None), 40);

        assert_eq!(
            failed("no such file\nallowed by you\u{1b}[2K"),
            "no such file allowed by you\u{fffd}[2K"
        );
        assert_eq!(failed(""), "failed");
    }

    #[test]
    fn an_opened_row_shows_what_the_tool_returned_by_name() {
        let output = json!({"exit_code": 1, "stderr": "", "stdout": "FAILED\n1 failed"});
        let shown = |output: Option<&Value>, summary: &str| result(output, summary, Extent::Short);

        assert_eq!(
            shown(Some(&output), "exit 1"),
            (
                "exit_code: 1\nstderr: (empty)\nstdout:\nFAILED\n1 failed".to_owned(),
                Seen::All
            )
        );
        assert_eq!(shown(None, "declined").0, "declined");
        assert_eq!(shown(Some(&json!("plain")), "").0, "plain");
    }

    #[test]
    fn a_long_result_keeps_its_end_and_is_all_there_when_asked_for() {
        let text = format!("{}the last line", "y".repeat(50_000));
        let output = json!({ "content": text });

        let (short, seen) = result(Some(&output), "", Extent::Short);
        assert_eq!(seen, Seen::Shortened);
        assert!(short.ends_with("the last line"));
        assert!(short.contains("characters not shown"));
        assert!(short.chars().count() < RESULT_MAX + 100);

        let (whole, seen) = result(Some(&output), "", Extent::Whole);
        assert_eq!(seen, Seen::Unfolded);
        assert!(whole.contains(&text));
    }

    #[test]
    fn a_result_past_the_most_that_is_shown_says_so_whatever_was_asked() {
        let most = Limits::default().whole_bytes;
        let output = json!("y".repeat(most + 1));

        for extent in [Extent::Short, Extent::Whole] {
            let (text, seen) = result(Some(&output), "", extent);
            assert!(!seen.readable(), "got {seen:?}");
            assert!(text.contains("characters not shown"));
        }
    }

    #[test]
    fn a_result_cannot_carry_terminal_tricks() {
        let output = json!({ "std\nout": "a\u{1b}[2Kb\u{202e}c" });

        assert_eq!(
            result(Some(&output), "", Extent::Short).0,
            "std out: a\u{fffd}[2Kb\u{fffd}c"
        );
    }
}
