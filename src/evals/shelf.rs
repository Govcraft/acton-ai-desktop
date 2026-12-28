//! Where the results of the kept questions are, and which of them the next
//! ones are compared with.
//!
//! Each project has a folder of its own, and in it each asking has one. That
//! of an asking of several models has a folder for each of them.
//! Both are named by identifiers: a path in a name would tell more than it
//! has to, and the later of two askings is the one whose name sorts last.
//!
//! What is here reads and writes files, so it is called where waiting for a
//! disk holds nothing up.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use acton_ai::eval::{Answers, Baseline, EarlierResults, EvalFolder, EvalResults, TrialResult};
use mti::prelude::*;

use crate::library::owner;

/// The folder in which the engine keeps a record for each trial.
const RECORDS: &str = "records";

/// The prefix of the identifiers askings are named by.
const ASKING: &str = "asking";

/// The prefix of the ones projects are named by.
const PROJECT: &str = "project";

/// An earlier asking of the kept questions that came to its end.
#[derive(Clone, Debug, PartialEq)]
pub struct Earlier(EarlierResults);

impl From<EarlierResults> for Earlier {
    fn from(found: EarlierResults) -> Self {
        Self(found)
    }
}

impl Earlier {
    /// What it found.
    #[must_use]
    pub const fn results(&self) -> &EvalResults {
        &self.0.results
    }

    /// The file that is in.
    #[must_use]
    pub fn file(&self) -> &Path {
        &self.0.file
    }

    /// It as what a later one is compared with.
    #[must_use]
    pub const fn baseline(&self) -> &Baseline {
        self.0.baseline()
    }

    /// Every answer there was.
    pub fn answers(&self) -> impl Iterator<Item = &TrialResult> {
        self.results().cases.iter().flat_map(|case| &case.trials)
    }

    /// The model that answered, where the engine wrote it down.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.results().provider.get("model")?.as_str()
    }

    /// How many of a question's answers were right then. `None` for a
    /// question it did not have, or had no answer to that could be judged.
    #[must_use]
    pub fn of_case(&self, case: &str) -> Option<Answers> {
        let found = self.results().cases.iter().find(|then| then.id == case)?;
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

    /// Its results, among which the engine finds those that the next ones are
    /// compared with.
    #[must_use]
    pub fn results(&self) -> EvalFolder {
        EvalFolder::at(&self.folder)
    }
}

/// Takes away the folder of an asking that never began. Only empty folders
/// go, so nothing that was written is lost.
pub fn put_away(folder: &Path) {
    // Those of the models in it, where several were to be asked.
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = fs::remove_dir(entry.path().join(RECORDS));
            let _ = fs::remove_dir(entry.path());
        }
    }
    match fs::remove_dir(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            tracing::debug!(%error, "a folder for kept questions stays: something is in it");
        }
        _ => {}
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// The file the engine writes the results into.
    const RESULTS: &str = "results.json";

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

    /// An earlier asking with these results, read as the engine reads it.
    pub(crate) fn earlier(results: &Value) -> Earlier {
        let all = tempfile::tempdir().expect("a folder");
        let shelf = Shelf::of_project(all.path(), "/work/one");
        asked(&shelf, results);
        let job = results["job"].as_str().expect("a job");
        let cases = results["cases"].as_array().expect("cases").iter();
        let cases = cases.filter_map(|case| case["id"].as_str());
        let last = shelf.results().last(job, cases);
        last.expect("a whole asking").into()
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

        let last_time = |job: &str, case: &str| {
            let last = shelf.results().last(job, [case]);
            last.map(Earlier::from)
        };
        let earlier = last_time("chat", "b").expect("an earlier one");

        assert_eq!(earlier.file(), last.join(RESULTS));
        let then = earlier.of_case("b").expect("it was asked");
        assert_eq!((then.right, then.judged), (1, 1));
        assert_eq!(earlier.of_case("c"), None);
        assert_eq!(earlier.answers().count(), 2);
        assert_eq!(earlier.model(), Some("model-a"));
        assert_eq!(last_time("chat", "c"), None, "they share no question");
        assert_eq!(last_time("other", "a"), None);
    }

    #[test]
    fn each_project_has_its_own() {
        let all = tempfile::tempdir().expect("a folder");
        let one = Shelf::of_project(all.path(), "/work/one");
        asked(&one, &results("chat", &["a"]));

        let other = Shelf::of_project(all.path(), "/work/other");

        assert_eq!(one, Shelf::of_project(all.path(), "/work/one"));
        assert_eq!(other.results().last("chat", ["a"]), None);
    }

    #[test]
    fn only_an_empty_folder_is_put_away() {
        let all = tempfile::tempdir().expect("a folder");
        let shelf = Shelf::of_project(all.path(), "/work/one");
        let unused = shelf.new_asking().expect("a folder");
        fs::create_dir(unused.join(RECORDS)).expect("the folder of its records");
        let model = unused.join("a-model").join(RECORDS);
        fs::create_dir_all(model).expect("the folder of one of several models");
        let used = asked(&shelf, &results("chat", &["a"]));
        let kept = used.join("a-model");
        fs::create_dir(&kept).expect("the folder of one of several models");
        fs::write(kept.join(RESULTS), "{}").expect("its results");

        put_away(&unused);
        put_away(&used);

        assert!(!unused.exists());
        assert!(used.join(RESULTS).exists());
        assert!(kept.join(RESULTS).exists());
    }
}
