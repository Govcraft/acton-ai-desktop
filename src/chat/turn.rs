//! One turn against the engine, from the question to its outcome.
//!
//! The session actor decides that a turn starts and what its outcome means.
//! The waiting happens here, in a task the session tracks, so the session's
//! mailbox stays free for the pieces of the answer, the clock and a stop.
//!
//! What the turn left in the engine's history is handed to the saved chats
//! here too, before the session hears that the turn ended. The session
//! starts the next turn only after that, so each turn finds the history
//! settled and knows which part of it is its own.

use std::sync::Arc;

use acton_ai::chatgpt::ChatGpt;
use acton_ai::conversation::{Conversation, StreamToken};
use acton_ai::memory::CompactionRecord;
use acton_ai::messages::{Message, MessageRole, Usage};
use acton_ai::stream::CollectedResponse;
use acton_reactive::prelude::*;
use futures::future::{self, Either};
use runtime::sync::oneshot;

use super::state::{EntryId, Outcome};
use crate::library::OpenChat;

/// Where each turn of a session is saved when it ends.
#[derive(Clone, Debug)]
pub struct Saving {
    /// The chat the session is.
    pub chat: OpenChat,
    /// The instructions the engine gave the model for it.
    pub prompt: Arc<str>,
    /// The app's ChatGPT sign-in, whose tokens are taken out of everything
    /// that is saved. `None` in a run that has no sign-in.
    pub sign_in: Option<ChatGpt>,
}

/// What stands where a token of the sign-in was.
const REMOVED: &str = "[a sign-in token was removed here]";

/// Anything shorter is not a token, and replacing it would eat the text.
/// The `acton-ai` command draws the line at the same length for its
/// records.
const SHORTEST_TOKEN: usize = 8;

/// `text` without any of `tokens` in it. `None` when there was none, which
/// is nearly always.
fn without(text: &str, tokens: &[String]) -> Option<String> {
    let mut found = tokens
        .iter()
        .filter(|token| token.len() >= SHORTEST_TOKEN && text.contains(token.as_str()))
        .peekable();
    found.peek()?;
    Some(found.fold(text.to_owned(), |text, token| {
        text.replace(token.as_str(), REMOVED)
    }))
}

/// A message as it is saved: with every token of the sign-in taken out.
///
/// The engine's history holds a question and an answer as text, and that
/// is what comes back. A message with none of the tokens in it is saved
/// as it is.
#[must_use]
pub fn scrubbed(message: Message, tokens: &[String]) -> Message {
    let Some(clean) = without(&message.text(), tokens) else {
        return message;
    };
    match message.role {
        MessageRole::User => Message::user(clean),
        MessageRole::Assistant => Message::assistant(clean),
        MessageRole::System => Message::system(clean),
        MessageRole::Tool => Message {
            content: clean.into(),
            ..message
        },
    }
}

/// A summary as it is saved: with every token of the sign-in taken out.
fn scrubbed_summary(mut record: CompactionRecord, tokens: &[String]) -> CompactionRecord {
    if let Some(clean) = without(&record.summary, tokens) {
        record.summary = clean;
    }
    record
}

/// A piece of one turn's answer.
#[acton_message]
pub struct TurnToken {
    /// The answer row the piece belongs to.
    pub answer: EntryId,
    /// The piece.
    pub text: String,
}

/// A turn ended.
#[acton_message]
pub struct TurnFinished {
    /// The answer row the turn was filling.
    pub answer: EntryId,
    /// How it ended.
    pub outcome: Outcome,
}

/// Receives the engine's tokens for one turn and passes them on, marked with
/// the turn they belong to.
///
/// The engine's token message does not say which turn it is from. Each turn
/// therefore gets a relay of its own: a piece that is still on its way when
/// the turn is stopped arrives at a relay that has gone, and never at the
/// next turn.
#[acton_actor]
struct TokenRelay {
    answer: Option<EntryId>,
    session: Option<ActorHandle>,
}

