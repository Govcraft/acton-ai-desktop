//! What the engine holds, and what changed in it during this run.
//!
//! The state is a pure function of two things the keeper says: its list
//! of settings, and each change it announces. The list is the engine's
//! own, in the engine's order and words: what each setting is called,
//! which heading it stands under, how its value reads and where the value
//! came from. The app adds no setting and names none itself.
//!
//! A change the person asks for on the page goes the same way round: the
//! state says what to ask the keeper, the keeper decides, and what it
//! answers is shown under the setting. Nothing is changed in the list by
//! the app: the keeper announces the change and lists the setting anew.
//!
//! The actor feeds all of it in as [`Event`]s and carries out each
//! [`Effect`].

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::llm::ReasoningEffort;
use acton_ai::types::SettingsTicket;

use super::held::{ForEyes, Held};
use crate::account::Effort;
use crate::number::Finite;
use crate::setup::{self, Candidate};

/// How many changes the record keeps. An engine that runs for days does
/// not fill memory with them, and the window shows the newest.
pub const RECORD_MAX: usize = 200;

/// One setting of the engine, as its keeper lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// The key as a path through the setup file's tables.
    pub key: Arc<str>,
    /// What the engine calls the setting.
    pub name: Arc<str>,
    /// The heading the engine lists it under.
    pub group: Arc<str>,
    /// The engine's sentence on what it does.
    pub about: Arc<str>,
    /// The value in force as a setup file writes it, which is how a
    /// change is announced too. A price is written as a person types it
    /// ([`Price`]), since the engine takes it as one setting and a file
    /// has a key for each amount. `None` when nothing sets it, and always
    /// for a credential.
    pub value: Option<Arc<str>>,
    /// The value in force, in the engine's words for a list.
    pub shown: Arc<str>,
    /// Where the value came from, in the engine's words.
    pub source: Arc<str>,
    /// The same, as far as the page goes by it.
    pub came: Came,
    /// The value in force, as a change would give it. `None` where the page
    /// has no such change.
    pub stands: Option<Value>,
    /// What the next start will have, when that is not what is in force.
    pub next: Option<Next>,
    /// Whether it was changed for this run to what the file has anyway.
    pub like_the_file: bool,
    /// Whether its key can be taken out of the file, which puts the
    /// engine's default back.
    pub resets: bool,
    /// Whether a change to it can be written to the app's own file: whether
    /// the engine was started from that.
    pub saves: bool,
    /// The provider it belongs to, for a setting kept under a provider.
    pub provider: Option<Arc<str>>,
    /// The key in parts, one for each table of the setup file, as the
    /// keeper takes it in a change. A provider's name can have a dot in
    /// it, so the parts cannot be read back out of [`key`](Self::key).
    pub path: Arc<[String]>,
    /// What a change to it takes.
    pub takes: Takes,
    /// Whether the engine says that something running can take a change
    /// to it. That is the engine's word on the setting, and not yet a
    /// promise: whoever owns the value has to carry the change out.
    pub at_once: bool,
}

/// Where a value came from, as far as the page goes by it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Came {
    /// The setup file.
    File,
    /// A change for this run, which is in no file.
    ThisRun,
    /// Nothing sets it, so a default applies.
    Default,
    /// Anywhere else.
    #[default]
    Elsewhere,
}

/// The way from a setting's value back to the one it would have without a
/// change made here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    /// To what the setup file has, after a change for this run.
    ToTheFile,
    /// To the engine's default: the key is taken out of the app's own file.
    ToTheDefault,
}

/// What the engine calls how much a model reasons, in the table of the
/// provider or of its further model.
const EFFORT: &str = "reasoning_effort";

/// The engine's key for the cap in tokens on everything that uses the
/// ChatGPT sign-in.
pub const SIGN_IN_CAP: &str = "budget.chatgpt_tokens";

/// What a change to a setting takes, as far as the page can ask for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Takes {
    /// Something the page has no control for.
    #[default]
    Other,
    /// A number in this range, which is the engine's own. The engine's
    /// keeper takes a number outside it, so the page holds a change to
    /// the range before it asks.
    Number {
        /// The least it may be.
        least: Finite,
        /// The most it may be.
        most: Finite,
    },
    /// A whole number in this range, which is the engine's own.
    Whole {
        /// The least it may be.
        least: u64,
        /// The most it may be.
        most: u64,
    },
    /// A whole number of tokens, above zero.
    Tokens,
    /// An amount in dollars, above zero.
    Dollars,
    /// What a million tokens cost: two amounts in dollars, each zero or
    /// more, for input and for output. A change gives both.
    Price,
    /// One of these, as far as the window takes them.
    OneOf(Arc<[Choice]>),
}

/// One of the values a setting takes, where it takes one of a few.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// What it is called: `ask`, or `on`.
    pub word: Arc<str>,
    /// The value a change to it gives the setting.
    pub value: Value,
    /// What it means, in the engine's words. Empty where the word says
    /// it.
    pub means: Arc<str>,
}

/// How long a change the person asks for is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// For as long as this engine runs. A new chat starts an engine from
    /// the file again.
    ThisRun,
    /// Written to the setup file, which the keeper does only for a file
    /// the app named to it: the app's own.
    Saved,
}

/// The value a change gives a setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// A number.
    Number(Finite),
    /// A whole number.
    Whole(u64),
    /// One of the words the setting takes.
    Word(Arc<str>),
    /// On or off.
    Switch(bool),
    /// What a million tokens cost.
    Price(Price),
    /// None: the key is taken out, and the default applies.
    Unset,
}

impl Value {
    /// The value a setup file writes as `text`: a word in quotes, a switch
    /// or a number. `None` for anything else.
    #[must_use]
    pub fn in_a_file(text: &str) -> Option<Self> {
        let word = text
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
            .filter(|word| !word.contains(['"', '\\']));
        match (word, text) {
            (Some(word), _) => Some(Self::Word(Arc::from(word))),
            (None, "true") => Some(Self::Switch(true)),
            (None, "false") => Some(Self::Switch(false)),
            (None, text) => whole_number(text)
                .map(Self::Whole)
                .or_else(|| Finite::written(text).map(Self::Number)),
        }
    }
}

/// What a provider's tokens cost, in dollars for a million of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Price {
    /// Of what is sent to the model.
    pub input: Finite,
    /// Of what the model writes.
    pub output: Finite,
}

/// What stands between the two amounts of a price where it is written as
/// one text: `3/15`.
const BETWEEN: char = '/';

impl Price {
    /// The two amounts as a person typed each, as the one text a change
    /// is asked for with. Nothing is checked here: [`Price::written`]
    /// reads it and says what is amiss.
    #[must_use]
    pub fn typed(input: &str, output: &str) -> String {
        format!("{}{BETWEEN}{}", input.trim(), output.trim())
    }

    /// The two amounts of a price that is written as one text, each as it
    /// stands there. The second is empty where there is only one.
    #[must_use]
    pub fn amounts(written: &str) -> (&str, &str) {
        written
            .split_once(BETWEEN)
            .map_or((written, ""), |(input, output)| {
                (input.trim(), output.trim())
            })
    }

    /// A price as a person writes one: `3/15`, `$0.50/$2`.
    ///
    /// # Errors
    ///
    /// Fails with a sentence that names the amount that is not one. Half
    /// a price is none: what the other half costs would count as nothing.
    pub fn written(text: &str) -> Result<Self, String> {
        let (input, output) = Self::amounts(text);
        let amount = |written: &str, of: &str| {
            if written.is_empty() {
                return Err(format!(
                    "A price has two amounts, and the one for {of} is missing."
                ));
            }
            dollar_rate(written).ok_or_else(|| {
                format!(
                    "\"{written}\" is not what a million tokens of {of} cost: an amount in \
                     dollars, zero or more, such as 3 or 0.25."
                )
            })
        };
        Ok(Self {
            input: amount(input, "input")?,
            output: amount(output, "output")?,
        })
    }
}

impl std::fmt::Display for Price {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{BETWEEN}{}", self.input, self.output)
    }
}

/// A change the person asked for on the page, and what became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// The setting it is about.
    pub key: Arc<str>,
    /// How long it was to be kept.
    pub keep: Keep,
    /// What became of it.
    pub standing: Standing,
}

/// What became of a change the person asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The keeper has it and has not answered.
    Asking,
    /// The keeper made it.
    Made {
        /// Something the keeper wants known about how it was saved.
        note: Option<Arc<str>>,
    },
    /// Nothing was changed, and why, in a sentence.
    Refused(Arc<str>),
    /// The keeper did not answer, so it is not known whether it was made.
    Unknown,
    /// Nothing was changed yet: the keeper holds it until the person has
    /// typed its word.
    Held(Held),
}

/// What the keeper said to a change, or to the word typed for one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It is made.
    Changed {
        /// Something the keeper wants known about how it was saved.
        note: Option<Arc<str>>,
    },
    /// It is not made, and why.
    Refused(Arc<str>),
    /// The keeper holds it until a word is typed.
    Held(Held),
    /// An answer this build does not know.
    Other,
    /// No answer came in the time it was given.
    Unanswered,
}

/// What the page adds when the keeper refused the word that was typed.
/// The keeper drops a held change with a wrong word, so the word cannot
/// be typed again for it.
pub const ASK_AGAIN: &str = "Ask for the change again if you still want it.";

/// What the page says of a change that was waiting for its word when the
/// settings were read anew.
pub const GIVEN_BACK: &str = "Nothing was changed. The change was waiting for your word and was \
    given back. Ask for it again if you still want it.";

/// What the page says when the keeper did not answer a change. The change
/// may have been made all the same, and the list is where that shows.
pub const NOT_KNOWN: &str = "The engine did not answer, so it is not known whether the change \
    was made. Look at the value above.";

/// What the page says to a change for now of a setting that is read when an
/// engine starts: nothing that runs would take it.
pub const READ_AT_A_START: &str = "This is read when a chat is opened, so a change to it has to \
    be saved to count.";

