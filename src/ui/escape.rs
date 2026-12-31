//! What `Esc` closes: always the topmost thing that is open, and one thing
//! with each press.
//!
//! The order is in one place, so that whatever opens has a place in it, and
//! an answer that is arriving is stopped only when nothing lies over it.

/// Something `Esc` can close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layer {
    /// The field that finds a saved chat, while it has the keyboard.
    Finding,
    /// The search for an earlier message.
    Search,
    /// The field for a chat's title.
    Rename,
    /// The question whether a chat is to be deleted.
    Delete,
    /// The field a setting is found by, while it has the keyboard or holds
    /// what was typed in it.
    SettingsFind,
    /// What was begun on the settings page: a field, choices, or a question.
    SettingBegun,
    /// What was begun on the page with the agents: one that is being
    /// changed, or a question.
    AgentBegun,
    /// The same on the page with the projects.
    ProjectBegun,
    /// A page in the place of the chat.
    Page,
    /// The field for why a tool call is declined, while it has the keyboard.
    Reason,
    /// The list that follows what is typed in the message box.
    Typed,
    /// The question about a skill's file.
    Skill,
    /// The list of models.
    Models,
    /// The question whether the chat may be left, or sent somewhere.
    Leaving,
    /// The card about going back to an earlier message.
    Back,
    /// The answer that is arriving, or the person's own command.
    Answer,
}

impl Layer {
    /// Every layer, the topmost first.
    const FROM_THE_TOP: [Self; 16] = [
        Self::Finding,
        Self::Search,
        Self::Rename,
        Self::Delete,
        Self::SettingsFind,
        Self::SettingBegun,
        Self::AgentBegun,
        Self::ProjectBegun,
        Self::Page,
        Self::Reason,
        Self::Typed,
        Self::Skill,
        Self::Models,
        Self::Leaving,
        Self::Back,
        Self::Answer,
    ];

    /// The topmost of the layers that are open.
    pub(super) fn topmost(is_open: impl Fn(Self) -> bool) -> Option<Self> {
        Self::FROM_THE_TOP.into_iter().find(|layer| is_open(*layer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closes(open: &[Layer]) -> Option<Layer> {
        Layer::topmost(|layer| open.contains(&layer))
    }

    #[test]
    fn nothing_open_leaves_the_key_to_others() {
        assert_eq!(closes(&[]), None);
    }

    #[test]
    fn an_answer_is_stopped_only_when_nothing_lies_over_it() {
        for layer in Layer::FROM_THE_TOP {
            assert_eq!(closes(&[Layer::Answer, layer]), Some(layer));
        }
    }

    #[test]
    fn a_setting_that_was_begun_goes_before_its_page() {
        assert_eq!(
            closes(&[Layer::Page, Layer::SettingBegun, Layer::Answer]),
            Some(Layer::SettingBegun)
        );
    }

    #[test]
    fn a_search_for_a_setting_goes_before_the_setting_and_its_page() {
        // The window counts the search as open over a setting that was
        // begun only while the search has the keyboard.
        assert_eq!(
            closes(&[Layer::Page, Layer::SettingBegun, Layer::SettingsFind]),
            Some(Layer::SettingsFind)
        );
        assert_eq!(
            closes(&[Layer::Page, Layer::SettingsFind, Layer::Answer]),
            Some(Layer::SettingsFind)
        );
    }

    #[test]
    fn what_is_typed_over_the_list_of_models_goes_first() {
        assert_eq!(closes(&[Layer::Models, Layer::Typed]), Some(Layer::Typed));
    }
}
