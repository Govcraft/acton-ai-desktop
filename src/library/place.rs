//! Where the chats are kept.
//!
//! One rule decides it, as a pure function, so it can be read and tested
//! in one place: a run that is not the person's own never opens the
//! person's chats.

use std::io;
use std::path::{Path, PathBuf};

use acton_ai::agreements::shared_file;
use acton_ai::projects::work;
use acton_ai::record::ChatFiles;
use acton_ai::worktrees::WorktreesConfig;

use super::owner;
use crate::setup::APP;
use crate::tasks;

/// The file the chats are kept in.
const FILE: &str = "chats.db";

/// The file of a run against a stand-in for OpenAI.
const STAND_IN_FILE: &str = "chats-stand-in.db";

/// The file a trial keeps the person's answers about a project's files in,
/// beside its chats.
const ANSWERS: &str = "agreed-files.jsonl";

/// The same, of a run against a stand-in for OpenAI.
const STAND_IN_ANSWERS: &str = "agreed-files-stand-in.jsonl";

/// The file a trial keeps the facts about its projects in, beside its
/// chats.
const FACTS: &str = "project-memory.db";

/// The folder the answers to the projects' kept questions are in, beside
/// the chats.
const EVALS: &str = "evals";

/// What the folders beside the chats of a run against a stand-in for OpenAI
/// have after their names.
const STAND_IN_FOLDER: &str = "-stand-in";

/// The variable that names a folder to keep the chats in instead.
pub const FOLDER_VARIABLE: &str = "ACTON_AI_DESKTOP_CHATS";

/// Why a run keeps its chats only while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsaved {
    /// The model built into the app answers. Its chats are for looking at
    /// the app, not for keeping.
    Scripted,
    /// A build that a script can drive. It is for trying the app out and
    /// must never open the person's chats.
    Driven,
    /// The system has no place for the app's data.
    NoDataFolder,
}

/// Where a run keeps its chats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// In this file, which only its owner can read.
    File(PathBuf),
    /// Nowhere: they are gone when the app closes.
    Memory(Unsaved),
}

/// Where the copies of the files that chats change are kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopiesPlace {
    /// The folder, which has one for each conversation.
    pub folder: PathBuf,
    /// The file of the chats they belong to.
    pub chats: PathBuf,
}

impl Place {
    /// The folders of what is kept of the chats beside their file: the
    /// records of their turns, the copies of the files they changed, and
    /// whatever else the engine keeps of a chat. They have the names the
    /// engine gives them, and a run against a stand-in has its own. `None`
    /// where the chats are kept nowhere, because each of them holds what was
    /// said or what was in a file.
    #[must_use]
    pub fn files(&self) -> Option<ChatFiles> {
        let Self::File(file) = self else {
            return None;
        };
        let mut files = ChatFiles::beside(file);
        if is_stand_in(file) {
            for folder in [
                &mut files.turns,
                &mut files.runs,
                &mut files.kept_files,
                &mut files.typed,
            ] {
                folder.as_mut_os_string().push(STAND_IN_FOLDER);
            }
        }
        Some(files)
    }

    /// The folder for the answers to the kept questions of the projects.
    /// `None` where the chats are kept nowhere: the answers are not either.
    #[must_use]
    pub fn evals(&self) -> Option<PathBuf> {
        let Self::File(file) = self else {
            return None;
        };
        let mut folder = file.with_file_name(EVALS);
        if is_stand_in(file) {
            folder.as_mut_os_string().push(STAND_IN_FOLDER);
        }
        Some(folder)
    }

    /// Where the copies of the files that the chats' tools change are kept.
    /// `None` where the chats are kept nowhere.
    #[must_use]
    pub fn copies(&self) -> Option<CopiesPlace> {
        let Self::File(file) = self else {
            return None;
        };
        Some(CopiesPlace {
            folder: self.files()?.kept_files,
            chats: file.clone(),
        })
    }
}

