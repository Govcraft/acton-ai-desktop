//! How numbers, times and names are written on screen.
//!
//! Pure functions, so every string the window shows can be tested without a
//! window.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use acton_ai::approval::make_safe;
use acton_ai::config::conversation::NotChosen;
use acton_ai::error::ProviderFault;
use acton_ai::llm::StoodIn;
use acton_ai::prelude::{ListedModel, Remedy};
use acton_ai::record::{self, ChangedPart, Setup, SetupChange, SetupNews, SetupPart};
use acton_ai::session::note::{Agents, AnsweredBy, Cost, Dollars, TokenCap, TurnSources};
use acton_ai::skills::LoadedSkill;
use acton_ai::tools::builtins::SetupHint;
use acton_ai::tools::{HowRead, Source};

use crate::account::Effort;
use crate::catalog::{Keeping, Service, Wanted};
use crate::chat::tools::approved_by_person;
use crate::chat::{Consent, LiveView, NotSent, Progress, Receipt, Step, ToolCall, WentWithout};
use crate::engine::StartsFrom;
use crate::library::{Keeps, Listed, NotOpened, Notice, Unsaved};
use crate::models::{
    Blocked, ContextWindow, Line, Missed, Offer, Origin, Place, PlanNote, Running,
};
use crate::moving::Move;
use crate::number::Finite;
use crate::plan_first::Guard;
use crate::records::News;
use crate::servers::{Server, Whereabouts};
use crate::skills::{self, SkillsView};
use crate::trust::{self, Changes, Tools, shown};

/// How many characters of the engine's reason stand in a line of the chat.
const REASON_MAX: usize = 300;

/// How many characters of a chat's first question make its name.
const TITLE_LENGTH: usize = 44;

/// The longest value of a setup that is shown, in characters.
const SETUP_VALUE_MAX: usize = 80;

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

/// Where a provider's tokens stand against the setup's cap on them:
/// `412,300 of 2,000,000 tokens used`. A cap that is reached says so,
/// because the engine refuses the provider's next request. A count that
/// is partly the engine's estimate, because the provider did not report
/// what a request used, is said to be about that much. One that is of
/// everything that uses the ChatGPT sign-in says so, because the provider
/// alone used less.
#[must_use]
pub fn token_cap(cap: TokenCap) -> String {
    let stands = tokens_against(cap);
    let whose = if cap.whole_sign_in {
        " on your ChatGPT sign-in"
    } else {
        ""
    };
    let reached = if cap.reached() { ", cap reached" } else { "" };
    format!("{stands}{whose}{reached}")
}

/// The tokens against the cap on them, without a word on whose they are or
/// whether it is reached, for a line that says what a reached cap means.
#[must_use]
pub fn tokens_against(cap: TokenCap) -> String {
    let about = if cap.estimated { "about " } else { "" };
    format!(
        "{about}{} of {} tokens used",
        count(cap.used),
        count(cap.cap)
    )
}

/// A hundredth of a cent, the least that is shown, in millionths of a
/// dollar.
const FINEST: u64 = 100;

/// An amount of money, from millionths of a dollar: `$12.35`, `$0.42`,
/// `$0.0421`.
///
/// A dollar and more is given to the cent. Less than a dollar is given to
/// a hundredth of a cent, without the zeros that say nothing, because one
/// answer often costs less than a cent. Something that cost less than
/// that is said to have cost less than that, and is not shown as nothing.
///
/// Amounts that stand under each other are for [`dollars_to`].
#[must_use]
pub fn dollars(micros: u64) -> String {
    dollars_to(micros, decimals(micros))
}

/// How many decimals [`dollars`] gives an amount: two, three or four.
///
/// Amounts in one column are all given the most that one of them has, so
/// that their points stand under each other.
#[must_use]
pub fn decimals(micros: u64) -> usize {
    const DOLLAR: u64 = 1_000_000;
    if micros == 0 || micros >= DOLLAR {
        return 2;
    }
    // Rounding can reach the dollar: 99.996 cents is a dollar.
    match rounded(micros, FINEST) {
        0 => 4,
        finest if finest.is_multiple_of(100) => 2,
        finest if finest.is_multiple_of(10) => 3,
        _ => 4,
    }
}

/// An amount of money with that many decimals, of which there are never
/// more than four: `$0.0150` with four of them.
#[must_use]
pub fn dollars_to(micros: u64, decimals: usize) -> String {
    if micros > 0 && rounded(micros, FINEST) == 0 {
        return "under $0.0001".to_owned();
    }
    let decimals = decimals.min(4);
    let (parts, part) = match decimals {
        0..=2 => (100, 10_000),
        3 => (1_000, 1_000),
        _ => (10_000, FINEST),
    };
    let decimals = decimals.max(2);
    let all = rounded(micros, part);
    format!("${}.{:0decimals$}", count(all / parts), all % parts)
}

/// How many of `part` an amount is, to the nearest.
const fn rounded(micros: u64, part: u64) -> u64 {
    micros.saturating_add(part / 2) / part
}

/// Where the dollars stand against the setup's spend cap:
/// `$0.42 of the $5.00 spend cap used`. A cap that is reached says so,
/// because the engine refuses the next request. A count that is partly
/// the engine's estimate is said to be about that much.
///
/// `None` where the setup has no spend cap.
#[must_use]
pub fn spend_cap(spend: Dollars) -> Option<String> {
    let stands = against_the_cap(spend)?;
    Some(if spend.reached() {
        format!("{stands}, cap reached")
    } else {
        stands
    })
}

/// The dollars against the spend cap, without a word on whether it is
/// reached. `None` where the setup has no spend cap.
fn against_the_cap(spend: Dollars) -> Option<String> {
    against(spend, "spend cap")
}

/// The dollars against a cap that is called this.
fn against(spend: Dollars, called: &str) -> Option<String> {
    let about = if spend.estimated { "about " } else { "" };
    spend.cap.map(|cap| {
        format!(
            "{about}{} of the {} {called} used",
            dollars(spend.spent),
            dollars(cap)
        )
    })
}

/// Where one provider stands against the cap on what it may spend, for
/// its line in the list of models: `$0.42 of the $2.00 cap on it used`.
fn provider_cap(spend: Dollars) -> Option<String> {
    let stands = against(spend, "cap on it")?;
    Some(if spend.reached() {
        format!("{stands}, cap reached")
    } else {
        stands
    })
}

/// The same as a sentence, for the cap's line on the settings page.
#[must_use]
pub fn provider_spend_line(spend: Dollars) -> String {
    let stands = against(spend, "cap").unwrap_or_else(|| format!("{} spent", dollars(spend.spent)));
    if spend.reached() {
        format!("{stands}. The cap is reached, so this provider's next message is refused.")
    } else {
        format!("{stands}.")
    }
}

/// What was spent so far, as a sentence for the settings page and the
/// list of models: against the setup's spend cap where it has one, and
/// otherwise what this run's answers cost at the setup's prices.
///
/// A run can have answers from a model with no price, such as one on
/// this machine or on a plan. That is as it should be and is not called
/// missing: the sentence says that such a model adds nothing.
#[must_use]
pub fn spend_line(spend: Dollars) -> String {
    let figure = match against_the_cap(spend) {
        Some(stands) if spend.reached() => {
            format!("{stands}. The cap is reached, so the next message is refused.")
        }
        Some(stands) => format!("{stands}."),
        None => format!(
            "{}{} spent in this run, at the setup's prices.",
            if spend.estimated { "About " } else { "" },
            dollars(spend.spent)
        ),
    };
    if spend.partial {
        format!("{figure} A model with no price in the setup adds nothing to it.")
    } else {
        figure
    }
}

/// What the settings page says of the providers the setup gives no price
/// for: what their answers cost is not known, which is not the same as
/// nothing. `None` when every provider that costs money has a price.
#[must_use]
pub fn no_price_line(unpriced: &[String]) -> Option<String> {
    let (names, their) = match unpriced {
        [] => return None,
        [one] => (format!("`{one}`"), "its"),
        [first @ .., last] => (
            format!(
                "{} and `{last}`",
                first
                    .iter()
                    .map(|name| format!("`{name}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "their",
        ),
    };
    Some(format!(
        "The setup gives no price for {names}, so what {their} answers cost is not known. No dollars are shown for them, and they are not counted as costing nothing."
    ))
}

/// What an answer cost, for its receipt: `$0.0421`. An answer from a
/// service the setup gives no price for says so, as does one whose
/// provider did not report its tokens. Neither is shown as costing
/// nothing. `None` where nothing is said about dollars.
#[must_use]
pub fn cost(cost: Cost) -> Option<String> {
    match cost {
        Cost::NoPrice => Some("no price in the setup, so what it cost is not known".to_owned()),
        Cost::NotReported => Some("cost not reported".to_owned()),
        Cost::Micros(micros) => Some(dollars(micros)),
        _ => None,
    }
}

/// What the picker says about how long a cap in tokens counts for, which
/// is as long as whatever keeps the count: the file the setup names for
/// it, or else this run of the app, which hands it from each engine to
/// the next.
#[must_use]
pub fn cap_scope(ledger: Option<&Path>, home: Option<&Path>) -> String {
    match ledger {
        Some(ledger) => format!(
            "The tokens are counted in {}, across chats and restarts. The count does not \
             start again by itself.",
            folder(ledger, home)
        ),
        None => "The tokens are counted for as long as the app runs, across chats and \
                 models. Closing the app starts the count again."
            .to_owned(),
    }
}

/// What the answer of a receipt cost, as [`cost`] says it. Where a request
/// did not say what it used, the rest is named as the least there is to pay:
/// `at least $0.02`.
fn cost_of(receipt: &Receipt) -> Option<String> {
    match (receipt.bill.cost, receipt.bill.at_least) {
        (Cost::NotReported, Some(least)) => Some(format!("at least {}", dollars(least))),
        (known, _) => cost(known),
    }
}

/// The measured part of a receipt: `38s · 14,210 in, 1,932 out`.
///
/// The count going in is the whole prompt. When a prompt cache served part
/// of it, that part is named beside it: `23,480 in (21,172 from cache)`.
/// Where the setup caps the provider's tokens, where the count stood when
/// the turn had ended follows: `412,300 of 2,000,000 tokens used`.
///
/// Where the setup gives the provider a price, what the answer cost comes
/// after its tokens: `$0.0421`. That is the answer's own. A total is put
/// on a receipt only against the setup's spend cap, and says that it is
/// one: `$0.42 of the $5.00 spend cap used`.
///
/// What agents used for the turn is in the figures, and their part is named
/// after them.
#[must_use]
pub fn receipt(receipt: &Receipt) -> String {
    format!("{} · {}", took(receipt.elapsed), used(receipt))
}

/// The tokens of a receipt: `14,210 in, 1,932 out`. Where the turn used more
/// than that and nobody says how much, they are named as the least it was,
/// and no tokens at all as not known.
fn tokens(receipt: &Receipt) -> String {
    let least = match (
        receipt.incomplete,
        receipt.input_tokens,
        receipt.output_tokens,
    ) {
        (true, 0, 0) => return "tokens not known".to_owned(),
        (true, ..) => "at least ",
        (false, ..) => "",
    };
    let cached = match receipt.cached_tokens {
        0 => String::new(),
        cached => format!(" ({} from cache)", count(cached)),
    };
    format!(
        "{least}{} in{cached}, {} out",
        count(receipt.input_tokens),
        count(receipt.output_tokens),
    )
}

/// The same without the time: `14,210 in, 1,932 out · $0.0421`.
#[must_use]
pub fn used(receipt: &Receipt) -> String {
    let capped = receipt
        .cap
        .map_or_else(String::new, |cap| format!(" · {}", token_cap(cap)));
    format!(
        "{}{}{}{capped}{}",
        tokens(receipt),
        cost_of(receipt).map_or_else(String::new, |cost| format!(" · {cost}")),
        agents(receipt.agents, receipt.bill.cost)
            .map_or_else(String::new, |agents| format!(" · {agents}")),
        receipt
            .bill
            .spend
            .and_then(spend_cap)
            .map_or_else(String::new, |spend| format!(" · {spend}")),
    )
}

/// What agents had to do with the figures of a receipt that says the turn
/// cost `whole`: `of that, agents 9,000 in, 400 out, $0.009`. Their dollars
/// are named only as a part of dollars. Nothing for a turn no agent worked
/// for, or where nobody noted it.
fn agents(agents: Agents, whole: Cost) -> Option<String> {
    match agents {
        Agents::Counted(share) => {
            let dollars = match (whole, share.cost) {
                (Cost::Micros(_), Cost::Micros(part)) => format!(", {}", dollars(part)),
                _ => String::new(),
            };
            Some(format!(
                "of that, agents {} in, {} out{dollars}",
                count(share.input_tokens),
                count(share.output_tokens),
            ))
        }
        Agents::LeftOut => Some("without what its agents used".to_owned()),
        _ => None,
    }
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

/// The longest title of a page that is shown, in characters.
const PAGE_TITLE_MAX: usize = 60;

/// What a page is called in the list under an answer: its title, when a
/// search gave one.
#[must_use]
pub fn page_title(page: &Source) -> Option<String> {
    page.title
        .as_deref()
        .map(|title| shown::one_line(title, PAGE_TITLE_MAX))
        .filter(|title| !title.is_empty())
}

/// The address a page's button opens in the browser.
///
/// The address is the search's or the model's word, so only one that is
/// for the web and shows exactly as it is gets a button. A page that could
/// not be opened has nothing to go and read.
#[must_use]
pub fn page_link(page: &Source) -> Option<&str> {
    let url = page.url.as_str();
    let web = url.starts_with("https://") || url.starts_with("http://");
    let read = matches!(page.how, HowRead::Read | HowRead::ReadInPart);
    (web && read && make_safe(url) == url).then_some(url)
}

/// What the list of pages under an answer adds about the ones it does not
/// name. `None` when it names them all.
#[must_use]
pub fn more_pages(sources: &TurnSources) -> Option<String> {
    let excerpts = match (sources.excerpts, sources.pages.is_empty()) {
        (0, _) => None,
        (1, true) => Some("No page was opened. 1 search result was seen as an excerpt.".to_owned()),
        (many, true) => Some(format!(
            "No page was opened. {many} search results were seen as excerpts."
        )),
        (1, false) => Some("1 more search result was seen only as an excerpt.".to_owned()),
        (many, false) => Some(format!(
            "{many} more search results were seen only as excerpts."
        )),
    };
    let unnamed = match sources.unnamed {
        0 => None,
        1 => Some("1 more page was not kept by name.".to_owned()),
        many => Some(format!("{many} more pages were not kept by name.")),
    };
    let said: Vec<String> = excerpts.into_iter().chain(unnamed).collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// What the person can do about a web search that failed for want of
/// setup: what happened, and what fixes it.
#[must_use]
pub fn search_help(tool: &ToolCall) -> Option<[String; 2]> {
    let SetupHint { what, fix } = tool.setup_hint()?;
    // The engine speaks of starting the chat again. In this app a new chat
    // is not enough: the environment and the setup are read at the start.
    Some([
        what,
        format!("{fix} After a change to a variable or to the setup file, start the app again."),
    ])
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
            trust::holds(*confinement)
        ),
    }
}

/// Who a call to a server's tool is given to, for the question about it.
///
/// The folder and the sandbox hold the built-in tools and no server, so
/// this says so where the question about a built-in tool names them.
#[must_use]
pub fn given_to(server: &Server) -> String {
    let name = shown::name(&server.name);
    match &server.whereabouts {
        Whereabouts::Program(_) => format!(
            "Runs in {name}, an MCP server from your setup. It is a program of its own: the \
             folder and the sandbox do not hold it."
        ),
        Whereabouts::Host(host) => format!(
            "Sent to {name} at {}, an MCP server from your setup. The folder and the sandbox \
             do not hold what it does.",
            shown::name(host)
        ),
    }
}

/// Where a server is, for the settings page.
#[must_use]
pub fn server_place(server: &Server) -> String {
    match &server.whereabouts {
        Whereabouts::Program(command) => {
            format!("A program on this computer: {}", shown::name(command))
        }
        Whereabouts::Host(host) => format!("Reached at {}", shown::name(host)),
    }
}

/// The tools a server offers, for the settings page.
#[must_use]
pub fn server_tools(server: &Server) -> String {
    let names: Vec<String> = server.own_names().map(shown::name).collect();
    match names.as_slice() {
        [] => "It offers no tools.".to_owned(),
        [one] => format!("1 tool: {one}"),
        many => format!("{} tools: {}", many.len(), many.join(", ")),
    }
}

/// What stands under the servers on the settings page.
#[must_use]
pub fn servers_note(tools: &Tools) -> &'static str {
    match tools {
        Tools::Off(_) => {
            "The model has no tools in this chat, so no MCP server of the setup file is started."
        }
        Tools::On {
            servers, missing, ..
        } if servers.is_empty() && !missing.servers.is_empty() => {
            "None is running. The app tries again with the next chat you open while nothing is \
             at work and no results wait."
        }
        Tools::On { servers, .. } if servers.is_empty() => {
            "The setup file names none. A [mcp_servers.NAME] section adds one, and the app \
             starts it with the next chat you open while nothing is at work and no results wait."
        }
        Tools::On {
            changes: Changes::Ask,
            ..
        } => {
            "They were started with this chat. You are asked before a call, because the \
             sandbox does not hold a server."
        }
        Tools::On {
            changes: Changes::Refuse,
            ..
        } => {
            "They were started with this chat. Every call to one is refused, because it could \
             change something."
        }
        Tools::On {
            changes: Changes::AsListed,
            ..
        } => {
            "They were started with this chat. The tools the setup file lists run without a \
             question, and every other call is refused. The sandbox does not hold a server."
        }
    }
}

/// The most of a skill's own description that is shown.
const SKILL_MAX: usize = 300;

/// What a skill is for, in the words of its file, on one line.
#[must_use]
pub fn skill_purpose(skill: &LoadedSkill) -> String {
    shown::one_line(skill.description(), SKILL_MAX)
}

/// What stands under the skills on the settings page.
#[must_use]
pub fn skills_note(tools: &Tools, skills: &SkillsView) -> &'static str {
    let read = skills.read.as_deref();
    let none = read.is_none_or(|read| read.all(skills::is_command).is_empty());
    match tools {
        Tools::Off(_) => "The model has no tools in this chat, so there are no skills either.",
        Tools::On { missing, .. } if none && !missing.skills.is_empty() => {
            "No skill was read. The app looks again with the next chat you open while nothing is \
             at work and no results wait."
        }
        Tools::On { .. } if none && skills.by_custom => {
            "There is none. The app looks in ~/.agents/skills for your own, in .agents/skills of \
             this chat's project, and where the setup file says. A skill is a folder with a \
             SKILL.md that starts with a name and a description."
        }
        Tools::On { .. } if read.is_none() => {
            "The setup file names no place for skills. A [skills] section with paths = [...] \
             adds one, and the app reads it with the next chat you open while nothing is at work \
             and no results wait."
        }
        Tools::On { .. } if none => {
            "No skill was found where the setup file says to look. A skill is a file ending in \
             .md that starts with a name and a description."
        }
        Tools::On { changes, .. } => match changes {
            Changes::Ask => {
                "Type / in the message box to start one yourself. The model reads one without a \
                 question. What it then does is asked about like anything else."
            }
            Changes::Refuse => {
                "Type / in the message box to start one yourself. The model can read one too, and \
                 calls that change something are still refused."
            }
            Changes::AsListed => {
                "Type / in the message box to start one yourself. The model can read one only if \
                 the setup file's list of tools has list_skills and activate_skill."
            }
        },
    }
}

/// When a skill that is added or changed counts, on the settings page.
/// `None` where the chat has no place for any.
#[must_use]
pub fn when_skills_are_read(tools: &Tools, skills: &SkillsView) -> Option<&'static str> {
    if matches!(tools, Tools::Off(_)) || skills.read.is_none() {
        return None;
    }
    Some(if skills.by_custom {
        "What you add, change or remove in one of the two .agents/skills folders counts from the \
         next / you type, in this chat too, and the model is told with your next message. The \
         skills the setup file names were read when this chat was opened."
    } else {
        "They were read when this chat was opened."
    })
}

