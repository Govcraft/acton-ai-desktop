//! What the page with the tasks of a project says.

use std::path::Path;

use acton_ai::projects::FolderTrouble;
use acton_ai::projects::work::{
    NotFromTask, ProjectView, QueuedFor, Task, TaskError, TaskNow, TaskStage, TaskView, WhyNot,
};
use acton_ai::session::note::NewPlace;
use acton_ai::worktrees::WorktreeError;

use super::change_words;
use crate::models;
use crate::tasks::NotDone;
use crate::trust::shown::one_line;
use crate::trust::{self, NoFolder, Tools};
use crate::ui::format;
use crate::ui::projects::words::{LINE_MAX, place_of, sentence};
use crate::ui::projects::{check_words, limit};

/// What stands in the place of the tasks when there are none.
pub const NONE: &str = "Nobody works on this project yet. Give an agent a task.";

/// What stands in the box of the project's conversation.
pub const TO_THE_LEAD: &str = "Give the project work, or ask how it stands";

/// What the project's conversation is for, before anything was said in it.
pub const ABOUT_THE_LEAD: &str = "Say what the project needs. It is split into tasks here, handed \
     to the project's agents, and you are told what came of it. Only you merge, stop a task or \
     change a limit.";

/// What is said while it is opened.
pub const OPENING: &str = "Opening the conversation…";

/// What is said once the person stopped everything.
pub const STOPPED: &str = "You stopped everything. It starts nothing more until you write here.";

/// What is said while the conversation is open somewhere else.
pub const LEAD_ELSEWHERE: &str = "This conversation is open in another program. Close it there to \
     go on with it here.";

/// What is said when it was closed.
pub const LEAD_CLOSED: &str = "This conversation is closed.";

/// Why the project's conversation was not opened.
pub fn lead_not_opened(why: &NotDone) -> String {
    match why {
        NotDone::Said(TaskError::OpenElsewhere) => LEAD_ELSEWHERE.to_owned(),
        NotDone::Said(TaskError::NoFolder) => {
            "The project names no folder yet, so nobody can work on it.".to_owned()
        }
        NotDone::Said(why) => {
            format!(
                "The conversation was not opened. {}",
                sentence(&why.to_string())
            )
        }
        NotDone::NotShown(why) => {
            format!("The conversation can't be shown. {}", sentence(why))
        }
        NotDone::Unknown => "The engine did not say whether the conversation opened.".to_owned(),
        why @ NotDone::Folder(_) => not_done(why),
    }
}

/// What is said while the tasks are read for the first time.
pub const LOOKING: &str = "Looking for its tasks…";

/// What an agent that may change files does with them.
pub const WRITES: &str = "It works in a worktree of its own, next to yours. It changes files \
     there without asking, and you decide later what goes into your folder. Commands still ask.";

/// The same in a project without worktrees.
pub const WRITES_HERE: &str = "This project has no worktrees, so it works in your folder itself \
     and asks before each change.";

/// The same for one that only looks.
pub const LOOKS: &str = "It reads your folder as it is and answers. It changes nothing.";

/// The same for one that begins with the change of another task.
pub const LOOKS_AT_A_COPY: &str = "It reads the files as that task left them, and sees what \
     changed line by line. It changes nothing.";

/// Where the change of a task is until the person decides about it.
pub const TO_MERGE: &str = "Anything it changed is in its worktree. Your folder is as it was.";

/// That files the agent changed were taken away.
pub const LOST_FILES: &str = "Somebody deleted the files in its worktree. They are back as they \
     were last seen, but what the agent changed after that is lost. It may not know.";

/// Why a form without words is not handed out.
pub const NO_WORDS: &str = "Say what is to be done first.";

/// The parts of the page, in the order they stand there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    /// Their agents wait for an answer.
    NeedsYou,
    /// There is an answer to read, and a change to decide about.
    Answered,
    Working,
    Waiting,
    /// They ended before they were done.
    BrokenOff,
    /// Another program has them.
    Elsewhere,
    /// The person is done with them.
    Over,
}

impl Part {
    /// Every part, in order.
    pub const ALL: [Self; 7] = [
        Self::NeedsYou,
        Self::Answered,
        Self::Working,
        Self::Waiting,
        Self::BrokenOff,
        Self::Elsewhere,
        Self::Over,
    ];

