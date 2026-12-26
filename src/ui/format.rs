//! How numbers, times and names are written on screen.
//!
//! Pure functions, so every string the window shows can be tested without a
//! window.

use std::path::Path;
use std::time::Duration;

use crate::account::Choice;
use crate::chat::tools::approved_by_person;
use crate::chat::{Receipt, ToolCall};
use crate::engine::StartsFrom;
use crate::setup::{Using, Via};
use crate::trust::Tools;

/// How many characters of a chat's first question make its name.
const TITLE_LENGTH: usize = 44;

/// How many characters of a turn's id the receipt shows.
const ID_TAIL: usize = 6;

/// A running time as minutes and seconds: `0:07`, `12:40`.
#[must_use]
pub fn clock(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// How long something took: `0.4s`, `38s`, `2m 05s`.
#[must_use]
pub fn took(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds >= 60 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else if seconds >= 10 {
        format!("{seconds}s")
    } else {
        format!("{}.{}s", seconds, elapsed.subsec_millis() / 100)
    }
}

/// A count with a comma between thousands: `14,210`.
#[must_use]
pub fn count(number: u64) -> String {
    let digits = number.to_string();
    let first = digits.len() % 3;
    let (head, tail) = digits.split_at(first);
    let groups = tail.as_bytes().chunks(3).map(String::from_utf8_lossy);
    std::iter::once(head.into())
        .chain(groups)
        .filter(|group| !group.is_empty())
        .collect::<Vec<_>>()
        .join(",")
}

/// The measured part of a receipt: `38s · 14,210 in, 1,932 out`.
///
/// The count going in is the whole prompt. When a prompt cache served part
/// of it, that part is named beside it: `23,480 in (21,172 from cache)`.
#[must_use]
pub fn receipt(receipt: &Receipt) -> String {
    let cached = match receipt.cached_tokens {
        0 => String::new(),
        cached => format!(" ({} from cache)", count(cached)),
    };
    format!(
        "{} · {} in{cached}, {} out",
        took(receipt.elapsed),
        count(receipt.input_tokens),
        count(receipt.output_tokens),
    )
}

/// How many tools a turn called and how many of those the person approved:
/// `3 tool calls, 1 you approved`. Nothing for a turn that called none.
#[must_use]
pub fn tool_count(tools: &[ToolCall]) -> Option<String> {
    let calls = match tools.len() {
        0 => return None,
        1 => "1 tool call".to_owned(),
        many => format!("{many} tool calls"),
    };
    Some(match approved_by_person(tools) {
        0 => calls,
        approved => format!("{calls}, {approved} you approved"),
    })
}

/// Where a call runs, in a sentence for the question about it.
#[must_use]
pub fn place(tools: &Tools, home: Option<&Path>) -> String {
    match tools {
        Tools::Off(why) => why.label(),
        Tools::On {
            folder: place,
            confinement,
            ..
        } => format!(
            "Runs in {} · {}",
            folder(place, home),
            confinement.meaning()
        ),
    }
}

/// The end of a long id, enough to tell two apart: `…9edd1r`.
#[must_use]
pub fn id_tail(id: &str) -> String {
    let skip = id.chars().count().saturating_sub(ID_TAIL);
    if skip == 0 {
        id.to_owned()
    } else {
        format!("…{}", id.chars().skip(skip).collect::<String>())
    }
}

/// `1 turn`, `15 turns`.
#[must_use]
pub fn turn_count(turns: usize) -> String {
    if turns == 1 {
        "1 turn".to_owned()
    } else {
        format!("{turns} turns")
    }
}

/// The name of a chat: the start of its first question, on one line.
#[must_use]
pub fn chat_title(first_question: Option<&str>) -> String {
    let Some(line) = first_question.and_then(|question| question.lines().next()) else {
        return "New chat".to_owned();
    };
    if line.chars().count() <= TITLE_LENGTH {
        return line.to_owned();
    }
    let cut: String = line.chars().take(TITLE_LENGTH).collect();
    // Break at the last space when there is one, so no word is cut in half.
    let kept = cut.rsplit_once(' ').map_or(cut.as_str(), |(kept, _)| kept);
    format!("{}…", kept.trim_end())
}

/// A folder as a person writes it, with `~` for their home.
#[must_use]
pub fn folder(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// What answers, in one line: the model, then where it is from.
pub fn using(using: &Using, home: Option<&Path>) -> String {
    match &using.via {
        Via::Script => format!("{} · scripted model, no network", using.model),
        Via::Plan => format!("{} · your ChatGPT plan", using.model),
        Via::Provider { name, file, unread } => {
            let unread = unread.as_deref().map_or_else(String::new, |unread| {
                format!(" · {} in this folder is not read", file_name(unread))
            });
            format!("{} · {name} · {}{unread}", using.model, folder(file, home))
        }
    }
}

/// A file's own name, without its folder.
fn file_name(file: &Path) -> String {
    file.file_name().map_or_else(
        || file.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// What is starting, in one line: the setup file, the plan's model, or the
/// scripted model.
pub fn starting(source: &StartsFrom, home: Option<&Path>) -> String {
    match source {
        StartsFrom::Script => "the scripted model, no network".to_owned(),
        StartsFrom::File(file) => format!("from {}", folder(file, home)),
        StartsFrom::Plan(model) => format!("{model} on your ChatGPT plan"),
    }
}

/// What the window asks before it ends a chat that has messages in it:
/// turns are not saved, so a new model's new chat is the end of this one.
pub fn new_chat_question(choice: &Choice) -> String {
    let with = match choice {
        Choice::Plan { model } => model.as_str(),
        Choice::Setup => "the setup's model",
    };
    format!("Start a new chat with {with}? This chat is not saved, and it ends here.")
}

/// How long a start may take before the window explains the wait.
const SLOW_START: Duration = Duration::from_secs(8);

/// What the window adds once a start has taken a while, so that waiting
/// does not look like being stuck.
pub fn slow_start_note(elapsed: Duration) -> Option<&'static str> {
    (elapsed >= SLOW_START).then_some(
        "Still starting. A server on this machine may be loading the model into memory, \
         which can take a minute or more the first time. Closing the window stops the wait.",
    )
}

/// What an empty chat says about the model that will answer.
pub const fn start_note(using: &Using) -> &'static str {
    match using.via {
        Via::Script => {
            "This window answers from a script, so it needs no server and no key. Every \
             answer still travels through the engine and its actors, a few words at a time."
        }
        Via::Plan => {
            "Answers come from the model named above, on your ChatGPT plan. What you ask \
             here counts against your plan's limits. Turns are not saved when the window \
             closes."
        }
        Via::Provider { .. } => {
            "Answers come from the model named above. Turns are not saved when the window \
             closes."
        }
    }
}

/// Text that Markdown shows exactly as written: every character Markdown
/// gives a meaning to is escaped.
pub fn plain(text: &str) -> String {
    text.chars()
        .fold(String::with_capacity(text.len()), |mut plain, character| {
            if character.is_ascii_punctuation() {
                plain.push('\\');
            }
            plain.push(character);
            plain
        })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;

    #[test]
    fn a_running_time_reads_as_a_clock() {
        assert_eq!(clock(Duration::ZERO), "0:00");
        assert_eq!(clock(Duration::from_millis(7_900)), "0:07");
        assert_eq!(clock(Duration::from_secs(760)), "12:40");
    }

    #[test]
    fn a_short_time_keeps_its_tenths() {
        assert_eq!(took(Duration::from_millis(430)), "0.4s");
        assert_eq!(took(Duration::from_millis(9_960)), "9.9s");
        assert_eq!(took(Duration::from_secs(38)), "38s");
        assert_eq!(took(Duration::from_secs(125)), "2m 05s");
    }

    #[test]
    fn thousands_are_separated() {
        assert_eq!(count(0), "0");
        assert_eq!(count(932), "932");
        assert_eq!(count(1_932), "1,932");
        assert_eq!(count(14_210), "14,210");
        assert_eq!(count(1_000_000), "1,000,000");
    }

    #[test]
    fn a_receipt_says_what_the_turn_took() {
        let receipt = receipt(&Receipt {
            elapsed: Duration::from_secs(38),
            input_tokens: 14_210,
            cached_tokens: 0,
            output_tokens: 1_932,
            turn: Arc::from("turn_01h455vb4pex5vsknk084sn02q"),
        });

        assert_eq!(receipt, "38s · 14,210 in, 1,932 out");
    }

    #[test]
    fn a_receipt_names_the_part_of_the_prompt_a_cache_served() {
        let receipt = receipt(&Receipt {
            elapsed: Duration::from_secs(13),
            input_tokens: 23_480,
            cached_tokens: 21_172,
            output_tokens: 602,
            turn: Arc::from("turn_01h455vb4pex5vsknk084sn02q"),
        });

        assert_eq!(receipt, "13s · 23,480 in (21,172 from cache), 602 out");
    }

    #[test]
    fn a_long_id_shows_its_end() {
        assert_eq!(id_tail("turn_01h455vb4pex5vsknk084sn02q"), "…4sn02q");
        assert_eq!(id_tail("short"), "short");
    }

    #[test]
    fn turns_are_counted_in_words() {
        assert_eq!(turn_count(0), "0 turns");
        assert_eq!(turn_count(1), "1 turn");
        assert_eq!(turn_count(15), "15 turns");
    }

    #[test]
    fn a_chat_is_named_after_its_first_question() {
        assert_eq!(chat_title(None), "New chat");
        assert_eq!(chat_title(Some("fix it")), "fix it");
        assert_eq!(chat_title(Some("first line\nsecond line")), "first line");
        assert_eq!(
            chat_title(Some(
                "why does test_median fail on an empty list when the list is empty"
            )),
            "why does test_median fail on an empty list…"
        );
    }

    #[test]
    fn a_folder_under_home_starts_with_a_tilde() {
        let home = Path::new("/home/dana");

        assert_eq!(
            folder(Path::new("/home/dana/code/app"), Some(home)),
            "~/code/app"
        );
        assert_eq!(folder(Path::new("/home/dana"), Some(home)), "~");
        assert_eq!(folder(Path::new("/srv/app"), Some(home)), "/srv/app");
        assert_eq!(folder(Path::new("/srv/app"), None), "/srv/app");
    }

    #[test]
    fn plain_text_keeps_its_marks() {
        assert_eq!(plain("a *b* `c`"), "a \\*b\\* \\`c\\`");
        assert_eq!(plain("plain words"), "plain words");
    }

    #[test]
    fn the_model_in_use_is_named_with_where_it_is_from() {
        let home = Path::new("/home/dana");
        let scripted = Using {
            model: "scripted-demo".to_owned(),
            via: Via::Script,
        };
        let configured = Using {
            model: "qwen3:8b".to_owned(),
            via: Via::Provider {
                name: "local".to_owned(),
                file: PathBuf::from("/home/dana/.config/acton-ai/config.toml"),
                unread: None,
            },
        };

        assert_eq!(
            using(&scripted, Some(home)),
            "scripted-demo · scripted model, no network"
        );
        assert_eq!(
            using(&configured, Some(home)),
            "qwen3:8b · local · ~/.config/acton-ai/config.toml"
        );
        assert_ne!(start_note(&scripted), start_note(&configured));

        let plan = Using {
            model: "gpt-stand-in".to_owned(),
            via: Via::Plan,
        };
        assert_eq!(using(&plan, Some(home)), "gpt-stand-in · your ChatGPT plan");
        assert!(start_note(&plan).contains("plan's limits"));
    }

    #[test]
    fn ending_a_chat_for_another_model_is_asked_in_words() {
        assert_eq!(
            new_chat_question(&Choice::Plan {
                model: "gpt-stand-in".to_owned()
            }),
            "Start a new chat with gpt-stand-in? This chat is not saved, and it ends here."
        );
        assert!(new_chat_question(&Choice::Setup).contains("the setup's model"));
    }

    #[test]
    fn a_setup_left_unread_in_the_folder_is_named_beside_the_one_in_use() {
        let configured = Using {
            model: "qwen3:8b".to_owned(),
            via: Via::Provider {
                name: "local".to_owned(),
                file: PathBuf::from("/home/dana/.config/acton-ai/config.toml"),
                unread: Some(PathBuf::from("/home/dana/code/cloned/acton-ai.toml")),
            },
        };

        assert_eq!(
            using(&configured, Some(Path::new("/home/dana"))),
            "qwen3:8b · local · ~/.config/acton-ai/config.toml · acton-ai.toml in this \
             folder is not read"
        );
    }

    #[test]
    fn a_start_names_what_is_starting() {
        let home = Path::new("/home/dana");

        assert_eq!(
            starting(
                &StartsFrom::File(PathBuf::from("/home/dana/.config/acton-ai/config.toml")),
                Some(home)
            ),
            "from ~/.config/acton-ai/config.toml"
        );
        assert_eq!(
            starting(&StartsFrom::Script, Some(home)),
            "the scripted model, no network"
        );
        assert_eq!(
            starting(&StartsFrom::Plan("gpt-stand-in".to_owned()), Some(home)),
            "gpt-stand-in on your ChatGPT plan"
        );
    }

    #[test]
    fn only_a_slow_start_is_explained() {
        assert_eq!(slow_start_note(Duration::from_secs(2)), None);
        assert!(slow_start_note(Duration::from_secs(8)).is_some());
        assert!(slow_start_note(Duration::from_secs(90)).is_some());
    }
}
