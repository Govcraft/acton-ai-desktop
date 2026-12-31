//! What the engine runs on, in the chat window.
//!
//! The pane takes the place of the chat while it is open. It draws what
//! the settings actor last published: the engine's settings, a section for
//! each of the engine's own headings, then the app's sections: tools,
//! instructions, memory, and the file the engine was started from with the
//! changes made since it started. One section is shown at a time, and a
//! search looks through all the settings at once ([`super::sections`]).
//! The window holds which section is open and what is typed; the pane
//! keeps no state of its own.
//!
//! Every word about a setting is the engine's. The app adds one line of
//! its own to a setting the window does not go by: the model picked under
//! the message box, the rule the window asks by, the sandbox the tools
//! really have ([`here`]). The list would otherwise say something the
//! window does not do.

use std::path::Path;
use std::sync::Arc;

use acton_ai::instructions::InstructionsView;
use acton_ai::session::note::Dollars;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Hsla, SharedString, div, px, relative,
};

use super::facts::FactsPanel;
use super::format;
use super::guidance;
use super::page::{self, Behind, Page};
use super::remembered;
use super::reveal::Reveal;
use super::sections::{self, Family, Query, Section, families};
use super::window::ChatWindow;
use crate::caps::Caps;
use crate::chat::state::Answers;
use crate::instructions::Off as FilesOff;
use crate::memory::MemoryView;
use crate::models::{self, Running};
use crate::settings::{
    APPROVAL, Asked, Back, By, Came, Change, Choice, Entry, FileNews, Found, Held, Keep, Kept,
    Listing, NOT_KNOWN, Offer, Picked, Price, SIGN_IN_CAP, SettingsView, Standing, Takes, Was,
    back, grouped, here, offer,
};
use crate::setup::{Candidate, Origin};
use crate::skills::SkillsView;
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::{Tools, shown};

/// The page's name.
pub const NAME: &str = "Settings";

/// Everything the pane shows.
pub(super) struct Shown<'a> {
    /// The settings as the settings actor last published them.
    pub(super) view: &'a SettingsView,
    /// What has the keyboard while the pane is open.
    pub(super) focus: &'a FocusHandle,
    /// The person's home folder, for writing paths the way they do.
    pub(super) home: Option<&'a Path>,
    /// The time on the person's clock, in seconds since 1970.
    pub(super) now: u64,
    /// What the chat behind the pane is doing, while an answer arrives
    /// there.
    pub(super) chat: Option<Behind>,
    /// What answers the chat's next message.
    pub(super) answers: &'a Answers,
    /// The tools the model has in this chat.
    pub(super) tools: &'a Tools,
    /// The skills there are.
    pub(super) skills: &'a SkillsView,
    /// The `AGENTS.md` files and where each stands.
    pub(super) files: &'a InstructionsView,
    /// Why the chat uses no such file, where it does not.
    pub(super) files_off: Option<FilesOff>,
    /// The project's memory, as the chat was given it.
    pub(super) memory: &'a MemoryView,
    /// Where the person goes through it, where there is any to go through.
    pub(super) facts: Option<&'a Entity<FactsPanel>>,
    /// The person's own instructions, as the model has them.
    pub(super) own_instructions: Option<&'a str>,
    /// The setting the person is changing, by its key, and the field
    /// they type its new value in.
    pub(super) editing: Option<(&'a str, &'a Fields)>,
    /// The setting whose choices are open, by its key, where a setting
    /// takes one of a few words.
    pub(super) choosing: Option<&'a str>,
    /// The field for the word of a change the engine holds.
    pub(super) wording: Option<&'a Entity<InputState>>,
    /// Where the page is scrolled to, and what is to be brought into view.
    pub(super) reveal: &'a Reveal,
    /// Where the setup's caps in tokens stand in this run.
    pub(super) caps: &'a Caps,
    /// What was spent so far, where the engine can say.
    pub(super) spend: Option<Dollars>,
    /// The providers whose answers cost money and that have no price.
    pub(super) unpriced: &'a [String],
    /// What the engine was started with.
    pub(super) running: &'a Running,
    /// The field a setting is found by.
    pub(super) find: &'a Entity<InputState>,
    /// The section the person picked, where they picked one.
    pub(super) section: Option<&'a Section>,
    /// What they look for, while they look for something.
    pub(super) query: Option<Query>,
    /// The sections with something in them that is typed and not used, or
    /// that waits for the person.
    pub(super) unused: Vec<Section>,
}

/// The setup file the engine was started from, as the head names it.
#[must_use]
pub fn file_line(source: Option<&Candidate>, home: Option<&Path>) -> String {
    source.map_or_else(
        || "No setup file".to_owned(),
        |source| format::folder(&source.file, home),
    )
}

/// Whose the setup file is, and what the app does with it.
#[must_use]
pub const fn whose(source: Option<&Candidate>) -> &'static str {
    match source {
        None => "The engine was started without a setup file.",
        Some(Candidate {
            origin: Origin::Own,
            ..
        }) => {
            "The app's own file. While it is there, the file of the acton-ai command is not read."
        }
        Some(Candidate {
            origin: Origin::Shared,
            ..
        }) => "The file of the acton-ai command. The app reads it and never writes to it.",
        Some(Candidate {
            origin: Origin::Folder,
            ..
        }) => "A file that came with this folder.",
    }
}

/// How often the engine's settings have changed since it started, by its
/// keeper's count.
#[must_use]
pub fn revision_line(listing: Listing, revision: u64) -> String {
    match (listing, revision) {
        (Listing::Waiting, _) => "Asking the engine what it holds".to_owned(),
        (Listing::Listed, 0) => "Unchanged since the engine started".to_owned(),
        (Listing::Listed, 1) => "Changed once since the engine started".to_owned(),
        (Listing::Listed, times) => format!("Changed {times} times since the engine started"),
    }
}

/// What a change did to its key.
#[must_use]
pub fn change_values(change: &Change) -> String {
    match (&change.was, &change.now) {
        (Was::Value(was), Some(now)) => format!("was {was}, now {now}"),
        (Was::Unset, Some(now)) => format!("was not set, now {now}"),
        (Was::Unknown, Some(now)) => format!("now {now}"),
        (Was::Value(was), None) => format!("was {was}, taken out"),
        (Was::Unset | Was::Unknown, None) => "taken out".to_owned(),
    }
}

/// How long a change is kept, who asked for it and how long ago.
#[must_use]
pub fn change_meta(change: &Change, now_seconds: u64) -> String {
    let kept = match change.kept {
        Kept::Saved => "saved to the file",
        Kept::ThisRun => "for this run",
        Kept::Other => "kept in a way this version does not know",
    };
    let by = match change.by {
        By::Person => "by you",
        By::Model => "by the model",
        By::Program => "by the app",
        By::File => "by an edit to the file",
        By::Other => "by a caller this version does not know",
    };
    format!("{kept} · {by} · {}", format::since(change.at, now_seconds))
}

/// Where a setting's value came from, and what the next start will have
/// when that is something else: the engine's words for both.
///
/// A value of the setup file is said to be of `file`, by whose it is: there
/// can be two on the computer, the app's own and the `acton-ai` command's,
/// and the app reads one of them.
#[must_use]
pub fn came_from(entry: &Entry, file: Option<Origin>) -> String {
    let of = |came: Came, source: &str| match (came, file) {
        (Came::File, Some(Origin::Own)) => "the app's own file".to_owned(),
        (Came::File, Some(Origin::Shared)) => "the acton-ai command's file".to_owned(),
        _ => source.to_owned(),
    };
    let source = of(entry.came, &entry.source);
    match &entry.next {
        Some(next) => format!(
            "{source} · at the next start: {}, {}",
            next.shown,
            of(next.came, &next.source)
        ),
        // The rule about changes is read the window's way, so what the
        // engine holds can be written another way in the file.
        None if entry.like_the_file && *entry.key != *APPROVAL => {
            format!("{source}, the same as at the next start")
        }
        None => source,
    }
}

/// What the line of a setting that is read when a chat is opened says once a
/// change to it was saved: the chat that is open goes on without it.
#[must_use]
pub fn not_yet(entry: &Entry, record: &[Change]) -> Option<&'static str> {
    let saved = record
        .iter()
        .any(|change| change.key == entry.key && change.kept == Kept::Saved);
    (!entry.at_once && saved).then_some(
        "The chats that are open go on with what they started with. This counts in the next chat \
         you open while nothing is at work and no results wait, and from the app's next start.",
    )
}

/// The button for the way back from a setting's value. A cap and a price
/// have no default: without one there is none.
#[must_use]
pub const fn back_label(entry: &Entry, back: Back) -> &'static str {
    match (back, &entry.takes) {
        (Back::ToWhatItWas, _) => "Back to what it was",
        (Back::ToTheDefault, Takes::Tokens | Takes::Dollars) => "Take the cap away",
        (Back::ToTheDefault, Takes::Price) => "Take the price away",
        (Back::ToTheDefault, _) => "Back to the default",
    }
}

