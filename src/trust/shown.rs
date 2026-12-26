//! What the window shows of a tool call, with the model's text made safe.
//!
//! A tool's name, its arguments and its output are all text the model wrote
//! or caused. The person decides from that text whether a call may run, so
//! it must not be able to hide part of itself, change the order it reads in,
//! or pass for one of the window's own lines. Everything here is a pure
//! function from the call to plain strings, and the window draws those
//! strings and nothing else of the model's.
//!
//! The rules are the ones the `acton-ai` command follows on a terminal:
//! every argument is shown by name, a file edit is shown line by line, and
//! what is too long keeps its start and its end and says how much is
//! missing.

use std::time::Duration;

use serde_json::Value;
use similar::{ChangeTag, TextDiff};

/// The longest value shown whole.
const VALUE_MAX: usize = 2000;
/// How much of a longer value is taken from its end. The last words of a
/// command can matter as much as the first.
const VALUE_TAIL: usize = 500;
/// The most lines of a change shown.
const CHANGE_MAX: usize = 80;
/// How many of those are taken from the end of a longer change.
const CHANGE_TAIL: usize = 20;
/// The longest line of a change shown whole. A minified file is one line.
const LINE_MAX: usize = 400;
/// How much of a longer line is taken from its end.
const LINE_TAIL: usize = 100;
/// The longest output shown when a tool's row is opened.
const OUTPUT_MAX: usize = 20_000;
/// How much of a longer output is taken from its end.
const OUTPUT_TAIL: usize = 4000;
/// The longest one-line summary of a call.
const HEADLINE_MAX: usize = 160;
/// The longest name shown.
const NAME_MAX: usize = 80;
/// The longest the two texts of an edit are compared for. Past it the
/// comparison is coarser and never wrong: every line that goes and every
/// line that comes is still shown.
const COMPARE_FOR: Duration = Duration::from_millis(200);

/// The arguments that say what a call does. They come first.
const LEADING: [&str; 6] = ["command", "path", "file_path", "url", "pattern", "query"];

/// What stands in for a character that is not shown.
const HIDDEN: char = char::REPLACEMENT_CHARACTER;

/// Whether a character could change how the text around it is read: one
/// that moves the cursor or rings a bell on a terminal, or one that makes
/// text run the other way.
const fn is_trick(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{2028}'
                | '\u{2029}'
        )
}

/// Text with nothing in it that could show a different call from the one
/// being approved. Line breaks stay, because a command of several lines has
/// to be read in full. A tab becomes a space.
#[must_use]
pub fn safe(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' => '\n',
            '\t' => ' ',
            c if is_trick(c) => HIDDEN,
            c => c,
        })
        .collect()
}

/// The start and the end of `text` when it is longer than `max` characters,
/// with `between` in the middle saying what is missing.
fn ends(text: &str, max: usize, tail: usize, between: impl Fn(usize, usize) -> String) -> String {
    let total = text.chars().count();
    if total <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max - tail).collect();
    let end: String = text.chars().skip(total - tail).collect();
    format!("{head}{}{end}", between(total - max, total))
}

/// Safe text on one line, cut to `max` characters.
#[must_use]
pub fn one_line(text: &str, max: usize) -> String {
    let flat: String = safe(text).split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

/// A tool's or an argument's name, as shown.
#[must_use]
pub fn name(text: &str) -> String {
    one_line(text, NAME_MAX)
}

/// A value as text: a string as it is, anything else as JSON.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A value as shown: safe, and shortened in the middle when it is long.
fn value(value: &Value) -> String {
    ends(
        &safe(&text_of(value)),
        VALUE_MAX,
        VALUE_TAIL,
        |hidden, total| format!("\n[… {hidden} of {total} characters not shown …]\n"),
    )
}

/// One argument of a call, or one part of a tool's output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Its name, safe and on one line. Empty for a value that has no name.
    pub name: String,
    /// Its value, safe.
    pub value: String,
}

impl Field {
    /// The field as one block of text: `name: value`, with a value of
    /// several lines starting on its own line.
    #[must_use]
    pub fn text(&self) -> String {
        match (self.name.is_empty(), self.value.contains('\n')) {
            (true, _) => self.value.clone(),
            (false, true) => format!("{}:\n{}", self.name, self.value),
            (false, false) => format!("{}: {}", self.name, self.value),
        }
    }
}

