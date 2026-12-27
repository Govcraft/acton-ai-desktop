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
use acton_ai::conversation::{Conversation, StreamToken, TurnOptions};
use acton_ai::instructions::{InForce, InForceNow, LookNow};
use acton_ai::memory::{CompactionRecord, MemoryNews, claims_a_change_it_did_not_make};
use acton_ai::messages::{Content, Message, MessageRole, Usage};
use acton_ai::record::{ContextAt, TurnEnding};
use acton_ai::secrets::Secrets;
use acton_ai::session::note::{AnsweredBy, Bill, Cost};
use acton_ai::session::turn::{Added, Attempt, Saved};
use acton_ai::stream::CollectedResponse;
use acton_ai::types::{MessageId, TurnId};
use acton_reactive::prelude::*;
use futures::future::{self, Either};
use runtime::sync::{oneshot, watch};

use super::command;
use super::keys::Keys;
use super::noted;
use super::state::{ChatView, EntryId, Finishing, Outcome, cut_off};
use crate::caps::{Books, Counted};
use crate::copies::Copies;
use crate::library::{Noted, OpenChat, TurnRecord};
use crate::memory::{Checked, Remembering};
use crate::mention::{Attached, Files, Unseen};
use crate::records::{Left, MadeWith, News, Recording};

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

/// The question went out with more than its text, or with less than the
/// person may think.
#[acton_message]
pub struct WentAlong {
    /// The answer row of the question.
    pub answer: EntryId,
    /// What went, and what did not.
    pub attached: Attached,
}

/// The turn has these messages, which the person sent while it ran. Said
/// at the end of a turn: the engine says so of each one as it goes in, but
/// a turn that is stopped right then may never get to that.
#[acton_message]
pub struct TookIn {
    /// The messages, by the engine's names for them.
    pub messages: Vec<MessageId>,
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
    /// What it sent the model. `None` when nothing was written down.
    pub context: Option<Arc<ContextAt>>,
    /// What there is to say of how it was asked.
    pub made_with: Option<Arc<MadeWith>>,
}

/// Something about the records of the chat's turns that the person should
/// know. Said after the turn ended: nobody waits for a record to be written.
#[acton_message]
pub struct OfTheRecords(pub News);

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

/// Whether the engine let go of a turn because it was cancelled, or because
/// the app is closing. By the engine's own account nothing went wrong.
fn was_let_go(error: &acton_ai::error::ActonAIError) -> bool {
    error.is_runtime_shutdown() || error.is_turn_cancelled()
}

/// How a turn ended, as its record says it.
fn ending_of(result: &Result<CollectedResponse, acton_ai::error::ActonAIError>) -> TurnEnding {
    match result {
        Ok(response) => TurnEnding::answered(response),
        Err(error) if was_let_go(error) => TurnEnding::Stopped,
        Err(error) => TurnEnding::Failed {
            why: error.to_string(),
        },
    }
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
                unseen: response.images_left_out.as_ref().and_then(Unseen::of),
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
        Err(error) if was_let_go(&error) => (Outcome::Stopped, Vec::new()),
        Err(error) => (
            Outcome::Failed {
                reason: error.to_string(),
                remedies: error.remedies().into(),
            },
            Vec::new(),
        ),
    }
}

/// The history as a turn found it.
#[derive(Clone, Debug)]
pub struct Before {
    /// How far it went.
    saved: Saved,
    /// The question at its end, when the turn is another try at it.
    again: Option<Again>,
}

/// Another try at a question.
#[derive(Clone, Debug)]
struct Again {
    question: Message,
    /// How many messages the person sent while the earlier tries ran. They
    /// stand after the question.
    earlier: usize,
}

