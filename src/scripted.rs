//! A model that reads from a script.
//!
//! The demo and the tests run the whole engine for real: the provider, the
//! prompt loop, the conversation and its history. Only the model is scripted,
//! so the app can be shown and tested with no model server, no key and no
//! network. The answer arrives a few words at a time, as a real one does.
//!
//! The reply depends only on the request, so the same conversation always
//! gets the same answers.

use std::time::Duration;

use acton_ai::llm::{ClientRequest, LLMClientResponse, LLMEventStream};
use acton_ai::messages::{MessageRole, Usage};
use acton_ai::prelude::{LLMClient, LLMError, LLMStreamEvent, StopReason};
use async_trait::async_trait;
use futures::stream;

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
| The conversation on screen | one session actor | a snapshot |\n\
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

fn questions_in(request: &ClientRequest<'_>) -> usize {
    request
        .messages
        .iter()
        .filter(|message| message.role == MessageRole::User)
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
        let reply = reply_for(questions_in(&request));
        let usage = usage_for(&request, pieces(reply).len());
        Ok(LLMClientResponse::new(reply.to_owned(), StopReason::EndTurn).with_usage(usage))
    }

    async fn send_streaming_request(
        &self,
        request: ClientRequest<'_>,
    ) -> Result<LLMEventStream, LLMError> {
        let pieces = pieces(reply_for(questions_in(&request)));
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
        let end = stream::once(async move {
            Ok(LLMStreamEvent::End {
                stop_reason: StopReason::EndTurn,
                usage,
            })
        });
        Ok(Box::pin(futures::StreamExt::chain(
            futures::StreamExt::chain(start, tokens),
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