/// What the page says to an answer this build does not know.
pub const NOT_UNDERSTOOD: &str =
    "The engine answered in a way this version does not know. Look at the value above.";

/// A count of tokens as a person writes one: a whole number above zero.
#[must_use]
pub fn whole_tokens(written: &str) -> Option<u64> {
    whole_number(written).filter(|tokens| *tokens > 0)
}

/// A whole number as a person writes one: digits, which may be set apart by
/// commas, underscores or spaces. `None` for anything else, for nothing and
/// for more than a setup file can hold.
#[must_use]
pub fn whole_number(written: &str) -> Option<u64> {
    let digits: String = written
        .chars()
        .filter(|sign| !matches!(sign, ',' | '_') && !sign.is_whitespace())
        .collect();
    if digits.is_empty() || !digits.chars().all(|sign| sign.is_ascii_digit()) {
        return None;
    }
    let number = digits.parse::<u64>().ok()?;
    i64::try_from(number).is_ok().then_some(number)
}

/// The least of a dollar the engine counts.
const MICRO: f64 = 0.000_001;

/// An amount in dollars as a person writes one: `5`, `$5.00`, `1,250.50`.
/// `None` for anything else, for nothing, and for less than a millionth
/// of a dollar, which is the least the engine counts.
#[must_use]
pub fn dollar_amount(written: &str) -> Option<Finite> {
    dollars(written).filter(|amount| amount.get() >= MICRO)
}

/// What a million tokens cost, as a person writes it. Zero is a price: of
/// a service that charges for one half only. Less than the engine counts
/// would be taken for zero, so it is not taken.
fn dollar_rate(written: &str) -> Option<Finite> {
    let names_an_amount = written.chars().any(|sign| sign.is_ascii_digit());
    dollars(written).filter(|rate| names_an_amount && (rate.get() >= MICRO || rate.get() == 0.0))
}

/// Dollars as a person writes them. What has no digit in it at all, such
/// as nothing, reads as zero.
///
/// A comma sets thousands apart and is taken only where it does. `5,00`
/// is five for one person and five hundred for another, and neither a cap
/// nor a price is the place to guess.
fn dollars(written: &str) -> Option<Finite> {
    let digits = |part: &str| part.chars().all(|sign| sign.is_ascii_digit());

    let written = written.trim();
    let written = written.strip_prefix('$').unwrap_or(written).trim_start();
    let (whole, part) = written.split_once('.').unwrap_or((written, ""));
    let mut groups = whole.split(',');
    let first = groups.next().unwrap_or_default();
    // `0,500` is half a dollar to whoever writes it.
    let thousands =
        !whole.contains(',') || ((1..=3).contains(&first.len()) && !first.starts_with('0'));
    let fits = digits(first)
        && digits(part)
        && thousands
        && groups.all(|group| group.len() == 3 && digits(group));
    if !fits {
        return None;
    }
    Finite::written(&format!("0{}.{part}0", whole.replace(',', "")))
}

/// What the next start of the engine will have for a setting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Next {
    /// The value, in the engine's words for a list.
    pub shown: Arc<str>,
    /// Where it will come from, in the engine's words.
    pub source: Arc<str>,
    /// The same, as far as the page goes by it.
    pub came: Came,
    /// The value, as a change would give it. `None` where the page has no
    /// such change.
    pub value: Option<Value>,
}

impl Next {
    /// What the next start has for a setting nobody changed for this run:
    /// what is in force.
    fn as_it_stands(entry: &Entry) -> Self {
        Self {
            shown: Arc::clone(&entry.shown),
            source: Arc::clone(&entry.source),
            came: entry.came,
            value: entry.stands.clone(),
        }
    }
}

impl Entry {
    /// The way back from the value in force, where there is one.
    ///
    /// The engine's own rule holds for it as for any change: where going
    /// back loosens something, the engine asks for its word first.
    #[must_use]
    pub fn back(&self) -> Option<Back> {
        match self.came {
            Came::ThisRun => self
                .next
                .as_ref()
                .is_some_and(|next| next.value.is_some())
                .then_some(Back::ToTheFile),
            Came::File => (self.resets && self.saves).then_some(Back::ToTheDefault),
            Came::Default | Came::Elsewhere => None,
        }
    }
}

/// The settings under one heading, in the engine's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group<'a> {
    /// The heading.
    pub heading: &'a str,
    /// Its settings.
    pub entries: Vec<&'a Entry>,
}

/// `entries` under their headings. The headings come in the order the
/// engine first names each, and the settings of one stay in its order.
#[must_use]
pub fn grouped(entries: &[Entry]) -> Vec<Group<'_>> {
    let mut groups: Vec<Group<'_>> = Vec::new();
    for entry in entries {
        match groups
            .iter_mut()
            .find(|group| group.heading == &*entry.group)
        {
            Some(group) => group.entries.push(entry),
            None => groups.push(Group {
                heading: &entry.group,
                entries: vec![entry],
            }),
        }
    }
    groups
}

/// Whether the keeper has said what it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Listing {
    /// It was asked and has not answered yet.
    #[default]
    Waiting,
    /// It answered.
    Listed,
}

/// How long a change is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// It was written to the setup file.
    Saved,
    /// It holds for as long as this engine runs.
    ThisRun,
    /// The engine named a way this build does not know.
    Other,
}

/// Who asked for a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// The person.
    Person,
    /// The model, through a tool.
    Model,
    /// The program that runs the engine: this app.
    Program,
    /// The setup file, which was edited while the engine ran. Nobody
    /// knows by whom.
    File,
    /// The engine named a caller this build does not know.
    Other,
}

/// What a key held before a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Was {
    /// Nothing set it.
    Unset,
    /// This value.
    Value(Arc<str>),
    /// Not known: the change was announced before the list it changed
    /// was here.
    Unknown,
}

/// One key of one change the keeper announced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// When the app heard of it, in seconds since 1970.
    pub at: u64,
    /// The key.
    pub key: Arc<str>,
    /// What it held before.
    pub was: Was,
    /// What it holds now. `None` when the key was taken out, so that its
    /// default applies again.
    pub now: Option<Arc<str>>,
    /// How long the change is kept.
    pub kept: Kept,
    /// Who asked for it.
    pub by: By,
}

/// A setting the file was changed to loosen, which the engine did not take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotTaken {
    /// The key.
    pub key: Arc<str>,
    /// What the engine says taking it would mean, a sentence for each
    /// thing it loosens.
    pub means: Arc<[Arc<str>]>,
}

/// What the engine found in an edited setup file that does not count yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// The file could not be used, so nothing of it counts. Why, in the
    /// engine's words.
    Unusable(Arc<str>),
    /// The file was read. What it changed that counts at once is among
    /// the changes of the run, and the rest is here.
    Waiting {
        /// What loosens something. The engine does not know who edited
        /// the file, so it keeps what it has.
        loosens: Arc<[NotTaken]>,
        /// The keys that nothing takes while the engine runs.
        later: Arc<[Arc<str>]>,
    },
}

/// The last edit to the setup file of which something does not count yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileNews {
    /// When the app heard of it, in seconds since 1970.
    pub at: u64,
    /// What was found.
    pub found: Found,
}

/// The settings as the window draws them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsView {
    /// Whether the keeper has answered.
    pub listing: Listing,
    /// The keeper's count of the changes it has made.
    pub revision: u64,
    /// The setup file the engine was started from and whose it is, if it
    /// was started from one.
    pub source: Option<Candidate>,
    /// The file the keeper writes a saved change to, if it has one. The
    /// app names one to the engine only when the file is the app's own.
    pub saves_to: Option<PathBuf>,
    /// The engine's settings, in the order its keeper lists them.
    pub entries: Arc<[Entry]>,
    /// The changes announced in this run, oldest first.
    pub record: Arc<[Change]>,
    /// What an edit to the setup file brought that does not count yet.
    pub file_news: Option<FileNews>,
    /// The change the person last asked for on the page, and what became
    /// of it.
    pub asked: Option<Asked>,
}

impl FileNews {
    /// Whether there is anything to tell. A file whose every change counts
    /// already has nothing.
    #[must_use]
    fn says_something(&self) -> bool {
        match &self.found {
            Found::Unusable(_) => true,
            Found::Waiting { loosens, later } => !loosens.is_empty() || !later.is_empty(),
        }
    }
}

impl SettingsView {
    /// Whether the setup has a cap on the ChatGPT sign-in that the next
    /// engine starts with. One that was set for now does not count: a new
    /// engine reads the file, which doesn't have it.
    #[must_use]
    pub fn keeps_the_sign_in(&self) -> bool {
        self.entries
            .iter()
            .find(|entry| *entry.key == *SIGN_IN_CAP)
            .is_some_and(|entry| entry.value.is_some() && entry.next.is_none())
    }

    /// The effort the setup sets for `provider`, as the engine holds it
    /// now. `None` when the engine lists no effort for it, and
    /// `Some(None)` when it does and nothing sets it.
    #[must_use]
    pub fn effort_of(&self, provider: &str) -> Option<Effort> {
        let entry = self.entries.iter().find(|entry| {
            entry.provider.as_deref() == Some(provider)
                && entry.path.last().is_some_and(|field| field == EFFORT)
        })?;
        Some(
            entry
                .value
                .as_deref()
                .and_then(|value| ReasoningEffort::from_name(value.trim_matches('"'))),
        )
    }
}

