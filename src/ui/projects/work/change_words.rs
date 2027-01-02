//! What the page about the change of a task says.

use std::path::{Path, PathBuf};

use acton_ai::projects::work::{Task, TaskError, TaskStage};
use acton_ai::worktrees::{
    Change, ChangedFile, HowChanged, LeftOut, MadeOf, MergeAs, NotFitted, NotKept, NotMarked,
    NotMerged, SideDid, WorktreeError,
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

/// The same for the lines of a file that changed as they were read.
pub const CHANGES_IT: &str = "Its agent is changing this file. It shows here once it has answered.";

/// That the change is not the one the person decided about.
pub const CHANGED_SINCE: &str = "The agent changed something since you looked, so nothing was \
     done. This is how it is now.";

/// The same for one that could not be looked at before.
pub const SEEN_NOW: &str = "The change can be looked at again, so nothing was done. This is how \
     it is.";

/// What is said when an agent did nothing.
const NOTHING: &str = "The agent changed no files.";

/// What is said when a change was fitted to the branch and nothing of it is
/// left.
const NOTHING_LEFT: &str = "Nothing of the change is left to merge. Your branch has all of it, or \
                            its agent took it back.";

/// What is said of the change that was there before it was fitted.
const KEPT_BEFORE: &str = "The change from before is kept until you close the task.";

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
    names_and(files, 0)
}

/// The same where there are `more` than those.
fn names_and(files: &[PathBuf], more: usize) -> String {
    const SOME: usize = 4;
    let some = files.iter().take(SOME).map(|file| name(file));
    let some = some.collect::<Vec<_>>().join(", ");
    match files.len().saturating_sub(SOME) + more {
        0 => some,
        1 => format!("{some} and 1 more"),
        more => format!("{some} and {more} more"),
    }
}

/// A file's way from the top of the repository.
pub fn name(file: &Path) -> String {
    one_line(&file.to_string_lossy(), LINE_MAX)
}

/// The branch that a merge goes to, where there can be one.
pub fn goes_to(change: &Change, as_edits: bool) -> Option<&str> {
    // The message does not decide it.
    let how = if as_edits {
        MergeAs::Edits
    } else {
        MergeAs::Commit(String::new())
    };
    change.goes_to(&how)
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
    says.extend(began(change).map(|says| (Bears::Know, says)));
    says.extend(left_out(&change.left_out));
    says
}

/// What is said of a change that has no files, and what there is to know of
/// it. One that was fitted to the branch had some before.
pub fn nothing(change: &Change) -> (&'static str, Vec<(Bears, String)>) {
    let Some(_) = change.fitted else {
        return (NOTHING, Vec::new());
    };
    let before = change.has_other_version.then(|| KEPT_BEFORE.to_owned());
    let why = began(change).chain(before);
    (NOTHING_LEFT, why.map(|says| (Bears::Know, says)).collect())
}

/// What there is to know of the changes that this one began with.
fn began(change: &Change) -> impl Iterator<Item = String> + '_ {
    let after = change.after.iter().filter(|after| after.has_changed);
    let since = after.map(|after| {
        let first = whose(&after.made_for);
        format!(
            "{} has changed since this one began, which has what that was then.",
            capital(&first)
        )
    });
    let brings = change.brings.iter().map(|one| {
        let whose = whose(&one.made_for);
        match &one.kept_as {
            None => format!("It brings the work of {whose} along, which you threw away."),
            Some(branch) => format!(
                "It brings the work of {whose} along, which you kept as the branch {}.",
                one_line(branch, 60)
            ),
        }
    });
    let fitted = change.fitted.iter().flat_map(|fitted| {
        let does = if fitted.has_answer {
            "Its agent fitted it to your branch."
        } else {
            "Its agent has to fit it to your branch, or is at it."
        };
        let both = format!("{does} Both had changed {}.", names(&fitted.clashed));
        let unseen = fitted.not_marked.iter();
        let unseen = unseen.map(|file| {
            let made = fitted.has_answer.then(|| change.made_of(file));
            one_sided(file, made)
        });
        let tests = tests_changed(&fitted.branch_tests);
        [both].into_iter().chain(unseen).chain(tests)
    });
    since.chain(brings).chain(fitted)
}

