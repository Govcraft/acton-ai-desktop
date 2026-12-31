//! What the page about the change of a task says.

use std::path::{Path, PathBuf};

use acton_ai::projects::work::{Task, TaskError, TaskStage};
use acton_ai::worktrees::{
    Change, ChangedFile, HowChanged, LeftOut, NotKept, NotMerged, WorktreeError,
};

use crate::diff::Note;
use crate::tasks::NotDone;
use crate::trust::shown::one_line;
use crate::ui::projects::words::{LINE_MAX, sentence};

/// What becomes of a change that is thrown away.
pub const THROWN_AWAY: &str = "Everything the agent changed is deleted, and nothing brings it \
     back. Your folder stays as it is.";

/// What to know before that when the change couldn't be looked at.
pub const UNSEEN: &str = "The change could not be looked at, so this page can't show what goes.";

/// That the commit of a branch isn't signed, where git is asked to sign.
pub const KEPT_UNSIGNED: &str = "Your git settings ask for signed commits, and the one on this \
     branch would not be signed.";

/// What a change that is kept becomes.
pub const KEPT: &str = "The change becomes a branch of your repository, and the task is done. \
     Your folder stays as it is.";

/// That a merge ends what the agent is at.
pub const AT_WORK: &str = "The agent is still at work. This is how far it is. Whatever you \
     decide stops it first.";

/// That the change is not the one the person decided about.
pub const CHANGED_SINCE: &str = "The agent changed something since you looked, so nothing was \
     done. This is how it is now.";

/// The same for one that could not be looked at before.
pub const SEEN_NOW: &str = "The change can be looked at again, so nothing was done. This is how \
     it is.";

/// What is said when an agent did nothing.
pub const NOTHING: &str = "The agent changed no files.";

/// Where it stands why there is no merge.
pub const STOPPED: &str = "Why it can't be merged stands at the top.";

/// How something bears on a merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bears {
    /// It is as it should be.
    Well,
    /// The person should know.
    Know,
    /// There is no merge like this.
    Stops,
}

/// The names of `files`, as many as a line has room for.
fn names(files: &[PathBuf]) -> String {
    const SOME: usize = 4;
    let some = files.iter().take(SOME).map(|file| name(file));
    let some = some.collect::<Vec<_>>().join(", ");
    match files.len().saturating_sub(SOME) {
        0 => some,
        1 => format!("{some} and 1 more"),
        more => format!("{some} and {more} more"),
    }
}

/// A file's way from the top of the repository.
pub fn name(file: &Path) -> String {
    one_line(&file.to_string_lossy(), LINE_MAX)
}

/// Whether a change that is no commit on the branch may still be one of the
/// files in the folder, because of what the person has not committed there.
pub const fn comes_as_edits(why: &NotMerged) -> bool {
    matches!(why, NotMerged::NeedsEditsCommitted(_) | NotMerged::Nothing)
}

/// The branch that a merge goes to, where there can be one.
pub fn goes_to(change: &Change, as_edits: bool) -> Option<&str> {
    match &change.fits {
        Ok(into) => Some(&into.branch),
        Err(why) if as_edits && comes_as_edits(why) => change.branch.as_deref(),
        Err(_) => None,
    }
}

/// What to know before the person decides about a change.
pub fn before(change: &Change, as_edits: bool) -> Vec<(Bears, String)> {
    let mut says = Vec::new();
    match &change.fits {
        Ok(into) => {
            let branch = one_line(&into.branch, 60);
            says.push((Bears::Well, format!("It fits on {branch} as it is now.")));
            if into.moved_on {
                let on_top = format!(
                    "Other commits came to {branch} since the agent began. The change goes on \
                     top of them."
                );
                says.push((Bears::Well, on_top));
            }
            if !into.beside_edits.is_empty() {
                let beside = format!(
                    "You have edits of your own in {}. They stay, and stay uncommitted.",
                    names(&into.beside_edits)
                );
                says.push((Bears::Know, beside));
            }
        }
        Err(NotMerged::NeedsEditsCommitted(files)) if as_edits => {
            let on_top = format!(
                "It builds on your edits in {}, and goes on top of them.",
                names(files)
            );
            says.push((Bears::Well, on_top));
        }
        Err(NotMerged::Nothing) if as_edits => {
            let undoes = "Your branch has all of it already. Where the files in your folder \
                          differ, they become what the agent made of them.";
            says.push((Bears::Know, undoes.to_owned()));
        }
        Err(why) => says.push((Bears::Stops, not_merged(why))),
    }
    if change.wants_signing && change.fits.is_ok() && !as_edits {
        let unsigned = "Your git settings ask for signed commits, and this one would not be \
                        signed. Take the change as edits to commit and sign it yourself.";
        says.push((Bears::Know, unsigned.to_owned()));
    }
    says.extend(left_out(&change.left_out));
    says
}