/// Every part of a value, by name. An object gives one field for each key,
/// with the ones that say what a call does first. Anything else is one
/// field with no name.
#[must_use]
pub fn fields(of: &Value) -> Vec<Field> {
    let Value::Object(map) = of else {
        return vec![Field {
            name: String::new(),
            value: value(of),
        }];
    };
    let mut keys: Vec<&String> = map.keys().collect();
    // Stable, so the others keep the order the call gave them.
    keys.sort_by_key(|key| !LEADING.contains(&key.as_str()));
    keys.into_iter()
        .map(|key| Field {
            name: name(key),
            value: value(&map[key]),
        })
        .collect()
}

/// A call in one line, for its row: the argument that says what it does, or
/// all of them when none stands out.
#[must_use]
pub fn headline(arguments: &Value) -> String {
    let Value::Object(map) = arguments else {
        return one_line(&text_of(arguments), HEADLINE_MAX);
    };
    let leading = LEADING
        .iter()
        .find_map(|key| map.get(*key))
        .map(text_of)
        .filter(|text| !text.trim().is_empty());
    let text = leading.unwrap_or_else(|| {
        map.iter()
            .map(|(key, value)| format!("{key}: {}", text_of(value)))
            .collect::<Vec<_>>()
            .join(" · ")
    });
    one_line(&text, HEADLINE_MAX)
}

/// What a line of a change does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// It stays.
    Same,
    /// It goes.
    Gone,
    /// It comes.
    Come,
    /// It stands for lines that are not shown.
    Note,
}

/// One line of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// What it does.
    pub side: Side,
    /// The line, safe and without its line break.
    pub text: String,
}

/// The change a file edit or a file write would make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The lines, in order. A longer change keeps its start and its end.
    pub lines: Vec<Line>,
    /// How many lines come.
    pub added: usize,
    /// How many lines go.
    pub removed: usize,
}

fn line(side: Side, text: &str) -> Line {
    let text = text.strip_suffix('\n').unwrap_or(text);
    Line {
        side,
        text: ends(text, LINE_MAX, LINE_TAIL, |hidden, _| {
            format!(" [… {hidden} characters not shown …] ")
        }),
    }
}

/// Two texts line by line: what goes, what comes and what stays between.
fn compared(old: &str, new: &str) -> Change {
    let (old, new) = (safe(old), safe(new));
    // Compared line by line without the line ends, so a last line that
    // only gained one does not show as taken out and put back.
    let (before, after): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let diff = TextDiff::configure()
        .timeout(COMPARE_FOR)
        .diff_slices(&before, &after);
    let all: Vec<Line> = diff
        .iter_all_changes()
        .map(|change| {
            let side = match change.tag() {
                ChangeTag::Equal => Side::Same,
                ChangeTag::Delete => Side::Gone,
                ChangeTag::Insert => Side::Come,
            };
            line(side, change.value())
        })
        .collect();
    let count = |side: Side| all.iter().filter(|line| line.side == side).count();
    let (added, removed) = (count(Side::Come), count(Side::Gone));
    let lines = if all.len() <= CHANGE_MAX {
        all
    } else {
        let hidden = all.len() - CHANGE_MAX;
        let head = all.iter().take(CHANGE_MAX - CHANGE_TAIL).cloned();
        let note = Line {
            side: Side::Note,
            text: format!("… {hidden} of {} lines not shown …", all.len()),
        };
        let tail = all.iter().skip(all.len() - CHANGE_TAIL).cloned();
        head.chain([note]).chain(tail).collect()
    };
    Change {
        lines,
        added,
        removed,
    }
}

/// What the person is shown before a call may run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// Every argument by name, except the texts drawn as [`Self::change`].
    pub fields: Vec<Field>,
    /// The change the call would make to a file, for an edit or a write.
    pub change: Option<Change>,
}

/// What to show of a call that waits for a yes.
///
/// Nothing is left out because another argument looked more important. An
/// edit shows the two texts line by line, and a write shows what it writes
/// as well as where.
#[must_use]
pub fn asked(arguments: &Value) -> Asked {
    let Value::Object(map) = arguments else {
        return Asked {
            fields: fields(arguments),
            change: None,
        };
    };
    let text = |key: &str| map.get(key).and_then(Value::as_str);
    let (change, drawn): (Change, &[&str]) = match (text("old_string"), text("new_string")) {
        (Some(old), Some(new)) => (compared(old, new), &["old_string", "new_string"]),
        _ => match text("content") {
            Some(content) => (compared("", content), &["content"]),
            None => {
                return Asked {
                    fields: fields(arguments),
                    change: None,
                };
            }
        },
    };
    let mut rest = map.clone();
    for key in drawn {
        rest.remove(*key);
    }
    Asked {
        fields: fields(&Value::Object(rest)),
        change: Some(change),
    }
}

