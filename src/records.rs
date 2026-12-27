//! The record of each turn: what the model was sent, what its tools did,
//! and how it ended.
//!
//! The engine writes the records ([`TurnRecords`]), as it does for the
//! `acton-ai` command, and removes the oldest once they take more room than
//! the setup gives them. They are in a folder beside the saved chats, under
//! the name of the conversation a chat is saved as, and go when the chat is
//! deleted ([`crate::library`]). A record holds what was said and what was
//! in the person's files, so only their owner can read them and no tool
//! reaches their folder.
//!
//! What the window shows of a turn's requests is read from its record
//! ([`ContextAt`]). So a turn whose record is not kept has one all the
//! same, in memory and for as long as the turn runs: in a chat that is not
//! saved, under a setup that wants no records, and when the engine could
//! not begin one. In the last case the person is told ([`News`]).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::audit::ContextSource;
use acton_ai::conversation::TurnOptions;
use acton_ai::prelude::ActonAI;
use acton_ai::record::{
    ContextAt, ContextSent, KeepConversation, LetGo, MemoryUse, ReadContext, RecordKept, RunRecord,
    RunRecorder, Setup, SetupChange, TurnBegan, TurnEnding, TurnOver, TurnRecords, WhenKept,
};
use acton_ai::types::TurnId;
use acton_reactive::prelude::*;

use crate::library::OpenChat;

/// How long the engine gets to begin a record, to say what one holds and to
/// write it. A question waits for the first, and a window that closes for
/// the last, so neither may take long. A write that takes longer goes on,
/// and only the word about it is missed.
const WAIT: Duration = Duration::from_secs(5);

/// Something about the records that the person should know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// The last turn's record was not kept, and why.
    NotKept(Arc<str>),
    /// Older records were removed to make room.
    Removed {
        /// How many.
        records: usize,
        /// How many bytes they took.
        bytes: u64,
        /// The most all records may take, in MB.
        limit_mb: u64,
    },
}

impl News {
    /// What the engine's word about a written record means for the person.
    /// `None` when it was kept and nothing had to go for it.
    fn of(kept: &RecordKept, limit_mb: u64) -> Option<Self> {
        match &kept.result {
            Err(error) => Some(Self::NotKept(Arc::from(error.to_string()))),
            Ok(_) if kept.removed == 0 => None,
            Ok(_) => Some(Self::Removed {
                records: kept.removed,
                bytes: kept.removed_bytes,
                limit_mb,
            }),
        }
    }
}

/// What there is to say of how a turn was asked, beside its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MadeWith {
    /// What is not as it was in the turn before.
    pub change: Option<SetupChange>,
    /// The setups of the providers that took over during the turn.
    pub took_over: Vec<Setup>,
}

impl MadeWith {
    /// Of a turn made with `setups`, the provider it asked first and then
    /// any that took over. `earlier` is the setup of the turn before, where
    /// one is known. `None` when there is nothing to say.
    fn of(earlier: Option<&Setup>, setups: &[Setup]) -> Option<Self> {
        let (first, others) = setups.split_first()?;
        let change = earlier.and_then(|earlier| first.change_from(earlier));
        (change.is_some() || !others.is_empty()).then(|| Self {
            change,
            took_over: others.to_vec(),
        })
    }
}

/// What a turn that is over leaves.
#[derive(Debug)]
pub struct Left {
    /// What it sent the model. `None` when nothing was written down.
    pub sent: Option<Arc<ContextAt>>,
    /// What there is to say of how it was asked. Only a record that is kept
    /// says so, because it is held against the one before it.
    pub made_with: Option<Arc<MadeWith>>,
    /// The record, on its way to the disk.
    pub written: Written,
}