/// Something the keeper said, or the person asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The person asked for a setting to be changed.
    Wanted {
        /// The setting.
        key: Arc<str>,
        /// The new value, as the person typed it.
        written: Arc<str>,
        /// How long to keep it.
        keep: Keep,
    },
    /// The person asked for a setting to go back: [`Entry::back`].
    Back {
        /// The setting.
        key: Arc<str>,
    },
    /// The person typed this for the word of the change that is held.
    Typed(ForEyes<Arc<str>>),
    /// The person left the change as it is, or the page it was on is
    /// gone.
    LeftAlone,
    /// The keeper answered the change that was asked for.
    Answered {
        /// Which change it answers, by the number the change was asked
        /// under.
        ask: u64,
        /// What the keeper said, or that it said nothing.
        outcome: Outcome,
    },
    /// Its list of settings.
    Listed {
        /// The keeper's revision of the list.
        revision: u64,
        /// The file it writes a saved change to.
        file: Option<PathBuf>,
        /// The settings, in the keeper's order.
        entries: Vec<Entry>,
    },
    /// A change it made.
    Changed {
        /// When the app heard of it, in seconds since 1970.
        at: u64,
        /// The keeper's revision with the change in it.
        revision: u64,
        /// The keys that changed, each with its new value, or `None` for
        /// a key that was taken out.
        changes: Vec<(Arc<str>, Option<Arc<str>>)>,
        /// How long the change is kept.
        kept: Kept,
        /// Who asked for it.
        by: By,
    },
    /// It read the setup file again, because someone edited it.
    FileRead(FileNews),
}

/// What the actor does about an event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Ask the keeper for its list.
    Read,
    /// Ask the keeper to change a setting, as the person.
    Change {
        /// The number this change is asked under. Its answer comes back
        /// with it, so an answer is never taken for another change's.
        ask: u64,
        /// The setting's key in parts.
        path: Arc<[String]>,
        /// Its new value.
        value: Value,
        /// How long to keep it.
        keep: Keep,
    },
    /// Hand the keeper what the person typed for the word of a held
    /// change. The keeper compares it. The app does not.
    Confirm {
        /// The number the answer comes back under.
        ask: u64,
        /// The keeper's name for the held change.
        ticket: SettingsTicket,
        /// What the person typed, as they typed it.
        typed: ForEyes<Arc<str>>,
    },
    /// Give a held change back to the keeper: nobody will type its word.
    Withdraw(SettingsTicket),
}

/// What the engine holds, as far as the keeper has said.
#[derive(Clone, Debug, Default)]
pub struct SettingsState {
    listing: Listing,
    revision: u64,
    source: Option<Candidate>,
    saves_to: Option<PathBuf>,
    /// In the keeper's order.
    entries: Vec<Entry>,
    /// What each setting had before it was changed for this run, by its
    /// key, which is what the next start has.
    before: BTreeMap<Arc<str>, Next>,
    record: VecDeque<Change>,
    file_news: Option<FileNews>,
    asked: Option<Asked>,
    /// How many changes the keeper was asked for. The last one's number
    /// is the one an answer has to carry.
    asks: u64,
    /// Whether what the keeper was asked last is the word for a held
    /// change. Its refusal then spends the change.
    confirming: bool,
    /// Whether the person left the page while the keeper had not answered
    /// the last question. A change it then holds is for nobody.
    left: bool,
    /// A change the last incarnation of the actor left held, to give
    /// back as this one starts.
    give_back: Option<SettingsTicket>,
}

impl SettingsState {
    /// The state of an engine that was started from `source`, before its
    /// keeper has said anything.
    #[must_use]
    pub fn of(source: Option<Candidate>) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    /// Goes on from what another incarnation of the actor published: the
    /// record of changes is the run's, not one incarnation's.
    #[must_use]
    pub fn after(mut self, published: &SettingsView) -> Self {
        self.record = published.record.iter().cloned().collect();
        self.file_news.clone_from(&published.file_news);
        self.before = before(&published.entries).collect();
        // The answer to a change that was waiting went to the incarnation
        // that asked, which is gone.
        //
        // A change that waited for the person's word is given back: the
        // page that showed the word belongs to what the last incarnation
        // published, and nobody is to type a word for a change they can
        // no longer see as it was asked.
        self.asked = published.asked.clone().map(|asked| Asked {
            standing: match asked.standing {
                Standing::Asking => Standing::Unknown,
                Standing::Held(held) => {
                    self.give_back = Some(held.ticket);
                    Standing::Refused(Arc::from(GIVEN_BACK))
                }
                other => other,
            },
            ..asked
        });
        self
    }

    /// The change the last incarnation of the actor left held, which the
    /// actor gives back to the keeper as it starts.
    #[must_use]
    pub fn left_held(&self) -> Option<SettingsTicket> {
        self.give_back.clone()
    }