    /// The part that a task stands in.
    pub fn of(view: &TaskView) -> Self {
        match &view.now {
            TaskNow::Asks(_) => return Self::NeedsYou,
            TaskNow::Starting | TaskNow::Working | TaskNow::Checking(_) | TaskNow::Stopping => {
                return Self::Working;
            }
            TaskNow::Queued(_) => return Self::Waiting,
            TaskNow::Elsewhere => return Self::Elsewhere,
            _ => {}
        }
        match &view.task.stage {
            stage if stage.is_over() => Self::Over,
            TaskStage::Waiting => Self::Waiting,
            TaskStage::Answered { .. } => Self::Answered,
            // Its chat is open, and it was just told something.
            TaskStage::Working if view.now == TaskNow::Open => Self::Working,
            _ => Self::BrokenOff,
        }
    }

    /// The name over it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::NeedsYou => "NEEDS YOU",
            Self::Working => "WORKING",
            Self::Waiting => "WAITING",
            Self::BrokenOff => "NOT FINISHED",
            Self::Answered => "ANSWERED",
            Self::Elsewhere => "OPEN IN ANOTHER PROGRAM",
            Self::Over => "DONE",
        }
    }
}

/// That agents work in a folder itself. `place` is its name, where the
/// project has several.
pub fn no_worktrees(place: Option<&str>, why: &str) -> String {
    let place = place.map_or_else(|| "your folder".to_owned(), str::to_owned);
    format!(
        "Agents work in {place} itself, one that changes files at a time. {}",
        sentence(why)
    )
}

/// That no task begins in a folder of the project.
pub fn unusable(folder: &Path, why: &FolderTrouble, home: Option<&Path>) -> String {
    let place = place_of(folder, home);
    let of = |other: &Path| place_of(other, home);
    match why {
        FolderTrouble::Missing => {
            format!("{place} isn't on this machine, so no agent can work in it.")
        }
        FolderTrouble::SameAs(other) => format!(
            "No task begins in {place}: it is the same folder as {}. Take one of them out.",
            of(other)
        ),
        FolderTrouble::Within(other) => format!(
            "No task begins in {place}: it lies in {}, which the project has too. Take one of \
             them out.",
            of(other)
        ),
        FolderTrouble::Around(other) => format!(
            "No task begins in {place}: {} lies in it, which the project has too. Take one of \
             them out.",
            of(other)
        ),
        FolderTrouble::KeptApart => format!(
            "No task begins in {place}: ChatGPT sign-ins or the app's own files are kept there."
        ),
        _ => format!("No task begins in {place}."),
    }
}

/// What to call one of the project's folders, where it has several: by its
/// own name, unless another has that too.
pub fn folder_in(view: &ProjectView, folder: &Path, home: Option<&Path>) -> Option<String> {
    (view.folders.len() > 1).then(|| {
        let paths = view.folders.iter().map(|one| one.path.as_path());
        called(folder, paths, home)
    })
}

/// What to call `folder` among others.
pub fn called<'a>(
    folder: &Path,
    among: impl Iterator<Item = &'a Path>,
    home: Option<&Path>,
) -> String {
    let name = folder.file_name();
    let is_shared = |other: &Path| other != folder && other.file_name() == name;
    let own = name.filter(|_| !among.into_iter().any(is_shared));
    own.map_or_else(
        || place_of(folder, home),
        |name| one_line(&name.to_string_lossy(), 60),
    )
}

/// Who works on a task, and how.
pub fn who(task: &Task) -> String {
    let agent = task.agent.as_deref();
    let agent = agent.map_or_else(
        || "No agent in particular".to_owned(),
        |name| one_line(name, 60),
    );
    let how = if task.writes {
        "may change files"
    } else {
        "only looks"
    };
    format!("{agent} · {} · {how}", one_line(&task.provider, 60))
}

/// The same with the folder that it works in, where that has to be said.
pub fn who_and_where(task: &Task, folder: Option<String>) -> String {
    let who = who(task);
    folder.map_or_else(|| who.clone(), |folder| format!("{who} · in {folder}"))
}

/// What it used so far, and the same.
pub fn used_and_who(view: &TaskView, folder: Option<String>) -> String {
    let used = limit::used(&view.spending);
    let parts = used.into_iter().chain([who_and_where(&view.task, folder)]);
    parts.collect::<Vec<_>>().join(" · ")
}