/// What a chat's records say of the chat.
#[derive(Clone, Debug)]
pub struct About {
    /// The folder its tools work in, or the one the app runs in.
    pub workspace: PathBuf,
    /// What the model was told of the project's memory.
    pub memory: Option<MemoryUse>,
    /// Whether later turns are sent the tool work of earlier ones.
    pub keeps_tool_work: bool,
}

/// An engine that is asked to write down what its turns send.
#[derive(Clone, Debug)]
pub struct Recording {
    ai: ActonAI,
    keeping: Option<Keeping>,
}

/// Where the records of a chat are kept.
#[derive(Clone, Debug)]
struct Keeping {
    records: ActorHandle,
    /// Held for as long as its records may be written, so that no other
    /// window deletes the chat and leaves the last of them behind.
    chat: OpenChat,
    /// The most all records may take, in MB. 0 for no limit.
    limit_mb: u64,
}

impl Recording {
    /// For the turns of this engine, each in memory while it runs.
    #[must_use]
    pub fn in_memory(ai: &ActonAI) -> Self {
        Self {
            ai: ai.clone(),
            keeping: None,
        }
    }

    /// For the turns of this engine, each kept with the others of `chat`.
    ///
    /// `limit_mb` is the most all records may take, 0 for no limit. `None`
    /// keeps none, and neither does a chat that is saved nowhere.
    pub async fn kept(
        ai: &ActonAI,
        chat: Option<&OpenChat>,
        limit_mb: Option<u64>,
        about: About,
    ) -> Self {
        let place = chat.and_then(|chat| Some((chat, chat.records()?)));
        let (Some((chat, place)), Some(limit_mb)) = (place, limit_mb) else {
            return Self::in_memory(ai);
        };
        let records = TurnRecords::start(ai, place.with_limit_mb(limit_mb)).await;
        let keep = KeepConversation::new(chat.conversation().clone(), about.workspace)
            .in_session(chat.id().to_string())
            .told(about.memory)
            .keeps_tool_history(about.keeps_tool_work);
        // Where this goes wrong each turn finds that its chat is not kept,
        // and says so.
        if let Err(error) = records.ask_with_timeout(keep, WAIT).await {
            tracing::warn!(%error, "the records of the chat's turns are not kept");
        }
        Self {
            ai: ai.clone(),
            keeping: Some(Keeping {
                records,
                chat: chat.clone(),
                limit_mb,
            }),
        }
    }

    /// Begins the record of one turn, before its first request.
    ///
    /// `message` is what the person wrote, `provider` is the one that is
    /// asked, and `sources` are the files that steer the model in it.
    pub async fn begin(
        &self,
        message: &str,
        provider: &str,
        sources: Vec<ContextSource>,
    ) -> Recorded {
        let turn = TurnId::new();
        let mut news = None;
        if let Some(keeping) = &self.keeping {
            let began = TurnBegan::new(keeping.chat.conversation().clone(), turn.clone(), message)
                .asking((!provider.is_empty()).then(|| provider.to_owned()))
                .context_sources(sources);
            match keeping.begin(began).await {
                Ok(recorder) => {
                    return Recorded {
                        turn,
                        recorder,
                        keeping: Some(keeping.clone()),
                        news,
                    };
                }
                Err(why) => {
                    tracing::warn!(%why, "a turn's record is not kept");
                    news = Some(News::NotKept(why));
                }
            }
        }
        Recorded {
            turn,
            recorder: self.ai.record_run().await,
            keeping: None,
            news,
        }
    }

    /// Whether the turns of this chat leave a record.
    #[must_use]
    pub const fn is_kept(&self) -> bool {
        self.keeping.is_some()
    }

