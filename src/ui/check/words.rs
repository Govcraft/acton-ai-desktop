//! What the page that checks an answer says.

use std::path::Path;

use acton_ai::approval::make_safe;
use acton_ai::case::{Carried, CaseError, CasesErrorKind, CheckFailure, Kept};
use acton_ai::memory::note::Noted;
use acton_ai::messages::Usage;

use crate::checks::draft::{Judged, Kind, Stands, Wrong};
use crate::checks::{Not, TakesAlong, Turn};
use crate::trust::shown::one_line;
use crate::ui::drops::quoted;
use crate::ui::format;

/// How many of the calls that go along are listed.
const CALLS_LISTED: usize = 8;

/// The most of what a call was given that is shown.
const CALL_MAX: usize = 90;

/// `number` with the word that fits it.
pub fn many(number: usize, one: &str, more: &str) -> String {
    let count = format::count(u64::try_from(number).unwrap_or(u64::MAX));
    format!("{count} {}", if number == 1 { one } else { more })
}

/// How large a part of a case is.
pub fn size(bytes: usize) -> String {
    if bytes < 1024 {
        many(bytes, "byte", "bytes")
    } else {
        many(bytes.div_ceil(1024), "KB", "KB")
    }
}

/// What a line of this kind asks, over what is written on it.
pub const fn asks(kind: Kind) -> &'static str {
    match kind {
        Kind::Contains => "The answer contains",
        Kind::Lacks => "The answer does not contain",
        Kind::Is => "The answer is exactly",
        Kind::Matches => "The answer matches the pattern",
        Kind::Json => "The answer is JSON that has",
        Kind::Called => "The model called the tool",
        Kind::NotCalled => "The model did not call the tool",
    }
}

/// The same on the button that adds one.
pub const fn adds(kind: Kind) -> &'static str {
    match kind {
        Kind::Contains => "Contains",
        Kind::Lacks => "Does not contain",
        Kind::Is => "Is exactly",
        Kind::Matches => "Matches a pattern",
        Kind::Json => "Is JSON",
        Kind::Called => "Called a tool",
        Kind::NotCalled => "Did not call a tool",
    }
}

/// What an empty line of this kind shows.
pub const fn hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Contains | Kind::Lacks => "Words, with capitals as they have to be",
        Kind::Is => "The whole answer",
        Kind::Matches => "A regular expression, such as ^Yes",
        Kind::Json => "The fields that matter, such as {\"total\": 3}",
        Kind::Called | Kind::NotCalled => "The tool's name, such as read_file",
    }
}

/// How the answer stands to a line, in a word beside it.
pub const fn stands(stands: &Stands) -> Option<&'static str> {
    match stands {
        Stands::Blank => None,
        Stands::Passes => Some("Passes"),
        Stands::Misses(_) => Some("Misses"),
        Stands::Wrong(_) => Some("No check yet"),
    }
}

/// What else there is to say of a line: why it is no check, or where the
/// answer differs when the line does not say that itself.
pub fn why(stands: &Stands) -> Option<String> {
    match stands {
        Stands::Wrong(Wrong::Pattern(why)) => Some(make_safe(why)),
        Stands::Wrong(Wrong::Json(why)) => Some(format!("This is not JSON: {}", make_safe(why))),
        Stands::Wrong(Wrong::Second) => Some(
            "There is one like this above, and an answer can be held to only one. Remove either."
                .to_owned(),
        ),
        Stands::Misses(CheckFailure::JsonDiffers(differs)) => Some(make_safe(
            &CheckFailure::JsonDiffers(differs.clone()).to_string(),
        )),
        Stands::Misses(CheckFailure::NotJson) => Some("The answer is not JSON.".to_owned()),
        _ => None,
    }
}

/// How the answer stands to all of them. The flag says whether there is
/// something to put right.
pub fn verdict(judged: &Judged) -> (String, bool) {
    let wrong = judged
        .lines
        .iter()
        .filter(|stands| matches!(stands, Stands::Wrong(_)))
        .count();
    if wrong > 0 {
        let lines = many(wrong, "line is", "lines are");
        return (
            format!("{lines} no check yet. Put that right or remove it to keep the rest."),
            true,
        );
    }
    match (judged.checks(), judged.missed()) {
        (0, _) => ("There is no check yet.".to_owned(), false),
        (1, 0) => ("This answer passes.".to_owned(), false),
        (checks, 0) => (format!("This answer passes all {checks} checks."), false),
        (checks, missed) => {
            let of = if checks == 1 {
                "This answer misses it.".to_owned()
            } else {
                format!("This answer misses {missed} of {checks} checks.")
            };
            (
                format!(
                    "{of} You can keep it all the same, to see when a later one gets it right."
                ),
                true,
            )
        }
    }
}

/// The tools the turn called, each once.
pub fn called(turn: &Turn) -> Option<String> {
    let names = tools_called(turn);
    let names: Vec<_> = names.iter().map(|name| make_safe(name)).collect();
    (!names.is_empty()).then(|| format!("Tools it called: {}", names.join(", ")))
}

