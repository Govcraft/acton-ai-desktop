//! What the window does where it does not go by one of the engine's
//! settings.
//!
//! The list of settings is the engine's, and it says what the engine
//! holds. The window has rules of its own for a few things, each the
//! person's own pick or stricter than the file: which model answers is
//! picked under the message box, a change is asked about whatever a file
//! says, and the sandbox is what the system really gives the tools. The
//! app also starts the engine without the `acton-ai` command's own
//! settings ([`crate::setup::chat_only`]), so the engine lists its
//! defaults for those whatever the file says.
//!
//! On each such setting the page says in a sentence what happens here.
//! Without it the list would say something the window does not do.
//!
//! The same care goes for a change. The engine marks a setting as one a
//! running program can take, and leaves it to the program to carry the
//! change out. So the page offers a change only where the app does carry
//! it out ([`offer`]): a provider's temperature and its price, and a cap,
//! a first one too, where the engine itself follows a change to it, and the rule
//! about calls that can change something, which the session holds and
//! the engine is told as its approval setting. The window has two such
//! rules, to ask and to refuse, and offers no other ([`taken_here`]).

use super::state::{Entry, Takes};
use crate::chat::state::Answers;
use crate::models::{self, Origin};
use crate::trust::{Changes, Tools};

/// What the window does where it does not go by the engine's setting,
/// in a sentence. `None` for a setting the window goes by as listed.
#[must_use]
pub fn here(entry: &Entry, answers: &Answers, tools: &Tools) -> Option<String> {
    let picked = &*answers.provider;
    match &*entry.key {
        "default_provider" => (!picked.is_empty() && *entry.shown != *picked).then(|| {
            format!("This chat is answered by {picked}, which was picked under the message box.")
        }),
        "cli.approval" => Some(asks(tools).to_owned()),
        "sandbox.enabled" => Some(match tools {
            Tools::Off(_) => NO_TOOLS_RUN.to_owned(),
            Tools::On { confinement, .. } => format!("In this chat: {}.", confinement.meaning()),
        }),
        // The app starts every engine with the date on, over the file. The
        // engine's list reads the file, so it may say otherwise.
        "defaults.date_in_prompt" => (*entry.shown != *"on").then(|| TELLS_THE_DATE.to_owned()),
        "cli.agents_md" => Some(OF_THE_FILES.to_owned()),
        "cli.notify" => Some(OF_THE_CALLS.to_owned()),
        key if key.starts_with("cli.") => Some(OF_THE_COMMAND.to_owned()),
        _ => {
            let effort = answers.effort?;
            let of_the_pick = entry.provider.as_deref() == Some(picked)
                && entry.key.ends_with(".reasoning_effort");
            of_the_pick.then(|| format!("This chat asks for {effort}, whatever the settings say."))
        }
    }
}

/// What the page offers to do about a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Nothing. The setting is shown.
    Nothing,
    /// A change, which counts from the next message it is about.
    Change,
    /// A change to one of a few words, which counts at once.
    Choose,
    /// Nothing here: it is picked under the message box, and the page
    /// leads there.
    Pick(Picked),
}

/// What is picked under the message box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picked {
    /// The model that answers.
    Model,
    /// How much it reasons.
    Effort,
}

/// The engine's key for what happens to a call that can change
/// something.
pub const APPROVAL: &str = "cli.approval";

/// The approval modes the window has a rule for. The engine has `auto`
/// as well, which runs every tool without asking. The window never does
/// that, so it never offers it.
const RULES: [&str; 2] = ["ask", "deny"];

/// What the window takes for the setting under `key`, of what the engine
/// takes for it.
#[must_use]
pub fn taken_here(key: &str, takes: Takes) -> Takes {
    match takes {
        Takes::OneOf(choices) if key == APPROVAL => Takes::OneOf(
            choices
                .iter()
                .filter(|choice| RULES.contains(&&*choice.word))
                .cloned()
                .collect(),
        ),
        takes => takes,
    }
}

/// The rule about changes the window will have at its next start, where
/// that is another one than it has now. `now` and `next` are the
/// engine's approval setting as it stands and as its file has it, each
/// as a file writes it.
///
/// Both are read the way the window reads them at a start: a file that
/// says `auto` asks, and one that `lists_tools` runs those where it does
/// not refuse.
#[must_use]
pub fn next_rule(now: Option<&str>, next: Option<&str>, lists_tools: bool) -> Option<Changes> {
    let next = Changes::ruled(next).with_list(lists_tools);
    (next != Changes::ruled(now).with_list(lists_tools)).then_some(next)
}