/// How a task stands.
pub fn stands(view: &TaskView) -> String {
    let says = match &view.now {
        TaskNow::Asks(1) => "Asks you a question",
        TaskNow::Asks(many) => return format!("Asks you {many} questions"),
        TaskNow::Starting => "Is being set up",
        TaskNow::Working => "Is at work",
        TaskNow::Checking(step) => check_words::step(*step),
        TaskNow::Stopping => "Is being stopped",
        TaskNow::Queued(QueuedFor::Place) => "Begins when another task is done",
        TaskNow::Queued(QueuedFor::Model) => {
            "Begins when the model on this machine is free: it works on one task at a time"
        }
        TaskNow::Queued(QueuedFor::Budget) => {
            "Begins when you raise the project's limit, which is used up"
        }
        TaskNow::Queued(QueuedFor::Files(other)) => {
            return format!("Begins when task {other} is done, which works in the same files");
        }
        TaskNow::Elsewhere => "Stop it there to go on with it here",
        TaskNow::AtRest if view.task.stage == TaskStage::BrokenOff => return broke_off_as(view),
        _ => return how_far(&view.task.stage, view.now == TaskNow::Open),
    };
    says.to_owned()
}

/// How a task broke off, as far as that says what it waits for.
fn broke_off_as(view: &TaskView) -> String {
    match &view.why_not {
        Some(WhyNot::TheyLeft) => "Stopped when you left".to_owned(),
        Some(WhyNot::UsedUp) if view.spending.is_used_up() => {
            "Broke off, and its limit is used up".to_owned()
        }
        Some(WhyNot::UsedUp) => "Broke off, and the project's limit is used up".to_owned(),
        Some(WhyNot::Trouble(why)) => no_way_on(why),
        _ => how_far(&view.task.stage, false),
    }
}

/// Whether a task was to go on and could not.
pub const fn cannot_go_on(view: &TaskView) -> bool {
    matches!(
        (&view.now, &view.why_not),
        (TaskNow::AtRest, Some(WhyNot::Trouble(_)))
    )
}

fn no_way_on(why: &TaskError) -> String {
    format!("It can't go on. {}", sentence(&why.to_string()))
}

/// That a task the person had go on could not.
pub fn could_not_go_on(number: u32, why: &TaskError) -> String {
    format!("Task {number} can't go on. {}", sentence(&why.to_string()))
}

/// That the engine refused to have a task go on.
pub fn did_not_go_on(number: u32, why: &NotDone) -> String {
    match why {
        NotDone::Said(TaskError::UsedUp) => format!(
            "Task {number} doesn't go on, because its limit or the project's is used up. Raise it \
             first."
        ),
        NotDone::Said(why) if !matches!(why, TaskError::Worktree(_)) => {
            could_not_go_on(number, why)
        }
        why => format!("Task {number} doesn't go on. {}", not_done(why)),
    }
}

/// Why a task that broke off waits for a word, for the question about it.
pub fn why_not(why: &WhyNot) -> String {
    match why {
        WhyNot::TheyLeft => "Stopped when you left.".to_owned(),
        WhyNot::WentOnBefore => {
            "Went on by itself before, and the program it ran in ended again.".to_owned()
        }
        WhyNot::EachTime => "The program it ran in ended. You are asked each time, as the \
                             project's settings say."
            .to_owned(),
        WhyNot::NoBudget => "The program it ran in ended. You are asked because the project has \
                             no limit and this provider is not on this machine."
            .to_owned(),
        WhyNot::Trouble(why) => no_way_on(why),
        // And whatever reason a later engine has.
        _ => "The program it ran in ended.".to_owned(),
    }
}

/// What stands over the question about so many tasks, and its two answers.
pub fn broke_off(tasks: usize) -> (String, &'static str, &'static str) {
    match tasks {
        1 => (
            "A TASK IS NOT FINISHED".to_owned(),
            "Have it go on",
            "Leave it",
        ),
        many => (
            format!("{many} TASKS ARE NOT FINISHED"),
            "Have them go on",
            "Leave them",
        ),
    }
}

/// That these tasks go on by themselves. `None` for none.
pub fn went_on(tasks: &[u32]) -> Option<String> {
    let after = "after the program that worked on";
    match tasks {
        [] => None,
        [one] => Some(format!("Task {one} went on by itself {after} it ended.")),
        [first @ .., last] => {
            let first: Vec<_> = first.iter().map(ToString::to_string).collect();
            let first = first.join(", ");
            Some(format!(
                "Tasks {first} and {last} went on by themselves {after} them ended."
            ))
        }
    }
}