/// The most of a reason that is shown.
const WHY_MAX: usize = 300;

/// Why something the setup names is not there, for the settings page.
#[must_use]
pub fn why_missing(why: &str) -> String {
    format!("Not in this chat. {}", shown::one_line(why, WHY_MAX))
}

/// What the window says under the header of a chat that goes without
/// something the setup names. The settings page has the reasons.
#[must_use]
pub fn missing_line(tools: &Tools) -> Option<String> {
    let missing = tools.missing()?;
    let servers: Vec<String> = missing
        .servers
        .iter()
        .map(|server| shown::name(&server.name))
        .collect();
    let servers = match servers.as_slice() {
        [] => None,
        [one] => Some(format!(
            "The MCP server {one} did not start, so the model has none of its tools."
        )),
        many => Some(format!(
            "These MCP servers did not start, so the model has none of their tools: {}.",
            many.join(", ")
        )),
    };
    let skills = match missing.skills.len() {
        0 => None,
        1 => Some("A place the setup names for skills could not be read.".to_owned()),
        many => Some(format!(
            "{many} places the setup names for skills could not be read."
        )),
    };
    let said: Vec<String> = servers.into_iter().chain(skills).collect();
    Some(format!(
        "{} Settings says why. The app tries again with the next chat you open while nothing is \
         at work and no results wait.",
        said.join(" ")
    ))
}

/// What the window says about a sign-in inside the tools' folder, a line
/// each: the engine's own words from its start, as given. Where the
/// engine had nothing to say and every command is asked about all the
/// same, the app says why.
#[must_use]
pub fn safeguard_lines(tools: &Tools) -> Vec<String> {
    let said: Vec<String> = tools
        .notices()
        .iter()
        .map(|notice| notice.to_string())
        .collect();
    if said.is_empty() && tools.shell_each_time() {
        vec![EACH_TIME.to_owned()]
    } else {
        said
    }
}

/// Why every command is asked about, when the engine did not say.
const EACH_TIME: &str = "ChatGPT sign-ins are kept inside this folder and the sandbox does not \
                         keep commands out of them here, so every shell command will be asked \
                         about.";

/// What the window says of a question that went to the model without
/// something the chat has.
#[must_use]
pub fn went_without(without: &WentWithout) -> String {
    let (missing, why) = match without {
        WentWithout::Instructions(why) => (
            "Your question went out without the project's rules: AGENTS.md could not be read",
            why,
        ),
        WentWithout::KeptFiles(why) => (
            "Files changed in this turn cannot be put back: no copies of them are kept",
            why,
        ),
        WentWithout::Skills(why) => (
            "Your question went out without a look at the skill folders: the model has the skills \
             it knew of",
            why,
        ),
    };
    match shown::one_line(why, REASON_MAX) {
        why if why.is_empty() => format!("{missing}."),
        why => format!("{missing} ({why})."),
    }
}

/// What a turn that was stopped still waits for: the first call that has
/// not ended, by the name of its tool.
#[must_use]
pub fn stopping(live: &LiveView) -> String {
    still_running(live).map_or_else(
        || "Waiting for the engine to confirm.".to_owned(),
        |name| format!("Waiting for {name} to end. What you send next goes after it."),
    )
}

/// Why nothing moves in a turn, or in its agents, where that is because of a
/// cap. Whose the other requests are is not known: they can be of this chat's
/// own agents.
#[must_use]
pub fn waits_near_a_cap(live: &LiveView) -> Option<String> {
    let waits = match (live.step, live.agents_waiting) {
        (Step::WaitingForRoom, _) => "Waits for other requests".to_owned(),
        (Step::Stopping, _) | (_, 0) => return None,
        (_, count) => agents_waiting(count),
    };
    Some(format!(
        "{waits} to finish. Together they could cross the cap."
    ))
}

/// How many agents wait until other requests have ended.
#[must_use]
pub fn agents_waiting(count: usize) -> String {
    match count {
        1 => "1 agent waits for other requests".to_owned(),
        count => format!("{count} agents wait for other requests"),
    }
}

/// The tool of the first call that runs, by its name.
#[must_use]
pub fn still_running(live: &LiveView) -> Option<String> {
    let running = |tool: &&ToolCall| {
        tool.progress == Progress::Running && !matches!(tool.consent, Consent::Asking { .. })
    };
    let tool = live.tools.iter().find(running)?;
    Some(shown::name(&tool.name))
}

/// Who asks to run a call, where it is not the model of the chat. `alone`
/// says that no answer in the chat waits for it.
#[must_use]
pub fn asked_by(agent: &str, alone: bool) -> String {
    let agent = shown::name(agent);
    if alone {
        format!("The agent {agent} asks. No answer in the chat waits for this.")
    } else {
        format!("The agent {agent} asks. It works on a part of this answer.")
    }
}

/// Why the person is asked about every call of a tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EachTime {
    /// A command could reach the sign-ins.
    SignIns,
    /// They wanted a plan first and have not agreed to one.
    PlanFirst,
    /// They wanted to be asked before each change.
    EachChange,
    /// One of these held when the question came up, and neither does now.
    WhenItCameUp,
}

impl EachTime {
    /// The reason in a chat that is held to `guard`. With `asks_anyway` the
    /// call is asked about every time under no guard too.
    #[must_use]
    pub const fn under(guard: Guard, asks_anyway: bool) -> Self {
        match guard {
            Guard::PlanFirst => Self::PlanFirst,
            Guard::EachChange => Self::EachChange,
            _ if asks_anyway => Self::SignIns,
            _ => Self::WhenItCameUp,
        }
    }
}

