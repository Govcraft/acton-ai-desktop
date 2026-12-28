//! What the note of a turn holds, as the window shows it.
//!
//! The engine keeps a note with each turn of a chat
//! ([`acton_ai::session::note`]) and gives it back with the turn's row,
//! whether the turn has just ended or the chat was opened again. What a note
//! was too long to hold is marked as shortened there, and stays so here.

use std::sync::Arc;
use std::time::Duration;

use acton_ai::approval::refusal;
use acton_ai::policy::Refused;
use acton_ai::session::note;
use acton_ai::types::TurnId;
use serde_json::Value;

use super::state::Receipt;
use super::tools::{Consent, Progress, Shortened, ToolCall};

/// What stands under the start of an answer when the rest of it was not
/// kept and no message holds it.
pub(super) const CUT_SHORT: &str = "\n\n[The rest of this answer was not saved with the chat.]";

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
        (_, Some(Refused::Other)) if waited_for_a_plan(tool) => Consent::WaitsForPlan,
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

/// Whether a refused call was one that changes something before the person
/// had agreed to a plan. The engine says so in what the model was told.
fn waited_for_a_plan(tool: &note::Tool) -> bool {
    let result = tool.result.as_ref();
    result.is_some_and(|result| refusal::is_plan_first(&result.summary))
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
        agent: None,
    }
}

/// A call an agent made while it worked for a turn, which the person was
/// asked about. `text` is what that turn has written.
pub(super) fn agents_call(call: &note::AgentCall, text: &str) -> ToolCall {
    ToolCall {
        agent: Some(Arc::from(call.agent.as_str())),
        ..restored_call(&call.tool, text)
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
        at_least: None,
        agents: took.agents,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_call_is_never_placed_past_the_text_or_inside_a_character() {
        let at = |at: usize| {
            let mut tool = note::Tool::new("a", "bash", Value::Null, note::Consent::NotAsked);
            tool.at = at;
            restored_call(&tool, "né").at
        };
        assert_eq!([at(0), at(1), at(2), at(4_000)], [0, 1, 1, 3]);
    }

    #[test]
    fn a_call_that_came_before_the_plan_is_told_from_one_that_failed() {
        let came = |summary: String, why: Option<Refused>| {
            let mut tool = note::Tool::new("a", "bash", json!({}), note::Consent::NotAsked);
            tool.result = Some(note::Returned::new(false, summary));
            tool.refused = why;
            restored_call(&tool, "").consent
        };
        let waits = || refusal::plan_first("bash");
        assert_eq!(came(waits(), Some(Refused::Other)), Consent::WaitsForPlan);
        let by_a_rule = came("bash is not allowed".to_owned(), Some(Refused::Other));
        assert_eq!(by_a_rule, Consent::NotAsked);
        // A tool that ran can say the same words.
        assert_eq!(came(waits(), None), Consent::NotAsked);
    }

    #[test]
    fn the_words_of_a_no_come_back_and_an_older_no_has_none() {
        let mut tool = note::Tool::new("a", "bash", json!({}), note::Consent::Declined);
        assert_eq!(
            restored_call(&tool, "").consent,
            Consent::Declined { words: None }
        );
        tool = tool.refused(Refused::Declined {
            words: Some("use fd".to_owned()),
        });
        let call = restored_call(&tool, "");
        let words = Some(Arc::from("use fd"));
        assert_eq!(call.consent, Consent::Declined { words });
        assert_eq!(call.progress, Progress::Unfinished);
    }
}