/// Their names.
pub fn tools_called(turn: &Turn) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for call in &turn.record.tool_calls {
        if !names.contains(&call.name) {
            names.push(call.name.clone());
        }
    }
    names
}

/// What the tool work before the turn comes to, and that it goes along.
pub fn goes_along(along: &TakesAlong) -> Option<String> {
    if along.calls.is_empty() {
        return None;
    }
    let calls = many(along.calls.len(), "tool call", "tool calls");
    let mut said = format!(
        "The model had this in front of it when it answered: {calls} from before the question, \
         {} in all. What a tool read or wrote can be in there whole, so look at them before you \
         share the file.",
        size(along.bytes())
    );
    if along.replaced > 0 {
        let results = many(along.replaced, "result is", "results are");
        said.push_str(&format!(
            " That is more than a case holds, so {results} left out, the oldest first, with a \
             line in their place."
        ));
    }
    Some(said)
}

/// The calls themselves, a line for each.
pub fn calls(along: &TakesAlong) -> Vec<String> {
    let line = |call: &Carried| {
        let given = one_line(&call.headline.text, CALL_MAX);
        format!("{} {given} ({})", make_safe(&call.tool), size(call.bytes))
    };
    let more = along.calls.len().saturating_sub(CALLS_LISTED);
    along
        .calls
        .iter()
        .take(CALLS_LISTED)
        .map(line)
        .chain((more > 0).then(|| format!("and {} more", format::count(more as u64))))
        .collect()
}

/// That a turn makes no case at all.
pub fn makes_none(why: &CaseError) -> String {
    format!("This turn can't be kept: {}.", make_safe(&why.to_string()))
}

/// What asking the model took.
pub fn took(usage: &Usage) -> Option<String> {
    (!usage.is_empty()).then(|| {
        let sent = usage.input_tokens + usage.cache_read_tokens + usage.cache_creation_tokens;
        format!(
            "The model was asked for these in a request of its own: {} tokens sent, {} back.",
            format::count(sent),
            format::count(usage.output_tokens)
        )
    })
}

/// That a model proposed nothing. `None` where the person wanted that.
pub fn not_proposed(why: &Not) -> Option<String> {
    let why = match why {
        Not::Because(CasesErrorKind::Skipped | CasesErrorKind::Replaced) => return None,
        Not::Because(why) => why.to_string(),
        Not::Unheard(why) => why.to_string(),
    };
    Some(format!("No check was proposed: {}.", make_safe(&why)))
}

/// That the turn was not kept.
pub fn not_kept(why: &Not) -> String {
    match why {
        Not::Because(why) => format!("It was not kept: {}.", make_safe(&why.to_string())),
        Not::Unheard(why) => format!(
            "It is not known whether it was kept: {}. The file says.",
            make_safe(why)
        ),
    }
}

/// That it was, and where.
pub fn kept(kept: &Kept, home: Option<&Path>) -> String {
    let file = format::folder(&kept.dataset, home);
    let there = match kept.case.cases {
        1 => "It is the first case there.".to_owned(),
        cases => format!("There are {} cases in it now.", format::count(cases as u64)),
    };
    format!(
        "Kept as {} in {}. {there}",
        make_safe(&kept.case.id),
        make_safe(&file)
    )
}

/// The command that asks every question in the file again. It has nobody to
/// ask about the tools in `asks_first`.
pub fn command(dataset: &Path, asks_first: &[String]) -> String {
    let dataset = quoted(&dataset.to_string_lossy());
    let unasked = if asks_first.is_empty() {
        ""
    } else {
        " --approval auto"
    };
    format!("acton-ai eval chat --dataset {dataset}{unasked}")
}

/// What the case holds that nobody said in the chat: the model was told it
/// with a question, and the person may not think of it when they share it.
fn told_besides(told: &[Noted]) -> Option<String> {
    let ran = told.iter().filter(|it| matches!(it, Noted::Command(_)));
    let printed = match ran.count() {
        0 => None,
        1 => Some("what a command you ran printed".to_owned()),
        ran => Some(format!("what {ran} commands you ran printed")),
    };
    let mut memory = told
        .iter()
        .filter(|it| matches!(it, Noted::MemoryChanged(_)));
    let news = memory
        .next()
        .map(|_| "news of the project's memory".to_owned());
    let both: Vec<_> = printed.into_iter().chain(news).collect();
    (!both.is_empty()).then(|| format!("It also holds {}.", both.join(" and ")))
}

