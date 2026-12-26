//! How numbers, times and names are written on screen.
//!
//! Pure functions, so every string the window shows can be tested without a
//! window.

use std::path::Path;
use std::time::Duration;

use crate::account::Effort;
use crate::chat::tools::approved_by_person;
use crate::chat::{Receipt, ToolCall};
use crate::engine::StartsFrom;
use crate::models::{Blocked, Missed, Offer, Origin, Place, PlanNote, Running};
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
pub fn answering(offer: &Offer, running: &Running, home: Option<&Path>) -> String {
    match offer.origin {
        Origin::Script => format!("{} · scripted model, no network", offer.model),
        Origin::Plan => format!("{} · your ChatGPT plan", offer.name),
        Origin::Setup => {
            let file = running
                .file
                .as_deref()
                .map_or_else(String::new, |file| format!(" · {}", folder(file, home)));
            let unread = running
                .unread
                .as_deref()
                .map_or_else(String::new, |unread| {
                    format!(" · {} in this folder is not read", file_name(unread))
                });
            format!("{} · {}{file}{unread}", offer.model, offer.provider)
        }
    }
}

/// An effort, as the window names it. No effort asked for is the model's
/// own, which is also what a setup file says for its provider.
pub fn effort(effort: Effort) -> String {
    effort.map_or_else(|| "the model's own".to_owned(), |effort| effort.to_string())
}

/// What stands for no pick of an effort: the effort the setup file sets for
/// the model, named, or that it is the model's own.
pub fn own_effort(own: Effort) -> String {
    own.map_or_else(|| effort(None), |own| format!("the setup file's: {own}"))
}

/// What the status row says answers the next message: the model, and the
/// effort it is asked for or that it is sent none. `own` is the effort the
/// setup file sets for the model, which goes out when none is picked.
pub fn answers_next(model: &str, asked: Effort, own: Effort, takes_effort: bool) -> String {
    match (takes_effort, asked) {
        (false, _) => format!("{model} · no effort setting"),
        (true, Some(asked)) => format!("{model} · effort: {asked}"),
        (true, None) => match own {
            Some(own) => format!("{model} · effort: {own}, from the setup file"),
            None => format!("{model} · effort: {}", effort(None)),
        },
    }
}

/// Where a model's requests go, after the word "to" or on its own.
pub fn whereabouts(place: &Place) -> String {
    match place {
        Place::Here => "this machine".to_owned(),
        Place::Away(place) => place.clone(),
        Place::BuiltIn => "nowhere: it is built into the app".to_owned(),
    }
}

/// One line of the picker under a model's name: what it is called in the
/// setup, and where it runs.
pub fn offer_note(offer: &Offer) -> String {
    match (offer.origin, &offer.place) {
        (Origin::Script, _) => "built into the app, no network".to_owned(),
        (Origin::Plan, place) => whereabouts(place),
        (Origin::Setup, Place::Here) => format!("{} · on this machine", offer.provider),
        (Origin::Setup, place) => format!("{} · {}", offer.provider, whereabouts(place)),
    }
}

/// Why a model of the picker cannot be picked right now.
pub fn blocked(why: &Blocked) -> &'static str {
    match why {
        Blocked::SignIn => "needs the sign-in",
        Blocked::Capped(_) => "kept out by the spend cap",
        Blocked::Busy => "takes over after this answer",
    }
}

/// What the window says when a model that waited for an answer to finish
/// did not take over, so the pick does not just disappear.
pub fn missed(name: &str, why: &Missed) -> String {
    let why = match why {
        Missed::Gone => "it is not in the list any more",
        Missed::Blocked(Blocked::SignIn) => "it needs the sign-in",
        Missed::Blocked(Blocked::Capped(_)) => "the spend cap keeps it out",
        Missed::Blocked(Blocked::Busy) => "an answer is still arriving",
    };
    format!("{name} did not take over: {why}.")
}

/// What the status row says while a model waits for the answer to finish.
pub fn waiting(name: &str) -> String {
    format!("then {name}")
}

/// What the picker says about the person's ChatGPT plan, where there is
/// something to say. This is what is on screen before anybody signs in.
pub fn plan_note(note: &PlanNote) -> Option<String> {
    Some(match note {
        PlanNote::Absent | PlanNote::Listed => return None,
        PlanNote::Reading => "Reading the saved sign-in.".to_owned(),
        PlanNote::Unavailable(why) => {
            format!("Signing in with ChatGPT cannot be used here: {why}")
        }
        PlanNote::SignedOut => "Nobody is signed in. Signing in with ChatGPT, in the sidebar, \
             adds the models of your plan to this list. OpenAI lists them for each account, \
             so they cannot be shown before you sign in."
            .to_owned(),
        PlanNote::Underway => "The sign-in is changing. See the sidebar.".to_owned(),
        PlanNote::NoPlan => "This sign-in may not use your plan, so it adds no models. Sign \
             in again in the sidebar and allow plan usage."
            .to_owned(),
        PlanNote::Asking => "Asking OpenAI for your plan's models.".to_owned(),
        PlanNote::Unlisted(why) => format!("Your plan's models could not be listed: {why}"),
        PlanNote::Empty => "Your plan offers this app no models.".to_owned(),
    })
}

