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
//! The engine's session of the chat has each of them written
//! ([`acton_ai::session`]). What is here starts the records for it, reads
//! them for the window ([`ContextAt`]) and says what the person should know
//! about them ([`News`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::prelude::ActonAI;
use acton_ai::record::{
    ContextAt, KeepConversation, ListRecords, MemoryUse, ReadContext, RecordKept, Setup,
    SetupChange, TurnReceipt, TurnRecords, WhenKept,
};
use acton_ai::types::{ConversationId, TurnId};
use acton_reactive::prelude::*;

use crate::checks::runs::{LaunchedWith, Shelf};
use crate::checks::{Checker, Desk};
use crate::library::OpenChat;

/// How long the engine gets to say what a record holds and that one is
/// written. A write that takes longer goes on, and only the word about it is
/// missed.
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

/// What a turn sent, and where that is on record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnRecord {
    /// The turn, what it sent, and the turns to go to from it.
    pub at: ContextAt,
    /// The file. `None` for a turn that has none.
    pub file: Option<Arc<Path>>,
}

/// What became of the record of a turn that ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// Where it is, when it was kept.
    pub file: Option<Arc<Path>>,
    /// What the person should know about it.
    pub news: Option<News>,
}

/// What there is to say of how a turn was asked, beside its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MadeWith {
    /// What is not as it was in the turn before.
    pub change: Option<SetupChange>,
    /// The setups of the providers that answered a part of the turn after the
    /// one it asked first.
    pub took_over: Vec<Setup>,
}

impl MadeWith {
    /// Of the turn with this `receipt`. `earlier` is the setup of the turn
    /// before, where one is known. `None` when there is nothing to say.
    ///
    /// Where another provider answered for the one that was asked, in this
    /// turn or the one before (`had_stand_in`), the person has been told
    /// so. That the setups are of two providers is no change they made.
    ///
    /// A provider that was asked and gave no answer has no part in it.
    pub(crate) fn of(
        earlier: Option<&Setup>,
        receipt: &TurnReceipt,
        had_stand_in: bool,
    ) -> Option<Self> {
        let (first, others) = receipt.setups.split_first()?;
        let change = earlier
            .filter(|earlier| !had_stand_in || earlier.provider() == first.provider())
            .and_then(|earlier| first.change_from(earlier));
        let answered: BTreeSet<&str> = receipt
            .answered_by
            .iter()
            .map(|by| by.provider.as_str())
            .collect();
        let took_over: Vec<_> = others
            .iter()
            .filter(|setup| answered.len() > 1 && answered.contains(setup.provider()))
            .cloned()
            .collect();
        (change.is_some() || !took_over.is_empty()).then_some(Self { change, took_over })
    }
}

/// What a chat's records say of the chat.
#[derive(Clone, Debug)]
pub struct About {
    /// The folder its tools work in, or the one the app runs in.
    pub workspace: PathBuf,
    /// What the model was told of the project's memory.
    pub memory: Option<MemoryUse>,
}

/// The engine's actor that writes the records, for the chat of this engine.
#[derive(Clone, Debug)]
pub struct Keeper {
    records: ActorHandle,
    /// The most all records may take, in MB. 0 for no limit.
    limit_mb: u64,
    about: About,
    /// Who keeps a turn as a case, out of its record.
    cases: Desk,
}

impl Keeper {
    /// Starts it for the turns of this engine.
    ///
    /// `limit_mb` is the most all records may take, 0 for no limit. `None`
    /// keeps none, and neither does a chat that is saved nowhere. A model
    /// proposes checks for a turn only where `suggests` says so. A turn that
    /// is run again is launched `with` what this engine was.
    pub async fn start(
        ai: &ActonAI,
        chat: Option<&OpenChat>,
        limit_mb: Option<u64>,
        about: About,
        suggests: bool,
        with: LaunchedWith,
    ) -> Option<Self> {
        let chat = chat?;
        let place = chat.records()?;
        let limit_mb = limit_mb?;
        let shelf = Shelf {
            folder: chat.runs()?,
            limit_mb,
        };
        let records = TurnRecords::start(ai, place.with_limit_mb(limit_mb)).await;
        let cases = Desk::start(ai, &records, &about.workspace, suggests, with, shelf).await;
        Some(Self {
            records,
            limit_mb,
            about,
            cases,
        })
    }

    /// Has the turns of `chat` kept under `conversation`, which is what the
    /// chat is saved as. `keeps_tool_work` says whether later turns are sent
    /// the tool work of earlier ones.
    pub async fn of(
        &self,
        chat: &OpenChat,
        conversation: &ConversationId,
        keeps_tool_work: bool,
    ) -> Recording {
        let About { workspace, memory } = self.about.clone();
        let keep = KeepConversation::new(conversation.clone(), workspace)
            .in_session(chat.id().to_string())
            .told(memory)
            .keeps_tool_history(keeps_tool_work);
        // Where this goes wrong each turn finds that its chat is not kept,
        // and says so.
        if let Err(error) = self.records.ask_with_timeout(keep, WAIT).await {
            tracing::warn!(%error, "the records of the chat's turns are not kept");
        }
        Recording {
            keeping: Some(Keeping {
                records: self.records.clone(),
                conversation: conversation.clone(),
                limit_mb: self.limit_mb,
                checker: self.cases.of(conversation),
            }),
        }
    }
}

/// The records of one chat's turns, for whoever reads them.
#[derive(Clone, Debug, Default)]
pub struct Recording {
    keeping: Option<Keeping>,
}

/// Where the records of a chat are kept.
#[derive(Clone, Debug)]
struct Keeping {
    records: ActorHandle,
    /// The conversation the chat is saved as.
    conversation: ConversationId,
    /// The most all records may take, in MB. 0 for no limit.
    limit_mb: u64,
    checker: Checker,
}

