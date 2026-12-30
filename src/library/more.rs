//! What a saved chat holds more, or less, than the chat an engine had.
//!
//! A chat that goes from one engine to the next is let go of in between,
//! and nobody has it either while it could not be taken. Another window can
//! open it then and add to it. The engine's session takes what it finds in
//! the store for what was said before, so the next turn would be saved
//! behind turns this chat never saw.
//!
//! The rows of a chat that was read again have other names, and its texts
//! are without the setup's keys, so neither can be compared. A turn keeps
//! its name, which its note has, and what has no note is counted. So one
//! thing stays unseen: as many commands from there as were run here while
//! nothing could be saved, with no turn beside them.
//!
//! The other way round, a chat whose session failed for good can have asked
//! something that never got into the store: a message that waited, and that
//! the session took up when it was started again for the last time.

use std::collections::HashSet;
use std::sync::Arc;

use acton_ai::input::{MessageQueue, Waiting};
use acton_ai::session::row::{Added, Question, Row, RowId, What};
use acton_ai::session::view::View;
use acton_ai::types::TurnId;

/// Whether `kept`, the rows of a chat as the store has it, tell of
/// something that is not in `had`, the rows of the chat that goes on.
///
/// The other way round is no reason to stop: what was not saved so far is
/// saved with the next turn.
#[must_use]
pub fn holds_more(kept: &[Row], had: &[Row]) -> bool {
    let known: HashSet<&TurnId> = turns(had).collect();
    turns(kept).any(|turn| !known.contains(turn))
        || questions(kept) > questions(had)
        || commands(kept) > commands(had)
}

fn turns(rows: &[Row]) -> impl Iterator<Item = &TurnId> {
    rows.iter().filter_map(|row| match &row.what {
        What::Answer(answer) => answer.turn.as_ref(),
        _ => None,
    })
}

/// How many messages the person sent.
fn questions(rows: &[Row]) -> usize {
    asked(rows).count()
}

/// What the person sent, in order. One they added to a turn is a question of
/// its own when the turn has no note.
fn asked(rows: &[Row]) -> impl Iterator<Item = (Option<&RowId>, &Question)> {
    rows.iter().flat_map(|row| {
        let (question, answer) = match &row.what {
            What::Question(question) => (Some((Some(&row.id), question)), None),
            What::Answer(answer) => (None, Some(answer)),
            _ => (None, None),
        };
        let added = answer.into_iter().flat_map(|answer| added(&answer.added));
        question.into_iter().chain(added)
    })
}

fn added(added: &[Added]) -> impl Iterator<Item = (Option<&RowId>, &Question)> {
    added.iter().map(|added| (added.row.as_ref(), &added.said))
}

/// What waits when a chat whose session `failed` for good goes on from the
/// store, which has it as `kept`: what the person sent that is not there, and
/// then what waited behind that. All of it is held, because nobody knows what
/// became of the turn before.
#[must_use]
pub fn left_waiting(kept: &[Row], failed: &View) -> MessageQueue<RowId> {
    let running = failed.turn.iter().flat_map(|turn| added(&turn.added));
    let lost = asked(&failed.rows).chain(running).skip(questions(kept));
    let lost = lost.map(|(row, said)| {
        Waiting::new(row.cloned().unwrap_or_default(), Arc::clone(&said.text))
            .with_images(Arc::clone(&said.images))
            .with_skill(said.skill.clone())
    });
    let mut queue = MessageQueue::default();
    for message in lost.chain(failed.queue.waiting().iter().cloned()) {
        queue.push(message);
    }
    queue.carried().held()
}

fn commands(rows: &[Row]) -> usize {
    let ran = |row: &&Row| matches!(row.what, What::Command(_));
    rows.iter().filter(ran).count()
}

#[cfg(test)]
mod tests {
    use acton_ai::messages::Message;
    use acton_ai::session::row::{self, Command, Printed};
    use acton_ai::shell::Ending;

    use super::*;

