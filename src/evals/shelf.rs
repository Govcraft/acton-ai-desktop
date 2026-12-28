//! Where the results of the kept questions are, and which of them the next
//! ones are compared with.
//!
//! Each project has a folder of its own, and in it each asking has one.
//! Both are named by identifiers: a path in a name would tell more than it
//! has to, and the later of two askings is the one whose name sorts last.
//!
//! What is here reads and writes files, so it is called where waiting for a
//! disk holds nothing up.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr as _;

use acton_ai::eval::{Answers, Baseline, EvalResults, TrialResult};
use mti::prelude::*;

use crate::library::owner;

/// The file the engine writes the results into.
const RESULTS: &str = "results.json";

/// The folder beside it with a record for each trial.
const RECORDS: &str = "records";

/// The prefix of the identifiers askings are named by.
const ASKING: &str = "asking";

/// The prefix of the ones projects are named by.
const PROJECT: &str = "project";

/// An earlier asking of the kept questions that came to its end.
#[derive(Clone, Debug, PartialEq)]
pub struct Earlier {
    /// What it found.
    pub results: EvalResults,
    /// The file that is in.
    pub file: PathBuf,
}

impl Earlier {
    /// It as what a later one is compared with. `None` where it is no
    /// measure for another.
    #[must_use]
    pub fn as_baseline(&self) -> Option<Baseline> {
        Baseline::of(self.file.display().to_string(), &self.results)
    }

    /// Every answer there was.
    pub fn answers(&self) -> impl Iterator<Item = &TrialResult> {
        self.results.cases.iter().flat_map(|case| &case.trials)
    }

    /// The model that answered, where the engine wrote it down.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.results.provider.get("model")?.as_str()
    }

    /// How many of a question's answers were right then. `None` for a
    /// question it did not have, or had no answer to that could be judged.
    #[must_use]
    pub fn of_case(&self, case: &str) -> Option<Answers> {
        let found = self.results.cases.iter().find(|then| then.id == case)?;
        Some(found.answers()).filter(|answers| answers.judged > 0)
    }
}

/// The folder with the results of one project's questions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shelf {
    folder: PathBuf,
}

impl Shelf {
    /// The one in `all` of the project that is known by `key`.
    #[must_use]
    pub fn of_project(all: &Path, key: &str) -> Self {
        let id = PROJECT.create_type_id_v5(NamespaceId::URL, key.as_bytes());
        Self {
            folder: all.join(id.as_str()),
        }
    }

    /// Makes the folder for a new asking, for its owner alone.
    ///
    /// # Errors
    ///
    /// When it cannot be made.
    pub fn new_asking(&self) -> io::Result<PathBuf> {
        let id = ASKING.create_type_id::<V7>();
        let folder = self.folder.join(id.as_str());
        owner::folder(&folder)?;
        Ok(folder)
    }

    /// The last asking of `job` that can be compared with one that has the
    /// questions `cases`. One that was stopped, that ran into a spend cap or
    /// that cannot be read is passed over.
    #[must_use]
    pub fn last(&self, job: &str, cases: &[&str]) -> Option<Earlier> {
        self.newest_first().into_iter().find_map(|folder| {
            let file = folder.join(RESULTS);
            let earlier = Earlier {
                results: EvalResults::read(&file).ok()?,
                file,
            };
            let baseline = earlier.as_baseline()?;
            (earlier.results.job == job && baseline.shares_a_case(cases.iter().copied()))
                .then_some(earlier)
        })
    }

    /// The folders of the askings. Whatever else lies there is left alone.
    fn newest_first(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return Vec::new();
        };
        let mut folders: Vec<PathBuf> = entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| is_asking(path))
            .collect();
        folders.sort_unstable_by(|one, other| other.cmp(one));
        folders
    }
}

fn is_asking(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    name.and_then(|name| MagicTypeId::from_str(name).ok())
        .is_some_and(|id| id.prefix().as_str() == ASKING)
}

