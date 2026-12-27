//! A model that reads from a script.
//!
//! The demo and the tests run the whole engine for real: the provider, the
//! prompt loop, the conversation and its history. Only the model is scripted,
//! so the app can be shown and tested with no model server, no key and no
//! network. The answer arrives a few words at a time, as a real one does.
//!
//! The reply depends only on the request, so the same conversation always
//! gets the same answers.
//!
//! When the engine offers it tools, a question that starts with one of a few
//! words makes it call one, so tool calls and the questions they raise can
//! be shown and tested the same way:
//!
//! - `list` lists the folder, which only reads and never asks.
//! - `write notes.txt` writes a small file, which asks first. More names
//!   write more files in the same round, so several calls wait at once.
//! - `run ls -la` runs a command, which asks first.

use std::time::Duration;

use acton_ai::llm::{ClientRequest, LLMClientResponse, LLMEventStream};
use acton_ai::messages::{MessageRole, ToolCall, Usage};
use acton_ai::prelude::{LLMClient, LLMError, LLMStreamEvent, StopReason};
use acton_ai::session::note::is_question;
use async_trait::async_trait;
use futures::stream;
use serde_json::json;

/// The name the scripted provider is registered under.
pub const PROVIDER: &str = "scripted";

/// The model name shown for the scripted provider.
pub const MODEL: &str = "scripted-demo";

const REPLIES: &[&str] = &[
    "This answer comes from a **scripted model** built into the app, so the window, \
the actors and the engine can be shown without a model server.\n\n\
What is real here:\n\n\
- The question went through `acton-ai`: its provider, prompt loop and conversation history.\n\
- Each piece of this answer reached the window as a message to an actor.\n\
- **Stop** cancels the turn in the engine, not only on screen.\n\n\
Ask again for a longer answer.",
    "## A longer answer\n\n\
Streaming has to stay smooth while the text grows, so here is a table and some code to grow it.\n\n\
| Piece | Owner | Travels as |\n\
| --- | --- | --- |\n\
| The conversation on screen | the engine's session | a snapshot |\n\
| A click or a key | the window | an intent |\n\
| A piece of the answer | the engine | a message |\n\n\
```rust\n\
fn apply(&mut self, event: Event) -> Vec<Effect> {\n\
\x20   // The whole conversation is a state machine.\n\
\x20   // It is tested without a window.\n\
}\n\
```\n\n\
The line under each finished answer is its receipt: how long the turn took and how many \
tokens went in and out.",
    "Third answer, kept short. Try **Stop** on the next one: it is long enough to catch.",
    "1. This answer is a long numbered list, so there is time to stop it.\n\
2. Stopping drops the request inside the engine.\n\
3. What had arrived stays on screen, marked as stopped.\n\
4. A piece that arrives after the stop is ignored.\n\
5. The next question starts a clean turn.\n\
6. Nothing from this turn can leak into it.\n\
7. The step and the timer above the input box show the turn is alive.\n\
8. A turn that says *Waiting for the model* for a long time is waiting, not stuck.\n\
9. Closing the window shuts the actors down before the app exits.\n\
10. That is the end of the list.",
];

/// How fast the scripted answer arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pace {
    /// The wait before the first piece.
    pub first: Duration,
    /// The wait between pieces.
    pub between: Duration,
}

impl Pace {
    /// A pace that looks like a fast model.
    pub const DEMO: Self = Self {
        first: Duration::from_millis(700),
        between: Duration::from_millis(28),
    };

    /// No waiting, for tests.
    pub const INSTANT: Self = Self {
        first: Duration::ZERO,
        between: Duration::ZERO,
    };
}

/// The scripted model.
#[derive(Clone, Copy, Debug)]
pub struct ScriptedModel {
    pace: Pace,
}

impl ScriptedModel {
    /// A scripted model that answers at `pace`.
    #[must_use]
    pub const fn new(pace: Pace) -> Self {
        Self { pace }
    }
}