/// What a setting is called: the engine's name for it, and the provider it
/// belongs to when it is one of a provider's.
#[must_use]
pub fn called(entry: &Entry) -> String {
    entry.provider.as_ref().map_or_else(
        || entry.name.to_string(),
        |provider| format!("{} · {provider}", entry.name),
    )
}

/// `name` as it stands at the head of a line, where it begins with a capital
/// like every other heading of the app. The engine's names are written for the
/// middle of a sentence. One that is a key of the file stays as it is.
#[must_use]
pub fn headed(name: &str) -> String {
    let mut rest = name.chars();
    match rest.next() {
        Some(first) if !name.contains('_') => first.to_uppercase().chain(rest).collect(),
        _ => name.to_owned(),
    }
}

/// What the new value of a setting is typed in: one field, or two for a
/// price, whose amounts for input and output are changed together.
pub(super) struct Fields {
    /// The value, or the first of the two amounts.
    pub(super) first: Entity<InputState>,
    /// The second amount.
    pub(super) second: Option<Entity<InputState>>,
}

impl Fields {
    /// What the person typed, as the settings take it.
    pub(super) fn written(&self, cx: &App) -> String {
        let first = self.first.read(cx).value();
        self.second.as_ref().map_or_else(
            || first.to_string(),
            |second| Price::typed(&first, &second.read(cx).value()),
        )
    }

    /// The second amount's field, where Enter in the first leads to it:
    /// while it is empty.
    pub(super) fn still_to_type(
        &self,
        entered: &Entity<InputState>,
        cx: &App,
    ) -> Option<Entity<InputState>> {
        self.second
            .as_ref()
            .filter(|second| *entered == self.first && second.read(cx).value().trim().is_empty())
            .cloned()
    }

    /// The fields in order, each with what stands before it.
    fn named(&self) -> Vec<(Option<&'static str>, &Entity<InputState>)> {
        self.second.as_ref().map_or_else(
            || vec![(None, &self.first)],
            |second| vec![(Some("input"), &self.first), (Some("output"), second)],
        )
    }
}

/// What a field for a setting's new value says while it is empty.
#[must_use]
pub fn takes_line(takes: &Takes) -> String {
    match takes {
        Takes::Number { least, most } => format!("{least} to {most}"),
        Takes::Whole { least, most } => {
            format!("{} to {}", format::count(*least), format::count(*most))
        }
        Takes::Tokens => "tokens, above zero".to_owned(),
        Takes::Dollars => "dollars, above zero".to_owned(),
        Takes::Price => "dollars".to_owned(),
        // One of a few words is picked, not typed.
        Takes::OneOf(_) | Takes::Other => String::new(),
    }
}

/// The button for a change that is written to no file. It doesn't promise
/// the change to the chat: the engine holds it, and the chat can outlive
/// the engine.
pub const FOR_NOW: &str = "Use for now";

/// What it says when the pointer rests on it, where it is what Enter does.
pub const FOR_NOW_TIP: &str = "Not longer than until you close the app (Enter)";

/// The button for a change that is written to the app's own file.
pub const SAVE: &str = "Save to the app's file";

/// What it says when the pointer rests on it.
pub const SAVE_TIP: &str = "Kept from now on (Enter)";

/// How long each way of keeping a change lasts, under the field.
///
/// A change for now is the engine's "for this run", which the engines of all
/// folders share. It ends when the only one that runs is replaced: for a
/// model it was not started with, and for a chat that is opened once
/// something was saved that only the next engine has.
#[must_use]
pub const fn keeps_note(saves: bool) -> &'static str {
    if saves {
        "Either way it counts from your next message. Saved, which is what Enter does, it is \
         written to the app's own file and stays. For now, it lasts until you close the app, \
         and the file stays as it is. A model that needs the engine to start again or another \
         change here can end it sooner."
    } else {
        "It counts from your next message and lasts until you close the app. A model that needs \
         the engine to start again or another change here can end it sooner. It cannot be saved: \
         the app writes only to a file of its own."
    }
}

/// The same, for a setting that is read when a chat is opened, where the
/// file is the app's own. There is one way to keep such a change.
pub const READ_NOTE: &str = "It counts in the next chat you open while nothing is at work and no \
    results wait, new or saved, and from the app's next start. The chats that are open go on as \
    they are. It is written to the app's own file, so there is no way to use it for now only.";

/// How long a change to `entry` lasts and from when it counts, under its
/// field or its choices.
#[must_use]
pub fn lasts_note(entry: &Entry) -> &'static str {
    if *entry.key == *APPROVAL {
        rule_note(entry.saves)
    } else if entry.at_once {
        keeps_note(entry.saves)
    } else {
        READ_NOTE
    }
}

/// One choice of a setting that takes one of a few words: the word, and
/// what the engine says it means.
#[must_use]
pub fn choice_line(choice: &Choice) -> String {
    if choice.means.is_empty() {
        choice.word.to_string()
    } else {
        format!("{}: {}", choice.word, choice.means)
    }
}

/// What the choices for the rule about changes say underneath.
///
/// The engines of all folders follow one keeper of the settings, so a choice
/// counts in each of them, and in one that is started later.
///
/// What a saved choice does at the next start is what the app does: it
/// reads its own file when it starts, where `deny` refuses and anything
/// else asks.
#[must_use]
pub const fn rule_note(saves: bool) -> &'static str {
    if saves {
        "It counts for every open folder and for those you open later, from the next call that \
         can change something. A question that is already on screen stays yours to answer. For \
         now, it lasts until you close the app, and the file stays as it is. A model that needs \
         the engine to start again or another change here can end it sooner. Saved, it is \
         written to the app's own file, and the window starts with it from then on: saved as \
         deny, every change is refused at each start until you change it back."
    } else {
        "It counts for every open folder and for those you open later, from the next call that \
         can change something. A question that is already on screen stays yours to answer. It \
         lasts until you close the app. A model that needs the engine to start again or another \
         change here can end it sooner. It cannot be saved: the app writes only to a file of its \
         own."
    }
}

/// What the choices for the rule about changes leave out, and what going
/// back to asking takes.
pub const RULE_HELD: &str = "To go from deny back to ask, the engine has you type something \
    first, so that nothing but you can do it. Auto is not offered: in this window nothing but \
    a list of tools in your setup file lets a change run without asking.";

/// From when a change to a setting counts, which something that runs takes
/// `at_once` or which is read when a chat is opened.
const fn counts_from(approval: bool, at_once: bool) -> &'static str {
    if approval {
        "It counts for every open folder, from the next call that can change something."
    } else if at_once {
        "It counts from your next message."
    } else {
        "It counts in the next chat you open while nothing is at work and no results wait."
    }
}

/// What became of the change the person asked for, in a sentence.
#[must_use]
pub fn standing_line(asked: &Asked, at_once: bool) -> String {
    match (&asked.standing, asked.keep) {
        (Standing::Asking, _) => "Asking the engine".to_owned(),
        (Standing::Made { note }, keep) => {
            let kept = match keep {
                Some(Keep::ThisRun) => "Changed for now.",
                Some(Keep::Saved) => "Changed and saved.",
                None => "Back to what it was.",
            };
            let counts = counts_from(&*asked.key == APPROVAL, at_once);
            note.as_ref().map_or_else(
                || format!("{kept} {counts}"),
                |note| format!("{kept} {counts} {note}"),
            )
        }
        (Standing::Refused(why), _) => why.to_string(),
        (Standing::Unknown, _) => NOT_KNOWN.to_owned(),
        // The word is in the box above this line, and nowhere else.
        (Standing::Held(_), _) => "Nothing is changed until you have typed it.".to_owned(),
    }
}

/// What the page asks of the person for a change the engine holds.
///
/// The word is the engine's, shown as the engine gave it. The app never
/// types it for the person and never compares what they type.
#[must_use]
pub fn word_line(held: &Held) -> String {
    format!(
        "The engine holds this change until you agree to it. To go ahead, type this in the \
         field: {}",
        held.word.shown()
    )
}

/// What the line of a cap in tokens says once the cap is reached, as
/// after a change that put it below what the run has already used.
#[must_use]
pub fn reached_line(entry: &Entry, caps: &Caps) -> Option<String> {
    let (cap, refused) = match &*entry.path {
        [table, kind, provider] if table == "budget" && kind == "provider_tokens" => (
            caps.tokens.get(provider.as_str())?,
            "this model's next message is refused",
        ),
        _ if *entry.key == *SIGN_IN_CAP => (
            caps.sign_in.as_ref()?,
            "the next message to any model of your ChatGPT plan is refused",
        ),
        _ => return None,
    };
    cap.reached().then(|| {
        format!(
            "{}. The cap is reached, so {refused}.",
            format::tokens_against(*cap)
        )
    })
}