/// What of the agent's files no merge and no branch has.
pub fn left_out(left: &[LeftOut]) -> impl Iterator<Item = (Bears, String)> {
    left.iter().map(|left| {
        let says = match left {
            LeftOut::Repository(at) => format!(
                "{} is a repository of its own. It is no part of the change and goes with the \
                 worktree.",
                name(at)
            ),
            LeftOut::TooLarge(at) => format!(
                "{} is too large for git. It is no part of the change and goes with the worktree.",
                name(at)
            ),
            _ => "Something new is no part of the change and goes with the worktree.".to_owned(),
        };
        (Bears::Know, says)
    })
}

/// Why a change can't be merged, and what the person can do.
pub fn not_merged(why: &NotMerged) -> String {
    match why {
        NotMerged::Nothing => "There is nothing to merge: it is all there already.".to_owned(),
        NotMerged::OtherBranch { now: None } => {
            "Your folder is on no branch. Switch to one, and look again.".to_owned()
        }
        NotMerged::OtherBranch { now: Some(now) } => format!(
            "Your folder is on {} by now, so nothing was merged. Look again to merge there.",
            one_line(now, 60)
        ),
        NotMerged::Unfinished(what) => format!(
            "Your folder is in the middle of a {} of git's. Finish that, and look again.",
            one_line(what, 60)
        ),
        NotMerged::Clashes(files) => format!(
            "It doesn't fit: your branch changed in the same places, in {}. Keep it as a branch \
             and merge that with git, or throw it away and hand the task out again.",
            names(files)
        ),
        NotMerged::NeedsEditsCommitted(files) => format!(
            "It builds on edits of yours in {} that are not committed. Take it as edits, or \
             commit yours and look again.",
            names(files)
        ),
        NotMerged::InTheWay(files) => format!(
            "Something of yours is in the way in {}: edits in the same places, or a file that \
             is not in git. Commit it or move it, and look again.",
            names(files)
        ),
        NotMerged::NobodyToCommitAs => "Git doesn't know who you are. Set user.name and \
             user.email in git, or take the change as edits."
            .to_owned(),
        NotMerged::GitIsBusy => "Another git command is at work in your folder. Look again when \
             it is done."
            .to_owned(),
        NotMerged::MovedOn => {
            "Your folder changed during the merge, so nothing was merged.".to_owned()
        }
        NotMerged::Left(files) => format!(
            "The merge did not work, and {} could not be put back, because something else \
             changed them meanwhile. Look at them before you go on.",
            names(files)
        ),
        NotMerged::Failed(why) => sentence(&why.to_string()),
        why => sentence(&why.to_string()),
    }
}

/// Why a change did not become a branch.
pub fn not_kept(why: &NotKept) -> String {
    match why {
        NotKept::NameTaken => "There is a branch of that name. Give this one another.".to_owned(),
        NotKept::NotAName => "Git takes no branch of that name. Give it another.".to_owned(),
        NotKept::NobodyToCommitAs => {
            "Git doesn't know who you are. Set user.name and user.email in git.".to_owned()
        }
        why => sentence(&why.to_string()),
    }
}

/// Whether nothing was done because the change is another one by now.
pub const fn changed_since(why: &NotDone) -> bool {
    const SINCE: WorktreeError = WorktreeError::ChangedSince;
    matches!(
        why,
        NotDone::Said(
            TaskError::Worktree(SINCE)
                | TaskError::NotMerged(NotMerged::Failed(SINCE))
                | TaskError::NotABranch(NotKept::Failed(SINCE))
        )
    )
}

/// What became of a task that the person decided about.
pub fn settled(task: &Task) -> String {
    let number = task.number;
    match &task.stage {
        TaskStage::Merged {
            branch,
            commit: Some(commit),
        } => format!(
            "Task {number} is merged into {}, as the commit {}.",
            one_line(branch, 60),
            commit.get(..8).unwrap_or(commit)
        ),
        TaskStage::Merged { commit: None, .. } => {
            format!("The change of task {number} is in your folder now. Commit it yourself.")
        }
        TaskStage::Kept { branch } => {
            format!(
                "Task {number} is kept as the branch {}.",
                one_line(branch, 60)
            )
        }
        TaskStage::ThrownAway => format!("Task {number} is thrown away."),
        _ => format!("Task {number} is closed."),
    }
}