/// What the page offers to do about `entry` in a chat that `answers` and
/// has these `tools`.
///
/// A change is offered only for what the app carries out while the engine
/// runs. Which model answers and how much it reasons are the person's
/// pick under the message box: the app remembers the pick and starts
/// every engine with it, so a change to either setting would not count in
/// this window.
#[must_use]
pub fn offer(entry: &Entry, answers: &Answers, tools: &Tools) -> Offer {
    let picked = &*answers.provider;
    let own = !picked.is_empty() && entry.provider.as_deref() == Some(picked);
    match &*entry.path {
        // The session decides about a call that can change something, and
        // follows a change to the rule. Where the model has no tools there
        // is no such call, and a change would not be seen to count.
        [table, name] if table == "cli" && name == "approval" => {
            let decides = matches!(tools, Tools::On { .. });
            let choice = matches!(&entry.takes, Takes::OneOf(choices) if !choices.is_empty());
            if decides && choice && entry.at_once {
                Offer::Choose
            } else {
                Offer::Nothing
            }
        }
        [key] if key == "default_provider" => Offer::Pick(Picked::Model),
        [table, _, name] if table == "providers" => match name.as_str() {
            "reasoning_effort" if own => Offer::Pick(Picked::Effort),
            "temperature" if entry.at_once && matches!(entry.takes, Takes::Number { .. }) => {
                Offer::Change
            }
            // The engine counts with the new price at once, for what was
            // used before as well.
            "pricing" if entry.at_once && entry.takes == Takes::Price => Offer::Change,
            _ => Offer::Nothing,
        },
        // The engine applies a cap itself, for whichever model answers,
        // and a first one as well as a change to the one there is.
        [table, name]
            if table == "budget"
                && name == "total_usd"
                && entry.at_once
                && entry.takes == Takes::Dollars =>
        {
            Offer::Change
        }
        [table, kind, _]
            if table == "budget"
                && kind == "provider_tokens"
                && entry.at_once
                && entry.takes == Takes::Tokens =>
        {
            Offer::Change
        }
        _ => Offer::Nothing,
    }
}

/// Whether a first cap for `entry` has to wait until another model is
/// picked, because the one that answers would go around it.
///
/// A cap in tokens covers the provider it names. A model picked from the
/// plan's list is a provider of its own and uses the same plan, so while
/// one answers, a cap on a ChatGPT provider of the setup would look as if
/// it held and count nothing. Once there is a cap, no such model can be
/// picked (`Menu::counting`).
#[must_use]
pub fn waits_for_another_model(entry: &Entry, answers: &Answers, models: &[models::Offer]) -> bool {
    let [table, kind, provider] = &*entry.path else {
        return false;
    };
    table == "budget"
        && kind == "provider_tokens"
        && entry.value.is_none()
        && models::is_from_plan(&answers.provider)
        && models.iter().any(|model| {
            model.origin == Origin::Setup && model.signed && model.provider == *provider
        })
}

/// What the page says where [`waits_for_another_model`] holds.
pub const PICK_ANOTHER_FIRST: &str = "This chat is answered by a model from your plan's list, \
    which this cap would not cover. Pick another model under the message box to set it.";

/// What the window does about a tool call that can change something.
const fn asks(tools: &Tools) -> &'static str {
    match tools {
        Tools::Off(_) => "The model has no tools in this chat, so nothing is asked.",
        Tools::On {
            changes: Changes::Ask,
            ..
        } => {
            "In this window you are asked before each change. A setting that says auto is not \
             followed here."
        }
        Tools::On {
            changes: Changes::Refuse,
            ..
        } => "In this window every change is refused, and you are not asked.",
        Tools::On {
            changes: Changes::AsListed,
            ..
        } => {
            "In this window the tools the setup file lists run without a question, and every \
             other change is refused."
        }
    }
}

const NO_TOOLS_RUN: &str = "The model has no tools in this chat, so nothing runs.";

/// The app's own way with today's date, where the list says otherwise.
pub const TELLS_THE_DATE: &str =
    "This window always tells the model today's date, whatever this says.";

/// The engine is not told what the file says about this: the app reads the
/// files itself, after asking.
const OF_THE_FILES: &str = "In this window you are asked before a project's file is used. The files \
    and where each stands are listed further down.";

