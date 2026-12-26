//! What the app keeps with each saved turn besides its messages.
//!
//! The engine's store keeps one text of the application's own with every
//! turn, and reads none of it. The app writes there what the window showed
//! of the turn and the messages do not hold: how the turn ended, the tools
//! it called and what came of each, what it took, and where it was
//! answered from.
//!
//! This file is the whole of the format. [`Note::text`] writes it,
//! [`read`] reads it, and nothing else in the app knows the name of a
//! field. A later version of the app has to read what this one wrote, and
//! this one has to open a chat a later one wrote in, so:
//!
//! - A note says whose it is and which version of the format it is in
//!   (`app`, `v`). One that is not the app's, or is in a version this app
//!   does not know, is skipped: [`read`] gives `None`, and the turn is
//!   drawn from its messages alone.
//! - A field this version does not know is ignored, and a field that is
//!   left out is absent. A word this version does not know for how a turn
//!   ended, or for who let a call run, reads as "not answered", and one
//!   for a place reads as "not known".
//! - Adding a field keeps the version. The version goes up only when an
//!   older app would draw something wrong from the note.
//!
//! A note also says which question of the chat it belongs to (`turn`),
//! counted from 0 over the questions the store holds. The messages the
//! store gives back carry no name of their turn, and a turn saved before
//! the app wrote notes has none, so the order of the notes alone cannot
//! say which turn each is about.

use std::sync::Arc;

use acton_ai::memory::COMPACTION_NOTICE;
use acton_ai::messages::{Message, MessageRole};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::caps::{Bill, TokenCap};
use crate::own_command;
use crate::sources::Sources;

/// Whose notes these are.
pub const APP: &str = "acton-ai-desktop";

/// The version of the format this app writes, and the newest it reads.
pub const VERSION: u64 = 1;

/// The most of one call's arguments, or of what it returned, that is kept
/// whole, in bytes of JSON. A longer one is kept as its start.
pub const VALUE_MAX: usize = 16 * 1024;

/// How much of a longer one is kept, in bytes of text.
pub const HEAD_MAX: usize = 4 * 1024;

/// The longest name, summary or reason that is kept.
pub const LINE_MAX: usize = 1024;

/// The most of an answer's text that is kept in a note.
pub const SHOWN_MAX: usize = 64 * 1024;

/// The longest note the app writes. The engine takes twice that.
pub const NOTE_MAX: usize = 512 * 1024;

/// How a turn ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "&'static str")]
pub enum Ending {
    /// The model answered.
    Complete,
    /// The person stopped it.
    Stopped,
    /// It failed. The note says why.
    Failed,
    /// Nothing says how.
    #[default]
    Unanswered,
}

impl From<String> for Ending {
    fn from(word: String) -> Self {
        match word.as_str() {
            "complete" => Self::Complete,
            "stopped" => Self::Stopped,
            "failed" => Self::Failed,
            _ => Self::Unanswered,
        }
    }
}

impl From<Ending> for &'static str {
    fn from(ending: Ending) -> Self {
        match ending {
            Ending::Complete => "complete",
            Ending::Stopped => "stopped",
            Ending::Failed => "failed",
            Ending::Unanswered => "unanswered",
        }
    }
}

/// Who let a call run, or did not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "&'static str")]
pub enum Consent {
    /// Nobody was asked.
    NotAsked,
    /// The person said yes to this call.
    Allowed,
    /// The person said "always" for this tool.
    AlwaysAllowed,
    /// The person said no.
    Declined,
    /// The turn ended before the person answered.
    Unanswered,
}

impl From<String> for Consent {
    fn from(word: String) -> Self {
        match word.as_str() {
            "not_asked" => Self::NotAsked,
            "allowed" => Self::Allowed,
            "always_allowed" => Self::AlwaysAllowed,
            "declined" => Self::Declined,
            _ => Self::Unanswered,
        }
    }
}

impl From<Consent> for &'static str {
    fn from(consent: Consent) -> Self {
        match consent {
            Consent::NotAsked => "not_asked",
            Consent::Allowed => "allowed",
            Consent::AlwaysAllowed => "always_allowed",
            Consent::Declined => "declined",
            Consent::Unanswered => "unanswered",
        }
    }
}

/// Where a turn was sent to be answered.
///
/// These are the format's own words for a place, apart from whatever the
/// window calls it. So the window can be reworded without changing which
/// two places count as the same.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "PlaceWritten", into = "PlaceWritten")]
pub enum Sent {
    /// Nowhere: the model runs on this machine.
    Here,
    /// Nowhere: the model is part of the app.
    BuiltIn,
    /// To another machine or a service, by the name of its host.
    Host(String),
    /// To OpenAI, on the person's ChatGPT plan.
    ChatGptPlan,
    /// Nothing says where. Two such places are never the same place.
    #[default]
    Unknown,
}

impl Sent {
    /// Whether a chat that was sent here last is known to be at `other`
    /// already. A place nothing is known about is never the same as
    /// another, and not as itself either.
    #[must_use]
    pub fn is(&self, other: &Self) -> bool {
        !matches!(self, Self::Unknown) && self == other
    }
}

#[derive(Serialize, Deserialize)]
struct PlaceWritten {
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<String>,
}