async fn start_relay(
    runtime: &mut ActorRuntime,
    session: &ActorHandle,
    answer: &EntryId,
) -> ActorHandle {
    let mut relay = runtime.new_actor::<TokenRelay>();
    relay.model.answer = Some(answer.clone());
    relay.model.session = Some(session.clone());
    // Mutable, so each piece is handed over before the next one is taken and
    // the answer keeps its order.
    relay.mutate_on::<StreamToken>(|actor, ctx| {
        let (Some(answer), Some(session)) =
            (actor.model.answer.clone(), actor.model.session.clone())
        else {
            return Reply::ready();
        };
        let text = ctx.message().text.clone();
        Reply::pending(async move { session.send(TurnToken { answer, text }).await })
    });
    relay.start().await
}

/// The whole prompt in tokens. The engine counts what a prompt cache
/// served, and what was written into one, apart from the rest of the input,
/// so the three together are what was sent.
const fn sent(usage: &Usage) -> u64 {
    usage
        .input_tokens
        .saturating_add(usage.cache_read_tokens)
        .saturating_add(usage.cache_creation_tokens)
}

/// How a turn ended, and the summaries the engine made of older messages
/// during it. Only a turn that answered keeps its summaries.
fn outcome_of(
    result: Result<CollectedResponse, acton_ai::error::ActonAIError>,
) -> (Outcome, Vec<CompactionRecord>) {
    match result {
        Ok(response) => (
            Outcome::Answered {
                text: response.text,
                input_tokens: sent(&response.usage),
                cached_tokens: response.usage.cache_read_tokens,
                output_tokens: response.usage.output_tokens,
                turn: response.turn_id.to_string(),
            },
            response.compactions,
        ),
        Err(error) => (
            Outcome::Failed {
                reason: error.to_string(),
            },
            Vec::new(),
        ),
    }
}

/// What a turn left in the history: the question, and what came back.
///
/// `before` is how long the history was when the turn started, and
/// `summaries` how many summaries the turn made. A turn with no summary
/// added to the end of the history. A turn with one left the history
/// shorter than it found it, ending with the question and its answer
/// after the summary and what the summary kept.
///
/// `None` for a turn that left nothing: one that was stopped before the
/// engine had taken the question.
#[must_use]
pub fn cut(
    history: &[Message],
    before: usize,
    summaries: usize,
) -> Option<(Vec<Message>, Vec<Message>)> {
    let from = if summaries == 0 {
        before
    } else {
        history.len().saturating_sub(2)
    };
    let (asked, answered) = history.get(from..)?.split_first()?;
    Some((vec![asked.clone()], answered.to_vec()))
}

/// Hands the saved chats what a turn left in the history.
async fn report(
    conversation: &Conversation,
    saving: &Saving,
    before: usize,
    compactions: Vec<CompactionRecord>,
) {
    // A turn that was stopped is still being put away by the conversation.
    // This is behind that in its line, so the history read next says what
    // the turn left.
    if let Err(error) = conversation.sync().await {
        tracing::warn!(%error, "the history was read before the turn had settled");
    }
    let history = conversation.history();
    let Some((asked, answered)) = cut(&history, before, compactions.len()) else {
        return;
    };
    // Read now and not once at the start: tokens are replaced as they are
    // renewed. The list is compared against and dropped, never kept.
    let tokens = match &saving.sign_in {
        Some(sign_in) => sign_in.tokens_to_scrub().await,
        None => Vec::new(),
    };
    let clean = |messages: Vec<Message>| -> Vec<Message> {
        messages
            .into_iter()
            .map(|message| scrubbed(message, &tokens))
            .collect()
    };
    let compactions = compactions
        .into_iter()
        .map(|record| scrubbed_summary(record, &tokens))
        .collect();
    saving
        .chat
        .turn_ended(
            Arc::clone(&saving.prompt),
            clean(asked),
            compactions,
            clean(answered),
        )
        .await;
}

/// One turn to run: the question, the row its answer fills, and the way to
/// stop it.
pub struct Asked {
    /// The answer row the turn fills.
    pub answer: EntryId,
    /// What the person wrote.
    pub question: String,
    /// Fires when the person stops the turn.
    pub stop: oneshot::Receiver<()>,
}