/// What became of a file that clashed where git could not show it. Nothing in
/// the files says so, and what one side did may be lost. `made` is what the
/// change makes of it, once its agent has answered.
fn one_sided(file: &NotMarked, made: Option<MadeOf>) -> String {
    let did = |side: &SideDid| one_line(&side.to_string(), LINE_MAX);
    let did = format!(
        "{}: your branch {}, and the agent {}.",
        name(&file.path),
        did(&file.on_branch),
        did(&file.in_change)
    );
    let Some(made) = made else { return did };
    let now = match made {
        MadeOf::StaysAway => "It stays away.",
        MadeOf::ComesBack => "This change brings it back.",
        MadeOf::New => "This change adds it.",
        MadeOf::AsOnBranch => "It stays as your branch has it.",
        MadeOf::Deleted => "This change deletes it.",
        _ => "This change has another version of it.",
    };
    let is_gone = matches!(made, MadeOf::Deleted | MadeOf::StaysAway);
    match file.still_named().filter(|_| is_gone) {
        Some(named) => format!("{did} {now} {}", one_line(&named, LINE_MAX)),
        None => format!("{did} {now}"),
    }
}

/// A task as the engine names it beside a change, as in `task 3`.
fn whose(made_for: &str) -> String {
    one_line(made_for, LINE_MAX)
}

