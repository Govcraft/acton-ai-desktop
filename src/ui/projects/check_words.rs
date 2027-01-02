//! What is said of the check of a task's work.

use std::path::PathBuf;

use acton_ai::projects::work::{
    AgentVerdict, CheckFailure, CheckOutcome, CheckStep, TaskCheck, Undecided,
};

use super::words::{LINE_MAX, sentence};
use crate::trust::shown::one_line;

/// How a command runs that checks the work, in the sandbox of the setup.
pub const CONFINED: &str = "It runs in the sandbox, as your agents' own commands do.";

/// The same where the setup turns the sandbox off.
pub const UNCONFINED: &str = "It runs without a sandbox, with all of your rights.";

/// What its form says of the command.
pub const COMMAND: &str = "A command that says whether a task's work is right, such as your tests. \
     It runs in the task's folder when its agent has answered and has changed files, and passes \
     when it ends with 0. When it fails, and passes without the change, the agent is told what \
     it printed and works on.";

/// What its form says of a second agent.
pub const CHECKER: &str = "Another agent that reads what was changed, and says whether it is right \
     and why. It can change nothing. What it uses counts for the limits of the task and of the \
     project. One on another model may see what the first one missed.";

/// What trying a command does.
pub const TRIES: &str = "Trying it runs it once in your own folder, as that is now. What it writes \
     stays there.";

/// Why a command can't be tried yet.
pub const SAVE_FIRST: &str = "To try it, save the project first";

/// What is said of an outcome that only a later engine knows.
const NOT_KNOWN: &str = "This version of the app can't say what came of the check.";

/// How good the news is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// The work is right.
    Good,
    /// It is not.
    Bad,
    /// Nobody knows.
    Open,
}

pub const fn tone(check: &TaskCheck) -> Tone {
    match check.outcome {
        CheckOutcome::Passed | CheckOutcome::NothingToCheck => Tone::Good,
        CheckOutcome::Failed(_)
        | CheckOutcome::Undecided(Undecided::NotFinished { failed: Some(_) }) => Tone::Bad,
        // And whatever word a later engine has for it.
        _ => Tone::Open,
    }
}

/// What came of a command that the person tried in a folder as it is.
pub fn tried(check: &TaskCheck) -> String {
    match &check.outcome {
        CheckOutcome::Passed | CheckOutcome::NothingToCheck => {
            "It passed: it ended with 0.".to_owned()
        }
        CheckOutcome::Failed(CheckFailure::TimeUp { .. }) => {
            format!(
                "{} No work can pass it in that time.",
                failed(&check.outcome)
            )
        }
        CheckOutcome::Failed(_) => format!(
            "{} Nobody changed anything yet, so it can't tell whether an agent's work is right.",
            failed(&check.outcome)
        ),
        CheckOutcome::Undecided(Undecided::Stopped) => "You stopped it.".to_owned(),
        CheckOutcome::Undecided(why) => sentence(&why.to_string()),
        _ => NOT_KNOWN.to_owned(),
    }
}

fn failed(outcome: &CheckOutcome) -> String {
    match outcome {
        CheckOutcome::Failed(failed) => format!("It failed: it {failed}."),
        _ => String::new(),
    }
}

/// What is done while a task's work is being checked.
pub const fn step(step: CheckStep) -> &'static str {
    match step {
        CheckStep::WithoutTheChange => {
            "Its check failed. It runs without the change now, to see whether that is why"
        }
        CheckStep::SecondAgent => "A second agent looks at its work",
        _ => "Its work is being checked",
    }
}

/// What came of the check, in a few words for a list. `None` where there is
/// nothing to say.
pub const fn short(check: &TaskCheck) -> Option<&'static str> {
    match check.outcome {
        CheckOutcome::Passed => Some("Its check passed"),
        CheckOutcome::Failed(_)
        | CheckOutcome::Undecided(Undecided::NotFinished { failed: Some(_) }) => {
            Some("Its check failed")
        }
        CheckOutcome::Undecided(Undecided::NotFinished { .. }) => {
            Some("Its check has not finished")
        }
        CheckOutcome::NothingToCheck => None,
        _ => Some("Not checked"),
    }
}