impl From<PlaceWritten> for Sent {
    fn from(place: PlaceWritten) -> Self {
        match (place.kind.as_str(), place.host) {
            ("here", _) => Self::Here,
            ("built_in", _) => Self::BuiltIn,
            ("chatgpt_plan", _) => Self::ChatGptPlan,
            ("host", Some(host)) if !host.trim().is_empty() => Self::Host(host),
            _ => Self::Unknown,
        }
    }
}

impl From<Sent> for PlaceWritten {
    fn from(sent: Sent) -> Self {
        let (kind, host) = match sent {
            Sent::Here => ("here", None),
            Sent::BuiltIn => ("built_in", None),
            Sent::ChatGptPlan => ("chatgpt_plan", None),
            Sent::Host(host) => ("host", Some(host)),
            Sent::Unknown => ("unknown", None),
        };
        Self {
            kind: kind.to_owned(),
            host,
        }
    }
}

/// What answered a turn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnsweredBy {
    /// The engine's name for the provider.
    #[serde(default)]
    pub provider: String,
    /// The model it served.
    #[serde(default)]
    pub model: String,
    /// Where the turn was sent.
    #[serde(default)]
    pub place: Sent,
}

/// What a turn that ran to its end took.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    /// From sending the question to the end of the answer.
    pub elapsed_ms: u64,
    /// Tokens sent to the model, cached or not.
    pub input_tokens: u64,
    /// How many of those a prompt cache served.
    pub cached_tokens: u64,
    /// Tokens the model wrote.
    pub output_tokens: u64,
    /// Where the provider's tokens stood against the setup's cap on them
    /// when the turn had ended, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<TokenCap>,
    /// What the answer cost, and where the dollars stood against the
    /// setup's spend cap. A turn saved before the app showed either has
    /// none, and one with nothing to say is written as it always was.
    #[serde(default, skip_serializing_if = "Bill::is_empty")]
    pub bill: Bill,
}

/// The start of something too long to keep whole.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clipped {
    /// How long all of it was, in bytes of JSON.
    pub bytes: usize,
    /// How it began, as text. Empty when not even that was kept.
    #[serde(default)]
    pub head: String,
}

/// How a call ended.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Returned {
    /// Whether the tool ran and returned a value.
    pub success: bool,
    /// One line on what came of it.
    #[serde(default)]
    pub summary: String,
    /// Everything the tool returned, when that is known and short enough
    /// to keep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    /// The start of what it returned, when all of it was too long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_clipped: Option<Clipped>,
}

/// One call the model made to a tool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    /// The engine's name for the call.
    pub call: String,
    /// The tool.
    pub name: String,
    /// The arguments the model gave. Null when they were too long to
    /// keep.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub arguments: Value,
    /// Their start, when all of them were too long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments_clipped: Option<Clipped>,
    /// How much of the answer's text had arrived when the call was made,
    /// in bytes.
    #[serde(default)]
    pub at: usize,
    /// Who let it run.
    pub consent: Consent,
    /// How it ended. Absent for a call whose turn ended first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Returned>,
}

/// What the app keeps of one turn besides its messages.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// How the turn ended.
    pub ending: Ending,
    /// Why, for a turn that failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The answer's text as the window showed it, when the messages do
    /// not give the same: a turn that was stopped leaves no answer among
    /// them, and an answer that called tools is kept there in pieces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    /// How long that text was, in bytes, when only its start was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_clipped: Option<usize>,
    /// What answered, and where the turn was sent for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<AnsweredBy>,
    /// What the turn took, when it ran to its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<Receipt>,
    /// The tools the answer called, in the order it called them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    /// How many more calls there were that the note had no room for,
    /// when there were any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_dropped: Option<usize>,
    /// The web pages those calls drew on. What a long page returned is cut
    /// above, so the list is kept apart from the calls. Absent for a turn
    /// that drew on none, and for one saved before the app listed them.
    #[serde(default, skip_serializing_if = "Sources::is_empty")]
    pub sources: Sources,
}

/// A note as it is written: with whose it is, its version and its turn.
#[derive(Serialize)]
struct Written<'a> {
    app: &'static str,
    v: u64,
    turn: usize,
    #[serde(flatten)]
    note: &'a Note,
}

/// The part of a note that says whether the rest can be read.
#[derive(Deserialize)]
struct Head {
    app: String,
    v: u64,
    turn: usize,
}

/// A note that was read, with the turn it says it is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    /// Which question of the chat it belongs to, counted from 0.
    pub turn: usize,
    /// The engine's name for the turn, as the store kept the note under.
    pub engine_turn: Arc<str>,
    /// The note.
    pub note: Note,
}

/// Reads a note: the question it belongs to, and what it holds.
///
/// `None` for anything that is not a note this version can read: text
/// that is not a JSON object, a note of another application, one in a
/// newer version of the format, and one with a field of the wrong kind.
/// The chat is opened all the same, and the turn is drawn from its
/// messages.
#[must_use]
pub fn read(text: &str) -> Option<(usize, Note)> {
    let value: Value = serde_json::from_str(text).ok()?;
    if !value.is_object() {
        return None;
    }
    let head = Head::deserialize(&value).ok()?;
    if head.app != APP || head.v == 0 || head.v > VERSION {
        return None;
    }
    let note = Note::deserialize(&value).ok()?;
    Some((head.turn, note))
}

