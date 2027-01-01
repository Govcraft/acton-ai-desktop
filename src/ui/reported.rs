//! What became of a project's tasks, before the answer of its coordinator
//! that heard of it. Nobody typed it, so it doesn't look like a message.

use acton_ai::projects::work::{ReportedLimit, ReportedState, TaskReport, TasksReported};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::{Div, SharedString, div};

use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown::one_line;

/// How much of what an agent said is shown. Its chat has all of it.
const SAID_MAX: usize = 280;

/// How much is shown of a name that the person or a model gave.
const NAME_MAX: usize = 60;

/// What became of a task, in words of the app's own.
fn became(report: &TaskReport) -> String {
    let number = report.task;
    let agent = report.agent.as_deref();
    let agent = agent.map_or_else(|| "The agent".to_owned(), |name| one_line(name, NAME_MAX));
    match &report.state {
        ReportedState::Answered { .. } => format!("{agent} answered in task {number}"),
        ReportedState::Failed { .. } => format!("Task {number} failed"),
        ReportedState::WaitsForTheUser => format!("Task {number} waits for you"),
        ReportedState::StoppedByTheUser => format!("You stopped task {number}"),
        ReportedState::BrokenOff => {
            format!("Task {number} broke off, because the program it ran in ended")
        }
        ReportedState::MergedByTheUser { branch } => {
            format!(
                "You merged task {number} into {}",
                one_line(branch, NAME_MAX)
            )
        }
        ReportedState::TakenByTheUser { .. } => {
            format!("You took the change of task {number} as edits to your files")
        }
        ReportedState::KeptByTheUser { branch } => {
            format!(
                "You kept task {number} as the branch {}",
                one_line(branch, NAME_MAX)
            )
        }
        ReportedState::ThrownAwayByTheUser => format!("You threw away what task {number} changed"),
        ReportedState::ClosedByTheUser => format!("You closed task {number}"),
        // And whatever a later engine has.
        _ => format!("Task {number} has news"),
    }
}

/// The words that came with it, on one line.
fn words(report: &TaskReport) -> Option<String> {
    let words = match &report.state {
        ReportedState::Answered { said } => said,
        ReportedState::Failed { why } => why,
        _ => &report.title,
    };
    let words = one_line(words, SAID_MAX);
    (!words.is_empty()).then_some(words)
}

/// What is said of the limit that a task has.
const fn limit(report: &TaskReport) -> Option<&'static str> {
    match report.limit {
        Some(ReportedLimit::UsedUp) => Some("Its limit is used up"),
        Some(ReportedLimit::Raised) => Some("You raised its limit"),
        _ => None,
    }
}

/// The news before an answer.
pub(super) fn before(told: Option<&TasksReported>, palette: Palette) -> Option<Div> {
    let told = told?;
    let reports = &told.reports;
    let small = |says: SharedString| {
        div()
            .typeset(Type::SMALL)
            .text_color(palette.mute)
            .child(says)
    };
    let raised = told.limit_raised.then(|| {
        div()
            .typeset(Type::UI_STRONG)
            .text_color(palette.ink)
            .child("You raised the project's limit")
    });
    let each = reports.iter().map(|report| {
        let color = match report.state {
            ReportedState::Failed { .. } => palette.bad,
            ReportedState::WaitsForTheUser => palette.warn,
            _ => palette.ink,
        };
        v_flex()
            .gap(space::S1)
            .child(
                div()
                    .typeset(Type::UI_STRONG)
                    .text_color(color)
                    .child(became(report)),
            )
            .children(words(report).map(|words| small(words.into())))
            .children(limit(report).map(|says| small(says.into())))
    });
    let is_news = !reports.is_empty() || told.limit_raised;
    is_news.then(|| {
        v_flex()
            .pl(size::INDENT)
            .gap(space::S3)
            .children(each)
            .children(raised)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report as the engine keeps it with the chat.
    fn report(line: &str) -> TaskReport {
        serde_json::from_str(line).expect("it is a report")
    }

    #[test]
    fn who_did_what_is_said_in_the_apps_own_words() {
        let answered = report(
            r#"{"task":3,"title":"Tests","agent":"tester","state":"answered","said":"All\npass."}"#,
        );
        assert_eq!(became(&answered), "tester answered in task 3");
        assert_eq!(words(&answered).as_deref(), Some("All pass."));

        let merged =
            report(r#"{"task":4,"title":"Tea","state":"merged_by_the_user","branch":"main"}"#);
        assert_eq!(became(&merged), "You merged task 4 into main");
        assert_eq!(words(&merged).as_deref(), Some("Tea"));

        // What is not committed is not merged.
        let taken = report(
            r#"{"task":4,"title":"Tea","state":"taken_by_the_user","branch":"main","limit":"raised"}"#,
        );
        assert!(became(&taken).contains("as edits"));
        assert_eq!(limit(&taken), Some("You raised its limit"));
        assert_eq!(limit(&merged), None);
    }
}