/// What the person should know of the case before they run or share it.
pub fn notes(kept: &Kept) -> Vec<String> {
    let made = &kept.made;
    let names = |tools: &[String]| {
        let names: Vec<_> = tools.iter().map(|name| make_safe(name)).collect();
        names.join(", ")
    };
    let some = |number: usize, said: String| (number > 0).then_some(said);
    [
        some(
            made.asks_first.len(),
            format!(
                "The turn called tools that ask you first: {}. The command has nobody to ask, so \
                 --approval auto lets them run unasked.",
                names(&made.asks_first)
            ),
        ),
        some(
            made.origin.live_tools.len(),
            format!(
                "It also called tools whose answers change from day to day: {}. The command \
                 leaves those out unless its job named chat lists them.",
                names(&made.origin.live_tools)
            ),
        ),
        some(
            made.images,
            format!(
                "The model was sent {}, which a case can't hold.",
                many(made.images, "picture", "pictures")
            ),
        ),
        some(
            made.results_replaced,
            format!(
                "{} left out for lack of room, so it is not quite what the model saw.",
                many(
                    made.results_replaced,
                    "earlier tool result was",
                    "earlier tool results were"
                )
            ),
        ),
        some(
            made.removed,
            format!(
                "{} taken out as a password or key, so it is not quite what the model saw.",
                many(made.removed, "value was", "values were")
            ),
        ),
        some(
            made.generated,
            format!(
                "{} could be an ID or a key and stayed in. Look at that before you share the \
                 file.",
                many(made.generated, "value", "values")
            ),
        ),
        told_besides(&made.told()),
        Some(
            "The case holds what was said in this chat up to that question. Read it before you \
             share the file."
                .to_owned(),
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use acton_ai::case::Observed;
    use acton_ai::memory::note;
    use acton_ai::messages::Message;
    use acton_ai::shell::NOTE_OPENING;

    use super::*;
    use crate::checks::draft::{Line, judge};

    fn judged(lines: &[(Kind, &str)]) -> Judged {
        let lines: Vec<_> = lines
            .iter()
            .map(|(kind, text)| Line::new(*kind, *text))
            .collect();
        judge(&lines, &Observed::new("There are three."))
    }

    #[test]
    fn the_verdict_says_how_many_checks_are_missed() {
        let said = |lines: &[(Kind, &str)]| verdict(&judged(lines));
        assert_eq!(said(&[(Kind::Contains, " ")]).0, "There is no check yet.");
        let passes = (Kind::Contains, "three");
        let misses = (Kind::Contains, "four");
        assert_eq!(said(&[passes]), ("This answer passes.".to_owned(), false));
        assert!(said(&[passes, passes]).0.contains("all 2 checks"));
        assert!(said(&[misses]).0.starts_with("This answer misses it."));
        assert!(said(&[passes, misses]).0.contains("misses 1 of 2 checks"));
    }

    #[test]
    fn a_line_that_is_no_check_is_said_before_all_else() {
        let judged = judged(&[(Kind::Contains, "four"), (Kind::Matches, "(")]);
        let (said, warns) = verdict(&judged);
        assert!(said.starts_with("1 line is no check yet."), "{said}");
        assert!(warns);
        assert!(why(&judged.lines[1]).is_some());
        // The line itself says what is missing.
        assert_eq!(why(&judged.lines[0]), None);
    }

    #[test]
    fn small_parts_are_not_called_nothing() {
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(1023), "1,023 bytes");
        assert_eq!(size(1025), "2 KB");
    }

    #[test]
    fn the_command_can_be_pasted_as_it_is() {
        // Each system's shells have their own quotes.
        let quote = if cfg!(windows) { '"' } else { '\'' };
        assert_eq!(
            command(Path::new("/home/dana/my work/cases.jsonl"), &[]),
            format!("acton-ai eval chat --dataset {quote}/home/dana/my work/cases.jsonl{quote}")
        );
        let asks = command(Path::new("/work/cases.jsonl"), &["bash".to_owned()]);
        assert_eq!(
            asks,
            "acton-ai eval chat --dataset /work/cases.jsonl --approval auto"
        );
    }

    #[test]
    fn a_case_that_holds_what_nobody_said_names_it() {
        let other = Noted::Other("Somebody else answers.".to_owned());
        assert_eq!(told_besides(&[other]), None);
        let command = || {
            let name = "note_01h455vb4pex5vsknk084sn02q";
            let said = Message::user(format!(
                "[note {name}] The app wrote this.\n{NOTE_OPENING}\n$ ls\na.txt\n\
                 [exit code 0]\n[end of note {name}]"
            ));
            let read = note::read(&said).expect("a message of the person's");
            read.notes.into_iter().next().expect("a note")
        };
        let said = told_besides(&[command()]);
        assert_eq!(
            said.as_deref(),
            Some("It also holds what a command you ran printed.")
        );
        let said = told_besides(&[command(), command()]);
        assert_eq!(
            said.as_deref(),
            Some("It also holds what 2 commands you ran printed.")
        );
    }

    #[test]
    fn a_skip_needs_no_words() {
        assert_eq!(not_proposed(&Not::Because(CasesErrorKind::Skipped)), None);
        let off = not_proposed(&Not::Because(CasesErrorKind::SuggestionsOff));
        assert!(off.is_some_and(|said| said.starts_with("No check was proposed: ")));
        let unheard = not_kept(&Not::Unheard(Arc::from("it was interrupted")));
        assert!(unheard.contains("not known whether"), "{unheard}");
    }
}