/// The notes of a chat, each at the place of the question it belongs to.
///
/// A chat with `questions` questions gets as many places. A note that
/// names a question the chat does not have is left out. A question that
/// was tried more than once has a note for each try, in the order `kept`
/// has them, which is the order they were saved in.
#[must_use]
pub fn by_question(kept: impl IntoIterator<Item = Kept>, questions: usize) -> Vec<Vec<Kept>> {
    let mut placed: Vec<Vec<Kept>> = vec![Vec::new(); questions];
    for note in kept {
        if let Some(place) = placed.get_mut(note.turn) {
            place.push(note);
        }
    }
    placed
}

/// Where a chat's latest question was sent, when its note says so.
///
/// The latest try at it counts. `None` when it has no note that could be
/// read, and when that note names no place. An earlier question's place does not
/// count: what was said since may never have been sent there.
#[must_use]
pub fn last_sent(notes: &[Vec<Kept>]) -> Option<&Sent> {
    let by = notes.last()?.last()?.note.answered_by.as_ref()?;
    (!matches!(by.place, Sent::Unknown)).then_some(&by.place)
}

/// Where a saved chat's latest question was sent, from everything the
/// store holds of the chat and the notes it holds.
///
/// This is [`last_sent`] over the notes as [`by_question`] places them.
#[must_use]
pub fn latest(said: &[Message], notes: &[Kept]) -> Option<Sent> {
    let placed = by_question(notes.iter().cloned(), questions(said));
    last_sent(&placed).cloned()
}

/// Whether a message of a saved chat is a question the person asked.
///
/// A summary the engine wrote of older messages is kept among the
/// messages, worded as a note to the model. It is not a question,
/// whatever role the store gives it back with. Neither is a note the app
/// gave the model, such as the one about a command the person ran.
#[must_use]
pub fn is_question(message: &Message) -> bool {
    if message.role != MessageRole::User {
        return false;
    }
    let text = message.text();
    !text.starts_with(COMPACTION_NOTICE) && !own_command::is_note(&text)
}

/// How many questions a saved chat holds.
#[must_use]
pub fn questions(said: &[Message]) -> usize {
    said.iter().filter(|message| is_question(message)).count()
}

