//! What a window is shown of the agents.
//!
//! Pure: the actor feeds it what happened and carries out what it asks for.

use std::sync::Arc;

use acton_ai::agents::{AgentChangeError, AgentFile, AgentList, FoundAgent, SaveAgentTo};
use acton_ai::agreements::{Answer, FileShown};
use acton_ai::instructions::Standing;

use super::id::ChangeId;

/// How many outcomes stay to be read. A window asks for one change at a
/// time, and an engine has few windows.
const KEPT: usize = 16;

/// A change the person asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Save this text as an agent's file.
    Save {
        /// Where to.
        to: SaveAgentTo,
        /// All of the file's text.
        text: Arc<str>,
    },
    /// Delete the file, as the person was shown it.
    Remove(FileShown),
    /// Keep what the person said about a file, as they were shown it.
    Answer(FileShown, Answer),
}

/// What came of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The file says this now.
    Saved(Box<FoundAgent>),
    /// The file is gone.
    Removed,
    /// The answer counts from now on.
    Answered(Answer),
    /// Nothing was changed.
    NotChanged(AgentChangeError),
    /// The answer does not count, for this reason in the engine's words.
    NotAnswered(Arc<str>),
    /// The engine did not say. The list says whether it was done.
    Unknown,
}

/// Everything there is to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentsView {
    /// The agents. `None` until the folders were looked at.
    pub list: Option<Arc<AgentList>>,
    /// Why the last look came to nothing.
    pub trouble: Option<Arc<str>>,
    /// What came of the latest changes, the newest last.
    came: Vec<(ChangeId, Outcome)>,
}

impl AgentsView {
    /// What came of the change `id`. `None` while it is under way.
    #[must_use]
    pub fn came_of(&self, id: &ChangeId) -> Option<&Outcome> {
        let mut came = self.came.iter().rev();
        came.find(|(which, _)| which == id).map(|(_, came)| came)
    }

    /// The agent `name`, whether or not it may be used yet.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&FoundAgent> {
        let mut all = self.list.as_deref()?.iter();
        all.find(|found| found.agent.name == name)
    }
}

/// What has become of the file of the agent a chat runs as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Now<'a> {
    /// It is what the chat took, as far as anybody knows.
    Same,
    /// It says something else, and can be taken as it is.
    Another(&'a FoundAgent),
    /// It says something else, and waits for the person's word first.
    Asks(&'a FoundAgent),
    /// It says something else, and the person said to leave that out.
    LeftOut(&'a FoundAgent),
    /// It isn't there any more, or can't be read.
    Gone,
}

/// What has become of the file of `kept`, by the agents there are.
#[must_use]
pub fn now<'a>(kept: &AgentFile, list: Option<&'a AgentList>) -> Now<'a> {
    let Some(list) = list else {
        return Now::Same;
    };
    match list.changed_since(kept) {
        Some(found) if found.standing.in_force() => Now::Another(found),
        Some(found) if found.standing == Standing::Answered(Answer::LeaveOut) => {
            Now::LeftOut(found)
        }
        Some(found) => Now::Asks(found),
        None if list.iter().any(|found| found.agent.name == kept.name) => Now::Same,
        None => Now::Gone,
    }
}

/// Something that happened.
#[derive(Clone, Debug)]
pub enum Event {
    /// The person is about to see the agents.
    Opened,
    /// The person asks for a change.
    Asked(ChangeId, Change),
    /// The folders were looked at, or why not.
    Looked(Result<Arc<AgentList>, Arc<str>>),
    /// This came of a change. The agents as they are after it, when
    /// somebody could look.
    Came(ChangeId, Outcome, Option<Arc<AgentList>>),
}

/// Something for the actor to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Have the folders looked at.
    Look,
    /// Have a change made, and the folders looked at after it.
    Make(ChangeId, Change),
}

impl AgentsView {
    /// Takes in what happened, and says what is to be done about it.
    pub(super) fn apply(&mut self, event: Event) -> Option<Effect> {
        match event {
            Event::Opened => return Some(Effect::Look),
            Event::Asked(id, change) => return Some(Effect::Make(id, change)),
            Event::Looked(Ok(list)) => self.is_now(list),
            // The agents are the ones known so far.
            Event::Looked(Err(why)) => self.trouble = Some(why),
            // One view has both, so that whoever learns that a change was
            // made finds it in the list.
            Event::Came(id, outcome, now) => {
                if let Some(now) = now {
                    self.is_now(now);
                }
                self.came.push((id, outcome));
                let old = self.came.len().saturating_sub(KEPT);
                self.came.drain(..old);
            }
        }
        None
    }

    fn is_now(&mut self, list: Arc<AgentList>) {
        self.list = Some(list);
        self.trouble = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_came_of_a_change_is_found_by_its_name() {
        let mut view = AgentsView::default();
        let (first, second) = (ChangeId::new(), ChangeId::new());
        view.apply(Event::Came(first.clone(), Outcome::Removed, None));
        assert_eq!(view.came_of(&second), None);

        let not = Outcome::NotChanged(AgentChangeError::NotFound);
        view.apply(Event::Came(second.clone(), not.clone(), None));

        assert_eq!(view.came_of(&first), Some(&Outcome::Removed));
        assert_eq!(view.came_of(&second), Some(&not));
    }

    #[test]
    fn only_the_latest_outcomes_stay() {
        let mut view = AgentsView::default();
        let first = ChangeId::new();
        view.apply(Event::Came(first.clone(), Outcome::Removed, None));
        for _ in 0..KEPT {
            view.apply(Event::Came(ChangeId::new(), Outcome::Removed, None));
        }
        assert_eq!(view.came_of(&first), None);
        assert_eq!(view.came.len(), KEPT);
    }

    #[test]
    fn a_look_that_fails_leaves_the_agents_that_are_known() {
        let mut view = AgentsView::default();
        let list = Arc::new(AgentList::default());
        view.apply(Event::Looked(Ok(Arc::clone(&list))));
        view.apply(Event::Looked(Err(Arc::from("no answer"))));
        assert_eq!(view.list, Some(list.clone()));
        assert_eq!(view.trouble.as_deref(), Some("no answer"));

        view.apply(Event::Looked(Ok(list)));
        assert_eq!(view.trouble, None);
    }

    #[test]
    fn a_file_nobody_has_looked_for_is_not_said_to_be_gone() {
        let kept = AgentFile::new("reviewer", "Looks");
        assert_eq!(now(&kept, None), Now::Same);
        assert_eq!(now(&kept, Some(&AgentList::default())), Now::Gone);
    }
}
