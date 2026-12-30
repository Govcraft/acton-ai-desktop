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
//! it out ([`offer`]): a provider's temperature and its price, how much of
//! a conversation a model is sent, how many rounds of tools a turn may take,
//! and a cap, a first one too, where the engine itself follows a change to
//! it, and the rule about calls that can change something, which the session
//! holds and the engine is told as its approval setting. The window has two
//! such rules, to ask and to refuse, and offers no other ([`taken_here`]).
//!
//! Some settings are read as an engine starts, which the app does for each
//! chat that is opened. A change to one of those counts from the next one,
//! so it is offered where it can be saved, and only to be saved: a change
//! for now would count nowhere.

use std::sync::Arc;

use super::state::{Back, Came, Entry, Takes, Value};
use crate::chat::state::Answers;
use crate::trust::{self, Changes, Tools};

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
            Tools::On { confinement, .. } => {
                format!("In this chat: {}.", trust::holds(*confinement))
            }
        }),
        "cli.agents_md" => Some(OF_THE_FILES.to_owned()),
        "cli.notify" => Some(OF_THE_CALLS.to_owned()),
        "cli.suggestions" => Some(OF_THE_CHECKS.to_owned()),
        "cli.record_chat_max_mb" => Some(OF_THE_RECORDS.to_owned()),
        "cli.keep_changes" | "cli.keep_changes_max_mb" => Some(OF_THE_COPIES.to_owned()),
        key if key.starts_with("cli.") => Some(OF_THE_COMMAND.to_owned()),
        _ if entry.provider.as_deref() != Some(picked) => None,
        key if key.ends_with(".reasoning_effort") => answers
            .effort
            .map(|effort| format!("This chat asks for {effort}, whatever the settings say.")),
        key if key.ends_with(".temperature") => answers.temperature.map(|temperature| {
            format!("This chat has a temperature of {temperature}, whatever the settings say.")
        }),
        _ => None,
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
    /// The temperature the chat has for itself. It is taken away there.
    Temperature,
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
        // What is on or off is changed here only where the page offers it.
        Takes::OneOf(choices)
            if choices
                .iter()
                .any(|choice| matches!(choice.value, Value::Switch(_)))
                && !key
                    .split_once('.')
                    .is_some_and(|(table, name)| is_a_switch(table, name)) =>
        {
            Takes::Other
        }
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

/// Where a rule comes from that is stricter than the one the folders share.
const FROM_THE_START: &str = "from when this folder was opened";

/// `entry` as it is where the engine goes by `rule`.
///
/// Engines beside each other list the same settings. One that was launched
/// with a stricter rule than those have now goes by its own until a person
/// sets another, and then that is what the page shows.
#[must_use]
pub fn as_ruled(entry: Entry, rule: Changes) -> Entry {
    if &*entry.key != APPROVAL || Changes::ruled(entry.value.as_deref()).mode() == rule.mode() {
        return entry;
    }
    let word = rule.mode().as_str();
    Entry {
        value: Some(Arc::from(format!("\"{word}\""))),
        shown: Arc::from(rule.label()),
        source: Arc::from(FROM_THE_START),
        came: Came::Elsewhere,
        next: entry.next.filter(|next| *next.shown != *rule.label()),
        ..entry
    }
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
        [table, rest @ ..] if table == "providers" => match field_of(rest) {
            Some("reasoning_effort") if own => Offer::Pick(Picked::Effort),
            // A change would not be seen in this chat, which goes by its own.
            Some("temperature") if own && answers.temperature.is_some() => {
                Offer::Pick(Picked::Temperature)
            }
            Some("temperature") if entry.at_once && matches!(entry.takes, Takes::Number { .. }) => {
                Offer::Change
            }
            // The engine counts with the new price at once, for what was
            // used before as well.
            Some("pricing") if entry.at_once && entry.takes == Takes::Price => Offer::Change,
            Some("context_window_tokens" | "max_tokens") => counted(entry),
            _ => Offer::Nothing,
        },
        [table, name] if is_a_count(table, name) => counted(entry),
        [table, name] if is_a_switch(table, name) => {
            let choice = matches!(&entry.takes, Takes::OneOf(choices) if !choices.is_empty());
            if choice && can_count(entry) {
                Offer::Choose
            } else {
                Offer::Nothing
            }
        }
        // The engine applies a cap itself, for whichever model answers,
        // and a first one as well as a change to the one there is.
        // That goes for a cap on one provider and on the ChatGPT sign-in
        // as it does for the one on all spending.
        [table, rest @ ..]
            if table == "budget" && entry.at_once && is_a_cap(rest, &entry.takes) =>
        {
            Offer::Change
        }
        _ => Offer::Nothing,
    }
}