/// What stands under the answers to a question about a call.
///
/// `readable` says whether all of the call can be shown, `each_time` why
/// the person is asked about every call of the tool where they are, and
/// `alone` that no turn waits for the answer. A chat `of_a_task` is closed
/// with its task, and Esc leads away from it.
#[must_use]
pub fn answers_note(
    readable: bool,
    each_time: Option<EachTime>,
    alone: bool,
    of_a_task: bool,
) -> String {
    if !readable {
        return "It cannot be allowed here, because you cannot read all of it. Deny it, and ask \
                the model for something shorter."
            .to_owned();
    }
    let waits = match (alone, of_a_task) {
        (true, _) => "It does not run until you answer. The chat goes on meanwhile.",
        (false, true) => "The agent waits until you answer.",
        (false, false) => "Nothing runs until you answer. Esc stops the turn.",
    };
    let lasts = match each_time {
        None if of_a_task => "\"Always\" lasts until this task's chat is closed.",
        None => "\"Always\" lasts until the app closes.",
        Some(EachTime::SignIns) => {
            "Every command is asked about here, because ChatGPT sign-ins are kept inside this \
             folder."
        }
        Some(EachTime::PlanFirst) => {
            "You have not agreed to a plan yet. Until you do, you are asked about each of these."
        }
        Some(EachTime::EachChange) => "You wanted to be asked before each change.",
        Some(EachTime::WhenItCameUp) => {
            "You were asked about each of these when it came up, so this one still waits for you."
        }
    };
    format!("{waits} {lasts}")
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

/// So many pictures, in words.
#[must_use]
pub fn pictures(number: usize) -> String {
    match number {
        1 => "1 picture".to_owned(),
        more => format!("{more} pictures"),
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

/// The name of a saved chat in the list: the title it was given, or the
/// start of its first question.
#[must_use]
pub fn chat_name(chat: &Listed) -> String {
    match (chat.title.as_deref(), chat.opening.as_deref()) {
        (Some(title), _) if !title.trim().is_empty() => chat_title(Some(title.trim())),
        (_, Some(opening)) if !opening.trim().is_empty() => chat_title(Some(opening.trim())),
        _ => "Untitled chat".to_owned(),
    }
}

/// The name of a saved chat over the chat itself, where there is more room
/// than in the list: all of the title it was given, on one line.
#[must_use]
pub fn chat_heading(chat: &Listed) -> String {
    let title = chat.title.as_deref().map(str::trim).unwrap_or_default();
    title
        .lines()
        .next()
        .map_or_else(|| chat_name(chat), ToOwned::to_owned)
}

/// The seconds since 1970 of a time as the store writes it: `2026-12-25
/// 10:05:00`, in UTC. `None` for anything else.
#[must_use]
pub fn stamp_seconds(stamp: &str) -> Option<u64> {
    let (date, time) = stamp.trim().split_once([' ', 'T'])?;
    let mut date = date.splitn(3, '-').map(str::parse::<u64>);
    let (year, month, day) = (date.next()?.ok()?, date.next()?.ok()?, date.next()?.ok()?);
    // Seconds can carry a fraction or a zone letter. Neither matters here.
    let time = time.trim_end_matches('Z');
    let mut time = time.splitn(3, ':').map(|part| {
        part.split('.')
            .next()
            .and_then(|whole| whole.parse::<u64>().ok())
    });
    let (hour, minute, second) = (time.next()??, time.next()??, time.next().flatten()?);
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Days since 1970, counting years from March so the leap day is last.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let of_era = year % 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = (era * 146_097 + day_of_era).checked_sub(719_468)?;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// The time on the person's clock, in seconds since 1970.
#[must_use]
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// How long ago a saved chat was used, from the time the store wrote:
/// `just now`, `12 min ago`, `3 h ago`, `yesterday`, `5 days ago`,
/// `4 months ago`. Empty for a time that cannot be read.
#[must_use]
pub fn ago(stamp: &str, now_seconds: u64) -> String {
    stamp_seconds(stamp).map_or_else(String::new, |then| since(then, now_seconds))
}

/// How long ago `then` was, both in seconds since 1970, in the words of
/// [`ago`].
#[must_use]
pub fn since(then: u64, now_seconds: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    // A clock that was set back makes a time look like it is from later.
    let passed = now_seconds.saturating_sub(then);
    match passed {
        0..MINUTE => "just now".to_owned(),
        MINUTE..HOUR => format!("{} min ago", passed / MINUTE),
        HOUR..DAY => format!("{} h ago", passed / HOUR),
        _ => match passed / DAY {
            1 => "yesterday".to_owned(),
            days @ 2..60 => format!("{days} days ago"),
            days @ 60..730 => format!("{} months ago", days / 30),
            days => format!("{} years ago", days / 365),
        },
    }
}

/// What there is to say about the records of the turns.
#[must_use]
pub fn records_news(news: &News) -> String {
    match news {
        News::NotKept(why) => format!("The record of a turn was not kept: {why}"),
        News::Removed {
            records,
            bytes,
            limit_mb,
        } => {
            let which = match records {
                1 => "1 older record of a turn was".to_owned(),
                records => format!("{records} older records of turns were"),
            };
            format!(
                "{which} removed, {}, to keep them all under {limit_mb} MB. The setting is \
                 cli.record_chat_max_mb.",
                megabytes(*bytes)
            )
        }
    }
}

/// A model by its name and the provider it answers through:
/// `model-a through local`. Two providers can have a model of one name.
#[must_use]
pub fn through(model: &str, provider: &str) -> String {
    format!(
        "{} through {}",
        shown::one_line(model, SETUP_VALUE_MAX),
        shown::one_line(provider, SETUP_VALUE_MAX)
    )
}

/// The agent the chat ran as, the model that gave an answer, and the one that was `asked` where that is
/// another. `None` where neither is known.
#[must_use]
pub fn who_answered(
    agent: Option<&str>,
    asked: &str,
    stand_in: Option<&AnsweredBy>,
) -> Option<String> {
    let model = match stand_in {
        None => (!asked.is_empty()).then(|| asked.to_owned()),
        // The name alone would not say that it was another one.
        Some(by) if asked.is_empty() || by.model == asked => Some(through(&by.model, &by.provider)),
        Some(by) => Some(format!(
            "{} instead of {asked}",
            shown::one_line(&by.model, SETUP_VALUE_MAX)
        )),
    };
    let agent = agent.map(|agent| shown::one_line(agent, SETUP_VALUE_MAX));
    match (agent, model) {
        (Some(agent), Some(model)) => Some(format!("{agent} on {model}")),
        (agent, model) => agent.or(model),
    }
}

/// Who answers for now in the place of what the person chose, in the row
/// under the message box. It says where that is too, unless that is the
/// `place` which stands there already: the next question may still be tried
/// at the chosen one first.
#[must_use]
pub fn answers_for_now(by: &AnsweredBy, place: Option<&str>) -> String {
    let place = crate::models::place_of(&by.place)
        .map(|of_stand_in| whereabouts(&of_stand_in))
        .filter(|of_stand_in| Some(of_stand_in.as_str()) != place)
        .map_or_else(String::new, |place| format!(" · {place}"));
    let who = through(&by.model, &by.provider);
    format!("{who} answers for now{place}")
}

/// That a provider did not serve a turn, why, and who answered instead.
#[must_use]
pub fn stood_in(news: &StoodIn) -> String {
    instead_of(
        &news.instead_of,
        &news.reason,
        news.fault.as_ref(),
        news.remedy.as_ref(),
        &news.by,
    )
}

fn instead_of(
    first: &str,
    reason: &str,
    fault: Option<&ProviderFault>,
    remedy: Option<&Remedy>,
    by: &record::AnsweredBy,
) -> String {
    let first = shown::one_line(first, SETUP_VALUE_MAX);
    let why = match (fault, remedy) {
        (_, Some(Remedy::AddKey { .. })) => format!("{first} did not accept the API key"),
        // For how long changes with every request.
        (Some(ProviderFault::LeftAlone(_)), _) => {
            format!("{first} failed several times in a row and is left alone for a while")
        }
        _ => match shown::one_line(reason, REASON_MAX) {
            reason if reason.is_empty() => format!("{first} did not answer"),
            reason => format!("{first} did not answer: {reason}"),
        },
    };
    let who = through(&by.model, &by.provider);
    format!("{why}. {who} answered instead.")
}

/// What there is to say of how a turn was asked, a sentence or two a line.
///
/// The codes are the ones the `acton-ai` command shows for the same setups.
#[must_use]
pub fn made_with(made_with: &SetupNews) -> Vec<String> {
    let changed = made_with.change.as_ref().map(setup_change);
    let took_over = made_with.took_over.iter().map(took_over);
    changed.into_iter().chain(took_over).collect()
}

fn setup_change(change: &SetupChange) -> String {
    let parts: Vec<String> = change.parts.iter().map(changed_part).collect();
    format!(
        "The setup changed since the last turn: {}. It was …{} and is …{} now.",
        parts.join(", "),
        change.from.id().short(),
        change.to.id().short(),
    )
}

/// One part of a setup, with what it was and what it is where a person can
/// read that.
fn changed_part(changed: &ChangedPart) -> String {
    let part = match changed.part {
        SetupPart::Version => "the version of the engine".to_owned(),
        SetupPart::Agent => "the agent".to_owned(),
        SetupPart::Provider => "the provider".to_owned(),
        SetupPart::Model => "the model".to_owned(),
        SetupPart::SystemPrompt => "the instructions".to_owned(),
        SetupPart::Tools => "the tools".to_owned(),
        SetupPart::Sampling => "the sampling settings".to_owned(),
        SetupPart::Limits => "the limits".to_owned(),
        SetupPart::Safety => "the safety settings".to_owned(),
        // One this version of the app has no words for.
        other => other.to_string(),
    };
    // A chat that runs as nobody has no such part.
    let nobody = || (changed.part == SetupPart::Agent).then_some("nobody");
    let of = |value: &Option<String>| value.clone().or_else(|| nobody().map(str::to_owned));
    match (of(&changed.from), of(&changed.to)) {
        (Some(from), Some(to)) if !from.is_empty() && !to.is_empty() => {
            let line = |value: &str| shown::one_line(value, SETUP_VALUE_MAX);
            format!("{part} (from {} to {})", line(&from), line(&to))
        }
        _ => part,
    }
}

fn took_over(setup: &Setup) -> String {
    format!(
        "{} answered part of this turn. Its setup is …{}.",
        shown::one_line(setup.provider(), SETUP_VALUE_MAX),
        setup.id().short(),
    )
}

/// A size in MB, to a tenth where it is less than one.
pub fn megabytes(bytes: u64) -> String {
    const MB: u64 = 1024 * 1024;
    if bytes >= MB {
        return format!("{} MB", bytes.saturating_add(MB / 2) / MB);
    }
    // Never "0.0 MB" for something that was there.
    let tenths = (bytes.saturating_mul(10)).div_ceil(MB).min(9);
    format!("0.{tenths} MB")
}

/// What the sidebar says over the list of what is left of deleted chats.
/// It has the number, because a long list has to be scrolled.
#[must_use]
pub fn remains(left: usize) -> String {
    if left == 1 {
        return "1 thing that was kept of a deleted chat could not be removed. It holds what was \
                said or what was in your files. Nothing in the app leads to it any more, so \
                delete it yourself."
            .to_owned();
    }
    format!(
        "{left} things that were kept of deleted chats could not be removed. They hold what was \
         said or what was in your files. Nothing in the app leads to them any more, so delete \
         them yourself."
    )
}

/// What the saved chats could not do, as the sidebar says it.
#[must_use]
pub fn library_notice(notice: &Notice) -> String {
    match notice {
        Notice::Closed(why) => format!("Chats are not being saved: {why}"),
        Notice::NotSaved(why) => {
            format!("The last turn was not saved. It is on screen and not in the saved chat: {why}")
        }
        Notice::WentOnElsewhere => {
            "This chat was gone on with in another window. What is on screen here goes on as a \
             chat of its own, and the other one stays as that window has it."
                .to_owned()
        }
        Notice::NotListed(why) => format!("The saved chats could not be listed: {why}"),
        Notice::NotDeleted(why) => format!("The chat was not deleted: {why}"),
        Notice::StillOpen => {
            "The chat was not deleted, because it is still open. Stop what runs in it, or close the other window that has it.".to_owned()
        }
        Notice::NotRenamed(why) => format!("The chat was not renamed: {why}"),
        Notice::CopiedFirst(copy) => format!(
            "An older version of the app wrote your chats. Before this version changed how \
             they are kept, it copied them to {copy}"
        ),
        Notice::Interrupted(1) => {
            "The saved chats had to be started again. One change may not have been saved."
                .to_owned()
        }
        Notice::Interrupted(changes) => format!(
            "The saved chats had to be started again. {changes} changes may not have been saved."
        ),
    }
}

/// The title a chat is given from what the person typed: trimmed, and
/// `None` for nothing, which takes the title away and leaves the chat
/// named by how it begins.
#[must_use]
pub fn typed_title(typed: &str) -> Option<&str> {
    let title = typed.trim();
    (!title.is_empty()).then_some(title)
}

/// The line under a saved chat's name: when it was last used, and the
/// folder its tools worked in, by the folder's own name.
#[must_use]
pub fn chat_meta(chat: &Listed, now_seconds: u64) -> String {
    let when = ago(&chat.last_active, now_seconds);
    match (when.is_empty(), own_name(chat)) {
        (_, None) => when,
        (true, Some(folder)) => folder.into_owned(),
        (false, Some(folder)) => format!("{when} · {folder}"),
    }
}

/// The folder a chat's tools worked in, by the folder's own name.
fn own_name(chat: &Listed) -> Option<Cow<'_, str>> {
    let folder = chat.folder.as_deref().map(Path::new)?;
    folder.file_name().map(|name| name.to_string_lossy())
}

/// What stands beside how a saved chat stands: its folder. When it was last
/// used is left out, as it is at work now or was just then, and both don't
/// fit in the line.
#[must_use]
pub fn beside_standing(chat: &Listed) -> String {
    own_name(chat).map_or_else(String::new, |folder| format!("· {folder}"))
}

/// The name of a chat in the list. An earlier version of another chat is
/// named by the message that one went back to, unless it has a title.
#[must_use]
pub fn entry_name(chat: &Listed) -> String {
    let titled = chat
        .title
        .as_deref()
        .is_some_and(|title| !title.trim().is_empty());
    match &chat.set_aside {
        Some(aside) if chat.under.is_some() && !titled => {
            format!("Before \"{}\"", chat_title(Some(aside.before.trim())))
        }
        _ => chat_name(chat),
    }
}

/// The line under a chat's name in the list. For an earlier version it
/// says when the chat went back. A chat that another window has open is in
/// use, so that is what the line says.
#[must_use]
pub fn entry_meta(chat: &Listed, now_seconds: u64) -> String {
    if chat.elsewhere {
        return "open in another window".to_owned();
    }
    match &chat.set_aside {
        Some(aside) if chat.under.is_some() => {
            format!("until {}", ago(&aside.at, now_seconds))
        }
        _ => chat_meta(chat, now_seconds),
    }
}

/// What the button over the earlier versions of a chat says.
#[must_use]
pub fn versions(count: usize, open: bool) -> String {
    match (count, open) {
        (1, false) => "1 earlier version".to_owned(),
        (_, false) => format!("{count} earlier versions"),
        (1, true) => "Hide the earlier version".to_owned(),
        (_, true) => "Hide the earlier versions".to_owned(),
    }
}

/// Which chats stay with some of the messages of a chat that is deleted.
/// `None` when there are none.
#[must_use]
pub fn stays(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(format!(
            "Some of the same messages are in another chat, which stays: {one}"
        )),
        more => Some(format!(
            "Some of the same messages are in {} other chats, which stay.",
            more.len()
        )),
    }
}

/// Why a saved chat was not opened, as the sidebar says it.
#[must_use]
pub fn not_opened(why: &NotOpened) -> String {
    match why {
        NotOpened::Elsewhere => {
            "That chat is open in another window of the app. It can be written from one window \
             at a time."
                .to_owned()
        }
        NotOpened::Gone => "That chat has been deleted.".to_owned(),
        NotOpened::Unread(why) => format!("That chat could not be opened: {why}"),
    }
}

/// What the sidebar says about a run whose chats do not outlive it. `None`
/// when each turn is saved.
#[must_use]
pub const fn keeps_note(keeps: Keeps) -> Option<&'static str> {
    match keeps {
        Keeps::Saved => None,
        Keeps::WhileOpen(Unsaved::Scripted) => {
            Some("Chats with the scripted model last until the app closes.")
        }
        Keeps::WhileOpen(Unsaved::Driven) => {
            Some("A driven build keeps its chats until it closes.")
        }
        Keeps::WhileOpen(Unsaved::NoDataFolder) => Some(
            "Chats last until the app closes: the system names no data folder to keep them in.",
        ),
    }
}

/// A folder as a person writes it, with `~` for their home.
#[must_use]
pub fn folder(path: &Path, home: Option<&Path>) -> String {
    let path = as_written(path);
    let home = home.map(as_written);
    match home.as_ref().and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => {
            let rest = rest.display().to_string();
            // Both are in use on Windows, but not in one path.
            let between = if rest.contains('\\') { '\\' } else { '/' };
            format!("~{between}{rest}")
        }
        None => path.display().to_string(),
    }
}

/// `path` without the `\\?\` that a resolved path begins with on Windows. It
/// is for reading only: nobody writes a path that way, while the app opens
/// and compares it as it was resolved.
#[must_use]
pub fn as_written(path: &Path) -> Cow<'_, Path> {
    let Some(rest) = path.to_str().and_then(|path| path.strip_prefix(r"\\?\")) else {
        return Cow::Borrowed(path);
    };
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return Cow::Owned(PathBuf::from(format!(r"\\{share}")));
    }
    let on_a_drive = matches!(rest.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic());
    Cow::Borrowed(if on_a_drive { Path::new(rest) } else { path })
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
            format!(
                "{} · {}{file}{unread}",
                offer.model,
                offer.reached_through()
            )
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

/// What the status row says after the model that answers the next message:
/// the effort it is asked for, that it lacks that one, or that it is sent
/// none. The effort the setup file sets for the model goes out when none is
/// picked.
///
/// It stands apart from the model's name, because a long name is cut short
/// in a narrow window and the effort is not.
pub fn effort_next(asked: Effort, answering: Option<&Offer>) -> String {
    if answering.is_some_and(|offer| offer.takes_no_effort()) {
        return "no effort setting".to_owned();
    }
    match (asked, answering.and_then(|offer| offer.own_effort)) {
        (Some(asked), _) if answering.is_some_and(|offer| offer.lacks(Some(asked))) => {
            format!("effort: {asked}, which it lacks")
        }
        (Some(asked), _) => format!("effort: {asked}"),
        (None, Some(own)) => format!("effort: {own}, from the setup file"),
        (None, None) => format!("effort: {}", effort(None)),
    }
}

/// What the status row says of the temperature a chat has for itself.
pub fn temperature_next(temperature: Finite, answering: Option<&Offer>) -> String {
    if answering.is_some_and(|offer| offer.refuses(temperature)) {
        return format!("temperature {temperature}, which it refuses");
    }
    format!("temperature {temperature}")
}

/// What the list of models says of the temperature a chat has for itself.
pub fn own_temperature(temperature: Finite, answering: Option<&Offer>) -> String {
    if let Some(offer) = answering.filter(|offer| offer.refuses(temperature)) {
        return format!(
            "This chat has a temperature of {temperature}, and {} is on your ChatGPT plan, which \
             takes none. The next message fails until you go by the settings again or pick \
             another model.",
            offer.name
        );
    }
    format!(
        "This chat has a temperature of {temperature}, whatever the settings say. It goes to \
         whichever model answers here, and is kept with the chat."
    )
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
        (Origin::Setup, Place::Here) => format!("{} · on this machine", offer.reached_through()),
        (Origin::Setup, place) => format!("{} · {}", offer.reached_through(), whereabouts(place)),
    }
}

/// How much a model reads at once: `context of 32,000 tokens`. A size the
/// engine goes by for want of a known one is not said as the model's own.
pub fn window_size(window: ContextWindow) -> String {
    let tokens = count(window.tokens as u64);
    if window.guessed {
        format!("context not known, taken as {tokens} tokens")
    } else {
        format!("context of {tokens} tokens")
    }
}