    /// What `turn` sent the model, or the last turn on record, and the turns
    /// beside it. The turn that runs is none of them. `None` when no turn is
    /// on record, and in a chat whose turns leave no record.
    ///
    /// # Errors
    ///
    /// Says why when the engine does not answer. A record that is gone or
    /// cannot be read is an answer.
    pub async fn read(&self, turn: Option<TurnId>) -> Result<Option<ContextAt>, Arc<str>> {
        let Some(Keeping { records, chat, .. }) = &self.keeping else {
            return Ok(None);
        };
        let conversation = chat.conversation().clone();
        let read = match turn {
            Some(turn) => ReadContext::of(conversation, turn),
            None => ReadContext::last(conversation),
        };
        records
            .ask_with_timeout(read, WAIT)
            .await
            .map(|read| read.at)
            .map_err(|error| {
                tracing::warn!(%error, "it is not known what a turn sent");
                Arc::from(error.to_string())
            })
    }

    /// Lets go of the chat once the last of its records is written, for the
    /// engine that is about to stop. No turn of it runs any more.
    pub async fn let_go(self) {
        let Some(Keeping { records, chat, .. }) = self.keeping else {
            return;
        };
        let let_go = LetGo::new(chat.conversation().clone());
        if let Err(error) = records.ask_with_timeout(let_go, WAIT).await {
            tracing::warn!(%error, "the last record of a chat may not be whole");
        }
    }
}

impl Keeping {
    /// The recorder of a turn, or why its record is not kept.
    async fn begin(&self, began: TurnBegan) -> Result<RunRecorder, Arc<str>> {
        self.records
            .ask_with_timeout(began, WAIT)
            .await
            .map_err(|error| Arc::from(error.to_string()))?
            .recorder
            .map_err(|error| Arc::from(error.to_string()))
    }

    /// What the record of a turn holds, which is known before it is
    /// written.
    async fn over(
        &self,
        turn: &TurnId,
        ending: TurnEnding,
    ) -> Result<(Arc<RunRecord>, Option<MadeWith>), String> {
        let over = TurnOver::new(self.chat.conversation().clone(), turn.clone(), ending);
        self.records
            .ask_with_timeout(over, WAIT)
            .await
            .map_err(|error| error.to_string())?
            .result
            .map(|kept| {
                let made_with = MadeWith::of(kept.earlier_setup.as_ref(), &kept.receipt.setups);
                (kept.record, made_with)
            })
            .map_err(|error| error.to_string())
    }
}

/// The record of one turn, while the turn runs.
#[derive(Debug)]
pub struct Recorded {
    turn: TurnId,
    recorder: RunRecorder,
    /// Where the record is kept. `None` for one in memory.
    keeping: Option<Keeping>,
    /// Why the record is not kept, where it should have been.
    news: Option<News>,
}

impl Recorded {
    /// The engine's name for the turn.
    #[must_use]
    pub const fn turn(&self) -> &TurnId {
        &self.turn
    }

    /// The options of the turn it is the record of.
    #[must_use]
    pub fn on(&self, options: TurnOptions) -> TurnOptions {
        options.turn_id(self.turn.clone()).record(&self.recorder)
    }

    /// Ends the record of a turn that is over and has settled in its
    /// conversation. Says what it leaves.
    ///
    /// `keeps_tool_work` is whether the chat gives a turn the tool work of
    /// the turns before it.
    pub async fn over(self, ending: TurnEnding, keeps_tool_work: bool) -> Left {
        let Self {
            turn,
            recorder,
            keeping,
            news,
        } = self;
        let record = match &keeping {
            Some(keeping) => keeping.over(&turn, ending).await,
            None => recorder
                .finish()
                .await
                .map(|record| (Arc::new(record), None))
                .map_err(|error| error.to_string()),
        };
        let (sent, made_with) = match record {
            Ok((record, made_with)) => (
                Some(sent(&turn, &record, keeps_tool_work)),
                made_with.map(Arc::new),
            ),
            Err(why) => {
                tracing::warn!(%why, "what the model was sent is not known");
                (None, None)
            }
        };
        let written = Written {
            turn,
            keeping,
            news,
        };
        Left {
            sent,
            made_with,
            written,
        }
    }
}