/// Says that words to the agent of a task came too late.
pub fn not_sent(number: u32) -> String {
    format!("Task {number} is over. What you had typed to its agent was not sent:")
}

/// How many files a change has, and how many lines.
pub fn how_much(files: &[ChangedFile]) -> String {
    let count = match files.len() {
        1 => "1 file".to_owned(),
        many => format!("{many} files"),
    };
    let lines = files.iter().filter_map(|file| file.lines);
    let (come, go) = lines.fold((0, 0), |(come, go), (more, less)| (come + more, go + less));
    match (come, go) {
        (0, 0) => count,
        (come, go) => format!("{count}, {}", lines_of(come, go)),
    }
}

/// Lines that come and go.
pub fn lines_of(come: u64, go: u64) -> String {
    match (come, go) {
        (come, 0) => format!("+{come}"),
        (0, go) => format!("−{go}"),
        (come, go) => format!("+{come} −{go}"),
    }
}

/// What happened to a file besides its lines.
pub fn how(file: &ChangedFile) -> Option<String> {
    let how = match &file.how {
        HowChanged::Added => "new".to_owned(),
        HowChanged::Deleted => "deleted".to_owned(),
        HowChanged::Renamed(was) => format!("was {}", name(was)),
        _ => String::new(),
    };
    let binary = file.lines.is_none().then_some("not text");
    let parts = [Some(how.as_str()), binary];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// What the lines of a file alone don't say.
pub const fn note(note: Note) -> &'static str {
    match note {
        Note::Runs => "It can be run as a program from now on.",
        Note::RunsNoMore => "It can't be run as a program any more.",
        Note::LooksTheSame => {
            "Some lines that go and come look the same here. They differ in what does not show, \
             such as a tab for a space, or a space at the end."
        }
        Note::NoLastBreak => "The last line ends without a line break, before or after.",
    }
}

/// A name for the branch that a task's change is kept as.
pub fn branch_for(title: &str, number: u32) -> String {
    const LONGEST: usize = 48;
    let mut name = String::new();
    let words = title.split(|c: char| !c.is_ascii_alphanumeric());
    for word in words.filter(|word| !word.is_empty()) {
        if !name.is_empty() && name.len() + word.len() >= LONGEST {
            break;
        }
        if !name.is_empty() {
            name.push('-');
        }
        name.extend(word.chars().take(LONGEST).map(|c| c.to_ascii_lowercase()));
    }
    if name.is_empty() {
        format!("agents/task-{number}")
    } else {
        format!("agents/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_called_after_the_task() {
        let name = |title: &str| branch_for(title, 4);
        assert_eq!(
            name("Add percentiles, with tests!"),
            "agents/add-percentiles-with-tests"
        );
        assert_eq!(name("修正"), "agents/task-4");
        assert_eq!(name("../../HEAD.lock"), "agents/head-lock");
        assert!(name(&"word ".repeat(40)).len() < 60);
        assert!(name(&"w".repeat(400)).len() < 60);
    }

    #[test]
    fn a_long_list_of_files_is_counted() {
        let files: Vec<PathBuf> = (1..=6).map(|n| format!("{n}.rs").into()).collect();
        assert_eq!(names(&files[..2]), "1.rs, 2.rs");
        assert_eq!(names(&files), "1.rs, 2.rs, 3.rs, 4.rs and 2 more");
    }

    #[test]
    fn a_change_that_is_another_by_now_is_told_from_one_that_does_not_fit() {
        let failed = NotMerged::Failed(WorktreeError::ChangedSince);
        assert!(changed_since(&NotDone::Said(TaskError::NotMerged(failed))));
        let clash = NotMerged::Clashes(vec!["a".into()]);
        assert!(!changed_since(&NotDone::Said(TaskError::NotMerged(clash))));
    }

    #[test]
    fn what_undoes_or_builds_on_uncommitted_edits_comes_as_edits() {
        let files = || vec![PathBuf::from("a")];
        assert!(comes_as_edits(&NotMerged::Nothing));
        assert!(comes_as_edits(&NotMerged::NeedsEditsCommitted(files())));
        assert!(!comes_as_edits(&NotMerged::Clashes(files())));
        assert!(!comes_as_edits(&NotMerged::InTheWay(files())));
    }

    #[test]
    fn lines_are_counted_with_their_signs() {
        assert_eq!(lines_of(3, 0), "+3");
        assert_eq!(lines_of(0, 2), "−2");
        assert_eq!(lines_of(3, 2), "+3 −2");
    }
}
