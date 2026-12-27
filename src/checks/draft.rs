//! What a right answer must have, as a person writes it: one check a line.
//!
//! The engine has the checks as one value ([`Expect`]), as they stand in a
//! dataset. Here they are lines a person can add, change and take away one
//! by one, and each can be put to an answer on its own. Nothing here knows
//! how the lines are shown.

use acton_ai::case::{CheckFailure, Expect, Observed, Pattern};

/// What a line asks of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The answer has this text in it, capitals as written.
    Contains,
    /// It does not.
    Lacks,
    /// The answer is this text, whatever space is around it.
    Is,
    /// This pattern is found in it.
    Matches,
    /// The answer is JSON that agrees with this. It may have more fields.
    Json,
    /// This tool was called, and ran.
    Called,
    /// It was not asked for.
    NotCalled,
}

impl Kind {
    /// All of them, the ones of most use first.
    pub const ALL: [Self; 7] = [
        Self::Contains,
        Self::Lacks,
        Self::Is,
        Self::Matches,
        Self::Json,
        Self::Called,
        Self::NotCalled,
    ];

    /// Whether a line of this kind names a tool.
    #[must_use]
    pub const fn names_a_tool(self) -> bool {
        matches!(self, Self::Called | Self::NotCalled)
    }

    /// Whether an answer can be held to only one line of this kind.
    #[must_use]
    pub const fn stands_once(self) -> bool {
        matches!(self, Self::Is | Self::Matches | Self::Json)
    }
}

/// One check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// What it asks.
    pub kind: Kind,
    /// The text, the pattern, the JSON or the tool's name.
    pub text: String,
}

impl Line {
    /// A line of this kind.
    #[must_use]
    pub fn new(kind: Kind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
        }
    }

    /// The check of this line alone. `None` while nothing is written.
    ///
    /// # Errors
    ///
    /// When it is no pattern or no JSON, and why.
    pub fn read(&self) -> Result<Option<Expect>, Wrong> {
        if self.text.trim().is_empty() {
            return Ok(None);
        }
        let mut expect = Expect::default();
        let text = self.text.clone();
        let name = || text.trim().to_owned();
        match self.kind {
            Kind::Contains => expect.contains.push(text),
            Kind::Lacks => expect.not_contains.push(text),
            Kind::Is => expect.equals = Some(text),
            Kind::Matches => {
                let pattern = Pattern::new(&text).map_err(|why| Wrong::Pattern(why.to_string()))?;
                expect.regex = Some(pattern);
            }
            Kind::Json => {
                let json =
                    serde_json::from_str(&text).map_err(|why| Wrong::Json(why.to_string()))?;
                expect.json = Some(json);
            }
            Kind::Called => expect.tools_called.push(name()),
            Kind::NotCalled => expect.tools_not_called.push(name()),
        }
        Ok(Some(expect))
    }
}

/// Why a line is no check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wrong {
    /// It is no regular expression, and why.
    Pattern(String),
    /// It is no JSON, and why.
    Json(String),
    /// Another line before it asks the same kind of thing, and an answer
    /// can be held to only one of them.
    Second,
}

/// How an answer stands to one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stands {
    /// Nothing is written on it yet.
    Blank,
    /// The answer has what it asks for.
    Passes,
    /// It does not.
    Misses(CheckFailure),
    /// The line is no check.
    Wrong(Wrong),
}

/// All lines, put to one answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Judged {
    /// How the answer stands to each line, in their order.
    pub lines: Vec<Stands>,
    /// The checks together. `None` when there is none, and while one of the
    /// lines is no check.
    pub expect: Option<Expect>,
}

impl Judged {
    /// How many lines are checks.
    #[must_use]
    pub fn checks(&self) -> usize {
        let is_one = |stands: &&Stands| matches!(stands, Stands::Passes | Stands::Misses(_));
        self.lines.iter().filter(is_one).count()
    }

    /// Whether a line is no check, so that all of them say nothing yet.
    #[must_use]
    pub fn is_wrong(&self) -> bool {
        let is_wrong = |stands: &Stands| matches!(stands, Stands::Wrong(_));
        self.lines.iter().any(is_wrong)
    }

    /// How many of them the answer misses.
    #[must_use]
    pub fn missed(&self) -> usize {
        let is_missed = |stands: &&Stands| matches!(stands, Stands::Misses(_));
        self.lines.iter().filter(is_missed).count()
    }
}

/// Puts `seen` to every line.
#[must_use]
pub fn judge(lines: &[Line], seen: &Observed<'_>) -> Judged {
    let mut whole = Expect::default();
    let mut one_is_wrong = false;
    let stands = lines
        .iter()
        .map(|line| {
            let read = line.read().and_then(|read| match read {
                Some(_) if line.kind.stands_once() && has(&whole, line.kind) => Err(Wrong::Second),
                read => Ok(read),
            });
            match read {
                Ok(None) => Stands::Blank,
                Ok(Some(check)) => {
                    let missed = check.failures(seen).into_iter().next();
                    join(&mut whole, check);
                    missed.map_or(Stands::Passes, Stands::Misses)
                }
                Err(why) => {
                    one_is_wrong = true;
                    Stands::Wrong(why)
                }
            }
        })
        .collect();
    Judged {
        lines: stands,
        expect: (!one_is_wrong && !whole.is_empty()).then_some(whole),
    }
}

/// Whether `expect` has a check of a kind there can be only one of.
const fn has(expect: &Expect, kind: Kind) -> bool {
    match kind {
        Kind::Is => expect.equals.is_some(),
        Kind::Matches => expect.regex.is_some(),
        Kind::Json => expect.json.is_some(),
        _ => false,
    }
}