fn capital(says: &str) -> String {
    let mut letters = says.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

/// Which tasks keep the work of one that is thrown away or kept.
pub fn kept_by(tasks: &[u32]) -> Option<String> {
    let named: Vec<_> = tasks.iter().map(ToString::to_string).collect();
    match named.as_slice() {
        [] => None,
        [one] => Some(format!(
            "Task {one} began with this change and keeps it. Merging that one brings both."
        )),
        many => Some(format!(
            "Tasks {} began with this change and keep it. Merging one of them brings both.",
            many.join(", ")
        )),
    }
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

/// What of the files that git ignores goes with the worktree, in each way that
/// the task can end. `more` are not in `files`, and `is_empty` says that the
/// task changed nothing else, so that it can only be closed.
pub fn ignored(files: &[PathBuf], more: usize, is_empty: bool) -> String {
    let when = if is_empty {
        "They are deleted with it when you close the task."
    } else {
        "They are no part of the change, and are deleted with the worktree when you merge it, \
         keep it as a branch or throw it away."
    };
    let files = names_and(files, more);
    format!("The worktree has files that git ignores: {files}. {when} Copy what you need first.")
}

/// That a fitted change takes lines from `tests` that the branch brought. A
/// check passes too where the agent changed what they expect.
fn tests_changed(tests: &[PathBuf]) -> Option<String> {
    (!tests.is_empty()).then(|| {
        format!(
            "It changes lines of tests that your branch brought or changed: {}. See whether they \
             still expect what you want.",
            names(tests)
        )
    })
}

/// That nobody knows whether a fitted change works with the branch. `has_one`
/// says whether the project has a command that could tell.
pub fn untested(has_one: bool) -> String {
    let says = "No command has tested the fitted files.";
    if has_one {
        return says.to_owned();
    }
    format!("{says} The project can have one, under “Check the work”.")
}

/// Why a change can't be merged, and what the person can do.
pub fn not_merged(why: &NotMerged) -> String {
    match why {
        NotMerged::ComesAfter { made_for } => format!(
            "It builds on a change that isn't merged. Decide about {} first, then about this one.",
            whose(made_for)
        ),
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
            "Your branch changed in the same places since: {}.",
            names(files)
        ),
        NotMerged::StillClashes(files) => format!(
            "Places where both changed are not put right yet, in {}.",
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

/// Whether the agent of a task can put right what keeps its change from
/// being merged, and in how many files.
pub fn can_be_fitted(change: &Change) -> Option<usize> {
    match &change.fits {
        Err(NotMerged::Clashes(files) | NotMerged::StillClashes(files)) => Some(files.len()),
        _ => None,
    }
}

/// Whether the change before the fitted one is there, which clashes, and the
/// fitted one is kept. Taking that one again costs nothing.
pub const fn keeps_the_fitted(change: &Change) -> bool {
    change.has_other_version && change.fitted.is_none()
}

/// What comes of taking the fitted change again that is kept, and of having
/// `who` fit the one before it once more.
pub fn fits_it_again(who: &str) -> String {
    format!(
        "Taking the fitted change again costs nothing. If you have {who} fit this one in once \
         more, that replaces it."
    )
}

/// What comes of having `who` fit its change to the branch.
pub fn fits_it(who: &str, files: usize) -> String {
    let files = match files {
        1 => "the file".to_owned(),
        2 => "the two files".to_owned(),
        many => format!("the {many} files"),
    };
    format!("{who} works on {files} again. You see the new change before anything is merged.")
}

/// Why nobody is asked to do that now.
pub const USED_UP: &str = "Its limit or the project's is used up, so its agent can't work on it. \
     Raise that first.";

/// The button that brings the change before back, or the fitted one again,
/// and what becomes of the one that is there.
pub const fn other_version(change: &Change) -> (&'static str, &'static str) {
    if change.fitted.is_some() {
        (
            "Go back to the change before",
            "What its agent did since is kept, and you can take it again",
        )
    } else {
        (
            "Take the fitted change again",
            "The change that is here now is kept, and you can come back to it",
        )
    }
}

/// Why a change was not fitted to the branch, or not put back.
pub fn not_fitted(why: &NotFitted) -> String {
    match why {
        NotFitted::NothingClashes => {
            "Nothing clashes with your branch any more. Look again.".to_owned()
        }
        NotFitted::NotNow(why) => not_merged(why),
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
                | TaskError::NotFitted(NotFitted::Failed(SINCE))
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
            format!("The change of task {number} is in your files now. Commit it yourself.")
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
    use serde_json::json;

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
    fn a_file_that_one_side_deleted_is_named_with_what_became_of_it() {
        let file = json!({
            "path": "words.py",
            "on_branch": "deleted",
            "in_change": { "renamed_to": "text.py" },
        });
        let file: NotMarked = serde_json::from_value(file).expect("it is one");
        let did = "words.py: your branch deleted it, and the agent renamed it to text.py.";
        assert_eq!(one_sided(&file, None), did);
        assert_eq!(
            one_sided(&file, Some(MadeOf::ComesBack)),
            format!("{did} This change brings it back.")
        );
        let mut file = file;
        file.path = "text.py".into();
        file.on_branch = SideDid::NeverHadIt;
        file.in_change = SideDid::RenamedFrom("words.py".into());
        assert_eq!(
            one_sided(&file, Some(MadeOf::New)),
            "text.py: your branch never had it, and the agent renamed words.py to it. This \
             change adds it."
        );
    }

    #[test]
    fn a_long_list_of_files_is_counted() {
        let files: Vec<PathBuf> = (1..=6).map(|n| format!("{n}.rs").into()).collect();
        assert_eq!(names(&files[..2]), "1.rs, 2.rs");
        assert_eq!(names(&files), "1.rs, 2.rs, 3.rs, 4.rs and 2 more");
        let says = ignored(&files[..1], 2, false);
        assert!(
            says.contains("git ignores: 1.rs and 2 more. They"),
            "{says}"
        );
        assert!(says.contains("throw it away"), "{says}");
        assert_eq!(tests_changed(&[]), None);
        let says = tests_changed(&files[..1]).expect("there is one");
        assert!(
            says.contains("your branch brought or changed: 1.rs."),
            "{says}"
        );
        let says = ignored(&files[..1], 0, true);
        assert!(says.contains("when you close the task"), "{says}");
    }

    #[test]
    fn a_change_that_is_another_by_now_is_told_from_one_that_does_not_fit() {
        let failed = NotMerged::Failed(WorktreeError::ChangedSince);
        assert!(changed_since(&NotDone::Said(TaskError::NotMerged(failed))));
        let clash = NotMerged::Clashes(vec!["a".into()]);
        assert!(!changed_since(&NotDone::Said(TaskError::NotMerged(clash))));
    }

    #[test]
    fn lines_are_counted_with_their_signs() {
        assert_eq!(lines_of(3, 0), "+3");
        assert_eq!(lines_of(0, 2), "−2");
        assert_eq!(lines_of(3, 2), "+3 −2");
    }
}
