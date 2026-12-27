//! A turn as its note keeps it, and a saved chat as it is drawn again.
//!
//! The messages of a saved chat hold what was said. What the window
//! showed besides is in the note the app keeps with each turn
//! ([`acton_ai::session::note`]): the calls, how the turn ended, what it took
//! and where it was answered. [`of`] makes the note from the row a turn
//! left, and [`drawn`] puts the two together again when the chat is
//! opened.
//!
//! Both are pure. The note's format is not known here: this file knows
//! the rows, and the note's own module knows how it is written.

use std::sync::Arc;
use std::time::Duration;

use acton_ai::memory::{self, note::Noted};
use acton_ai::messages::{Message, MessageRole};
use acton_ai::policy::Refused;
use acton_ai::session::note::{self, AnsweredBy, Kept, Note};
use acton_ai::types::TurnId;
use serde_json::Value;

use super::state::{ChatState, Ending, EntryId, Receipt, Role, Row, Said};
use super::tools::{Consent, Progress, Shortened, ToolCall, sources};
use crate::library::Point;
use crate::mention::Attached;

/// What stands under the start of an answer when the rest of it was not
/// kept and no message holds it.
pub(super) const CUT_SHORT: &str = "\n\n[The rest of this answer was not saved with the chat.]";

/// The rows a message of a chat shows as. Most show as one, or not at all.
///
/// System and tool messages are the engine's own business, and so is a
/// summary the engine wrote of older messages: it is a note to the model,
/// worded as one, and nothing the person said. The note about a command
/// the person ran shows as that command.
pub(super) fn restored_rows(message: &Message) -> Vec<Row> {
    let said = |role, text: &str| (!text.trim().is_empty()).then(|| Row::complete(role, text));
    if message.role == MessageRole::Assistant {
        return said(Role::Assistant, &message.text()).into_iter().collect();
    }
    let Some(read) = memory::note::read(message) else {
        return Vec::new();
    };
    let question = note::is_question(message)
        .then(|| Row {
            attached: Attached::with(&message.content),
            ..Row::complete(Role::User, &read.words)
        })
        .filter(|row| !row.text.trim().is_empty() || row.attached.pictures > 0);
    read.notes
        .iter()
        .filter_map(|noted| match noted {
            Noted::Command(ran) => Some(Row::command(EntryId::new(), &ran.command, ran.into())),
            _ => None,
        })
        .chain(question)
        .collect()
}

/// The places a saved chat can go back to, one before each message that is
/// drawn as the person's, in the order they were sent.
///
/// `said` is everything the store holds of the chat and `notes` are the
/// notes of its turns. A message that was added while the model worked is
/// no place of its own: it stands in the middle of a turn, and is drawn in
/// the answer. Nor is a command of the person's, which goes with what
/// comes after it.
#[must_use]
pub fn places(said: &[Message], notes: &[Kept]) -> Vec<Point> {
    let began = note::began_a_turn(said, notes);
    let mut places = Vec::new();
    let mut questions = 0;
    for (keep, message) in said.iter().enumerate() {
        if !note::is_question(message) {
            continue;
        }
        let opens = began.get(questions).copied().unwrap_or(true);
        let drawn = restored_rows(message)
            .iter()
            .any(|row| row.role == Role::User);
        if opens && drawn {
            places.push(Point { keep, questions });
        }
        questions += 1;
    }
    places
}

/// Whether the last thing the model was given is a note that is not drawn:
/// it was told something after the last question or answer.
pub(super) fn ends_in_a_note(history: &[Message]) -> bool {
    history
        .last()
        .and_then(memory::note::read)
        .is_some_and(|read| {
            read.words.trim().is_empty() && matches!(read.notes.last(), Some(Noted::Other(_)))
        })
}

