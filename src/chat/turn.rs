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
//!
//! With it goes what the window showed of the turn besides: its calls,
//! how it ended, what it took and where it was answered. The session owns
//! that, so the task asks it what the turn leaves on screen, and the
//! session answers with the row it will settle. A session that is closing
//! takes no more questions. Then the last view it published is what there
//! is, and the row is made from that.

use std::sync::Arc;
use std::time::Duration;

use acton_ai::audit::ContextSource;
use acton_ai::chatgpt::ChatGpt;
use acton_ai::conversation::{Conversation, StreamToken, TurnOptions};
use acton_ai::instructions::{InForce, InForceNow, LookNow};
use acton_ai::memory::{CompactionRecord, MemoryNews, claims_a_change_it_did_not_make};
use acton_ai::messages::{Content, ContentPart, Message, MessageRole, Usage};
use acton_ai::record::ContextFigures;
use acton_ai::session::note::{self, AnsweredBy, Bill, Cost};
use acton_ai::stream::CollectedResponse;
use acton_reactive::prelude::*;
use futures::future::{self, Either};
use runtime::sync::{oneshot, watch};
use serde_json::Value;

use super::command;
use super::context::Recording;
use super::noted;
use super::state::{ChatView, EntryId, Finishing, Outcome, cut_off};
use crate::caps::{Books, Counted};
use crate::library::{Noted, OpenChat, TurnRecord};
use crate::memory::{Checked, Remembering};

/// How long the session and the broker each get to answer the task that
/// saves a turn. Neither waits for anything, so this is only ever used up
/// by one that has gone.
const WAIT: Duration = Duration::from_secs(2);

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

impl Saving {
    /// The tokens of the sign-in as they are now. They are replaced as
    /// they are renewed, so this is asked each time something is saved.
    /// The list is compared against and dropped, never kept.
    pub(super) async fn tokens(&self) -> Vec<String> {
        match &self.sign_in {
            Some(sign_in) => sign_in.tokens_to_scrub().await,
            None => Vec::new(),
        }
    }
}

/// What stands where a token of the sign-in was.
const REMOVED: &str = "[a sign-in token was removed here]";

/// Anything shorter is not a token, and replacing it would eat the text.
/// The `acton-ai` command draws the line at the same length for its
/// records.
const SHORTEST_TOKEN: usize = 8;

/// `text` without any of `tokens` in it. `None` when there was none, which
/// is nearly always.
pub(super) fn without(text: &str, tokens: &[String]) -> Option<String> {
    let mut found = tokens
        .iter()
        .filter(|token| token.len() >= SHORTEST_TOKEN && text.contains(token.as_str()))
        .peekable();
    found.peek()?;
    Some(found.fold(text.to_owned(), |text, token| {
        text.replace(token.as_str(), REMOVED)
    }))
}