/// Takes away the folder of an asking that never began. Only empty folders
/// go, so nothing that was written is lost.
pub fn put_away(folder: &Path) {
    for empty in [&folder.join(RECORDS), folder] {
        match fs::remove_dir(empty) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::debug!(%error, "a folder for kept questions stays: something is in it");
                return;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// Results as the engine writes them, with one passed trial for each of
    /// `cases`.
    pub(crate) fn results(job: &str, cases: &[&str]) -> Value {
        let trial = json!({
            "trial": 1, "passed": true, "duration_ms": 1000,
            "input_tokens": 10, "output_tokens": 5, "cost_microusd": 1000,
        });
        let count = cases.len();
        let cases: Vec<Value> = cases
            .iter()
            .map(|id| json!({"id": id, "passed": 1, "pass_rate": 1.0, "trials": [trial]}))
            .collect();
        json!({
            "schemaVersion": acton_ai::eval::RESULTS_LAYOUT,
            "acton_ai_version": "0.45.0",
            "job": job,
            "started_at": "2026-12-28T10:00:00Z",
            "duration_ms": 1000,
            "dataset": {"path": "cases.jsonl", "blake3": "", "cases": count},
            "trials_per_case": 1,
            "concurrency": 1,
            "provider": {"name": "local", "model": "model-a"},
            "summary": {
                "cases": count, "trials": count, "passed": count, "errors": 0,
                "pass_rate": 1.0, "pass_rate_stderr": null,
                "input_tokens": 10, "output_tokens": 5, "cost_usd": 0.002,
                "duration_ms": {"mean": 1000, "p50": 1000, "p95": 1000},
            },
            "verdict": {"passed": true, "undecided": false, "reasons": []},
            "cases": cases,
        })
    }

    fn asked(shelf: &Shelf, results: &Value) -> PathBuf {
        let folder = shelf.new_asking().expect("a folder");
        fs::write(folder.join(RESULTS), results.to_string()).expect("the results");
        folder
    }

    #[test]
    fn the_last_one_of_the_same_job_is_what_the_next_is_compared_with() {
        let all = tempfile::tempdir().expect("a folder");
        let shelf = Shelf::of_project(all.path(), "/work/one");
        asked(&shelf, &results("chat", &["a"]));
        let last = asked(&shelf, &results("chat", &["a", "b"]));
        asked(&shelf, &results("triage", &["a"]));
        let mut stopped = results("chat", &["a"]);
        stopped["interrupted"] = json!(true);
        asked(&shelf, &stopped);
        // One that never came to an end wrote nothing.
        shelf.new_asking().expect("a folder");

        let earlier = shelf.last("chat", &["b"]).expect("an earlier one");

        assert_eq!(earlier.file, last.join(RESULTS));
        let then = earlier.of_case("b").expect("it was asked");
        assert_eq!((then.right, then.judged), (1, 1));
        assert_eq!(earlier.of_case("c"), None);
        assert_eq!(earlier.answers().count(), 2);
        assert_eq!(earlier.model(), Some("model-a"));
        assert_eq!(shelf.last("chat", &["c"]), None, "they share no question");
        assert_eq!(shelf.last("other", &["a"]), None);
    }

    #[test]
    fn each_project_has_its_own() {
        let all = tempfile::tempdir().expect("a folder");
        let one = Shelf::of_project(all.path(), "/work/one");
        asked(&one, &results("chat", &["a"]));

        let other = Shelf::of_project(all.path(), "/work/other");

        assert_eq!(one, Shelf::of_project(all.path(), "/work/one"));
        assert_eq!(other.last("chat", &["a"]), None);
    }

    #[test]
    fn only_an_empty_folder_is_put_away() {
        let all = tempfile::tempdir().expect("a folder");
        let shelf = Shelf::of_project(all.path(), "/work/one");
        let unused = shelf.new_asking().expect("a folder");
        fs::create_dir(unused.join(RECORDS)).expect("the folder of its records");
        let used = asked(&shelf, &results("chat", &["a"]));
        fs::create_dir(used.join(RECORDS)).expect("the folder of its records");

        put_away(&unused);
        put_away(&used);

        assert!(!unused.exists());
        assert!(used.join(RESULTS).exists());
    }
}