/// One line of the picker under a model's name, with how much it reads at
/// once and where it stands against the caps that hold it.
pub fn line_note(line: &Line) -> String {
    [
        Some(offer_note(&line.offer)),
        line.window.map(window_size),
        line.cap.map(token_cap),
        line.spent.and_then(provider_cap),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// Why a model of the picker cannot be picked right now.
pub const fn blocked(why: &Blocked) -> &'static str {
    match why {
        Blocked::SignIn => "needs the sign-in",
        Blocked::Capped(_) | Blocked::CapSetHere => "kept out by the spend cap",
        Blocked::Busy => "takes over once nothing runs",
    }
}

/// What the window says when a model that waited for an answer to finish
/// did not take over, so the pick does not just disappear.
pub fn missed(name: &str, why: &Missed) -> String {
    let why = match why {
        Missed::Gone => "it is not in the list any more",
        Missed::Blocked(Blocked::SignIn) => "it needs the sign-in",
        Missed::Blocked(Blocked::Capped(_) | Blocked::CapSetHere) => "the spend cap keeps it out",
        Missed::Blocked(Blocked::Busy) => "a chat in this folder still has something to finish",
    };
    format!("{name} did not take over: {why}.")
}

/// What the window says when the chat did not take a pick: of the model
/// `name`, or of an effort.
pub fn not_taken(name: Option<&str>, why: &NotChosen) -> String {
    let why = not_chosen(why);
    name.map_or_else(
        || format!("What you picked was not taken: {why}."),
        |name| format!("{name} did not take over: {why}."),
    )
}

/// Why the engine did not take a pick, as the end of a sentence.
pub fn not_chosen(why: &NotChosen) -> String {
    match why {
        NotChosen::NotListed => "the setup does not have it".to_owned(),
        NotChosen::NoAnswer => "the setup did not say in time whether it can".to_owned(),
        NotChosen::Closed => "the chat has ended".to_owned(),
        NotChosen::SentElsewhere { to } => format!(
            "it sends all of the chat to {}, and you have not said yes to that",
            whereabouts(&Place::of(to))
        ),
        why => shown::one_line(&why.to_string(), WHY_MAX),
    }
}

/// What the window says when it puts a message back in the box that the chat
/// did not take.
pub fn not_sent(why: &NotSent) -> String {
    let why = match why {
        NotSent::Picture(why) => {
            return format!(
                "Your message was not sent and is back in the box. A picture in it cannot go to a \
                 model: {why}"
            );
        }
        NotSent::Unheard => {
            return "The chat did not say that it has your message, so it is back in the box. See \
                    that it is not in the chat before you send it again."
                .to_owned();
        }
        NotSent::AsksFirst(name) => {
            return format!(
                "Your message was not sent and is back in the box. {} is a skill of this project \
                 that you have not said yes to.",
                shown::name(name)
            );
        }
        NotSent::GoingBack => "the chat is going back to an earlier message",
        NotSent::Closed => "the chat was closed",
        NotSent::Refused => "the chat did not take it",
    };
    format!("Your message was not sent and is back in the box: {why}.")
}

/// Why the message in the box did not go after the person left out the
/// skill it starts.
pub fn skill_is_left_out(name: &str) -> String {
    format!(
        "Your message was not sent. It starts the skill {}, which is left out now.",
        shown::name(name)
    )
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

/// What the picker says when the setup's cap keeps the models of the
/// plan's list out: the file that says so, why, and the ways out.
pub fn capped_note(file: &Path, home: Option<&Path>) -> String {
    format!(
        "{} sets a spend cap. A cap counts dollars and the plan has no prices, so the engine does \
         not start with both. That file is where to cap the ChatGPT sign-in in tokens as well, \
         with `chatgpt_tokens` under `[budget]`, to say that requests without a price are all \
         right, or to remove the cap. The app leaves it as it is.",
        folder(file, home)
    )
}

/// The same, of a cap that was set while the engine runs.
pub const CAP_SET_HERE: &str = "A spend cap was set under Settings. It counts dollars and the \
    plan has no prices, so its models are held only where the ChatGPT sign-in has a cap in \
    tokens as well.";

/// What the picker says of a cap on the ChatGPT sign-in that was set for
/// this run only, where a model of the list needs the engine to start again.
pub const CAP_FOR_NOW: &str = "The cap on your ChatGPT sign-in is set for now. Picking one of \
    these models starts the engine again, and the cap ends with that. Save it under Settings \
    first to keep it.";

/// What the picker says where the setup caps one ChatGPT provider in
/// tokens and nothing holds the other models of the same plan.
pub fn capped_alone(provider: &str) -> String {
    format!(
        "The cap in tokens on {provider} counts that provider alone. Nothing here caps the \
         models above, which use the same plan. One cap on the ChatGPT sign-in, under Settings, \
         holds them all."
    )
}

/// What the picker says under the effort levels.
///
/// The levels are the engine's word for the model. For some models it has
/// none and offers them all, so no level is promised to work: a service can
/// refuse one, and the answer then fails with its reason.
pub fn effort_note(answering: Option<&Offer>, picked: Effort) -> String {
    match (answering, picked) {
        (Some(offer), None) if offer.takes_no_effort() => format!(
            "{} takes no reasoning effort, so there is none to pick.",
            offer.name
        ),
        (Some(offer), Some(_)) if offer.takes_no_effort() => format!(
            "{} takes no reasoning effort, so none is sent. Your pick is kept for a model that \
             takes one.",
            offer.name
        ),
        (Some(offer), Some(level)) if offer.lacks(picked) => format!(
            "{} has no \"{level}\", so your next message would be refused. Pick another level.",
            offer.name
        ),
        _ => "Sent from your next message. If the model refuses a level, the answer fails with \
              the reason, and you can pick another."
            .to_owned(),
    }
}

/// What the window asks before a chat is sent somewhere it has not been
/// sent by the model that answers now.
pub fn leave_question(name: &str, place: &Place, turns: usize) -> String {
    format!(
        "{name} answers from {}. This chat has not been sent there: {} would go with your next \
         message.",
        whereabouts(place),
        its_turns(turns)
    )
}

/// What the window asks before a chat goes on with another model, a
/// sentence or two for each thing that changes.
pub fn move_question(to: &Offer, means: Move, turns: usize) -> Vec<String> {
    let name = &to.name;
    let place = means
        .elsewhere
        .then(|| leave_question(name, &to.place, turns));
    let size = |tokens: usize| count(u64::try_from(tokens).unwrap_or(u64::MAX));
    let less = means.less_room.map(|less| {
        let what = if less.too_long {
            "This chat is longer than that, so its oldest turns are summarized or left out."
        } else {
            "If this chat is longer than that, its oldest turns are summarized or left out."
        };
        format!(
            "{name} reads {} tokens at once, and the model before it {}. {what}",
            size(less.to),
            size(less.from)
        )
    });
    let effort = means
        .refused
        .effort
        .map(|level| format!("effort of \"{level}\""));
    let temperature = means
        .refused
        .temperature
        .map(|own| format!("temperature of {own}"));
    let own: Vec<String> = effort.into_iter().chain(temperature).collect();
    let gives_up = (!own.is_empty()).then(|| {
        format!(
            "{name} does not take this chat's {}. The chat goes by the settings again for that.",
            own.join(" and ")
        )
    });
    place.into_iter().chain(less).chain(gives_up).collect()
}

/// The turns of a chat that go along when it is sent somewhere.
pub fn its_turns(turns: usize) -> String {
    match turns {
        1 => "its one turn".to_owned(),
        turns => format!("all {turns} of its turns"),
    }
}

/// What the window asks before it goes on with a saved chat that the
/// model that answers now would be sent, all of it, somewhere it was not
/// answered from last.
///
/// It is the picker's question in the picker's words. The difference is
/// what the app knows. `last` is where the chat's latest question was
/// answered, as the chat's own record has it. A chat saved before the app
/// kept that has none, and the question says so instead of saying that
/// the chat has not been there.
pub fn open_question(
    model: Option<&str>,
    place: &Place,
    chat: &str,
    last: Option<&Place>,
) -> String {
    let at = whereabouts(place);
    let lead = model.map_or_else(
        || format!("The model that answers now is at {at}"),
        |model| format!("{model} answers from {at}"),
    );
    let known = match last {
        Some(Place::Here) => {
            format!("The chat \u{201c}{chat}\u{201d} was last answered on this machine")
        }
        Some(Place::BuiltIn) => format!(
            "The chat \u{201c}{chat}\u{201d} was last answered by the model built into the app"
        ),
        Some(Place::Away(last)) => {
            format!("The chat \u{201c}{chat}\u{201d} was last answered from {last}")
        }
        None => format!(
            "The app has no record of where the chat \u{201c}{chat}\u{201d} was last answered"
        ),
    };
    format!("{lead}. {known}: all of it would go there with your next message.")
}

/// What stands under a call of a reopened chat whose arguments or result
/// were too long to keep whole. `None` for a call that is all there.
///
/// `arguments` and `output` are how long each was, in bytes, when only
/// its start was kept.
#[must_use]
pub fn shortened_note(arguments: Option<usize>, output: Option<usize>) -> Option<String> {
    let of = |what: &str, bytes: usize| format!("the start of {what} ({} in all)", size(bytes));
    let kept = match (arguments, output) {
        (None, None) => return None,
        (Some(given), None) => of("its arguments", given),
        (None, Some(returned)) => of("what it returned", returned),
        (Some(given), Some(returned)) => format!(
            "{} and {}",
            of("its arguments", given),
            of("what it returned", returned)
        ),
    };
    Some(format!("Only {kept} was saved with the chat."))
}

/// A length in bytes, in the unit that reads best.
fn size(bytes: usize) -> String {
    const KIB: usize = 1024;
    if bytes < KIB {
        format!("{bytes} bytes")
    } else if bytes < KIB * KIB {
        format!("{} KB", bytes.div_ceil(KIB))
    } else {
        format!("{} MB", bytes.div_ceil(KIB * KIB))
    }
}

/// The line about the models a provider has besides the ones in the list:
/// how many there are, or why nobody can say.
pub fn more_models(service: &Service, more: usize, now: u64) -> String {
    let provider = &service.provider;
    let count = match more {
        0 => format!("{provider} lists no other models."),
        1 => format!("{provider} has 1 more model."),
        _ => format!("{provider} has {more} more models."),
    };
    let dated = |at| format!("{count} That is from {}.", since(at, now));
    match (&service.why, service.at) {
        _ if service.asking && service.at.is_none() => format!("Asking {provider} for its models…"),
        (Some(why), None) => why.to_string(),
        (Some(why), Some(at)) => format!("{why} {}", dated(at)),
        (None, Some(_)) => count,
        // Nobody has opened the list yet.
        (None, None) => format!("{provider} was not asked for its models yet."),
    }
}

/// What stands beside the name of a model a service listed: what the
/// service calls it for people, and its size on disk.
pub fn listed_note(model: &ListedModel) -> String {
    let label = model.label.clone().filter(|label| *label != model.name);
    label
        .into_iter()
        .chain(model.bytes.map(on_disk))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What stands beside a typed name that is none of the models in the list
/// under it. `service` is whose model it would be.
pub const fn typed_note(service: &Service) -> &'static str {
    if service.at.is_some() {
        "not on its list"
    } else {
        "as you typed it"
    }
}

/// What is said of a model that joined and that its service does not list,
/// which may be a name that was typed wrong.
pub fn not_on_its_list(wanted: &Wanted, keeping: Option<&Keeping>) -> String {
    let Wanted { provider, model } = wanted;
    let mut said = format!("{provider} does not list a model {model}, so it may refuse it.");
    said.push_str(" If the name is wrong, pick another model");
    // Only then does the app's own file have it, or is about to.
    if matches!(keeping, Some(Keeping::Writing | Keeping::Written)) {
        said.push_str(&format!(" and take {model} out of the app's setup file"));
    }
    said.push('.');
    said
}

/// What is said under a list that shows only the first `drawn` of `found`
/// models, or none at all.
pub fn left_out(found: usize, drawn: usize) -> Option<String> {
    match found.checked_sub(drawn) {
        _ if found == 0 => Some("No model on the list has that in its name.".to_owned()),
        None | Some(0) => None,
        Some(left) => Some(format!("{left} more. Type part of a name to find one.")),
    }
}

/// Whether a model that joined in this run is there at the next start.
/// Nothing is said before the person has used it.
pub fn keeping(keeping: &Keeping) -> Option<String> {
    match keeping {
        Keeping::NotYet | Keeping::Writing => None,
        Keeping::Written => Some("The model that answers is saved in the app's setup file.".into()),
        Keeping::OnlyNow(None) => Some(
            "The app gets the model that answers ready again at each start and in each new \
             chat. Your setup is the command's file, and the app writes only to its own."
                .into(),
        ),
        Keeping::OnlyNow(Some(why)) => Some(format!(
            "The model that answers is in the list for now only. It was not saved: {why}"
        )),
    }
}

/// Why a model the person picked is not there.
pub fn not_joined(model: &str, why: &str) -> String {
    format!("{model} can't be used. {why}")
}

/// Why a chat's own model is not there.
pub const NOT_IN_THE_SETUP: &str = "This chat was on it, and your setup does not have it any more.";

/// What the chat says while the model that was picked last is not there yet
/// in this engine.
pub fn joins_again(model: &str) -> String {
    format!("{model} is getting ready. What you send goes to it.")
}

/// What the chat says when that model is not there and `instead` answers.
pub fn fell_back(model: &str, why: &str, instead: &str) -> String {
    format!("{} {instead} answers instead.", not_joined(model, why))
}

/// What the window asks when a chat's own model is gone and what answers
/// instead does not run on this machine.
///
/// The chat may well have been there before, with the model it had, so
/// nothing is said of that. They are asked because they picked another one.
pub fn gone_question(model: &str, why: &str, instead: &str, place: &Place, turns: usize) -> String {
    format!(
        "{} {instead} answers from {}: {} would go there with your next message.",
        not_joined(model, why),
        whereabouts(place),
        its_turns(turns)
    )
}

/// What the window asks when that model is not there and the one that
/// answers instead would be sent a chat that has not been where it runs.
pub fn fall_back_question(
    model: &str,
    why: &str,
    instead: &str,
    place: &Place,
    turns: usize,
) -> String {
    format!(
        "{} {}",
        not_joined(model, why),
        leave_question(instead, place, turns)
    )
}

/// How large a model is on disk, as model servers say it: in thousands.
pub fn on_disk(bytes: u64) -> String {
    const MB: u64 = 1_000_000;
    const TENTH_OF_GB: u64 = 100 * MB;
    if bytes < 1_000 * MB {
        format!("{} MB", bytes.div_ceil(MB))
    } else {
        let tenths = bytes.saturating_add(TENTH_OF_GB / 2) / TENTH_OF_GB;
        format!("{}.{} GB", tenths / 10, tenths % 10)
    }
}

/// The line on the open chat's card when the chat was started in another
/// folder than the one this window's tools work in. `None` when they are
/// the same, when the chat has no folder on record, and when this window
/// has no tools.
#[must_use]
pub fn folder_note(started: Option<&str>, tools: &Tools, home: Option<&Path>) -> Option<String> {
    let started = Path::new(started?);
    let Tools::On { folder: works, .. } = tools else {
        return None;
    };
    if started == works.as_path() {
        return None;
    }
    let (was, is) = (file_name(started), file_name(works));
    // Two folders of one name are told apart by where they are.
    Some(if was == is {
        format!(
            "Started in {}. Tools work in {}.",
            folder(started, home),
            folder(works, home)
        )
    } else {
        format!("Started in {was}. Tools work in {is}.")
    })
}

/// A file's own name, without its folder.
pub fn file_name(file: &Path) -> String {
    file.file_name().map_or_else(
        || as_written(file).display().to_string(),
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

/// What an empty chat says about the model that will answer, and that the
/// chat is saved, when it is. Where it is not, the sidebar says so and why
/// ([`keeps_note`]).
pub fn start_note(origin: Origin, keeps: Keeps) -> String {
    let answers = match origin {
        Origin::Script => {
            "This window answers from a script, so it needs no server and no key. Every \
             answer still travels through the engine and its actors, a few words at a time."
        }
        Origin::Plan => {
            "Answers come from the model named above, on your ChatGPT plan. What you ask \
             here counts against your plan's limits."
        }
        Origin::Setup => "Answers come from the model named above.",
    };
    match keeps {
        Keeps::Saved => format!("{answers} Each turn is saved on this computer when it ends."),
        Keeps::WhileOpen(_) => answers.to_owned(),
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
    use acton_ai::session::note::{Bill, Sent, Share};
    use std::path::PathBuf;
    use std::sync::Arc;

    use acton_ai::llm::ReasoningEffort;
    use acton_ai::providers::ProviderLocation;
    use acton_ai::skills::SkillInfo;

    use super::*;
    use crate::missing::Missing;
    use crate::models::Standing;
    use crate::moving::{LessRoom, Own};

    #[test]
    fn a_pick_that_was_not_taken_is_named_with_the_reason() {
        assert_eq!(
            not_taken(Some("Stand-in"), &NotChosen::NoAnswer),
            "Stand-in did not take over: the setup did not say in time whether it can."
        );
        let effort = NotChosen::Takes {
            setting: "reasoning_effort",
            takes: "low\nor high".to_owned(),
        };
        assert_eq!(
            not_taken(None, &effort),
            "What you picked was not taken: reasoning_effort takes low or high."
        );
        let elsewhere = NotChosen::SentElsewhere {
            to: ProviderLocation::at("https://api.example.com/v1"),
        };
        assert_eq!(
            not_taken(Some("Stand-in"), &elsewhere),
            "Stand-in did not take over: it sends all of the chat to api.example.com, and you \
             have not said yes to that."
        );
    }

    #[test]
    fn an_earlier_version_is_named_by_the_message_the_chat_went_back_to() {
        let top = crate::library::ChatId::new();
        let aside = |title, under: Option<&crate::library::ChatId>| Listed {
            under: under.cloned(),
            set_aside: Some(crate::library::Aside {
                by: acton_ai::types::ConversationId::new(),
                at: Arc::from("2026-12-25 10:05:00"),
                before: Arc::from("Write the plan"),
            }),
            ..listed(title, Some("Hello"))
        };
        let untitled = aside(None, Some(&top));
        assert_eq!(entry_name(&untitled), "Before \"Write the plan\"");
        assert!(entry_meta(&untitled, 0).starts_with("until "));

        let mut open = untitled.clone();
        open.elsewhere = true;
        assert_eq!(entry_meta(&open, 0), "open in another window");

        assert_eq!(entry_name(&aside(Some("Plans"), Some(&top))), "Plans");
        // By itself in the list it is a chat like the others.
        assert_eq!(entry_name(&aside(None, None)), "Hello");
    }

    #[test]
    fn a_chat_that_shares_messages_is_named_and_more_are_counted() {
        assert_eq!(stays(&[]), None);
        let names = ["Plans".to_owned(), "Hello".to_owned()];
        assert!(stays(&names[..1]).is_some_and(|said| said.contains("Plans")));
        assert!(stays(&names).is_some_and(|said| said.contains("in 2 other chats")));
    }

    fn listed(title: Option<&str>, opening: Option<&str>) -> Listed {
        Listed {
            id: crate::library::ChatId::new(),
            conversation: acton_ai::types::ConversationId::new(),
            title: title.map(Arc::from),
            opening: opening.map(Arc::from),
            latest: None,
            findable: crate::library::Findable::default(),
            folder: None,
            created: Arc::from("2026-12-25 10:00:00"),
            last_active: Arc::from("2026-12-25 10:05:00"),
            messages: 2,
            set_aside: None,
            under: None,
            elsewhere: false,
        }
    }

    #[test]
    fn what_became_of_the_records_is_said_with_its_size() {
        let removed = |records, bytes| {
            records_news(&News::Removed {
                records,
                bytes,
                limit_mb: 1024,
            })
        };
        assert_eq!(
            removed(1, 200_000),
            "1 older record of a turn was removed, 0.2 MB, to keep them all under 1024 MB. The \
             setting is cli.record_chat_max_mb."
        );
        assert!(
            removed(12, 50_000_000).starts_with("12 older records of turns were removed, 48 MB")
        );
        assert!(removed(2, 1).contains("0.1 MB"));
        assert_eq!(
            records_news(&News::NotKept(Arc::from("the disk is full"))),
            "The record of a turn was not kept: the disk is full"
        );
    }

    #[test]
    fn a_turn_that_was_asked_another_way_says_what_changed() {
        let said = |asked_for: &[(&str, &str)]| {
            crate::records::tests::made_with(asked_for)
                .map_or_else(Vec::new, |other| made_with(&other))
        };
        assert!(said(&[("local", "model-a")]).is_empty());
        let other = said(&[("local", "model-b")]);
        let [changed] = &other[..] else {
            panic!("one line: {other:?}");
        };
        assert!(
            changed.starts_with(
                "The setup changed since the last turn: the model (from model-a to model-b). It \
                 was …"
            ),
            "{changed}"
        );
        let agent = |name: &str| {
            let mut record = crate::records::tests::asked(&[("local", "model-a")]);
            if !name.is_empty() {
                record.meta = serde_json::json!({ "agent": { "name": name } });
            }
            Setup::of_record(&record).remove(0)
        };
        for (was, now, says) in [
            ("", "pirate", "the agent (from nobody to pirate)"),
            ("pirate", "german", "the agent (from pirate to german)"),
            ("german", "", "the agent (from german to nobody)"),
        ] {
            let change = agent(now).change_from(&agent(was)).expect("another one");
            assert!(setup_change(&change).contains(says), "{says}");
        }
        let both = said(&[("local", "model-b"), ("backup", "model-c")]);
        assert_eq!(both.len(), 2);
        assert!(both[1].starts_with("backup answered part of this turn. Its setup is …"));
    }

    #[test]
    fn an_answer_names_who_gave_it_and_who_was_asked() {
        let by = |provider: &str, model: &str| AnsweredBy::new(provider, model, Sent::Here);
        assert_eq!(who_answered(None, "", None), None);
        assert_eq!(who_answered(None, "large", None).as_deref(), Some("large"));
        let as_agent = |asked| who_answered(Some("reviewer"), asked, None);
        assert_eq!(as_agent("large").as_deref(), Some("reviewer on large"));
        assert_eq!(as_agent("").as_deref(), Some("reviewer"));
        let said = |asked, by: AnsweredBy| who_answered(None, asked, Some(&by));
        assert_eq!(
            said("large", by("backup", "small")).as_deref(),
            Some("small instead of large")
        );
        // The same model at another provider.
        assert_eq!(
            said("large", by("backup", "large")).as_deref(),
            Some("large through backup")
        );
        assert_eq!(
            answers_for_now(&by("backup", "small"), Some("api.openai.com")),
            "small through backup answers for now · this machine"
        );
        assert_eq!(
            answers_for_now(&by("backup", "small"), Some("this machine")),
            "small through backup answers for now"
        );
        assert_eq!(
            answers_for_now(&AnsweredBy::new("backup", "small", Sent::Unknown), None),
            "small through backup answers for now"
        );
    }

    #[test]
    fn a_provider_that_did_not_answer_is_named_with_why_and_who_did() {
        let by = serde_json::from_value(serde_json::json!({
            "model": "small", "provider": "backup",
        }))
        .expect("a model and its provider");
        let said = |reason, fault: Option<ProviderFault>, remedy: Option<Remedy>| {
            instead_of("first", reason, fault.as_ref(), remedy.as_ref(), &by)
        };
        assert_eq!(
            said("the provider failed on its side (HTTP 500)", None, None),
            "first did not answer: the provider failed on its side (HTTP 500). small through \
             backup answered instead."
        );
        assert_eq!(
            said("", None, None),
            "first did not answer. small through backup answered instead."
        );
        let left_alone = ProviderFault::LeftAlone(Duration::from_secs(29));
        assert_eq!(
            said("circuit open for another 29s", Some(left_alone), None),
            "first failed several times in a row and is left alone for a while. small through \
             backup answered instead."
        );
        let key = Remedy::AddKey {
            provider: "first".to_owned(),
        };
        assert_eq!(
            said("the key was refused", None, Some(key)),
            "first did not accept the API key. small through backup answered instead."
        );
    }

    #[test]
    fn a_model_on_disk_reads_as_its_server_says_it() {
        assert_eq!(on_disk(0), "0 MB");
        assert_eq!(on_disk(274_302_450), "275 MB");
        assert_eq!(on_disk(5_225_388_164), "5.2 GB");
        assert_eq!(on_disk(17_050_000_000), "17.1 GB");
    }

    fn page(url: &str, how: &str) -> Source {
        serde_json::from_value(serde_json::json!({ "url": url, "how": how }))
            .expect("a page as the engine writes it")
    }

    #[test]
    fn only_a_page_of_the_web_that_was_read_can_be_opened() {
        let link = |url, how| page_link(&page(url, how)).map(str::to_owned);
        let url = "https://a.example/notes";

        assert_eq!(link(url, "read").as_deref(), Some(url));
        assert_eq!(link(url, "read_in_part").as_deref(), Some(url));
        assert_eq!(link(url, "failed_to_open"), None);
        assert_eq!(link(url, "no_answer"), None);
        // Nothing but the web, and nothing that shows as something else.
        for other in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://a.example/\u{202e}moc",
        ] {
            assert_eq!(link(other, "read"), None, "{other}");
        }
    }

    #[test]
    fn a_pages_title_is_one_short_line() {
        let mut named = page("https://a.example", "read");
        assert_eq!(page_title(&named), None);
        named.title = Some("Release\nnotes".to_owned());
        assert_eq!(page_title(&named).as_deref(), Some("Release notes"));
        named.title = Some("x".repeat(PAGE_TITLE_MAX * 2));
        let cut = page_title(&named).expect("a title");
        assert!(cut.chars().count() <= PAGE_TITLE_MAX + 1, "{cut}");
    }

    #[test]
    fn what_the_list_of_pages_leaves_out_is_counted() {
        let said = |pages: usize, excerpts, unnamed| {
            let mut sources = TurnSources::default();
            sources.pages = vec![page("https://a.example", "read"); pages];
            sources.excerpts = excerpts;
            sources.unnamed = unnamed;
            more_pages(&sources)
        };

        assert_eq!(said(1, 0, 0), None);
        assert_eq!(
            said(0, 1, 0).as_deref(),
            Some("No page was opened. 1 search result was seen as an excerpt.")
        );
        assert_eq!(
            said(2, 5, 0).as_deref(),
            Some("5 more search results were seen only as excerpts.")
        );
        assert_eq!(
            said(2, 1, 3).as_deref(),
            Some(
                "1 more search result was seen only as an excerpt. \
                 3 more pages were not kept by name."
            )
        );
    }

    #[test]
    fn a_saved_chat_is_named_by_its_title_or_how_it_began() {
        assert_eq!(
            chat_name(&listed(Some("  Tax notes "), Some("what is"))),
            "Tax notes"
        );
        assert_eq!(
            chat_name(&listed(None, Some("What is a monad?\nIn one line."))),
            "What is a monad?"
        );
        // A title that was cleared to nothing is no title.
        assert_eq!(chat_name(&listed(Some(" "), Some("hello"))), "hello");
        assert_eq!(chat_name(&listed(None, None)), "Untitled chat");
        let long = "word ".repeat(30);
        assert!(chat_name(&listed(None, Some(&long))).ends_with('…'));
        // Over the chat a title has room for all of its words.
        assert_eq!(chat_heading(&listed(Some(&long), None)), long.trim());
        assert_eq!(chat_heading(&listed(Some(" "), Some("hello"))), "hello");
    }

    #[test]
    fn the_stores_times_are_read_as_seconds() {
        assert_eq!(stamp_seconds("1970-01-01 00:00:00"), Some(0));
        assert_eq!(stamp_seconds("1970-01-02 00:00:01"), Some(86_401));
        assert_eq!(stamp_seconds("2000-03-01 00:00:00"), Some(951_868_800));
        // A leap day, and the day after a century that is one.
        assert_eq!(stamp_seconds("2024-02-29 12:00:00"), Some(1_709_208_000));
        assert_eq!(stamp_seconds("2026-12-25 10:05:00"), Some(1_798_193_100));
        assert_eq!(
            stamp_seconds("2026-12-25T10:05:00.250Z"),
            Some(1_798_193_100)
        );
        for unreadable in [
            "",
            "yesterday",
            "2026-13-01 00:00:00",
            "2026-12-25",
            "1969-12-31 23:59:59",
        ] {
            assert_eq!(stamp_seconds(unreadable), None, "{unreadable}");
        }
    }

    #[test]
    fn a_saved_chat_says_how_long_ago_it_was_used() {
        let then = "2026-12-25 10:05:00";
        let at = |later: u64| ago(then, 1_798_193_100 + later);
        assert_eq!(at(0), "just now");
        assert_eq!(at(59), "just now");
        assert_eq!(at(60), "1 min ago");
        assert_eq!(at(59 * 60), "59 min ago");
        assert_eq!(at(3 * 3_600 + 5), "3 h ago");
        assert_eq!(at(86_400), "yesterday");
        assert_eq!(at(5 * 86_400), "5 days ago");
        assert_eq!(at(90 * 86_400), "3 months ago");
        assert_eq!(at(800 * 86_400), "2 years ago");
        // A clock set back since, and a time that cannot be read.
        assert_eq!(ago(then, 0), "just now");
        assert_eq!(ago("some day", 1_798_193_100), "");
    }

    #[test]
    fn what_the_saved_chats_could_not_do_is_said_in_words() {
        assert_eq!(
            library_notice(&Notice::StillOpen),
            "The chat was not deleted, because it is still open. Stop what runs in it, or close the other window that has it."
        );
        assert_eq!(
            library_notice(&Notice::Closed(Arc::from(
                "the file is newer than this app"
            ))),
            "Chats are not being saved: the file is newer than this app"
        );
        assert!(not_opened(&NotOpened::Elsewhere).contains("another window"));
        assert_eq!(not_opened(&NotOpened::Gone), "That chat has been deleted.");
        assert_eq!(keeps_note(Keeps::Saved), None);
        assert!(keeps_note(Keeps::WhileOpen(Unsaved::Scripted)).is_some());
    }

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
            incomplete: false,
            turn: Arc::from("turn_01h455vb4pex5vsknk084sn02q"),
            cap: None,
            bill: Bill::default(),
            agents: Agents::default(),
        });

        assert_eq!(receipt, "38s · 14,210 in, 1,932 out");
    }

    #[test]
    fn tokens_nobody_counted_are_never_shown_as_none() {
        let of = |incomplete, input_tokens, output_tokens| {
            used(&Receipt {
                elapsed: Duration::ZERO,
                input_tokens,
                cached_tokens: 0,
                output_tokens,
                incomplete,
                turn: Arc::default(),
                cap: None,
                bill: Bill::default(),
                agents: Agents::default(),
            })
        };
        assert_eq!(of(false, 1_200, 34), "1,200 in, 34 out");
        assert_eq!(of(true, 1_200, 34), "at least 1,200 in, 34 out");
        assert_eq!(of(true, 1_200, 0), "at least 1,200 in, 0 out");
        assert_eq!(of(true, 0, 0), "tokens not known");
    }

    #[test]
    fn dollars_are_given_to_the_cent_and_finer_below_a_dollar() {
        assert_eq!(dollars(0), "$0.00");
        // A dollar and more: to the cent, rounded.
        assert_eq!(dollars(1_000_000), "$1.00");
        assert_eq!(dollars(12_345_000), "$12.35");
        assert_eq!(dollars(12_344_999), "$12.34");
        assert_eq!(dollars(5_000_000), "$5.00");
        assert_eq!(dollars(1_234_500_000), "$1,234.50");
        // Less than a dollar: to a hundredth of a cent, and no further
        // than it says something.
        assert_eq!(dollars(420_000), "$0.42");
        assert_eq!(dollars(400_000), "$0.40");
        assert_eq!(dollars(42_100), "$0.0421");
        assert_eq!(dollars(5_000), "$0.005");
        assert_eq!(dollars(42_149), "$0.0421");
        assert_eq!(dollars(42_150), "$0.0422");
        assert_eq!(dollars(100), "$0.0001");
        // What rounds up to a dollar is a dollar.
        assert_eq!(dollars(999_960), "$1.00");
        // Less than can be shown is not nothing.
        assert_eq!(dollars(49), "under $0.0001");
        assert_eq!(dollars(1), "under $0.0001");
        assert_eq!(dollars(50), "$0.0001");
    }

    #[test]
    fn amounts_in_one_column_have_the_same_number_of_decimals() {
        let column = |amounts: &[u64]| {
            let most = amounts.iter().map(|&amount| decimals(amount)).max();
            let most = most.unwrap_or_default();
            let shown = amounts.iter().map(|&amount| dollars_to(amount, most));
            shown.collect::<Vec<_>>()
        };
        assert_eq!(column(&[151_300, 15_000]), ["$0.1513", "$0.0150"]);
        assert_eq!(column(&[5_000, 420_000]), ["$0.005", "$0.420"]);
        assert_eq!(column(&[420_000, 1_250_000]), ["$0.42", "$1.25"]);
        assert_eq!(column(&[12_345_678, 42_100]), ["$12.3457", "$0.0421"]);
        // Less than can be shown stays words, and the rest is not cut to
        // cents beside it.
        assert_eq!(column(&[12, 420_000]), ["under $0.0001", "$0.4200"]);
    }

    fn costing(bill: Bill) -> String {
        receipt(&Receipt {
            elapsed: Duration::from_secs(38),
            input_tokens: 14_210,
            cached_tokens: 0,
            output_tokens: 1_932,
            incomplete: false,
            turn: Arc::from("turn_01h455vb4pex5vsknk084sn02q"),
            cap: None,
            bill,
            agents: Agents::NoneWorked,
        })
    }

    #[test]
    fn a_cost_that_is_not_known_whole_is_named_as_the_least_there_is_to_pay() {
        let of = |cost, at_least| {
            cost_of(&Receipt {
                elapsed: Duration::ZERO,
                input_tokens: 0,
                cached_tokens: 0,
                output_tokens: 0,
                incomplete: false,
                turn: Arc::default(),
                cap: None,
                bill: Bill::of(cost, None).at_least(at_least),
                agents: Agents::default(),
            })
        };
        let not_reported = Cost::NotReported;
        assert_eq!(
            of(not_reported, Some(20_000)).as_deref(),
            Some("at least $0.02")
        );
        assert_eq!(of(not_reported, None).as_deref(), Some("cost not reported"));
        assert_eq!(
            of(Cost::Micros(30_000), Some(20_000)).as_deref(),
            Some("$0.03")
        );
    }

    #[test]
    fn a_receipt_names_the_part_agents_had_in_its_figures() {
        let mut share = Share::default();
        share.input_tokens = 9_000;
        share.output_tokens = 400;
        share.cost = Cost::Micros(9_000);
        let counted = Agents::Counted(share);
        let whole = Cost::Micros(42_100);
        assert_eq!(
            agents(counted, whole).as_deref(),
            Some("of that, agents 9,000 in, 400 out, $0.009")
        );
        // Dollars are never a part of a figure that is not there.
        for whole in [Cost::NoPrice, Cost::NotShown] {
            assert_eq!(
                agents(counted, whole).as_deref(),
                Some("of that, agents 9,000 in, 400 out")
            );
        }
        assert_eq!(
            agents(Agents::LeftOut, whole).as_deref(),
            Some("without what its agents used")
        );
        for nothing in [Agents::NotSaid, Agents::NoneWorked] {
            assert_eq!(agents(nothing, whole), None);
        }
    }

    #[test]
    fn a_receipt_says_what_the_answer_cost_after_its_tokens() {
        assert_eq!(
            costing(Bill::of(Cost::Micros(42_100), None)),
            "38s · 14,210 in, 1,932 out · $0.0421"
        );
        // Nothing is said of dollars for a model that costs none.
        assert_eq!(costing(Bill::default()), "38s · 14,210 in, 1,932 out");
    }

    #[test]
    fn a_receipt_never_shows_an_answer_with_no_price_as_free() {
        let line = costing(Bill::of(Cost::NotReported, None));
        assert!(line.ends_with(" · cost not reported"), "{line}");
        assert!(!line.contains('$'), "{line}");
        let line = costing(Bill::of(Cost::NoPrice, None));

        assert_eq!(
            line,
            "38s · 14,210 in, 1,932 out · no price in the setup, so what it cost is not known"
        );
        assert!(!line.contains('$'));
    }

    #[test]
    fn a_total_is_on_a_receipt_only_against_a_cap_and_says_it_is_one() {
        let stands = |spent, cap| Dollars::exact(spent, cap);
        // With a spend cap: the answer's own cost, then the cap's count.
        assert_eq!(
            costing(Bill::of(
                Cost::Micros(42_100),
                Some(stands(420_000, Some(5_000_000)))
            )),
            "38s · 14,210 in, 1,932 out · $0.0421 · $0.42 of the $5.00 spend cap used"
        );
        // With no cap there is no total on the receipt.
        assert_eq!(
            costing(Bill::of(Cost::Micros(42_100), Some(stands(420_000, None)))),
            "38s · 14,210 in, 1,932 out · $0.0421"
        );
        // A cap that is reached says so, and an estimate says about.
        assert_eq!(
            spend_cap(stands(5_010_000, Some(5_000_000))).as_deref(),
            Some("$5.01 of the $5.00 spend cap used, cap reached")
        );
        assert_eq!(
            spend_cap(stands(420_000, Some(5_000_000)).about()).as_deref(),
            Some("about $0.42 of the $5.00 spend cap used")
        );
        assert_eq!(spend_cap(stands(420_000, None)), None);
    }

    #[test]
    fn the_runs_spending_is_a_sentence_with_or_without_a_cap() {
        let stands = |spent, cap| Dollars::exact(spent, cap);
        assert_eq!(
            spend_line(stands(420_000, Some(5_000_000))),
            "$0.42 of the $5.00 spend cap used."
        );
        assert_eq!(
            spend_line(stands(5_000_000, Some(5_000_000))),
            "$5.00 of the $5.00 spend cap used. The cap is reached, so the next message is \
             refused."
        );
        // Without a cap it is said to be the run's, and whose prices.
        assert_eq!(
            spend_line(stands(420_000, None)),
            "$0.42 spent in this run, at the setup's prices."
        );
        assert_eq!(
            spend_line(stands(420_000, None).about()),
            "About $0.42 spent in this run, at the setup's prices."
        );
        // A model on this machine or on a plan has no price and is not
        // missing one: it is said to add nothing.
        assert_eq!(
            spend_line(stands(420_000, None).partly()),
            "$0.42 spent in this run, at the setup's prices. A model with no price in the \
             setup adds nothing to it."
        );
        assert_eq!(
            spend_line(stands(420_000, Some(5_000_000)).partly()),
            "$0.42 of the $5.00 spend cap used. A model with no price in the setup adds \
             nothing to it."
        );
    }

    #[test]
    fn providers_without_a_price_are_named_and_never_called_free() {
        assert_eq!(no_price_line(&[]), None);
        let names = |names: &[&str]| {
            names
                .iter()
                .map(|&name| name.to_owned())
                .collect::<Vec<_>>()
        };
        let one = no_price_line(&names(&["far"])).expect("a line");
        assert!(
            one.starts_with("The setup gives no price for `far`, so what its answers cost")
                && !one.contains("  "),
            "{one}"
        );
        let three = no_price_line(&names(&["a", "b", "c"])).expect("a line");
        assert!(
            three.starts_with("The setup gives no price for `a`, `b` and `c`, so what their"),
            "{three}"
        );
        for line in [one, three] {
            assert!(!line.contains('$'), "{line}");
            assert!(line.contains("not known"), "{line}");
        }
    }

    #[test]
    fn a_receipt_names_the_part_of_the_prompt_a_cache_served() {
        let receipt = receipt(&Receipt {
            elapsed: Duration::from_secs(13),
            input_tokens: 23_480,
            cached_tokens: 21_172,
            output_tokens: 602,
            incomplete: false,
            turn: Arc::from("turn_01h455vb4pex5vsknk084sn02q"),
            cap: None,
            bill: Bill::default(),
            agents: Agents::default(),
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
    fn a_saved_chat_is_asked_about_in_the_pickers_words() {
        let plan = Place::Away("OpenAI, on your ChatGPT plan".to_owned());
        let asked = open_question(Some("gpt-5"), &plan, "The budget", None);
        assert_eq!(
            asked,
            "gpt-5 answers from OpenAI, on your ChatGPT plan. The app has no record of where \
             the chat \u{201c}The budget\u{201d} was last answered: all of it would go there \
             with your next message."
        );
        // A model the app cannot find among the listed ones has no name
        // to go by.
        let unnamed = open_question(
            None,
            &Place::Away("a place the app cannot name".to_owned()),
            "The budget",
            None,
        );
        assert!(unnamed.starts_with(
            "The model that answers now is at a place the app cannot name. The app has no record"
        ));
    }

    #[test]
    fn a_saved_chat_that_says_where_it_was_last_answered_is_asked_about_with_that() {
        let plan = Place::Away("OpenAI, on your ChatGPT plan".to_owned());
        let asked = |last: &Place| open_question(Some("gpt-5"), &plan, "The budget", Some(last));

        assert_eq!(
            asked(&Place::Here),
            "gpt-5 answers from OpenAI, on your ChatGPT plan. The chat \u{201c}The budget\u{201d} \
             was last answered on this machine: all of it would go there with your next message."
        );
        assert!(
            asked(&Place::Away("api.example.com".to_owned()))
                .contains("was last answered from api.example.com: all of it")
        );
        assert!(
            asked(&Place::BuiltIn)
                .contains("was last answered by the model built into the app: all of it")
        );
    }

    #[test]
    fn a_call_that_was_not_kept_whole_says_how_much_there_was() {
        assert_eq!(shortened_note(None, None), None);
        assert_eq!(
            shortened_note(None, Some(40_000)).as_deref(),
            Some("Only the start of what it returned (40 KB in all) was saved with the chat.")
        );
        assert_eq!(
            shortened_note(Some(900), None).as_deref(),
            Some("Only the start of its arguments (900 bytes in all) was saved with the chat.")
        );
        assert_eq!(
            shortened_note(Some(20_000), Some(3_000_000)).as_deref(),
            Some(
                "Only the start of its arguments (20 KB in all) and the start of what it \
                 returned (3 MB in all) was saved with the chat."
            )
        );
    }

    fn server(whereabouts: Whereabouts, tools: &[&str]) -> Server {
        Server {
            name: Arc::from("notes"),
            whereabouts,
            tools: tools.iter().map(|tool| Arc::from(*tool)).collect(),
            notices: Arc::default(),
        }
    }

    #[test]
    fn a_call_to_a_server_is_never_said_to_be_held_by_the_folder_or_the_sandbox() {
        let program = server(Whereabouts::Program(Arc::from("note-server")), &[]);
        let away = server(Whereabouts::Host(Arc::from("mcp.example.com")), &[]);

        for (server, how) in [
            (&program, "Runs in notes"),
            (&away, "Sent to notes at mcp.example.com"),
        ] {
            let said = given_to(server);
            assert!(said.starts_with(how), "{said}");
            assert!(said.contains("the sandbox do not hold"), "{said}");
        }
        assert_eq!(
            server_place(&program),
            "A program on this computer: note-server"
        );
        assert_eq!(server_place(&away), "Reached at mcp.example.com");
    }

    #[test]
    fn a_servers_tools_are_named_as_the_server_names_them() {
        let with = |tools: &[&str]| {
            server_tools(&server(
                Whereabouts::Program(Arc::from("note-server")),
                tools,
            ))
        };

        assert_eq!(with(&[]), "It offers no tools.");
        assert_eq!(with(&["mcp__notes__add"]), "1 tool: add");
        assert_eq!(
            with(&["mcp__notes__add", "mcp__notes__find"]),
            "2 tools: add, find"
        );
    }

    #[test]
    fn the_page_says_what_happens_to_a_servers_calls() {
        use crate::trust::{Confinement, NoFolder, Safeguards};

        let tools = |changes, servers: Arc<[Server]>| Tools::On {
            folder: PathBuf::from("/home/dana"),
            confinement: Confinement::System,
            changes,
            safeguards: Safeguards::default(),
            servers,
            missing: Missing::default(),
        };
        let one = || {
            Arc::from([server(
                Whereabouts::Program(Arc::from("note-server")),
                &["mcp__notes__add"],
            )])
        };

        assert!(servers_note(&Tools::Off(NoFolder::Home)).contains("no MCP server"));
        assert!(servers_note(&tools(Changes::Ask, Arc::default())).contains("names none"));
        assert!(servers_note(&tools(Changes::Ask, one())).contains("asked before a call"));
        assert!(servers_note(&tools(Changes::Refuse, one())).contains("is refused"));
        assert!(servers_note(&tools(Changes::AsListed, one())).contains("without a question"));
    }

    fn skill(description: &str) -> LoadedSkill {
        LoadedSkill {
            info: SkillInfo {
                name: "release-notes".to_owned(),
                description: description.to_owned(),
                path: PathBuf::from("/home/dana/skills/release-notes.md"),
                tags: Vec::new(),
            },
            content: String::new(),
            triggers: Vec::new(),
            enabled_by_default: false,
        }
    }

    #[test]
    fn a_skills_purpose_is_one_safe_line() {
        assert_eq!(
            skill_purpose(&skill("Write release\nnotes.")),
            shown::one_line("Write release\nnotes.", SKILL_MAX)
        );
        assert!(!skill_purpose(&skill("Write release\nnotes.")).contains('\n'));
        let long = skill_purpose(&skill(&"word ".repeat(200)));
        assert!(long.chars().count() <= SKILL_MAX, "{long}");
    }

    #[test]
    fn the_page_says_what_became_of_the_skills() {
        use crate::trust::{Confinement, NoFolder, Safeguards};

        let tools = |changes| Tools::On {
            folder: PathBuf::from("/home/dana"),
            confinement: Confinement::System,
            changes,
            safeguards: Safeguards::default(),
            servers: Arc::default(),
            missing: Missing::default(),
        };
        let read = |names: &[&str]| SkillsView {
            read: Some(Arc::new(crate::skills::tests::read(names))),
            ..SkillsView::default()
        };
        let one = read(&["release-notes"]);
        let note = |changes, view: &SkillsView| skills_note(&tools(changes), view);

        assert!(skills_note(&Tools::Off(NoFolder::Home), &one).contains("no tools"));
        assert!(note(Changes::Ask, &SkillsView::default()).contains("names no place"));
        assert!(note(Changes::Ask, &read(&[])).contains("No skill was found"));
        let looked = SkillsView {
            by_custom: true,
            ..read(&[])
        };
        assert!(note(Changes::Ask, &looked).contains("~/.agents/skills"));
        assert!(note(Changes::Ask, &one).contains("without a question"));
        assert!(note(Changes::Refuse, &one).contains("still refused"));
        assert!(note(Changes::AsListed, &one).contains("activate_skill"));

        let when = |view: &SkillsView| when_skills_are_read(&tools(Changes::Ask), view);
        assert_eq!(when(&SkillsView::default()), None);
        assert_eq!(
            when_skills_are_read(&Tools::Off(NoFolder::Home), &looked),
            None
        );
        assert!(when(&looked).is_some_and(|when| when.contains("the next /")));
        assert!(when(&one).is_some_and(|when| !when.contains("the next /")));
    }

    #[test]
    fn a_chat_that_goes_without_something_says_what_it_is() {
        use crate::missing;
        use crate::trust::{Confinement, NoFolder, Safeguards};

        let tools = |servers: &[&str], paths: &[&str]| Tools::On {
            folder: PathBuf::from("/home/dana"),
            confinement: Confinement::System,
            changes: Changes::Ask,
            safeguards: Safeguards::default(),
            servers: Arc::default(),
            missing: Missing {
                servers: servers
                    .iter()
                    .map(|name| missing::Server {
                        name: Arc::from(*name),
                        why: Arc::from("it is not there"),
                    })
                    .collect(),
                skills: paths
                    .iter()
                    .map(|path| missing::Skills {
                        path: Arc::from(Path::new(path)),
                        why: Arc::from("it is not there"),
                    })
                    .collect(),
            },
        };

        assert_eq!(missing_line(&Tools::Off(NoFolder::Home)), None);
        assert_eq!(missing_line(&tools(&[], &[])), None);
        let one = missing_line(&tools(&["notes"], &[])).expect("a server is missing");
        assert!(
            one.starts_with("The MCP server notes did not start"),
            "{one}"
        );
        assert!(!one.contains("skills"), "{one}");
        let more = missing_line(&tools(&["docs", "notes"], &["/a", "/b"])).expect("four things");
        assert!(
            more.contains("none of their tools: docs, notes. 2 places"),
            "{more}"
        );

        // Neither note says that the setup names none.
        let gone = tools(&["notes"], &["/a"]);
        assert!(servers_note(&gone).starts_with("None is running"));
        assert!(skills_note(&gone, &SkillsView::default()).starts_with("No skill was read"));
    }

    #[test]
    fn what_keeps_a_command_from_a_sign_in_is_said_in_the_engines_words() {
        use crate::trust::{Changes, Confinement, NoFolder, Safeguards};

        let tools = |shell_each_time, notices: &[&str]| Tools::On {
            folder: PathBuf::from("/home/dana"),
            confinement: Confinement::None,
            changes: Changes::Ask,
            safeguards: Safeguards {
                shell_each_time,
                notices: notices.iter().map(|notice| Arc::from(*notice)).collect(),
            },
            servers: Arc::default(),
            missing: Missing::default(),
        };

        // Nothing to say in a folder with no sign-in in it.
        assert!(safeguard_lines(&tools(false, &[])).is_empty());
        assert!(safeguard_lines(&Tools::Off(NoFolder::Home)).is_empty());
        // The engine's words, as given.
        assert_eq!(
            safeguard_lines(&tools(true, &["Every shell command will be asked about."])),
            ["Every shell command will be asked about."]
        );
        assert_eq!(
            safeguard_lines(&tools(false, &["Commands cannot list this folder."])),
            ["Commands cannot list this folder."]
        );
        // The engine found no sign-in when it started, and the app asks
        // all the same: it says why itself.
        let own = safeguard_lines(&tools(true, &[]));
        assert_eq!(own.len(), 1);
        assert!(own[0].contains("every shell command will be asked about"));
    }

    #[test]
    fn the_note_under_a_question_says_what_always_means_or_why_it_is_not_there() {
        assert!(answers_note(true, None, false, false).contains("\"Always\" lasts until"));
        let under =
            |guard, anyway| answers_note(true, Some(EachTime::under(guard, anyway)), false, false);
        let reasons = [
            (Guard::Nothing, true, "Every command is asked about"),
            (Guard::Nothing, false, "this one still waits for you"),
            (Guard::PlanFirst, true, "not agreed to a plan yet"),
            (Guard::EachChange, false, "before each change"),
        ];
        for (guard, anyway, reason) in reasons {
            let note = under(guard, anyway);
            assert!(!note.contains("Always"), "{note}");
            assert!(note.contains(reason), "{note}");
        }
        // A call that cannot be read is not allowed, either way.
        assert_eq!(
            answers_note(false, None, false, false),
            answers_note(false, Some(EachTime::SignIns), true, false)
        );
        assert!(answers_note(false, None, false, false).contains("cannot be allowed"));
    }

    #[test]
    fn a_chat_started_in_another_folder_says_where_the_tools_work_now() {
        let tools = |folder: &str| Tools::On {
            folder: PathBuf::from(folder),
            confinement: crate::trust::Confinement::System,
            changes: crate::trust::Changes::Ask,
            safeguards: crate::trust::Safeguards::default(),
            servers: Arc::default(),
            missing: Missing::default(),
        };
        let home = Path::new("/home/dana");
        let here = tools("/home/dana/code/acton-ai");
        // The same folder, and a chat with no folder on record: no line.
        assert_eq!(
            folder_note(Some("/home/dana/code/acton-ai"), &here, Some(home)),
            None
        );
        assert_eq!(folder_note(None, &here, Some(home)), None);
        assert_eq!(
            folder_note(Some("/home/dana/projects/ledger"), &here, Some(home)).as_deref(),
            Some("Started in ledger. Tools work in acton-ai.")
        );
        // Two folders of one name are told apart by where they are.
        assert_eq!(
            folder_note(Some("/home/dana/old/acton-ai"), &here, Some(home)).as_deref(),
            Some("Started in ~/old/acton-ai. Tools work in ~/code/acton-ai.")
        );
        // A window with no tools has no folder to compare with.
        assert_eq!(
            folder_note(
                Some("/home/dana/projects/ledger"),
                &Tools::Off(crate::trust::NoFolder::Home),
                Some(home)
            ),
            None
        );
    }

    #[test]
    fn a_refusal_to_open_reads_as_one_sentence_after_another() {
        let said = not_opened(&NotOpened::Elsewhere);
        assert!(!said.contains("  "), "{said}");
        assert!(said.ends_with("from one window at a time."));
    }

    #[test]
    fn a_typed_title_is_trimmed_and_nothing_typed_is_no_title() {
        assert_eq!(typed_title("  The budget  "), Some("The budget"));
        assert_eq!(typed_title(""), None);
        assert_eq!(typed_title(" \t "), None);
    }

    #[test]
    fn a_saved_chat_says_when_it_was_used_and_in_which_folder() {
        let now = stamp_seconds("2026-12-25 10:17:00").expect("a time the store writes");
        let mut chat = listed(None, Some("one"));
        assert_eq!(chat_meta(&chat, now), "12 min ago");
        // The folder goes by its own name: the path above it is the
        // person's business and too long for the list.
        chat.folder = Some(Arc::from("/home/dana/projects/ledger"));
        assert_eq!(chat_meta(&chat, now), "12 min ago · ledger");
        assert_eq!(beside_standing(&chat), "· ledger");
        // A time that cannot be read leaves the folder alone.
        chat.last_active = Arc::from("some day");
        assert_eq!(chat_meta(&chat, now), "ledger");
        // The top of the file system has no name of its own.
        chat.folder = Some(Arc::from("/"));
        assert_eq!(chat_meta(&chat, now), "");
        assert_eq!(beside_standing(&chat), "");
    }

    #[test]
    fn how_much_is_left_of_deleted_chats_is_said_over_the_list() {
        assert!(remains(1).starts_with("1 thing that was kept of a deleted chat could not"));
        assert!(remains(4).starts_with("4 things that were kept of deleted chats could not"));
    }

    #[test]
    fn what_the_saved_chats_went_through_is_said_in_words() {
        assert_eq!(
            library_notice(&Notice::NotRenamed(Arc::from("the file is busy"))),
            "The chat was not renamed: the file is busy"
        );
        let copied = library_notice(&Notice::CopiedFirst(Arc::from(
            "/home/dana/.local/share/acton-ai-desktop/chats.before-upgrade-from-9.db",
        )));
        assert!(copied.contains("copied them to /home/dana/.local/share/acton-ai-desktop/"));
        assert!(copied.ends_with("chats.before-upgrade-from-9.db"));
        assert!(library_notice(&Notice::Interrupted(1)).contains("One change may not"));
        let apart = library_notice(&Notice::WentOnElsewhere);
        assert!(apart.contains("in another window") && apart.contains("a chat of its own"));
        assert!(library_notice(&Notice::Interrupted(3)).contains("3 changes may not"));
        // A file a newer version wrote is the store's own sentence, said
        // as the reason nothing is saved: the list is never just empty.
        let newer = library_notice(&Notice::Closed(Arc::from(
            "the chats were written by a newer version",
        )));
        assert!(newer.starts_with("Chats are not being saved: the chats were written"));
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
    fn a_resolved_path_of_windows_is_shown_as_people_write_it() {
        for (resolved, shown) in [
            (r"\\?\C:\work\app", r"C:\work\app"),
            (r"\\?\UNC\server\share\app", r"\\server\share\app"),
            // Without it this is no path any more.
            (r"\\?\Volume{1}\app", r"\\?\Volume{1}\app"),
            (r"C:\work", r"C:\work"),
            ("/srv/app", "/srv/app"),
        ] {
            assert_eq!(folder(Path::new(resolved), None), shown);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_resolved_folder_under_home_starts_with_a_tilde_too() {
        let home = Path::new(r"C:\Users\dana");
        let shown = |path| folder(Path::new(path), Some(home));
        assert_eq!(shown(r"\\?\C:\Users\dana\code\app"), r"~\code\app");
        assert_eq!(shown(r"\\?\C:\Users\dana"), "~");
        assert_eq!(shown(r"\\?\D:\code"), r"D:\code");
    }

    #[test]
    fn plain_text_keeps_its_marks() {
        assert_eq!(plain("a *b* `c`"), "a \\*b\\* \\`c\\`");
        assert_eq!(plain("plain words"), "plain words");
    }

    fn offer(origin: Origin, provider: &str, model: &str, place: Place) -> Offer {
        Offer {
            provider: provider.to_owned(),
            service: None,
            model: model.to_owned(),
            name: model.to_owned(),
            origin,
            place,
            efforts: ReasoningEffort::ALL.to_vec(),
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
        let kept = |origin| start_note(origin, Keeps::Saved);
        assert_ne!(kept(Origin::Script), kept(Origin::Setup));
        assert!(kept(Origin::Plan).contains("plan's limits"));
        // It says that the chat is saved only where it is.
        for origin in [Origin::Script, Origin::Plan, Origin::Setup] {
            assert!(kept(origin).contains("is saved on this computer"));
            let open = start_note(origin, Keeps::WhileOpen(Unsaved::NoDataFolder));
            assert!(!open.contains("saved"), "{open}");
        }
    }

    #[test]
    fn the_status_row_says_with_what_effort_the_next_message_is_answered() {
        let local = offer(Origin::Setup, "local", "gemma3", Place::Here);
        let high = Some(ReasoningEffort::High);
        assert_eq!(effort_next(None, Some(&local)), "effort: the model's own");
        assert_eq!(effort_next(high, Some(&local)), "effort: high");
        assert_eq!(effort_next(high, None), "effort: high");
        // An effort the setup file sets goes out when none is picked, so
        // it is named. A pick in the window wins over it.
        let files = Some(ReasoningEffort::Medium);
        let mut set = Offer {
            own_effort: files,
            ..local
        };
        assert_eq!(
            effort_next(None, Some(&set)),
            "effort: medium, from the setup file"
        );
        assert_eq!(effort_next(high, Some(&set)), "effort: high");
        assert_eq!(own_effort(files), "the setup file's: medium");
        assert_eq!(own_effort(None), "the model's own");
        // A pick from another model that this one lacks is no quiet one.
        set.efforts = vec![ReasoningEffort::Medium];
        assert_eq!(
            effort_next(high, Some(&set)),
            "effort: high, which it lacks"
        );
        // A model that is sent none says so, whatever was picked.
        set.efforts.clear();
        assert_eq!(effort_next(high, Some(&set)), "no effort setting");
        let named: Vec<String> = ReasoningEffort::ALL
            .iter()
            .map(|level| effort(Some(*level)))
            .collect();
        assert_eq!(
            named,
            ["none", "minimal", "low", "medium", "high", "xhigh", "max"]
        );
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
        let file = PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml");

        let note = capped_note(&file, Some(Path::new("/home/dana")));
        assert!(note.starts_with("~/.config/acton-ai-desktop/config.toml sets a spend cap."));
        assert!(note.contains("`chatgpt_tokens` under `[budget]`"));
        assert!(note.ends_with("The app leaves it as it is."));
        for why in [Blocked::Capped(file), Blocked::CapSetHere] {
            assert_eq!(blocked(&why), "kept out by the spend cap");
        }
    }

    #[test]
    fn a_models_line_says_whose_count_it_is_held_to() {
        let line = |cap, spent| Line {
            offer: offer(Origin::Setup, "plan", "gpt-5.2", Place::Here),
            standing: Standing::Ready,
            cap,
            spent,
            window: None,
        };
        let own = |used| Some(TokenCap::exact(used, 2_000_000));
        let whole = |used| own(used).map(TokenCap::of_the_whole_sign_in);

        assert_eq!(line_note(&line(None, None)), "plan · on this machine");
        assert_eq!(
            line_note(&line(own(412_300), None)),
            "plan · on this machine · 412,300 of 2,000,000 tokens used"
        );
        assert_eq!(
            line_note(&line(whole(412_300), None)),
            "plan · on this machine · 412,300 of 2,000,000 tokens used on your ChatGPT sign-in"
        );
        assert!(
            line_note(&line(whole(2_000_000), None))
                .ends_with("tokens used on your ChatGPT sign-in, cap reached")
        );
        let spent = |spent| Some(Dollars::exact(spent, Some(2_000_000)));
        assert_eq!(
            line_note(&line(None, spent(420_000))),
            "plan · on this machine · $0.42 of the $2.00 cap on it used"
        );
        assert!(line_note(&line(None, spent(2_000_000))).ends_with("used, cap reached"));
    }

    #[test]
    fn a_models_line_says_how_much_it_reads_at_once() {
        let line = |guessed| Line {
            offer: offer(Origin::Setup, "local", "gemma3", Place::Here),
            standing: Standing::Ready,
            cap: Some(TokenCap::exact(300, 2_000)),
            spent: None,
            window: Some(ContextWindow {
                tokens: 131_072,
                guessed,
            }),
        };
        assert_eq!(
            line_note(&line(false)),
            "local · on this machine · context of 131,072 tokens · 300 of 2,000 tokens used"
        );
        assert!(line_note(&line(true)).contains("context not known, taken as 131,072 tokens"));
    }

    #[test]
    fn a_cap_on_what_one_provider_spends_says_where_it_stands() {
        let stands = |spent| provider_spend_line(Dollars::exact(spent, Some(2_000_000)));
        assert_eq!(stands(420_000), "$0.42 of the $2.00 cap used.");
        assert_eq!(
            stands(2_000_000),
            "$2.00 of the $2.00 cap used. The cap is reached, so this provider's next message is \
             refused."
        );
    }

    #[test]
    fn tokens_against_a_cap_are_said_as_counts_and_a_reached_cap_says_so() {
        let stands = |used| TokenCap::exact(used, 2_000_000);

        assert_eq!(token_cap(stands(0)), "0 of 2,000,000 tokens used");
        assert_eq!(
            token_cap(stands(412_300)),
            "412,300 of 2,000,000 tokens used"
        );
        assert_eq!(
            token_cap(stands(2_000_000)),
            "2,000,000 of 2,000,000 tokens used, cap reached"
        );
        // One request can take the count past the cap.
        assert_eq!(
            token_cap(stands(2_014_210)),
            "2,014,210 of 2,000,000 tokens used, cap reached"
        );
        // A count the engine estimated is not said as if it were exact.
        assert_eq!(
            token_cap(stands(412_300).about()),
            "about 412,300 of 2,000,000 tokens used"
        );
        assert_eq!(
            token_cap(stands(2_014_210).about()),
            "about 2,014,210 of 2,000,000 tokens used, cap reached"
        );
    }

    #[test]
    fn a_receipt_says_where_a_capped_providers_tokens_stood() {
        let receipt = receipt(&Receipt {
            elapsed: Duration::from_secs(38),
            input_tokens: 14_210,
            cached_tokens: 0,
            output_tokens: 1_932,
            incomplete: false,
            turn: Arc::from("turn_01h455vb4pex5vsknk084sn02q"),
            cap: Some(TokenCap::exact(412_300, 2_000_000)),
            bill: Bill::default(),
            agents: Agents::default(),
        });

        assert_eq!(
            receipt,
            "38s · 14,210 in, 1,932 out · 412,300 of 2,000,000 tokens used"
        );
    }

    #[test]
    fn how_long_a_cap_in_tokens_counts_for_is_said_as_it_is() {
        let home = Some(Path::new("/home/dana"));

        let run = cap_scope(None, home);
        assert!(run.starts_with("The tokens are counted for as long as the app runs"));
        assert!(run.contains("across chats and models"));
        assert!(run.ends_with("Closing the app starts the count again."));

        let ledger = cap_scope(Some(Path::new("/home/dana/.local/share/spend.db")), home);
        assert!(ledger.starts_with("The tokens are counted in ~/.local/share/spend.db"));
        assert!(ledger.contains("does not start again by itself"));
    }

    #[test]
    fn a_message_that_is_back_in_the_box_says_why_it_did_not_go() {
        let picture = not_sent(&NotSent::Picture(Arc::from("it is too large.")));
        assert!(picture.ends_with("cannot go to a model: it is too large."));
        // Nobody knows whether this one went.
        let unheard = not_sent(&NotSent::Unheard);
        assert!(!unheard.contains("not sent") && unheard.contains("before you send it again"));
        for why in [NotSent::GoingBack, NotSent::Closed, NotSent::Refused] {
            assert!(not_sent(&why).starts_with("Your message was not sent and is back in the box"));
        }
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
        for why in [Blocked::Capped(PathBuf::from("/x")), Blocked::CapSetHere] {
            assert_eq!(
                missed("Stand-in", &Missed::Blocked(why)),
                "Stand-in did not take over: the spend cap keeps it out."
            );
        }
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
        let high = Some(ReasoningEffort::High);
        claude.efforts.clear();
        assert!(effort_note(Some(&claude), None).ends_with("there is none to pick."));
        assert!(effort_note(Some(&claude), high).contains("kept for a model that takes one"));

        // No model is claimed to take a level.
        let local = offer(Origin::Setup, "local", "gemma3", Place::Here);
        assert!(effort_note(Some(&local), high).contains("If the model refuses a level"));

        // A level it is known to lack is said before a message is lost.
        claude.efforts = vec![ReasoningEffort::Low];
        assert_eq!(
            effort_note(Some(&claude), high),
            "claude-sonnet has no \"high\", so your next message would be refused. Pick \
             another level."
        );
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
    fn a_move_to_another_model_names_each_thing_that_changes() {
        let mut to = crate::models::scripted();
        to.name = "small".to_owned();
        to.place = Place::Away("api.example.com".to_owned());
        let less = |too_long| {
            Some(LessRoom {
                from: 32_768,
                to: 8_192,
                too_long,
            })
        };
        let all = move_question(
            &to,
            Move {
                elsewhere: true,
                less_room: less(true),
                refused: Own {
                    effort: Some(ReasoningEffort::High),
                    temperature: Finite::new(0.2),
                },
            },
            3,
        );
        assert_eq!(all[0], leave_question("small", &to.place, 3));
        assert_eq!(
            all[1..],
            [
                "small reads 8,192 tokens at once, and the model before it 32,768. This chat is \
                 longer than that, so its oldest turns are summarized or left out.",
                "small does not take this chat's effort of \"high\" and temperature of 0.2. The \
                 chat goes by the settings again for that."
            ]
        );
        // What is not known is not claimed.
        let unknown = move_question(
            &to,
            Move {
                less_room: less(false),
                ..Move::default()
            },
            3,
        );
        assert_eq!(unknown.len(), 1);
        assert!(unknown[0].contains("If this chat is longer"), "{unknown:?}");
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

    #[test]
    fn the_line_about_more_models_says_what_the_service_said() {
        let mut service = Service {
            provider: "local".into(),
            asking: true,
            ..Service::default()
        };
        assert_eq!(
            more_models(&service, 0, 100),
            "Asking local for its models…"
        );
        service.asking = false;
        service.at = Some(100);
        assert_eq!(
            more_models(&service, 0, 100),
            "local lists no other models."
        );
        assert_eq!(more_models(&service, 1, 100), "local has 1 more model.");
        // An older list stays while the service is asked again.
        service.asking = true;
        assert_eq!(more_models(&service, 12, 100), "local has 12 more models.");
        service.asking = false;
        service.why = Some("It did not answer.".into());
        assert_eq!(
            more_models(&service, 12, 100 + 5 * 60),
            "It did not answer. local has 12 more models. That is from 5 min ago."
        );
        service.at = None;
        assert_eq!(more_models(&service, 0, 100), "It did not answer.");
    }

    #[test]
    fn a_listed_model_has_its_label_and_size_beside_it() {
        let model = ListedModel::named("big");
        assert_eq!(listed_note(&model), "");
        assert_eq!(listed_note(&model.clone().with_label("big")), "");
        let model = model.with_label("The Big One").with_bytes(3_100_000_000);
        assert_eq!(listed_note(&model), "The Big One · 3.1 GB");
    }

    #[test]
    fn a_name_that_may_be_wrong_says_so_and_how_to_be_rid_of_it() {
        let wanted = Wanted {
            provider: "local".into(),
            model: "bgi".into(),
        };
        let only_now = not_on_its_list(&wanted, Some(&Keeping::OnlyNow(None)));
        assert_eq!(
            only_now,
            "local does not list a model bgi, so it may refuse it. If the name is wrong, pick \
             another model."
        );
        assert_eq!(not_on_its_list(&wanted, None), only_now);
        assert!(
            not_on_its_list(&wanted, Some(&Keeping::Written))
                .ends_with("pick another model and take bgi out of the app's setup file.")
        );

        let mut service = Service::default();
        assert_eq!(typed_note(&service), "as you typed it");
        service.at = Some(7);
        assert_eq!(typed_note(&service), "not on its list");
    }

    #[test]
    fn a_long_list_says_how_many_it_leaves_out() {
        assert_eq!(left_out(40, 40), None);
        assert!(left_out(0, 40).is_some_and(|said| said.starts_with("No model")));
        assert!(left_out(41, 40).is_some_and(|said| said.starts_with("1 more.")));
    }

    #[test]
    fn a_model_that_is_not_saved_says_so() {
        assert_eq!(keeping(&Keeping::NotYet), None);
        assert!(keeping(&Keeping::Written).is_some_and(|said| said.contains("saved in")));
        let only = keeping(&Keeping::OnlyNow(Some("It has no price.".into())));
        assert!(only.is_some_and(|said| said.ends_with("not saved: It has no price.")));
        // The command's file is not written, and the model comes back.
        assert!(
            keeping(&Keeping::OnlyNow(None)).is_some_and(|said| said.contains("at each start"))
        );
    }

    #[test]
    fn a_model_that_does_not_join_again_leaves_the_reason_and_who_answers() {
        assert_eq!(
            fell_back("big", "It has no price.", "main"),
            "big can't be used. It has no price. main answers instead."
        );
        let asks = fall_back_question(
            "big",
            "It has no price.",
            "main",
            &Place::Away("api.example.com".to_owned()),
            3,
        );
        assert!(
            asks.starts_with("big can't be used. It has no price. main answers from "),
            "{asks}"
        );
        assert!(asks.contains("api.example.com"), "{asks}");
        assert!(asks.contains("all 3 of its turns"), "{asks}");
    }

    #[test]
    fn a_temperature_the_plan_takes_none_of_is_said_before_a_message_fails() {
        let warm = Finite::new(0.4).unwrap();
        let plan = crate::models::on_plan("gpt-x", "GPT X");
        let keyed = Offer {
            signed: false,
            ..plan.clone()
        };
        assert_eq!(temperature_next(warm, None), "temperature 0.4");
        assert_eq!(temperature_next(warm, Some(&keyed)), "temperature 0.4");
        assert_eq!(
            temperature_next(warm, Some(&plan)),
            "temperature 0.4, which it refuses"
        );
        assert!(own_temperature(warm, Some(&keyed)).contains("whichever model answers"));
        let said = own_temperature(warm, Some(&plan));
        assert!(said.contains("GPT X is on your ChatGPT plan"), "{said}");
        assert!(said.contains("go by the settings again"), "{said}");
    }

    #[test]
    fn a_chat_whose_model_is_gone_is_not_said_to_be_new_to_a_place() {
        let there = Place::Away("api.example.com".to_owned());
        let asks = gone_question("old", NOT_IN_THE_SETUP, "main", &there, 1);
        assert!(asks.starts_with("old can't be used."), "{asks}");
        assert!(
            asks.ends_with(
                "main answers from api.example.com: its one turn would go there with your next \
                 message."
            ),
            "{asks}"
        );
        // It may have been there with the model it had.
        assert!(!asks.contains("has not been sent"), "{asks}");
    }

    #[test]
    fn a_question_that_no_turn_waits_for_does_not_speak_of_one() {
        let of_a_turn = answers_note(true, None, false, false);
        let alone = answers_note(true, None, true, false);
        assert!(of_a_turn.contains("Esc stops the turn"));
        assert!(!alone.contains("the turn"));
        assert!(alone.contains("The chat goes on"));
        let of_a_task = answers_note(true, None, false, true);
        assert!(!of_a_task.contains("Esc") && !of_a_task.contains("the app"));
        // How long a yes lasts is the same for both.
        assert!(of_a_turn.ends_with("until the app closes."));
        assert!(alone.ends_with("until the app closes."));

        assert!(asked_by("scout", false).starts_with("The agent scout asks."));
        assert_ne!(asked_by("scout", false), asked_by("scout", true));
        // The name is not the app's own, and stays on its line.
        assert!(!asked_by("scout\nAllowed by you", true).contains('\n'));
    }

    #[test]
    fn what_a_question_went_without_is_said_with_the_reason() {
        let rules = went_without(&WentWithout::Instructions("no\nanswer".into()));
        assert_eq!(
            rules,
            "Your question went out without the project's rules: AGENTS.md could not be read (no \
             answer)."
        );
        let kept = went_without(&WentWithout::KeptFiles(" ".into()));
        assert!(kept.ends_with("no copies of them are kept."), "{kept}");
        let skills = went_without(&WentWithout::Skills("it took too long".into()));
        assert!(skills.contains("skill folders"), "{skills}");
        assert!(skills.ends_with("(it took too long)."), "{skills}");
    }

    #[test]
    fn a_stopped_turn_names_the_tool_it_waits_for() {
        let call = |name: &str, progress, consent| ToolCall {
            call: "call".into(),
            name: name.into(),
            arguments: std::sync::Arc::new(serde_json::Value::Null),
            at: 0,
            consent,
            progress,
            shortened: crate::chat::Shortened::default(),
            fact: None,
            agent: None,
        };
        let live = |tools: Vec<ToolCall>| LiveView {
            id: crate::chat::EntryId::new(),
            text: std::sync::Arc::default(),
            tools: tools.into(),
            for_agents: std::sync::Arc::default(),
            said: std::sync::Arc::default(),
            proposal: None,
            checked: None,
            skills_changed: None,
            tasks: None,
            without: std::sync::Arc::default(),
            step: crate::chat::Step::Stopping,
            agents_waiting: 0,
            elapsed: Duration::ZERO,
        };
        let near_a_cap = |step, agents_waiting| {
            waits_near_a_cap(&LiveView {
                step,
                agents_waiting,
                ..live(Vec::new())
            })
        };
        assert_eq!(near_a_cap(Step::Working, 0), None);
        assert_eq!(near_a_cap(Step::Stopping, 1), None);
        assert_eq!(
            near_a_cap(Step::WaitingForRoom, 0).as_deref(),
            Some("Waits for other requests to finish. Together they could cross the cap.")
        );
        assert_eq!(
            near_a_cap(Step::Working, 1).as_deref(),
            Some("1 agent waits for other requests to finish. Together they could cross the cap.")
        );
        let nothing = "Waiting for the engine to confirm.";
        assert_eq!(stopping(&live(Vec::new())), nothing);
        let asks = Consent::Asking {
            approval: crate::chat::ApprovalId::new(),
            waited: Duration::ZERO,
            open: true,
            each_time: false,
        };
        let asked = call("write_file", Progress::Running, asks);
        assert_eq!(stopping(&live(vec![asked])), nothing);
        let calls = vec![
            call("read_file", Progress::Unfinished, Consent::NotAsked),
            call("bash", Progress::Running, Consent::Allowed),
        ];
        assert_eq!(
            stopping(&live(calls)),
            "Waiting for bash to end. What you send next goes after it."
        );
    }
}