/// The answer the messages of one turn give when they are drawn again:
/// every piece the model wrote, a blank line between two. What the person
/// said between them is no part of it.
fn answer_text(answered: &[Message]) -> String {
    let written = answered
        .iter()
        .filter(|message| message.role == MessageRole::Assistant);
    ChatState::restored(written.flat_map(restored_rows))
        .rows()
        .iter()
        .filter(|row| row.role == Role::Assistant)
        .map(|row| &*row.text)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn kept_consent(consent: &Consent) -> note::Consent {
    match consent {
        Consent::NotAsked => note::Consent::NotAsked,
        Consent::Allowed => note::Consent::Allowed,
        Consent::AlwaysAllowed => note::Consent::AlwaysAllowed,
        Consent::Declined { .. } | Consent::DeclinedAlready => note::Consent::Declined,
        // A question that is still up when its turn is saved was never
        // answered.
        Consent::Asking { .. } | Consent::Unanswered => note::Consent::Unanswered,
    }
}

/// Why a call did not run, where a no of the person's is the reason.
fn kept_no(consent: &Consent) -> Option<Refused> {
    match consent {
        Consent::Declined { words } => Some(Refused::Declined {
            words: words.as_deref().map(str::to_owned),
        }),
        Consent::DeclinedAlready => Some(Refused::DeclinedAlready),
        _ => None,
    }
}

fn kept_call(tool: &ToolCall) -> note::Tool {
    let mut kept = note::Tool::new(
        &*tool.call,
        &*tool.name,
        (*tool.arguments).clone(),
        kept_consent(&tool.consent),
    );
    if let Some(why) = kept_no(&tool.consent) {
        kept = kept.refused(why);
    }
    kept.at = tool.at;
    kept.result = match &tool.progress {
        Progress::Finished {
            success,
            summary,
            output,
        } => {
            let mut returned = note::Returned::new(*success, &**summary);
            returned.output = output.as_deref().cloned();
            Some(returned)
        }
        Progress::Running | Progress::Unfinished => None,
    };
    kept
}

/// The note for the turn that left `row`.
///
/// `by` is what answered it and `answered` are the messages the turn
/// left after its question, as they are saved. The answer's text goes
/// into the note only when those messages would not give the same text
/// back: a turn that was stopped leaves none of it among them, and an
/// answer that called tools is there in pieces, while each call says
/// where in the text as it arrived it was made. A turn that did not run to
/// its end keeps it either way: the question can be tried again, and the
/// messages of both tries then read back as one answer.
///
/// What the person said meanwhile is among the messages. The note says
/// where in the text each of them went in.
///
/// Nothing is cleaned or cut here. Whoever saves the note does both, in
/// that order.
#[must_use]
pub fn of(row: &Row, by: Option<AnsweredBy>, answered: &[Message]) -> Note {
    let (ending, why) = match &row.ending {
        Ending::Complete => (note::Ending::Complete, None),
        Ending::Stopped => (note::Ending::Stopped, None),
        Ending::Failed(why) => (note::Ending::Failed, Some(why.to_string())),
        Ending::Unanswered => (note::Ending::Unanswered, None),
    };
    let reads_back = row.ending == Ending::Complete && *row.text == *answer_text(answered);
    let shown = (!row.text.is_empty() && !reads_back).then(|| row.text.to_string());
    let mut kept = Note::ended(ending);
    kept.why = why;
    kept.shown = shown;
    kept.answered_by = by;
    kept.receipt = row.receipt.as_ref().map(kept_receipt);
    kept.tools = row.tools.iter().map(kept_call).collect();
    kept.added_at = row.said.iter().map(|said| said.at).collect();
    kept.sources = (*row.sources).clone();
    kept
}

fn kept_receipt(receipt: &Receipt) -> note::Receipt {
    let mut kept = note::Receipt::default();
    kept.elapsed_ms = u64::try_from(receipt.elapsed.as_millis()).unwrap_or(u64::MAX);
    kept.input_tokens = receipt.input_tokens;
    kept.cached_tokens = receipt.cached_tokens;
    kept.output_tokens = receipt.output_tokens;
    kept.cap = receipt.cap;
    kept.bill = receipt.bill;
    kept
}

/// A place in `text` that is no further than `at` and lies between two
/// characters.
pub(super) fn within(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Who let a call run, or did not. A chat from before the words of a no
/// were kept has only that there was one.
fn restored_consent(tool: &note::Tool) -> Consent {
    match (&tool.consent, &tool.refused) {
        (note::Consent::NotAsked, _) => Consent::NotAsked,
        (note::Consent::Allowed, _) => Consent::Allowed,
        (note::Consent::AlwaysAllowed, _) => Consent::AlwaysAllowed,
        (note::Consent::Declined, Some(Refused::DeclinedAlready)) => Consent::DeclinedAlready,
        (note::Consent::Declined, Some(Refused::Declined { words })) => Consent::Declined {
            words: words.as_deref().map(Arc::from),
        },
        (note::Consent::Declined, _) => Consent::Declined { words: None },
        // And whatever word a later version has for it.
        _ => Consent::Unanswered,
    }
}

pub(super) fn restored_call(tool: &note::Tool, text: &str) -> ToolCall {
    let (arguments, given) = match &tool.arguments_clipped {
        Some(cut) => (Value::String(cut.head.clone()), Some(cut.bytes)),
        None => (tool.arguments.clone(), None),
    };
    let (progress, returned) = match &tool.result {
        None => (Progress::Unfinished, None),
        Some(result) => {
            let (output, bytes) = match &result.output_clipped {
                Some(cut) => (Some(Value::String(cut.head.clone())), Some(cut.bytes)),
                None => (result.output.clone(), None),
            };
            let progress = Progress::Finished {
                success: result.success,
                summary: Arc::from(result.summary.as_str()),
                output: output.map(Arc::new),
            };
            (progress, bytes)
        }
    };
    ToolCall {
        call: Arc::from(tool.call.as_str()),
        name: Arc::from(tool.name.as_str()),
        arguments: Arc::new(arguments),
        at: within(text, tool.at),
        consent: restored_consent(tool),
        progress,
        shortened: Shortened {
            arguments: given,
            output: returned,
        },
        fact: None,
    }
}

/// What a turn took, as the window shows it. `model` answered it.
pub(super) fn receipt(took: note::Receipt, turn: Option<&TurnId>, model: &str) -> Receipt {
    Receipt {
        elapsed: Duration::from_millis(took.elapsed_ms),
        input_tokens: took.input_tokens,
        cached_tokens: took.cached_tokens,
        output_tokens: took.output_tokens,
        turn: Arc::from(turn.map(ToString::to_string).unwrap_or_default()),
        model: Arc::from(model),
        cap: took.cap,
        bill: took.bill,
    }
}

/// An answer's row with what its turn's note holds.
fn noted(mut row: Row, kept: &Kept) -> Row {
    let note = &kept.note;
    match (&note.shown, note.shown_clipped) {
        (Some(shown), None) => row.text = Arc::from(shown.as_str()),
        // Only its start was kept. What the messages hold is whole, so
        // that is shown where there is any.
        (Some(shown), Some(_)) if row.text.is_empty() => {
            row.text = Arc::from(format!("{shown}{CUT_SHORT}"));
        }
        _ => {}
    }
    row.tools = note
        .tools
        .iter()
        .map(|tool| restored_call(tool, &row.text))
        .collect();
    // A turn that was saved before the app listed pages has no list. Its
    // calls give one, as long as all of them are there.
    row.sources = if note.sources.is_empty() && note.tools_dropped.is_none() {
        Arc::new(sources(&row.tools))
    } else {
        Arc::new(note.sources.clone())
    };
    row.ending = match note.ending {
        note::Ending::Complete => Ending::Complete,
        note::Ending::Stopped => Ending::Stopped,
        note::Ending::Failed => Ending::Failed(Arc::from(note.why.as_deref().unwrap_or_default())),
        // The note does not say, so the messages do: an answer that is
        // there ran to its end, and one that is not was never on record.
        _ => row.ending,
    };
    let model = note.answered_by.as_ref().map_or("", |by| &by.model);
    row.receipt = note
        .receipt
        .map(|took| receipt(took, Some(&kept.turn_id), model));
    row.turn = Some(kept.turn_id.clone());
    row
}

/// What the person said while the model worked on a question, as the
/// messages of a saved chat have it.
struct Meanwhile {
    /// Which question it was, counted over all of them.
    question: usize,
    /// The call whose result it came after, by the engine's name for it,
    /// and how many calls of that name the question had by then. A model
    /// server may use a name again in a later round.
    after: Option<(String, usize)>,
    text: Arc<str>,
    attached: Attached,
}

/// The messages of a chat that hold what the person said while the model
/// worked, in order.
///
/// `began` says of each question whether it began a turn, as
/// [`note::began_a_turn`] tells it.
fn meanwhile(said: &[Message], began: &[bool]) -> Vec<Meanwhile> {
    let mut found = Vec::new();
    let mut began = began.iter().enumerate();
    // The latest question that began a turn, and the calls made since.
    let mut asked = 0;
    let mut calls: Vec<&str> = Vec::new();
    for message in said {
        if message.role == MessageRole::Assistant {
            calls.extend(message.tool_calls.iter().flatten().map(|call| &*call.id));
        } else if note::is_question(message) {
            match began.next() {
                Some((_, false)) => found.push(Meanwhile {
                    question: asked,
                    after: calls.last().map(|last| {
                        let same = calls.iter().filter(|call| *call == last).count();
                        ((*last).to_owned(), same)
                    }),
                    text: said_in(message),
                    attached: Attached::with(&message.content),
                }),
                Some((number, true)) => {
                    asked = number;
                    calls.clear();
                }
                None => {}
            }
        }
    }
    found
}

/// What the person wrote in a message, without the notes that go with it.
fn said_in(message: &Message) -> Arc<str> {
    memory::note::read(message).map_or_else(|| Arc::from(""), |read| Arc::from(&*read.words))
}

/// Puts what the person said while the model worked at its place in the
/// tries at their question.
///
/// `notes` are the tries' notes, which say where in the text each of these
/// messages went in. In a note from before that was kept, one stands behind
/// the call whose result it came after, and where no try is known to have
/// made that call, at the end of the last one.
fn put_in<'a>(tries: &mut [Row], notes: &[Kept], said: impl Iterator<Item = &'a Meanwhile>) {
    let Some(last) = tries.len().checked_sub(1) else {
        return;
    };
    let mut told = notes
        .iter()
        .enumerate()
        .flat_map(|(row, kept)| kept.note.added_at.iter().map(move |at| (row, *at)));
    for message in said {
        let called = message.after.as_ref().and_then(|(call, nth)| {
            tries
                .iter()
                .enumerate()
                .flat_map(|(row, answer)| (0..answer.tools.len()).map(move |tool| (row, tool)))
                .filter(|(row, tool)| *tries[*row].tools[*tool].call == **call)
                .nth(nth.saturating_sub(1))
        });
        let (row, at, after) = match (told.next(), called) {
            (Some((row, at)), called) => {
                let answer = &tries[row];
                let at = within(&answer.text, at);
                // Calls can follow each other with no text between, so the
                // place in the text alone does not say which came first.
                let after = called.filter(|(made_in, _)| *made_in == row).map_or_else(
                    || answer.tools.iter().filter(|tool| tool.at <= at).count(),
                    |(_, tool)| tool + 1,
                );
                (row, at, after)
            }
            (None, Some((row, tool))) => (row, tries[row].tools[tool].at, tool + 1),
            (None, None) => (last, tries[last].text.len(), tries[last].tools.len()),
        };
        let put = Said {
            text: Arc::clone(&message.text),
            at,
            after,
            attached: message.attached.clone(),
        };
        tries[row].said = tries[row].said.iter().cloned().chain([put]).collect();
    }
}

/// The rows a saved chat is drawn as when it is opened again.
///
/// `said` is everything the store holds of the chat and `notes` are the
/// notes it holds, in any order. Every question gets an answer row. A
/// turn with a note is drawn as the window showed it: its calls, how it
/// ended and what it took. A turn with none, such as one saved before the
/// app kept notes, is drawn from its messages: what was said, and a row
/// that says so where no answer is on record.
///
/// A question that was tried more than once has a note for each try, in
/// the order they were made, and gets a row for each. What its messages
/// hold is the last try's: what an earlier one showed is in its note.
///
/// What the person said while the model worked stands inside the answer, at
/// the place where it went in, and gets no answer row of its own.
#[must_use]
pub fn drawn(said: &[Message], notes: &[Kept]) -> Arc<[Row]> {
    // Which question each question row is. A note names its question by
    // that number, counted over all of them, shown or not.
    let placed = note::by_question(notes.iter().cloned(), note::questions(said));
    let began = note::began_a_turn(said, notes);
    let meanwhile = meanwhile(said, &began);
    let mut numbers = Vec::new();
    let mut rows = Vec::new();
    let mut questions = 0;
    for message in said {
        let asked = note::is_question(message);
        if asked && began.get(questions) == Some(&false) {
            questions += 1;
            continue;
        }
        for row in restored_rows(message) {
            if row.role == Role::User {
                numbers.push(questions);
            }
            rows.push(row);
        }
        questions += usize::from(asked);
    }
    let mut numbers = numbers.into_iter();
    // The question whose answer comes next.
    let mut due = None;
    ChatState::restored(rows)
        .rows()
        .iter()
        .flat_map(|row| match row.role {
            Role::User => {
                due = numbers.next();
                vec![row.clone()]
            }
            Role::Assistant => {
                let question = due.take();
                let notes = question
                    .and_then(|number| placed.get(number))
                    .map_or(&[][..], Vec::as_slice);
                let Some((last, earlier)) = notes.split_last() else {
                    return vec![row.clone()];
                };
                let mut tries: Vec<Row> = earlier
                    .iter()
                    .map(|kept| noted(Row::unanswered(), kept))
                    .chain([noted(row.clone(), last)])
                    .collect();
                let said = meanwhile
                    .iter()
                    .filter(|message| Some(message.question) == question);
                put_in(&mut tries, notes, said);
                tries
            }
            Role::Command => vec![row.clone()],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use acton_ai::clock::EventTime;
    use acton_ai::memory::{COMPACTION_NOTICE, summary_message};
    use acton_ai::session::note::{Bill, Cost, Dollars, Sent, TokenCap, TurnSources, VALUE_MAX};
    use acton_ai::session::row::{self, What};
    use acton_ai::session::view::View;
    use acton_ai::shell::NOTE_OPENING;
    use acton_ai::types::TurnId;
    use serde_json::json;

    use super::super::drawing::{Drawing, Known};
    use super::*;

    /// The rows of a saved chat, which are the same when they are made from
    /// the rows the engine's own chat session opens it with.
    ///
    /// What the model was told of the project's memory is left out: only
    /// the engine's rows have it.
    fn drawn(said: &[Message], notes: &[Kept]) -> Arc<[Row]> {
        let rows = super::drawn(said, notes);
        let mut view = View::default();
        view.rows = row::rows(said, notes);
        let known = Known::default();
        let now = EventTime::parse_rfc3339("2026-01-01T10:00:00Z").expect("a time");
        let session = Drawing::default().draw(&view, &known, now);
        let session: Vec<Row> = session
            .settled
            .iter()
            .zip(&*rows)
            .map(|(row, own)| Row {
                id: own.id.clone(),
                memory: own.memory.clone(),
                ..row.clone()
            })
            .collect();
        assert_eq!(session, *rows);
        assert_eq!(
            row::rows(said, notes)
                .iter()
                .filter(|row| { !matches!(row.what, What::Noted(_) | What::MemoryChanged(_)) })
                .count(),
            rows.len()
        );
        rows
    }

    const ENGINE_TURN: &str = "turn_01h455vb4pex5vsknk084sn02q";

    fn by(model: &str, place: Sent) -> Option<AnsweredBy> {
        Some(AnsweredBy::new("local", model, place))
    }

    /// A note as the store gives it back: written, and read again.
    fn kept(question: usize, note: &Note) -> Kept {
        let turn = TurnId::parse(ENGINE_TURN).expect("the name of a turn");
        let stored = note.for_turn(turn, question).expect("the note is written");
        note::read(&stored).expect("the note is read")
    }

    fn call(name: &str, at: usize, consent: Consent, progress: Progress) -> ToolCall {
        ToolCall {
            call: Arc::from(format!("call_{name}")),
            name: Arc::from(name),
            arguments: Arc::new(json!({ "path": "notes.txt" })),
            at,
            consent,
            progress,
            shortened: Shortened::default(),
            fact: None,
        }
    }

    fn returned(output: Value) -> Progress {
        Progress::Finished {
            success: true,
            summary: Arc::from("read 14 lines"),
            output: Some(Arc::new(output)),
        }
    }

    /// What a row shows, without the name it happens to have.
    fn shown(row: &Row) -> (Role, &str, &[ToolCall], &Ending, Option<&Receipt>) {
        (
            row.role,
            &row.text,
            &row.tools,
            &row.ending,
            row.receipt.as_ref(),
        )
    }

    /// A turn that searched, then read a page that is too long to be kept.
    fn researched() -> Row {
        let found = json!({ "results": [
            { "title": "Notes", "url": "https://a.example/notes", "snippet": "s" },
            { "title": "Forum", "url": "https://b.example/t/1", "snippet": "s" },
        ] });
        let page = json!({ "success": true, "read": "whole", "text": "x".repeat(VALUE_MAX) });
        let tools: Arc<[ToolCall]> = [
            call("web_search", 0, Consent::NotAsked, returned(found)),
            ToolCall {
                arguments: Arc::new(json!({ "url": "https://a.example/notes" })),
                ..call("web_fetch", 0, Consent::Allowed, returned(page))
            },
        ]
        .into();
        Row {
            sources: Arc::new(sources(&tools)),
            tools,
            ..Row::complete(Role::Assistant, "Nothing is new.")
        }
    }

    #[test]
    fn a_command_is_drawn_where_it_was_run_and_takes_no_answers_place() {
        let noted = |body: &str| {
            let name = "note_01h455vb4pex5vsknk084sn02q";
            format!("[note {name}] The app wrote this.\n{body}\n[end of note {name}]")
        };
        let about = |command: &str, printed: &str, ended: &str| {
            noted(&format!("{NOTE_OPENING}\n$ {command}\n{printed}\n{ended}"))
        };
        let said = [
            Message::user(about("ls", "notes.txt", "[exit code 0]")),
            Message::user("one"),
            Message::assistant("first"),
            Message::user(noted("The memory of this project changed.")),
            Message::user(about("false", "(no output)", "[exit code 1]")),
        ];
        let rows = drawn(&said, &[]);
        let shown: Vec<_> = rows.iter().map(|row| (row.role, &*row.text)).collect();
        assert_eq!(
            shown,
            [
                (Role::Command, "ls"),
                (Role::User, "one"),
                (Role::Assistant, "first"),
                (Role::Command, "false"),
            ]
        );
        let ran = rows[0].ran.as_ref().expect("what came of it");
        assert_eq!(ran.output.text(), "notes.txt");
        assert_eq!(note::questions(&said), 1);
    }

    #[test]
    fn a_long_page_a_turn_read_is_still_listed_when_the_chat_is_opened_again() {
        let row = researched();
        assert_eq!(row.sources.pages.len(), 1);
        assert_eq!(row.sources.excerpts, 1);
        let said = [
            Message::user("news?"),
            Message::assistant("Nothing is new."),
        ];
        let note = of(&row, by("model-a", Sent::Here), &said[1..]).clipped();

        let again = drawn(&said, &[kept(0, &note)]);

        assert!(again[1].tools[1].shortened.output.is_some());
        assert_eq!(again[1].sources, row.sources);
    }

    /// A turn that called a tool, took in what the person said, and then
    /// answered: its messages, and the row the window showed.
    fn took_in() -> ([Message; 5], Row) {
        let asked = acton_ai::messages::ToolCall {
            id: "call_read_file".to_owned(),
            name: "read_file".to_owned(),
            arguments: json!({ "path": "notes.txt" }),
        };
        let said = [
            Message::user("read it"),
            Message::assistant_with_tools("I will look.", vec![asked]),
            Message::tool("call_read_file", "hello"),
            Message::user("all of it"),
            Message::assistant("It says hello."),
        ];
        let row = Row {
            text: Arc::from("I will look.It says hello."),
            tools: [call(
                "read_file",
                12,
                Consent::NotAsked,
                returned(json!("hello")),
            )]
            .into(),
            said: [Said {
                text: Arc::from("all of it"),
                at: 12,
                after: 1,
                attached: Attached::default(),
            }]
            .into(),
            ..Row::complete(Role::Assistant, "")
        };
        (said, row)
    }

    #[test]
    fn what_was_said_meanwhile_is_drawn_inside_the_answer() {
        let (said, row) = took_in();
        let sent = Sent::Here;
        let note = of(&row, by("model-a", sent.clone()), &said[1..]).clipped();
        let notes = [kept(0, &note)];

        let again = drawn(&said, &notes);
        assert_eq!(again.len(), 2);
        assert_eq!(again[1].text, row.text);
        let places: Vec<_> = again[1]
            .said
            .iter()
            .map(|said| (&*said.text, said.at, said.after))
            .collect();
        assert_eq!(places, [("all of it", 12, 1)]);
        // The latest question is the one that was asked by itself.
        assert_eq!(note::latest(&said, &notes), Some(sent));

        // A question after it that has no note was sent who knows where.
        let mut more = said.to_vec();
        more.extend([Message::user("thanks"), Message::assistant("Sure.")]);
        assert_eq!(note::latest(&more, &notes), None);
        assert_eq!(drawn(&more, &notes).len(), 4);
    }

    #[test]
    fn a_note_says_where_a_message_went_in_and_an_older_one_leaves_it_to_the_call() {
        let (said, mut row) = took_in();
        // Behind the first word that came after the call.
        row.said = [Said {
            at: 14,
            ..row.said[0].clone()
        }]
        .into();
        let mut note = of(&row, by("model-a", Sent::Here), &said[1..]);
        assert_eq!(note.added_at, [14]);
        let at = |note: &Note| {
            let rows = drawn(&said, &[kept(0, note)]);
            (rows[1].said[0].at, rows[1].said[0].after)
        };
        assert_eq!(at(&note), (14, 1));

        note.added_at.clear();
        assert_eq!(at(&note), (12, 1));
    }

    #[test]
    fn a_message_between_two_calls_with_no_text_between_them_stays_between_them() {
        let asked = |id: &str| acton_ai::messages::ToolCall {
            id: format!("call_{id}"),
            name: id.to_owned(),
            arguments: json!({ "path": "notes.txt" }),
        };
        let said = [
            Message::user("read both"),
            Message::assistant_with_tools("", vec![asked("one")]),
            Message::tool("call_one", "1"),
            Message::user("shortly"),
            Message::assistant_with_tools("", vec![asked("two")]),
            Message::tool("call_two", "2"),
            Message::assistant("Done."),
        ];
        let one = |id| call(id, 0, Consent::NotAsked, returned(json!(id)));
        let row = Row {
            tools: [one("one"), one("two")].into(),
            said: [Said {
                text: Arc::from("shortly"),
                at: 0,
                after: 1,
                attached: Attached::default(),
            }]
            .into(),
            ..Row::complete(Role::Assistant, "Done.")
        };
        let note = of(&row, by("model-a", Sent::Here), &said[1..]);
        // The messages give the text back, so it is not kept twice.
        assert_eq!(note.shown, None);

        // The engine's rows do not say which call came first, so this is
        // not what the chat session's view gives.
        let rows = super::drawn(&said, &[kept(0, &note)]);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[1].said[0].at, rows[1].said[0].after), (0, 1));
    }

    #[test]
    fn a_chat_goes_back_to_before_a_message_that_began_a_turn() {
        // The second question was added while the model worked.
        let (said, row) = took_in();
        let note = of(&row, None, &said[1..]);
        let more = [
            said.as_slice(),
            &[
                Message::system("The engine's own business."),
                Message::user("And now?"),
                Message::assistant("Done."),
            ],
        ]
        .concat();

        let places = places(&more, &[kept(0, &note)]);
        assert_eq!(
            places,
            [
                Point {
                    keep: 0,
                    questions: 0
                },
                Point {
                    keep: said.len() + 1,
                    questions: 2
                }
            ]
        );
        // There is one for each message of the person's that has a row.
        let rows = drawn(&more, &[kept(0, &note)]);
        let own = rows.iter().filter(|row| row.role == Role::User);
        assert_eq!(own.count(), places.len());
    }

    #[test]
    fn a_summary_or_a_command_is_no_place_to_go_back_to() {
        let said = [
            Message::user("one"),
            Message::assistant("1"),
            summary_message("They counted."),
            Message::user("two"),
        ];
        let places = places(&said, &[]);
        assert_eq!(
            places.iter().map(|place| place.keep).collect::<Vec<_>>(),
            [0, 3]
        );
    }

    #[test]
    fn what_was_said_during_the_first_try_stays_there_when_there_is_another() {
        let (said, row) = took_in();
        let first = Row {
            text: Arc::from("I will look."),
            ending: Ending::Stopped,
            ..row
        };
        let second = Row::complete(Role::Assistant, "It says hello.");
        let notes = [
            kept(0, &of(&first, by("model-a", Sent::Here), &said[1..4])),
            kept(0, &of(&second, by("model-a", Sent::Here), &[])),
        ];

        let rows = drawn(&said, &notes);
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[1].said.len(), rows[2].said.len()), (1, 0));
    }

    #[test]
    fn the_words_of_a_no_come_back_with_the_chat() {
        let refused = |id, consent| call(id, 0, consent, Progress::Unfinished);
        let no = |words: Option<&str>| Consent::Declined {
            words: words.map(Arc::from),
        };
        let said_no = [
            no(Some("use spaces, not tabs")),
            no(None),
            Consent::DeclinedAlready,
        ];
        let row = Row {
            tools: ["one", "two", "three"]
                .into_iter()
                .zip(said_no.clone())
                .map(|(id, consent)| refused(id, consent))
                .collect(),
            ..Row::complete(Role::Assistant, "I did not.")
        };
        let mut note = of(&row, by("model-a", Sent::Here), &[]);
        let again = |note: &Note| -> Vec<Consent> {
            let rows = drawn(&[Message::user("write it")], &[kept(0, note)]);
            rows[1]
                .tools
                .iter()
                .map(|tool| tool.consent.clone())
                .collect()
        };
        assert_eq!(again(&note), said_no);

        // A chat from before they were kept has only that there was a no.
        for tool in &mut note.tools {
            tool.refused = None;
        }
        assert_eq!(again(&note), [no(None), no(None), no(None)]);
    }

    #[test]
    fn with_no_note_what_was_said_meanwhile_is_drawn_as_a_question() {
        let (said, _) = took_in();
        let rows = drawn(&said, &[]);
        let questions = rows.iter().filter(|row| row.role == Role::User);
        let texts: Vec<_> = questions.map(|row| &*row.text).collect();
        assert_eq!(texts, ["read it", "all of it"]);
        assert_eq!(note::latest(&said, &[]), None);
    }

    #[test]
    fn a_question_that_was_tried_twice_is_drawn_with_both_tries() {
        let first = Row {
            text: Arc::from("I will look."),
            ending: Ending::Stopped,
            tools: [call(
                "read_file",
                12,
                Consent::Allowed,
                returned(json!("hi")),
            )]
            .into(),
            ..Row::unanswered()
        };
        let second = Row::complete(Role::Assistant, "It says hi.");
        let round = [
            Message::assistant_with_tools(
                "I will look.",
                vec![acton_ai::messages::ToolCall {
                    id: "call_read_file".to_owned(),
                    name: "read_file".to_owned(),
                    arguments: json!({ "path": "notes.txt" }),
                }],
            ),
            Message::tool("call_read_file", "hi"),
        ];
        let notes = [
            kept(0, &of(&first, by("model-a", Sent::Here), &round)),
            // Another try keeps its text, whatever its messages say.
            kept(0, &of(&second, by("model-b", Sent::Here), &[])),
        ];
        let said: Vec<Message> = [Message::user("read it")]
            .into_iter()
            .chain(round)
            .chain([Message::assistant("It says hi."), Message::user("thanks")])
            .collect();

        let rows = drawn(&said, &notes);

        assert_eq!(rows.len(), 5);
        assert_eq!(shown(&rows[1]), shown(&first));
        assert_eq!(shown(&rows[2]), shown(&second));
        assert_eq!(&*rows[3].text, "thanks");
        assert_eq!(rows[4].ending, Ending::Unanswered);
    }

    #[test]
    fn a_turn_saved_before_pages_were_listed_lists_them_only_when_all_is_there() {
        let said = [
            Message::user("news?"),
            Message::assistant("Nothing is new."),
        ];
        let mut note = of(&researched(), by("model-a", Sent::Here), &said[1..]).clipped();
        note.sources = TurnSources::default();

        // How far the long page was read went with the rest of it.
        let again = drawn(&said, &[kept(0, &note)]);
        assert!(again[1].sources.is_empty());

        // With every call whole, the calls say it.
        note.tools.truncate(1);
        let again = drawn(&said, &[kept(0, &note)]);
        assert_eq!(again[1].sources.excerpts, 2);

        // Unless some of the calls had no room.
        note.tools_dropped = Some(1);
        let again = drawn(&said, &[kept(0, &note)]);
        assert!(again[1].sources.is_empty());
    }

    #[test]
    fn a_saved_chat_is_drawn_as_what_was_said_in_it() {
        let said = [
            Message::system("Be brief."),
            Message::user("one"),
            Message::assistant("First."),
            // What the engine wrote for the model when the chat grew long.
            summary_message("They asked for one."),
            Message::user("two"),
            // Stopped before an answer came.
            Message::user("three"),
            Message::assistant("Third."),
        ];

        let rows = drawn(&said, &[]);
        let texts: Vec<(Role, &str)> = rows.iter().map(|row| (row.role, &*row.text)).collect();
        assert_eq!(
            texts,
            [
                (Role::User, "one"),
                (Role::Assistant, "First."),
                (Role::User, "two"),
                (Role::Assistant, ""),
                (Role::User, "three"),
                (Role::Assistant, "Third."),
            ]
        );
        assert_eq!(rows[3].ending, Ending::Unanswered);
        // What a turn took is not in the messages.
        assert!(rows.iter().all(|row| row.receipt.is_none()));
    }

    #[test]
    fn a_question_that_only_quotes_the_engines_notice_is_still_shown() {
        let quoted = format!("what does \"{COMPACTION_NOTICE}\" mean?");
        let rows = drawn(&[Message::user(&quoted)], &[]);
        assert_eq!(&*rows[0].text, quoted);
    }

    #[test]
    fn a_turn_with_calls_is_drawn_again_as_the_window_showed_it() {
        // The text as it arrived: two rounds, with the calls between.
        let streamed = "Let me look.The file has fourteen lines.";
        let row = Row {
            tools: [
                call(
                    "read_file",
                    12,
                    Consent::NotAsked,
                    returned(json!({ "text": "fourteen lines" })),
                ),
                call(
                    "write_file",
                    12,
                    Consent::Declined { words: None },
                    Progress::Unfinished,
                ),
                call(
                    "bash",
                    12,
                    Consent::AlwaysAllowed,
                    Progress::Finished {
                        success: false,
                        summary: Arc::from("exit code 2"),
                        output: None,
                    },
                ),
            ]
            .into(),
            receipt: Some(Receipt {
                elapsed: Duration::from_millis(4_210),
                input_tokens: 1_200,
                cached_tokens: 800,
                output_tokens: 310,
                turn: Arc::from(ENGINE_TURN),
                model: Arc::from("gemma3:27b"),
                // Where the provider's tokens stood is part of what the
                // window showed, and comes back with the rest.
                cap: Some(TokenCap::exact(412_300, 2_000_000)),
                // So is what the answer cost, and where the spend cap
                // stood.
                bill: Bill::of(
                    Cost::Micros(42_100),
                    Some(Dollars::exact(420_000, Some(5_000_000))),
                ),
            }),
            ..Row::complete(Role::Assistant, streamed)
        };
        // The engine keeps the answer in the pieces the rounds gave.
        let answered = [
            Message::assistant("Let me look."),
            Message::assistant("The file has fourteen lines."),
        ];

        let note = of(&row, by("gemma3:27b", Sent::Here), &answered);
        // The messages would give the pieces a blank line apart, where
        // the calls say they were made twelve bytes into the text.
        assert_eq!(note.shown.as_deref(), Some(streamed));

        let mut said = vec![Message::user("how long is notes.txt?")];
        said.extend(answered);
        let rows = drawn(&said, &[kept(0, &note)]);
        assert_eq!(rows.len(), 2);
        assert_eq!(shown(&rows[1]), shown(&row));
    }

    #[test]
    fn an_answer_the_messages_give_back_is_not_kept_twice() {
        let row = Row::complete(Role::Assistant, "Third.");
        let note = of(&row, None, &[Message::assistant("Third.")]);

        assert_eq!(note.shown, None);
        assert_eq!(note.ending, note::Ending::Complete);
        assert!(note.tools.is_empty());
    }

    #[test]
    fn a_turn_that_was_stopped_keeps_what_had_arrived_and_says_it_was_stopped() {
        let row = Row {
            ending: Ending::Stopped,
            tools: [call(
                "bash",
                9,
                Consent::Asking {
                    approval: crate::chat::ApprovalId::new(),
                    waited: Duration::from_secs(2),
                    open: true,
                    each_time: false,
                },
                Progress::Running,
            )]
            .into(),
            ..Row::complete(Role::Assistant, "I will run")
        };
        // A turn that was stopped leaves its question alone.
        let note = of(
            &row,
            by("far-model", Sent::Host("api.example.com".to_owned())),
            &[],
        );
        assert_eq!(note.shown.as_deref(), Some("I will run"));
        assert_eq!(note.tools[0].consent, note::Consent::Unanswered);
        assert_eq!(note.tools[0].result, None);
        assert_eq!(note.receipt, None);

        let rows = drawn(&[Message::user("run it")], &[kept(0, &note)]);
        assert_eq!(&*rows[1].text, "I will run");
        assert_eq!(rows[1].ending, Ending::Stopped);
        assert_eq!(rows[1].tools[0].consent, Consent::Unanswered);
        assert_eq!(rows[1].tools[0].progress, Progress::Unfinished);
        assert_eq!(rows[1].tools[0].at, 9);
    }

    #[test]
    fn a_turn_that_failed_says_why_again() {
        let row = Row {
            ending: Ending::Failed(Arc::from("the model refused the request")),
            ..Row::complete(Role::Assistant, "")
        };
        let note = of(&row, None, &[]);
        assert_eq!(note.shown, None);

        let rows = drawn(&[Message::user("hello")], &[kept(0, &note)]);
        assert_eq!(
            rows[1].ending,
            Ending::Failed(Arc::from("the model refused the request"))
        );
        assert_eq!(&*rows[1].text, "");
    }

    #[test]
    fn each_note_is_drawn_with_the_question_it_names_and_no_other() {
        let said = [
            Message::user("one"),
            Message::assistant("First."),
            // Saved before the app kept notes, or its note was lost.
            Message::user("two"),
            Message::assistant("Second."),
            summary_message("They asked for one and two."),
            Message::user("three"),
            Message::assistant("Third."),
        ];
        let receipt = |tokens| Row {
            receipt: Some(Receipt {
                elapsed: Duration::from_secs(1),
                input_tokens: tokens,
                cached_tokens: 0,
                output_tokens: 1,
                turn: Arc::from(ENGINE_TURN),
                model: Arc::from("gemma3:27b"),
                cap: None,
                bill: Bill::default(),
            }),
            ..Row::complete(Role::Assistant, "")
        };
        let first = of(&receipt(100), by("gemma3:27b", Sent::Here), &[]);
        let third = of(&receipt(300), by("gemma3:27b", Sent::Here), &[]);
        // In the order the store happens to give them, with one for a
        // question the chat does not have.
        let notes = [kept(2, &third), kept(9, &third), kept(0, &first)];

        let rows = drawn(&said, &notes);
        let sent: Vec<Option<u64>> = rows
            .iter()
            .filter(|row| row.role == Role::Assistant)
            .map(|row| row.receipt.as_ref().map(|receipt| receipt.input_tokens))
            .collect();
        // The summary between them is no question, so the third question
        // is still the third.
        assert_eq!(sent, [Some(100), None, Some(300)]);
        assert_eq!(&*rows[3].text, "Second.");
        assert_eq!(rows[3].ending, Ending::Complete);
    }

    #[test]
    fn what_was_too_long_to_keep_comes_back_as_its_start_and_says_how_long_it_was() {
        let long = "o".repeat(VALUE_MAX * 2);
        let row = Row {
            tools: [call(
                "read_file",
                0,
                Consent::NotAsked,
                returned(Value::String(long.clone())),
            )]
            .into(),
            ..Row::complete(Role::Assistant, "Done.")
        };
        let note = of(&row, None, &[Message::assistant("Done.")]).clipped();

        let rows = drawn(&[Message::user("read it")], &[kept(0, &note)]);
        let again = &rows[1].tools[0];
        assert_eq!(again.shortened.output, Some(long.len() + 2));
        assert_eq!(again.shortened.arguments, None);
        let Progress::Finished {
            output: Some(output),
            ..
        } = &again.progress
        else {
            panic!("the call returned: {:?}", again.progress);
        };
        let start = output.as_str().expect("the start is text");
        assert!(long.starts_with(start) && start.len() < long.len());
        // The arguments were short, and are whole.
        assert_eq!(*again.arguments, json!({ "path": "notes.txt" }));
    }

    #[test]
    fn a_call_is_never_placed_past_the_text_or_inside_a_character() {
        let mut note = of(&Row::complete(Role::Assistant, "né"), None, &[]);
        note.tools = vec![
            note::Tool::new("a", "bash", Value::Null, note::Consent::NotAsked),
            note::Tool::new("b", "bash", Value::Null, note::Consent::NotAsked),
        ];
        note.tools[0].at = 2;
        note.tools[1].at = 4_000;

        let rows = drawn(&[Message::user("hello")], &[kept(0, &note)]);
        let at: Vec<usize> = rows[1].tools.iter().map(|tool| tool.at).collect();
        assert_eq!(at, [1, 3]);
    }

    #[test]
    fn a_note_that_does_not_say_how_its_turn_ended_leaves_that_to_the_messages() {
        let unsaid = Note::ended(note::Ending::Unanswered);
        let said = [
            Message::user("one"),
            Message::assistant("First."),
            Message::user("two"),
        ];

        let rows = drawn(&said, &[kept(0, &unsaid), kept(1, &unsaid)]);
        assert_eq!(rows[1].ending, Ending::Complete);
        assert_eq!(rows[3].ending, Ending::Unanswered);
    }

    #[test]
    fn an_answer_whose_start_alone_was_kept_says_so_when_no_message_holds_it() {
        let mut cut = Note::ended(note::Ending::Stopped);
        cut.shown = Some("It began".to_owned());
        cut.shown_clipped = Some(90_000);

        // Stopped, so no message holds the answer.
        let rows = drawn(&[Message::user("go on")], &[kept(0, &cut)]);
        assert_eq!(*rows[1].text, format!("It began{CUT_SHORT}"));
        // With the whole answer among the messages, that is what shows.
        let said = [
            Message::user("go on"),
            Message::assistant("It began and ended."),
        ];
        let rows = drawn(&said, &[kept(0, &cut)]);
        assert_eq!(&*rows[1].text, "It began and ended.");
    }
}