fn command(check: &TaskCheck) -> String {
    let command = check.command.as_deref().unwrap_or_default();
    format!("“{}”", one_line(command, LINE_MAX))
}

/// What came of the check, where the person decides about the work. `None`
/// for a task that changed nothing.
///
/// `is_refused` says that the person said no to its command, about which
/// nobody asks them again.
pub fn came(check: &TaskCheck, is_refused: bool) -> Option<String> {
    let after = sent_back(check.sent_back);
    Some(match &check.outcome {
        CheckOutcome::NothingToCheck => return None,
        CheckOutcome::Passed => {
            let after = after.map_or_else(String::new, |times| {
                format!(" Its agent was sent back to work {times} before.")
            });
            format!("The check passed: {}.{after}", by(check))
        }
        CheckOutcome::Failed(failed) => {
            let after = after.map_or_else(String::new, |times| {
                format!(" Its agent was sent back to work {times} and did not put it right.")
            });
            match failed {
                CheckFailure::SaidSo => format!("The check failed: {}.{after}", by(check)),
                failed => format!("The check failed: {} {failed}.{after}", command(check)),
            }
        }
        CheckOutcome::Undecided(Undecided::NotAgreed) if is_refused => format!(
            "The work was not checked, because you said that {} may not check work. You can allow \
             it where you change the project.",
            command(check)
        ),
        CheckOutcome::Undecided(why) => undecided(why, &command(check)),
        _ => NOT_KNOWN.to_owned(),
    })
}

/// Who says that the work is right, or wrong.
fn by(check: &TaskCheck) -> String {
    let command = check.command.as_ref().map(|_| command(check));
    let agent = check
        .by_agent
        .as_ref()
        .map(|said| format!("the agent {}", one_line(&said.agent, 60)));
    let wrong = matches!(check.outcome, CheckOutcome::Failed(CheckFailure::SaidSo));
    match (command, agent) {
        (None, Some(agent)) if wrong => format!("{agent} says that the work is not right"),
        (Some(command), Some(agent)) if wrong => {
            format!("{command} passed, and {agent} says that the work is not right")
        }
        (None, Some(agent)) => format!("{agent} says that the work is right"),
        (Some(command), Some(agent)) => {
            format!("{command}, and {agent} says that the work is right")
        }
        (Some(command), None) => command,
        (None, None) => String::new(),
    }
}

fn undecided(why: &Undecided, command: &str) -> String {
    match why {
        Undecided::NotAgreed => format!(
            "The work was not checked, because you have not agreed to {command}. The project's \
             page asks you."
        ),
        Undecided::NotFinished { failed: None } => "The check has not finished, so nobody can \
             tell whether the work is right."
            .to_owned(),
        Undecided::NotFinished {
            failed: Some(failed),
        } => format!(
            "The check has failed: {command} {failed}. It was to run without the change too, \
             which would say whether that is why, and has not finished."
        ),
        Undecided::Stopped => "The work is not checked: that was stopped.".to_owned(),
        Undecided::FailsWithoutToo(failed) => format!(
            "The check says nothing about this change: {command} {failed}, and it fails without \
             the change too."
        ),
        Undecided::NotPutBack { .. } => {
            format!("The work is not checked: {}", sentence(&why.to_string()))
        }
        why => format!(
            "Nobody can tell from the check whether the work is right. {}",
            sentence(&why.to_string())
        ),
    }
}

/// How sure the second agent was, and how closely it looked.
fn of_its_look(said: &AgentVerdict) -> impl Iterator<Item = String> + '_ {
    let agent = one_line(&said.agent, 60);
    let by_file = said.by_file.then(|| {
        format!(
            "The change is long, so {agent} was asked about whole files and not about each place. \
             It looked less closely."
        )
    });
    let taken_back = said.taken_back.iter().map(move |place| {
        format!(
            "{agent} first said that nobody asked for this, and took that back when it was asked \
             again. Look at it yourself: {}",
            one_line(place, LINE_MAX)
        )
    });
    taken_back.chain(by_file)
}