/// Applies `clean` to every text in a value: each text, and each name of
/// a field. `clean` gives `None` for a text it leaves as it is.
fn clean_value(value: &mut Value, clean: &impl Fn(&str) -> Option<String>) {
    match value {
        Value::String(text) => {
            if let Some(cleaned) = clean(text) {
                *text = cleaned;
            }
        }
        Value::Array(items) => {
            for item in items {
                clean_value(item, clean);
            }
        }
        Value::Object(map) => {
            let fields = std::mem::take(map);
            for (name, mut field) in fields {
                let name = clean(&name).unwrap_or(name);
                clean_value(&mut field, clean);
                map.insert(name, field);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// A message as it is saved: with every token of the sign-in taken out.
///
/// The engine's history holds more than what was said: the calls the
/// model asked for, with their arguments, and what each call returned.
/// All of it is saved, so all of it is gone through: the text of every
/// part, the arguments of every call down to the names of their fields,
/// and the reasoning a provider wants handed back. Everything else about
/// the message stays as it is, so the model gets its tool work back when
/// the chat is opened again. A message with none of the tokens in it is
/// saved as it is.
#[must_use]
pub fn scrubbed(mut message: Message, tokens: &[String]) -> Message {
    let clean = |text: &str| without(text, tokens);
    let mut content = Content::new();
    for part in std::mem::take(&mut message.content).into_parts() {
        match part {
            ContentPart::Text(text) => {
                let text = clean(&text).unwrap_or(text);
                content.push_text(text);
            }
            // Not text, so nothing a token is written in.
            other => content.push(other),
        }
    }
    message.content = content;
    for call in message.tool_calls.iter_mut().flatten() {
        clean_value(&mut call.arguments, &clean);
    }
    if let Some(reasoning) = &mut message.reasoning_state {
        for item in &mut reasoning.items {
            clean_value(item, &clean);
        }
    }
    message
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

/// The project's memory was looked at for a question, and there is
/// something to say about it.
#[acton_message]
pub struct LookedAt {
    /// The answer row of the question.
    pub answer: EntryId,
    /// What came of it.
    pub checked: Checked,
}

/// What would the turn that fills `answer` leave on screen, ending in
/// `outcome`? Asked by the task that saves the turn.
#[acton_message]
pub struct Ends {
    /// The answer row the turn is filling.
    pub answer: EntryId,
    /// How it ended.
    pub outcome: Outcome,
}

/// The session's answer to [`Ends`].
#[acton_message]
pub struct Ended {
    /// The row, and the engine's name for the turn. `None` when no turn
    /// is filling that row.
    pub finishing: Option<Finishing>,
}

impl Request for Ends {
    type Response = Ended;
}

/// A turn ended.
#[acton_message]
pub struct TurnFinished {
    /// The answer row the turn was filling.
    pub answer: EntryId,
    /// How it ended.
    pub outcome: Outcome,
    /// Where the engine's count stands after it. `None` when the engine
    /// keeps none, or did not say.
    pub counted: Option<Counted>,
    /// What its last request carried. `None` when it made none, or nothing
    /// was written down.
    pub context: Option<Arc<ContextFigures>>,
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
///
/// A turn the engine let go of because it was cancelled, or because the
/// app is closing, did not fail: by the engine's own account nothing
/// went wrong. It was stopped, and is shown and saved as that.
///
/// `remembers` says whether the chat has project memory. Only then can an
/// answer claim a change to it.
fn outcome_of(
    result: Result<CollectedResponse, acton_ai::error::ActonAIError>,
    remembers: bool,
    cost: impl FnOnce(&Usage) -> Cost,
) -> (Outcome, Vec<CompactionRecord>) {
    match result {
        Ok(response) => (
            Outcome::Answered {
                unchanged: remembers && claims_a_change_it_did_not_make(&response),
                text: response.text,
                input_tokens: sent(&response.usage),
                cached_tokens: response.usage.cache_read_tokens,
                output_tokens: response.usage.output_tokens,
                turn: response.turn_id.to_string(),
                cap: None,
                bill: Bill::of(cost(&response.usage), None),
            },
            response.compactions,
        ),
        Err(error) if error.is_runtime_shutdown() || error.is_turn_cancelled() => {
            (Outcome::Stopped, Vec::new())
        }
        Err(error) => (
            Outcome::Failed {
                reason: error.to_string(),
            },
            Vec::new(),
        ),
    }
}

/// What a turn left in the history: the question, and what came back.
/// That is the answer, and before it the tool work of the turn where the
/// engine keeps it: the calls the model asked for and what each returned.
///
/// `before` is how long the history was when the turn started, and
/// `summaries` how many summaries the turn made. A turn with no summary
/// added to the end of the history. A turn with one left the history
/// shorter than it found it, so `before` says nothing any more. Its
/// question is then the newest thing the person said: nothing a turn
/// leaves after its question is said by the person, and a summary stands
/// before it.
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
        history.iter().rposition(note::is_question)?
    };
    let (asked, answered) = history.get(from..)?.split_first()?;
    Some((vec![asked.clone()], answered.to_vec()))
}

/// A question that stands at the end of the history with no answer to it,
/// as a turn that was stopped or failed leaves it.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    question: Message,
    /// The last message there is: the question, or the last of the tool
    /// work the turn left after it.
    last: Message,
}

/// Whether `message` is part of a tool round: the calls a model asked for,
/// or what one of them returned.
fn is_tool_work(message: &Message) -> bool {
    message.role == MessageRole::Tool
        || message
            .tool_calls
            .as_ref()
            .is_some_and(|calls| !calls.is_empty())
}

/// `question` as it stands unanswered at the end of `history`, if it does.
///
/// This is when the engine takes a message sent again for the one that is
/// there, and does not add it a second time.
#[must_use]
pub fn standing(history: &[Message], question: &str) -> Option<Standing> {
    let asked = history.iter().rfind(|message| !is_tool_work(message))?;
    (*asked == Message::user(question))
        .then(|| history.last())
        .flatten()
        .map(|last| Standing {
            question: asked.clone(),
            last: last.clone(),
        })
}

/// What another try at `standing` left in the history: the question, which
/// was there already, and what came back this time.
///
/// Whatever the earlier tries left after the question is theirs and was
/// saved with them, so what this one left begins after the last message
/// that was there. A summary the turn made can have taken that message
/// into itself. Then everything after the summary is new.
#[must_use]
pub fn cut_again(history: &[Message], standing: &Standing) -> (Vec<Message>, Vec<Message>) {
    // An older result can have been shortened since, so a result is known
    // by its call.
    let is_last = |message: &Message| match &standing.last.tool_call_id {
        Some(call) => message.tool_call_id.as_ref() == Some(call),
        None => *message == standing.last,
    };
    let from = history
        .iter()
        .rposition(is_last)
        .or_else(|| history.iter().rposition(|message| !is_tool_work(message)))
        .map_or(0, |last| last + 1);
    (
        vec![standing.question.clone()],
        history.get(from..).unwrap_or_default().to_vec(),
    )
}

/// What the window showed of a turn, as it is kept with the turn.
///
/// `answered` are the messages the turn left after its question, as the
/// engine holds them. Every token in `tokens` is taken out of the note
/// before anything in it is cut short: cut first, a token could end in the
/// middle and nothing would know the half that is left.
#[must_use]
pub fn kept(
    finishing: &Finishing,
    by: AnsweredBy,
    answered: &[Message],
    tokens: &[String],
) -> Noted {
    let Finishing { row, engine_turn } = finishing;
    Noted {
        // A turn that answered names itself in its receipt too.
        engine_turn: engine_turn
            .clone()
            .or_else(|| {
                row.receipt
                    .as_ref()
                    .map(|receipt| Arc::clone(&receipt.turn))
            })
            .filter(|turn| !turn.is_empty()),
        note: noted::of(row, Some(by), answered)
            .cleaned(&|text| without(text, tokens))
            .clipped(),
    }
}

/// What the turn leaves on screen, from the session that owns it, or from
/// the last view it published when it takes no more questions.
async fn finishing(
    runtime: &ActorRuntime,
    session: &ActorHandle,
    shown: &watch::Receiver<ChatView>,
    ends: Ends,
    model: &str,
) -> Option<Finishing> {
    // The engine tells of each call through the broker. Once the broker
    // has answered, all it was told is in the session's mailbox, ahead of
    // the question that follows.
    if let Err(error) = runtime
        .broker()
        .ask_with_timeout(FlushBroadcasts, WAIT)
        .await
    {
        tracing::debug!(%error, "the broker did not say that the turn's calls were handed on");
    }
    let Ends { answer, outcome } = ends.clone();
    match session.ask_with_timeout(ends, WAIT).await {
        Ok(Ended { finishing }) => finishing,
        // The session is closing, which is also what stopped the turn.
        Err(error) => {
            tracing::debug!(%error, %answer, "the session did not say what the turn leaves");
            let live = shown.borrow().live.clone()?;
            (live.id == answer).then(|| Finishing {
                row: cut_off(&live, outcome, Arc::from(model)),
                engine_turn: None,
            })
        }
    }
}

/// Hands the saved chats what a turn left in the history, and what the
/// window showed of it.
async fn report(
    conversation: &Conversation,
    saving: &Saving,
    before: &Before,
    compactions: Vec<CompactionRecord>,
    shown: Option<(Finishing, AnsweredBy)>,
) {
    // A turn that was stopped is still being put away by the conversation.
    // This is behind that in its line, so the history read next says what
    // the turn left.
    if let Err(error) = conversation.sync().await {
        tracing::warn!(%error, "the history was read before the turn had settled");
    }
    let history = conversation.history();
    let left = match &before.standing {
        Some(standing) => Some(cut_again(&history, standing)),
        None => cut(&history, before.len, compactions.len()),
    };
    let Some((asked, answered)) = left else {
        return;
    };
    let again = before.standing.is_some();
    let tokens = saving.tokens().await;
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
    // The messages of two tries at a question read back as one answer, so
    // what each of them showed is kept in its own note.
    let read_back: &[Message] = if again { &[] } else { &answered };
    let note = shown.map(|(finishing, by)| Box::new(kept(&finishing, by, read_back, &tokens)));
    saving
        .chat
        .turn_ended(
            Arc::clone(&saving.prompt),
            TurnRecord {
                asked: clean(asked),
                again,
                compactions,
                answered: clean(answered),
                note,
            },
        )
        .await;
}

/// The history as a turn found it.
struct Before {
    /// How long it was.
    len: usize,
    /// The question at its end, when the turn is another try at it.
    standing: Option<Standing>,
}

/// One turn to run: the question, the row its answer fills, and the way to
/// stop it.
pub struct Asked {
    /// The answer row the turn fills.
    pub answer: EntryId,
    /// What the person wrote.
    pub question: String,
    /// Whether this is another try at a question that has no answer yet.
    pub again: bool,
    /// Fires when the person stops the turn.
    pub stop: oneshot::Receiver<()>,
    /// What answers it, and where it is sent for that.
    pub by: AnsweredBy,
    /// The conversation as the session last published it.
    pub shown: watch::Receiver<ChatView>,
    /// The project's memory, for a chat that has it.
    pub memory: Option<Remembering>,
    /// What writes down the requests the turn makes.
    pub recording: Option<Recording>,
}

/// The way to the files that steer the model, for the task of each turn.
#[derive(Clone, Debug)]
pub struct Guided {
    /// The actor that knows which files are in force.
    pub by: SupervisedChild,
    /// What the app says to the model before any file.
    pub base: Arc<str>,
    /// The project's memory, which stands after the files as it was when
    /// the chat was opened. What changed since is told as a note.
    pub memory: Option<Remembering>,
}

/// How long the files get to be looked at before a question goes out
/// without them.
const LOOK_WAIT: Duration = Duration::from_secs(2);

impl Guided {
    /// What the model is given with a question that is sent now. Nothing
    /// when the actor does not say: a file is used only when it is known
    /// that the person agreed to it as it is.
    async fn in_force(&self) -> InForce {
        let Some(by) = self.by.current() else {
            tracing::warn!("no actor is running to say which AGENTS.md files are in force");
            return InForce::default();
        };
        match by.ask_with_timeout(InForceNow, LOOK_WAIT).await {
            Ok(said) => said.in_force,
            Err(error) => {
                tracing::warn!(%error, "the question goes out without the AGENTS.md files");
                InForce::default()
            }
        }
    }

    /// Sees to it that the next question carries the files in force, and
    /// names them for the engine's record.
    ///
    /// Only one turn runs at a time, so nothing changes the prompt between
    /// this and the question.
    async fn steer(&self, conversation: &Conversation) -> Vec<ContextSource> {
        let files = self.in_force().await;
        let prompt = files.after(&self.base);
        let prompt = match &self.memory {
            Some(memory) => memory.told().after(&prompt),
            None => prompt,
        };
        if conversation.system_prompt().as_deref() != Some(prompt.as_str()) {
            conversation.set_system_prompt(prompt).await;
        }
        files.sources
    }

    /// Has the files looked at once more: the model may have changed one.
    pub(super) async fn look_again(&self) {
        if let Some(by) = self.by.current() {
            by.send(LookNow).await;
        }
    }
}

/// Tells the model what others changed about the project's memory since it
/// was last told: another chat, the `acton-ai` command, or the person.
///
/// The news stands in the history before the question, as something the
/// person did not say. A question goes out whether or not this works.
/// `None` where there is nothing to say about it.
async fn tell_news(
    memory: &Remembering,
    news: Result<Option<MemoryNews>, String>,
    conversation: &Conversation,
    saving: Option<&Saving>,
) -> Option<Checked> {
    match news {
        Ok(news) => {
            let news = news?;
            command::noted(conversation, saving, &news.text).await;
            let checked = Checked::from(&news);
            memory.has_heard(news).await;
            Some(checked)
        }
        Err(why) => {
            tracing::warn!(%why, "the question goes out without news of the project's memory");
            Some(Checked::Failed(Arc::from(why)))
        }
    }
}

/// Runs one turn, hands what it left to the saved chats if the session is
/// saved, and reports its outcome to the session.
///
/// The engine is asked where its count stands once the turn has ended,
/// whichever way it ended: a turn that failed or was stopped used tokens
/// too. This task asks, so the session never waits for the engine's
/// accountant. What the answer cost is the engine's prices for the
/// provider the turn was sent to, applied by the engine to the tokens it
/// says the turn took (`Books::cost`).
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
    books: Option<Books>,
    guided: Option<Guided>,
) {
    let Asked {
        answer,
        question,
        again,
        stop,
        by,
        shown,
        memory,
        recording,
    } = asked;
    let mut stop = std::pin::pin!(stop);
    let mut stopped = false;
    // Before the turn can be stopped, so that a question the person stops
    // is in the history like any other. It takes a moment at most.
    let sources = match &guided {
        Some(guided) => guided.steer(&conversation).await,
        None => Vec::new(),
    };
    // Another try finds its question at the end of the history, and a note
    // after it would make it a new one. Finding out can take a while when
    // something else writes to the facts, so the person can stop it.
    if let Some(memory) = memory.as_ref().filter(|_| !again) {
        let looking = std::pin::pin!(memory.news());
        match future::select(looking, stop.as_mut()).await {
            Either::Left((news, _)) => {
                if let Some(checked) = tell_news(memory, news, &conversation, saving.as_ref()).await
                {
                    let answer = answer.clone();
                    session.send(LookedAt { answer, checked }).await;
                }
            }
            Either::Right(_) => stopped = true,
        }
    }
    // Ready at once when the person stopped the turn already.
    let hung_up = std::pin::pin!(async move {
        if !stopped {
            let _ = stop.await;
        }
    });
    let relay = start_relay(&mut runtime, &session, &answer).await;
    let history = conversation.history();
    let before = Before {
        len: history.len(),
        standing: again.then(|| standing(&history, &question)).flatten(),
    };
    drop(history);
    let options = TurnOptions::new()
        .stream_to(&relay)
        .context_sources(sources);
    let options = if again { options.again() } else { options };
    let recorded = match &recording {
        Some(recording) => Some(recording.begin().await),
        None => None,
    };
    let options = match &recorded {
        Some(recorded) => recorded.on(options),
        None => options,
    };
    let (outcome, compactions) = {
        let turn = std::pin::pin!(conversation.send_with(question, options));
        match future::select(turn, hung_up).await {
            Either::Left((result, _)) => outcome_of(result, memory.is_some(), |usage| {
                books.as_ref().map_or(Cost::NotShown, |books| {
                    books.cost(&by.provider, usage, &by.place)
                })
            }),
            Either::Right(_) => (Outcome::Stopped, Vec::new()),
        }
    };
    // Stopping the relay drains it, so every piece it accepted has reached
    // the session before the outcome does.
    if let Err(error) = relay.stop().await {
        tracing::warn!(%error, %answer, "the token relay did not stop cleanly");
    }
    let context = match recorded {
        Some(recorded) => recorded.figures(conversation.keeps_tool_rounds()).await,
        None => None,
    };
    let counted = match &books {
        Some(books) => books.count().await,
        None => None,
    };
    let standing = counted
        .as_ref()
        .and_then(|counted| counted.caps.get(by.provider.as_str()))
        .copied();
    let spend = counted.as_ref().and_then(|counted| counted.spend);
    let outcome = outcome.against(standing, spend);
    if let Some(saving) = &saving {
        let ends = Ends {
            answer: answer.clone(),
            outcome: outcome.clone(),
        };
        let left = finishing(&runtime, &session, &shown, ends, &by.model)
            .await
            .map(|finishing| (finishing, by));
        report(&conversation, saving, &before, compactions, left).await;
    }
    session
        .send(TurnFinished {
            answer,
            outcome,
            counted,
            context,
        })
        .await;
    if let Some(guided) = &guided {
        guided.look_again().await;
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::messages::MessageRole;
    use acton_ai::types::TurnId;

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
    fn a_token_is_taken_out_of_a_turns_tool_work_and_the_tool_work_stays() {
        use acton_ai::messages::ToolCall;

        let token = "rt_made_up_refresh_token_0123456789".to_owned();
        let tokens = vec![token.clone()];
        let call = ToolCall {
            id: "call_01h455vb4pex5vsknk084sn02q".to_owned(),
            name: "bash".to_owned(),
            arguments: serde_json::json!({
                "command": format!("curl -H 'Authorization: Bearer {token}' example.com"),
                "env": [{ token.clone(): "set" }],
            }),
        };
        let asked_for = Message::assistant_with_tools(format!("Using {token}."), vec![call]);
        let returned = Message::tool(
            "call_01h455vb4pex5vsknk084sn02q",
            format!("token={token}\nok"),
        );

        let asked_for = scrubbed(asked_for, &tokens);
        let returned = scrubbed(returned, &tokens);

        // Nothing of the token is left anywhere in what is saved.
        for message in [&asked_for, &returned] {
            let written = serde_json::to_string(message).expect("a message is JSON");
            assert!(!written.contains(&token), "{written}");
        }
        // The call is still the call it was, and its result still answers it.
        assert_eq!(asked_for.role, MessageRole::Assistant);
        let calls = asked_for.tool_calls.as_deref().expect("the call is kept");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_01h455vb4pex5vsknk084sn02q");
        assert_eq!(calls[0].name, "bash");
        assert_eq!(
            calls[0].arguments["command"],
            format!("curl -H 'Authorization: Bearer {REMOVED}' example.com")
        );
        assert_eq!(calls[0].arguments["env"][0][REMOVED], "set");
        assert_eq!(returned.role, MessageRole::Tool);
        assert_eq!(
            returned.tool_call_id.as_deref(),
            Some("call_01h455vb4pex5vsknk084sn02q")
        );
        assert_eq!(returned.text(), format!("token={REMOVED}\nok"));

        // A message with tool work and no token is saved as it is.
        let clean = Message::assistant_with_tools(
            "Reading.",
            vec![ToolCall {
                id: "call_1".to_owned(),
                name: "read_file".to_owned(),
                arguments: serde_json::json!({ "path": "a.txt" }),
            }],
        );
        assert_eq!(scrubbed(clean.clone(), &tokens), clean);
    }

    fn finishing(output: &str, receipt_turn: Option<&str>) -> Finishing {
        use crate::chat::{Consent, Progress, Receipt, Role, Row, Shortened, ToolCall};
        Finishing {
            row: Row {
                tools: [ToolCall {
                    call: Arc::from("call_1"),
                    name: Arc::from("bash"),
                    arguments: Arc::new(serde_json::json!({ "command": "env" })),
                    at: 0,
                    consent: Consent::Allowed,
                    progress: Progress::Finished {
                        success: true,
                        summary: Arc::from("ran"),
                        output: Some(Arc::new(serde_json::Value::String(output.to_owned()))),
                    },
                    shortened: Shortened::default(),
                    fact: None,
                }]
                .into(),
                receipt: receipt_turn.map(|turn| Receipt {
                    elapsed: Duration::from_secs(1),
                    input_tokens: 1,
                    cached_tokens: 0,
                    output_tokens: 1,
                    turn: Arc::from(turn),
                    model: Arc::from("gemma3:27b"),
                    cap: None,
                    bill: Bill::default(),
                }),
                ..Row::complete(Role::Assistant, "Done.")
            },
            engine_turn: None,
        }
    }

    #[test]
    fn a_token_is_taken_out_of_a_turns_note_before_the_note_is_cut() {
        use acton_ai::session::note::{HEAD_MAX, VALUE_MAX};
        let token = "rt_made_up_refresh_token_0123456789";
        // The token lies across the place where a long output is cut.
        let output = format!(
            "{}{token}{}",
            "x".repeat(HEAD_MAX - 6),
            "y".repeat(VALUE_MAX)
        );

        let noted = kept(
            &finishing(&output, None),
            AnsweredBy::default(),
            &[Message::assistant("Done.")],
            &[token.to_owned()],
        );
        let cut = noted.note.tools[0]
            .result
            .as_ref()
            .and_then(|result| result.output_clipped.as_ref())
            .expect("an output this long is kept as its start");
        assert!(!cut.head.contains(&token[..6]), "half a token was kept");
        assert!(cut.head.ends_with("[a sig"));
        let stored = noted
            .note
            .for_turn(TurnId::new(), 0)
            .expect("the note is written");
        assert!(!stored.text.contains(token));
    }

    #[test]
    fn a_turns_note_goes_under_the_engines_name_for_the_turn_when_there_is_one() {
        let by = AnsweredBy::default;
        let said = [Message::assistant("Done.")];
        // The session heard the name from the engine.
        let named = Finishing {
            engine_turn: Some(Arc::from("turn_a")),
            ..finishing("ok", Some("turn_b"))
        };
        assert_eq!(
            kept(&named, by(), &said, &[]).engine_turn.as_deref(),
            Some("turn_a")
        );
        // Or the turn's own receipt has it.
        assert_eq!(
            kept(&finishing("ok", Some("turn_b")), by(), &said, &[])
                .engine_turn
                .as_deref(),
            Some("turn_b")
        );
        // A turn that was stopped before the engine named it has none.
        assert_eq!(
            kept(&finishing("ok", None), by(), &said, &[]).engine_turn,
            None
        );
        assert_eq!(
            kept(&finishing("ok", Some("")), by(), &said, &[]).engine_turn,
            None
        );
    }

    #[test]
    fn a_turn_the_engine_let_go_of_was_stopped_and_one_that_broke_failed() {
        use acton_ai::error::ActonAIError;

        let unpriced = |_: &Usage| Cost::NotShown;
        // The app closed, or the turn was cancelled: nothing went wrong.
        for let_go in [
            ActonAIError::runtime_shutdown(),
            ActonAIError::turn_cancelled(),
        ] {
            assert_eq!(outcome_of(Err(let_go), true, unpriced).0, Outcome::Stopped);
        }
        let (outcome, summaries) =
            outcome_of(Err(ActonAIError::prompt_failed("no route")), true, unpriced);
        assert!(
            matches!(&outcome, Outcome::Failed { reason } if reason.contains("no route")),
            "{outcome:?}"
        );
        assert!(summaries.is_empty());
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
    fn a_turn_that_made_a_summary_is_the_end_of_a_shorter_history() {
        // Six messages went in. The summary stands for the first four.
        let history = [
            acton_ai::memory::summary_message("what was said before, in short"),
            Message::user("three"),
            Message::assistant("3"),
            Message::user("four"),
            Message::assistant("4"),
        ];

        let (asked, answered) = cut(&history, 6, 1).expect("the turn left something");
        assert_eq!(texts(&asked), ["four"]);
        assert_eq!(texts(&answered), ["4"]);
    }

    fn read_a_file() -> [Message; 2] {
        let call = acton_ai::messages::ToolCall {
            id: "call_01h455vb4pex5vsknk084sn02q".to_owned(),
            name: "read_file".to_owned(),
            arguments: serde_json::json!({ "path": "a.txt" }),
        };
        [
            Message::assistant_with_tools("Reading.", vec![call.clone()]),
            Message::tool(&call.id, "contents"),
        ]
    }

    #[test]
    fn a_turn_keeps_its_tool_work_between_its_question_and_its_answer() {
        let [asked_for, returned] = read_a_file();
        let history = [
            Message::user("one"),
            Message::assistant("1"),
            Message::user("read it"),
            asked_for.clone(),
            returned.clone(),
            Message::assistant("It says hello."),
        ];

        let (asked, answered) = cut(&history, 2, 0).expect("the turn left something");
        assert_eq!(texts(&asked), ["read it"]);
        assert_eq!(
            answered,
            [
                asked_for.clone(),
                returned.clone(),
                Message::assistant("It says hello.")
            ]
        );

        // Stopped after the call returned: the tool work is what it left.
        let (asked, answered) = cut(&history[..5], 2, 0).expect("the turn left something");
        assert_eq!(texts(&asked), ["read it"]);
        assert_eq!(answered, [asked_for, returned]);
    }

    #[test]
    fn a_question_stands_until_it_is_answered() {
        let [asked_for, returned] = read_a_file();
        let mut history = vec![Message::user("one"), Message::assistant("1")];
        assert_eq!(standing(&history, "one"), None);

        history.push(Message::user("read it"));
        let alone = standing(&history, "read it").expect("it has no answer");
        assert_eq!(alone.last, Message::user("read it"));
        assert_eq!(standing(&history, "one"), None);

        // Tool work is not an answer.
        history.extend([asked_for, returned.clone()]);
        let worked = standing(&history, "read it").expect("it has no answer");
        assert_eq!(worked.last, returned);

        history.push(Message::assistant("It says hello."));
        assert_eq!(standing(&history, "read it"), None);
        assert_eq!(standing(&[], "read it"), None);
    }

    #[test]
    fn another_try_left_only_what_came_after_the_try_before_it() {
        let [asked_for, returned] = read_a_file();
        let mut history = vec![Message::user("read it"), asked_for, returned];
        let before = standing(&history, "read it").expect("it has no answer");

        // Stopped again, before anything came back.
        let (asked, answered) = cut_again(&history, &before);
        assert_eq!(texts(&asked), ["read it"]);
        assert!(answered.is_empty());

        // An older result is shortened when the history grows too long.
        let shortened = history.last_mut().expect("the result");
        *shortened = Message::tool("call_01h455vb4pex5vsknk084sn02q", "[left out]");
        history.push(Message::assistant("It says hello."));
        let (asked, answered) = cut_again(&history, &before);
        assert_eq!(texts(&asked), ["read it"]);
        assert_eq!(texts(&answered), ["It says hello."]);

        // A summary went in before the question.
        history.insert(0, acton_ai::memory::summary_message("in short"));
        let (_, answered) = cut_again(&history, &before);
        assert_eq!(texts(&answered), ["It says hello."]);
    }

    #[test]
    fn a_turn_with_a_summary_and_tool_work_starts_at_its_question() {
        let [asked_for, returned] = read_a_file();
        // The summary took the place of what came before the last turn
        // but one. The history is shorter than it was, and the turn left
        // four messages, not two.
        let history = [
            acton_ai::memory::summary_message("what was said before, in short"),
            Message::user("three"),
            Message::assistant("3"),
            Message::user("read it"),
            asked_for.clone(),
            returned.clone(),
            Message::assistant("It says hello."),
        ];

        let (asked, answered) = cut(&history, 9, 1).expect("the turn left something");
        assert_eq!(texts(&asked), ["read it"]);
        assert_eq!(
            answered,
            [asked_for, returned, Message::assistant("It says hello.")]
        );

        // Nothing the person said is left: nothing is this turn's.
        let only_a_summary = [acton_ai::memory::summary_message("in short")];
        assert_eq!(cut(&only_a_summary, 3, 1), None);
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
