//! What a person can do in this window about a turn that failed.
//!
//! The engine says which steps may put a failure right, as data
//! ([`Remedy`]). This decides which of them the window can take, and what
//! their buttons say. A step that is taken elsewhere, such as adding credit
//! with a provider, has no button: the failure's own words are what there
//! is to show.

use acton_ai::prelude::Remedy;
use std::sync::Arc;

/// A step the window takes for a button under the last turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Open the setting that holds the cap, by its key.
    ChangeTheCap(Arc<str>),
    /// Open the setting that says how often a model may repeat itself, by
    /// its key. It is offered once the engine lists that setting.
    AllowRepeats(Arc<str>),
    /// Open the setting that says how many rounds of tool calls a turn may
    /// take, by its key.
    AllowRounds(Arc<str>),
    /// Sign in with ChatGPT.
    SignIn,
    /// Open the list of models.
    PickModel,
    /// Start a chat with nothing in it, as the button in the sidebar does.
    NewChat,
}

impl Fix {
    /// What its button says.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::ChangeTheCap(_) => "Change the cap",
            Self::AllowRepeats(_) => "Allow more repeats",
            Self::AllowRounds(_) => "Allow more rounds",
            Self::SignIn => "Sign in with ChatGPT",
            Self::PickModel => "Pick another model",
            Self::NewChat => "Start a new chat",
        }
    }
}

/// The steps for `remedies` that the window can take now, each of them
/// once, in the order the engine names them.
///
/// `signs_in` is whether a sign-in can start now: there is none to start
/// while one is under way, or once there is one. `changes` says of a
/// setting, by its key, whether the settings page can change it.
#[must_use]
pub fn fixes(remedies: &[Remedy], signs_in: bool, changes: impl Fn(&str) -> bool) -> Vec<Fix> {
    let setting = |setting: &[String], fix: fn(Arc<str>) -> Fix| {
        let key = setting.join(".");
        changes(&key).then(|| fix(key.into()))
    };
    let mut fixes = Vec::new();
    for remedy in remedies {
        let fix = match remedy {
            Remedy::RaiseCap { setting: key } => setting(key, Fix::ChangeTheCap),
            Remedy::AllowMoreRepeats { setting: key } => setting(key, Fix::AllowRepeats),
            Remedy::AllowMoreRounds { setting: key } => setting(key, Fix::AllowRounds),
            Remedy::SignIn { .. } => signs_in.then_some(Fix::SignIn),
            Remedy::PickModel { .. } | Remedy::UseStrongerModel => Some(Fix::PickModel),
            Remedy::Shorten => Some(Fix::NewChat),
            // Taken elsewhere, or by the button that is always there.
            _ => None,
        };
        if let Some(fix) = fix
            && !fixes.contains(&fix)
        {
            fixes.push(fix);
        }
    }
    fixes
}

#[cfg(test)]
mod tests {
    use super::*;
    use acton_ai::prelude::ModelUnfit;

    fn cap(key: &[&str]) -> Remedy {
        Remedy::RaiseCap {
            setting: key.iter().map(|part| (*part).to_owned()).collect(),
        }
    }

    fn unfit(provider: &str) -> Remedy {
        Remedy::PickModel {
            provider: provider.to_owned(),
            model: "model-a".to_owned(),
            because: ModelUnfit::NotFound,
        }
    }

    fn sign_in() -> Remedy {
        Remedy::SignIn {
            provider: "plan".to_owned(),
        }
    }

    #[test]
    fn a_cap_has_a_button_where_the_page_can_change_it() {
        let remedies = [cap(&["budget", "total_usd"])];
        assert_eq!(
            fixes(&remedies, true, |key| key == "budget.total_usd"),
            [Fix::ChangeTheCap("budget.total_usd".into())]
        );
        assert_eq!(fixes(&remedies, true, |_| false), []);
    }

    #[test]
    fn a_model_that_repeats_itself_has_a_button_for_each_way_on() {
        let key = "defaults.max_repeated_rounds";
        let remedies = [
            Remedy::UseStrongerModel,
            Remedy::AllowMoreRepeats {
                setting: key.split('.').map(ToOwned::to_owned).collect(),
            },
        ];
        assert_eq!(
            fixes(&remedies, true, |asked| asked == key),
            [Fix::PickModel, Fix::AllowRepeats(key.into())]
        );
        assert_eq!(fixes(&remedies, true, |_| false), [Fix::PickModel]);
    }

    #[test]
    fn a_turn_that_took_too_many_rounds_has_a_button_for_their_number() {
        let key = "defaults.max_tool_rounds";
        let remedies = [Remedy::AllowMoreRounds {
            setting: key.split('.').map(ToOwned::to_owned).collect(),
        }];
        assert_eq!(
            fixes(&remedies, true, |asked| asked == key),
            [Fix::AllowRounds(key.into())]
        );
    }

    #[test]
    fn a_sign_in_has_a_button_while_one_can_start() {
        assert_eq!(fixes(&[sign_in()], true, |_| true), [Fix::SignIn]);
        assert_eq!(fixes(&[sign_in()], false, |_| true), []);
    }

    #[test]
    fn each_step_stands_once_in_the_order_of_the_engine() {
        let remedies = [unfit("one"), Remedy::Shorten, unfit("two"), sign_in()];
        assert_eq!(
            fixes(&remedies, true, |_| true),
            [Fix::PickModel, Fix::NewChat, Fix::SignIn]
        );
    }

    #[test]
    fn a_step_that_is_taken_elsewhere_has_no_button() {
        let provider = || "one".to_owned();
        let remedies = [
            Remedy::AddKey {
                provider: provider(),
            },
            Remedy::AddCredit {
                provider: provider(),
            },
            Remedy::CheckProvider {
                provider: provider(),
            },
            Remedy::TryAgain { after: None },
            Remedy::SayItDifferently,
        ];
        assert_eq!(fixes(&remedies, true, |_| true), []);
    }
}