/// Whether these are the chats of a run against a stand-in for OpenAI.
fn is_stand_in(chats: &Path) -> bool {
    chats.file_name().is_some_and(|name| name == STAND_IN_FILE)
}

/// What kind of run this is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Run {
    /// The built-in scripted model answers.
    pub scripted: bool,
    /// The build lets a script drive the window.
    pub driven: bool,
    /// OpenAI is a stand-in on this machine.
    pub stand_in: bool,
}

/// Where a run keeps its chats.
///
/// A folder that was named wins: that is how a trial or a driven build
/// keeps chats at all, in a folder of its own. Otherwise only the person's
/// own run, on a real model, uses the person's folder.
#[must_use]
pub fn place(data_dir: Option<&Path>, named: Option<&Path>, run: Run) -> Place {
    let file = if run.stand_in { STAND_IN_FILE } else { FILE };
    if let Some(folder) = named {
        return Place::File(folder.join(file));
    }
    if run.scripted {
        return Place::Memory(Unsaved::Scripted);
    }
    if run.driven {
        return Place::Memory(Unsaved::Driven);
    }
    data_dir.map_or(Place::Memory(Unsaved::NoDataFolder), |dir| {
        Place::File(dir.join(APP).join(file))
    })
}

/// Where this run of the app keeps its chats on this machine.
#[must_use]
pub fn place_here(scripted: bool) -> Place {
    place(
        dirs::data_dir().as_deref(),
        named_here().as_deref(),
        run_here(scripted),
    )
}

/// What kind of run this is, on this machine.
fn run_here(scripted: bool) -> Run {
    Run {
        scripted,
        driven: cfg!(feature = "driver"),
        stand_in: crate::account::service::stand_in_here().is_some(),
    }
}

/// Where a run finds what is remembered about projects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Facts {
    /// Where the `acton-ai` command has them: the two share them.
    Shared,
    /// In this file, which nothing else uses.
    File(PathBuf),
    /// Nowhere: they are gone when the app closes.
    Unsaved,
}

/// Where a run finds what is remembered about projects.
///
/// The rule is the one for the chats. A folder that was named wins, so a
/// trial has facts of its own beside its chats. Otherwise only the
/// person's own run, on a real model, uses the person's facts.
#[must_use]
pub fn facts(named: Option<&Path>, run: Run) -> Facts {
    let Run {
        scripted,
        driven,
        stand_in,
    } = run;
    match named {
        Some(folder) => Facts::File(folder.join(FACTS)),
        None if scripted || driven || stand_in => Facts::Unsaved,
        None => Facts::Shared,
    }
}

/// Where this run of the app finds what is remembered about projects.
#[must_use]
pub fn facts_here(scripted: bool) -> Facts {
    facts(named_here().as_deref(), run_here(scripted))
}

/// The file a run keeps the person's answers about a project's files in.
/// `None` for a run that keeps none.
///
/// The rule is the one for the chats. A folder that was named wins, so a
/// trial has answers of its own beside its chats, and so does a run against
/// a stand-in. Otherwise only the person's own run, on a real model, uses
/// the person's answers: they are in `shared`, which the `acton-ai` command
/// uses too, so a file is asked about once.
#[must_use]
pub fn answers(
    data_dir: Option<&Path>,
    named: Option<&Path>,
    run: Run,
    shared: Option<PathBuf>,
) -> Option<PathBuf> {
    let beside = if run.stand_in {
        STAND_IN_ANSWERS
    } else {
        ANSWERS
    };
    if let Some(folder) = named {
        return Some(folder.join(beside));
    }
    match run {
        Run { scripted: true, .. } | Run { driven: true, .. } => None,
        Run { stand_in: true, .. } => data_dir.map(|dir| dir.join(APP).join(beside)),
        Run { .. } => shared,
    }
}