/// What the line of a cap in tokens says of what it counts, where that is
/// not what somebody may think.
///
/// A cap on one ChatGPT provider leaves the other models of the same
/// sign-in free where no cap holds those. And the cap on the sign-in counts
/// nothing in a chat whose models do not use it.
#[must_use]
pub fn counts_line(entry: &Entry, caps: &Caps, offers: &[models::Offer]) -> Option<&'static str> {
    if *entry.key == *SIGN_IN_CAP {
        return caps.waits.then_some(
            "Nothing in this chat uses your ChatGPT sign-in, so there is nothing to count yet.",
        );
    }
    let [table, kind, provider] = &*entry.path else {
        return None;
    };
    let on_the_plan = offers
        .iter()
        .any(|offer| offer.signed && offer.provider == *provider);
    (table == "budget" && kind == "provider_tokens" && on_the_plan && caps.sign_in.is_none())
        .then_some(
            "It counts this provider alone. The other models of your ChatGPT plan are held only \
             by a cap on the sign-in.",
        )
}

/// What the line of a cap on a provider with several models says: that they
/// count together.
#[must_use]
pub fn together_line(entry: &Entry, offers: &[models::Offer]) -> Option<&'static str> {
    let [table, kind, provider] = &*entry.path else {
        return None;
    };
    let has_more = offers
        .iter()
        .any(|offer| offer.service.as_ref() == Some(provider));
    (table == "budget" && matches!(kind.as_str(), "providers" | "provider_tokens") && has_more)
        .then_some("It counts all models of this provider together.")
}

/// What the line of a cap in dollars on one provider says: what that
/// provider has spent against it.
#[must_use]
pub fn provider_spend<'a>(entry: &Entry, caps: &'a Caps) -> Option<&'a Dollars> {
    match &*entry.path {
        [table, kind, provider] if table == "budget" && kind == "providers" => {
            caps.dollars.get(provider.as_str())
        }
        _ => None,
    }
}

/// Whether `entry` is the setup's spend cap, which is where the page
/// says what was spent.
fn is_spend_cap(entry: &Entry) -> bool {
    matches!(&*entry.path, [table, key] if table == "budget" && key == "total_usd")
}

/// What the line of the spend cap says about dollars: what was spent so
/// far, and which providers the setup gives no price for. Nothing for
/// any other setting, and nothing where there is nothing to say.
///
/// The figures are the engine's. The app prices nothing.
#[must_use]
pub fn spent_lines(entry: &Entry, spend: Option<Dollars>, unpriced: &[String]) -> Vec<String> {
    if !is_spend_cap(entry) {
        return Vec::new();
    }
    spend
        .map(format::spend_line)
        .into_iter()
        .chain(format::no_price_line(unpriced))
        .collect()
}

/// The button that opens the field for a setting.
#[must_use]
pub const fn change_label(entry: &Entry) -> &'static str {
    match entry.takes {
        Takes::Tokens | Takes::Dollars if entry.value.is_none() => "Set a cap",
        Takes::Price if entry.value.is_none() => "Set a price",
        _ => "Change",
    }
}

/// What that button is called aloud, where `name` is what the setting is
/// called.
#[must_use]
pub fn change_spoken(entry: &Entry, name: &str) -> String {
    match change_label(entry) {
        "Change" => format!("Change {name}"),
        first => format!("{first}: {name}"),
    }
}

/// The button that opens the list a model, its effort and this chat's own
/// temperature are picked in.
#[must_use]
pub const fn pick_label(picked: Picked) -> &'static str {
    match picked {
        Picked::Model | Picked::Effort => "Choose",
        Picked::Temperature => "See",
    }
}

/// What that button does, said when the pointer rests on it.
#[must_use]
pub const fn pick_tip(picked: Picked) -> &'static str {
    match picked {
        Picked::Model => "Opens the list of models, under the chat",
        Picked::Effort => "Opens the effort levels, under the chat",
        Picked::Temperature => "This chat has a temperature of its own. Opens it, under the chat",
    }
}

fn label(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .typeset(Type::LABEL)
        .text_color(palette.mute)
        .child(text.into())
}

fn note(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(palette.mute)
        .child(text.into())
}

/// The top of the page: the file, whose it is, and how far it has come.
fn head(shown: &Shown<'_>, palette: Palette) -> Div {
    let view = shown.view;
    v_flex()
        .gap(space::S2)
        .child(
            div()
                .typeset(Type::META)
                .child(file_line(view.source.as_ref(), shown.home)),
        )
        .child(note(whose(view.source.as_ref()), palette))
        .child(
            div()
                .typeset(Type::META)
                .text_color(palette.mute)
                .child(revision_line(view.listing, view.revision)),
        )
        .children(view.source.as_ref().map(|source| {
            let file = source.file.clone();
            let shown = source.file.clone();
            h_flex()
                .gap(space::S3)
                .child(
                    Button::new("settings-open-file")
                        .label("Open the file")
                        .outline()
                        .small()
                        .on_click(move |_, _, cx| cx.open_with_system(&file)),
                )
                .child(
                    Button::new("settings-show-file")
                        .label("Show in its folder")
                        .outline()
                        .small()
                        .on_click(move |_, _, cx| cx.reveal_path(&shown)),
                )
        }))
}

/// When something in the file counts that no running engine takes.
const LATER: &str = "when you open another chat while nothing is at work and no results wait, or \
    start the app again";

/// What an edit to the setup file brought that does not count yet, a line
/// for each thing to know.
#[must_use]
pub fn file_news(news: &FileNews, entries: &[Entry], now_seconds: u64) -> Vec<String> {
    let since = format::since(news.at, now_seconds);
    let named = |key: &str| {
        entries
            .iter()
            .find(|entry| &*entry.key == key)
            .map_or_else(|| key.to_owned(), called)
    };
    let (loosens, later) = match &news.found {
        Found::Unusable(why) => {
            return vec![
                format!("The file was edited {since} and could not be used, so nothing changed."),
                why.to_string(),
            ];
        }
        Found::Waiting { loosens, later } => (loosens, later),
    };
    let mut lines = vec![format!("The file was edited {since}.")];
    if !loosens.is_empty() {
        let names: Vec<String> = loosens.iter().map(|one| named(&one.key)).collect();
        lines.push(format!(
            "Not taken in this chat, because it loosens something and the app can't tell who \
             made the edit: {}. It counts {LATER}.",
            names.join(", ")
        ));
        lines.extend(
            loosens
                .iter()
                .flat_map(|one| one.means.iter().map(ToString::to_string)),
        );
    }
    if !later.is_empty() {
        let names: Vec<String> = later.iter().map(|key| named(key)).collect();
        lines.push(format!("Counts {LATER}: {}.", names.join(", ")));
    }
    lines
}

/// Where a setting that has no button is changed, under the settings.
///
/// Where the engine was started from another file than the app's own, a
/// change can't be saved, and what is read only when a chat is opened can't
/// be changed on the page.
#[must_use]
pub const fn without_a_button(saves: bool) -> &'static str {
    if saves {
        "A setting without a button is changed in the app's own file."
    } else {
        "A change here lasts for now: the app writes only to a file of its own, and there is \
         none. A setting without a button is changed in the setup file."
    }
}

/// What the field for a cap says about lowering and raising it.
pub const CAP_NOTE: &str = "A lower cap counts at once. For a higher one the engine asks you \
    to type something first, so that nothing but you can raise it.";

/// What the field for a first cap says of the count it starts from, where
/// the setup names no file for the count.
pub const FIRST_CAP_NOTE: &str = "Your earlier chats since the app was started count too.";

/// What the fields for a price say about the amounts and about how a
/// change to them counts.
pub const PRICE_NOTE: &str = "In dollars for a million tokens. What was used since the app was \
    started is counted again at the new price. Under a cap in dollars, the engine asks you to \
    type something first for a price that goes down.";

/// What the field for a setting says about how a change to it counts,
/// where that is a cap or a price. `lasts` says that the count is kept in a file.
#[must_use]
pub fn value_note(entry: &Entry, lasts: bool) -> Option<&'static str> {
    match entry.takes {
        Takes::Tokens | Takes::Dollars if entry.value.is_some() => Some(CAP_NOTE),
        Takes::Tokens | Takes::Dollars => (!lasts).then_some(FIRST_CAP_NOTE),
        Takes::Price => Some(PRICE_NOTE),
        Takes::Number { .. } | Takes::Whole { .. } | Takes::OneOf(_) | Takes::Other => None,
    }
}

