//! What the page with the projects says.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::projects::work::{ProjectView, UnfinishedTasks};
use acton_ai::projects::{ProjectChangeError, ProjectFile, ProjectProblem};
use acton_ai::providers::ProviderInfo;

use crate::models::Place;
use crate::projects::Outcome;
use crate::trust::shown::one_line;
pub(in crate::ui::projects) use crate::ui::agents::{LINE_MAX, place_of, runs_at, sentence};

/// The page's name, at its top.
pub const NAME: &str = "Projects";

/// What the way to the page says when the pointer rests on it.
pub const WAY_IN_TIP: &str = "What you work on, with whom, and who may see it";

/// The same while something typed there is not saved.
pub const UNSAVED_TIP: &str = "What you typed there is not saved yet";

/// What a project is, at the top of the list.
pub const ABOUT: &str = "A project is a goal, the folder it is about, the agents that work on it, \
     and the providers that may see it. Each is a file of yours in ~/.agents/projects. Open one \
     to give its agents work.";

/// What stands in the place of the projects when there are none.
pub const NONE: &str = "There are no projects yet.";

/// What is said while the folder is looked at for the first time.
pub const LOOKING: &str = "Looking for projects…";

/// What the text of a file is for.
pub const AS_TEXT: &str = "The whole file: its settings between the two lines of dashes, and what \
     every agent is told under them.";

/// What the person is asked before what they typed is dropped.
pub const DROP: &str = "Drop what you changed? The file stays as it is.";

/// The same for a project that has no file yet.
pub const DROP_NEW: &str = "Drop this new project? What you typed is lost.";

/// Why nothing was saved in a project whose file is not there any more.
pub const GONE: &str = "The project's file is gone, so nothing was saved.";

/// Why a form without a name is not saved.
pub const NO_NAME: &str = "Give the project a name first.";

/// What a provider is called, and where it answers.
pub fn provider(name: &str, listed: &[ProviderInfo]) -> String {
    let shown = one_line(name, 60);
    let known = listed.iter().find(|known| known.name == name);
    known.map_or_else(
        || format!("{shown} · not set up"),
        |known| format!("{shown} · {}", runs_at(&Place::of(&known.location))),
    )
}

/// The providers of a setup to pick from, without their further models.
pub fn entries(listed: &[ProviderInfo]) -> Vec<Arc<str>> {
    let own = listed.iter().filter(|known| known.name == known.service);
    own.map(|known| Arc::from(known.name.as_str())).collect()
}

/// The folders of a project, as the list has them.
pub fn folders(folders: &[PathBuf], home: Option<&Path>) -> String {
    let shown = folders.iter().map(|folder| place_of(folder, home));
    let shown: Vec<_> = shown.collect();
    if shown.is_empty() {
        "No folder yet, so nobody can work on it".to_owned()
    } else {
        one_line(&shown.join(", "), LINE_MAX)
    }
}

/// Who works on it.
pub fn team(project: &ProjectFile) -> String {
    match project.team.as_deref() {
        None => "Every agent of yours can work on it".to_owned(),
        Some([]) => "No agent works on it".to_owned(),
        Some(team) => format!("Worked on by {}", one_line(&team.join(", "), LINE_MAX)),
    }
}

/// Who may see it.
pub fn seen_by(project: &ProjectFile) -> String {
    match project.providers.as_deref() {
        None => "Every provider you have set up may see it".to_owned(),
        Some([]) => "No provider may see it, so nobody can work on it".to_owned(),
        Some(named) => format!("Seen only by {}", one_line(&named.join(", "), LINE_MAX)),
    }
}

/// That a folder of a project can't be found.
pub const fn not_there(folders: usize) -> &'static str {
    if folders == 1 {
        "This folder isn't on this machine, so no agent can work in it."
    } else {
        "One of these folders isn't on this machine, so no agent can work in it."
    }
}

/// That settings in the file have no effect.
pub fn no_effect(project: &ProjectFile) -> Option<String> {
    let names = one_line(&project.unknown.join("”, “"), LINE_MAX);
    match project.unknown.len() {
        0 => None,
        1 => Some(format!("The setting “{names}” means nothing here.")),
        _ => Some(format!("The settings “{names}” mean nothing here.")),
    }
}

/// Why a file is no project.
pub fn problem(problem: &ProjectProblem) -> String {
    sentence(&problem.why.to_string())
}