/// What else the person should know of it before they decide.
pub fn besides(check: &TaskCheck, has_changed: bool) -> Vec<String> {
    let files = |files: &[PathBuf]| {
        let files = files.iter().map(|file| file.to_string_lossy());
        one_line(&files.collect::<Vec<_>>().join(", "), LINE_MAX)
    };
    let is_checked = !matches!(
        check.outcome,
        CheckOutcome::Undecided(Undecided::NotPutBack { .. })
    );
    let changed = (has_changed && is_checked)
        .then(|| "The files have changed since it was checked.".to_owned());
    let wrote = (!check.wrote.is_empty()).then(|| {
        format!(
            "The command itself changed {}, which is in this change now.",
            files(&check.wrote)
        )
    });
    let deleted = (!check.deleted.is_empty()).then(|| {
        format!(
            "While it ran without the change, the command deleted {}, which git does not have.",
            files(&check.deleted)
        )
    });
    let said = check.by_agent.iter().flat_map(of_its_look);
    let of_command = changed.into_iter().chain(wrote).chain(deleted);
    said.chain(of_command).collect()
}

/// The commit that alone has the agent's files, when they are not back in
/// its worktree. Throwing the task away loses them then.
pub fn not_put_back(check: Option<&TaskCheck>) -> Option<&str> {
    match &check?.outcome {
        CheckOutcome::Undecided(Undecided::NotPutBack { commit, .. }) => Some(commit),
        _ => None,
    }
}

/// What the command printed, for a check that did not pass: each text with
/// what it is.
pub fn printed(check: &TaskCheck) -> Vec<(&'static str, &str)> {
    let is_of_no_use = matches!(
        check.outcome,
        CheckOutcome::Passed | CheckOutcome::Failed(CheckFailure::SaidSo)
    );
    if is_of_no_use {
        return Vec::new();
    }
    let without = check.printed_without.as_deref();
    let without = without.filter(|_| matches!(check.outcome, CheckOutcome::Undecided(_)));
    [
        ("WHAT IT PRINTED", Some(check.printed.as_str())),
        ("WITHOUT THE CHANGE", without),
    ]
    .into_iter()
    .filter_map(|(what, printed)| Some((what, printed?.trim_end())))
    .filter(|(_, printed)| !printed.is_empty())
    .collect()
}

fn sent_back(times: u8) -> Option<String> {
    match times {
        0 => None,
        1 => Some("once".to_owned()),
        2 => Some("twice".to_owned()),
        many => Some(format!("{many} times")),
    }
}

/// What the person is asked before a command checks any work. `place` is the
/// folder as they write it.
pub fn asks(place: &str) -> String {
    format!("The project has this command for {place}:")
}

/// That the person said no to the command below. `place` is the folder as they
/// write it.
pub fn refused(place: &str) -> String {
    format!("You said that this command may not check work in {place}:")
}

/// What comes of taking that back.
pub const ALLOWED: &str = "The command may check work now. What was not checked before can be \
     checked on the page about its change.";

/// What saying yes to a command means.
pub fn means(is_unconfined: bool) -> String {
    let runs = if is_unconfined { UNCONFINED } else { CONFINED };
    format!(
        "It would run each time an agent has answered and has changed files there. {runs} You are \
         asked again when it changes."
    )
}