/// The field and the buttons for a setting's new value.
fn editor(
    entry: &Entry,
    fields: &Fields,
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Div {
    let name = called(entry);
    let saves = shown.view.saves_to.is_some();
    let asking = shown
        .view
        .asked
        .as_ref()
        .is_some_and(|asked| asked.standing == Standing::Asking);
    let key = &entry.key;
    v_flex()
        .gap(space::S2)
        .child(
            h_flex()
                .flex_wrap()
                .gap(space::S3)
                .items_center()
                .children(fields.named().into_iter().map(|(which, input)| {
                    let says = which.map_or_else(
                        || format!("A new value for {name}"),
                        |which| format!("A new value for {name}, {which}"),
                    );
                    h_flex()
                        .gap(space::S2)
                        .items_center()
                        .children(which.map(|which| note(which, palette)))
                        .child(
                            div()
                                .w(px(120.0))
                                .flex_none()
                                .child(Input::new(input).small().aria_label(says)),
                        )
                }))
                // A setting is expected to stay, so saving comes first and
                // is what Enter does.
                .children(saves.then(|| {
                    Button::new(SharedString::from(format!("setting-save-{key}")))
                        .label(SAVE)
                        .accessibility_label(format!("Save this {name} to the app's own file"))
                        .tooltip(SAVE_TIP)
                        .primary()
                        .small()
                        .disabled(asking)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_setting(Keep::Saved, cx);
                        }))
                }))
                .children(entry.at_once.then(|| {
                    let button = Button::new(SharedString::from(format!("setting-use-{key}")))
                        .label(FOR_NOW)
                        .accessibility_label(format!("Use this {name} for now"))
                        .small()
                        .disabled(asking)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_setting(Keep::ThisRun, cx);
                        }));
                    if saves {
                        button.outline()
                    } else {
                        button.tooltip(FOR_NOW_TIP).primary()
                    }
                }))
                .child(
                    Button::new(SharedString::from(format!("setting-keep-{key}")))
                        .label("Cancel")
                        .accessibility_label(format!("Leave {name} as it is"))
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.keep_setting(window, cx);
                        })),
                ),
        )
        .child(note(lasts_note(entry), palette))
        .children(value_note(entry, shown.running.ledger.is_some()).map(|says| note(says, palette)))
}

/// The choices of a setting that takes one of a few words, each with the
/// ways to keep it.
fn chooser(
    entry: &Entry,
    choices: &[Choice],
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Div {
    let name = called(entry);
    let saves = shown.view.saves_to.is_some();
    let asking = shown
        .view
        .asked
        .as_ref()
        .is_some_and(|asked| asked.standing == Standing::Asking);
    let key = &entry.key;
    v_flex()
        .gap(space::S2)
        .children(choices.iter().map(|choice| {
            let word = &choice.word;
            let (for_now, to_save) = (Arc::clone(word), Arc::clone(word));
            h_flex()
                .gap(space::S3)
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .typeset(Type::SMALL)
                        .child(SharedString::from(choice_line(choice))),
                )
                .children(saves.then(|| {
                    Button::new(SharedString::from(format!("setting-save-{key}-{word}")))
                        .label(SAVE)
                        .accessibility_label(format!(
                            "Save {word} for {name} to the app's own file"
                        ))
                        .primary()
                        .small()
                        .disabled(asking)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.choose_setting(&to_save, Keep::Saved, cx);
                        }))
                }))
                .children(entry.at_once.then(|| {
                    let button =
                        Button::new(SharedString::from(format!("setting-use-{key}-{word}")))
                            .label(FOR_NOW)
                            .accessibility_label(format!("Use {word} for {name} for now"))
                            .small()
                            .disabled(asking)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_setting(&for_now, Keep::ThisRun, cx);
                            }));
                    if saves {
                        button.outline()
                    } else {
                        button.primary()
                    }
                }))
        }))
        .child(
            h_flex().child(
                Button::new(SharedString::from(format!("setting-keep-{key}")))
                    .label("Cancel")
                    .accessibility_label(format!("Leave {name} as it is"))
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.keep_setting(window, cx);
                    })),
            ),
        )
        .child(note(lasts_note(entry), palette))
        .children((&*entry.key == APPROVAL).then(|| note(RULE_HELD, palette)))
}

/// The box for a change the engine holds: what the change means in the
/// engine's sentences, the engine's word, a field to type it in, and the
/// way out.
fn word_box(
    entry: &Entry,
    held: &Held,
    input: &Entity<InputState>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Div {
    let name = called(entry);
    let key = &entry.key;
    v_flex()
        .gap(space::S2)
        .p(space::S3)
        .rounded(size::RADIUS)
        .border_1()
        .border_color(palette.warn)
        .children(held.means.shown().iter().map(|means| {
            div()
                .typeset(Type::SMALL)
                .child(SharedString::from(means.to_string()))
        }))
        .child(
            div()
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .child(SharedString::from(word_line(held))),
        )
        .child(
            h_flex()
                .gap(space::S3)
                .items_center()
                .child(
                    div().w(px(160.0)).flex_none().child(
                        Input::new(input)
                            .small()
                            .aria_label(format!("The word to go ahead with {name}")),
                    ),
                )
                .child(
                    Button::new(SharedString::from(format!("setting-confirm-{key}")))
                        .label("Go ahead")
                        .accessibility_label(format!("Go ahead with the change to {name}"))
                        .primary()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_setting(cx))),
                )
                .child(
                    Button::new(SharedString::from(format!("setting-leave-{key}")))
                        .label("Leave it as it is")
                        .accessibility_label(format!("Leave {name} as it is"))
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.leave_held(window, cx);
                        })),
                ),
        )
        .child(note(NOTHING_YET, palette))
}

/// Under the box for a held change.
const NOTHING_YET: &str = "Nothing is changed until then. What you type goes to the engine as \
    you typed it, and the engine decides whether it is the word.";

/// The button for the way back from a setting's value.
fn the_way_back(entry: &Entry, back: Back, shown: &Shown<'_>, cx: &Context<ChatWindow>) -> Button {
    let key = Arc::clone(&entry.key);
    let asking = shown
        .view
        .asked
        .as_ref()
        .is_some_and(|asked| asked.standing == Standing::Asking);
    Button::new(SharedString::from(format!("setting-back-{key}")))
        .label(back_label(entry, back))
        .accessibility_label(format!("{}: {}", called(entry), back_label(entry, back)))
        .ghost()
        .small()
        .disabled(asking)
        .on_click(cx.listener(move |this, _, _, cx| this.take_setting_back(&key, cx)))
}

/// The button of a setting, at the end of its line. None where nothing is
/// offered, and none while its field or its choices are open: those have
/// their own.
fn action(entry: &Entry, shown: &Shown<'_>, cx: &Context<ChatWindow>) -> Option<Button> {
    let key = Arc::clone(&entry.key);
    let name = called(entry);
    match offer(entry, shown.answers, shown.tools) {
        Offer::Nothing => None,
        Offer::Pick(picked) => Some(
            Button::new(SharedString::from(format!("setting-pick-{key}")))
                .label(pick_label(picked))
                .accessibility_label(format!("{} {name}", pick_label(picked)))
                .tooltip(pick_tip(picked))
                .outline()
                .small()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_the_pick(window, cx);
                })),
        ),
        Offer::Change | Offer::Choose => (!is_begun(entry, shown)).then(|| {
            Button::new(SharedString::from(format!("setting-change-{key}")))
                .label(change_label(entry))
                .accessibility_label(change_spoken(entry, &name))
                .outline()
                .small()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_setting(&key, window, cx);
                }))
        }),
    }
}

/// The change of `entry` that the engine holds, with the field for its
/// word.
fn held_change<'a>(entry: &Entry, shown: &Shown<'a>) -> Option<(&'a Held, &'a Entity<InputState>)> {
    let asked = shown.view.asked.as_ref()?;
    match &asked.standing {
        Standing::Held(held) if asked.key == entry.key => Some((held, shown.wording?)),
        _ => None,
    }
}

/// Whether something is open under the line of `entry`: the field for its
/// value, its choices, or the box for a word.
fn is_begun(entry: &Entry, shown: &Shown<'_>) -> bool {
    let key = &*entry.key;
    held_change(entry, shown).is_some()
        || shown.choosing == Some(key)
        || shown.editing.is_some_and(|(editing, _)| editing == key)
}

/// What is open under a setting's line, and what came of a change to it.
/// None while there is neither.
fn begun(
    entry: &Entry,
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Option<Div> {
    let key = &entry.key;
    if !matches!(
        offer(entry, shown.answers, shown.tools),
        Offer::Change | Offer::Choose
    ) {
        return None;
    }
    // A change the engine holds has the word's box in the place of the
    // field for the value.
    if let Some((held, input)) = held_change(entry, shown) {
        let held = word_box(entry, held, input, palette, cx);
        return Some(shown.reveal.part(key, held));
    }
    // The choices of a setting that takes one of a few words, or the field
    // for any other.
    let open = match &entry.takes {
        Takes::OneOf(choices) => {
            (shown.choosing == Some(&**key)).then(|| chooser(entry, choices, shown, palette, cx))
        }
        _ => shown
            .editing
            .filter(|(editing, _)| *editing == &**key)
            .map(|(_, fields)| editor(entry, fields, shown, palette, cx)),
    };
    let asked = shown.view.asked.as_ref().filter(|asked| asked.key == *key);
    let came = asked.map(|asked| {
        let amiss = matches!(asked.standing, Standing::Refused(_) | Standing::Unknown);
        div()
            .typeset(Type::SMALL)
            .text_color(if amiss { palette.warn } else { palette.mute })
            .child(SharedString::from(standing_line(asked, entry.at_once)))
    });
    let reached = reached_line(entry, shown.caps).map(|reached| {
        div()
            .typeset(Type::SMALL)
            .text_color(palette.warn)
            .child(SharedString::from(reached))
    });
    if open.is_none() && came.is_none() && reached.is_none() {
        return None;
    }
    let lines = v_flex()
        .gap(space::S2)
        .children(open)
        .children(came)
        .children(reached);
    Some(shown.reveal.part(key, lines))
}

/// The line of a setting: its `title`, where its value came from with the
/// way back from it, the value, and the button at the end. The button has a
/// column of its own, so that the values stand under each other.
fn line(
    title: String,
    kind: Type,
    entry: &Entry,
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Div {
    let came = came_from(
        entry,
        shown.view.source.as_ref().map(|source| source.origin),
    );
    let changes = matches!(
        offer(entry, shown.answers, shown.tools),
        Offer::Change | Offer::Choose
    );
    let way_back = back(entry).filter(|_| changes && !is_begun(entry, shown));
    h_flex()
        .min_w_0()
        .gap(space::S3)
        .items_center()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .gap_x(space::S3)
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .typeset(kind)
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .typeset(Type::META)
                        .text_color(palette.mute)
                        .child(SharedString::from(came)),
                )
                .children(way_back.map(|way| the_way_back(entry, way, shown, cx))),
        )
        // A long value, such as a model's name, wraps in a narrow window. It
        // never takes the room of the name in front of it.
        .child(
            div()
                .min_w_0()
                .max_w(relative(0.5))
                .typeset(Type::META)
                .text_right()
                .child(SharedString::from(entry.shown.to_string())),
        )
        .child(
            h_flex()
                .flex_none()
                // A longer word on the button takes the room it needs.
                .min_w(size::ACTION)
                .justify_end()
                .children(action(entry, shown, cx)),
        )
}