/// Runs one turn, hands what it left to the saved chats if the session is
/// saved, and reports its outcome to the session.
///
/// Stopping is hanging up: when `stop` fires, or the session that held its
/// other end is gone, the engine's future is dropped and the engine cancels
/// the request.
pub async fn run(
    mut runtime: ActorRuntime,
    conversation: Conversation,
    session: ActorHandle,
    asked: Asked,
    saving: Option<Saving>,
) {
    let Asked {
        answer,
        question,
        stop,
    } = asked;
    let relay = start_relay(&mut runtime, &session, &answer).await;
    let before = conversation.len();
    let (outcome, compactions) = {
        let turn = std::pin::pin!(conversation.send_streaming(question, &relay));
        match future::select(turn, stop).await {
            Either::Left((result, _)) => outcome_of(result),
            Either::Right(_) => (Outcome::Stopped, Vec::new()),
        }
    };
    // Stopping the relay drains it, so every piece it accepted has reached
    // the session before the outcome does.
    if let Err(error) = relay.stop().await {
        tracing::warn!(%error, %answer, "the token relay did not stop cleanly");
    }
    if let Some(saving) = &saving {
        report(&conversation, saving, before, compactions).await;
    }
    session.send(TurnFinished { answer, outcome }).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(messages: &[Message]) -> Vec<String> {
        messages
            .iter()
            .map(|message| message.text().into_owned())
            .collect()
    }

    #[test]
    fn a_token_of_the_sign_in_is_taken_out_of_what_is_saved() {
        let tokens = vec![
            "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.made-up".to_owned(),
            "rt_made_up_refresh_token_0123456789".to_owned(),
            // Too short to be a token: it must not eat the text.
            "still".to_owned(),
            String::new(),
        ];
        let said = format!("is {} still good? and {}", tokens[0], tokens[1]);

        let asked = scrubbed(Message::user(&said), &tokens);
        assert_eq!(asked.role, MessageRole::User);
        assert_eq!(
            asked.text(),
            format!("is {REMOVED} still good? and {REMOVED}")
        );
        let answered = scrubbed(Message::assistant(&said), &tokens);
        assert_eq!(answered.role, MessageRole::Assistant);
        assert!(!answered.text().contains(tokens[0].as_str()));

        // Nearly every message has none, and is saved as it is.
        let plain = Message::user("a plain question");
        assert_eq!(scrubbed(plain.clone(), &tokens), plain);
        assert_eq!(scrubbed(plain.clone(), &[]), plain);
    }

    #[test]
    fn a_turn_that_answered_left_its_question_and_its_answer() {
        let history = [
            Message::user("one"),
            Message::assistant("1"),
            Message::user("two"),
            Message::assistant("2"),
        ];

        let (asked, answered) = cut(&history, 2, 0).expect("the turn left something");
        assert_eq!(texts(&asked), ["two"]);
        assert_eq!(texts(&answered), ["2"]);
    }

    #[test]
    fn a_turn_that_was_stopped_left_its_question_alone() {
        let history = [
            Message::user("one"),
            Message::assistant("1"),
            Message::user("two"),
        ];

        let (asked, answered) = cut(&history, 2, 0).expect("the turn left something");
        assert_eq!(texts(&asked), ["two"]);
        assert!(answered.is_empty());
    }

    #[test]
    fn a_turn_stopped_before_the_engine_took_it_left_nothing() {
        let history = [Message::user("one"), Message::assistant("1")];

        assert_eq!(cut(&history, 2, 0), None);
        assert_eq!(cut(&[], 0, 0), None);
    }

    #[test]
    fn a_turn_that_made_a_summary_is_the_last_two_of_a_shorter_history() {
        // Six messages went in. The summary stands for the first four.
        let history = [
            Message::user("what was said before, in short"),
            Message::user("three"),
            Message::assistant("3"),
            Message::user("four"),
            Message::assistant("4"),
        ];

        let (asked, answered) = cut(&history, 6, 1).expect("the turn left something");
        assert_eq!(texts(&asked), ["four"]);
        assert_eq!(texts(&answered), ["4"]);
    }

    #[test]
    fn what_was_sent_counts_the_cached_part_of_the_prompt() {
        let usage = Usage {
            input_tokens: 451,
            cache_read_tokens: 21_172,
            cache_creation_tokens: 1_857,
            output_tokens: 602,
            ..Usage::default()
        };

        assert_eq!(sent(&usage), 23_480);
    }

    #[test]
    fn a_provider_that_reports_no_cache_sends_what_it_says() {
        let usage = Usage {
            input_tokens: 14_210,
            ..Usage::default()
        };

        assert_eq!(sent(&usage), 14_210);
    }
}