/// What a turn sent, from its record.
///
/// A record in memory does not say whether the chat keeps its tool work,
/// and without it the engine goes by whether there is any.
fn sent(turn: &TurnId, record: &RunRecord, keeps_tool_work: bool) -> Arc<ContextAt> {
    let mut at = ContextAt::of(turn, record);
    if let (true, ContextSent::Request(figures)) = (keeps_tool_work, &mut at.sent) {
        figures.lost.turns_without_tool_work = 0;
    }
    Arc::new(at)
}

/// The record of a turn that is over, on its way to the disk.
#[derive(Debug)]
pub struct Written {
    turn: TurnId,
    keeping: Option<Keeping>,
    news: Option<News>,
}

impl Written {
    /// Waits until the record is on the disk, and says what the person
    /// should know about it.
    pub async fn news(self) -> Option<News> {
        let Some(keeping) = self.keeping else {
            return self.news;
        };
        let when = WhenKept::new(keeping.chat.conversation().clone(), self.turn);
        match keeping.records.ask_with_timeout(when, WAIT).await {
            Ok(kept) => News::of(&kept, keeping.limit_mb),
            Err(error) => {
                tracing::warn!(%error, "it is not known whether a turn's record was kept");
                None
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// What `turn` sent in a turn that asked the model once.
    pub(crate) fn sent_in(turn: &TurnId) -> Arc<ContextAt> {
        sent(turn, &asked(&[("local", "model-a")]), false)
    }

    /// What there is to say of a turn that asked these providers for these
    /// models, after one that asked `local` for `model-a`.
    pub(crate) fn made_with(asked_for: &[(&str, &str)]) -> Option<MadeWith> {
        let before = Setup::of_record(&asked(&[("local", "model-a")]));
        MadeWith::of(before.first(), &Setup::of_record(&asked(asked_for)))
    }

    /// The record of a turn that asked these providers for these models.
    fn asked(asked_for: &[(&str, &str)]) -> RunRecord {
        let usage = serde_json::to_value(acton_ai::messages::Usage::default()).expect("a usage");
        let rounds: Vec<serde_json::Value> = asked_for
            .iter()
            .map(|(provider, model)| round(provider, model, &usage))
            .collect();
        serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "started_at": "2026-12-26T00:00:00Z",
            "finished_at": "2026-12-26T00:00:00Z",
            "duration_ms": 5,
            "usage": usage,
            "cost": null,
            "tools": [],
            "messages": [],
            "rounds": rounds,
            "tool_calls": [],
        }))
        .expect("a record")
    }

    fn round(provider: &str, model: &str, usage: &serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "index": 0,
            "turn_id": "turn",
            "correlation_id": "request",
            "provider": provider,
            "model": model,
            "dispatch": 1,
            "started_at": "2026-12-26T00:00:00Z",
            "finished_at": "2026-12-26T00:00:00Z",
            "duration_ms": 5,
            "messages_carried": 0,
            "messages_added": [{"role": "user", "content": "one"}],
            "tools": [],
            "tool_choice": null,
            "text": "",
            "tool_calls": [],
            "stop_reason": null,
            "usage": usage,
            "cost": null,
            "error": null,
        })
    }

    #[test]
    fn only_a_turn_that_was_asked_another_way_has_something_to_say() {
        assert_eq!(made_with(&[("local", "model-a")]), None);
        assert_eq!(made_with(&[]), None);
        let first = Setup::of_record(&asked(&[("local", "model-a")]));
        assert_eq!(MadeWith::of(None, &first), None);

        let other = made_with(&[("local", "model-b")]).expect("another model");
        assert!(other.change.is_some());
        assert!(other.took_over.is_empty());

        let helped = made_with(&[("local", "model-a"), ("backup", "model-c")]);
        let helped = helped.expect("another provider took over");
        assert_eq!(helped.change, None);
        assert_eq!(helped.took_over.len(), 1);
    }
}