    /// Takes in what the keeper said or the person asked for.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Wanted { key, written, keep } => self.wanted(key, &written, keep),
            Event::Back { key } => self.goes_back(key),
            Event::Typed(typed) => self.typed(typed),
            Event::LeftAlone => self.left_alone(),
            Event::Answered { ask, outcome } => self.answered(ask, outcome),
            Event::Listed {
                revision,
                file,
                entries,
            } => {
                // A list that was on its way while a newer change arrived
                // says less than what is already held.
                if self.listing == Listing::Listed && revision < self.revision {
                    return Vec::new();
                }
                self.listing = Listing::Listed;
                self.revision = revision;
                self.saves_to = file;
                self.list(entries);
                Vec::new()
            }
            Event::Changed {
                at,
                revision,
                changes,
                kept,
                by,
            } => self.changed(at, revision, changes, kept, by),
            Event::FileRead(news) => {
                self.file_news = Some(news).filter(FileNews::says_something);
                // What the next start will have may be another value now,
                // and no change is announced for that.
                vec![Effect::Read]
            }
        }
    }

    /// Takes in the keeper's list, and says of each setting what the keeper
    /// does not: whether a change can be saved, and what the file has for one
    /// that was changed for this run.
    ///
    /// The keeper says what the file has where it was told of the file. The
    /// `acton-ai` command's it is not told of, and there it is what the
    /// setting had before the change.
    fn list(&mut self, entries: Vec<Entry>) {
        let saves = self.saves_to.is_some();
        self.before.extend(before(&entries));
        self.entries = entries
            .into_iter()
            .map(|entry| {
                let changed = entry.came == Came::ThisRun && setup::handed_on(&entry.path);
                let had = self.before.get(&entry.key).filter(|_| changed && !saves);
                let next = had
                    .filter(|had| had.shown != entry.shown)
                    .cloned()
                    .or_else(|| entry.next.clone());
                Entry {
                    like_the_file: changed && next.is_none() && (saves || had.is_some()),
                    saves,
                    next,
                    ..entry
                }
            })
            .collect();
    }

    /// What the setting under `key` holds, as a setup file writes it.
    #[must_use]
    pub fn value(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|entry| &*entry.key == key)?
            .value
            .as_deref()
    }

    /// The person asked for `key` to be `written`.
    ///
    /// What can be told here without the keeper is told here: that the
    /// setting is not one the page can change, that what was typed is not
    /// a number or is outside the range the engine lists for it, that
    /// there is no file to save to. Everything else is the keeper's to
    /// judge.
    fn wanted(&mut self, key: Arc<str>, written: &str, keep: Keep) -> Vec<Effect> {
        let judged = self.judge(&key, written, keep);
        self.ask(key, keep, judged)
    }

    /// The person asked for `key` to go back.
    fn goes_back(&mut self, key: Arc<str>) -> Vec<Effect> {
        let found = self.entries.iter().find(|entry| entry.key == key);
        let way = found.and_then(|entry| {
            let (value, keep) = match entry.back()? {
                Back::ToTheFile => (entry.next.as_ref()?.value.clone()?, Keep::ThisRun),
                Back::ToTheDefault => (Value::Unset, Keep::Saved),
            };
            Some((Arc::clone(&entry.path), value, keep))
        });
        // The page offers the way back only where there is one. It may be
        // gone by the time the person's click is here.
        let Some((path, value, keep)) = way else {
            return Vec::new();
        };
        self.ask(key, keep, Ok((path, value)))
    }

    /// Asks the keeper for the change that was `judged`, or says why not.
    fn ask(
        &mut self,
        key: Arc<str>,
        keep: Keep,
        judged: Result<(Arc<[String]>, Value), String>,
    ) -> Vec<Effect> {
        // One at a time, so the line under the setting is about one
        // change.
        if self.waits() {
            return Vec::new();
        }
        // The keeper holds one change at a time. Another change means
        // nobody will type the word for the one it holds.
        let mut effects = self
            .held()
            .map(Effect::Withdraw)
            .into_iter()
            .collect::<Vec<_>>();
        let standing = match judged {
            Ok((path, value)) => {
                effects.push(Effect::Change {
                    ask: self.next_ask(false),
                    path,
                    value,
                    keep,
                });
                Standing::Asking
            }
            Err(why) => Standing::Refused(Arc::from(why)),
        };
        self.asked = Some(Asked {
            key,
            keep,
            standing,
        });
        effects
    }

    /// Whether the keeper has something of the page's and has not
    /// answered.
    fn waits(&self) -> bool {
        self.asked
            .as_ref()
            .is_some_and(|asked| asked.standing == Standing::Asking)
    }

    /// The ticket of the change the keeper holds for the page, if it
    /// holds one.
    fn held(&self) -> Option<SettingsTicket> {
        match &self.asked.as_ref()?.standing {
            Standing::Held(held) => Some(held.ticket.clone()),
            _ => None,
        }
    }

    /// The number the next question to the keeper goes under.
    fn next_ask(&mut self, confirming: bool) -> u64 {
        self.asks += 1;
        self.confirming = confirming;
        self.left = false;
        self.asks
    }

    /// The person typed `typed` for the word of the held change. It goes
    /// to the keeper as it is: the keeper compares it, and a word that is
    /// compared anywhere else would be a second door.
    ///
    /// Nothing typed is nothing sent. Enter in the field for the value
    /// can bring the word's field up under the same key press, and the
    /// keeper would take an empty word for a wrong one and drop the
    /// change. Whether anything was typed is all that is looked at.
    fn typed(&mut self, typed: ForEyes<Arc<str>>) -> Vec<Effect> {
        if typed.shown().is_empty() {
            return Vec::new();
        }
        let Some(ticket) = self.held() else {
            return Vec::new();
        };
        let ask = self.next_ask(true);
        if let Some(asked) = self.asked.as_mut() {
            asked.standing = Standing::Asking;
        }
        vec![Effect::Confirm { ask, ticket, typed }]
    }

    /// The person left the change as it is, or the page is gone. A change
    /// the keeper holds is given back. One it has not answered yet is
    /// still read when the answer comes, and given back if the keeper
    /// turns out to hold it: nobody is there to type its word.
    fn left_alone(&mut self) -> Vec<Effect> {
        self.left = self.waits();
        let held = self.held();
        if held.is_some() {
            self.asked = None;
        }
        held.map(Effect::Withdraw).into_iter().collect()
    }

    /// The keeper answered the question that went out under `ask`, or
    /// said nothing in the time it had.
    fn answered(&mut self, ask: u64, outcome: Outcome) -> Vec<Effect> {
        let awaited = ask == self.asks && self.waits();
        let Some(asked) = self.asked.as_mut().filter(|_| awaited) else {
            // An answer nobody waits for is not about what is shown. A
            // change that is held for nobody is given back.
            return match outcome {
                Outcome::Held(held) => vec![Effect::Withdraw(held.ticket)],
                _ => Vec::new(),
            };
        };
        let confirming = std::mem::take(&mut self.confirming);
        let outcome = match outcome {
            Outcome::Held(held) if std::mem::take(&mut self.left) => {
                self.asked = None;
                return vec![Effect::Withdraw(held.ticket)];
            }
            outcome => outcome,
        };
        asked.standing = match outcome {
            Outcome::Changed { note } => Standing::Made { note },
            // The keeper drops a held change with a word that is not its
            // word, so the word cannot be typed again for it.
            Outcome::Refused(why) if confirming => {
                Standing::Refused(Arc::from(format!("{why} {ASK_AGAIN}")))
            }
            Outcome::Refused(why) => Standing::Refused(why),
            Outcome::Held(held) => Standing::Held(held),
            Outcome::Other => Standing::Refused(Arc::from(NOT_UNDERSTOOD)),
            Outcome::Unanswered => Standing::Unknown,
        };
        Vec::new()
    }

    fn judge(
        &self,
        key: &str,
        written: &str,
        keep: Keep,
    ) -> Result<(Arc<[String]>, Value), String> {
        let entry = self
            .entries
            .iter()
            .find(|entry| &*entry.key == key)
            .ok_or("The engine does not list this setting any more.")?;
        if keep == Keep::Saved && self.saves_to.is_none() {
            return Err("There is no file of the app's own to save to.".to_owned());
        }
        if keep == Keep::ThisRun && !entry.at_once && entry.takes != Takes::Other {
            return Err(READ_AT_A_START.to_owned());
        }
        match &entry.takes {
            Takes::Other => Err("This setting is not changed here.".to_owned()),
            Takes::OneOf(choices) => choices
                .iter()
                .find(|choice| &*choice.word == written.trim())
                .map(|choice| (Arc::clone(&entry.path), choice.value.clone()))
                .ok_or_else(|| {
                    let words: Vec<&str> = choices.iter().map(|choice| &*choice.word).collect();
                    format!(
                        "\"{}\" is not what it takes here: {}.",
                        written.trim(),
                        words.join(" or ")
                    )
                }),
            Takes::Whole { least, most } => {
                let number = whole_number(written).ok_or_else(|| {
                    format!(
                        "\"{}\" is not a whole number. It takes one from {least} to {most}.",
                        written.trim()
                    )
                })?;
                if (*least..=*most).contains(&number) {
                    Ok((Arc::clone(&entry.path), Value::Whole(number)))
                } else {
                    Err(format!(
                        "{number} is outside what it takes: a whole number from {least} to {most}."
                    ))
                }
            }
            Takes::Tokens => whole_tokens(written)
                .map(|tokens| (Arc::clone(&entry.path), Value::Whole(tokens)))
                .ok_or_else(|| {
                    format!(
                        "\"{}\" is not a whole number of tokens above zero.",
                        written.trim()
                    )
                }),
            Takes::Dollars => dollar_amount(written)
                .map(|amount| (Arc::clone(&entry.path), Value::Number(amount)))
                .ok_or_else(|| {
                    format!(
                        "\"{}\" is not an amount in dollars above zero, such as 5 or 12.50.",
                        written.trim()
                    )
                }),
            Takes::Price => {
                Price::written(written).map(|price| (Arc::clone(&entry.path), Value::Price(price)))
            }
            Takes::Number { least, most } => {
                let number = Finite::written(written).ok_or_else(|| {
                    format!(
                        "\"{}\" is not a number. It takes one from {least} to {most}.",
                        written.trim()
                    )
                })?;
                if number.within(*least, *most) {
                    Ok((Arc::clone(&entry.path), Value::Number(number)))
                } else {
                    Err(format!(
                        "{number} is outside what it takes: a number from {least} to {most}."
                    ))
                }
            }
        }
    }

    fn changed(
        &mut self,
        at: u64,
        revision: u64,
        changes: Vec<(Arc<str>, Option<Arc<str>>)>,
        kept: Kept,
        by: By,
    ) -> Vec<Effect> {
        let listed = self.listing == Listing::Listed;
        // Whether the list in hand does not have this change yet.
        let ahead = listed && revision > self.revision;
        // What a key held before is known only when this is the change
        // that follows the list in hand.
        let next = listed && revision == self.revision.saturating_add(1);
        for (key, now) in changes {
            // A key the keeper does not list is not patched in: what it
            // held is not known, and the keeper's next list says whether
            // it is a setting at all.
            let was = match self.entries.iter_mut().find(|entry| entry.key == key) {
                Some(entry) if next => {
                    let was = entry.value.take().map_or(Was::Unset, Was::Value);
                    // Kept so that a change right behind this one says
                    // what it replaced. How the value reads in the list
                    // is the keeper's to say, and its list is on its way.
                    entry.value.clone_from(&now);
                    was
                }
                _ => Was::Unknown,
            };
            if self.record.len() == RECORD_MAX {
                self.record.pop_front();
            }
            self.record.push_back(Change {
                at,
                key,
                was,
                now,
                kept,
                by,
            });
        }
        if next {
            self.revision = revision;
        }
        // A list is on its way to an actor that is still waiting. Any
        // other gets the keeper's own list after a change: only the
        // keeper knows how each setting reads now, where its value comes
        // from and what else the change touched.
        if ahead {
            vec![Effect::Read]
        } else {
            Vec::new()
        }
    }

    /// The settings as the window draws them.
    #[must_use]
    pub fn view(&self) -> SettingsView {
        SettingsView {
            listing: self.listing,
            revision: self.revision,
            source: self.source.clone(),
            saves_to: self.saves_to.clone(),
            entries: self.entries.iter().cloned().collect(),
            record: self.record.iter().cloned().collect(),
            file_news: self.file_news.clone(),
            asked: self.asked.clone(),
        }
    }
}