/// What is asked before the change of a task is thrown away whose files are
/// only in git.
pub fn loses(commit: &str) -> String {
    let commit = commit.get(..12).unwrap_or(commit);
    format!(
        "The agent's files are not in its worktree. Only git has them, in the commit {commit}. \
         Throwing the task away loses them."
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn check(outcome: Value, more: Value) -> TaskCheck {
        let mut check = json!({ "outcome": outcome, "command": "make test" });
        if let (Some(check), Value::Object(more)) = (check.as_object_mut(), more) {
            check.extend(more);
        }
        serde_json::from_value(check).expect("it is a check")
    }

    #[test]
    fn a_check_says_who_says_so_and_how_often_its_agent_was_sent_back() {
        let passed = check(json!("passed"), json!({ "sent_back": 1 }));
        assert_eq!(
            came(&passed, false).as_deref(),
            Some("The check passed: “make test”. Its agent was sent back to work once before.")
        );
        let failed = json!({ "failed": { "exited": 2 } });
        let failed = check(failed, json!({ "sent_back": 2, "printed": "1 failed\n" }));
        assert_eq!(
            came(&failed, false).as_deref(),
            Some(
                "The check failed: “make test” ended with exit code 2. Its agent was sent back to \
                 work twice and did not put it right."
            )
        );
        assert_eq!(printed(&failed), [("WHAT IT PRINTED", "1 failed")]);
        assert_eq!(
            came(&check(json!("nothing_to_check"), json!({})), false),
            None
        );

        let verdict = json!({ "agent": "reviewer", "provider": "local", "why": "No test." });
        let said = json!({ "by_agent": verdict, "printed": "ok" });
        let said = check(json!({ "failed": "said_so" }), said);
        assert_eq!(
            came(&said, false).as_deref(),
            Some(
                "The check failed: “make test” passed, and the agent reviewer says that the \
                 work is not right."
            )
        );
        assert!(printed(&said).is_empty());
    }

    #[test]
    fn what_the_second_agent_was_not_sure_of_is_said() {
        let verdict = json!({
            "agent": "reviewer",
            "provider": "local",
            "why": "It works.",
            "taken_back": ["units.py, line 9: +round(km, 5)"],
            "by_file": true,
        });
        let said = check(json!("passed"), json!({ "by_agent": verdict }));
        let who = came(&said, false).expect("it passed");
        assert!(who.contains("the agent reviewer says that the work is right"));
        let besides = besides(&said, false);
        assert_eq!(besides.len(), 2, "{besides:?}");
        assert!(besides[0].ends_with("yourself: units.py, line 9: +round(km, 5)"));
        assert!(besides[1].ends_with("It looked less closely."));
    }

    #[test]
    fn a_check_that_was_cut_off_says_how_far_it_was() {
        let cut_off = |failed: Value| {
            let failed = json!({ "not_finished": { "failed": failed } });
            check(
                json!({ "undecided": failed }),
                json!({ "printed": "1 failed" }),
            )
        };
        let had_failed = cut_off(json!({ "exited": 1 }));
        assert_eq!(short(&had_failed), Some("Its check failed"));
        assert_eq!(tone(&had_failed), Tone::Bad);
        let says = came(&had_failed, false).expect("it says so");
        let begins = "The check has failed: “make test” ended with exit code 1.";
        assert!(says.starts_with(begins), "{says}");
        assert_eq!(printed(&had_failed), [("WHAT IT PRINTED", "1 failed")]);
        let was_running = cut_off(Value::Null);
        assert_eq!(short(&was_running), Some("Its check has not finished"));
        assert_eq!(tone(&was_running), Tone::Open);
    }

    #[test]
    fn a_command_that_was_refused_is_not_said_to_be_asked_about() {
        let open = check(json!({ "undecided": "not_agreed" }), json!({}));
        let asked = came(&open, false).expect("there is something to say");
        assert!(asked.contains("page asks you"), "{asked}");
        let refused = came(&open, true).expect("there is something to say");
        assert!(!refused.contains("asks you"), "{refused}");
        assert!(
            refused.contains("where you change the project"),
            "{refused}"
        );
    }

    #[test]
    fn files_that_only_git_has_are_named_before_they_go() {
        let outcome = json!({ "commit": "0123456789abcdef", "why": "the disk is full" });
        let outcome = json!({ "undecided": { "not_put_back": outcome } });
        let lost = check(outcome, json!({ "of": null, "deleted": [".env"] }));
        let commit = not_put_back(Some(&lost)).expect("they are not back");
        assert!(loses(commit).contains("in the commit 0123456789ab. "));
        let besides = besides(&lost, true);
        assert_eq!(besides.len(), 1, "{besides:?}");
        assert!(besides[0].contains("deleted .env, which git does not have"));
        assert_eq!(not_put_back(None), None);
    }

    #[test]
    fn a_command_that_fails_before_anybody_works_tells_nothing() {
        let failed = check(json!({ "failed": { "exited": 101 } }), json!({}));
        let says = tried(&failed);
        assert!(
            says.starts_with("It failed: it ended with exit code 101."),
            "{says}"
        );
        assert_eq!(tone(&failed), Tone::Bad);
        let stopped = check(json!({ "undecided": "stopped" }), json!({}));
        assert_eq!(tried(&stopped), "You stopped it.");
    }
}