/// One setting: its line, what it does, and the rest of what [`details`]
/// says.
fn setting(entry: &Entry, shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    v_flex()
        .min_w_0()
        .gap(space::S1)
        .child(line(
            headed(&called(entry)),
            Type::UI_STRONG,
            entry,
            shown,
            palette,
            cx,
        ))
        .child(note(entry.about.to_string(), palette))
        .children(details(entry, shown, palette, cx))
}

/// The same setting of several providers: its name and what it does,
/// said once, and a row for each provider with its value.
fn family(
    family: &Family<'_>,
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Div {
    if !family.of_providers {
        return v_flex().children(
            family
                .members
                .iter()
                .map(|entry| setting(entry, shown, palette, cx)),
        );
    }
    v_flex()
        .min_w_0()
        .gap(space::S1)
        .child(
            div()
                .typeset(Type::UI_STRONG)
                .child(SharedString::from(headed(family.name))),
        )
        .child(note(family.about.to_owned(), palette))
        .child(
            v_flex()
                .min_w_0()
                .mt(space::S1)
                .gap(space::S3)
                .pl(space::S4)
                .border_l_1()
                .border_color(palette.line)
                .children(family.members.iter().map(|entry| {
                    let provider = entry.provider.as_deref().unwrap_or_default();
                    v_flex()
                        .min_w_0()
                        .gap(space::S1)
                        .child(line(
                            provider.to_owned(),
                            Type::UI,
                            entry,
                            shown,
                            palette,
                            cx,
                        ))
                        .children(details(entry, shown, palette, cx))
                })),
        )
}

/// The lines under a setting's own: what the window does when the value is
/// something else, what it counts, and what is open for a change.
fn details(
    entry: &Entry,
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Vec<Div> {
    let said = |line: String, color: Hsla| {
        div()
            .typeset(Type::SMALL)
            .text_color(color)
            .child(SharedString::from(line))
    };
    let counted = |reached: bool| if reached { palette.warn } else { palette.ink };
    let offers = &shown.running.offers;
    let spent = shown.spend.is_some_and(Dollars::reached);
    let here = here(entry, shown.answers, shown.tools);
    let quiet = [
        counts_line(entry, shown.caps, offers),
        together_line(entry, offers),
        not_yet(entry, &shown.view.record),
    ];
    here.map(|here| said(here, palette.text))
        .into_iter()
        .chain(
            spent_lines(entry, shown.spend, shown.unpriced)
                .into_iter()
                .map(|line| said(line, counted(spent))),
        )
        .chain(provider_spend(entry, shown.caps).map(|spend| {
            said(
                format::provider_spend_line(*spend),
                counted(spend.reached()),
            )
        }))
        .chain(quiet.into_iter().flatten().map(|line| note(line, palette)))
        .chain(begun(entry, shown, palette, cx))
        .collect()
}

/// `entries` as families, under their heading where it is given: in what a
/// search found. A section's tab already names its own.
fn heading(
    title: Option<&str>,
    entries: &[&Entry],
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Div {
    v_flex()
        .gap(space::S5)
        .children(title.map(|title| label(title.to_uppercase(), palette)))
        .children(
            families(entries)
                .iter()
                .map(|each| family(each, shown, palette, cx)),
        )
}

/// What the page says under the engine's settings.
const ENGINES_LIST: &str = "The settings, their names and their values are the engine's own \
    list. A key or token is never shown. The models of a ChatGPT plan are not listed: the app \
    adds them when it starts the engine.";

/// The settings under one of the engine's headings.
fn held(title: &str, shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let entries: Vec<&Entry> = shown
        .view
        .entries
        .iter()
        .filter(|entry| &*entry.group == title)
        .collect();
    v_flex()
        .gap(space::S6)
        .child(heading(None, &entries, shown, palette, cx))
        .child(
            v_flex()
                .gap(space::S1)
                .child(note(
                    without_a_button(shown.view.saves_to.is_some()),
                    palette,
                ))
                .child(note(ENGINES_LIST, palette)),
        )
}

fn change(change: &Change, now_seconds: u64, palette: Palette) -> Div {
    v_flex()
        .min_w_0()
        .child(
            h_flex()
                .min_w_0()
                .gap(space::S3)
                .items_start()
                .typeset(Type::META)
                .child(
                    div()
                        .flex_none()
                        .child(SharedString::from(change.key.to_string())),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_color(palette.mute)
                        .child(change_values(change)),
                ),
        )
        .child(note(change_meta(change, now_seconds), palette))
}

/// The setup's MCP servers and the tools each offers.
fn servers(tools: &Tools, palette: Palette) -> Div {
    v_flex()
        .gap(space::S4)
        .child(label("MCP SERVERS", palette))
        .children(tools.servers().iter().map(|server| {
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .typeset(Type::META)
                        .child(SharedString::from(shown::name(&server.name))),
                )
                .child(note(format::server_place(server), palette))
                .child(note(format::server_tools(server), palette))
                .children(
                    server
                        .notices
                        .iter()
                        .map(|said| note(said.to_string(), palette)),
                )
        }))
        .children(tools.missing().into_iter().flat_map(|missing| {
            let gone = missing.servers.iter();
            gone.map(|server| not_there(shown::name(&server.name), &server.why, palette))
        }))
        .child(note(format::servers_note(tools), palette))
}

/// The skills, and the places the setup names for some that are not there.
fn skills(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let Shown {
        tools,
        skills,
        home,
        ..
    } = *shown;
    super::skills::section(skills, home, palette, cx)
        .children(tools.missing().into_iter().flat_map(|missing| {
            let gone = missing.skills.iter();
            gone.map(|skills| not_there(format::folder(&skills.path, home), &skills.why, palette))
        }))
        .child(note(format::skills_note(tools, skills), palette))
        .children(format::when_skills_are_read(tools, skills).map(|when| note(when, palette)))
}

/// Something the setup names that this chat goes without, and why.
fn not_there(name: String, why: &str, palette: Palette) -> Div {
    v_flex()
        .min_w_0()
        .child(div().typeset(Type::META).child(SharedString::from(name)))
        .child(
            div()
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .child(format::why_missing(why)),
        )
}

/// The changes made since the engine started, the newest first.
fn record(shown: &Shown<'_>, palette: Palette) -> Div {
    let changes = shown.view.record.iter().rev();
    v_flex()
        .gap(space::S3)
        .child(label("CHANGES IN THIS RUN", palette))
        .children(changes.map(|each| change(each, shown.now, palette)))
        .children(
            shown
                .view
                .record
                .is_empty()
                .then(|| note("Nothing has changed since the engine started.", palette)),
        )
}

/// The pane, as it stands in the place of the chat while it is open.
pub(super) fn pane(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> AnyElement {
    let page = Page {
        id: "settings-pane",
        name: NAME,
        scroll: shown.reveal.scrolled(),
        chat: shown.chat.as_ref(),
        focus: shown.focus,
    };
    let all = sections::sections(&shown.view.entries);
    let open = sections::chosen(shown.section, &all);
    page::frame_with(
        &page,
        page::Edges {
            bar: Some(bar(shown, &all, &open, cx).into_any_element()),
            ..page::Edges::default()
        },
        list(shown, &open, palette, cx),
        palette,
        cx,
    )
}

/// What the field a setting is found by says while it is empty.
pub const FIND: &str = "Find a setting";

/// What a section's tab says: its title, and a mark where something typed
/// in it is not used yet or a change waits for the person's word.
#[must_use]
pub fn tab_label(section: &Section, typed: bool) -> String {
    if typed {
        format!("{} •", section.title())
    } else {
        section.title().to_owned()
    }
}

/// The sections, one tab each, and the field a setting is found by. They
/// stay under the page's name while the page scrolls.
fn bar(shown: &Shown<'_>, all: &[Section], open: &Section, cx: &Context<ChatWindow>) -> Div {
    let looking = shown.query.is_some();
    h_flex()
        .flex_wrap()
        .gap(space::S2)
        .items_center()
        .children(all.iter().enumerate().map(|(place, section)| {
            let to = section.clone();
            Button::new(SharedString::from(format!("settings-section-{place}")))
                .label(tab_label(section, shown.unused.contains(section)))
                .accessibility_label(format!("The section {}", section.title()))
                .ghost()
                .small()
                .selected(!looking && section == open)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_section(to.clone(), window, cx);
                }))
        }))
        .child(div().flex_1())
        .child(
            div().w(px(200.0)).flex_none().child(
                Input::new(shown.find)
                    .small()
                    .cleanable(true)
                    .aria_label(FIND),
            ),
        )
}