fn how_far(stage: &TaskStage, is_open: bool) -> String {
    match stage {
        TaskStage::Waiting => "Has not begun".to_owned(),
        TaskStage::Working if is_open => "Is at work".to_owned(),
        TaskStage::Working | TaskStage::BrokenOff => {
            "Broke off, because the program it ran in ended".to_owned()
        }
        TaskStage::Stopped => "You stopped it".to_owned(),
        TaskStage::Failed { why } => format!("Failed: {}", sentence(why)),
        TaskStage::Answered { said } => {
            let line = said.lines().map(str::trim).find(|line| !line.is_empty());
            one_line(line.unwrap_or("It said nothing"), LINE_MAX)
        }
        // It is in no commit of the app's.
        TaskStage::Merged { commit: None, .. } => {
            "Done. You took its change as edits to your files".to_owned()
        }
        TaskStage::Merged { branch, .. } => format!("Merged into {}", one_line(branch, 60)),
        TaskStage::Kept { branch } => format!("Kept as the branch {}", one_line(branch, 60)),
        TaskStage::ThrownAway => "Thrown away".to_owned(),
        TaskStage::Closed => "Closed. It had changed nothing".to_owned(),
        TaskStage::WorktreeGone => {
            "Closed. Its worktree was gone already, so what became of its change is not known"
                .to_owned()
        }
        _ => "Stands in a way this version does not know".to_owned(),
    }
}

/// How many tasks need the person and how many are at work, for the way to
/// the page. `None` when it is neither.
pub fn count(ask: usize, work: usize) -> Option<String> {
    match (ask, work) {
        (0, 0) => None,
        (0, work) => Some(format!("{work} at work")),
        (1, _) => Some("1 needs you".to_owned()),
        (ask, _) => Some(format!("{ask} need you")),
    }
}

/// The name of a part of the page, with how much there waits for the person.
pub fn with_count(name: &str, ask: usize) -> String {
    let waits = count(ask, 0);
    waits.map_or_else(|| name.to_owned(), |waits| format!("{name} · {waits}"))
}

/// Why nothing came of what the person asked for.
pub fn not_done(why: &NotDone) -> String {
    match why {
        NotDone::Folder(why) => no_folder(why),
        NotDone::Said(TaskError::HasChange) => {
            "Not closed: it changed files, and nobody decided what becomes of them.".to_owned()
        }
        NotDone::Said(TaskError::NoPrice { provider }) => format!(
            "The provider {} has no price, so a limit in dollars can't count what it costs. Give \
             it a price in the settings, or set a limit in tokens too.",
            one_line(provider, 60)
        ),
        NotDone::Said(TaskError::NobodyCounts) => {
            "There is a limit, and this setup does not count what is used.".to_owned()
        }
        why if is_gone(why) => {
            "Its worktree is gone, and what it changed there with it, so its agent can't go on. \
             Close the task, and hand it out again if it is still to be done."
                .to_owned()
        }
        NotDone::Said(TaskError::NotFromTask { task, why }) => not_from(*task, why),
        NotDone::Said(TaskError::NotMerged(why)) => change_words::not_merged(why),
        NotDone::Said(TaskError::NotABranch(why)) => change_words::not_kept(why),
        NotDone::Said(TaskError::NotFitted(why)) => change_words::not_fitted(why),
        NotDone::Said(TaskError::NewPlace(_)) => {
            "Its agent answers somewhere else by now. Open the task, which asks you about that, \
             and come back here."
                .to_owned()
        }
        NotDone::Said(why) => format!("Not done. {}", sentence(&why.to_string())),
        NotDone::NotShown(why) => format!("The task can't be shown. {}", sentence(why)),
        NotDone::Unknown => {
            "The engine did not say whether that was done. The list shows it.".to_owned()
        }
    }
}

/// Why a task can't begin with what another one changed.
fn not_from(task: u32, why: &NotFromTask) -> String {
    match why {
        NotFromTask::AtWork => format!("Task {task} is at work again. Wait until it is done."),
        NotFromTask::IsOver => {
            format!("You have decided about task {task} by now. Begin with your files instead.")
        }
        NotFromTask::NoChange => format!("Task {task} has no change to begin with."),
        why => format!("It can't begin with task {task}: {why}."),
    }
}

/// Whether the worktree of a task isn't there any more.
pub const fn is_gone(why: &NotDone) -> bool {
    matches!(
        why,
        NotDone::Said(TaskError::Worktree(WorktreeError::NoSuchWorktree))
    )
}