impl Before {
    /// `history` as a turn finds it that asks `question`. `again` is
    /// whether the person asked for another try at it. It is one only
    /// where the question stands at the end with no answer: the engine
    /// then takes the message for the one that is there, and otherwise
    /// adds it like any other.
    ///
    /// `meanwhile` is what the person said while the last turn worked,
    /// which stands after its question and is no answer to it.
    #[must_use]
    pub fn found(
        history: &[Message],
        meanwhile: &[Message],
        question: impl Into<Content>,
        again: bool,
    ) -> Self {
        let saved = Saved::all_of(history);
        let question = Message::user(question);
        let again = (again && saved.awaits_answer(history, meanwhile, &question)).then(|| Again {
            question,
            earlier: meanwhile.len(),
        });
        Self { saved, again }
    }

    /// What the turn added to `history`, with the summaries it made.
    /// `None` for a turn that left nothing: one that was stopped before the
    /// engine had taken the question. Another try always leaves something,
    /// for how it ended is news about a question that is there.
    fn added(
        &self,
        history: &[Message],
        meanwhile: &[Message],
        compactions: &[CompactionRecord],
    ) -> Option<Added> {
        let attempt = match self.again {
            Some(_) => Attempt::Again,
            None => Attempt::First,
        };
        let added = self.saved.added(history, meanwhile, attempt, compactions);
        (self.again.is_some() || !added.is_empty()).then_some(added)
    }

    /// What the turn left, as the saved chats take it, with nothing in it
    /// that `secrets` knows. `None` for a turn that left nothing.
    ///
    /// `meanwhile` is what the person said while the model worked on the
    /// question, earlier tries at it included. `shown` is what the window
    /// showed of the turn, and what answered.
    #[must_use]
    pub fn left(
        &self,
        history: &[Message],
        meanwhile: &[Message],
        compactions: &[CompactionRecord],
        shown: Option<(Finishing, AnsweredBy)>,
        secrets: &Secrets,
    ) -> Option<TurnRecord> {
        let added = self.added(history, meanwhile, compactions)?;
        // The messages of two tries at a question read back as one answer,
        // so what each of them showed is kept in its own note.
        let read_back: &[Message] = match self.again {
            Some(_) => &[],
            None => &added.answered,
        };
        let note = shown.map(|(finishing, by)| Box::new(kept(&finishing, by, read_back, secrets)));
        let added = added.cleaned(secrets);
        Some(TurnRecord {
            // The store has the question of another try, unless the turn
            // before it could not be saved.
            asked: match &self.again {
                Some(again) => vec![secrets.clean(&again.question)],
                None => added.asked,
            },
            again: self.again.is_some(),
            earlier: self.again.as_ref().map_or(0, |again| again.earlier),
            compactions: added.compactions,
            answered: added.answered,
            note,
        })
    }
}