/// How many settings a search found, in words.
#[must_use]
pub fn found_line(query: &Query, settings: usize) -> String {
    match settings {
        0 => format!("No setting has “{query}” in it."),
        1 => format!("One setting has “{query}” in it."),
        many => format!("{many} settings have “{query}” in them."),
    }
}

/// The settings of every heading that a search found, and the app's
/// sections it names.
fn results(query: &Query, shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let found: Vec<(&str, Vec<&Entry>)> = grouped(&shown.view.entries)
        .into_iter()
        .map(|group| {
            let entries = group
                .entries
                .into_iter()
                .filter(|entry| query.matches(entry));
            (group.heading, entries.collect::<Vec<_>>())
        })
        .filter(|(_, entries)| !entries.is_empty())
        .collect();
    let count = found.iter().map(|(_, entries)| entries.len()).sum();
    let named: Vec<Section> = Section::OWN
        .into_iter()
        .filter(|section| query.finds(section))
        .collect();
    v_flex()
        .gap(space::S6)
        .child(note(found_line(query, count), palette))
        .children((!named.is_empty()).then(|| {
            h_flex()
                .flex_wrap()
                .gap(space::S2)
                .items_center()
                .child(note("Also a section of its own:", palette))
                .children(named.into_iter().enumerate().map(|(place, section)| {
                    let title = section.title().to_owned();
                    Button::new(SharedString::from(format!("settings-found-{place}")))
                        .label(title.clone())
                        .accessibility_label(format!("Open the section {title}"))
                        .outline()
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_section(section.clone(), window, cx);
                        }))
                }))
        }))
        .children(
            found
                .iter()
                .map(|(title, entries)| heading(Some(title), entries, shown, palette, cx)),
        )
}