/// The file this run of the app keeps the person's answers in.
#[must_use]
pub fn answers_here(scripted: bool) -> Option<PathBuf> {
    answers(
        dirs::data_dir().as_deref(),
        named_here().as_deref(),
        run_here(scripted),
        shared_file(),
    )
}

/// The folders with the tasks of a trial and with their worktrees, beside
/// its chats.
const TASKS: [&str; 2] = ["tasks", "worktrees"];

/// Where a run keeps what agents are given to do in projects. `None` for a
/// run that keeps nothing.
///
/// The rule is the one for the chats. A folder that was named wins, so a
/// trial has tasks of its own beside its chats. Otherwise only the person's
/// own run, on a real model, uses the person's: they are in `shared`, which
/// the `acton-ai` command uses too, so a task can go on in either.
#[must_use]
pub fn tasks(
    data_dir: Option<&Path>,
    named: Option<&Path>,
    run: Run,
    shared: Option<tasks::Places>,
) -> Option<tasks::Places> {
    let end = if run.stand_in { STAND_IN_FOLDER } else { "" };
    let beside = |folder: &Path| {
        let [tasks, worktrees] = TASKS.map(|name| folder.join(format!("{name}{end}")));
        tasks::Places { tasks, worktrees }
    };
    if let Some(folder) = named {
        return Some(beside(folder));
    }
    match run {
        Run { scripted: true, .. } | Run { driven: true, .. } => None,
        Run { stand_in: true, .. } => data_dir.map(|dir| beside(&dir.join(APP))),
        Run { .. } => shared,
    }
}

/// Where this run of the app keeps what agents are given to do.
#[must_use]
pub fn tasks_here(scripted: bool) -> Option<tasks::Places> {
    let shared = work::default_place().zip(WorktreesConfig::default_place());
    tasks(
        dirs::data_dir().as_deref(),
        named_here().as_deref(),
        run_here(scripted),
        shared.map(|(tasks, worktrees)| tasks::Places { tasks, worktrees }),
    )
}

/// The file in the command's folder that held the answers about projects'
/// setup files before there was one for all of them.
const AGREED_BEFORE: &str = "agreed-project-configs";

/// The folders of the app's own files and of what the person agreed to,
/// whatever this run uses: the app's folder in `data_dir`, the one that was
/// `named` instead, the one of the file `shared` with the command, and the
/// file in the command's own folder `config` where it kept such answers
/// before. The command still reads that one.
///
/// The chats are there, and what the person answered about a project's
/// files. An answer counts in every later chat, so no chat's file tools may
/// write one, not even in a run that keeps no answers itself.
#[must_use]
pub fn folders(
    data_dir: Option<&Path>,
    named: Option<&Path>,
    shared: Option<&Path>,
    config: Option<&Path>,
) -> Vec<PathBuf> {
    data_dir
        .map(|dir| dir.join(APP))
        .into_iter()
        .chain(named.map(Path::to_path_buf))
        .chain(shared.and_then(Path::parent).map(Path::to_path_buf))
        .chain(config.map(|dir| dir.join(AGREED_BEFORE)))
        .collect()
}

/// The folders of the app's own files and of what the person agreed to, on
/// this machine.
#[must_use]
pub fn folders_here() -> Vec<PathBuf> {
    folders(
        dirs::data_dir().as_deref(),
        named_here().as_deref(),
        shared_file().as_deref(),
        acton_ai::config::xdg_config_dir().as_deref(),
    )
}

/// The folder this run was told to keep its chats in.
fn named_here() -> Option<PathBuf> {
    std::env::var_os(FOLDER_VARIABLE)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
}

/// How many copies of one version's chats can stand beside the file.
const MOST_COPIES: u32 = 100;