/// What the person is asked before a file is deleted.
pub fn sure(found: &str, home: Option<&Path>, path: &Path) -> String {
    format!(
        "Delete the project {found}? Its file {} is gone for good then. Its folder stays as it is.",
        place_of(path, home)
    )
}

/// That a project was saved, and that it isn't kept that the person agreed to
/// the command in it.
pub fn not_agreed(name: &str, why: &str) -> String {
    format!(
        "Saved {name}. That you agreed to its command could not be kept, so its page asks you. {}",
        sentence(why)
    )
}

/// Why nothing came of a change, or `None` when it was made.
pub fn went_wrong(outcome: &Outcome) -> Option<String> {
    match outcome {
        Outcome::Saved(..) | Outcome::Removed => None,
        Outcome::NotChanged(ProjectChangeError::ChangedSince { .. }) => {
            Some("Not done: the file was changed outside the app in the meantime.".to_owned())
        }
        Outcome::NotChanged(ProjectChangeError::HasTasks(tasks)) => Some(has_tasks(*tasks)),
        Outcome::NotChanged(why) => Some(format!(
            "Nothing was changed. {}",
            sentence(&why.to_string())
        )),
        Outcome::Unknown => {
            Some("The engine did not say whether that was done. The list shows it.".to_owned())
        }
    }
}

/// Why a project can't be deleted, as far as the app knows its tasks.
pub fn why_it_stays(view: &ProjectView) -> Option<String> {
    let unfinished = view.unfinished();
    (unfinished.count() > 0).then(|| has_tasks(unfinished))
}

/// Why a project is not deleted that has work in it.
fn has_tasks(tasks: UnfinishedTasks) -> String {
    says_what_is_left(tasks.at_work, tasks.undecided, tasks.unreadable)
}

fn says_what_is_left(at_work: usize, undecided: usize, unreadable: usize) -> String {
    let some = |count: usize, one: &str, many: &str| match count {
        0 => None,
        1 => Some(format!("1 task {one}")),
        count => Some(format!("{count} tasks {many}")),
    };
    let has = [
        some(
            at_work,
            "is at work or waits to begin",
            "are at work or wait to begin",
        ),
        some(
            undecided,
            "waits for you to merge, keep, throw away or close it",
            "wait for you to merge, keep, throw away or close them",
        ),
        some(
            unreadable,
            "is from a newer version of the app",
            "are from a newer version of the app",
        ),
    ];
    let has: Vec<_> = has.into_iter().flatten().collect();
    format!(
        "The project was not deleted: {}. Open the project to see to that.",
        has.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use acton_ai::llm::ProviderConfig;

    use super::*;

    #[test]
    fn none_is_told_apart_from_all() {
        let mut project = ProjectFile::new("Shop");
        assert!(team(&project).starts_with("Every agent"));
        assert!(seen_by(&project).starts_with("Every provider"));
        project.team = Some(Vec::new());
        project.providers = Some(Vec::new());
        assert_eq!(team(&project), "No agent works on it");
        assert!(seen_by(&project).starts_with("No provider"));
        project.team = Some(vec!["builder".to_owned(), "scout".to_owned()]);
        project.providers = Some(vec!["local".to_owned()]);
        assert_eq!(team(&project), "Worked on by builder, scout");
        assert_eq!(seen_by(&project), "Seen only by local");
    }

    #[test]
    fn a_project_with_work_in_it_says_why_it_stays() {
        assert_eq!(
            says_what_is_left(0, 1, 0),
            "The project was not deleted: 1 task waits for you to merge, keep, throw away or \
             close it. Open the project to see to that."
        );
        let more = says_what_is_left(1, 2, 0);
        assert!(
            more.contains("1 task is at work or waits to begin, 2 tasks wait for you"),
            "{more}"
        );
    }

    #[test]
    fn a_provider_says_where_it_answers_or_that_nobody_set_it_up() {
        let hosted = ProviderConfig::openai("k").with_model("gpt-5.5");
        let listed = [ProviderInfo::of("chatgpt", &hosted)];
        assert!(provider("chatgpt", &listed).starts_with("chatgpt · at "));
        assert_eq!(provider("other", &listed), "other · not set up");
        assert_eq!(entries(&listed), [Arc::from("chatgpt")]);
    }

    #[test]
    fn folders_are_written_as_the_person_writes_them() {
        let home = Some(Path::new("/home/dana"));
        let one = [PathBuf::from("/home/dana/code/shop")];
        assert_eq!(folders(&one, home), "~/code/shop");
        assert!(folders(&[], home).starts_with("No folder yet"));
    }
}
