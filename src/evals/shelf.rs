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
use std::str::FromStr as _;

use acton_ai::eval::{Answers, Baseline, EvalResults, LineupResults, TrialResult};
use acton_ai::job::JobFacts;
use mti::prelude::*;

use crate::library::owner;

/// The file the engine writes the results into.
const RESULTS: &str = "results.json";

/// The one it writes those of several models side by side into. It says
/// where the results of each are.
const LINEUP: &str = "lineup.json";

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

    /// Whether it asked the same model in the same way.
    fn was_asked(&self, before: &AskedBefore) -> bool {
        let said = |value: &serde_json::Value, key: &str| {
            value
                .get(key)
                .and_then(|said| said.as_str().map(str::to_owned))
        };
        let results = &self.results;
        said(&results.provider, "name").as_deref() == Some(&before.provider)
            && said(&results.provider, "model") == before.model
            && said(&results.sampling, "reasoning_effort") == before.effort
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

/// How a model is asked, as far as it changes what its answers cost: who
/// serves it, which one it is, and for which effort.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskedBefore {
    provider: String,
    model: Option<String>,
    effort: Option<String>,
}

impl AskedBefore {
    /// As this job asks it.
    #[must_use]
    pub fn of(job: &JobFacts) -> Self {
        let effort = job.sampling.reasoning_effort;
        Self {
            provider: job.provider.clone(),
            model: job.model.clone(),
            effort: effort.map(|effort| effort.to_string()),
        }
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
        let mut folders = self.newest_first().into_iter();
        folders.find_map(|folder| read(folder.join(RESULTS), job, cases))
    }

    /// The same for one model, asked in the same way. It may have been asked
    /// alone or beside others.
    #[must_use]
    pub fn last_of(&self, job: &str, cases: &[&str], before: &AskedBefore) -> Option<Earlier> {
        let files = self.newest_first().into_iter().flat_map(|folder| {
            let beside_others = side_by_side(&folder.join(LINEUP));
            std::iter::once(folder.join(RESULTS)).chain(beside_others)
        });
        files
            .filter_map(|file| read(file, job, cases))
            .find(|earlier| earlier.was_asked(before))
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

/// Reads the results in `file`, if they are of `job` and have one of the
/// questions `cases`.
fn read(file: PathBuf, job: &str, cases: &[&str]) -> Option<Earlier> {
    let earlier = Earlier {
        results: EvalResults::read(&file).ok()?,
        file,
    };
    let baseline = earlier.as_baseline()?;
    (earlier.results.job == job && baseline.shares_a_case(cases.iter().copied())).then_some(earlier)
}

/// The files with the results of each of several models.
fn side_by_side(lineup: &Path) -> Vec<PathBuf> {
    let Ok(results) = LineupResults::read(lineup) else {
        return Vec::new();
    };
    let finished = results.finished.iter();
    finished
        .filter_map(|candidate| candidate.file_beside(lineup))
        .collect()
}

fn is_asking(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    name.and_then(|name| MagicTypeId::from_str(name).ok())
        .is_some_and(|id| id.prefix().as_str() == ASKING)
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
    use acton_ai::eval::LineupEntry;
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
    fn a_model_is_found_where_it_was_asked_alone_or_beside_others() {
        let all = tempfile::tempdir().expect("a folder");
        let shelf = Shelf::of_project(all.path(), "/work/one");
        let of = |model: &str, effort: Option<&str>| {
            let mut results = results("chat", &["a"]);
            results["provider"]["model"] = json!(model);
            results["sampling"] = json!({ "reasoning_effort": effort });
            results
        };
        let before = |model: &str, effort: Option<&str>| AskedBefore {
            provider: "local".to_owned(),
            model: Some(model.to_owned()),
            effort: effort.map(str::to_owned),
        };
        let alone = asked(&shelf, &of("model-a", None));
        let folder = shelf.new_asking().expect("a folder");
        let entries = [("b", None), ("b-high", Some("high"))].map(|(name, effort)| {
            let results = of("model-b", effort);
            fs::create_dir(folder.join(name)).expect("the folder of the model");
            let file = format!("{name}/{RESULTS}");
            fs::write(folder.join(&file), results.to_string()).expect("its results");
            let results = serde_json::from_value(results).expect("results");
            LineupEntry::new(name, results).saved_as(file)
        });
        let lineup = LineupResults::of(entries).expect("they answered the same questions");
        let lineup = serde_json::to_string(&lineup).expect("the line-up");
        fs::write(folder.join(LINEUP), lineup).expect("the line-up");

        let found = |before: &AskedBefore| {
            let earlier = shelf.last_of("chat", &["a"], before);
            earlier.map(|earlier| earlier.file)
        };

        assert_eq!(found(&before("model-a", None)), Some(alone.join(RESULTS)));
        let high = found(&before("model-b", Some("high")));
        assert_eq!(high, Some(folder.join("b-high").join(RESULTS)));
        assert_eq!(found(&before("model-a", Some("high"))), None);
        // One model alone is compared with what one model alone answered.
        let last = shelf.last("chat", &["a"]).map(|earlier| earlier.file);
        assert_eq!(last, Some(alone.join(RESULTS)));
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