/// The engine is told what the file says, and the app goes by it. How the
/// chat stands is shown either way: that calls nobody.
const OF_THE_CALLS: &str = "This window sends notifications by it. The mark beside the chat and in \
    the window's title is there either way.";

const OF_THE_COMMAND: &str = "A setting of the acton-ai command. This window does not use it.";

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use acton_ai::llm::ReasoningEffort;

    use super::*;
    use crate::account::Effort;
    use crate::number::Finite;
    use crate::settings::state::Choice;
    use crate::trust::{Confinement, NoFolder, Safeguards};

    fn entry(key: &str, shown: &str) -> Entry {
        Entry {
            key: Arc::from(key),
            shown: Arc::from(shown),
            ..Entry::default()
        }
    }

    fn of_provider(provider: &str, key: &str) -> Entry {
        Entry {
            provider: Some(Arc::from(provider)),
            ..entry(key, "the model's own")
        }
    }

    fn answered_by(provider: &str, effort: Effort) -> Answers {
        Answers {
            provider: Arc::from(provider),
            model: Arc::from("a-model"),
            effort,
        }
    }

    fn tools(changes: Changes, confinement: Confinement) -> Tools {
        Tools::On {
            folder: PathBuf::from("/home/dana/work"),
            confinement,
            changes,
            safeguards: Safeguards::default(),
            servers: Arc::default(),
            skills: None,
        }
    }

    fn no_tools() -> Tools {
        Tools::Off(NoFolder::Home)
    }

    /// What the page offers in a chat whose model has no tools.
    fn offered(entry: &Entry, answers: &Answers) -> Offer {
        offer(entry, answers, &no_tools())
    }

    #[test]
    fn the_date_line_says_what_the_window_does_where_the_list_reads_off() {
        let answers = Answers::default();
        assert_eq!(
            here(
                &entry("defaults.date_in_prompt", "off"),
                &answers,
                &no_tools()
            )
            .as_deref(),
            Some(TELLS_THE_DATE)
        );
        // A list that agrees with the window needs no sentence.
        assert_eq!(
            here(
                &entry("defaults.date_in_prompt", "on"),
                &answers,
                &no_tools()
            ),
            None
        );
    }

    /// A provider's setting as the engine lists it, with its key in parts.
    fn listed(provider: &str, name: &str) -> Entry {
        Entry {
            path: ["providers", provider, name]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..of_provider(provider, &format!("providers.{provider}.{name}"))
        }
    }

    fn temperature(provider: &str) -> Entry {
        Entry {
            takes: Takes::Number {
                least: Finite::written("0").expect("a number"),
                most: Finite::written("2").expect("a number"),
            },
            at_once: true,
            ..listed(provider, "temperature")
        }
    }

    #[test]
    fn a_temperature_is_changed_for_any_model_of_the_setup() {
        let answers = answered_by("local", None);

        assert_eq!(offered(&temperature("local"), &answers), Offer::Change);
        // Each provider follows a change to its own by itself, whichever
        // of them answers this chat.
        assert_eq!(offered(&temperature("other"), &answers), Offer::Change);
        assert_eq!(
            offered(&temperature("local"), &Answers::default()),
            Offer::Change
        );
        // A provider's name can have a dot in it.
        assert_eq!(
            offered(&temperature("gpt-5.2"), &answered_by("gpt-5.2", None)),
            Offer::Change
        );
    }

    fn cap(provider: &str) -> Entry {
        Entry {
            path: ["budget", "provider_tokens", provider]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            takes: Takes::Tokens,
            at_once: true,
            value: Some(Arc::from("2000000")),
            ..entry(&format!("budget.provider_tokens.{provider}"), "2000000")
        }
    }

    fn the_rule(words: &[&str]) -> Entry {
        Entry {
            path: ["cli", "approval"].into_iter().map(str::to_owned).collect(),
            takes: Takes::OneOf(
                words
                    .iter()
                    .map(|word| Choice {
                        word: Arc::from(*word),
                        means: Arc::default(),
                    })
                    .collect(),
            ),
            at_once: true,
            value: Some(Arc::from("\"ask\"")),
            ..entry(APPROVAL, "asks before changes")
        }
    }

    #[test]
    fn the_window_never_offers_to_change_things_without_asking() {
        let engine = the_rule(&["ask", "auto", "deny"]).takes;

        let Takes::OneOf(taken) = taken_here(APPROVAL, engine.clone()) else {
            panic!("the rule takes one of a few words");
        };

        let words: Vec<&str> = taken.iter().map(|choice| &*choice.word).collect();
        assert_eq!(words, ["ask", "deny"]);
        // A mode a later engine adds is not offered before the window has
        // a rule for it.
        let later = the_rule(&["ask", "auto", "deny", "trust"]).takes;
        assert_eq!(taken_here(APPROVAL, later), Takes::OneOf(taken));
        // Any other setting takes what the engine takes.
        assert_eq!(taken_here("some.other", engine.clone()), engine);
        assert_eq!(taken_here(APPROVAL, Takes::Tokens), Takes::Tokens);
    }

    #[test]
    fn the_rule_is_changed_where_the_window_puts_the_question() {
        let answers = Answers::default();
        let rule = the_rule(&["ask", "deny"]);
        // A refusal comes before the setup's list too.
        for changes in [Changes::Ask, Changes::Refuse, Changes::AsListed] {
            assert_eq!(
                offer(&rule, &answers, &tools(changes, Confinement::Kernel)),
                Offer::Choose,
                "{changes:?}"
            );
        }
        // No tools, nothing to ask about.
        assert_eq!(offer(&rule, &answers, &no_tools()), Offer::Nothing);
        // An engine that does not say a running program can take it.
        let at_the_start = Entry {
            at_once: false,
            ..the_rule(&["ask", "deny"])
        };
        let asks = tools(Changes::Ask, Confinement::Kernel);
        assert_eq!(offer(&at_the_start, &answers, &asks), Offer::Nothing);
        // Nothing to choose between.
        assert_eq!(offer(&the_rule(&[]), &answers, &asks), Offer::Nothing);
        let fixed = Entry {
            takes: Takes::Other,
            ..the_rule(&[])
        };
        assert_eq!(offer(&fixed, &answers, &asks), Offer::Nothing);
    }

    #[test]
    fn the_next_start_is_read_the_way_the_window_reads_its_file() {
        let next_rule = |now, next| super::next_rule(now, next, false);
        // Refusing for this chat, over a file that asks or says nothing.
        assert_eq!(
            next_rule(Some("\"deny\""), Some("\"ask\"")),
            Some(Changes::Ask)
        );
        assert_eq!(next_rule(Some("\"deny\""), None), Some(Changes::Ask));
        // Asking for this chat, over a file that refuses.
        assert_eq!(
            next_rule(Some("\"ask\""), Some("\"deny\"")),
            Some(Changes::Refuse)
        );
        // A file that says auto asks at the next start, as it does now.
        assert_eq!(next_rule(Some("\"ask\""), Some("\"auto\"")), None);
        assert_eq!(next_rule(Some("\"auto\""), Some("\"ask\"")), None);
        assert_eq!(next_rule(Some("\"deny\""), Some("\"deny\"")), None);
        assert_eq!(next_rule(None, None), None);
        // A file that lists the tools that may run does not go back to
        // asking.
        assert_eq!(
            super::next_rule(Some("\"deny\""), Some("\"ask\""), true),
            Some(Changes::AsListed)
        );
        assert_eq!(
            super::next_rule(None, Some("\"deny\""), true),
            Some(Changes::Refuse)
        );
    }

    #[test]
    fn the_line_on_the_rule_says_what_the_window_does_now() {
        let answers = Answers::default();
        let rule = the_rule(&["ask", "deny"]);
        let said = |changes| {
            here(&rule, &answers, &tools(changes, Confinement::Kernel)).unwrap_or_default()
        };
        assert!(said(Changes::Ask).contains("asked before each change"));
        assert!(said(Changes::Ask).contains("auto is not followed here"));
        assert!(said(Changes::Refuse).contains("every change is refused"));
        assert!(said(Changes::AsListed).contains("the setup file lists"));
    }

    #[test]
    fn a_cap_is_changed_where_the_engine_follows_the_change() {
        // Whichever model answers: the engine applies the cap itself.
        let answers = answered_by("local", None);
        assert_eq!(offered(&cap("local"), &answers), Offer::Change);
        assert_eq!(offered(&cap("other"), &answers), Offer::Change);
        assert_eq!(offered(&cap("local"), &Answers::default()), Offer::Change);

        // An engine that was started with caps of the app's making does
        // not follow a change to the setup's.
        let at_the_start = Entry {
            at_once: false,
            ..cap("local")
        };
        assert_eq!(offered(&at_the_start, &answers), Offer::Nothing);
        // A first cap is set here too.
        let absent = Entry {
            value: None,
            ..cap("local")
        };
        assert_eq!(offered(&absent, &answers), Offer::Change);
        // The spend cap in dollars, under the same conditions.
        let dollars = Entry {
            takes: Takes::Dollars,
            path: ["budget", "total_usd"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            value: Some(Arc::from("5.0")),
            at_once: true,
            ..entry("budget.total_usd", "$5.00")
        };
        assert_eq!(offered(&dollars, &answers), Offer::Change);
        for not_offered in [
            Entry {
                at_once: false,
                ..dollars.clone()
            },
            Entry {
                takes: Takes::Other,
                ..dollars.clone()
            },
        ] {
            assert_eq!(offered(&not_offered, &answers), Offer::Nothing);
        }
        // What a provider's tokens cost, whichever model answers.
        let price = Entry {
            takes: Takes::Price,
            path: ["providers", "other", "pricing"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            value: None,
            at_once: true,
            ..entry("providers.other.pricing", "none")
        };
        assert_eq!(offered(&price, &answers), Offer::Change);
        let at_the_start = Entry {
            at_once: false,
            ..price
        };
        assert_eq!(offered(&at_the_start, &answers), Offer::Nothing);
        // A cap on what one provider may spend is not listed as a setting
        // the page knows, and is not taken for the cap on everything.
        let one_provider = Entry {
            path: ["budget", "providers", "local"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..dollars
        };
        assert_eq!(offered(&one_provider, &answers), Offer::Nothing);
    }

    #[test]
    fn a_first_cap_on_the_plan_waits_while_a_model_of_its_list_answers() {
        let setups = |provider: &str, signed| models::Offer {
            provider: provider.to_owned(),
            origin: Origin::Setup,
            signed,
            ..models::scripted()
        };
        let models = [setups("plan", true), setups("local", false)];
        let first = |provider| Entry {
            value: None,
            ..cap(provider)
        };
        let waits =
            |entry: &Entry, answers: &Answers| waits_for_another_model(entry, answers, &models);
        let from_the_list = answered_by(&models::plan_provider("gpt-stand-in"), None);

        assert!(waits(&first("plan"), &from_the_list));
        // Another provider's cap has nothing to do with the plan.
        assert!(!waits(&first("local"), &from_the_list));
        // The setup's own model on the plan is the one the cap covers.
        assert!(!waits(&first("plan"), &answered_by("plan", None)));
        // A cap that is there can always be changed.
        assert!(!waits(&cap("plan"), &from_the_list));
    }

    #[test]
    fn a_change_is_offered_only_where_the_engine_says_it_can_be_taken() {
        let answers = answered_by("local", None);

        // The engine does not say that a running program can take it.
        let at_the_start = Entry {
            at_once: false,
            ..temperature("local")
        };
        assert_eq!(offered(&at_the_start, &answers), Offer::Nothing);
        // The page has no control for what it takes.
        let unknown = Entry {
            takes: Takes::Other,
            ..temperature("local")
        };
        assert_eq!(offered(&unknown, &answers), Offer::Nothing);
        // The engine says a running program can take these too, and the
        // app does not carry them out yet.
        for name in ["model", "max_tokens", "context_window_tokens"] {
            let entry = Entry {
                at_once: true,
                ..listed("local", name)
            };
            assert_eq!(offered(&entry, &answers), Offer::Nothing, "{name}");
        }
        let approval = Entry {
            path: ["cli", "approval"].into_iter().map(str::to_owned).collect(),
            at_once: true,
            ..entry("cli.approval", "ask")
        };
        assert_eq!(offered(&approval, &answers), Offer::Nothing);
    }

    #[test]
    fn the_model_and_the_effort_lead_to_the_pick_under_the_message_box() {
        let answers = answered_by("local", None);
        let provider = Entry {
            path: ["default_provider".to_owned()].into_iter().collect(),
            at_once: true,
            ..entry("default_provider", "local")
        };

        assert_eq!(offered(&provider, &answers), Offer::Pick(Picked::Model));
        assert_eq!(
            offered(&listed("local", "reasoning_effort"), &answers),
            Offer::Pick(Picked::Effort)
        );
        // The effort that is picked goes to the model that answers.
        assert_eq!(
            offered(&listed("other", "reasoning_effort"), &answers),
            Offer::Nothing
        );
    }

    #[test]
    fn a_setting_the_window_goes_by_has_nothing_added() {
        let answers = answered_by("local", None);
        for key in [
            "providers.local.temperature",
            "providers.local.model",
            "budget.total_usd",
            "budget.provider_tokens.local",
            "context.auto_compact",
        ] {
            assert_eq!(here(&entry(key, "x"), &answers, &no_tools()), None, "{key}");
        }
    }

    #[test]
    fn the_model_picked_under_the_message_box_is_named_when_it_is_another() {
        let listed = entry("default_provider", "local");

        assert_eq!(
            here(&listed, &answered_by("local", None), &no_tools()),
            None
        );
        let said = here(&listed, &answered_by("plan", None), &no_tools()).expect("a sentence");
        assert!(said.starts_with("This chat is answered by plan"), "{said}");
        // Before the session has said what answers, nothing is claimed.
        assert_eq!(here(&listed, &Answers::default(), &no_tools()), None);
    }

    #[test]
    fn an_effort_picked_under_the_message_box_is_named_on_its_providers_line() {
        let own = of_provider("local", "providers.local.reasoning_effort");
        let other = of_provider("other", "providers.other.reasoning_effort");
        let picked = answered_by("local", Some(ReasoningEffort::High));

        let said = here(&own, &picked, &no_tools()).expect("a sentence");
        assert!(said.starts_with("This chat asks for high"), "{said}");
        assert_eq!(here(&other, &picked, &no_tools()), None);
        // No pick leaves the effort to the setting.
        assert_eq!(here(&own, &answered_by("local", None), &no_tools()), None);
        // The pick is about the effort and nothing else of the provider.
        let temperature = of_provider("local", "providers.local.temperature");
        assert_eq!(here(&temperature, &picked, &no_tools()), None);
    }

    #[test]
    fn the_approval_line_says_what_the_window_does() {
        let approval = entry("cli.approval", "runs every tool without asking");
        let answers = Answers::default();
        let said = |tools: &Tools| here(&approval, &answers, tools).expect("a sentence");

        let asks = said(&tools(Changes::Ask, Confinement::Kernel));
        assert!(asks.contains("you are asked before each change"), "{asks}");
        // A file that says auto is shown and plainly not followed.
        assert!(asks.contains("auto is not followed here"), "{asks}");
        assert!(said(&tools(Changes::Refuse, Confinement::Kernel)).contains("refused"));
        assert!(
            said(&tools(Changes::AsListed, Confinement::Kernel)).contains("the setup file lists")
        );
        assert!(said(&no_tools()).contains("no tools"));
    }

    #[test]
    fn the_sandbox_line_says_what_the_tools_really_have() {
        let sandbox = entry("sandbox.enabled", "on");
        let answers = Answers::default();
        let said = |tools: &Tools| here(&sandbox, &answers, tools).expect("a sentence");

        assert!(said(&tools(Changes::Ask, Confinement::Kernel)).contains("sandbox on"));
        // The engine's list can say on where the system gives less.
        assert!(said(&tools(Changes::Ask, Confinement::Apart)).contains("sandbox partial"));
        assert!(said(&tools(Changes::Ask, Confinement::None)).contains("sandbox off"));
        assert!(said(&no_tools()).contains("nothing runs"));
    }

    #[test]
    fn a_setting_of_the_command_is_said_not_to_be_used() {
        let answers = Answers::default();
        let command = here(&entry("cli.record", "on"), &answers, &no_tools());
        assert!(command.is_some_and(|said| said.contains("does not use it")));
        // One of them the app goes by, in its own way.
        let calls = here(&entry("cli.notify", "on"), &answers, &no_tools());
        assert_eq!(calls.as_deref(), Some(OF_THE_CALLS));

        let files = here(&entry("cli.agents_md", "read"), &answers, &no_tools());
        assert!(files.is_some_and(|said| said.contains("you are asked")));
        // The limits of a turn are given to the engine, and count as listed.
        for key in ["defaults.max_tool_rounds", "defaults.max_repeated_rounds"] {
            assert_eq!(here(&entry(key, "10"), &answers, &no_tools()), None);
        }
    }
}