impl Recording {
    /// Who holds the chat's turns to checks. `None` where no records are
    /// kept: a turn is checked by its record.
    #[must_use]
    pub fn checker(&self) -> Option<&Checker> {
        self.keeping.as_ref().map(|keeping| &keeping.checker)
    }

    /// The engine's actor that writes them, for the session of the chat.
    /// `None` where none are kept.
    #[must_use]
    pub fn records(&self) -> Option<&ActorHandle> {
        self.keeping.as_ref().map(|keeping| &keeping.records)
    }

    /// Whether the turns of this chat leave a record.
    #[must_use]
    pub const fn is_kept(&self) -> bool {
        self.keeping.is_some()
    }

    /// What `turn` sent the model, or the last turn on record, the turns
    /// beside it, and where its record is. The turn that runs is none of them. `None` when no turn is
    /// on record, and in a chat whose turns leave no record.
    ///
    /// # Errors
    ///
    /// Says why when the engine does not answer. A record that is gone or
    /// cannot be read is an answer.
    pub async fn read(&self, turn: Option<TurnId>) -> Result<Option<OnRecord>, Arc<str>> {
        let Some(keeping) = &self.keeping else {
            return Ok(None);
        };
        let conversation = keeping.conversation.clone();
        let read = match turn {
            Some(turn) => ReadContext::of(conversation, turn),
            None => ReadContext::last(conversation),
        };
        let read = keeping.records.ask_with_timeout(read, WAIT).await;
        let read = read.map_err(|error| {
            tracing::warn!(%error, "it is not known what a turn sent");
            Arc::from(error.to_string())
        })?;
        let Some(at) = read.at else {
            return Ok(None);
        };
        let file = keeping.file_of(&at.turn).await;
        Ok(Some(OnRecord { at, file }))
    }

    /// Waits until the record of `turn`, the last one, is on the disk, and
    /// says where it is and what the person should know about it. `None`
    /// when the engine does not say, and in a chat whose turns leave no
    /// record.
    pub async fn written(&self, turn: TurnId) -> Option<Written> {
        self.keeping.as_ref()?.written(turn).await
    }
}

impl Keeping {
    /// The file with the record of `turn`, when there is one.
    async fn file_of(&self, turn: &TurnId) -> Option<Arc<Path>> {
        let list = ListRecords::new(self.conversation.clone());
        match self.records.ask_with_timeout(list, WAIT).await {
            Ok(listed) => listed
                .records
                .into_iter()
                .find(|record| record.turn == *turn)
                .map(|record| Arc::from(record.file)),
            Err(error) => {
                tracing::warn!(%error, "it is not known where a turn's record is");
                None
            }
        }
    }

    /// Waits until the record of `turn` is on the disk.
    async fn written(&self, turn: TurnId) -> Option<Written> {
        let when = WhenKept::new(self.conversation.clone(), turn);
        match self.records.ask_with_timeout(when, WAIT).await {
            Ok(kept) => Some(Written {
                news: News::of(&kept, self.limit_mb),
                file: kept.result.ok().flatten().map(Arc::from),
            }),
            Err(error) => {
                tracing::warn!(%error, "it is not known whether a turn's record was kept");
                None
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use acton_ai::record::RunRecord;

    use super::*;

    /// What `turn` sent in a turn that asked the model once.
    pub(crate) fn sent_in(turn: &TurnId) -> Arc<ContextAt> {
        Arc::new(ContextAt::of(turn, &asked(&[("local", "model-a")])))
    }

    /// What there is to say of a turn that asked these providers for these
    /// models, after one that asked `local` for `model-a`.
    pub(crate) fn made_with(asked_for: &[(&str, &str)]) -> Option<MadeWith> {
        after_model_a(&asked(asked_for), false)
    }

    fn after_model_a(record: &RunRecord, had_stand_in: bool) -> Option<MadeWith> {
        let before = Setup::of_record(&asked(&[("local", "model-a")]));
        MadeWith::of(before.first(), &receipt(record), had_stand_in)
    }

    fn receipt(record: &RunRecord) -> TurnReceipt {
        TurnReceipt::of(&TurnId::new(), record)
    }

    /// The record of a turn that asked these providers for these models.
    pub(crate) fn asked(asked_for: &[(&str, &str)]) -> RunRecord {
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
        let first = receipt(&asked(&[("local", "model-a")]));
        assert_eq!(MadeWith::of(None, &first, false), None);

        let other = made_with(&[("local", "model-b")]).expect("another model");
        assert!(other.change.is_some());
        assert!(other.took_over.is_empty());

        let helped = made_with(&[("local", "model-a"), ("backup", "model-c")]);
        let helped = helped.expect("another provider took over");
        assert_eq!(helped.change, None);
        assert_eq!(helped.took_over.len(), 1);
    }

    #[test]
    fn a_provider_that_answered_for_another_is_no_changed_setup() {
        // The one that was asked is left alone, so only the other is on
        // record, and in the next turn it is the other way round.
        let other = asked(&[("backup", "model-c")]);
        assert_eq!(after_model_a(&other, true), None);
        let changed = after_model_a(&other, false).expect("the person changed it");
        assert!(changed.change.is_some());
        // What did change in the setup of the same provider is still said.
        let same = after_model_a(&asked(&[("local", "model-b")]), true);
        assert!(same.is_some_and(|same| same.change.is_some()));
    }

    #[test]
    fn a_provider_has_a_part_in_a_turn_only_by_answering() {
        let mut record = asked(&[("local", "model-a"), ("backup", "model-c")]);
        record.rounds[0].error = Some("it is down".to_owned());
        assert_eq!(receipt(&record).setups.len(), 2);
        assert_eq!(after_model_a(&record, true), None);
    }
}