/// What the picker says when the setup's spend cap keeps the plan's models
/// out, with the file that says so.
pub fn capped_note(file: &Path, home: Option<&Path>) -> String {
    format!(
        "{} sets a spend cap. A cap counts dollars and the plan has no prices, so the engine \
         does not start with both. That file is where to say that requests without a price \
         are all right, or to remove the cap. The app leaves it as it is.",
        folder(file, home)
    )
}

/// What the picker says under the effort levels.
///
/// The engine does not know which levels a model takes, and the app does
/// not guess: the provider refuses a level it does not take, and the
/// answer then fails with the provider's own reason.
pub fn effort_note(answering: Option<&Offer>) -> String {
    match answering {
        Some(offer) if offer.efforts.is_empty() => format!(
            "{} is not sent an effort: requests to its provider have no place for one. What \
             you pick here is kept for a model that is.",
            offer.name
        ),
        _ => "Sent from your next message. Which levels a model takes is not known here: if \
              it refuses one, the answer fails with the provider's reason, and you can pick \
              another."
            .to_owned(),
    }
}

/// What the window asks before a chat is sent somewhere it has not been
/// sent by the model that answers now.
pub fn leave_question(name: &str, place: &Place, turns: usize) -> String {
    let all = match turns {
        1 => "its one turn".to_owned(),
        turns => format!("all {turns} of its turns"),
    };
    format!(
        "{name} answers from {}. This chat has not been sent there: {all} would go with your \
         next message.",
        whereabouts(place)
    )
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
pub const fn start_note(origin: Origin) -> &'static str {
    match origin {
        Origin::Script => {
            "This window answers from a script, so it needs no server and no key. Every \
             answer still travels through the engine and its actors, a few words at a time."
        }
        Origin::Plan => {
            "Answers come from the model named above, on your ChatGPT plan. What you ask \
             here counts against your plan's limits. Turns are not saved when the window \
             closes."
        }
        Origin::Setup => {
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
            model: Arc::from("qwen3:8b"),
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
            model: Arc::from("qwen3:8b"),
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

    fn offer(origin: Origin, provider: &str, model: &str, place: Place) -> Offer {
        Offer {
            provider: provider.to_owned(),
            model: model.to_owned(),
            name: model.to_owned(),
            origin,
            place,
            efforts: crate::account::EFFORTS.to_vec(),
            own_effort: None,
            signed: origin == Origin::Plan,
        }
    }

    #[test]
    fn the_model_in_use_is_named_with_where_it_is_from() {
        let home = Path::new("/home/dana");
        let running = Running {
            file: Some(PathBuf::from("/home/dana/.config/acton-ai/config.toml")),
            ..Running::default()
        };
        let scripted = offer(Origin::Script, "scripted", "scripted-demo", Place::BuiltIn);
        let configured = offer(Origin::Setup, "local", "qwen3:8b", Place::Here);
        let plan = offer(
            Origin::Plan,
            "chatgpt plan: gpt-stand-in",
            "gpt-stand-in",
            Place::Away("OpenAI, on your ChatGPT plan".to_owned()),
        );

        assert_eq!(
            answering(&scripted, &running, Some(home)),
            "scripted-demo · scripted model, no network"
        );
        assert_eq!(
            answering(&configured, &running, Some(home)),
            "qwen3:8b · local · ~/.config/acton-ai/config.toml"
        );
        assert_eq!(
            answering(&plan, &running, Some(home)),
            "gpt-stand-in · your ChatGPT plan"
        );
        let unread = Running {
            unread: Some(PathBuf::from("/work/cloned/acton-ai.toml")),
            ..running
        };
        assert!(
            answering(&configured, &unread, Some(home))
                .ends_with("· acton-ai.toml in this folder is not read")
        );
        assert_ne!(start_note(Origin::Script), start_note(Origin::Setup));
        assert!(start_note(Origin::Plan).contains("plan's limits"));
    }

    #[test]
    fn the_status_row_says_what_answers_next_and_with_what_effort() {
        use acton_ai::llm::ReasoningEffort;

        assert_eq!(
            answers_next("gemma3", None, None, true),
            "gemma3 · effort: the model's own"
        );
        assert_eq!(
            answers_next("gpt-stand-in", Some(ReasoningEffort::High), None, true),
            "gpt-stand-in · effort: high"
        );
        // An effort the setup file sets goes out when none is picked, so
        // it is named. A pick in the window wins over it.
        let files = Some(ReasoningEffort::Medium);
        assert_eq!(
            answers_next("gemma3", None, files, true),
            "gemma3 · effort: medium, from the setup file"
        );
        assert_eq!(
            answers_next("gemma3", Some(ReasoningEffort::Low), files, true),
            "gemma3 · effort: low"
        );
        assert_eq!(own_effort(files), "the setup file's: medium");
        assert_eq!(own_effort(None), "the model's own");
        // A provider that is sent none says so, whatever was picked.
        assert_eq!(
            answers_next("claude-sonnet", Some(ReasoningEffort::High), files, false),
            "claude-sonnet · no effort setting"
        );
        let named: Vec<String> = crate::account::EFFORTS
            .iter()
            .map(|level| effort(Some(*level)))
            .collect();
        assert_eq!(named, ["none", "minimal", "low", "medium", "high"]);
    }

    #[test]
    fn every_model_of_the_picker_says_where_it_runs() {
        let away = |host: &str| Place::Away(host.to_owned());
        assert_eq!(
            offer_note(&offer(Origin::Setup, "local", "gemma3", Place::Here)),
            "local · on this machine"
        );
        assert_eq!(
            offer_note(&offer(
                Origin::Setup,
                "claude",
                "claude-sonnet",
                away("api.anthropic.com")
            )),
            "claude · api.anthropic.com"
        );
        assert_eq!(
            offer_note(&offer(
                Origin::Plan,
                "chatgpt plan: gpt-stand-in",
                "gpt-stand-in",
                away("OpenAI, on your ChatGPT plan")
            )),
            "OpenAI, on your ChatGPT plan"
        );
        assert_eq!(
            offer_note(&offer(
                Origin::Script,
                "scripted",
                "scripted-demo",
                Place::BuiltIn
            )),
            "built into the app, no network"
        );
    }

    #[test]
    fn before_signing_in_the_picker_says_what_signing_in_adds() {
        let signed_out = plan_note(&PlanNote::SignedOut).expect("something to say");
        assert!(signed_out.contains("adds the models of your plan"));
        assert!(signed_out.contains("cannot be shown before you sign in"));
        assert_eq!(plan_note(&PlanNote::Listed), None);
        assert_eq!(plan_note(&PlanNote::Absent), None);
        assert_eq!(
            plan_note(&PlanNote::Unlisted("offline".to_owned())).as_deref(),
            Some("Your plan's models could not be listed: offline")
        );
    }

    #[test]
    fn a_cap_that_keeps_the_plan_out_names_its_file_and_is_left_alone() {
        let note = capped_note(
            Path::new("/home/dana/.config/acton-ai-desktop/config.toml"),
            Some(Path::new("/home/dana")),
        );
        assert!(note.starts_with("~/.config/acton-ai-desktop/config.toml sets a spend cap."));
        assert!(note.ends_with("The app leaves it as it is."));
        assert_eq!(
            blocked(&Blocked::Capped(PathBuf::from("/x"))),
            "kept out by the spend cap"
        );
    }

    #[test]
    fn a_model_that_waited_and_did_not_take_over_says_why() {
        assert_eq!(
            missed("Stand-in", &Missed::Gone),
            "Stand-in did not take over: it is not in the list any more."
        );
        assert_eq!(
            missed("Stand-in", &Missed::Blocked(Blocked::SignIn)),
            "Stand-in did not take over: it needs the sign-in."
        );
        assert_eq!(
            missed(
                "Stand-in",
                &Missed::Blocked(Blocked::Capped(PathBuf::from("/x")))
            ),
            "Stand-in did not take over: the spend cap keeps it out."
        );
        assert_eq!(waiting("Stand-in"), "then Stand-in");
    }

    #[test]
    fn a_provider_that_is_sent_no_effort_is_said_to_be() {
        let mut claude = offer(
            Origin::Setup,
            "claude",
            "claude-sonnet",
            Place::Away("api.anthropic.com".to_owned()),
        );
        claude.efforts.clear();
        assert!(effort_note(Some(&claude)).starts_with("claude-sonnet is not sent an effort"));

        // No model is claimed to take a level.
        let local = offer(Origin::Setup, "local", "gemma3", Place::Here);
        let note = effort_note(Some(&local));
        assert!(note.contains("Which levels a model takes is not known here"));
        assert!(note.contains("the provider's reason"));
    }

    #[test]
    fn sending_a_chat_somewhere_new_is_asked_in_words() {
        assert_eq!(
            leave_question(
                "claude-sonnet",
                &Place::Away("api.anthropic.com".to_owned()),
                3
            ),
            "claude-sonnet answers from api.anthropic.com. This chat has not been sent there: \
             all 3 of its turns would go with your next message."
        );
        assert!(
            leave_question("m", &Place::Away("x".to_owned()), 1).contains("its one turn would go")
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