/// The open section, or what a search found: everything in the pane that
/// scrolls.
fn list(shown: &Shown<'_>, open: &Section, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let view = shown.view;
    v_flex()
        .gap(space::S6)
        .children(view.file_news.as_ref().map(|news| {
            let lines = file_news(news, &view.entries, shown.now);
            v_flex()
                .gap(space::S2)
                .px(space::S4)
                .py(space::S3)
                .rounded(size::RADIUS)
                .bg(palette.surf)
                .border_1()
                .border_color(palette.warn)
                .children(lines.into_iter().map(|line| {
                    div()
                        .min_w_0()
                        .typeset(Type::SMALL)
                        .child(SharedString::from(line))
                }))
        }))
        .children(
            (view.listing == Listing::Waiting)
                .then(|| note(revision_line(view.listing, view.revision), palette)),
        )
        .child(match (&shown.query, open) {
            (Some(query), _) => results(query, shown, palette, cx),
            (None, Section::Engine(title)) => held(title, shown, palette, cx),
            (None, Section::Tools) => v_flex()
                .gap(space::S6)
                .child(servers(shown.tools, palette))
                .child(skills(shown, palette, cx)),
            (None, Section::Instructions) => v_flex()
                .gap(space::S6)
                .children(guidance::own(shown.own_instructions, palette))
                .child(guidance::list(
                    shown.files,
                    shown.files_off,
                    shown.home,
                    palette,
                    cx,
                )),
            (None, Section::Memory) => {
                remembered::section(shown.memory, shown.tools, shown.home, palette)
                    .children(shown.facts.cloned())
            }
            (None, Section::File) => v_flex()
                .gap(space::S6)
                .child(head(shown, palette))
                .children(
                    (view.listing == Listing::Listed && view.entries.is_empty())
                        .then(|| note("The engine lists no settings.", palette)),
                )
                .child(record(shown, palette)),
        })
}
#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use acton_ai::session::note::TokenCap;

    use super::*;
    use crate::settings::{NotTaken, Value};

    fn candidate(origin: Origin, file: &str) -> Candidate {
        Candidate {
            origin,
            file: PathBuf::from(file),
        }
    }

    fn changed(was: Was, now: Option<&str>) -> Change {
        Change {
            at: 1_000,
            key: Arc::from("providers.local.temperature"),
            was,
            now: now.map(Arc::from),
            kept: Kept::ThisRun,
            by: By::Person,
        }
    }

    #[test]
    fn a_choice_is_its_word_and_what_the_engine_says_it_means() {
        let choice = |word: &str, means: &str| Choice {
            word: Arc::from(word),
            value: Value::Word(Arc::from(word)),
            means: Arc::from(means),
        };
        assert_eq!(
            choice_line(&choice(
                "deny",
                "refuses every tool that can change something"
            )),
            "deny: refuses every tool that can change something"
        );
        assert_eq!(choice_line(&choice("on", "")), "on");
        assert_eq!(takes_line(&Takes::OneOf(Arc::from([choice("on", "")]))), "");
    }

    #[test]
    fn an_edited_file_is_told_with_what_does_not_count_yet() {
        let news = |found| FileNews { at: 1_000, found };
        let cap = Entry {
            key: Arc::from("budget.provider_tokens.local"),
            name: Arc::from("token cap"),
            provider: Some(Arc::from("local")),
            ..Entry::default()
        };
        assert_eq!(
            file_news(
                &news(Found::Unusable(Arc::from("line 3 is not TOML"))),
                &[],
                1_000
            ),
            [
                "The file was edited just now and could not be used, so nothing changed.",
                "line 3 is not TOML",
            ]
        );
        assert_eq!(
            file_news(
                &news(Found::Waiting {
                    loosens: Arc::from([NotTaken {
                        key: cap.key.clone(),
                        means: Arc::from([Arc::from("The model can use more tokens.")]),
                    }]),
                    later: Arc::from([Arc::from("skills.paths")]),
                }),
                &[cap],
                1_120
            ),
            [
                "The file was edited 2 min ago.",
                "Not taken in this chat, because it loosens something and the app can't tell who \
                 made the edit: token cap · local. It counts when you open another chat while \
                 nothing is at work and no results wait, or start the app again.",
                "The model can use more tokens.",
                "Counts when you open another chat while nothing is at work and no results wait, \
                 or start the app again: skills.paths.",
            ]
        );
    }

    #[test]
    fn a_changed_rule_is_said_to_count_from_the_next_call() {
        let rule = |keep| Asked {
            key: Arc::from(APPROVAL),
            keep: Some(keep),
            standing: Standing::Made { note: None },
        };
        assert_eq!(
            standing_line(&rule(Keep::ThisRun), true),
            "Changed for now. It counts for every open folder, from the next call that can change \
             something."
        );
        assert_eq!(
            standing_line(&rule(Keep::Saved), true),
            "Changed and saved. It counts for every open folder, from the next call that can change \
             something."
        );
    }

    #[test]
    fn the_note_on_the_rule_says_what_a_saved_deny_does_at_the_next_start() {
        let saved = rule_note(true);
        assert!(saved.contains("the window starts with it from then on"));
        assert!(saved.contains("saved as deny, every change is refused at each start"));
        assert!(saved.contains("already on screen stays yours to answer"));
        for note in [saved, rule_note(false)] {
            assert!(note.contains("for every open folder and for those you open later"));
        }
        // Where nothing can be saved, nothing is said about a next start.
        let for_now = rule_note(false);
        assert!(for_now.contains("It cannot be saved"));
        assert!(!for_now.contains("from then on"));
        assert!(RULE_HELD.contains("Auto is not offered"));
        assert!(RULE_HELD.contains("type something"));
    }

    #[test]
    fn the_file_is_named_the_way_the_person_writes_it() {
        let own = candidate(
            Origin::Own,
            "/home/dana/.config/acton-ai-desktop/config.toml",
        );
        assert_eq!(
            file_line(Some(&own), Some(Path::new("/home/dana"))),
            "~/.config/acton-ai-desktop/config.toml"
        );
        assert_eq!(file_line(None, None), "No setup file");
    }

    #[test]
    fn the_commands_file_is_said_to_be_read_and_never_written() {
        let shared = candidate(Origin::Shared, "/home/dana/.config/acton-ai/config.toml");
        assert!(whose(Some(&shared)).contains("never writes"));
        let own = candidate(Origin::Own, "/home/dana/own.toml");
        assert!(whose(Some(&own)).starts_with("The app's own file."));
        assert!(whose(Some(&own)).contains("command is not read"));
        assert!(whose(None).contains("without a setup file"));
    }

    fn listed(name: &str, source: &str) -> Entry {
        Entry {
            key: Arc::from("providers.local.temperature"),
            name: Arc::from(name),
            shown: Arc::from("0.2"),
            source: Arc::from(source),
            ..Entry::default()
        }
    }

    #[test]
    fn a_setting_of_a_provider_is_called_by_its_name_and_the_providers() {
        let mut entry = listed("temperature", "config file");
        assert_eq!(called(&entry), "temperature");
        assert_eq!(headed(&called(&entry)), "Temperature");
        assert_eq!(headed("ChatGPT sign-in"), "ChatGPT sign-in");
        assert_eq!(headed("max_tokens"), "max_tokens");
        assert_eq!(headed(""), "");
        entry.provider = Some(Arc::from("local"));
        assert_eq!(called(&entry), "temperature · local");
    }

    #[test]
    fn where_a_value_came_from_is_said_and_what_the_next_start_has() {
        let mut entry = listed("temperature", "this run");
        assert_eq!(came_from(&entry, None), "this run");
        entry.next = Some(crate::settings::Next {
            shown: Arc::from("0.7"),
            source: Arc::from("config file"),
            came: Came::File,
        });
        assert_eq!(
            came_from(&entry, None),
            "this run · at the next start: 0.7, config file"
        );
        // With a file, it is said whose it is.
        assert_eq!(
            came_from(&entry, Some(Origin::Own)),
            "this run · at the next start: 0.7, the app's own file"
        );
        entry.next = None;
        entry.like_the_file = true;
        assert_eq!(
            came_from(&entry, Some(Origin::Own)),
            "this run, the same as at the next start"
        );
    }

    #[test]
    fn a_value_of_the_setup_file_is_said_to_be_of_the_file_that_was_read() {
        let entry = Entry {
            came: Came::File,
            ..listed("temperature", "config file")
        };
        assert_eq!(came_from(&entry, Some(Origin::Own)), "the app's own file");
        assert_eq!(
            came_from(&entry, Some(Origin::Shared)),
            "the acton-ai command's file"
        );
        assert_eq!(came_from(&entry, None), "config file");
        // A default is of no file, whichever was read.
        let entry = Entry {
            came: Came::Default,
            ..listed("temperature", "default")
        };
        assert_eq!(came_from(&entry, Some(Origin::Own)), "default");
    }

    #[test]
    fn a_saved_change_the_open_chat_does_not_have_says_when_it_counts() {
        let entry = listed("today's date", "config file");
        let change = |kept| Change {
            key: Arc::clone(&entry.key),
            kept,
            ..changed(Was::Value(Arc::from("")), None)
        };
        assert_eq!(not_yet(&entry, &[]), None);
        assert_eq!(not_yet(&entry, &[change(Kept::ThisRun)]), None);
        let line = not_yet(&entry, &[change(Kept::Saved)]).expect("a line");
        assert!(line.contains("the next chat you open"));
        let at_once = Entry {
            at_once: true,
            ..entry.clone()
        };
        assert_eq!(not_yet(&at_once, &[change(Kept::Saved)]), None);
    }

    #[test]
    fn a_setting_read_when_a_chat_opens_is_not_said_to_count_from_the_next_message() {
        let entry = Entry {
            saves: true,
            ..listed("today's date", "default")
        };
        assert_eq!(lasts_note(&entry), READ_NOTE);
        assert_eq!(
            standing_line(&asked(Keep::Saved, Standing::Made { note: None }), false),
            "Changed and saved. It counts in the next chat you open while nothing is at work and \
             no results wait."
        );
        let at_once = Entry {
            at_once: true,
            ..entry.clone()
        };
        assert_eq!(lasts_note(&at_once), keeps_note(true));
        let rule = Entry {
            key: Arc::from(APPROVAL),
            ..at_once
        };
        assert_eq!(lasts_note(&rule), rule_note(true));
    }

    fn asked(keep: Keep, standing: Standing) -> Asked {
        Asked {
            key: Arc::from("providers.local.temperature"),
            keep: Some(keep),
            standing,
        }
    }

    #[test]
    fn what_became_of_a_change_is_said_in_a_sentence() {
        assert_eq!(
            standing_line(&asked(Keep::ThisRun, Standing::Asking), true),
            "Asking the engine"
        );
        assert_eq!(
            standing_line(&asked(Keep::ThisRun, Standing::Made { note: None }), true),
            "Changed for now. It counts from your next message."
        );
        assert_eq!(
            standing_line(
                &asked(
                    Keep::Saved,
                    Standing::Made {
                        note: Some(Arc::from("Written without a lock."))
                    }
                ),
                true
            ),
            "Changed and saved. It counts from your next message. Written without a lock."
        );
        assert_eq!(
            standing_line(&asked(Keep::Saved, Standing::Unknown), true),
            NOT_KNOWN
        );
        let back = Asked {
            keep: None,
            ..asked(Keep::ThisRun, Standing::Made { note: None })
        };
        assert_eq!(
            standing_line(&back, true),
            "Back to what it was. It counts from your next message."
        );
        // A refusal is the reason as it was given, and nothing around it.
        assert_eq!(
            standing_line(
                &asked(
                    Keep::Saved,
                    Standing::Refused(Arc::from("5 is outside what it takes."))
                ),
                true
            ),
            "5 is outside what it takes."
        );
    }

    #[test]
    fn saving_is_only_spoken_of_where_there_is_a_file_to_save_to() {
        assert!(keeps_note(true).contains("the app's own file"));
        assert!(keeps_note(false).contains("cannot be saved"));
        // Either way the person is told when it counts and how long.
        for saves in [true, false] {
            assert!(keeps_note(saves).contains("next message"));
            for note in [keeps_note(saves), rule_note(saves)] {
                assert!(note.contains("until you close the app"));
                assert!(note.contains("another change here can end it sooner"));
            }
        }
    }

    #[test]
    fn a_field_says_what_it_takes_while_it_is_empty() {
        let number = |written| crate::number::Finite::written(written).expect("a number");
        assert_eq!(
            takes_line(&Takes::Number {
                least: number("0"),
                most: number("2")
            }),
            "0 to 2"
        );
        assert_eq!(takes_line(&Takes::Tokens), "tokens, above zero");
        assert_eq!(takes_line(&Takes::Dollars), "dollars, above zero");
        // Zero is a price, so nothing is said of what it has to be above.
        assert_eq!(takes_line(&Takes::Price), "dollars");
        assert_eq!(takes_line(&Takes::Other), "");
    }

    fn held() -> Held {
        Held::new(
            acton_ai::types::SettingsTicket::new(),
            "raise",
            &["The cap on local goes up.".to_owned()],
        )
    }

    #[test]
    fn a_held_change_asks_for_the_engines_word_and_says_nothing_is_changed() {
        assert_eq!(
            word_line(&held()),
            "The engine holds this change until you agree to it. To go ahead, type this in \
             the field: raise"
        );
        // The line under the setting does not repeat the word.
        let line = standing_line(&asked(Keep::ThisRun, Standing::Held(held())), true);
        assert_eq!(line, "Nothing is changed until you have typed it.");
        assert!(NOTHING_YET.contains("as you typed it"));
        assert!(CAP_NOTE.contains("asks you to type"));
        for takes in [Takes::Tokens, Takes::Dollars] {
            let first = Entry {
                takes,
                ..Entry::default()
            };
            let there = Entry {
                value: Some(Arc::from("5")),
                ..first.clone()
            };
            assert_eq!(value_note(&there, false), Some(CAP_NOTE));
            assert_eq!(value_note(&first, false), Some(FIRST_CAP_NOTE));
            // A file has its own count, which can be older than this run.
            assert_eq!(value_note(&first, true), None);
        }
        assert_eq!(value_note(&Entry::default(), false), None);
        // A price goes down only with the word, and the button says when
        // there is none yet.
        let first = Entry {
            takes: Takes::Price,
            ..Entry::default()
        };
        let there = Entry {
            value: Some(Arc::from("3/15")),
            ..first.clone()
        };
        for price in [&first, &there] {
            assert_eq!(value_note(price, false), Some(PRICE_NOTE));
        }
        assert_eq!(change_label(&first), "Set a price");
        assert_eq!(change_label(&there), "Change");
        let name = called(&first);
        assert_eq!(change_spoken(&first, &name), format!("Set a price: {name}"));
        assert_eq!(change_spoken(&there, &name), format!("Change {name}"));
    }

    #[test]
    fn a_cap_and_a_price_are_taken_away_and_anything_else_has_a_default() {
        for (takes, taken_out) in [
            (Takes::Tokens, "Take the cap away"),
            (Takes::Dollars, "Take the cap away"),
            (Takes::Price, "Take the price away"),
            (Takes::Whole { least: 1, most: 9 }, "Back to the default"),
        ] {
            let entry = Entry {
                takes,
                ..Entry::default()
            };
            assert_eq!(back_label(&entry, Back::ToTheDefault), taken_out);
            assert_eq!(back_label(&entry, Back::ToWhatItWas), "Back to what it was");
        }
    }

    #[test]
    fn a_cap_that_is_reached_says_that_the_next_message_is_refused() {
        let cap = Entry {
            key: Arc::from("budget.provider_tokens.local"),
            path: ["budget", "provider_tokens", "local"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..Entry::default()
        };
        let stands = |used, cap| Caps {
            tokens: [(Arc::from("local"), TokenCap::exact(used, cap))]
                .into_iter()
                .collect(),
            ..Caps::default()
        };

        // Lowered below what the run has used.
        assert_eq!(
            reached_line(&cap, &stands(40, 30)).as_deref(),
            Some(
                "40 of 30 tokens used. The cap is reached, so this model's next message is \
                 refused."
            )
        );
        // Room is left: nothing to say.
        assert_eq!(reached_line(&cap, &stands(40, 500)), None);
        // Another model's count says nothing about this cap.
        let other = Entry {
            path: ["budget", "provider_tokens", "other"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..cap.clone()
        };
        assert_eq!(reached_line(&other, &stands(40, 30)), None);
        // Nor does it speak for a setting that is not a cap.
        let temperature = Entry {
            path: ["providers", "local", "temperature"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..cap
        };
        assert_eq!(reached_line(&temperature, &stands(40, 30)), None);

        // The cap on the sign-in speaks for every model of the plan.
        let sign_in = Entry {
            key: Arc::from(SIGN_IN_CAP),
            path: ["budget", "chatgpt_tokens"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..Entry::default()
        };
        let stands = |used| Caps {
            sign_in: Some(TokenCap::exact(used, 30)),
            ..Caps::default()
        };
        assert_eq!(
            reached_line(&sign_in, &stands(40)).as_deref(),
            Some(
                "40 of 30 tokens used. The cap is reached, so the next message to any model of \
                 your ChatGPT plan is refused."
            )
        );
        assert_eq!(reached_line(&sign_in, &stands(20)), None);
        // It says where nothing can count against it.
        assert_eq!(counts_line(&sign_in, &stands(0), &[]), None);
        let waits = Caps {
            waits: true,
            ..stands(0)
        };
        assert!(
            counts_line(&sign_in, &waits, &[])
                .is_some_and(|line| line.contains("nothing to count"))
        );
        assert_eq!(reached_line(&sign_in, &Caps::default()), None);
    }

    #[test]
    fn a_cap_on_one_provider_says_what_it_counts() {
        let cap = |kind: &str, provider: &str| Entry {
            path: ["budget", kind, provider]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..Entry::default()
        };
        let offers = [("plan", true), ("local", false)].map(|(provider, signed)| models::Offer {
            provider: provider.to_owned(),
            signed,
            ..models::scripted()
        });
        let alone = |entry: &Entry, caps: &Caps| counts_line(entry, caps, &offers).is_some();
        let free = Caps::default();
        let held = Caps {
            sign_in: Some(TokenCap::exact(0, 30)),
            ..Caps::default()
        };

        assert!(alone(&cap("provider_tokens", "plan"), &free));
        assert!(!alone(&cap("provider_tokens", "plan"), &held));
        assert!(!alone(&cap("provider_tokens", "local"), &free));
        assert!(!alone(&cap("providers", "plan"), &free));

        // A provider with a further model counts both.
        let with_another = [models::Offer {
            provider: "local/big".to_owned(),
            service: Some("local".to_owned()),
            ..models::scripted()
        }];
        let together =
            |kind, provider| together_line(&cap(kind, provider), &with_another).is_some();
        assert!(together("provider_tokens", "local"));
        assert!(together("providers", "local"));
        assert!(!together("providers", "local/big"));
        assert!(!together("providers", "plan"));

        // In dollars, it is the provider's own spending.
        let spent = Dollars::exact(420_000, Some(2_000_000));
        let caps = Caps {
            dollars: [(Arc::from("local"), spent)].into_iter().collect(),
            ..Caps::default()
        };
        let of = |entry: &Entry| provider_spend(entry, &caps).copied();
        assert_eq!(of(&cap("providers", "local")), Some(spent));
        assert_eq!(of(&cap("providers", "plan")), None);
        assert_eq!(of(&cap("provider_tokens", "local")), None);
    }

    #[test]
    fn the_spend_caps_line_says_what_was_spent_and_which_prices_are_missing() {
        let spend_cap = Entry {
            key: Arc::from("budget.total_usd"),
            path: ["budget", "total_usd"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..Entry::default()
        };
        let spent = Dollars::exact(420_000, Some(5_000_000));
        let far = ["far".to_owned()];

        let lines = spent_lines(&spend_cap, Some(spent), &far);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], "$0.42 of the $5.00 spend cap used.");
        assert!(lines[1].starts_with("The setup gives no price for `far`"));
        // Without a cap the figure is said to be the run's.
        assert_eq!(
            spent_lines(&spend_cap, Some(Dollars::exact(spent.spent, None)), &[]),
            ["$0.42 spent in this run, at the setup's prices."]
        );
        // Nothing to say: nothing said, and never a zero.
        assert!(spent_lines(&spend_cap, None, &[]).is_empty());
        // A missing price is said without a figure beside it.
        let only = spent_lines(&spend_cap, None, &far);
        assert_eq!(only.len(), 1, "{only:?}");
        assert!(!only[0].contains('$'), "{only:?}");

        // No other setting speaks of dollars.
        let token_cap = Entry {
            key: Arc::from("budget.provider_tokens.far"),
            path: ["budget", "provider_tokens", "far"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..Entry::default()
        };
        assert!(spent_lines(&token_cap, Some(spent), &far).is_empty());
    }

    #[test]
    fn the_page_says_where_a_setting_without_a_button_is_changed() {
        assert!(without_a_button(true).contains("the app's own file"));
        // With no file to save to, a change does not stay.
        assert!(without_a_button(false).contains("lasts for now"));
        assert!(without_a_button(false).contains("there is none"));
    }

    #[test]
    fn what_is_picked_elsewhere_has_a_button_that_says_where_it_leads() {
        for picked in [Picked::Model, Picked::Effort, Picked::Temperature] {
            assert!(pick_tip(picked).contains("under the chat"), "{picked:?}");
        }
        assert_eq!(pick_label(Picked::Model), "Choose");
        assert_eq!(pick_label(Picked::Effort), "Choose");
        // A temperature of the chat's own is looked at, not chosen.
        assert_eq!(pick_label(Picked::Temperature), "See");
    }

    #[test]
    fn a_tab_is_marked_where_something_typed_in_it_is_not_used_yet() {
        let section = Section::Engine(Arc::from("Safety"));
        assert_eq!(tab_label(&section, false), "Safety");
        assert_eq!(tab_label(&section, true), "Safety •");
        assert_eq!(tab_label(&Section::File, false), "Setup file");
    }

    #[test]
    fn a_search_says_how_many_settings_it_found() {
        let query = Query::new("token  CAP").expect("words");
        assert_eq!(found_line(&query, 0), "No setting has “token cap” in it.");
        assert_eq!(found_line(&query, 1), "One setting has “token cap” in it.");
        assert_eq!(
            found_line(&query, 3),
            "3 settings have “token cap” in them."
        );
    }

    #[test]
    fn enter_and_the_first_button_save_where_there_is_a_file() {
        assert!(keeps_note(true).contains("Saved, which is what Enter does"));
        assert!(SAVE_TIP.contains("Enter"));
        assert!(FOR_NOW_TIP.contains("Enter"));
    }

    #[test]
    fn the_keepers_count_is_said_in_words() {
        assert_eq!(
            revision_line(Listing::Waiting, 0),
            "Asking the engine what it holds"
        );
        assert_eq!(
            revision_line(Listing::Listed, 0),
            "Unchanged since the engine started"
        );
        assert_eq!(
            revision_line(Listing::Listed, 1),
            "Changed once since the engine started"
        );
        assert_eq!(
            revision_line(Listing::Listed, 4),
            "Changed 4 times since the engine started"
        );
    }

    #[test]
    fn a_change_says_what_the_key_held_only_when_that_is_known() {
        let was = Was::Value(Arc::from("0.7"));
        assert_eq!(
            change_values(&changed(was.clone(), Some("0.2"))),
            "was 0.7, now 0.2"
        );
        assert_eq!(
            change_values(&changed(Was::Unset, Some("0.2"))),
            "was not set, now 0.2"
        );
        assert_eq!(
            change_values(&changed(Was::Unknown, Some("0.2"))),
            "now 0.2"
        );
        assert_eq!(change_values(&changed(was, None)), "was 0.7, taken out");
        assert_eq!(change_values(&changed(Was::Unknown, None)), "taken out");
    }

    #[test]
    fn a_change_says_how_long_it_is_kept_who_asked_and_when() {
        let mut change = changed(Was::Unset, Some("0.2"));
        assert_eq!(
            change_meta(&change, 1_000 + 180),
            "for this run · by you · 3 min ago"
        );
        change.kept = Kept::Saved;
        change.by = By::Model;
        assert_eq!(
            change_meta(&change, 1_000),
            "saved to the file · by the model · just now"
        );
        change.by = By::Program;
        assert!(change_meta(&change, 1_000).contains("by the app"));
    }
}
