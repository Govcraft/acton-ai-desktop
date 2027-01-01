//! What a window is shown of the projects.
//!
//! Pure: the actor feeds it what happened and carries out what it asks for.

use std::sync::Arc;

use acton_ai::agreements::FileShown;
use acton_ai::projects::{FoundProject, ProjectChangeError, ProjectList, SaveProjectTo};

use super::draft::Typing;
use super::id::ChangeId;

/// How many outcomes stay to be read. A window asks for one change at a
/// time, and there are few windows.
const KEPT: usize = 16;

/// A change the person asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Save this text as a project's file.
    Save {
        /// Where to.
        to: SaveProjectTo,
        /// All of the file's text.
        text: Arc<str>,
        /// What the person saw while they typed it, when they typed the whole
        /// text or a form: who typed a command that checks the tasks' work
        /// agreed to it. `None` where nothing in it counts for that.
        agrees: Option<Arc<Typing>>,
    },
    /// Delete the file, as the person was shown it.
    Remove(FileShown),
}

/// What came of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The file says this now. The words say why it isn't kept that the
    /// person agreed to a command in it, where it is not.
    Saved(Box<FoundProject>, Option<Arc<str>>),
    /// The file is gone.
    Removed,
    /// Nothing was changed.
    NotChanged(ProjectChangeError),
    /// The engine did not say. The list says whether it was done.
    Unknown,
}

/// Everything there is to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectsView {
    /// The projects. `None` until the folder was looked at.
    pub list: Option<Arc<ProjectList>>,
    /// Why the last look came to nothing.
    pub trouble: Option<Arc<str>>,
    /// What came of the latest changes, the newest last.
    came: Vec<(ChangeId, Outcome)>,
}

impl ProjectsView {
    /// What came of the change `id`. `None` while it is under way.
    #[must_use]
    pub fn came_of(&self, id: &ChangeId) -> Option<&Outcome> {
        let mut came = self.came.iter().rev();
        came.find(|(which, _)| which == id).map(|(_, came)| came)
    }
}

/// Something that happened.
#[derive(Clone, Debug)]
pub enum Event {
    /// The person is about to see the projects.
    Opened,
    /// The person asks for a change.
    Asked(ChangeId, Change),
    /// The folder was looked at, or why not.
    Looked(Result<Arc<ProjectList>, Arc<str>>),
    /// This came of a change. The projects as they are after it, when
    /// somebody could look.
    Came(ChangeId, Outcome, Option<Arc<ProjectList>>),
}

/// Something for the actor to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Have the folder looked at.
    Look,
    /// Have a change made, and the folder looked at after it.
    Make(ChangeId, Change),
}

impl ProjectsView {
    /// Takes in what happened, and says what is to be done about it.
    pub(super) fn apply(&mut self, event: Event) -> Option<Effect> {
        match event {
            Event::Opened => return Some(Effect::Look),
            Event::Asked(id, change) => return Some(Effect::Make(id, change)),
            Event::Looked(Ok(list)) => self.is_now(list),
            // The projects are the ones known so far.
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

    fn is_now(&mut self, list: Arc<ProjectList>) {
        self.list = Some(list);
        self.trouble = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_came_of_a_change_is_found_by_its_name_for_a_while() {
        let mut view = ProjectsView::default();
        let (first, second) = (ChangeId::new(), ChangeId::new());
        view.apply(Event::Came(first.clone(), Outcome::Removed, None));
        assert_eq!(view.came_of(&second), None);

        let not = Outcome::NotChanged(ProjectChangeError::NotFound);
        view.apply(Event::Came(second.clone(), not.clone(), None));
        assert_eq!(view.came_of(&first), Some(&Outcome::Removed));
        assert_eq!(view.came_of(&second), Some(&not));

        for _ in 0..KEPT {
            view.apply(Event::Came(ChangeId::new(), Outcome::Unknown, None));
        }
        assert_eq!(view.came_of(&first), None);
        assert_eq!(view.came.len(), KEPT);
    }

    #[test]
    fn a_look_that_fails_leaves_the_projects_that_are_known() {
        let mut view = ProjectsView::default();
        let list = Arc::new(ProjectList::default());
        view.apply(Event::Looked(Ok(Arc::clone(&list))));
        view.apply(Event::Looked(Err(Arc::from("no answer"))));
        assert_eq!(view.list, Some(list.clone()));
        assert_eq!(view.trouble.as_deref(), Some("no answer"));

        view.apply(Event::Looked(Ok(list)));
        assert_eq!(view.trouble, None);
    }
}