fn no_folder(why: &NoFolder) -> String {
    match why {
        NoFolder::Unusable(why) => {
            format!("Nobody can work in the project's folder. {}", sentence(why))
        }
        NoFolder::HoldsSignIn => "No agent works in this folder: ChatGPT sign-ins or the app's \
             own files are kept there."
            .to_owned(),
        NoFolder::SignInUnasked => "No agent works in this folder: a ChatGPT sign-in is kept \
             inside it, and your setup lets tools run without a question."
            .to_owned(),
        NoFolder::Home | NoFolder::Root => {
            "No agent works in this folder. Give the project one of its own.".to_owned()
        }
    }
}

/// Where a chat would go that has not been there.
pub fn new_place(at: &NewPlace, is_the_lead: bool) -> String {
    let place = models::place_of(&at.answering.place);
    let place = place.map_or_else(
        || "a place that is not known here".to_owned(),
        |place| one_line(&format::whereabouts(&place), 80),
    );
    let of = if is_the_lead {
        "this conversation"
    } else {
        "this task"
    };
    format!("All that was said in {of} would go to {place}, where it has not been yet.")
}

/// Where its tools work, for a question about a call. The top of the page
/// says where a worktree of its `own` is.
pub fn runs(tools: &Tools, own: bool, home: Option<&Path>) -> String {
    match tools {
        Tools::On { confinement, .. } if own => {
            format!(
                "Runs in the task's own worktree · {}",
                trust::holds(*confinement)
            )
        }
        tools => format::place(tools, home),
    }
}

/// How a task stands whose chat was closed while it was shown.
pub fn is_closed(view: &TaskView) -> String {
    match &view.task.stage {
        // What it said is there to read.
        TaskStage::Answered { .. } => "Its chat is closed.".to_owned(),
        _ => format!("{}.", stands(view)),
    }
}

/// Where a task's agent works. `of` is the folder of the project, where
/// that has to be said.
pub fn works_in(
    task: &Task,
    folder: Option<&Path>,
    of: Option<&str>,
    home: Option<&Path>,
) -> String {
    let place = place_of(folder.unwrap_or(&task.folder), home);
    let works = match (task.writes, &task.worktree) {
        (true, Some(_)) if folder.is_some() => {
            format!("In a worktree of its own: {place}. It changes files there without asking.")
        }
        (true, Some(_)) => "In a worktree of its own".to_owned(),
        (true, None) => format!("In {place}"),
        (false, _) => format!("Only reads {place}"),
    };
    let of = of.filter(|_| task.worktree.is_some());
    let of = of.map(|of| format!("It was made from {of}."));
    let from = task
        .from_task
        .map(|from| format!("It began with what task {from} had changed."));
    let more: Vec<_> = of.into_iter().chain(from).collect();
    if more.is_empty() {
        return works;
    }
    format!("{}. {}", works.trim_end_matches('.'), more.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_in_says_first_what_needs_the_person() {
        assert_eq!(count(0, 0), None);
        assert_eq!(count(0, 2).as_deref(), Some("2 at work"));
        assert_eq!(count(1, 2).as_deref(), Some("1 needs you"));
        assert_eq!(count(3, 0).as_deref(), Some("3 need you"));
        assert_eq!(with_count("Tasks", 0), "Tasks");
        assert_eq!(with_count("Conversation", 1), "Conversation · 1 needs you");
    }

    #[test]
    fn an_answer_is_shown_by_its_first_line() {
        let said = "\n  Quantiles are computed twice.  \nIn detail…".to_owned();
        let says = how_far(&TaskStage::Answered { said }, false);
        assert_eq!(says, "Quantiles are computed twice.");
    }

    #[test]
    fn a_folder_goes_by_its_name_unless_another_has_it_too() {
        let all = ["/home/dana/shop", "/home/dana/old/shop", "/srv/client"].map(Path::new);
        let call = |folder| called(folder, all.into_iter(), Some(Path::new("/home/dana")));
        assert_eq!(all.map(call), ["~/shop", "~/old/shop", "client"]);
    }

    #[test]
    fn a_change_that_was_taken_as_edits_is_not_called_merged() {
        let merged = |commit: Option<&str>| TaskStage::Merged {
            branch: "main".to_owned(),
            commit: commit.map(str::to_owned),
        };
        assert_eq!(how_far(&merged(Some("1234")), false), "Merged into main");
        assert!(how_far(&merged(None), false).contains("as edits"));
    }

    #[test]
    fn a_task_whose_program_ended_is_not_said_to_be_at_work() {
        assert!(how_far(&TaskStage::Working, false).starts_with("Broke off"));
        assert_eq!(how_far(&TaskStage::Working, true), "Is at work");
    }
}