/// The scripted reply to a conversation with this many questions in it.
#[must_use]
pub fn reply_for(questions: usize) -> &'static str {
    REPLIES[questions.saturating_sub(1) % REPLIES.len()]
}

/// Splits a reply into the pieces it streams in: each word with the white
/// space after it, so the pieces joined together are the reply again.
#[must_use]
pub fn pieces(reply: &str) -> Vec<String> {
    reply
        .split_inclusive(char::is_whitespace)
        .fold(Vec::new(), |mut pieces: Vec<String>, part| {
            match pieces.last_mut() {
                // White space that follows white space joins the piece before
                // it, so a blank line never travels alone.
                Some(last) if part.trim().is_empty() => last.push_str(part),
                _ => pieces.push(part.to_owned()),
            }
            pieces
        })
}

/// What the scripted model writes into every file it is asked to write.
pub const WRITTEN: &str = "Written by the scripted model.\n";

/// What the scripted model says before it calls a tool.
pub const BEFORE_TOOLS: &str = "I will use a tool for that.\n\n";

/// What the scripted model says when its tools have answered.
pub const AFTER_TOOLS: &str =
    "That is what the tools returned. Each call is in the record above, with its result.";

/// The tool calls a question asks the scripted model for, as tool names
/// and arguments.
///
/// Only the last line counts. A question whose turn was stopped stays in
/// the conversation, and the engine sends it along with the next one.
#[must_use]
pub fn calls_for(question: &str) -> Vec<(&'static str, serde_json::Value)> {
    let newest = question
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let mut words = newest.split_whitespace();
    match words.next() {
        Some("list") => vec![("list_directory", json!({ "path": "." }))],
        Some("write") => words
            .map(|file| ("write_file", json!({ "path": file, "content": WRITTEN })))
            .collect(),
        Some("run") => {
            let command = words.collect::<Vec<_>>().join(" ");
            if command.is_empty() {
                Vec::new()
            } else {
                vec![("bash", json!({ "command": command }))]
            }
        }
        _ => Vec::new(),
    }
}

/// What the scripted model does with one request.
#[derive(Clone, Debug, PartialEq)]
enum Move {
    /// Say something and call tools.
    Call(Vec<ToolCall>),
    /// Answer in words.
    Say(&'static str),
}

/// Decides the scripted model's move from the conversation so far.
fn next_move(request: &ClientRequest<'_>) -> Move {
    let offered = request.tools.is_some_and(|tools| !tools.is_empty());
    let asked = request.messages.iter().rposition(is_question);
    let Some(asked) = asked.filter(|_| offered) else {
        return Move::Say(reply_for(questions_in(request)));
    };
    // Tool results after the question mean the calls have been made.
    let answered = request.messages[asked..]
        .iter()
        .any(|message| message.role == MessageRole::Tool);
    if answered {
        return Move::Say(AFTER_TOOLS);
    }
    let calls: Vec<ToolCall> = calls_for(&request.messages[asked].text())
        .into_iter()
        .enumerate()
        .map(|(index, (name, arguments))| ToolCall {
            id: format!("scripted_{}_{index}", request.messages.len()),
            name: name.to_owned(),
            arguments,
        })
        .collect();
    if calls.is_empty() {
        Move::Say(reply_for(questions_in(request)))
    } else {
        Move::Call(calls)
    }
}

fn questions_in(request: &ClientRequest<'_>) -> usize {
    request
        .messages
        .iter()
        .filter(|message| is_question(message))
        .count()
}

fn words_in(request: &ClientRequest<'_>) -> u64 {
    request
        .messages
        .iter()
        .map(|message| message.text().split_whitespace().count() as u64)
        .sum()
}

fn usage_for(request: &ClientRequest<'_>, pieces: usize) -> Usage {
    Usage {
        input_tokens: words_in(request),
        output_tokens: pieces as u64,
        ..Usage::default()
    }
}

#[async_trait]
impl LLMClient for ScriptedModel {
    async fn send_request(
        &self,
        request: ClientRequest<'_>,
    ) -> Result<LLMClientResponse, LLMError> {
        let (reply, calls) = match next_move(&request) {
            Move::Say(reply) => (reply, Vec::new()),
            Move::Call(calls) => (BEFORE_TOOLS, calls),
        };
        let usage = usage_for(&request, pieces(reply).len());
        let stop = if calls.is_empty() {
            StopReason::EndTurn
        } else {
            StopReason::ToolUse
        };
        if !self.pace.first.is_zero() {
            tokio::time::sleep(self.pace.first).await;
        }
        Ok(LLMClientResponse::new(reply.to_owned(), stop)
            .with_tool_calls(calls)
            .with_usage(usage))
    }