/// Whether a change to `entry` can count at all: something that runs takes
/// it, or it can be saved for the next engine to read.
const fn can_count(entry: &Entry) -> bool {
    entry.at_once || entry.saves
}

/// A field for a setting that is a whole number.
const fn counted(entry: &Entry) -> Offer {
    if can_count(entry) && matches!(entry.takes, Takes::Whole { .. }) {
        Offer::Change
    } else {
        Offer::Nothing
    }
}

/// Whether the setting under this key is a whole number the page has a field
/// for, beside those of a provider: how many rounds of tools a turn may take,
/// how many times in a row it may repeat itself, and how much room the records
/// and the copies of files may.
fn is_a_count(table: &str, name: &str) -> bool {
    matches!(
        (table, name),
        ("defaults", "max_tool_rounds" | "max_repeated_rounds")
            | ("cli", "record_chat_max_mb" | "keep_changes_max_mb")
    )
}

/// Whether the setting under this key is on or off and the app goes by it.
fn is_a_switch(table: &str, name: &str) -> bool {
    matches!(
        (table, name),
        ("context", "auto_compact")
            | ("defaults", "date_in_prompt")
            | ("cli", "keep_changes" | "notify" | "suggestions")
            | ("web_search", "latest_release")
    )
}

/// The way back the page offers from the value of `entry`, where it offers a
/// change to it at all.
///
/// The rule about changes has none, since each of its two is there to pick.
#[must_use]
pub fn back(entry: &Entry) -> Option<Back> {
    entry.back().filter(|_| &*entry.key != APPROVAL)
}

/// Which field of a provider this key under `[providers]` is: the
/// provider's own, or the one of a further model that is written in a table
/// of its own.
fn field_of(key: &[String]) -> Option<&str> {
    match key {
        [_, field] => Some(field),
        [_, models, _, field] if models == "models" => Some(field),
        _ => None,
    }
}

/// Whether the setting under `[budget]` with this key is one of the caps
/// the page has a field for, in dollars or in tokens.
fn is_a_cap(key: &[String], takes: &Takes) -> bool {
    match key {
        [name] if name == "total_usd" => *takes == Takes::Dollars,
        [name] if name == "chatgpt_tokens" => *takes == Takes::Tokens,
        [kind, _] if kind == "providers" => *takes == Takes::Dollars,
        [kind, _] if kind == "provider_tokens" => *takes == Takes::Tokens,
        _ => false,
    }
}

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

/// The engine is not told what the file says about this: the app reads the
/// files itself, after asking.
const OF_THE_FILES: &str = "In this window you are asked before a project's file is used. The files \
    and where each stands are listed under Instructions.";

/// The engine is told what the file says, and the app goes by it. How the
/// chat stands is shown either way: that calls nobody.
const OF_THE_CALLS: &str = "This window sends notifications by it. The mark beside the chat and in \
    the window's title is there either way.";

/// The same, for what a model is asked beside the chat.
const OF_THE_CHECKS: &str = "This window goes by it: off, the page that checks an answer does not \
    offer to ask the model what a right one must have. It never asks without a press.";

/// The engine is told what the file says, and the app goes by it, in a
/// folder of its own.
const OF_THE_RECORDS: &str = "This window keeps the records of its own chats by it, in a folder \
    beside them. The command's records are counted apart.";

/// The same, for the copies of the files a chat changes.
const OF_THE_COPIES: &str = "This window keeps copies for its own chats by it, in a folder beside \
    them. The command's copies are counted apart.";