/// What the window showed of a turn, as it is kept with the turn.
///
/// `answered` are the messages the turn left after its question, as the
/// engine holds them. Everything `secrets` knows is taken out of the note
/// before anything in it is cut short: cut first, a key could end in the
/// middle and nothing would know the half that is left.
#[must_use]
pub fn kept(
    finishing: &Finishing,
    by: AnsweredBy,
    answered: &[Message],
    secrets: &Secrets,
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
            .cleaned(&|text| secrets.taken_out_of(text))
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
    keys: Option<&Keys>,
    before: &Before,
    compactions: Vec<CompactionRecord>,
    shown: Option<(Finishing, AnsweredBy)>,
) {
    let secrets = Keys::known(keys).await;
    let left = before.left(
        &conversation.history(),
        &conversation.added_while_it_worked(),
        &compactions,
        shown,
        &secrets,
    );
    if let Some(record) = left {
        saving
            .chat
            .turn_ended(Arc::clone(&saving.prompt), record)
            .await;
    }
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
    /// What reads the pictures the question names.
    pub pictures: Option<Files>,
    /// What writes down the requests the turn makes.
    pub recording: Option<Recording>,
    /// What has a copy made of each file the turn changes.
    pub copies: Option<Copies>,
    /// The keys and tokens to keep out of what is told and saved.
    pub keys: Option<Keys>,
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
    keys: Option<&Keys>,
) -> Option<Checked> {
    match news {
        Ok(news) => {
            let news = news?;
            command::noted(conversation, saving, keys, &news.text).await;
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

/// The question at the end of `history` that says `words` and has no answer
/// yet, as it was sent. Another try sends the same, with the pictures as
/// they were then: only so does the engine know it for the same question.
fn standing(history: &[Message], meanwhile: &[Message], words: &str) -> Option<Content> {
    let last = history
        .iter()
        .rfind(|message| message.role == MessageRole::User && message.text() == words)?;
    Saved::all_of(history)
        .awaits_answer(history, meanwhile, last)
        .then(|| last.content.clone())
}

/// The question as it is sent: what it says, with the pictures it names.
async fn prepared(asked: &Asked, conversation: &Conversation, session: &ActorHandle) -> Content {
    let words = asked.question.as_str();
    if asked.again
        && let Some(standing) = standing(
            &conversation.history(),
            &conversation.added_while_it_worked(),
            words,
        )
    {
        return standing;
    }
    // Only an `@` can name one.
    let Some(files) = asked.pictures.as_ref().filter(|_| words.contains('@')) else {
        return words.into();
    };
    let (content, attached) = files.prepare(words).await;
    // Said also when it is nothing: an earlier try may have said something.
    let answer = asked.answer.clone();
    session.send(WentAlong { answer, attached }).await;
    content
}

/// Has the turn that `options` are for keep a copy of each file it changes.
///
/// A turn goes on without. What it changed is then not known, and going back
/// says so.
async fn with_copies(options: TurnOptions, copies: Option<&Copies>, turn: &TurnId) -> TurnOptions {
    let Some(copies) = copies else {
        return options;
    };
    match copies.of_turn(turn).await {
        // The options have a copy of this for as long as the turn runs.
        Ok(files) => options.keep_files(&files),
        Err(why) => {
            tracing::warn!(%why, "no copies are made of the files this turn changes");
            options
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
    // Reading the pictures takes a moment at most, and stopping does not
    // cut it short: the question would stand in the history without them,
    // and another try would send it so.
    let question = prepared(&asked, &conversation, &session).await;
    let Asked {
        answer,
        question: words,
        again,
        stop,
        by,
        shown,
        memory,
        recording,
        copies,
        keys,
        ..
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
                if let Some(checked) =
                    tell_news(memory, news, &conversation, saving.as_ref(), keys.as_ref()).await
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
    let before = Before::found(
        &conversation.history(),
        &conversation.added_while_it_worked(),
        question.clone(),
        again,
    );
    let options = TurnOptions::new()
        .stream_to(&relay)
        // What the person sends while the model works goes in at its next
        // step. The session has the messages.
        .add_from(&session)
        // The picture a model refuses would be refused with every later
        // message too, so the answer is asked for without it.
        .leave_out_refused_images()
        .context_sources(sources.clone());
    let options = if again { options.again() } else { options };
    let recorded = match &recording {
        Some(recording) => Some(recording.begin(&words, &by.provider, sources).await),
        None => None,
    };
    let options = match &recorded {
        Some(recorded) => with_copies(recorded.on(options), copies.as_ref(), recorded.turn()).await,
        None => options,
    };
    let (ending, (outcome, compactions)) = {
        let turn = std::pin::pin!(conversation.send_with(question, options));
        match future::select(turn, hung_up).await {
            Either::Left((result, _)) => {
                let ending = ending_of(&result);
                let outcome = outcome_of(result, memory.is_some(), |usage| {
                    books.as_ref().map_or(Cost::NotShown, |books| {
                        books.cost(&by.provider, usage, &by.place)
                    })
                });
                (ending, outcome)
            }
            Either::Right(_) => (TurnEnding::Stopped, (Outcome::Stopped, Vec::new())),
        }
    };
    // Stopping the relay drains it, so every piece it accepted has reached
    // the session before the outcome does.
    if let Err(error) = relay.stop().await {
        tracing::warn!(%error, %answer, "the token relay did not stop cleanly");
    }
    // A turn that was stopped is still being put away by the conversation.
    // This is behind that in its line, so what is read of the conversation
    // from here on is what the turn left.
    if let Err(error) = conversation.sync().await {
        tracing::warn!(%error, "the conversation was read before the turn had settled");
    }
    let messages = conversation.ids_added_while_it_worked();
    if !messages.is_empty() {
        session.send(TookIn { messages }).await;
    }
    let left = match recorded {
        Some(recorded) => {
            let keeps_tool_work = conversation.keeps_tool_rounds();
            Some(recorded.over(ending, keeps_tool_work).await)
        }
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
        report(
            &conversation,
            saving,
            keys.as_ref(),
            &before,
            compactions,
            left,
        )
        .await;
    }
    let (context, made_with, written) = match left {
        Some(Left {
            sent,
            made_with,
            written,
        }) => (sent, made_with, Some(written)),
        None => (None, None, None),
    };
    session
        .send(TurnFinished {
            answer,
            outcome,
            counted,
            context,
            made_with,
        })
        .await;
    if let Some(guided) = &guided {
        guided.look_again().await;
    }
    // Last, because the disk may take its time.
    if let Some(written) = written
        && let Some(news) = written.news().await
    {
        session.send(OfTheRecords(news)).await;
    }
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
            &Secrets::new([token]),
        );
        let cut = noted.note.tools[0]
            .result
            .as_ref()
            .and_then(|result| result.output_clipped.as_ref())
            .expect("an output this long is kept as its start");
        assert!(!cut.head.contains(&token[..6]), "half a token was kept");
        assert!(cut.head.ends_with("[redac"));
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
            kept(&named, by(), &said, &Secrets::default())
                .engine_turn
                .as_deref(),
            Some("turn_a")
        );
        // Or the turn's own receipt has it.
        assert_eq!(
            kept(
                &finishing("ok", Some("turn_b")),
                by(),
                &said,
                &Secrets::default()
            )
            .engine_turn
            .as_deref(),
            Some("turn_b")
        );
        // A turn that was stopped before the engine named it has none.
        assert_eq!(
            kept(&finishing("ok", None), by(), &said, &Secrets::default()).engine_turn,
            None
        );
        assert_eq!(
            kept(&finishing("ok", Some("")), by(), &said, &Secrets::default()).engine_turn,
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
            matches!(
                &outcome,
                Outcome::Failed { reason, remedies }
                    if reason.contains("no route") && remedies.is_empty()
            ),
            "{outcome:?}"
        );
        assert!(summaries.is_empty());
    }

    #[test]
    fn a_turn_that_failed_names_the_steps_that_may_put_it_right() {
        use acton_ai::error::ActonAIError;
        use acton_ai::prelude::{BudgetScope, Remedy};

        let error = ActonAIError::budget_exceeded(BudgetScope::Total, 5_000_000, 5_200_000);
        let (outcome, _) = outcome_of(Err(error), false, |_: &Usage| Cost::NotShown);
        assert!(
            matches!(
                &outcome,
                Outcome::Failed { remedies, .. }
                    if matches!(&remedies[..], [Remedy::RaiseCap { setting }] if setting.join(".") == "budget.total_usd")
            ),
            "{outcome:?}"
        );
    }

    /// What a turn left that found `before` and ended with `history`.
    fn left(before: &Before, history: &[Message]) -> Option<TurnRecord> {
        before.left(history, &[], &[], None, &Secrets::default())
    }

    #[test]
    fn a_turn_leaves_its_question_and_what_came_back() {
        let mut history = vec![Message::user("one"), Message::assistant("1")];
        let before = Before::found(&history, &[], "two", false);
        // Stopped before the engine took it.
        assert_eq!(left(&before, &history), None);

        // Stopped before anything came back.
        history.push(Message::user("two"));
        let stopped = left(&before, &history).expect("the turn left something");
        assert_eq!(texts(&stopped.asked), ["two"]);
        assert!(stopped.answered.is_empty());

        history.push(Message::assistant("2"));
        let answered = left(&before, &history).expect("the turn left something");
        assert_eq!(texts(&answered.asked), ["two"]);
        assert_eq!(texts(&answered.answered), ["2"]);
        assert!(!answered.again);
    }

    fn picture() -> Content {
        let image = acton_ai::messages::Image::from_bytes("image/png", b"dots");
        Content::from("What is this?").image(image)
    }

    #[test]
    fn another_try_sends_the_question_that_stands_with_its_pictures() {
        let mut history = vec![Message::user("one"), Message::assistant("1")];
        assert_eq!(standing(&history, &[], "one"), None);
        history.push(Message::user(picture()));
        assert_eq!(standing(&history, &[], "What is this?"), Some(picture()));
        assert_eq!(standing(&history, &[], "one"), None);

        // It is the same question to the engine only with them.
        assert!(
            Before::found(&history, &[], picture(), true)
                .again
                .is_some()
        );
        let without = Before::found(&history, &[], "What is this?", true);
        assert!(without.again.is_none());

        // What the try before read with its tools does not answer it.
        history.extend(read_a_file());
        assert_eq!(standing(&history, &[], "What is this?"), Some(picture()));
        history.push(Message::assistant("A cat."));
        assert_eq!(standing(&history, &[], "What is this?"), None);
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
    fn another_try_leaves_its_question_and_only_what_came_back_this_time() {
        let mut history = vec![Message::user("read it")];
        history.extend(read_a_file());
        let before = Before::found(&history, &[], "read it", true);

        // It failed before anything came back. That is news all the same.
        let failed = left(&before, &history).expect("the try left something");
        assert!(failed.again);
        assert_eq!(texts(&failed.asked), ["read it"]);
        assert!(failed.answered.is_empty());

        history.push(Message::assistant("It says hello."));
        let answered = left(&before, &history).expect("the try left something");
        assert!(answered.again);
        assert_eq!(texts(&answered.answered), ["It says hello."]);
    }

    #[test]
    fn what_was_said_during_the_first_try_is_no_answer_to_the_question() {
        let mut history = vec![Message::user("read it"), Message::user("all of it")];
        let first = [Message::user("all of it")];
        let before = Before::found(&history, &first, "read it", true);
        assert_eq!(
            standing(&history, &first, "read it"),
            Some(Content::from("read it"))
        );

        let later = Message::user("and the end");
        history.extend([later.clone(), Message::assistant("It says hello.")]);
        let meanwhile = [first[0].clone(), later];
        let left = before
            .left(&history, &meanwhile, &[], None, &Secrets::default())
            .expect("the try left something");
        assert!(left.again);
        assert_eq!(left.earlier, 1);
        assert_eq!(texts(&left.asked), ["read it"]);
        assert_eq!(texts(&left.answered), ["and the end", "It says hello."]);
    }

    #[test]
    fn a_question_that_has_its_answer_is_asked_like_any_other() {
        let mut history = vec![Message::user("one"), Message::assistant("1")];
        let before = Before::found(&history, &[], "one", true);
        history.extend([Message::user("one"), Message::assistant("1 again")]);

        let asked = left(&before, &history).expect("the turn left something");
        assert!(!asked.again);
        assert_eq!(texts(&asked.asked), ["one"]);
        assert_eq!(texts(&asked.answered), ["1 again"]);
    }

    #[test]
    fn no_key_is_left_in_a_question_or_an_answer_also_on_another_try() {
        let key = "sk-made-up-0123456789";
        let secrets = Secrets::new([key]);
        let said = format!("is {key} good?");
        for again in [false, true] {
            let mut history = if again {
                vec![Message::user(&said)]
            } else {
                Vec::new()
            };
            let before = Before::found(&history, &[], said.as_str(), again);
            if !again {
                history.push(Message::user(&said));
            }
            history.push(Message::assistant(&said));

            let record = before
                .left(&history, &[], &[], None, &secrets)
                .expect("the turn left something");
            assert_eq!(record.again, again);
            assert_eq!(texts(&record.asked), ["is [redacted] good?"]);
            assert_eq!(texts(&record.answered), ["is [redacted] good?"]);
        }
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
