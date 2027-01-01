//! What came of the check of a task's work, where the person decides about
//! its change, and having it checked again.

use acton_ai::approval::make_safe;
use acton_ai::projects::work::{CheckOutcome, TaskCheck, TaskStage, TaskView, Undecided};
use acton_ai::worktrees::Change;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Div, SharedString};

use super::change::before_line;
use super::change_words::Bears;
use super::{Asked, Board, FromBoard, Part};
use crate::tasks::Order;
use crate::theme::{Palette, size, space};
use crate::trust::shown::one_line;
use crate::ui::calls::label;
use crate::ui::check::said;
use crate::ui::projects::check_words::{self, Tone};
use crate::ui::projects::{checks, limit};
use crate::ui::{scrolls, sent};

/// The check of a task that has answered, or that broke off when the app
/// ended, unless there was nothing to check.
pub(super) fn of(view: &TaskView) -> Option<&TaskCheck> {
    let rests = matches!(
        view.task.stage,
        TaskStage::Answered { .. } | TaskStage::BrokenOff
    );
    let check = view.task.check.as_ref().filter(|_| rests)?;
    (check.outcome != CheckOutcome::NothingToCheck).then_some(check)
}

/// How the check came out, in a few words with their color.
pub(super) fn in_short(view: &TaskView, palette: Palette) -> Option<Div> {
    let check = of(view)?;
    let color = checks::colored(check_words::tone(check), palette);
    Some(said(check_words::short(check)?, color))
}

impl Board {
    /// Whether the work of a task can be checked now, for the first time or
    /// once more.
    fn can_be_checked(&self, view: &TaskView) -> bool {
        let project = &self.project.project;
        let has_any = project.check.is_some() || project.checker.is_some();
        let is_answered = matches!(view.task.stage, TaskStage::Answered { .. });
        is_answered && view.task.worktree.is_some() && !view.now.is_at_work() && has_any
    }

    /// Whether the check says that the work is right, or nothing was checked.
    /// Where it isn't, or nobody can tell, a merge is not what the page
    /// leads to.
    pub(super) fn may_be_right(&self, number: u32) -> bool {
        let check = self.task_now(number).and_then(of);
        check.is_none_or(|check| check_words::tone(check) == Tone::Good)
    }

    /// The button that has the work of a task checked, where that can be.
    pub(super) fn checks_again(&self, number: u32) -> Option<Button> {
        let view = self.task_now(number)?;
        self.can_be_checked(view).then(|| {
            Button::new("change-check-again")
                .label(if view.task.check.is_some() {
                    "Check it again"
                } else {
                    "Check it now"
                })
                .tooltip("When it fails, its agent goes back to work as the project says")
                .outline()
                .small()
                .disabled(self.is_busy(number))
                .on_click(self.does(move |this, _, cx| {
                    this.ask(Order::Check(number), Asked::Check(number));
                    cx.notify();
                }))
        })
    }

    /// Whether the work of a task was not checked because the person said no
    /// to the command.
    fn is_refused(&self, view: &TaskView) -> bool {
        let not_agreed = CheckOutcome::Undecided(Undecided::NotAgreed);
        let check = of(view).filter(|check| check.outcome == not_agreed);
        let command = check.and_then(|check| check.command.as_deref());
        let mut refused = self.view.checks_refused(&self.key);
        command.is_some_and(|command| {
            refused.any(|check| check.command == command && check.folder == view.task.folder)
        })
    }

    /// The button that leads to where the person can take that back.
    pub(super) fn allows_it(&self, number: u32) -> Option<Button> {
        let view = self.task_now(number)?;
        self.is_refused(view).then(|| {
            Button::new("change-check-allow")
                .label("Change the project…")
                .tooltip("You can allow the command there")
                .outline()
                .small()
                .on_click(self.does(|_, _, cx| {
                    cx.emit(FromBoard::ChangesProject(Part::Check));
                }))
        })
    }

    /// What the check says of the change of a task, for the page about it.
    pub(super) fn check_of(&self, number: u32, now: &Change, palette: Palette) -> Option<Div> {
        let view = self.task_now(number)?;
        let Some(check) = of(view) else {
            return self.can_be_checked(view).then(|| {
                let says = "It was not checked.".to_owned();
                before_line((Bears::Know, says), palette)
            });
        };
        let bears = match check_words::tone(check) {
            Tone::Good => Bears::Well,
            Tone::Bad => Bears::Stops,
            Tone::Open => Bears::Know,
        };
        let has_changed = check.of.as_ref().is_some_and(|of| *of != now.id);
        let besides = check_words::besides(check, has_changed);
        let why = check.by_agent.as_ref().filter(|said| !said.why.is_empty());
        let why = why.map(|verdict| {
            let agent = one_line(&verdict.agent, 60);
            let why: SharedString = make_safe(&verdict.why).to_string().into();
            v_flex()
                .gap(space::S2)
                .child(label(
                    format!("WHY, AS {} SAYS", agent.to_uppercase()),
                    palette,
                ))
                .child(scrolls::short(
                    "change-check-why",
                    size::ANSWER,
                    // The bar lies beside it, not over it.
                    said(why, palette.text).pr(space::S5),
                ))
        });
        let used = limit::used(&view.spent_on_checks).map(|used| {
            let says =
                format!("The checks of the second agent: {used}. It is in what the task used.");
            sent::quiet(says, palette)
        });
        Some(
            v_flex()
                .gap(space::S3)
                .children(
                    check_words::came(check, self.is_refused(view))
                        .map(|says| before_line((bears, says), palette)),
                )
                .children(
                    besides
                        .into_iter()
                        .map(|says| before_line((Bears::Know, says), palette)),
                )
                .children(why)
                .children(checks::printed("change-check", check, palette))
                .children(used),
        )
    }

    /// The commit that alone has what the agent of a task made.
    pub(super) fn only_in(&self, number: u32) -> Option<&str> {
        check_words::not_put_back(self.task_now(number)?.task.check.as_ref())
    }
}