/// What the next start has for each of `entries`, as far as they say it: what
/// is in force, where nobody changed it for this run.
fn before(entries: &[Entry]) -> impl Iterator<Item = (Arc<str>, Next)> + '_ {
    entries.iter().filter_map(|entry| {
        let had = match (&entry.next, entry.came) {
            (_, Came::ThisRun) if entry.like_the_file => Next::as_it_stands(entry),
            (next, Came::ThisRun) => next.clone()?,
            _ => Next::as_it_stands(entry),
        };
        Some((Arc::clone(&entry.key), had))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::Origin;

    fn entry(key: &str, value: &str) -> Entry {
        Entry {
            key: Arc::from(key),
            value: Some(Arc::from(value)),
            ..Entry::default()
        }
    }

    /// A setting nothing sets: the keeper lists it all the same.
    fn unset(key: &str) -> Entry {
        Entry {
            key: Arc::from(key),
            ..Entry::default()
        }
    }

    fn under(group: &str, key: &str) -> Entry {
        Entry {
            group: Arc::from(group),
            ..unset(key)
        }
    }

    fn listed(revision: u64, entries: &[(&str, &str)]) -> Event {
        Event::Listed {
            revision,
            file: None,
            entries: entries
                .iter()
                .map(|(key, value)| entry(key, value))
                .collect(),
        }
    }

    fn changed(revision: u64, changes: &[(&str, Option<&str>)]) -> Event {
        Event::Changed {
            at: 1_000,
            revision,
            changes: changes
                .iter()
                .map(|(key, value)| (Arc::from(*key), value.map(Arc::from)))
                .collect(),
            kept: Kept::ThisRun,
            by: By::Person,
        }
    }

    const TWO: &[(&str, &str)] = &[
        ("default_provider", "\"local\""),
        ("providers.local.temperature", "0.7"),
    ];

    #[test]
    fn an_edited_file_is_told_until_an_edit_that_counts_whole() {
        let mut state = SettingsState::default();
        let news = |found| FileNews { at: 5, found };
        let broken = news(Found::Unusable(Arc::from("it is not text")));

        // The list is asked for again: the next start may differ now.
        assert_eq!(state.apply(Event::FileRead(broken.clone())), [Effect::Read]);
        assert_eq!(state.view().file_news, Some(broken));

        let waits = news(Found::Waiting {
            loosens: Arc::from([]),
            later: Arc::from([Arc::from("mcp_servers.files.command")]),
        });
        state.apply(Event::FileRead(waits.clone()));
        assert_eq!(state.view().file_news, Some(waits.clone()));

        // An actor that is started again still tells it.
        let again = SettingsState::default().after(&state.view());
        assert_eq!(again.view().file_news, Some(waits));

        state.apply(Event::FileRead(news(Found::Waiting {
            loosens: Arc::from([]),
            later: Arc::from([]),
        })));
        assert_eq!(state.view().file_news, None);
    }

    #[test]
    fn the_effort_a_provider_has_is_read_from_the_list() {
        let mut state = SettingsState::default();
        let of = |provider: &str, path: &[&str], entry: Entry| Entry {
            provider: Some(Arc::from(provider)),
            path: path.iter().map(|part| (*part).to_owned()).collect(),
            ..entry
        };
        let entries = vec![
            of(
                "local",
                &["providers", "local", EFFORT],
                entry("providers.local.reasoning_effort", "\"xhigh\""),
            ),
            // A further model has an effort of its own.
            of(
                "local/big",
                &["providers", "local", "models", "big", EFFORT],
                entry("providers.local.models.big.reasoning_effort", "\"low\""),
            ),
            of(
                "box",
                &["providers", "box", EFFORT],
                unset("providers.box.reasoning_effort"),
            ),
        ];
        state.apply(Event::Listed {
            revision: 0,
            file: None,
            entries,
        });

        let view = state.view();
        assert_eq!(view.effort_of("local"), Some(Some(ReasoningEffort::XHigh)));
        assert_eq!(
            view.effort_of("local/big"),
            Some(Some(ReasoningEffort::Low))
        );
        assert_eq!(view.effort_of("box"), Some(None));
        assert_eq!(view.effort_of("plan"), None);
    }

    #[test]
    fn nothing_is_listed_until_the_keeper_has_answered() {
        let source = Candidate {
            origin: Origin::Own,
            file: PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml"),
        };
        let mut state = SettingsState::of(Some(source.clone()));

        let before = state.view();
        assert_eq!(before.listing, Listing::Waiting);
        assert!(before.entries.is_empty());
        // Where the setup came from is the app's to say, and is there
        // from the start.
        assert_eq!(before.source, Some(source));

        assert!(state.apply(listed(0, TWO)).is_empty());
        let after = state.view();
        assert_eq!(after.listing, Listing::Listed);
        assert_eq!(after.revision, 0);
        assert_eq!(after.entries.len(), 2);
        assert!(after.record.is_empty());
    }

    #[test]
    fn a_change_is_recorded_with_what_the_key_held_and_the_list_is_asked_for_again() {
        let mut state = SettingsState::default();
        state.apply(listed(4, TWO));

        let effects = state.apply(changed(5, &[("providers.local.temperature", Some("0.2"))]));

        // The keeper's own list follows every change.
        assert_eq!(effects, [Effect::Read]);
        let view = state.view();
        assert_eq!(view.revision, 5);
        // What the key holds is kept at once, for the change that may
        // follow before the list is back.
        assert_eq!(view.entries[1], entry("providers.local.temperature", "0.2"));
        assert_eq!(
            view.record.as_ref(),
            [Change {
                at: 1_000,
                key: Arc::from("providers.local.temperature"),
                was: Was::Value(Arc::from("0.7")),
                now: Some(Arc::from("0.2")),
                kept: Kept::ThisRun,
                by: By::Person,
            }]
        );
    }

    #[test]
    fn a_setting_that_is_set_for_the_first_time_or_taken_out_says_so() {
        let mut state = SettingsState::default();
        state.apply(Event::Listed {
            revision: 0,
            file: None,
            entries: vec![
                entry("default_provider", "\"local\""),
                entry("providers.local.temperature", "0.7"),
                unset("providers.local.max_tokens"),
            ],
        });

        state.apply(changed(
            1,
            &[
                ("providers.local.max_tokens", Some("4096")),
                ("providers.local.temperature", None),
            ],
        ));

        let view = state.view();
        let keys: Vec<&str> = view.entries.iter().map(|entry| &*entry.key).collect();
        // The list stays the keeper's: nothing is added to it or taken
        // from it, and it stays in the keeper's order.
        assert_eq!(
            keys,
            [
                "default_provider",
                "providers.local.temperature",
                "providers.local.max_tokens"
            ]
        );
        assert_eq!(view.record[0].was, Was::Unset);
        assert_eq!(view.record[0].now.as_deref(), Some("4096"));
        assert_eq!(view.record[1].was, Was::Value(Arc::from("0.7")));
        assert_eq!(view.record[1].now, None);
        assert_eq!(view.entries[1].value, None);
    }

    #[test]
    fn a_key_the_keeper_does_not_list_is_recorded_without_a_guess() {
        let mut state = SettingsState::default();
        state.apply(listed(0, TWO));

        let effects = state.apply(changed(1, &[("providers.local.top_p", Some("0.9"))]));

        // The keeper's list says whether it is a setting. Nothing is
        // made up for it here.
        assert_eq!(effects, [Effect::Read]);
        let view = state.view();
        assert_eq!(view.entries.len(), 2);
        assert_eq!(view.record[0].was, Was::Unknown);
        assert_eq!(view.record[0].now.as_deref(), Some("0.9"));
    }

    #[test]
    fn two_changes_before_the_list_is_back_each_say_what_they_replaced() {
        let mut state = SettingsState::default();
        state.apply(listed(0, TWO));

        state.apply(changed(1, &[("providers.local.temperature", Some("0.2"))]));
        state.apply(changed(2, &[("providers.local.temperature", Some("0.4"))]));

        let view = state.view();
        assert_eq!(view.record[0].was, Was::Value(Arc::from("0.7")));
        assert_eq!(view.record[1].was, Was::Value(Arc::from("0.2")));
    }

    #[test]
    fn the_settings_stand_under_the_engines_headings_in_its_order() {
        let entries = [
            under("Model", "default_provider"),
            under("Model", "providers.local.temperature"),
            under("Safety", "sandbox.enabled"),
            under("Context", "context.auto_compact"),
            // A heading the engine comes back to keeps its place.
            under("Safety", "budget.total_usd"),
        ];

        let groups = grouped(&entries);

        let seen: Vec<(&str, Vec<&str>)> = groups
            .iter()
            .map(|group| {
                (
                    group.heading,
                    group.entries.iter().map(|entry| &*entry.key).collect(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "Model",
                    vec!["default_provider", "providers.local.temperature"]
                ),
                ("Safety", vec!["sandbox.enabled", "budget.total_usd"]),
                ("Context", vec!["context.auto_compact"]),
            ]
        );
        assert!(grouped(&[]).is_empty());
    }

    #[test]
    fn a_change_heard_before_its_list_is_recorded_without_a_guess() {
        // The change is announced through the broker and the list comes
        // straight back, so either can be first.
        let mut early = SettingsState::default();
        let effects = early.apply(changed(1, &[("providers.local.temperature", Some("0.2"))]));
        // A list is already on its way.
        assert!(effects.is_empty());
        assert_eq!(early.view().record[0].was, Was::Unknown);
        assert_eq!(early.view().listing, Listing::Waiting);

        // The list that already has the change in it, and then the change.
        let mut late = SettingsState::default();
        late.apply(listed(1, &[("providers.local.temperature", "0.2")]));
        let effects = late.apply(changed(1, &[("providers.local.temperature", Some("0.2"))]));
        assert!(effects.is_empty());
        let view = late.view();
        assert_eq!(view.record[0].was, Was::Unknown);
        assert_eq!(view.revision, 1);
        assert_eq!(view.entries.len(), 1);
    }

    #[test]
    fn a_change_that_skips_a_revision_leaves_the_list_to_the_keeper() {
        let mut state = SettingsState::default();
        state.apply(listed(1, TWO));

        let effects = state.apply(changed(3, &[("providers.local.temperature", Some("0.2"))]));

        assert_eq!(effects, [Effect::Read]);
        let view = state.view();
        // What is held is not patched with a change it may not follow.
        assert_eq!(view.revision, 1);
        assert_eq!(view.entries[1], entry("providers.local.temperature", "0.7"));
        assert_eq!(view.record[0].was, Was::Unknown);

        // The keeper's list settles it.
        state.apply(listed(3, &[("providers.local.temperature", "0.2")]));
        assert_eq!(state.view().revision, 3);
        assert_eq!(state.view().entries.len(), 1);
    }

    #[test]
    fn a_list_older_than_what_is_held_is_let_go() {
        let mut state = SettingsState::default();
        state.apply(listed(2, TWO));
        state.apply(changed(3, &[("providers.local.temperature", Some("0.2"))]));

        // Asked for before the change, answered after it was heard.
        state.apply(listed(2, TWO));

        let view = state.view();
        assert_eq!(view.revision, 3);
        assert_eq!(view.entries[1], entry("providers.local.temperature", "0.2"));
    }

    #[test]
    fn the_record_keeps_the_newest_changes_only() {
        let mut state = SettingsState::default();
        state.apply(listed(0, TWO));
        let turns = u64::try_from(RECORD_MAX).expect("a small number") + 5;
        for revision in 1..=turns {
            let value = revision.to_string();
            state.apply(changed(
                revision,
                &[("providers.local.max_tokens", Some(value.as_str()))],
            ));
        }

        let view = state.view();
        assert_eq!(view.record.len(), RECORD_MAX);
        assert_eq!(view.record[0].now.as_deref(), Some("6"));
        let last = turns.to_string();
        assert_eq!(
            view.record[RECORD_MAX - 1].now.as_deref(),
            Some(last.as_str())
        );
    }

    /// A list with one temperature the page can change, saved to `file`.
    fn with_a_temperature(file: Option<&str>) -> SettingsState {
        let number = |written| Finite::written(written).expect("a number");
        let mut state = SettingsState::default();
        state.apply(Event::Listed {
            revision: 0,
            file: file.map(PathBuf::from),
            entries: vec![
                Entry {
                    path: ["providers", "gpt-5.2", "temperature"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    takes: Takes::Number {
                        least: number("0"),
                        most: number("2"),
                    },
                    at_once: true,
                    ..entry("providers.gpt-5.2.temperature", "0.7")
                },
                entry("providers.gpt-5.2.model", "\"gpt-5.2\""),
            ],
        });
        state
    }

    fn wanted(key: &str, written: &str, keep: Keep) -> Event {
        Event::Wanted {
            key: Arc::from(key),
            written: Arc::from(written),
            keep,
        }
    }

    /// The keeper's answer to the change `state` asked for last.
    fn answered(state: &SettingsState, outcome: Outcome) -> Event {
        Event::Answered {
            ask: state.asks,
            outcome,
        }
    }

    fn standing(state: &SettingsState) -> Option<Standing> {
        state.view().asked.map(|asked| asked.standing)
    }

    const WARMTH: &str = "providers.gpt-5.2.temperature";

    #[test]
    fn a_change_the_person_asks_for_goes_to_the_keeper_by_the_keys_own_parts() {
        let mut state = with_a_temperature(None);

        let effects = state.apply(wanted(WARMTH, " 0.2 ", Keep::ThisRun));

        // The provider's name has a dot in it: the parts are the keeper's
        // own, and not read back out of the key as it is shown.
        assert_eq!(
            effects,
            vec![Effect::Change {
                ask: 1,
                path: ["providers", "gpt-5.2", "temperature"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                value: Value::Number(Finite::written("0.2").expect("a number")),
                keep: Keep::ThisRun,
            }]
        );
        assert_eq!(standing(&state), Some(Standing::Asking));
        // Nothing in the list is changed by asking.
        assert_eq!(
            state.view().entries[0].value.as_deref(),
            Some("0.7"),
            "the keeper says what a setting holds"
        );
    }

    #[test]
    fn the_keepers_answer_is_shown_under_the_setting() {
        let mut state = with_a_temperature(None);
        state.apply(wanted(WARMTH, "0.2", Keep::ThisRun));

        assert!(
            state
                .apply(answered(&state, Outcome::Changed { note: None }))
                .is_empty()
        );
        assert_eq!(standing(&state), Some(Standing::Made { note: None }));

        state.apply(wanted(WARMTH, "0.3", Keep::ThisRun));
        state.apply(answered(&state, Outcome::Refused(Arc::from("Not now."))));
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from("Not now.")))
        );
    }

    #[test]
    fn an_amount_in_dollars_is_read_the_way_a_person_writes_one() {
        let read = |written| dollar_amount(written).map(Finite::get);
        for (written, amount) in [
            ("5", 5.0),
            (" $5.00 ", 5.0),
            ("$ 5", 5.0),
            ("0.25", 0.25),
            (".5", 0.5),
            ("5.", 5.0),
            ("1,250.50", 1250.5),
            ("1,000,000", 1_000_000.0),
            ("0.000001", 0.000_001),
        ] {
            assert_eq!(read(written), Some(amount), "{written:?}");
        }
        for not_one in [
            "",
            " ",
            "$",
            ".",
            "0",
            "0.00",
            "-5",
            "+5",
            "5e3",
            "inf",
            "nan",
            "five",
            "5 dollars",
            "5,00",
            "0,500",
            "1250,50",
            "1,25",
            "1000,000",
            ",500",
            "5,",
            "1.2.3",
            "5.00,000",
            "1 000",
            "0.0000001",
            "$$5",
        ] {
            assert_eq!(read(not_one), None, "{not_one:?}");
        }
    }

    #[test]
    fn a_spend_cap_goes_to_the_keeper_as_an_amount_and_nothing_else_does() {
        const SPEND: &str = "budget.total_usd";
        let mut state = SettingsState::default();
        state.apply(Event::Listed {
            revision: 0,
            file: Some(PathBuf::from("/home/dana/own.toml")),
            entries: vec![Entry {
                path: ["budget", "total_usd"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                takes: Takes::Dollars,
                at_once: true,
                ..entry(SPEND, "5")
            }],
        });

        // Refused here, in a sentence, and not sent.
        assert!(state.apply(wanted(SPEND, "5,00", Keep::Saved)).is_empty());
        assert_eq!(
            state.view().asked.map(|asked| asked.standing),
            Some(Standing::Refused(Arc::from(
                "\"5,00\" is not an amount in dollars above zero, such as 5 or 12.50."
            )))
        );

        let sent = state.apply(wanted(SPEND, "$12.50", Keep::Saved));
        assert!(
            matches!(
                sent.as_slice(),
                [Effect::Change { value: Value::Number(amount), keep: Keep::Saved, .. }]
                    if amount.get().to_bits() == 12.5_f64.to_bits()
            ),
            "{sent:?}"
        );
    }

    #[test]
    fn a_price_is_two_amounts_and_the_one_that_is_not_is_named() {
        let price = |written: &str| Price::written(written).map(|price| price.to_string());
        for (written, is) in [
            ("3/15", "3/15"),
            (" $0.50 / $2 ", "0.5/2"),
            ("1,250/0", "1250/0"),
            ("0/0.0", "0/0"),
        ] {
            assert_eq!(price(written).as_deref(), Ok(is), "{written}");
        }

        for (written, of) in [
            ("", "input"),
            ("/", "input"),
            ("/15", "input"),
            ("3", "output"),
            ("3/", "output"),
            ("x/15", "input"),
            ("$/15", "input"),
            ("./15", "input"),
            ("3/-15", "output"),
            ("3/15/2", "output"),
            ("3/1,5", "output"),
            // The engine would count it as nothing.
            ("0.0000001/15", "input"),
        ] {
            let why = price(written).expect_err(written);
            assert!(why.contains(of), "{written}: {why}");
        }

        // Two fields come to the same one text, and it is read back into
        // the two.
        assert_eq!(Price::typed(" 3 ", "15"), "3/15");
        assert_eq!(Price::amounts("3/15"), ("3", "15"));
        assert_eq!(Price::amounts(""), ("", ""));
        // A slash typed in a field is no third amount.
        assert!(price(&Price::typed("3/4", "15")).is_err());
    }

    #[test]
    fn a_price_goes_to_the_keeper_as_two_amounts() {
        const PRICE: &str = "providers.local.pricing";
        let mut state = SettingsState::default();
        state.apply(Event::Listed {
            revision: 0,
            file: Some(PathBuf::from("/home/dana/own.toml")),
            entries: vec![Entry {
                path: ["providers", "local", "pricing"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                takes: Takes::Price,
                at_once: true,
                ..entry(PRICE, "1/2")
            }],
        });

        assert!(state.apply(wanted(PRICE, "3/", Keep::ThisRun)).is_empty());
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from(
                "A price has two amounts, and the one for output is missing."
            )))
        );

        let sent = state.apply(wanted(PRICE, "3/15", Keep::Saved));
        let [
            Effect::Change {
                value: Value::Price(price),
                keep: Keep::Saved,
                ..
            },
        ] = sent.as_slice()
        else {
            panic!("{sent:?}");
        };
        assert_eq!(price.to_string(), "3/15");
    }

    const CAP: &str = "budget.provider_tokens.local";

    /// A list with a cap in tokens the page can change.
    fn with_a_cap() -> SettingsState {
        let mut state = SettingsState::default();
        state.apply(Event::Listed {
            revision: 0,
            file: Some(PathBuf::from("/home/dana/own.toml")),
            entries: vec![Entry {
                path: ["budget", "provider_tokens", "local"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                takes: Takes::Tokens,
                at_once: true,
                ..entry(CAP, "100")
            }],
        });
        state
    }

    fn held() -> Held {
        Held::new(
            SettingsTicket::new(),
            "raise",
            &["The cap on local goes up.".to_owned()],
        )
    }

    /// A state whose change to the cap the keeper holds as `held`.
    fn holding(held: &Held) -> SettingsState {
        let mut state = with_a_cap();
        state.apply(wanted(CAP, "200", Keep::ThisRun));
        state.apply(answered(&state, Outcome::Held(held.clone())));
        state
    }

    fn typed(word: &str) -> Event {
        Event::Typed(ForEyes::new(Arc::from(word)))
    }

    #[test]
    fn a_count_of_tokens_is_read_the_way_a_person_writes_one() {
        assert_eq!(whole_tokens("2000000"), Some(2_000_000));
        assert_eq!(whole_tokens(" 2,000,000 "), Some(2_000_000));
        assert_eq!(whole_tokens("2_000_000"), Some(2_000_000));
        assert_eq!(whole_tokens("2 000 000"), Some(2_000_000));
        for not_one in ["", " ", "0", "-5", "1.5", "2e6", "many", "12k", "+3"] {
            assert_eq!(whole_tokens(not_one), None, "{not_one:?}");
        }
        // More than a setup file can hold.
        assert_eq!(whole_tokens("9223372036854775807"), Some(i64::MAX as u64));
        assert_eq!(whole_tokens("9223372036854775808"), None);
    }

    #[test]
    fn a_cap_takes_a_whole_number_of_tokens_and_nothing_else() {
        let mut state = with_a_cap();

        assert!(state.apply(wanted(CAP, "a lot", Keep::ThisRun)).is_empty());
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from(
                "\"a lot\" is not a whole number of tokens above zero."
            )))
        );

        let effects = state.apply(wanted(CAP, "2,000", Keep::Saved));
        assert!(
            matches!(
                effects.as_slice(),
                [Effect::Change {
                    value: Value::Whole(2000),
                    keep: Keep::Saved,
                    ..
                }]
            ),
            "{effects:?}"
        );
    }

    #[test]
    fn a_change_the_keeper_holds_waits_for_the_persons_word() {
        let held = held();
        let mut state = with_a_cap();
        state.apply(wanted(CAP, "200", Keep::ThisRun));

        let effects = state.apply(answered(&state, Outcome::Held(held.clone())));

        // Nothing is sent: the change waits, with the keeper's word and
        // sentences for the page to show.
        assert!(effects.is_empty());
        assert_eq!(standing(&state), Some(Standing::Held(held)));
        // The list is as it was.
        assert_eq!(state.view().entries[0].value.as_deref(), Some("100"));
    }

    #[test]
    fn what_the_person_types_goes_to_the_keeper_as_they_typed_it() {
        let held = held();
        let mut state = holding(&held);

        // Not the word, and with spaces around it. The app does not look.
        let effects = state.apply(typed(" Raise  "));

        assert_eq!(
            effects,
            vec![Effect::Confirm {
                ask: 2,
                ticket: held.ticket.clone(),
                typed: ForEyes::new(Arc::from(" Raise  ")),
            }]
        );
        assert_eq!(standing(&state), Some(Standing::Asking));

        // The keeper made it.
        state.apply(answered(&state, Outcome::Changed { note: None }));
        assert_eq!(standing(&state), Some(Standing::Made { note: None }));
    }

    #[test]
    fn a_word_the_keeper_refuses_spends_the_change_and_the_page_says_so() {
        let mut state = holding(&held());
        state.apply(typed("yes"));

        state.apply(answered(
            &state,
            Outcome::Refused(Arc::from("That is not the word. Nothing was changed.")),
        ));

        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from(
                "That is not the word. Nothing was changed. Ask for the change again if you \
                 still want it."
            )))
        );
        // The keeper dropped the change, so there is nothing to type a
        // word for and nothing to give back.
        assert!(state.apply(typed("raise")).is_empty());
        assert!(state.apply(Event::LeftAlone).is_empty());

        // A refusal of a change itself is the keeper's sentence alone.
        state.apply(wanted(CAP, "300", Keep::ThisRun));
        state.apply(answered(&state, Outcome::Refused(Arc::from("Not now."))));
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from("Not now.")))
        );
    }

    #[test]
    fn nothing_typed_is_nothing_sent_and_the_change_stays_held() {
        let held = held();
        let mut state = holding(&held);

        // Enter in the field for the value can reach the word's field too.
        assert!(state.apply(typed("")).is_empty());

        assert_eq!(standing(&state), Some(Standing::Held(held.clone())));
        // A space is something typed, and the keeper's to judge.
        assert_eq!(
            state.apply(typed(" ")),
            vec![Effect::Confirm {
                ask: 2,
                ticket: held.ticket.clone(),
                typed: ForEyes::new(Arc::from(" ")),
            }]
        );
    }

    const ROUNDS: &str = "defaults.max_tool_rounds";

    /// How many rounds of tools a turn may take, with this value from there.
    fn rounds(value: u64, came: Came) -> Entry {
        Entry {
            path: ["defaults", "max_tool_rounds"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            shown: Arc::from(format!("{value} a turn")),
            came,
            stands: Some(match came {
                Came::Default => Value::Unset,
                _ => Value::Whole(value),
            }),
            resets: true,
            takes: Takes::Whole {
                least: 1,
                most: 100,
            },
            at_once: true,
            ..entry(ROUNDS, &value.to_string())
        }
    }

    /// The keeper's list of one setting, as it has it with `file` for the
    /// app's own.
    fn one(revision: u64, file: Option<&str>, entry: Entry) -> Event {
        Event::Listed {
            revision,
            file: file.map(PathBuf::from),
            entries: vec![entry],
        }
    }

    fn back(key: &str) -> Event {
        Event::Back {
            key: Arc::from(key),
        }
    }

    /// The value and how it is kept, of the change `effects` ask for.
    fn asks_for(effects: &[Effect]) -> Option<(Value, Keep)> {
        effects.iter().find_map(|effect| match effect {
            Effect::Change { value, keep, .. } => Some((value.clone(), *keep)),
            _ => None,
        })
    }

    #[test]
    fn a_whole_number_is_held_to_the_range_the_engine_gives() {
        for (written, wanted) in [("40", Some(40)), (" 1_00 ", Some(100)), ("1", Some(1))] {
            let mut state = SettingsState::default();
            state.apply(one(0, None, rounds(20, Came::Default)));
            let effects = state.apply(wanted_change(ROUNDS, written));
            assert_eq!(
                asks_for(&effects),
                wanted.map(|number| (Value::Whole(number), Keep::ThisRun)),
                "{written}"
            );
        }
        for written in ["0", "101", "", "2.5", "many"] {
            let mut state = SettingsState::default();
            state.apply(one(0, None, rounds(20, Came::Default)));
            assert!(state.apply(wanted_change(ROUNDS, written)).is_empty());
            let Some(Standing::Refused(why)) = standing(&state) else {
                panic!("{written} was taken");
            };
            assert!(why.contains("from 1 to 100"), "{why}");
        }
    }

    fn wanted_change(key: &str, written: &str) -> Event {
        wanted(key, written, Keep::ThisRun)
    }

    #[test]
    fn what_is_read_as_a_chat_opens_is_changed_only_to_be_saved() {
        let date = Entry {
            path: ["defaults", "date_in_prompt"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            takes: Takes::OneOf(Arc::from([
                Choice {
                    word: Arc::from("on"),
                    value: Value::Switch(true),
                    means: Arc::default(),
                },
                Choice {
                    word: Arc::from("off"),
                    value: Value::Switch(false),
                    means: Arc::default(),
                },
            ])),
            ..entry("defaults.date_in_prompt", "true")
        };
        let mut state = SettingsState::default();
        state.apply(one(0, Some("/home/dana/own.toml"), date));

        assert!(
            state
                .apply(wanted_change("defaults.date_in_prompt", "off"))
                .is_empty()
        );
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from(READ_AT_A_START)))
        );

        let effects = state.apply(wanted("defaults.date_in_prompt", "off", Keep::Saved));
        assert_eq!(
            asks_for(&effects),
            Some((Value::Switch(false), Keep::Saved))
        );
    }

    #[test]
    fn a_change_for_now_goes_back_to_what_the_file_has() {
        // The keeper knows the app's own file, and says what it has.
        let next = Next {
            shown: Arc::from("20 a turn"),
            source: Arc::from("config file"),
            came: Came::File,
            value: Some(Value::Whole(20)),
        };
        let mut state = SettingsState::default();
        state.apply(one(
            0,
            Some("/home/dana/own.toml"),
            Entry {
                next: Some(next),
                ..rounds(40, Came::ThisRun)
            },
        ));
        assert_eq!(state.view().entries[0].back(), Some(Back::ToTheFile));
        assert_eq!(
            asks_for(&state.apply(back(ROUNDS))),
            Some((Value::Whole(20), Keep::ThisRun))
        );

        // It has the same now, and there is nothing left to go back to.
        state.apply(one(
            1,
            Some("/home/dana/own.toml"),
            rounds(20, Came::ThisRun),
        ));
        let entry = &state.view().entries[0];
        assert!(entry.like_the_file);
        assert_eq!(entry.back(), None);
    }

    #[test]
    fn a_change_for_now_goes_back_where_the_keeper_was_told_of_no_file() {
        for (came, wanted) in [
            (Came::File, Value::Whole(20)),
            (Came::Default, Value::Unset),
        ] {
            let mut state = SettingsState::default();
            state.apply(one(0, None, rounds(20, came)));
            state.apply(one(1, None, rounds(40, Came::ThisRun)));
            state.apply(one(2, None, rounds(60, Came::ThisRun)));

            // Two changes on, it is still what the file has.
            let entry = &state.view().entries[0];
            assert_eq!(
                entry.next.as_ref().map(|next| &*next.shown),
                Some("20 a turn")
            );
            assert_eq!(entry.back(), Some(Back::ToTheFile));

            // An actor that is started again knows it from what was shown.
            let mut again = SettingsState::default().after(&state.view());
            again.apply(one(3, None, rounds(60, Came::ThisRun)));
            for state in [&mut state, &mut again] {
                assert_eq!(
                    asks_for(&state.apply(back(ROUNDS))),
                    Some((wanted.clone(), Keep::ThisRun))
                );
            }
        }
    }

    #[test]
    fn a_value_of_the_apps_own_file_goes_back_to_the_default_by_being_taken_out() {
        let mut state = SettingsState::default();
        state.apply(one(0, Some("/home/dana/own.toml"), rounds(5, Came::File)));
        assert_eq!(state.view().entries[0].back(), Some(Back::ToTheDefault));
        assert_eq!(
            asks_for(&state.apply(back(ROUNDS))),
            Some((Value::Unset, Keep::Saved))
        );

        // Nothing is taken out of a file that is not the app's own.
        let mut state = SettingsState::default();
        state.apply(one(0, None, rounds(5, Came::File)));
        assert_eq!(state.view().entries[0].back(), None);
        assert!(state.apply(back(ROUNDS)).is_empty());
        assert_eq!(standing(&state), None);
    }

    #[test]
    fn a_value_is_read_the_way_a_setup_file_writes_it() {
        for (text, wanted) in [
            ("true", Some(Value::Switch(true))),
            ("false", Some(Value::Switch(false))),
            ("0", Some(Value::Whole(0))),
            ("40", Some(Value::Whole(40))),
            ("0.5", Finite::written("0.5").map(Value::Number)),
            ("\"ask\"", Some(Value::Word(Arc::from("ask")))),
            ("{ a = 1 }", None),
            ("\"a\\\"b\"", None),
        ] {
            assert_eq!(Value::in_a_file(text), wanted, "{text}");
        }
    }

    const APPROVAL: &str = "cli.approval";

    /// A list with the rule about changes, as the window takes it.
    fn with_the_rule() -> SettingsState {
        let choice = |word: &str| Choice {
            word: Arc::from(word),
            value: Value::Word(Arc::from(word)),
            means: Arc::default(),
        };
        let mut state = SettingsState::default();
        state.apply(Event::Listed {
            revision: 0,
            file: Some(PathBuf::from("/home/dana/own.toml")),
            entries: vec![Entry {
                path: ["cli", "approval"].into_iter().map(str::to_owned).collect(),
                takes: Takes::OneOf(Arc::from([choice("ask"), choice("deny")])),
                at_once: true,
                ..entry(APPROVAL, "\"ask\"")
            }],
        });
        state
    }

    #[test]
    fn a_setting_that_takes_one_of_a_few_words_takes_no_other() {
        let mut state = with_the_rule();

        let effects = state.apply(wanted(APPROVAL, "deny", Keep::ThisRun));
        assert!(
            matches!(
                &effects[..],
                [Effect::Change { value: Value::Word(word), keep: Keep::ThisRun, .. }]
                    if &**word == "deny"
            ),
            "{effects:?}"
        );
        state.apply(answered(&state, Outcome::Changed { note: None }));

        // The engine takes auto. The window does not, so it never asks.
        for not_taken in ["auto", "", "Deny", "refuse"] {
            assert!(
                state
                    .apply(wanted(APPROVAL, not_taken, Keep::ThisRun))
                    .is_empty(),
                "{not_taken:?} went to the keeper"
            );
            match standing(&state) {
                Some(Standing::Refused(why)) => {
                    assert!(why.contains("ask or deny"), "{why}");
                }
                other => panic!("{not_taken:?} was not refused on the page: {other:?}"),
            }
        }
    }

    #[test]
    fn a_word_typed_for_no_held_change_goes_nowhere() {
        let mut state = with_a_cap();
        assert!(state.apply(typed("raise")).is_empty());
        state.apply(wanted(CAP, "200", Keep::ThisRun));
        // The keeper has not answered: there is no word yet.
        assert!(state.apply(typed("raise")).is_empty());
        assert_eq!(standing(&state), Some(Standing::Asking));
    }

    #[test]
    fn a_held_change_the_person_leaves_is_given_back() {
        let held = held();
        let mut state = holding(&held);

        assert_eq!(
            state.apply(Event::LeftAlone),
            vec![Effect::Withdraw(held.ticket.clone())]
        );
        assert_eq!(standing(&state), None);
        // Once.
        assert!(state.apply(Event::LeftAlone).is_empty());
    }

    #[test]
    fn a_change_left_before_its_answer_is_given_back_if_it_turns_out_held() {
        let held = held();
        let mut state = with_a_cap();
        state.apply(wanted(CAP, "200", Keep::ThisRun));

        // The page closes while the keeper has the change.
        assert!(state.apply(Event::LeftAlone).is_empty());
        assert_eq!(standing(&state), Some(Standing::Asking));

        // It holds the change for nobody: the change goes back.
        assert_eq!(
            state.apply(answered(&state, Outcome::Held(held.clone()))),
            vec![Effect::Withdraw(held.ticket)]
        );
        assert_eq!(standing(&state), None);
    }

    #[test]
    fn a_change_made_after_the_page_was_left_is_still_said_to_be_made() {
        let mut state = with_a_cap();
        state.apply(wanted(CAP, "50", Keep::ThisRun));
        state.apply(Event::LeftAlone);

        state.apply(answered(&state, Outcome::Changed { note: None }));
        assert_eq!(standing(&state), Some(Standing::Made { note: None }));

        // The next change is asked by someone who is there again.
        let held = held();
        state.apply(wanted(CAP, "200", Keep::ThisRun));
        assert!(
            state
                .apply(answered(&state, Outcome::Held(held.clone())))
                .is_empty()
        );
        assert_eq!(standing(&state), Some(Standing::Held(held)));
    }

    #[test]
    fn an_answer_nobody_waits_for_gives_back_what_it_holds() {
        let held = held();
        let mut state = with_a_cap();
        state.apply(wanted(CAP, "200", Keep::ThisRun));
        state.apply(answered(&state, Outcome::Unanswered));

        // The answer to the same question, after its time was up.
        assert_eq!(
            state.apply(Event::Answered {
                ask: 1,
                outcome: Outcome::Held(held.clone()),
            }),
            vec![Effect::Withdraw(held.ticket)]
        );
        assert_eq!(standing(&state), Some(Standing::Unknown));
    }

    #[test]
    fn another_change_gives_back_the_one_that_is_held() {
        let held = held();
        let mut state = holding(&held);

        let effects = state.apply(wanted(CAP, "50", Keep::ThisRun));

        assert!(
            matches!(
                effects.as_slice(),
                [Effect::Withdraw(ticket), Effect::Change { ask: 2, value: Value::Whole(50), .. }]
                    if *ticket == held.ticket
            ),
            "{effects:?}"
        );
        assert_eq!(standing(&state), Some(Standing::Asking));
    }

    #[test]
    fn an_actor_that_starts_again_gives_back_a_change_that_was_held() {
        let held = held();
        let first = holding(&held);
        assert_eq!(first.left_held(), None);

        let second = SettingsState::default().after(&first.view());

        assert_eq!(second.left_held(), Some(held.ticket));
        assert_eq!(
            standing(&second),
            Some(Standing::Refused(Arc::from(GIVEN_BACK)))
        );
        assert!(GIVEN_BACK.starts_with("Nothing was changed."));
    }

    #[test]
    fn what_is_not_a_number_or_out_of_range_never_reaches_the_keeper() {
        let mut state = with_a_temperature(None);

        for (written, says) in [
            (
                "warm",
                "\"warm\" is not a number. It takes one from 0 to 2.",
            ),
            ("", "\"\" is not a number. It takes one from 0 to 2."),
            ("5", "5 is outside what it takes: a number from 0 to 2."),
            (
                "-0.1",
                "-0.1 is outside what it takes: a number from 0 to 2.",
            ),
        ] {
            assert!(
                state
                    .apply(wanted(WARMTH, written, Keep::ThisRun))
                    .is_empty(),
                "{written}"
            );
            assert_eq!(standing(&state), Some(Standing::Refused(Arc::from(says))));
        }
        // The ends of the range are in it.
        for written in ["0", "2"] {
            assert_eq!(
                state.apply(wanted(WARMTH, written, Keep::ThisRun)).len(),
                1,
                "{written}"
            );
            state.apply(answered(&state, Outcome::Changed { note: None }));
        }
    }

    #[test]
    fn a_setting_the_page_has_no_control_for_is_not_changed() {
        let mut state = with_a_temperature(None);

        assert!(
            state
                .apply(wanted("providers.gpt-5.2.model", "0.2", Keep::ThisRun))
                .is_empty()
        );
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from(
                "This setting is not changed here."
            )))
        );
        assert!(
            state
                .apply(wanted("cli.approval", "\"auto\"", Keep::ThisRun))
                .is_empty()
        );
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from(
                "The engine does not list this setting any more."
            )))
        );
    }

    #[test]
    fn a_change_is_saved_only_where_the_keeper_has_a_file_to_write() {
        let mut none = with_a_temperature(None);
        assert!(none.apply(wanted(WARMTH, "0.2", Keep::Saved)).is_empty());
        assert_eq!(
            standing(&none),
            Some(Standing::Refused(Arc::from(
                "There is no file of the app's own to save to."
            )))
        );

        let mut own = with_a_temperature(Some("/home/dana/own.toml"));
        let effects = own.apply(wanted(WARMTH, "0.2", Keep::Saved));
        assert!(
            matches!(
                effects.as_slice(),
                [Effect::Change {
                    keep: Keep::Saved,
                    ..
                }]
            ),
            "{effects:?}"
        );
    }

    #[test]
    fn one_change_is_asked_at_a_time_and_a_stray_answer_changes_nothing() {
        let mut state = with_a_temperature(None);

        // An answer nobody waits for.
        state.apply(answered(&state, Outcome::Changed { note: None }));
        assert_eq!(standing(&state), None);

        assert_eq!(state.apply(wanted(WARMTH, "0.2", Keep::ThisRun)).len(), 1);
        // A second is not sent while the first waits.
        assert!(state.apply(wanted(WARMTH, "0.9", Keep::ThisRun)).is_empty());
        assert_eq!(standing(&state), Some(Standing::Asking));
        state.apply(answered(&state, Outcome::Changed { note: None }));
        // A second answer is not about what is shown.
        state.apply(answered(&state, Outcome::Refused(Arc::from("Late."))));
        assert_eq!(standing(&state), Some(Standing::Made { note: None }));
    }

    #[test]
    fn a_change_the_keeper_never_answers_stops_waiting_and_says_so() {
        let mut state = with_a_temperature(None);
        state.apply(wanted(WARMTH, "0.2", Keep::ThisRun));

        state.apply(answered(&state, Outcome::Unanswered));

        // Not "refused": the keeper may have made it all the same.
        assert_eq!(standing(&state), Some(Standing::Unknown));
        assert!(NOT_KNOWN.contains("not known"));
        assert!(NOT_KNOWN.contains("Look at the value above"));

        // The page takes another change, under a number of its own.
        let again = state.apply(wanted(WARMTH, "0.3", Keep::ThisRun));
        assert!(
            matches!(again.as_slice(), [Effect::Change { ask: 2, .. }]),
            "{again:?}"
        );
        // An answer to the first, late, is not taken for the second's.
        state.apply(Event::Answered {
            ask: 1,
            outcome: Outcome::Changed { note: None },
        });
        assert_eq!(standing(&state), Some(Standing::Asking));
        state.apply(answered(&state, Outcome::Refused(Arc::from("Not now."))));
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from("Not now.")))
        );
    }

    #[test]
    fn an_actor_that_starts_again_does_not_go_on_waiting_for_an_answer() {
        let mut first = with_a_temperature(None);
        first.apply(wanted(WARMTH, "0.2", Keep::ThisRun));

        // The answer goes to the incarnation that asked.
        let second = SettingsState::default().after(&first.view());
        assert_eq!(standing(&second), Some(Standing::Unknown));

        // What was already said about a change is kept as it was.
        first.apply(answered(&first, Outcome::Changed { note: None }));
        let third = SettingsState::default().after(&first.view());
        assert_eq!(standing(&third), Some(Standing::Made { note: None }));
    }

    #[test]
    fn an_actor_that_starts_again_goes_on_with_the_runs_record() {
        let mut first = SettingsState::default();
        first.apply(listed(0, TWO));
        first.apply(changed(1, &[("providers.local.temperature", Some("0.2"))]));
        let published = first.view();

        let second = SettingsState::of(None).after(&published);

        let view = second.view();
        // The list is asked for afresh, and the record is kept.
        assert_eq!(view.listing, Listing::Waiting);
        assert!(view.entries.is_empty());
        assert_eq!(view.record, published.record);
    }
}