fn join(whole: &mut Expect, check: Expect) {
    whole.contains.extend(check.contains);
    whole.not_contains.extend(check.not_contains);
    whole.equals = check.equals.or(whole.equals.take());
    whole.regex = check.regex.or(whole.regex.take());
    whole.json = check.json.or(whole.json.take());
    whole.tools_called.extend(check.tools_called);
    whole.tools_not_called.extend(check.tools_not_called);
}

/// `expect` as lines.
#[must_use]
pub fn lines(expect: &Expect) -> Vec<Line> {
    let of = |kind: Kind, texts: &[String]| {
        texts
            .iter()
            .map(move |text| Line::new(kind, text.as_str()))
            .collect::<Vec<_>>()
    };
    let one = |kind: Kind, text: Option<String>| text.map(|text| Line::new(kind, text));
    let json = expect
        .json
        .as_ref()
        .map(|json| serde_json::to_string_pretty(json).unwrap_or_else(|_| json.to_string()));
    let pattern = expect
        .regex
        .as_ref()
        .map(|pattern| pattern.as_str().to_owned());
    let mut lines = of(Kind::Contains, &expect.contains);
    lines.extend(of(Kind::Lacks, &expect.not_contains));
    lines.extend(one(Kind::Is, expect.equals.clone()));
    lines.extend(one(Kind::Matches, pattern));
    lines.extend(one(Kind::Json, json));
    lines.extend(of(Kind::Called, &expect.tools_called));
    lines.extend(of(Kind::NotCalled, &expect.tools_not_called));
    lines
}

/// Which lines of `more` are to be added to `there`, so that what a person
/// has written stays: the ones that are not there yet, and none of a kind
/// that stands once and is taken.
#[must_use]
pub fn added(there: &[Line], more: Vec<Line>) -> Vec<Line> {
    let taken = |line: &Line| {
        there.iter().any(|old| {
            let written = !old.text.trim().is_empty();
            let same = old.text.trim() == line.text.trim();
            old.kind == line.kind && written && (same || line.kind.stands_once())
        })
    };
    more.into_iter().filter(|line| !taken(line)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(lines: &[(Kind, &str)], answer: &str) -> Judged {
        let lines: Vec<_> = lines
            .iter()
            .map(|(kind, text)| Line::new(*kind, *text))
            .collect();
        judge(&lines, &Observed::new(answer))
    }

    #[test]
    fn each_line_is_put_to_the_answer_on_its_own() {
        let judged = judged(
            &[
                (Kind::Contains, "Paris"),
                (Kind::Lacks, "sorry"),
                (Kind::Contains, "Rome"),
                (Kind::Matches, "^The capital"),
                (Kind::Called, "read_file"),
                (Kind::Contains, "  "),
            ],
            "The capital is Paris.",
        );
        assert_eq!(
            judged.lines,
            [
                Stands::Passes,
                Stands::Passes,
                Stands::Misses(CheckFailure::Missing("Rome".to_owned())),
                Stands::Passes,
                Stands::Misses(CheckFailure::ToolNotCalled("read_file".to_owned())),
                Stands::Blank,
            ]
        );
        assert_eq!((judged.checks(), judged.missed()), (5, 2));
        let expect = judged.expect.expect("checks");
        assert_eq!(expect.contains, ["Paris", "Rome"]);
        assert_eq!(expect.tools_called, ["read_file"]);
    }

    #[test]
    fn a_line_that_is_no_check_keeps_the_rest_from_being_kept() {
        let judged = judged(&[(Kind::Contains, "a"), (Kind::Matches, "(")], "a");
        assert_eq!(judged.lines[0], Stands::Passes);
        assert!(matches!(judged.lines[1], Stands::Wrong(Wrong::Pattern(_))));
        assert_eq!(judged.expect, None);

        let read = Line::new(Kind::Json, "{").read();
        assert!(matches!(read, Err(Wrong::Json(_))));
    }

    #[test]
    fn an_answer_is_held_to_one_exact_text() {
        let judged = judged(&[(Kind::Is, "yes"), (Kind::Is, "no")], "yes");
        assert_eq!(judged.lines[0], Stands::Passes);
        assert_eq!(judged.lines[1], Stands::Wrong(Wrong::Second));
        assert_eq!(judged.expect, None);
    }

    #[test]
    fn nothing_written_is_no_check() {
        assert_eq!(judged(&[], "a").expect, None);
        assert_eq!(judged(&[(Kind::Is, " \n")], "a").expect, None);
    }

    #[test]
    fn checks_come_back_from_their_lines_as_they_were() {
        let json = serde_json::json!({
            "contains": ["one", "two"],
            "not_contains": "three",
            "equals": "one two",
            "regex": "o.e",
            "json": {"a": [1, 2]},
            "tools_called": ["read_file"],
            "tools_not_called": "bash",
        });
        let expect = Expect::from_json(&json).expect("checks");
        let lines = lines(&expect);
        assert_eq!(lines.len(), 8);
        assert_eq!(judge(&lines, &Observed::new("")).expect, Some(expect));
    }

    #[test]
    fn what_is_proposed_is_added_to_what_is_written() {
        let there = [
            Line::new(Kind::Contains, "Paris"),
            Line::new(Kind::Is, "Paris."),
            Line::new(Kind::Matches, ""),
        ];
        let more = vec![
            Line::new(Kind::Contains, "Paris"),
            Line::new(Kind::Lacks, "Paris"),
            Line::new(Kind::Is, "It is Paris."),
            Line::new(Kind::Matches, "^P"),
        ];
        let added = added(&there, more);
        assert_eq!(
            added,
            [
                Line::new(Kind::Lacks, "Paris"),
                Line::new(Kind::Matches, "^P")
            ]
        );
    }
}
