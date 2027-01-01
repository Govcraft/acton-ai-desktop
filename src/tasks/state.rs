//! What a window is shown of the tasks.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::accounting::Allowance;
use acton_ai::agreements::Answer;
use acton_ai::projects::work::coordinator::StartAnswer;
use acton_ai::projects::work::{
    CheckCommand, ProjectView, Settle, Task, TaskCheck, TaskError, TaskNow,
};
use acton_ai::types::{ChangeId, StartQuestionId};
use acton_ai::worktrees::Change;

use super::chat::TaskChat;
use super::id::OrderId;
use crate::diff::Rows;
use crate::trust::NoFolder;

/// The number that the project's coordinator goes by in an order for a chat.
/// The tasks count from one.
pub const COORDINATOR: u32 = 0;

/// How many outcomes stay to be read.
const KEPT: usize = 32;

/// Something the person asks for in a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    /// Give an agent work.
    HandOut {
        /// Who does it. `None` for no agent in particular, on the model that
        /// the setup names first.
        agent: Option<Arc<str>>,
        /// What is to be done.
        words: Arc<str>,
        /// Whether they may change files.
        writes: bool,
        /// The folder of the project that they work in. `None` for its first.
        folder: Option<PathBuf>,
        /// The task whose change they begin with, while nobody merged that.
        from_task: Option<u32>,
        /// What it may use. `None` for what the project gives each task.
        limit: Option<Allowance>,
    },
    /// Begin a task that waits from an earlier run, or that could not begin.
    /// Have one that was stopped, failed or broke off go on where it was.
    Start(u32),
    /// Leave tasks that broke off as they are. The person isn't asked about
    /// them again.
    PutOff(Vec<u32>),
    /// Stop a task's agent. What it did stays.
    Stop(u32),
    /// Let a task use this much from now on, also while its agent works. `None`
    /// for what the project gives each task.
    Limit(u32, Option<Allowance>),
    /// Open a task's chat, or the coordinator's.
    Open {
        /// The task, or [`COORDINATOR`].
        number: u32,
        /// Whether the person agreed that it goes to somebody new.
        agreed: bool,
    },
    /// Look at what a task changed, and whether it fits.
    Look(u32),
    /// Read what differs in one file of a change that was looked at.
    Read {
        /// The task.
        number: u32,
        /// The change.
        change: ChangeId,
        /// The file, as the change names it.
        path: PathBuf,
    },
    /// Have the work of a task checked once more.
    Check(u32),
    /// Have its agent fit a change that clashes to the person's branch.
    Fit {
        /// The task.
        number: u32,
        /// The change that they looked at.
        change: ChangeId,
    },
    /// Put the change from before that back, or the fitted one again.
    Swap {
        /// The task.
        number: u32,
        /// The change that they looked at, which goes.
        change: ChangeId,
    },
    /// Say whether a command that the project's file names may check work.
    AnswerCheck {
        /// The command and its folder, as the person was shown them.
        check: CheckCommand,
        /// Whether it may.
        agrees: bool,
    },
    /// Run a command once in a folder of the project as it is, which the
    /// person typed or sees.
    Try {
        /// The folder, by its whole path.
        folder: PathBuf,
        /// The command.
        command: Arc<str>,
    },
    /// Stop a command that is being tried.
    StopTrying,
    /// Do with a task what the person decided. Its agent is stopped first.
    Settle(u32, Settle),
    /// Answer whether the coordinator may start something.
    AnswerStart(StartQuestionId, StartAnswer),
    /// Stop every agent, and have the coordinator start nothing until the
    /// person writes to it.
    StopAll,
}

/// What came of an order that was carried out.
#[derive(Clone, Debug)]
pub enum Done {
    /// The task, as it is now.
    Task(Box<Task>),
    /// The task's chat is open.
    Open(u32, Box<TaskChat>),
    /// What a task changed.
    Looked(Arc<Change>),
    /// What differs in a file.
    Read(Arc<Differs>),
    /// What came of a command that was tried.
    Tried(Box<TaskCheck>),
    /// It was heard. The project's view says what follows.
    Heard,
}

/// What differs in one file, ready to be drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Differs {
    /// Its lines.
    pub rows: Rows,
    /// Whether there are more than these.
    pub is_cut: bool,
}

/// Why nothing came of an order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotDone {
    /// No agent works in the project's folder.
    Folder(NoFolder),
    /// The engine says why.
    Said(TaskError),
    /// The task was opened, and its chat can't be shown.
    NotShown(Arc<str>),
    /// Nobody answered. The list says whether it was done.
    Unknown,
}