    async fn send_streaming_request(
        &self,
        request: ClientRequest<'_>,
    ) -> Result<LLMEventStream, LLMError> {
        let (reply, calls) = match next_move(&request) {
            Move::Say(reply) => (reply, Vec::new()),
            Move::Call(calls) => (BEFORE_TOOLS, calls),
        };
        let stop_reason = if calls.is_empty() {
            StopReason::EndTurn
        } else {
            StopReason::ToolUse
        };
        let pieces = pieces(reply);
        let usage = usage_for(&request, pieces.len());
        let pace = self.pace;

        let start = stream::once(async { Ok(LLMStreamEvent::Start { id: String::new() }) });
        let tokens = stream::unfold(
            (pieces.into_iter(), pace.first),
            move |(mut rest, wait)| async move {
                let text = rest.next()?;
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                Some((Ok(LLMStreamEvent::Token { text }), (rest, pace.between)))
            },
        );
        let calls = stream::iter(
            calls
                .into_iter()
                .map(|tool_call| Ok(LLMStreamEvent::ToolCall { tool_call })),
        );
        let end = stream::once(async move { Ok(LLMStreamEvent::End { stop_reason, usage }) });
        Ok(Box::pin(futures::StreamExt::chain(
            futures::StreamExt::chain(futures::StreamExt::chain(start, tokens), calls),
            end,
        )))
    }

    fn provider_name(&self) -> &'static str {
        PROVIDER
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(question: &str) -> Vec<&'static str> {
        calls_for(question)
            .into_iter()
            .map(|(tool, _)| tool)
            .collect()
    }

    #[test]
    fn a_question_names_the_tools_it_wants() {
        assert_eq!(
            calls_for("list"),
            [("list_directory", json!({ "path": "." }))]
        );
        assert_eq!(
            calls_for("run ls -la"),
            [("bash", json!({ "command": "ls -la" }))]
        );
        assert_eq!(
            calls_for("write a.txt b.txt"),
            [
                ("write_file", json!({ "path": "a.txt", "content": WRITTEN })),
                ("write_file", json!({ "path": "b.txt", "content": WRITTEN })),
            ]
        );
    }

    #[test]
    fn an_ordinary_question_wants_no_tools() {
        assert!(names("What is an actor?").is_empty());
        assert!(names("").is_empty());
        assert!(names("run").is_empty());
        assert!(names("write").is_empty());
    }

    #[test]
    fn only_the_newest_line_of_a_question_counts() {
        // A stopped turn's question is sent along with the next one.
        assert_eq!(names("write notes.txt\n\nlist\n"), ["list_directory"]);
        assert!(names("write notes.txt\nthanks").is_empty());
    }

    #[test]
    fn the_pieces_join_back_into_the_reply() {
        for questions in 1..=REPLIES.len() {
            let reply = reply_for(questions);
            assert_eq!(pieces(reply).concat(), reply);
        }
    }

    #[test]
    fn no_piece_is_only_white_space() {
        for reply in REPLIES {
            assert!(pieces(reply).iter().all(|piece| !piece.trim().is_empty()));
        }
    }

    #[test]
    fn the_script_repeats_after_its_last_reply() {
        assert_eq!(reply_for(1), reply_for(REPLIES.len() + 1));
        assert_eq!(reply_for(0), reply_for(1));
    }
}