/// What an opened row shows: what the tool returned, by name, or the short
/// summary when the engine kept nothing more.
#[must_use]
pub fn result(output: Option<&Value>, summary: &str) -> String {
    let whole = match output {
        None | Some(Value::Null) => safe(summary),
        Some(output) => fields(output)
            .iter()
            .map(|field| {
                if field.value.is_empty() {
                    format!("{}: (empty)", field.name)
                } else {
                    field.text()
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    };
    ends(&whole, OUTPUT_MAX, OUTPUT_TAIL, |hidden, total| {
        format!("\n[… {hidden} of {total} characters not shown …]\n")
    })
}

/// The lists and numbers a tool returns that say in a word how its call
/// went, with what one of them and several of them are called.
const COUNTED: [(&str, &str, &str); 8] = [
    ("entries", "entry", "entries"),
    ("matches", "match", "matches"),
    ("files", "file", "files"),
    ("results", "result", "results"),
    ("replacements", "replacement", "replacements"),
    ("bytes_written", "byte written", "bytes written"),
    ("total_lines", "line", "lines"),
    ("body_length", "byte", "bytes"),
];

/// The codes a tool returns that say how its call ended, with what each is
/// called.
const CODES: [(&str, &str); 2] = [("exit_code", "exit"), ("status_code", "status")];

/// What came of a call, in a few words for its row: `exit 1`, `2 entries`,
/// `38 lines`.
///
/// A call that failed gives the reason it was given. One that ran gives
/// the first telling number in what it returned: a command's exit code, how
/// long a list is, or a count the tool reports. With none of those it says
/// `done`.
#[must_use]
pub fn brief(output: Option<&Value>, summary: &str, success: bool, max: usize) -> String {
    if !success {
        let reason = one_line(summary, max);
        return if reason.is_empty() {
            "failed".to_owned()
        } else {
            reason
        };
    }
    let Some(Value::Object(map)) = output else {
        return "done".to_owned();
    };
    let code = CODES.iter().find_map(|(key, called)| {
        let code = map.get(*key)?.as_i64()?;
        Some(format!("{called} {code}"))
    });
    let counted = || {
        COUNTED.iter().find_map(|(key, one, several)| {
            let value = map.get(*key)?;
            let count = value
                .as_array()
                .map(Vec::len)
                .or_else(|| value.as_u64().and_then(|count| usize::try_from(count).ok()))?;
            Some(format!(
                "{count} {}",
                if count == 1 { one } else { several }
            ))
        })
    };
    // The words are the window's own: of what the tool returned, only its
    // numbers are shown here.
    code.or_else(counted).unwrap_or_else(|| "done".to_owned())
}

/// The longest run of back-ticks in `text`.
fn longest_ticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// `text` as a Markdown code block that the text itself cannot close.
///
/// The window draws the model's text only inside such a block, so nothing
/// in it is ever read as formatting: no heading, no link and no line that
/// looks like one of the window's own.
#[must_use]
pub fn fenced(text: &str) -> String {
    let fence = "`".repeat(longest_ticks(text).max(2) + 1);
    format!("{fence}\n{text}\n{fence}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn terminal_tricks_and_direction_marks_are_taken_out() {
        let shown = safe("echo safe\n\u{1b}[2Krm -rf ~\u{202e}\r\u{7}");

        assert!(shown.contains("echo safe\n"), "line breaks stay");
        assert!(shown.contains("rm -rf ~"), "the command is still there");
        for trick in ['\u{1b}', '\u{202e}', '\r', '\u{7}'] {
            assert!(!shown.contains(trick), "{trick:?} is gone");
        }
    }

    #[test]
    fn every_mark_that_reorders_text_is_taken_out() {
        let marks = [
            '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}',
            '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{2028}', '\u{2029}',
        ];
        for mark in marks {
            assert_eq!(safe(&format!("a{mark}b")), format!("a{HIDDEN}b"));
        }
    }

    #[test]
    fn a_name_is_one_safe_line() {
        assert_eq!(name("bash\nAllowed by you"), "bash Allowed by you");
        assert_eq!(name("ba\u{1b}[1msh"), format!("ba{HIDDEN}[1msh"));
        assert_eq!(name(&"x".repeat(200)).chars().count(), NAME_MAX);
    }

    #[test]
    fn a_command_is_shown_whole_with_the_directory_it_runs_in() {
        let fields = fields(&json!({"cwd": "/srv/app", "command": "make\ninstall"}));

        assert_eq!(fields[0].text(), "command:\nmake\ninstall");
        assert_eq!(fields[1].text(), "cwd: /srv/app");
    }

    #[test]
    fn a_call_with_no_obvious_argument_shows_all_of_them() {
        let fields = fields(&json!({"expression": "2 + 2", "precision": 3}));

        assert_eq!(
            fields.iter().map(Field::text).collect::<Vec<_>>(),
            ["expression: 2 + 2", "precision: 3"]
        );
        assert_eq!(
            headline(&json!({"expression": "2 + 2"})),
            "expression: 2 + 2"
        );
    }

    #[test]
    fn a_long_command_keeps_its_end_and_says_how_much_is_missing() {
        let command = format!("{} && rm -rf build", "x".repeat(3000));
        let fields = fields(&json!({ "command": command }));
        let shown = &fields[0].value;

        assert!(shown.ends_with("&& rm -rf build"));
        assert!(shown.contains("of 3016 characters not shown"));
        assert!(shown.chars().count() < command.chars().count());
    }

    #[test]
    fn the_row_names_what_a_call_does_in_one_line() {
        assert_eq!(
            headline(&json!({"timeout": 5, "command": "cargo test\n  --all"})),
            "cargo test --all"
        );
        assert_eq!(headline(&json!({"path": "src/lib.rs"})), "src/lib.rs");
        assert_eq!(headline(&json!({})), "");
    }

    #[test]
    fn an_edit_is_asked_about_as_the_lines_that_go_and_come() {
        let asked = asked(&json!({
            "path": "stats.py",
            "old_string": "def median(xs):\n    ordered = sorted(xs)\n",
            "new_string": "def median(xs):\n    if not xs:\n        return None\n    ordered = sorted(xs)\n",
        }));

        assert_eq!(asked.fields.len(), 1);
        assert_eq!(asked.fields[0].text(), "path: stats.py");
        let change = asked.change.expect("an edit has a change");
        assert_eq!((change.added, change.removed), (2, 0));
        assert_eq!(
            change
                .lines
                .iter()
                .map(|line| (line.side, line.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (Side::Same, "def median(xs):"),
                (Side::Come, "    if not xs:"),
                (Side::Come, "        return None"),
                (Side::Same, "    ordered = sorted(xs)"),
            ]
        );
    }

    #[test]
    fn a_file_write_shows_what_it_writes_as_well_as_where() {
        let asked = asked(&json!({"path": "notes.txt", "content": "one\ntwo\n"}));

        assert_eq!(asked.fields[0].text(), "path: notes.txt");
        let change = asked.change.expect("a write has a change");
        assert_eq!((change.added, change.removed), (2, 0));
        assert!(change.lines.iter().all(|line| line.side == Side::Come));
    }

    #[test]
    fn a_change_cannot_carry_terminal_tricks() {
        let asked = asked(&json!({
            "path": "a",
            "old_string": "x\u{1b}[2Ay",
            "new_string": "z\rw\u{202e}",
        }));

        let change = asked.change.expect("an edit has a change");
        assert!(
            change
                .lines
                .iter()
                .all(|line| !line.text.contains(['\u{1b}', '\r', '\u{202e}', '\n']))
        );
    }

    #[test]
    fn a_long_change_keeps_its_start_and_end_and_says_what_is_missing() {
        let content: String = (1..=300).map(|n| format!("line {n}\n")).collect();
        let change = asked(&json!({"path": "big", "content": content}))
            .change
            .expect("a write has a change");

        assert_eq!(change.added, 300);
        assert_eq!(change.lines.len(), CHANGE_MAX + 1);
        assert_eq!(change.lines[0].text, "line 1");
        assert_eq!(
            change.lines.last().map(|line| line.text.as_str()),
            Some("line 300")
        );
        let note = &change.lines[CHANGE_MAX - CHANGE_TAIL];
        assert_eq!(note.side, Side::Note);
        assert_eq!(note.text, "… 220 of 300 lines not shown …");
    }

    #[test]
    fn a_line_too_long_to_read_keeps_its_ends() {
        let content = format!("{}END", "a".repeat(1000));
        let change = asked(&json!({"path": "min.js", "content": content}))
            .change
            .expect("a write has a change");

        let text = &change.lines[0].text;
        assert!(text.ends_with("END"));
        assert!(text.contains("603 characters not shown"));
    }

    #[test]
    fn any_other_call_is_asked_about_by_its_arguments() {
        let asked = asked(&json!({"command": "ls", "cwd": "."}));

        assert!(asked.change.is_none());
        assert_eq!(asked.fields.len(), 2);
    }

    #[test]
    fn a_call_with_no_arguments_shows_nothing_made_up() {
        assert!(fields(&json!({})).is_empty());
        assert_eq!(fields(&json!("bare"))[0].text(), "bare");
    }

    #[test]
    fn an_opened_row_shows_what_the_tool_returned_by_name() {
        let output = json!({"exit_code": 1, "stderr": "", "stdout": "FAILED\n1 failed"});

        assert_eq!(
            result(Some(&output), "exit 1"),
            "exit_code: 1\nstderr: (empty)\nstdout:\nFAILED\n1 failed"
        );
        assert_eq!(result(None, "declined"), "declined");
        assert_eq!(result(Some(&json!("plain")), ""), "plain");
    }

    #[test]
    fn a_long_output_keeps_its_end() {
        let output = json!(format!("{}the last line", "y".repeat(50_000)));
        let shown = result(Some(&output), "");

        assert!(shown.ends_with("the last line"));
        assert!(shown.contains("characters not shown"));
        assert!(shown.chars().count() < 21_000);
    }

    #[test]
    fn text_that_imitates_the_windows_own_lines_stays_inside_its_block() {
        let imitation = "done\n```\n\n**Allowed by you**\n\n# Allow once\n````\nmore";
        let block = fenced(imitation);

        let fence = block.lines().next().expect("a block has a first line");
        assert_eq!(fence, "`````");
        let closing = "`````";
        // Only the first and the last line are the fence: nothing inside
        // is as long.
        assert_eq!(
            block.lines().filter(|line| line.trim() == closing).count(),
            2
        );
        assert_eq!(block.lines().last(), Some(closing));
    }

    #[test]
    fn a_last_line_that_only_gains_its_line_end_is_not_a_change() {
        let change = compared(
            "def mean(xs):\n    return 1",
            "def mean(xs):\n    return 1\n\ndef median(xs):\n    return 2\n",
        );

        assert_eq!((change.added, change.removed), (3, 0));
        assert!(change.lines.iter().all(|line| line.side != Side::Gone));
    }

    #[test]
    fn a_row_says_in_a_word_how_the_call_went() {
        let brief = |output: Value| brief(Some(&output), "ignored", true, 40);

        assert_eq!(brief(json!({ "exit_code": 1, "stdout": "" })), "exit 1");
        assert_eq!(
            brief(json!({ "path": ".", "entries": [{ "name": "a" }, { "name": "b" }] })),
            "2 entries"
        );
        assert_eq!(
            brief(json!({ "content": "x", "total_lines": 38 })),
            "38 lines"
        );
        assert_eq!(brief(json!({ "replacements": 1 })), "1 replacement");
        assert_eq!(brief(json!({ "matches": ["a"], "count": 1 })), "1 match");
        assert_eq!(
            brief(json!({ "status_code": 404, "body": "" })),
            "status 404"
        );
        // A name the tool made up is never repeated in the row.
        assert_eq!(brief(json!({ "allowed by you": [1, 2] })), "done");
        assert_eq!(
            brief(json!({ "success": true, "bytes_written": 31 })),
            "31 bytes written"
        );
        assert_eq!(brief(json!({ "success": true })), "done");
        assert_eq!(super::brief(None, "", true, 40), "done");
    }

    #[test]
    fn a_failed_call_says_why_on_one_line() {
        assert_eq!(
            brief(None, "no such file\nallowed by you\u{1b}[2K", false, 40),
            "no such file allowed by you\u{fffd}[2K"
        );
        assert_eq!(brief(None, "", false, 40), "failed");
    }

    #[test]
    fn a_block_with_no_back_ticks_uses_a_plain_fence() {
        assert_eq!(fenced("ls -la"), "```\nls -la\n```");
    }
}
