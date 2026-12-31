//! What the person can press in a chat as it is drawn.
//!
//! The drawing of a chat is the same wherever a chat is shown: in the chat
//! window, and on the page of a task. So a button here only says what it is
//! for, and whoever shows the chat does it.

use std::rc::Rc;

use acton_ai::agreements::{Answer as FileAnswer, FileShown};
use acton_ai::types::ProposalId;
use gpui_kit::{App, ClickEvent, Window};

use super::calls::CallKey;
use super::reason::{About, Asked};
use super::remedy::Fix;
use crate::chat::{Answer, ApprovalId, EntryId, Verdict};

/// What a button in a chat was pressed for.
#[derive(Clone, Debug)]
pub(super) enum Press {
    /// An answer to a question about a call, or to a plan.
    Answer(ApprovalId, Answer),
    /// An answer to a change of a setting that the model proposes.
    Judge(ProposalId, Verdict),
    /// The person wants to say something with a no.
    WriteNo {
        /// The question it answers.
        asked: Asked,
        /// What the no is said to.
        about: About,
        /// The turn the question stands in.
        turn: Option<usize>,
    },
    /// What they wrote goes with a no.
    SendNo(Asked),
    /// They go back to the answers.
    LeaveNo(Asked),
    /// Open a line, or close it.
    Toggle(CallKey, Option<usize>),
    /// Show all of something long, or less of it.
    Unfold(CallKey, Option<usize>),
    /// Put the last question to the model again.
    Retry,
    /// Do this about a turn that failed.
    Take(Fix),
    /// Show what the last turn sent.
    Sent,
    /// Check the last answer.
    Check,
    /// Take this message out of the queue, back into the message box.
    TakeBack(EntryId),
    /// Send the next message that waits.
    SendNext,
    /// An answer about an instruction file of the project.
    AboutFile(FileShown, FileAnswer),
    /// Decide about that file later.
    AboutFileLater(FileShown),
    /// Go ahead with the plan in the last answer.
    GoAhead {
        /// Whether each change is asked about.
        asking: bool,
    },
}

type Does = dyn Fn(&Press, &mut Window, &mut App);

/// Who does what a button is pressed for.
#[derive(Clone)]
pub struct Presses(Rc<Does>);

impl Presses {
    /// Has `does` do it.
    pub(super) fn to(does: impl Fn(&Press, &mut Window, &mut App) + 'static) -> Self {
        Self(Rc::new(does))
    }

    /// What a button that is there for `press` does when it is pressed.
    pub(super) fn on(&self, press: Press) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let does = Rc::clone(&self.0);
        move |_, window, cx| does(&press, window, cx)
    }
}