/// The name of the copy that is taken of the chats before a newer engine
/// changes how they are kept: beside the file, named after the version of
/// the layout they were found in. `attempt` counts from 1, for when a copy
/// from an earlier try is already there.
#[must_use]
pub fn copy_name(file: &Path, found: u32, attempt: u32) -> PathBuf {
    let stem = file
        .file_stem()
        .map_or_else(|| "chats".into(), |stem| stem.to_string_lossy());
    let again = if attempt > 1 {
        format!(".{attempt}")
    } else {
        String::new()
    };
    file.with_file_name(format!("{stem}.before-upgrade-from-{found}{again}.db"))
}

/// Makes the empty file a copy of the chats goes into, for its owner
/// alone, and says where it is. A copy that is already there is never
/// written over: the next free name is taken.
///
/// # Errors
///
/// When the file cannot be made, or every name is taken.
pub fn new_copy(file: &Path, found: u32) -> io::Result<PathBuf> {
    for attempt in 1..=MOST_COPIES {
        let copy = copy_name(file, found, attempt);
        match owner::new_file(&copy) {
            Ok(_) => return Ok(copy),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "there are too many copies of the chats beside their file already",
    ))
}

/// Makes the file and its folder, for their owner alone.
///
/// The store would make the file itself, readable by whoever the system
/// lets read new files. So it is made here first, and a file that is
/// already there is closed to everybody else again. The store's journal
/// beside it takes its permissions from the file.
///
/// # Errors
///
/// When the folder or the file cannot be made or closed.
pub fn prepare(file: &Path) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        owner::folder(folder)?;
    }
    owner::file(file).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = "/home/dana/.local/share";

    fn own() -> Run {
        Run::default()
    }

    #[test]
    fn only_the_persons_own_run_uses_the_shared_facts() {
        assert_eq!(facts(None, own()), Facts::Shared);
        let trials = [
            Run {
                scripted: true,
                ..own()
            },
            Run {
                driven: true,
                ..own()
            },
            Run {
                stand_in: true,
                ..own()
            },
        ];
        for run in trials {
            assert_eq!(facts(None, run), Facts::Unsaved, "{run:?}");
            // A folder that was named has facts of its own.
            assert_eq!(
                facts(Some(Path::new("/tmp/trial")), run),
                Facts::File(PathBuf::from("/tmp/trial/project-memory.db")),
                "{run:?}"
            );
        }
        assert_eq!(
            facts(Some(Path::new("/tmp/trial")), own()),
            Facts::File(PathBuf::from("/tmp/trial/project-memory.db"))
        );
    }

    #[test]
    fn the_persons_own_run_keeps_its_chats_in_the_apps_data_folder() {
        assert_eq!(
            place(Some(Path::new(DATA)), None, own()),
            Place::File(PathBuf::from(
                "/home/dana/.local/share/acton-ai-desktop/chats.db"
            ))
        );
    }

    #[test]
    fn every_run_knows_the_folders_the_app_keeps_its_files_in() {
        let own = PathBuf::from("/home/dana/.local/share/acton-ai-desktop");
        let named = Path::new("/trial");

        assert_eq!(
            folders(Some(Path::new(DATA)), None, None, None),
            std::slice::from_ref(&own)
        );
        assert_eq!(
            folders(
                Some(Path::new(DATA)),
                Some(named),
                Some(Path::new("/config/agreed/files.jsonl")),
                Some(Path::new("/config")),
            ),
            [
                own,
                named.to_path_buf(),
                PathBuf::from("/config/agreed"),
                PathBuf::from("/config/agreed-project-configs"),
            ]
        );
        assert!(folders(None, None, None, None).is_empty());
    }

    #[test]
    fn a_driven_build_never_opens_the_persons_chats() {
        let driven = Run {
            driven: true,
            ..own()
        };
        assert_eq!(
            place(Some(Path::new(DATA)), None, driven),
            Place::Memory(Unsaved::Driven)
        );
        // It keeps chats when it is given a folder of its own.
        assert_eq!(
            place(Some(Path::new(DATA)), Some(Path::new("/tmp/trial")), driven),
            Place::File(PathBuf::from("/tmp/trial/chats.db"))
        );
    }

    #[test]
    fn a_trials_answers_are_not_the_persons() {
        let shared = Path::new("/config/agreed/files.jsonl");
        let trial = Path::new("/trial");
        let kept = |named, run| {
            answers(
                Some(Path::new(DATA)),
                named,
                run,
                Some(shared.to_path_buf()),
            )
        };
        let stand_in = Run {
            stand_in: true,
            ..own()
        };
        let driven = Run {
            driven: true,
            ..own()
        };
        let scripted = Run {
            scripted: true,
            ..own()
        };

        assert_eq!(kept(None, own()).as_deref(), Some(shared));
        for run in [own(), stand_in, driven, scripted] {
            // A folder of its own keeps every other run off the person's.
            let named = kept(Some(trial), run).expect("a place in the folder");
            assert_eq!(named.parent(), Some(trial));
        }
        assert_eq!(
            kept(None, stand_in),
            Some(PathBuf::from(DATA).join(APP).join(STAND_IN_ANSWERS))
        );
        assert_eq!(kept(None, driven), None);
        assert_eq!(kept(None, scripted), None);
        // A system with no place for them has none.
        assert_eq!(answers(None, None, own(), None), None);
    }

    #[test]
    fn a_trials_tasks_are_not_the_persons() {
        let shared = tasks::Places {
            tasks: PathBuf::from("/data/acton-ai/tasks"),
            worktrees: PathBuf::from("/data/acton-ai/worktrees"),
        };
        let kept = |named, run| {
            let data = Some(Path::new(DATA));
            tasks(data, named, run, Some(shared.clone()))
        };
        let stand_in = Run {
            stand_in: true,
            ..own()
        };
        let driven = Run {
            driven: true,
            ..own()
        };
        let scripted = Run {
            scripted: true,
            ..own()
        };
        let trial = Path::new("/trial");

        assert_eq!(kept(None, own()), Some(shared.clone()));
        for run in [own(), stand_in, driven, scripted] {
            let named = kept(Some(trial), run).expect("a place in the folder");
            assert_eq!(named.tasks.parent(), Some(trial));
            assert_eq!(named.worktrees.parent(), Some(trial));
        }
        let beside = kept(None, stand_in).expect("a place of its own");
        assert_eq!(
            beside.tasks,
            Path::new(DATA).join(APP).join("tasks-stand-in")
        );
        assert_eq!(kept(None, driven), None);
        assert_eq!(kept(None, scripted), None);
    }

    #[test]
    fn the_scripted_model_keeps_nothing() {
        let scripted = Run {
            scripted: true,
            ..own()
        };
        assert_eq!(
            place(Some(Path::new(DATA)), None, scripted),
            Place::Memory(Unsaved::Scripted)
        );
    }

    #[test]
    fn a_run_against_a_stand_in_has_a_file_of_its_own() {
        let stand_in = Run {
            stand_in: true,
            ..own()
        };
        assert_eq!(
            place(Some(Path::new(DATA)), None, stand_in),
            Place::File(PathBuf::from(
                "/home/dana/.local/share/acton-ai-desktop/chats-stand-in.db"
            ))
        );
    }

    #[test]
    fn what_is_kept_of_the_chats_is_beside_the_file_they_are_in() {
        let folders_of = |named, run| {
            place(Some(Path::new(DATA)), named, run)
                .files()
                .map(|files| files.all().map(Path::to_path_buf))
        };
        let named = |folder: &Path, names: [&str; 4]| Some(names.map(|name| folder.join(name)));
        let stand_in = Run {
            stand_in: true,
            ..own()
        };
        let app = Path::new(DATA).join(APP);

        let names = ["turns", "again", "kept", "typed"];
        assert_eq!(folders_of(None, own()), named(&app, names));
        assert_eq!(
            folders_of(None, stand_in),
            named(
                &app,
                [
                    "turns-stand-in",
                    "again-stand-in",
                    "kept-stand-in",
                    "typed-stand-in"
                ]
            )
        );
        let trial = Path::new("/tmp/trial");
        assert_eq!(folders_of(Some(trial), own()), named(trial, names));
        // The tools are kept out of the folder they are in.
        let closed = folders(Some(Path::new(DATA)), None, None, None);
        assert!(closed.contains(&app));
        // Chats that are kept nowhere leave nothing beside them either.
        assert_eq!(Place::Memory(Unsaved::Driven).files(), None);
    }

    #[test]
    fn the_answers_to_the_kept_questions_are_beside_the_chats() {
        let evals = |run| place(Some(Path::new(DATA)), None, run).evals();
        let app = Path::new(DATA).join(APP);
        let stand_in = Run {
            stand_in: true,
            ..own()
        };

        assert_eq!(evals(own()), Some(app.join("evals")));
        assert_eq!(evals(stand_in), Some(app.join("evals-stand-in")));
        assert_eq!(Place::Memory(Unsaved::Driven).evals(), None);
    }

    #[test]
    fn the_copies_of_changed_files_are_beside_the_chats_they_are_of() {
        let copies = |run| place(Some(Path::new(DATA)), None, run).copies();
        let app = Path::new(DATA).join(APP);
        let stand_in = Run {
            stand_in: true,
            ..own()
        };

        assert_eq!(
            copies(own()),
            Some(CopiesPlace {
                folder: app.join("kept"),
                chats: app.join("chats.db"),
            })
        );
        assert_eq!(
            copies(stand_in),
            Some(CopiesPlace {
                folder: app.join("kept-stand-in"),
                chats: app.join("chats-stand-in.db"),
            })
        );
        assert_eq!(Place::Memory(Unsaved::Driven).copies(), None);
    }

    #[test]
    fn with_no_place_for_data_nothing_is_kept() {
        assert_eq!(
            place(None, None, own()),
            Place::Memory(Unsaved::NoDataFolder)
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_file_and_a_folder_made_for_it_are_their_owners_alone() {
        use std::os::unix::fs::PermissionsExt as _;

        let scratch = tempfile::tempdir().expect("a scratch folder");
        let folder = scratch.path().join("acton-ai-desktop");
        let file = folder.join(FILE);

        prepare(&file).expect("the file is made");
        let mode = |path: &Path| {
            std::fs::metadata(path)
                .expect("it exists")
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&file), 0o600);

        // A file somebody opened up is closed again, and keeps what it has.
        std::fs::write(&file, b"kept").expect("written");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("opened up");
        prepare(&file).expect("the file is closed again");
        assert_eq!(mode(&file), 0o600);
        assert_eq!(std::fs::read(&file).expect("read"), b"kept");
    }

    #[test]
    fn a_copy_stands_beside_the_file_and_says_which_version_it_is_of() {
        let file = Path::new("/home/dana/.local/share/acton-ai-desktop/chats.db");
        assert_eq!(
            copy_name(file, 9, 1),
            Path::new("/home/dana/.local/share/acton-ai-desktop/chats.before-upgrade-from-9.db")
        );
        // A second copy of the same version does not take the first one's
        // name.
        assert_eq!(
            copy_name(file, 9, 2),
            Path::new("/home/dana/.local/share/acton-ai-desktop/chats.before-upgrade-from-9.2.db")
        );
        assert_eq!(
            copy_name(Path::new("/tmp/trial/chats-stand-in.db"), 6, 1),
            Path::new("/tmp/trial/chats-stand-in.before-upgrade-from-6.db")
        );
    }

    #[test]
    fn a_copy_that_is_there_is_never_written_over() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let file = folder.path().join("chats.db");
        let first = new_copy(&file, 9)?;
        let second = new_copy(&file, 9)?;
        assert_eq!(first, copy_name(&file, 9, 1));
        assert_eq!(second, copy_name(&file, 9, 2));
        assert!(first.is_file() && second.is_file());
        Ok(())
    }
}