const OF_THE_COMMAND: &str = "A setting of the acton-ai command. This window does not use it.";

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use acton_ai::llm::ReasoningEffort;

    use super::*;
    use crate::account::Effort;
    use crate::missing::Missing;
    use crate::number::Finite;
    use crate::settings::state::{Came, Choice, Next};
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
            temperature: None,
        }
    }

    /// The rule as the engines that share their settings list it.
    fn shared_rule(word: &str, next: Option<Changes>) -> Entry {
        Entry {
            value: Some(Arc::from(format!("\"{word}\""))),
            source: Arc::from("your change, for now"),
            came: Came::ThisRun,
            next: next.map(|rule| Next {
                shown: Arc::from(rule.label()),
                ..Next::default()
            }),
            ..entry(APPROVAL, "as listed")
        }
    }

    #[test]
    fn the_rule_is_listed_as_the_engine_goes_by_it() {
        // The list has it right, and is shown as it is.
        let asks = shared_rule("ask", Some(Changes::Refuse));
        for rule in [Changes::Ask, Changes::AsListed] {
            assert_eq!(as_ruled(asks.clone(), rule), asks);
        }

        // This engine is stricter than the list. No change made here led to
        // that, so none is offered to be taken back, and the next start
        // has nothing different.
        let refuses = as_ruled(asks, Changes::Refuse);
        assert_eq!(refuses.value.as_deref(), Some("\"deny\""));
        assert_eq!(&*refuses.shown, Changes::Refuse.label());
        assert_eq!(&*refuses.source, FROM_THE_START);
        assert_eq!(refuses.back(), None);
        assert_eq!(refuses.next, None);

        // A next start that differs is still named.
        let next = shared_rule("ask", Some(Changes::Ask)).next;
        let refuses = as_ruled(shared_rule("ask", Some(Changes::Ask)), Changes::Refuse);
        assert_eq!(refuses.next, next);
    }

    #[test]
    fn no_other_setting_is_changed_by_the_rule() {
        let other = Entry {
            value: Some(Arc::from("\"ask\"")),
            ..entry("cli.other", "ask")
        };
        assert_eq!(as_ruled(other.clone(), Changes::Refuse), other);
    }

    fn tools(changes: Changes, confinement: Confinement) -> Tools {
        Tools::On {
            folder: PathBuf::from("/home/dana/work"),
            confinement,
            changes,
            safeguards: Safeguards::default(),
            servers: Arc::default(),
            missing: Missing::default(),
        }
    }

    fn no_tools() -> Tools {
        Tools::Off(NoFolder::Home)
    }

    /// What the page offers in a chat whose model has no tools.
    fn offered(entry: &Entry, answers: &Answers) -> Offer {
        offer(entry, answers, &no_tools())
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

    #[test]
    fn a_setting_of_a_further_model_is_changed_like_one_of_its_provider() {
        let answers = answered_by("claude/big", None);
        let in_its_table = |field: &str, like: Entry| Entry {
            path: ["providers", "claude", "models", "big", field]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            provider: Some(Arc::from("claude/big")),
            ..like
        };

        let varied = in_its_table("temperature", temperature("claude"));
        assert_eq!(offered(&varied, &answers), Offer::Change);
        let effort = in_its_table("reasoning_effort", listed("claude", "reasoning_effort"));
        assert_eq!(offered(&effort, &answers), Offer::Pick(Picked::Effort));
        // The table itself is no field.
        let table = Entry {
            path: ["providers", "claude", "models"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..temperature("claude")
        };
        assert_eq!(offered(&table, &answers), Offer::Nothing);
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
                        value: Value::Word(Arc::from(*word)),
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
                offer(&rule, &answers, &tools(changes, Confinement::System)),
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
        let asks = tools(Changes::Ask, Confinement::System);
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
            here(&rule, &answers, &tools(changes, Confinement::System)).unwrap_or_default()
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
        // A cap on what one provider may spend, and the one on everything
        // that uses the ChatGPT sign-in.
        let at = |path: &[&str], takes| Entry {
            path: path.iter().map(|&part| part.to_owned()).collect(),
            takes,
            ..dollars.clone()
        };
        let one_provider = ["budget", "providers", "local"];
        let sign_in = ["budget", "chatgpt_tokens"];
        for (path, takes) in [
            (&one_provider[..], Takes::Dollars),
            (&sign_in[..], Takes::Tokens),
        ] {
            let cap = at(path, takes);
            assert_eq!(offered(&cap, &answers), Offer::Change, "{path:?}");
            let at_the_start = Entry {
                at_once: false,
                ..cap
            };
            assert_eq!(offered(&at_the_start, &answers), Offer::Nothing);
        }
        // Each cap has its own unit, and the page knows no other.
        for (path, takes) in [
            (&one_provider[..], Takes::Tokens),
            (&sign_in[..], Takes::Dollars),
            (&["budget", "warn_at_percent"][..], Takes::Tokens),
        ] {
            assert_eq!(offered(&at(path, takes), &answers), Offer::Nothing);
        }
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
        // The engine says a running program can take these too, in a way
        // the page has no field for.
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

    /// A setting under `path` that takes a whole number, or is on or off.
    fn plain(path: &[&str], takes: Takes) -> Entry {
        Entry {
            path: path.iter().map(|part| (*part).to_owned()).collect(),
            takes,
            ..entry(&path.join("."), "")
        }
    }

    fn whole() -> Takes {
        Takes::Whole {
            least: 0,
            most: 1000,
        }
    }

    fn switch() -> Takes {
        let choice = |word: &str, on| Choice {
            word: Arc::from(word),
            value: Value::Switch(on),
            means: Arc::default(),
        };
        Takes::OneOf(Arc::from([choice("on", true), choice("off", false)]))
    }

    #[test]
    fn a_number_or_a_switch_is_changed_where_something_takes_the_change() {
        let answers = answered_by("local", None);
        let numbers = [
            &["providers", "local", "context_window_tokens"][..],
            &["providers", "local", "max_tokens"],
            &[
                "providers",
                "local",
                "models",
                "big",
                "context_window_tokens",
            ],
            &["defaults", "max_tool_rounds"],
            &["defaults", "max_repeated_rounds"],
            &["cli", "record_chat_max_mb"],
            &["cli", "keep_changes_max_mb"],
        ];
        let switches = [
            &["context", "auto_compact"][..],
            &["defaults", "date_in_prompt"],
            &["cli", "keep_changes"],
            &["cli", "notify"],
            &["cli", "suggestions"],
            &["web_search", "latest_release"],
        ];
        let numbers = numbers.map(|path| (plain(path, whole()), Offer::Change));
        let switches = switches.map(|path| (plain(path, switch()), Offer::Choose));
        for (entry, wanted) in numbers.into_iter().chain(switches) {
            // Nothing that runs takes it, and there is no file to save to.
            assert_eq!(offered(&entry, &answers), Offer::Nothing, "{}", entry.key);
            let at_once = Entry {
                at_once: true,
                ..entry.clone()
            };
            assert_eq!(offered(&at_once, &answers), wanted, "{}", entry.key);
            let saves = Entry {
                saves: true,
                ..entry.clone()
            };
            assert_eq!(offered(&saves, &answers), wanted, "{}", entry.key);
        }
    }

    #[test]
    fn a_switch_the_app_does_not_go_by_or_that_guards_something_is_left_to_the_file() {
        let answers = answered_by("local", None);
        for path in [
            &["sandbox", "enabled"][..],
            &["cli", "agents_md"],
            &["cli", "record"],
            &["budget", "allow_unpriced"],
        ] {
            let entry = Entry {
                at_once: true,
                saves: true,
                ..plain(path, switch())
            };
            assert_eq!(offered(&entry, &answers), Offer::Nothing, "{path:?}");
            // Nor is a change to it taken, should one be asked for.
            assert_eq!(taken_here(&entry.key, switch()), Takes::Other, "{path:?}");
        }
        assert_eq!(taken_here("cli.notify", switch()), switch());
    }

    #[test]
    fn a_change_for_now_goes_back_and_what_the_file_has_is_taken_out_of_it() {
        let for_now = |entry: Entry| Entry {
            came: Came::ThisRun,
            next: Some(Next {
                shown: Arc::default(),
                source: Arc::default(),
                came: Came::File,
            }),
            ..entry
        };
        let of_the_file = |entry: Entry| Entry {
            came: Came::File,
            resets: true,
            saves: true,
            ..entry
        };
        let rounds = || plain(&["defaults", "max_tool_rounds"], whole());
        let tokens = || plain(&["budget", "chatgpt_tokens"], Takes::Tokens);
        assert_eq!(back(&for_now(rounds())), Some(Back::ToWhatItWas));
        assert_eq!(back(&for_now(tokens())), Some(Back::ToWhatItWas));
        assert_eq!(back(&of_the_file(rounds())), Some(Back::ToTheDefault));
        assert_eq!(back(&of_the_file(tokens())), Some(Back::ToTheDefault));
        // A default has nothing to go back to.
        assert_eq!(back(&rounds()), None);
        // Each of the two rules is there to pick.
        assert_eq!(back(&of_the_file(the_rule(&["ask", "deny"]))), None);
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
    fn a_chats_own_temperature_is_named_and_a_change_leads_to_where_it_is_taken_away() {
        let answers = Answers {
            temperature: Finite::new(0.25),
            ..answered_by("local", None)
        };
        let of = |provider: &str| {
            let mut entry = temperature(provider);
            entry.key = Arc::from(format!("providers.{provider}.temperature"));
            entry
        };

        let said = here(&of("local"), &answers, &no_tools()).expect("a sentence");
        assert!(said.contains("temperature of 0.25"), "{said}");
        assert_eq!(
            offered(&of("local"), &answers),
            Offer::Pick(Picked::Temperature)
        );
        // Another provider's is changed as before.
        assert_eq!(here(&of("other"), &answers, &no_tools()), None);
        assert_eq!(offered(&of("other"), &answers), Offer::Change);
    }

    #[test]
    fn the_approval_line_says_what_the_window_does() {
        let approval = entry("cli.approval", "runs every tool without asking");
        let answers = Answers::default();
        let said = |tools: &Tools| here(&approval, &answers, tools).expect("a sentence");

        let asks = said(&tools(Changes::Ask, Confinement::System));
        assert!(asks.contains("you are asked before each change"), "{asks}");
        // A file that says auto is shown and plainly not followed.
        assert!(asks.contains("auto is not followed here"), "{asks}");
        assert!(said(&tools(Changes::Refuse, Confinement::System)).contains("refused"));
        assert!(
            said(&tools(Changes::AsListed, Confinement::System)).contains("the setup file lists")
        );
        assert!(said(&no_tools()).contains("no tools"));
    }

    #[test]
    fn the_sandbox_line_says_what_the_tools_really_have() {
        let sandbox = entry("sandbox.enabled", "on");
        let answers = Answers::default();
        let said = |tools: &Tools| here(&sandbox, &answers, tools).expect("a sentence");

        assert!(said(&tools(Changes::Ask, Confinement::System)).contains("sandbox on"));
        // The engine's list can say on where the system gives less.
        assert!(said(&tools(Changes::Ask, Confinement::Process)).contains("sandbox partial"));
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
        let checks = here(&entry("cli.suggestions", "on"), &answers, &no_tools());
        assert_eq!(checks.as_deref(), Some(OF_THE_CHECKS));
        let records = here(
            &entry("cli.record_chat_max_mb", "1024"),
            &answers,
            &no_tools(),
        );
        assert_eq!(records.as_deref(), Some(OF_THE_RECORDS));
        for key in ["cli.keep_changes", "cli.keep_changes_max_mb"] {
            let copies = here(&entry(key, "200"), &answers, &no_tools());
            assert_eq!(copies.as_deref(), Some(OF_THE_COPIES));
        }

        let files = here(&entry("cli.agents_md", "read"), &answers, &no_tools());
        assert!(files.is_some_and(|said| said.contains("you are asked")));
        // The limits of a turn are given to the engine, and count as listed.
        for key in ["defaults.max_tool_rounds", "defaults.max_repeated_rounds"] {
            assert_eq!(here(&entry(key, "10"), &answers, &no_tools()), None);
        }
    }
}