/// The longest start of `text` that is at most `most` bytes and ends
/// between two characters.
fn start(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn shorten(text: &mut String, most: usize) {
    let kept = start(text, most).len();
    text.truncate(kept);
}

/// How long a value is as JSON, in bytes.
fn size(value: &Value) -> usize {
    serde_json::to_string(value).map_or(0, |json| json.len())
}

/// How long a call is in a written note, in bytes.
fn written(tool: &Tool) -> usize {
    serde_json::to_string(tool).map_or(0, |json| json.len())
}

/// A value's start as text: a text as it is, anything else as JSON over
/// several lines.
fn head(value: &Value) -> String {
    let whole = match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    start(&whole, HEAD_MAX).to_owned()
}

/// A value that is short enough to keep, or its start.
fn kept(value: Value) -> (Value, Option<Clipped>) {
    let bytes = size(&value);
    if bytes <= VALUE_MAX {
        return (value, None);
    }
    let head = head(&value);
    (Value::Null, Some(Clipped { bytes, head }))
}

fn clean_text(text: &mut String, clean: &impl Fn(&str) -> Option<String>) {
    if let Some(cleaned) = clean(text) {
        *text = cleaned;
    }
}

/// Applies `clean` to every text in a value: each text, and each name of
/// a field.
pub fn clean_value(value: &mut Value, clean: &impl Fn(&str) -> Option<String>) {
    match value {
        Value::String(text) => clean_text(text, clean),
        Value::Array(items) => {
            for item in items {
                clean_value(item, clean);
            }
        }
        Value::Object(map) => {
            let fields = std::mem::take(map);
            for (mut name, mut field) in fields {
                clean_text(&mut name, clean);
                clean_value(&mut field, clean);
                map.insert(name, field);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

impl Tool {
    /// How much room the call's arguments take in the note.
    fn arguments_size(&self) -> usize {
        size(&self.arguments)
            + self
                .arguments_clipped
                .as_ref()
                .map_or(0, |cut| cut.head.len())
    }

    /// How much room what the call returned takes in the note.
    fn output_size(&self) -> usize {
        self.result.as_ref().map_or(0, |result| {
            result.output.as_ref().map_or(0, size)
                + result
                    .output_clipped
                    .as_ref()
                    .map_or(0, |cut| cut.head.len())
        })
    }

    /// Keeps nothing of what the call returned but how long it was.
    fn drop_output(&mut self) {
        let Some(result) = &mut self.result else {
            return;
        };
        let bytes = match (&result.output, &result.output_clipped) {
            (_, Some(cut)) => cut.bytes,
            (Some(output), None) => size(output),
            (None, None) => return,
        };
        result.output = None;
        result.output_clipped = Some(Clipped {
            bytes,
            head: String::new(),
        });
    }

    /// Keeps nothing of the call's arguments but how long they were.
    fn drop_arguments(&mut self) {
        let bytes = self
            .arguments_clipped
            .as_ref()
            .map_or_else(|| size(&self.arguments), |cut| cut.bytes);
        self.arguments = Value::Null;
        self.arguments_clipped = Some(Clipped {
            bytes,
            head: String::new(),
        });
    }
}

impl Note {
    /// The note with `clean` applied to every text in it. `clean` gives
    /// `None` for a text it leaves as it is.
    ///
    /// This is how the tokens of a sign-in are taken out. It comes before
    /// [`clipped`](Self::clipped): a text that is cut first can end in
    /// half a token, which nothing recognises any more.
    #[must_use]
    pub fn cleaned(mut self, clean: &impl Fn(&str) -> Option<String>) -> Self {
        if let Some(why) = &mut self.why {
            clean_text(why, clean);
        }
        if let Some(shown) = &mut self.shown {
            clean_text(shown, clean);
        }
        if let Some(by) = &mut self.answered_by {
            clean_text(&mut by.provider, clean);
            clean_text(&mut by.model, clean);
            if let Sent::Host(host) = &mut by.place {
                clean_text(host, clean);
            }
        }
        self.sources = self.sources.cleaned(clean);
        for tool in &mut self.tools {
            clean_text(&mut tool.call, clean);
            clean_text(&mut tool.name, clean);
            clean_value(&mut tool.arguments, clean);
            if let Some(cut) = &mut tool.arguments_clipped {
                clean_text(&mut cut.head, clean);
            }
            if let Some(result) = &mut tool.result {
                clean_text(&mut result.summary, clean);
                if let Some(output) = &mut result.output {
                    clean_value(output, clean);
                }
                if let Some(cut) = &mut result.output_clipped {
                    clean_text(&mut cut.head, clean);
                }
            }
        }
        self
    }

    /// The note cut down to what is kept: each long text as its start,
    /// and the whole within [`NOTE_MAX`].
    ///
    /// The arguments of a call and what it returned are kept whole up to
    /// [`VALUE_MAX`], and as their first [`HEAD_MAX`] bytes beyond it,
    /// with how long they were. If the note is still too long, what the
    /// calls returned goes first, the largest first, then their
    /// arguments, and then calls from the end, which are counted. The
    /// result is always well-formed.
    #[must_use]
    pub fn clipped(mut self) -> Self {
        if let Some(why) = &mut self.why {
            shorten(why, LINE_MAX);
        }
        if let Some(shown) = &mut self.shown
            && shown.len() > SHOWN_MAX
        {
            self.shown_clipped = Some(shown.len());
            shorten(shown, SHOWN_MAX);
        }
        if let Some(by) = &mut self.answered_by {
            shorten(&mut by.provider, LINE_MAX);
            shorten(&mut by.model, LINE_MAX);
            if let Sent::Host(host) = &mut by.place {
                shorten(host, LINE_MAX);
            }
        }
        self.sources = self.sources.clipped();
        for tool in &mut self.tools {
            shorten(&mut tool.call, LINE_MAX);
            shorten(&mut tool.name, LINE_MAX);
            if tool.arguments_clipped.is_none() {
                let (arguments, cut) = kept(std::mem::take(&mut tool.arguments));
                tool.arguments = arguments;
                tool.arguments_clipped = cut;
            }
            if let Some(result) = &mut tool.result {
                shorten(&mut result.summary, LINE_MAX);
                if let Some(output) = result.output.take() {
                    let (output, cut) = kept(output);
                    result.output = (!output.is_null()).then_some(output);
                    result.output_clipped = cut;
                }
            }
        }
        self.fit();
        self
    }

    /// Makes room until the note is within [`NOTE_MAX`].
    ///
    /// The note is written out once to see how far over it is. After that
    /// each call is measured alone, before and after it gives something
    /// up, so a turn with thousands of calls is not written out again
    /// for each one.
    fn fit(&mut self) {
        let over = self.size().saturating_sub(NOTE_MAX);
        // What the calls returned, the largest first.
        let over = self.shed(over, 0, Tool::output_size, Tool::drop_output);
        // Then what they were given.
        let over = self.shed(
            over,
            size(&Value::Null),
            Tool::arguments_size,
            Tool::drop_arguments,
        );
        // Then the calls themselves, the last first. Each takes its own
        // length and the comma before it.
        let mut over = over;
        while over > 0 {
            let Some(tool) = self.tools.pop() else {
                break;
            };
            over = over.saturating_sub(written(&tool) + 1);
            self.count_dropped();
        }
        // The count of the calls that went takes a little room itself.
        while self.size() > NOTE_MAX && self.tools.pop().is_some() {
            self.count_dropped();
        }
    }

    /// One more call that the note has no room for.
    fn count_dropped(&mut self) {
        self.tools_dropped = Some(self.tools_dropped.map_or(1, |dropped| dropped + 1));
    }

    /// Has the calls with the most of `weight` give it up with `drop`,
    /// the heaviest first, until that made up for `over` bytes. A call
    /// with no more than `least` has nothing to give. Says how far over
    /// the note still is.
    fn shed(
        &mut self,
        mut over: usize,
        least: usize,
        weight: impl Fn(&Tool) -> usize,
        drop: impl Fn(&mut Tool),
    ) -> usize {
        if over == 0 {
            return 0;
        }
        let mut heaviest: Vec<(usize, usize)> = self
            .tools
            .iter()
            .enumerate()
            .map(|(index, tool)| (weight(tool), index))
            .filter(|(weight, _)| *weight > least)
            .collect();
        heaviest.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, index) in heaviest {
            if over == 0 {
                break;
            }
            let Some(tool) = self.tools.get_mut(index) else {
                continue;
            };
            let before = written(tool);
            drop(tool);
            over = over.saturating_sub(before.saturating_sub(written(tool)));
        }
        over
    }

    /// How long the note is when written, in bytes.
    fn size(&self) -> usize {
        self.written(usize::MAX).len()
    }

    fn written(&self, turn: usize) -> String {
        serde_json::to_string(&Written {
            app: APP,
            v: VERSION,
            turn,
            note: self,
        })
        .unwrap_or_default()
    }

    /// The note as it is kept, for the question numbered `turn`.
    ///
    /// `None` for a note that is longer than `most` bytes, which the
    /// store would refuse together with the turn it belongs to. A note
    /// that went through [`clipped`](Self::clipped) is never that long.
    #[must_use]
    pub fn text(&self, turn: usize, most: usize) -> Option<String> {
        let text = self.written(turn);
        (!text.is_empty() && text.len() <= most).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::memory::summary_message;
    use serde_json::json;

    use super::*;
    use crate::caps::{Cost, Dollars};

    fn tool(call: &str, arguments: Value, output: Option<Value>) -> Tool {
        Tool {
            call: call.to_owned(),
            name: "read_file".to_owned(),
            arguments,
            arguments_clipped: None,
            at: 12,
            consent: Consent::Allowed,
            result: output.map(|output| Returned {
                success: true,
                summary: "read 14 lines".to_owned(),
                output: Some(output),
                output_clipped: None,
            }),
        }
    }

    fn whole() -> Note {
        Note {
            ending: Ending::Complete,
            why: None,
            shown: Some("First this.Then that.".to_owned()),
            shown_clipped: None,
            answered_by: Some(AnsweredBy {
                provider: "local".to_owned(),
                model: "gemma3:27b".to_owned(),
                place: Sent::Here,
            }),
            receipt: Some(Receipt {
                elapsed_ms: 4_210,
                input_tokens: 1_200,
                cached_tokens: 800,
                output_tokens: 310,
                cap: Some(TokenCap::exact(412_300, 2_000_000)),
                bill: Bill::default(),
            }),
            tools: vec![
                tool(
                    "call_a",
                    json!({ "path": "notes.txt" }),
                    Some(json!({ "text": "fourteen lines" })),
                ),
                // Its turn ended before it returned.
                tool("call_b", json!({ "path": "more.txt" }), None),
            ],
            tools_dropped: None,
            sources: Sources::default(),
        }
    }

    #[test]
    fn a_note_is_read_back_as_it_was_written() {
        let note = whole();
        let text = note.text(3, NOTE_MAX).expect("a short note is written");

        assert_eq!(read(&text), Some((3, note)));
    }

    #[test]
    fn a_note_is_written_with_whose_it_is_its_version_and_its_turn() {
        let text = whole().text(3, NOTE_MAX).expect("a short note is written");
        let value: Value = serde_json::from_str(&text).expect("a note is JSON");

        assert_eq!(value["app"], "acton-ai-desktop");
        assert_eq!(value["v"], 1);
        assert_eq!(value["turn"], 3);
        assert_eq!(value["ending"], "complete");
        assert_eq!(value["answered_by"]["place"], json!({ "kind": "here" }));
        assert_eq!(value["receipt"]["elapsed_ms"], 4_210);
        assert_eq!(
            value["receipt"]["cap"],
            json!({ "used": 412_300, "cap": 2_000_000 })
        );
        assert_eq!(value["tools"][0]["consent"], "allowed");
        assert_eq!(
            value["tools"][0]["result"]["output"]["text"],
            "fourteen lines"
        );
        // What is not there is not written.
        assert!(value.get("why").is_none());
        assert!(value["tools"][1].get("result").is_none());
        assert!(value.get("tools_dropped").is_none());
    }

    #[test]
    fn a_receipt_from_before_caps_were_kept_is_read_as_one_without() {
        let text = r#"{"app":"acton-ai-desktop","v":1,"turn":0,"ending":"complete",
            "receipt":{"elapsed_ms":900,"input_tokens":12,"cached_tokens":0,"output_tokens":3}}"#;
        let (_, note) = read(text).expect("a note of an earlier build");

        assert_eq!(
            note.receipt,
            Some(Receipt {
                elapsed_ms: 900,
                input_tokens: 12,
                cached_tokens: 0,
                output_tokens: 3,
                cap: None,
                bill: Bill::default(),
            })
        );
        // And a receipt with no cap is written as it always was.
        let written = note.text(0, NOTE_MAX).expect("a short note is written");
        assert!(!written.contains("\"cap\""), "{written}");
        // The same goes for what the answer cost.
        assert!(!written.contains("\"bill\""), "{written}");
    }

    #[test]
    fn what_an_answer_cost_is_kept_with_its_receipt_and_read_back() {
        let bill = Bill::of(
            Cost::Micros(42_100),
            Some(Dollars::exact(420_000, Some(5_000_000)).about()),
        );
        let mut note = whole();
        note.receipt.as_mut().expect("a receipt").bill = bill;

        let written = note.text(3, NOTE_MAX).expect("a short note is written");
        assert!(
            written.contains(
                r#""bill":{"cost":{"micros":42100},"spend":{"spent":420000,"cap":5000000,"estimated":true}}"#
            ),
            "{written}"
        );
        let (turn, back) = read(&written).expect("the note is read back");
        assert_eq!(turn, 3);
        assert_eq!(back.receipt.expect("a receipt").bill, bill);

        // A missing price is kept as that, not as a number.
        note.receipt.as_mut().expect("a receipt").bill = Bill::of(Cost::NoPrice, None);
        let written = note.text(3, NOTE_MAX).expect("a short note is written");
        assert!(
            written.contains(r#""bill":{"cost":"no_price"}"#),
            "{written}"
        );
        let (_, back) = read(&written).expect("the note is read back");
        assert_eq!(back.receipt.expect("a receipt").bill.cost, Cost::NoPrice);
    }

    #[test]
    fn the_least_a_note_can_say_is_read() {
        let text = r#"{"app":"acton-ai-desktop","v":1,"turn":0,"ending":"stopped"}"#;
        let (turn, note) = read(text).expect("a note with nothing optional in it");

        assert_eq!(turn, 0);
        assert_eq!(
            note,
            Note {
                ending: Ending::Stopped,
                ..Note::default()
            }
        );
    }

    #[test]
    fn a_note_this_version_cannot_read_is_skipped() {
        let with = |change: &dyn Fn(&mut Value)| {
            let mut value: Value =
                serde_json::from_str(&whole().text(0, NOTE_MAX).expect("written")).expect("JSON");
            change(&mut value);
            value.to_string()
        };

        // A later version of the format, which may mean something else by
        // the same fields.
        assert_eq!(read(&with(&|note| note["v"] = json!(2))), None);
        assert_eq!(read(&with(&|note| note["v"] = json!(0))), None);
        assert_eq!(read(&with(&|note| note["v"] = json!("1"))), None);
        // Somebody else's note in the same store.
        assert_eq!(read(&with(&|note| note["app"] = json!("acton-ai"))), None);
        // No word on which question it belongs to.
        assert_eq!(
            read(&with(&|note| {
                note.as_object_mut().expect("an object").remove("turn");
            })),
            None
        );
        // A field of the wrong kind.
        assert_eq!(read(&with(&|note| note["tools"] = json!("none"))), None);
        // Not a note at all.
        assert_eq!(read(""), None);
        assert_eq!(read("the tools ran fine"), None);
        assert_eq!(read("[1, 2, 3]"), None);
        assert_eq!(read("null"), None);
    }

    #[test]
    fn what_a_later_version_adds_is_ignored_and_its_new_words_are_not_guessed() {
        let text = json!({
            "app": "acton-ai-desktop",
            "v": 1,
            "turn": 2,
            "ending": "paused",
            "mood": "added later",
            "answered_by": {
                "provider": "far",
                "model": "far-model",
                "place": { "kind": "orbit", "station": "added later" },
                "region": "added later",
            },
            "tools": [{
                "call": "call_a",
                "name": "read_file",
                "consent": "delegated",
                "result": { "success": true, "cost": 3 },
            }],
        })
        .to_string();
        let (turn, note) = read(&text).expect("a note with more in it than this version knows");

        assert_eq!(turn, 2);
        // A word for an ending that this version does not know says
        // nothing about how the turn ended.
        assert_eq!(note.ending, Ending::Unanswered);
        assert_eq!(note.tools[0].consent, Consent::Unanswered);
        // And a kind of place it does not know is no known place.
        let by = note.answered_by.expect("who answered");
        assert_eq!(by.place, Sent::Unknown);
        assert_eq!(by.model, "far-model");
        assert_eq!(note.tools[0].arguments, Value::Null);
    }

    #[test]
    fn a_place_is_kept_by_its_kind_and_a_host_by_its_name() {
        let kept = |sent: Sent| {
            let note = Note {
                answered_by: Some(AnsweredBy {
                    place: sent,
                    ..AnsweredBy::default()
                }),
                ..Note::default()
            };
            let text = note.text(0, NOTE_MAX).expect("written");
            read(&text)
                .expect("read")
                .1
                .answered_by
                .expect("kept")
                .place
        };

        for sent in [
            Sent::Here,
            Sent::BuiltIn,
            Sent::ChatGptPlan,
            Sent::Host("api.example.com".to_owned()),
            Sent::Unknown,
        ] {
            assert_eq!(kept(sent.clone()), sent);
        }
        // A host with no name is no known place.
        let nameless = r#"{"app":"acton-ai-desktop","v":1,"turn":0,"ending":"complete",
            "answered_by":{"place":{"kind":"host","host":" "}}}"#;
        let by = read(nameless).expect("read").1.answered_by.expect("kept");
        assert_eq!(by.place, Sent::Unknown);
    }

    #[test]
    fn a_place_nothing_is_known_about_is_not_the_same_as_any_place() {
        let host = Sent::Host("api.example.com".to_owned());

        assert!(host.is(&host.clone()));
        assert!(Sent::ChatGptPlan.is(&Sent::ChatGptPlan));
        assert!(!host.is(&Sent::Host("api.example.org".to_owned())));
        assert!(!host.is(&Sent::ChatGptPlan));
        assert!(!Sent::Unknown.is(&Sent::Unknown));
        assert!(!Sent::Unknown.is(&host));
    }

    fn kept_note(turn: usize, place: Sent) -> Kept {
        Kept {
            turn,
            engine_turn: Arc::from("turn_01h455vb4pex5vsknk084sn02q"),
            note: Note {
                ending: Ending::Complete,
                answered_by: Some(AnsweredBy {
                    place,
                    ..AnsweredBy::default()
                }),
                ..Note::default()
            },
        }
    }

    #[test]
    fn each_note_goes_to_the_question_it_names() {
        let away = Sent::Host("api.example.com".to_owned());
        let notes = [
            kept_note(2, Sent::Here),
            kept_note(0, away.clone()),
            // A second try at the question.
            kept_note(2, away.clone()),
            // A question the chat does not have.
            kept_note(7, away.clone()),
        ];

        let placed = by_question(notes, 4);
        let places: Vec<Vec<Sent>> = placed
            .iter()
            .map(|notes| {
                notes
                    .iter()
                    .filter_map(|kept| kept.note.answered_by.clone())
                    .map(|by| by.place)
                    .collect()
            })
            .collect();
        // The turns at 1 and 3 were saved before the app kept notes, or
        // their notes could not be read.
        assert_eq!(
            places,
            [
                vec![away.clone()],
                Vec::new(),
                vec![Sent::Here, away],
                Vec::new()
            ]
        );
    }

    #[test]
    fn only_the_latest_question_says_where_a_chat_was_sent_last() {
        let away = Sent::Host("api.example.com".to_owned());

        // Sent away, then answered here: what was said since has never
        // been sent away.
        let then_here = by_question([kept_note(0, away.clone()), kept_note(1, Sent::Here)], 2);
        assert_eq!(last_sent(&then_here), Some(&Sent::Here));

        let still_away = by_question([kept_note(0, Sent::Here), kept_note(1, away.clone())], 2);
        assert_eq!(last_sent(&still_away), Some(&away));

        // The latest question was tried again somewhere else.
        let moved = by_question([kept_note(0, away.clone()), kept_note(0, Sent::Here)], 1);
        assert_eq!(last_sent(&moved), Some(&Sent::Here));

        // The latest question has no note, so nothing says where it went.
        let unnoted = by_question([kept_note(0, away)], 2);
        assert_eq!(last_sent(&unnoted), None);
        // Nor does a note that names no known place.
        let unknown = by_question([kept_note(0, Sent::Unknown)], 1);
        assert_eq!(last_sent(&unknown), None);
        assert_eq!(last_sent(&[]), None);
    }

    #[test]
    fn a_summary_of_the_engine_is_not_a_question() {
        let said = [
            Message::system("Be brief."),
            Message::user("one"),
            Message::assistant("First."),
            summary_message("They asked for one."),
            Message::user("two"),
            Message::user("three"),
            Message::assistant("Third."),
        ];

        assert_eq!(questions(&said), 3);
        // Whatever role the store gives a summary back with.
        let as_system = Message::system(summary_message("In short.").text());
        let as_assistant = Message::assistant(summary_message("In short.").text());
        assert!(!is_question(&as_system));
        assert!(!is_question(&as_assistant));
        assert_eq!(questions(&[]), 0);
    }

    /// A stand-in for the sign-in's scrub: it takes this token out.
    const TOKEN: &str = "rt_made_up_refresh_token_0123456789";

    fn without_token(text: &str) -> Option<String> {
        text.contains(TOKEN)
            .then(|| text.replace(TOKEN, "[removed]"))
    }

    #[test]
    fn every_text_of_a_note_is_cleaned() {
        let mut note = whole();
        note.why = Some(format!("refused {TOKEN}"));
        note.shown = Some(format!("the token is {TOKEN}."));
        note.tools[0].arguments = json!({ TOKEN: [format!("Bearer {TOKEN}"), 7, null] });
        note.tools[0].result = Some(Returned {
            success: false,
            summary: format!("saw {TOKEN}"),
            output: Some(json!({ "headers": { "authorization": TOKEN } })),
            output_clipped: Some(Clipped {
                bytes: 99,
                head: TOKEN.to_owned(),
            }),
        });
        note.tools[1].arguments_clipped = Some(Clipped {
            bytes: 99,
            head: format!("{TOKEN} and more"),
        });

        let text = note
            .cleaned(&without_token)
            .text(0, NOTE_MAX)
            .expect("written");
        assert!(!text.contains(TOKEN), "{text}");
        assert_eq!(text.matches("[removed]").count(), 8);
    }

    #[test]
    fn a_token_across_the_place_where_a_text_is_cut_is_taken_out_first() {
        // The token lies across the end of what is kept of the output:
        // cut first, half of it would stay and nothing would know it.
        let before = "x".repeat(HEAD_MAX - 6);
        let output = format!("{before}{TOKEN}{}", "y".repeat(VALUE_MAX));
        let mut note = whole();
        note.tools[0].result = Some(Returned {
            success: true,
            summary: String::new(),
            output: Some(Value::String(output)),
            output_clipped: None,
        });
        let half = &TOKEN[..6];

        let kept = note.clone().cleaned(&without_token).clipped();
        let cut = kept.tools[0]
            .result
            .as_ref()
            .and_then(|result| result.output_clipped.as_ref())
            .expect("an output this long is kept as its start");
        assert!(!cut.head.contains(half), "{}", &cut.head[HEAD_MAX - 40..]);
        assert!(cut.head.ends_with("[remov"));

        // The other way round keeps half of the token, which is why the
        // order is what it is.
        let wrong = note.clipped().cleaned(&without_token);
        let cut = wrong.tools[0]
            .result
            .as_ref()
            .and_then(|result| result.output_clipped.as_ref())
            .expect("an output this long is kept as its start");
        assert!(cut.head.ends_with(half));
    }

    #[test]
    fn a_long_value_is_kept_as_its_start_with_how_long_it_was() {
        let long = "é".repeat(VALUE_MAX);
        let mut note = whole();
        note.tools[0].arguments = json!({ "content": long, "path": "notes.txt" });
        note.tools[0].result = Some(Returned {
            success: true,
            summary: "s".repeat(LINE_MAX + 50),
            output: Some(Value::String(long.clone())),
            output_clipped: None,
        });
        note.why = Some("w".repeat(LINE_MAX + 50));

        let kept = note.clipped();
        let first = &kept.tools[0];
        assert_eq!(first.arguments, Value::Null);
        let given = first.arguments_clipped.as_ref().expect("the start is kept");
        assert!(given.bytes > VALUE_MAX);
        assert!(given.head.len() <= HEAD_MAX);
        // Anything but a text starts as JSON over several lines.
        assert!(given.head.starts_with("{\n  \"content\": \"éé"));
        let result = first.result.as_ref().expect("the call returned");
        assert_eq!(result.output, None);
        let returned = result.output_clipped.as_ref().expect("the start is kept");
        // A text starts as itself, and is cut between two characters.
        assert_eq!(returned.bytes, long.len() + 2);
        assert_eq!(returned.head, "é".repeat(HEAD_MAX / 2));
        assert_eq!(result.summary.len(), LINE_MAX);
        assert_eq!(kept.why.map(|why| why.len()), Some(LINE_MAX));
        // What is short enough stays whole.
        assert_eq!(kept.tools[1].arguments, json!({ "path": "more.txt" }));
        assert_eq!(kept.tools[1].arguments_clipped, None);

        // And it is still a note.
        let text = whole().clipped().text(0, NOTE_MAX).expect("written");
        assert!(read(&text).is_some());
    }

    #[test]
    fn an_answer_too_long_to_keep_says_how_long_it_was() {
        let mut note = whole();
        note.shown = Some("a".repeat(SHOWN_MAX + 7));

        let kept = note.clipped();
        assert_eq!(kept.shown.map(|shown| shown.len()), Some(SHOWN_MAX));
        assert_eq!(kept.shown_clipped, Some(SHOWN_MAX + 7));
        assert_eq!(whole().clipped().shown_clipped, None);
    }

    #[test]
    fn a_note_with_many_long_calls_stays_within_what_is_kept() {
        // Each call's output is just short enough to be kept whole, and
        // together they are far more than a note holds.
        let nearly = "o".repeat(VALUE_MAX - 100);
        let mut note = whole();
        note.tools = (0..60)
            .map(|index| {
                tool(
                    &format!("call_{index}"),
                    json!({ "path": "p".repeat(VALUE_MAX - 100) }),
                    Some(Value::String(nearly.clone())),
                )
            })
            .collect();
        // One is larger than the others, kept as its start.
        note.tools[7].result = Some(Returned {
            success: true,
            summary: String::new(),
            output: Some(Value::String("L".repeat(VALUE_MAX * 4))),
            output_clipped: None,
        });

        let kept = note.clipped();
        let text = kept.text(0, NOTE_MAX).expect("the note fits");
        assert!(text.len() <= NOTE_MAX);
        // What the calls returned went first, and every call is still
        // there with how long its output was.
        assert_eq!(kept.tools.len(), 60);
        assert_eq!(kept.tools_dropped, None);
        let dropped = kept
            .tools
            .iter()
            .filter(|tool| {
                tool.result
                    .as_ref()
                    .and_then(|result| result.output_clipped.as_ref())
                    .is_some_and(|cut| cut.head.is_empty() && cut.bytes > 0)
            })
            .count();
        assert!(dropped > 0);
        assert!(read(&text).is_some());
    }

    #[test]
    fn a_note_with_more_calls_than_it_holds_counts_the_ones_it_leaves_out() {
        let mut note = whole();
        note.tools = (0..2_000)
            .map(|index| {
                let mut tool = tool(&format!("call_{index}"), Value::Null, None);
                tool.name = "n".repeat(LINE_MAX);
                tool
            })
            .collect();

        let kept = note.clipped();
        let dropped = kept.tools_dropped.expect("some calls had no room");
        assert_eq!(kept.tools.len() + dropped, 2_000);
        // The first calls are the ones that stay.
        assert_eq!(kept.tools[0].call, "call_0");
        let text = kept.text(0, NOTE_MAX).expect("the note fits");
        assert!(text.len() <= NOTE_MAX);
    }

    #[test]
    fn a_note_the_store_would_refuse_is_not_written() {
        // Not cut down first, so it is as long as it is.
        let mut note = whole();
        note.shown = Some("a".repeat(2_000));

        assert_eq!(note.text(0, 1_000), None);
        assert!(note.text(0, 4_000).is_some());
    }
}