impl From<TaskError> for NotDone {
    fn from(why: TaskError) -> Self {
        Self::Said(why)
    }
}

/// How much of a project needs the person, and how much goes on without
/// them: its tasks, and its coordinator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    /// Agents that wait for an answer, and tasks that the coordinator wants
    /// to start.
    pub ask: usize,
    /// Agents that work, or are about to.
    pub work: usize,
    /// All of these agents, asking or not. They break off when the app
    /// closes.
    pub at_work: usize,
}

impl Count {
    fn of<'a>(projects: impl Iterator<Item = &'a ProjectView>) -> Self {
        let mut count = Self::default();
        for project in projects {
            let own = project.coordinator.as_ref().map(|own| &own.now);
            count.at_work += usize::from(own.is_some_and(TaskNow::is_at_work));
            // While it waits to start something, that is what counts.
            count.ask += project.asks.len();
            count.adds(own.filter(|_| project.asks.is_empty()));
            for task in &*project.tasks {
                count.at_work += usize::from(task.now.is_at_work());
                count.adds(Some(&task.now));
            }
        }
        count
    }

    fn adds(&mut self, now: Option<&TaskNow>) {
        match now {
            Some(TaskNow::Asks(_)) => self.ask += 1,
            Some(TaskNow::Starting | TaskNow::Working | TaskNow::Checking(_)) => self.work += 1,
            _ => {}
        }
    }
}

/// Everything there is to show.
#[derive(Clone, Default)]
pub struct TasksView {
    /// The projects that were opened, by the names of their files.
    pub(super) projects: BTreeMap<Arc<str>, ProjectView>,
    /// The commands that check the work in them.
    pub(super) checks: BTreeMap<Arc<str>, Arc<[CheckCommand]>>,
    /// Whether agents' commands run without a sandbox, as the setup says.
    pub(super) is_unconfined: bool,
    /// What came of the latest orders, the newest last.
    came: Vec<(OrderId, Result<Done, NotDone>)>,
}

impl fmt::Debug for TasksView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TasksView")
            .field("projects", &self.projects.keys())
            .field("came", &self.came)
            .finish()
    }
}

impl TasksView {
    /// The project with this key, once it was opened and its tasks were
    /// read.
    #[must_use]
    pub fn project(&self, key: &str) -> Option<&ProjectView> {
        self.projects.get(key)
    }

    /// The commands of a project that the person has to be asked about before
    /// they check any work.
    pub fn checks_to_ask_about(&self, key: &str) -> impl Iterator<Item = &CheckCommand> {
        let checks = self.checks.get(key).into_iter().flat_map(|it| it.iter());
        checks.filter(|check| check.answer.is_none())
    }

    /// The commands of a project that the person said no to. Nobody asks about
    /// them again, so the way to a yes is where the project is changed.
    pub fn checks_refused(&self, key: &str) -> impl Iterator<Item = &CheckCommand> {
        let checks = self.checks.get(key).into_iter().flat_map(|it| it.iter());
        checks.filter(|check| check.answer == Some(Answer::LeaveOut))
    }

    /// Whether agents' commands run without a sandbox.
    #[must_use]
    pub const fn is_unconfined(&self) -> bool {
        self.is_unconfined
    }

    /// How many tasks of one project need the person.
    #[must_use]
    pub fn count_in(&self, key: &str) -> Count {
        Count::of(self.projects.get(key).into_iter())
    }

    /// The same of all projects.
    #[must_use]
    pub fn count(&self) -> Count {
        Count::of(self.projects.values())
    }

    /// What came of the order `id`. `None` while it is under way.
    #[must_use]
    pub fn came_of(&self, id: &OrderId) -> Option<&Result<Done, NotDone>> {
        let mut came = self.came.iter().rev();
        came.find(|(which, _)| which == id).map(|(_, came)| came)
    }

    pub(super) fn has_come(&mut self, id: OrderId, came: Result<Done, NotDone>) {
        self.came.push((id, came));
        let old = self.came.len().saturating_sub(KEPT);
        self.came.drain(..old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_came_of_an_order_is_found_by_its_name_for_a_while() {
        let mut view = TasksView::default();
        let (first, second) = (OrderId::new(), OrderId::new());
        view.has_come(first.clone(), Err(NotDone::Unknown));
        assert!(view.came_of(&second).is_none());
        assert!(matches!(view.came_of(&first), Some(Err(NotDone::Unknown))));
        for _ in 0..KEPT {
            view.has_come(OrderId::new(), Err(NotDone::Unknown));
        }
        assert!(view.came_of(&first).is_none());
        assert_eq!(view.came.len(), KEPT);
    }
}
