//! What the engine runs on, in the chat window.
//!
//! The pane takes the place of the chat while it is open. It draws what
//! the settings actor last published and nothing else: the file the
//! engine was started from and whose it is, every key the engine holds,
//! and the changes made since it started. Nothing is changed here in this
//! version, so the pane has no field and keeps no state of its own.

use std::path::Path;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FocusHandle, SharedString, div};

use super::format;
use super::window::ChatWindow;
use crate::settings::{By, Change, Entry, Kept, Listing, SettingsView, Was};
use crate::setup::{Candidate, Origin};
use crate::theme::{Palette, Type, Typeset as _, size, space};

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
}

/// The chat behind the pane, while an answer arrives there.
pub(super) struct Behind {
    /// What it is doing and for how long.
    pub(super) doing: String,
    /// Whether it waits for the person's yes or no to a tool call.
    pub(super) asks: bool,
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
        }) => "The app's own file.",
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
        By::Other => "by a caller this version does not know",
    };
    format!("{kept} · {by} · {}", format::since(change.at, now_seconds))
}

fn label(text: &'static str, palette: Palette) -> Div {
    div()
        .typeset(Type::LABEL)
        .text_color(palette.mute)
        .child(text)
}

fn note(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(palette.mute)
        .child(text.into())
}

/// The head: the pane's name and the way back, then the file.
fn head(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let view = shown.view;
    v_flex()
        .gap(space::S2)
        .child(
            h_flex()
                .justify_between()
                .child(div().typeset(Type::HEADING).child("Settings"))
                .child(
                    Button::new("settings-done")
                        .label("Done")
                        .accessibility_label("Back to the chat")
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_settings(window, cx);
                        })),
                ),
        )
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
        // The chat goes on behind the pane. A question that waits for
        // the person stands above the pane instead, where it is seen.
        .children(shown.chat.as_ref().filter(|chat| !chat.asks).map(|chat| {
            div()
                .typeset(Type::META)
                .child(SharedString::from(format!("In the chat: {}", chat.doing)))
        }))
}

/// What the pane says while the model waits for the person's yes or no.
pub const WAITS: &str = "The model asks whether a tool may run. Nothing goes on until you answer.";

/// The chat's question, above the pane wherever the pane is scrolled to.
/// All of it leads back to the chat, where the question is answered.
fn waiting(chat: &Behind, palette: Palette, cx: &Context<ChatWindow>) -> AnyElement {
    h_flex()
        .id("settings-chat-waits")
        .flex_none()
        .mx(space::S7)
        .mt(space::S5)
        .px(space::S4)
        .py(space::S3)
        .gap(space::S4)
        .justify_between()
        .rounded(size::RADIUS)
        .bg(palette.surf)
        .border_1()
        .border_color(palette.warn)
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| {
            this.leave_settings(window, cx);
        }))
        .child(
            v_flex()
                .min_w_0()
                .gap(space::S1)
                .child(
                    div()
                        .typeset(Type::LABEL)
                        .text_color(palette.warn)
                        .child("THE CHAT WAITS ON YOU"),
                )
                .child(div().typeset(Type::UI).child(WAITS))
                .child(note(chat.doing.clone(), palette)),
        )
        .child(
            div().flex_none().child(
                Button::new("settings-answer")
                    .label("Answer in the chat")
                    .outline()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.leave_settings(window, cx);
                    })),
            ),
        )
        .into_any_element()
}

fn entry(entry: &Entry, palette: Palette) -> Div {
    h_flex()
        .min_w_0()
        .gap(space::S3)
        .items_start()
        .typeset(Type::META)
        .child(
            div()
                .flex_none()
                .text_color(palette.mute)
                .child(SharedString::from(format!("{} =", entry.key))),
        )
        .child(
            div()
                .min_w_0()
                .child(SharedString::from(entry.value.to_string())),
        )
}

/// Every key the engine holds, by name.
fn held(view: &SettingsView, palette: Palette) -> Div {
    let listed = view.listing == Listing::Listed;
    v_flex()
        .gap(space::S2)
        .child(label("WHAT THE ENGINE HOLDS", palette))
        .children(view.entries.iter().map(|each| entry(each, palette)))
        .children(
            (listed && view.entries.is_empty())
                .then(|| note("The engine was started with nothing set.", palette)),
        )
        .children(listed.then(|| {
            note(
                "Each key is written as a setup file writes it. A key or token is never \
                 shown. The app starts the engine with the parts of the file a chat uses, \
                 so the rest of the file is not listed, and neither are the models of a \
                 ChatGPT plan.",
                palette,
            )
        }))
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
    let asked = shown.chat.as_ref().filter(|chat| chat.asks);
    v_flex()
        .track_focus(shown.focus)
        .flex_1()
        .min_h_0()
        .children(asked.map(|chat| waiting(chat, palette, cx)))
        .child(list(shown, palette, cx))
        .into_any_element()
}

/// Everything in the pane that scrolls.
fn list(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> AnyElement {
    div()
        .id("settings-pane")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(space::S7)
        .py(space::S6)
        .child(
            v_flex()
                .gap(space::S6)
                .child(head(shown, palette, cx))
                .child(
                    div()
                        .px(space::S4)
                        .py(space::S3)
                        .rounded(size::RADIUS)
                        .bg(palette.surf)
                        .border_1()
                        .border_color(palette.line)
                        .child(note(
                            "Settings are shown here and cannot be changed here yet. The \
                             model and the effort are changed under the message box.",
                            palette,
                        )),
                )
                .child(held(shown.view, palette))
                .child(record(shown, palette)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;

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
        assert_eq!(whose(Some(&own)), "The app's own file.");
        assert!(whose(None).contains("without a setup file"));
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