    /// A chat of these questions, each answered in a turn without a note.
    fn chat(questions: &[&str]) -> Vec<Row> {
        let said: Vec<Message> = questions
            .iter()
            .flat_map(|asked| [Message::user(*asked), Message::assistant("Yes.")])
            .collect();
        row::rows(&said, &[]).to_vec()
    }

    /// The same chat, with its last answer from `turn`.
    fn noted(mut rows: Vec<Row>, turn: &TurnId) -> Vec<Row> {
        if let Some(What::Answer(answer)) = rows.last_mut().map(|row| &mut row.what) {
            std::sync::Arc::make_mut(answer).turn = Some(turn.clone());
        }
        rows
    }

    fn command() -> Row {
        let ending = Ending::Exited(Some(0));
        Row::new(What::Command(Command::new(
            "ls",
            Printed::default(),
            ending,
        )))
    }

    #[test]
    fn a_chat_that_was_only_read_again_holds_nothing_more() {
        let turn = TurnId::new();
        let had = noted(chat(&["one", "two"]), &turn);
        let kept = noted(chat(&["one", "two"]), &turn);
        assert!(!holds_more(&kept, &had));
        assert!(!holds_more(&[], &had));
        assert!(!holds_more(&[], &[]));
    }

    #[test]
    fn what_was_not_saved_here_is_nothing_the_store_has_more() {
        assert!(!holds_more(&chat(&["one"]), &chat(&["one", "two"])));
    }

    #[test]
    fn a_turn_nobody_here_saw_counts_however_many_there_are() {
        let ours = noted(chat(&["one", "two"]), &TurnId::new());
        let theirs = noted(chat(&["one", "two"]), &TurnId::new());
        assert!(holds_more(&theirs, &ours));
    }

    #[test]
    fn a_turn_that_was_saved_without_its_note_is_still_the_same_turn() {
        // A chat of its own gets the turns before it without their notes.
        let ours = noted(chat(&["one", "two"]), &TurnId::new());
        assert!(!holds_more(&chat(&["one", "two"]), &ours));
    }

    #[test]
    fn what_has_no_note_is_counted() {
        let had = chat(&["one"]);
        assert!(holds_more(&chat(&["one", "two"]), &had));
        let mut kept = had.clone();
        kept.push(command());
        assert!(holds_more(&kept, &had));
        assert!(!holds_more(&had, &kept));
    }

    /// The words that wait, in order.
    fn words(queue: &MessageQueue<RowId>) -> Vec<&str> {
        let waiting = queue.waiting().iter();
        waiting.map(|message| &*message.text).collect()
    }

    fn failed(rows: Vec<Row>, waits: &[&str]) -> View {
        let mut view = View::default();
        view.rows = rows.into();
        for text in waits {
            view.queue.push(Waiting::new(RowId::new(), *text));
        }
        view
    }

    #[test]
    fn what_waited_in_a_chat_that_failed_waits_again_and_is_held() {
        let queue = left_waiting(&chat(&["one"]), &failed(chat(&["one"]), &["two", "three"]));
        assert_eq!(words(&queue), ["two", "three"]);
        assert!(queue.is_held());
        assert!(queue.is_paused());
    }

    #[test]
    fn what_was_asked_and_never_saved_waits_before_the_rest() {
        let mut rows = chat(&["one"]);
        let asked = Row::new(What::Question(Question::new("two")));
        let id = asked.id.clone();
        rows.push(asked);
        let view = failed(rows, &["three"]);
        let queue = left_waiting(&chat(&["one"]), &view);
        assert_eq!(words(&queue), ["two", "three"]);
        assert_eq!(queue.waiting()[0].id, id);
        // The store has it once a tool of its turn was at work.
        let queue = left_waiting(&chat(&["one", "two"]), &view);
        assert_eq!(words(&queue), ["three"]);
    }

    #[test]
    fn nothing_waits_where_the_store_has_it_all() {
        let queue = left_waiting(&chat(&["one", "two"]), &failed(chat(&["one"]), &[]));
        assert!(queue.is_empty());
        assert!(!queue.is_paused());
    }
}
