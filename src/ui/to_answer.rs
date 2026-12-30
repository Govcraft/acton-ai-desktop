//! The questions `F6` goes to, and which comes first when several wait.

use super::reason::Asked;

/// A question in the chat that waits for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ToAnswer {
    /// Whether a call may run or a setting change.
    Answers(Asked),
    /// Whether the chat may be left, or sent somewhere.
    Leaving,
    /// Whether a project's skill may be used.
    Skill,
    /// Whether a project's `AGENTS.md` may be used.
    File,
}

/// The questions that are on the screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct OnScreen {
    pub(super) asked: Option<Asked>,
    pub(super) leaving: bool,
    pub(super) skill: bool,
    pub(super) file: bool,
}

impl OnScreen {
    /// The question the keyboard is taken to. The one the model waits on is
    /// first, because the chat says that `F6` answers it. The card about a
    /// skill stands in the place of the one about a file.
    pub(super) fn first(self) -> Option<ToAnswer> {
        let others = [
            (self.leaving, ToAnswer::Leaving),
            (self.skill, ToAnswer::Skill),
            (self.file, ToAnswer::File),
        ];
        self.asked.map(ToAnswer::Answers).or_else(|| {
            others
                .into_iter()
                .find_map(|(waits, question)| waits.then_some(question))
        })
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::types::ProposalId;

    use super::*;

    fn all() -> OnScreen {
        OnScreen {
            asked: Some(Asked::Setting(ProposalId::new())),
            leaving: true,
            skill: true,
            file: true,
        }
    }

    #[test]
    fn the_question_the_model_waits_on_is_first() {
        assert!(matches!(all().first(), Some(ToAnswer::Answers(_))));
    }

    #[test]
    fn the_others_follow_in_their_order() {
        let mut left = OnScreen {
            asked: None,
            ..all()
        };
        assert_eq!(left.clone().first(), Some(ToAnswer::Leaving));
        left.leaving = false;
        assert_eq!(left.clone().first(), Some(ToAnswer::Skill));
        left.skill = false;
        assert_eq!(left.first(), Some(ToAnswer::File));
    }

    #[test]
    fn nothing_asked_leads_nowhere() {
        assert_eq!(OnScreen::default().first(), None);
    }
}
