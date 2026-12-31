//! The sidebar's list of chats: the one that is open, and the saved ones.
//!
//! The list is drawn from what the library publishes. Every press goes
//! back to the window as a call, and from there to the library as an
//! intent or to the shell as an event: the sidebar changes nothing itself.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use acton_ai::attention::Standing;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, MoveDown, MoveUp};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, FocusHandle, SharedString, Stateful, Window, div};

use super::chat_lines::{self, Does, Line, Of, Step, Stop};
use super::copy::CopyButton;
use super::found::{self, Finding, Found};
use super::put_by::WrittenIn;
use super::window::{ChatWindow, StopTurn};
use super::{calling, format, scrolls};
use crate::library::{ChatId, LibraryView, Listed};
use crate::open_chats::{OpenId, OpenNow, OpenOne, Stands};
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// Everything the list shows.
pub(super) struct Shown<'a> {
    /// The saved chats, and what the library last could not do.
    pub(super) saved: &'a LibraryView,
    /// The chat this window has open as the list has it, once its first
    /// turn is saved.
    pub(super) open: Option<&'a Listed>,
    /// How the other chats stand that go on without the person, or have
    /// ended without them.
    pub(super) others: &'a HashMap<ChatId, Standing>,
    /// The chats that are open in the engine.
    pub(super) open_now: &'a OpenNow,
    /// Those among them that are at work and not saved yet.
    pub(super) unlisted: Vec<Unlisted>,
    /// The folder the tools work in. `None` without tools.
    pub(super) folder: Option<String>,
    /// The name of the chat that is open: its title, or how it begins.
    pub(super) title: String,
    /// The other chats in which something waits that was not sent.
    pub(super) waits_in: &'a HashSet<WrittenIn>,
    /// Where the open chat was started, when that is another folder than
    /// the one this window's tools work in.
    pub(super) folder_note: Option<String>,
    /// How many turns the chat that is open has.
    pub(super) turns: usize,
    /// How the chat that is open stands.
    pub(super) shows: calling::Shows,
    /// Whether the chat goes back or to another engine just now. It stays
    /// until that is done.
    pub(super) moving: bool,
    /// The chat the person asked to delete, until they say yes or no.
    pub(super) confirming: Option<&'a ChatId>,
    /// The chat the person is giving a title, and the field they type in.
    pub(super) renaming: Option<(&'a ChatId, &'a Entity<InputState>)>,
    /// Why a chat was not opened, until the person has read it.
    pub(super) note: Option<&'a SharedString>,
    /// The chats whose earlier versions are shown.
    pub(super) unfolded: &'a HashSet<ChatId>,
    /// Whether there are chats to find.
    pub(super) can_find: bool,
    /// The field that finds a chat.
    pub(super) finding: &'a Finding,
    /// Where the keys are in the earlier versions of the open chat.
    pub(super) versions: &'a Stop,
    /// What has the keyboard while somebody thinks of deleting a chat: the
    /// answer that keeps it.
    pub(super) keep: &'a FocusHandle,
    /// What is typed there, and what it finds. `None` when nothing is
    /// typed.
    pub(super) found: Option<(SharedString, Found<'a>)>,
    /// The time now, in seconds since 1970, for saying how long ago.
    pub(super) now: u64,
}

/// A chat that works and is in no list yet: its first answer is still on its
/// way.
pub(super) struct Unlisted {
    pub(super) id: OpenId,
    pub(super) name: String,
    pub(super) shows: calling::Shows,
}

impl Shown<'_> {
    /// How a chat in the list stands.
    fn standing_of(&self, chat: &ChatId) -> calling::Shows {
        let one = self.open_now.saved(chat);
        calling::Shows {
            standing: self.others.get(chat).copied().unwrap_or_default(),
            for_room: one.is_some_and(OpenOne::waits_for_room),
        }
    }

    /// Whether this engine has the chat open, so that no other window can.
    fn is_open_here(&self, chat: &ChatId) -> bool {
        let one = self.open_now.saved(chat);
        one.is_some_and(|one| one.stands != Stands::Failed)
    }

    /// Whether opening the chat takes it to another folder.
    fn goes_elsewhere(&self, chat: &Listed) -> bool {
        chat.folder
            .as_deref()
            .is_some_and(|folder| Some(folder) != self.folder.as_deref())
    }

    /// What a press on a chat of the list does.
    fn opening(&self, chat: &Listed) -> &'static str {
        if self.moving {
            "In a moment. This chat is still being changed."
        } else if self.is_open_here(&chat.id) {
            "Goes on with this chat, as it is now. What runs in the one that is open goes on."
        } else if chat.elsewhere {
            // It can still be tried: the other window may have closed since.
            "Another window has this chat open. Close it there first."
        } else if self.goes_elsewhere(chat) {
            "Goes on with this chat in its own folder. What runs in the one that is open goes on."
        } else {
            "Goes on with this chat. What runs in the one that is open goes on."
        }
    }
}

/// What the button says that deletes a chat which stands as `standing`. One
/// that is `open` here is not deleted.
const fn deleting(open: bool, standing: Standing) -> &'static str {
    match (open, standing) {
        (false, _) => "Asks first.",
        (true, Standing::Working | Standing::NeedsAnswer) => {
            "This chat is still at work. Stop what runs in it first."
        }
        (true, _) => {
            "This chat is still open, because something in it waits for you. See to that first."
        }
    }
}

fn label(text: &'static str, palette: Palette) -> Div {
    div()
        .typeset(Type::LABEL)
        .text_color(palette.mute)
        .child(text)
}

/// The field a title is typed in, with the two ways out of it. `Enter`
/// in the field saves too.
fn title_field(
    chat: &ChatId,
    input: &Entity<InputState>,
    name: &str,
    cx: &Context<ChatWindow>,
) -> Div {
    v_flex()
        .gap(space::S2)
        .child(
            Input::new(input)
                .small()
                .aria_label(format!("A title for the chat {name}")),
        )
        .child(
            h_flex()
                .gap(space::S3)
                .child(
                    Button::new(SharedString::from(format!("rename-yes-{chat}")))
                        .label("Save")
                        .accessibility_label(format!("Save the title of the chat {name}"))
                        .tooltip("With nothing typed, the chat is named by how it begins.")
                        .primary()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.rename(window, cx))),
                )
                .child(
                    Button::new(SharedString::from(format!("rename-no-{chat}")))
                        .label("Cancel")
                        .accessibility_label(format!("Leave the title of the chat {name} as it is"))
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.keep_name(window, cx))),
                ),
        )
}

/// The field for `chat`'s title, when that is the chat being renamed.
fn renaming<'a>(shown: &Shown<'a>, chat: &ChatId) -> Option<&'a Entity<InputState>> {
    shown
        .renaming
        .filter(|(renamed, _)| *renamed == chat)
        .map(|(_, input)| input)
}

/// The chat that is open, as a card. It is always there, also for a chat
/// in which nothing was said yet and which is therefore not saved. Once
/// it is saved it can be given a title here.
///
/// How the chat stands takes the place of how long it is, while there is
/// something to say about it.
fn open_card(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let state = calling::mark(shown.shows, palette).unwrap_or_else(|| {
        div()
            .min_w_0()
            .truncate()
            .typeset(Type::META)
            .text_color(palette.mute)
            .child(format::turn_count(shown.turns))
    });
    let card = v_flex()
        .px(space::S3)
        .py(space::S3)
        .gap(space::S1)
        .rounded(size::RADIUS)
        .bg(palette.surf)
        .border_1()
        .border_color(palette.line);
    let Some(open) = shown.open else {
        return card
            .child(name_line(&shown.title, Type::UI_STRONG))
            .child(state);
    };
    if let Some(input) = renaming(shown, &open.id) {
        return card.child(title_field(&open.id, input, &shown.title, cx));
    }
    let renamed = open.clone();
    card.child(name_line(&shown.title, Type::UI_STRONG))
        .children(shown.folder_note.clone().map(|note| {
            div()
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .child(note)
        }))
        .child(
            h_flex()
                .gap(space::S2)
                // The button's last letter comes nearer to the card's edge.
                .mr(-space::S2)
                .justify_between()
                .child(state)
                .child(
                    Button::new("rename-open-chat")
                        .label("Rename")
                        .accessibility_label(format!("Give the chat {} a title", shown.title))
                        .ghost()
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask_rename(&renamed, window, cx);
                        })),
                ),
        )
}

fn name_line(name: &str, face: Type) -> Div {
    div()
        .typeset(face)
        .truncate()
        .child(SharedString::from(name.to_owned()))
}

/// The question a deletion asks, which says what goes for good.
const fn delete_question(has_unsent: bool) -> &'static str {
    if has_unsent {
        "Delete this chat? It cannot be brought back. The message you have not sent goes with it."
    } else {
        "Delete this chat? It cannot be brought back."
    }
}

/// Asks before anything is gone.
fn confirm(
    chat: &Listed,
    name: &str,
    has_unsent: bool,
    stays: Option<String>,
    keep: &FocusHandle,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Div {
    let gone = chat.id.clone();
    v_flex()
        .gap(space::S2)
        .child(
            div()
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .child(delete_question(has_unsent)),
        )
        .children(stays.map(|stays| {
            div()
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(stays)
        }))
        .child(
            h_flex()
                .gap(space::S3)
                .child(
                    Button::new(SharedString::from(format!("delete-yes-{}", chat.id)))
                        .label("Delete")
                        .accessibility_label(format!("Delete the chat {name} for good"))
                        .danger()
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.delete(&gone, window, cx);
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("delete-no-{}", chat.id)))
                        .track_focus(keep)
                        .label("Keep")
                        .accessibility_label(format!("Keep the chat {name}"))
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.keep(window, cx))),
                ),
        )
}

/// The button the keys are at in a line, with what has the keyboard then.
/// `None` for the lines they are not at.
type AtButton<'a> = Option<(Does, &'a FocusHandle)>;

/// `button`, for what it `does` with a line. Only the one the keys are at is a
/// stop for `Tab`, so that a list of a hundred chats is passed with one press.
fn in_line(button: Button, does: Does, at: AtButton<'_>) -> Button {
    match at {
        Some((here, focus)) if here == does => button.track_focus(focus),
        _ => button.tab_stop(false),
    }
}

/// What a chat that was found shows beside what every row does.
struct Hit {
    /// Whether the keys are at it.
    marked: bool,
    /// Why it was found, where its name does not say it.
    why: Vec<String>,
}

/// One saved chat. The whole row opens it for a pointer, and the buttons
/// do the same for the keyboard and for a screen reader.
fn row(
    chat: &Listed,
    hit: Option<&Hit>,
    at: AtButton<'_>,
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Stateful<Div> {
    let name = format::entry_name(chat);
    // What opens on a chat at the edge of the list is brought into view.
    let in_view = |content| shown.finding.reveal.part(&chat.id.to_string(), content);
    let row = v_flex()
        .id(SharedString::from(format!("chat-{}", chat.id)))
        .px(space::S3)
        .py(space::S3)
        .gap(space::S1)
        .rounded(size::RADIUS)
        .when(hit.is_some_and(|hit| hit.marked), |row| {
            row.bg(palette.wash(palette.ink))
        });
    if let Some(input) = renaming(shown, &chat.id) {
        let field = title_field(&chat.id, input, &name, cx);
        return row.bg(palette.surf).child(in_view(field));
    }
    let row = match hit {
        // What was found may be at the end of the name.
        Some(_) => row.child(
            div()
                .typeset(Type::UI)
                .child(SharedString::from(name.clone())),
        ),
        None => row.child(name_line(&name, Type::UI)),
    };
    let has_unsent = shown.waits_in.contains(&Some(chat.id.clone()));
    if shown.confirming == Some(&chat.id) {
        let stays = stays(shown, chat);
        let question = confirm(chat, &name, has_unsent, stays, shown.keep, palette, cx);
        return row.bg(palette.wash(palette.warn)).child(in_view(question));
    }
    let (picked, by_button, asked) = (chat.clone(), chat.clone(), chat.id.clone());
    let renamed = chat.clone();
    let tooltip = shown.opening(chat);
    let shows = shown.standing_of(&chat.id);
    let works = shown.is_open_here(&chat.id);
    let meta = if shows.standing != Standing::Quiet {
        format::beside_standing(chat)
    } else if works {
        format::chat_meta(chat, shown.now)
    } else {
        format::entry_meta(chat, shown.now)
    };
    let why = hit.map(|hit| hit.why.as_slice()).unwrap_or_default();
    let row = row
        .children(why.iter().map(|why| {
            div()
                .typeset(Type::SMALL)
                .text_color(palette.text)
                .child(SharedString::from(why.clone()))
        }))
        .child(
            h_flex()
                .gap(space::S3)
                .children(calling::mark(shows, palette).map(Styled::flex_none))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .typeset(Type::META)
                        .text_color(palette.mute)
                        .child(meta),
                ),
        )
        .when(has_unsent, |row| {
            row.child(
                div()
                    .typeset(Type::META)
                    .text_color(palette.brand)
                    .child("a message not sent yet"),
            )
        })
        .child(
            h_flex()
                // The words of the first button stand under the name.
                .ml(-space::S3)
                .gap(space::S1)
                .child(in_line(
                    Button::new(SharedString::from(format!("open-{}", chat.id)))
                        .label("Open")
                        .accessibility_label(format!(
                            "Open the chat {name}{}",
                            calling::spoken(shows)
                        ))
                        .tooltip(tooltip)
                        .ghost()
                        .small()
                        .disabled(shown.moving)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // The row under the button hears the same
                            // click.
                            cx.stop_propagation();
                            this.back_to_the_chat(window, cx);
                            this.open_saved(&by_button, cx);
                        })),
                    Does::Open,
                    at,
                ))
                .child(in_line(
                    Button::new(SharedString::from(format!("rename-{}", chat.id)))
                        .label("Rename")
                        .accessibility_label(format!("Give the chat {name} a title"))
                        .ghost()
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.ask_rename(&renamed, window, cx);
                        })),
                    Does::Rename,
                    at,
                ))
                .child(in_line(
                    Button::new(SharedString::from(format!("delete-{}", chat.id)))
                        .label("Delete")
                        .accessibility_label(format!("Delete the chat {name}"))
                        .tooltip(deleting(works, shows.standing))
                        .ghost()
                        .small()
                        .disabled(works)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.ask_delete(&asked, window, cx);
                        })),
                    Does::Delete,
                    at,
                )),
        );
    if shown.moving {
        return row;
    }
    row.cursor_pointer()
        .hover(|row| row.bg(palette.surf))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.back_to_the_chat(window, cx);
            this.open_saved(&picked, cx);
        }))
}

/// Which chats stay with some of the messages of one that is deleted.
fn stays(shown: &Shown<'_>, chat: &Listed) -> Option<String> {
    let shared = shown
        .saved
        .shared
        .as_ref()
        .filter(|shared| shared.chat == chat.id)?;
    let chats = shown.saved.chats.iter();
    let names: Vec<String> = chats
        .filter(|chat| shared.also_in.contains(&chat.id))
        .map(format::entry_name)
        .collect();
    format::stays(&names)
}

/// The button that shows the `count` earlier versions of a chat, or puts them
/// away.
fn versions(
    of: &ChatId,
    count: usize,
    at: AtButton<'_>,
    shown: &Shown<'_>,
    cx: &Context<ChatWindow>,
) -> Div {
    let chat = of.clone();
    let button = Button::new(SharedString::from(format!("versions-{of}")))
        .label(format::versions(count, shown.unfolded.contains(of)))
        .tooltip("What the chat held before you went back to an earlier message.")
        .ghost()
        .small()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.unfold_versions(&chat, cx);
        }));
    h_flex().child(in_line(button, Does::Open, at))
}

/// Something the list has a line for.
enum Entry<'a> {
    /// A chat that is at work and not saved yet.
    Unlisted(&'a Unlisted),
    /// A chat that was found.
    Hit(&'a Listed, Hit),
    /// A saved chat.
    Chat(&'a Listed),
    /// The button for the earlier versions of a chat, and how many there are.
    Versions(&'a ChatId, usize),
    /// One of those versions.
    Version(&'a Listed),
}

impl Entry<'_> {
    /// The line as the keys go through it.
    fn line(&self, shown: &Shown<'_>) -> Line {
        let (of, does): (_, &[_]) = match self {
            Self::Unlisted(chat) => (Of::Unlisted(chat.id.clone()), &[Does::Open]),
            Self::Versions(of, _) => (Of::Versions((*of).clone()), &[Does::Open]),
            Self::Hit(chat, _) | Self::Chat(chat) | Self::Version(chat) => {
                let asks =
                    shown.confirming == Some(&chat.id) || renaming(shown, &chat.id).is_some();
                let does: &[_] = if asks {
                    &[]
                } else if shown.is_open_here(&chat.id) {
                    &[Does::Open, Does::Rename]
                } else {
                    // Also while a chat is being changed and none can be
                    // opened: that is over in a moment, and until then the
                    // key must not mean another button.
                    &[Does::Open, Does::Rename, Does::Delete]
                };
                (Of::Chat(chat.id.clone()), does)
            }
        };
        Line { of, does }
    }

    fn draw(
        &self,
        at: AtButton<'_>,
        shown: &Shown<'_>,
        palette: Palette,
        cx: &Context<ChatWindow>,
    ) -> Div {
        match self {
            Self::Unlisted(chat) => unlisted(chat, at, shown, palette, cx),
            Self::Hit(chat, hit) => div().child(row(chat, Some(hit), at, shown, palette, cx)),
            Self::Chat(chat) => div().child(row(chat, None, at, shown, palette, cx)),
            Self::Versions(of, count) => versions(of, *count, at, shown, cx),
            // Set in, because they belong to the chat above.
            Self::Version(chat) => div()
                .pl(space::S4)
                .child(row(chat, None, at, shown, palette, cx)),
        }
    }
}

/// Entries as they are drawn, with the lines the keys go through.
fn drawn(
    entries: &[Entry<'_>],
    stop: &Stop,
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> (Vec<Div>, Vec<Line>) {
    let lines: Vec<Line> = entries.iter().map(|entry| entry.line(shown)).collect();
    let keys = stop.at.place(&lines);
    let drawn = entries.iter().enumerate().map(|(place, entry)| {
        let at = keys
            .filter(|(here, _)| *here == place)
            .map(|(_, does)| (does, &stop.focus));
        entry.draw(at, shown, palette, cx)
    });
    (drawn.collect(), lines)
}

/// The earlier versions of a chat, behind a button that says how many there
/// are. Nothing for a chat without any.
fn versions_of<'a>(of: &'a ChatId, shown: &Shown<'a>) -> Vec<Entry<'a>> {
    let chats = shown.saved.chats.iter();
    let earlier: Vec<&Listed> = chats
        .filter(|chat| chat.under.as_ref() == Some(of))
        // The one that is open has its card.
        .filter(|chat| shown.open.map(|open| &open.id) != Some(&chat.id))
        .collect();
    let open = shown.unfolded.contains(of);
    let button = (!earlier.is_empty()).then_some(Entry::Versions(of, earlier.len()));
    let seen = earlier
        .into_iter()
        // One that is at work, or has news, is always seen.
        .filter(|chat| open || shown.standing_of(&chat.id).standing != Standing::Quiet);
    button.into_iter().chain(seen.map(Entry::Version)).collect()
}

/// What went wrong last, with a way to put it away.
fn notice(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Option<Div> {
    let said = shown.note.cloned().or_else(|| {
        shown
            .saved
            .notice
            .as_ref()
            .map(|notice| format::library_notice(notice).into())
    })?;
    Some(
        v_flex()
            .px(space::S3)
            .gap(space::S2)
            .child(scrolls::short(
                "chats-notice",
                size::SIDE_NOTE,
                div()
                    .typeset(Type::SMALL)
                    .text_color(palette.warn)
                    .child(said),
            ))
            .child(
                h_flex().child(
                    Button::new("chats-notice-read")
                        .label("OK")
                        .accessibility_label("Put the note about the saved chats away")
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.read_note(cx))),
                ),
            ),
    )
}

/// What is left of the chats the person deleted, every path of it, with a
/// way to take the list along and one to put it away.
fn remains(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Option<Div> {
    let left = &shown.saved.remains;
    if left.is_empty() {
        return None;
    }
    let copied = left.join("\n");
    Some(
        v_flex()
            .px(space::S3)
            .gap(space::S2)
            .typeset(Type::SMALL)
            .child(
                div()
                    .text_color(palette.warn)
                    .child(format::remains(left.len())),
            )
            .child(scrolls::short(
                "chat-remains",
                size::REMAINS,
                v_flex().gap(space::S2).text_color(palette.text).children(
                    left.iter()
                        .map(|said| div().child(SharedString::from(Arc::clone(said)))),
                ),
            ))
            .child(
                h_flex()
                    .gap(space::S2)
                    .child(
                        CopyButton::new("chat-remains-copy", "Copy the list", move || {
                            copied.clone()
                        })
                        .spoken("Copy the list of what is left of deleted chats"),
                    )
                    .child(
                        Button::new("chat-remains-read")
                            .label("OK")
                            .accessibility_label("Put the list of what is left away")
                            .outline()
                            .small()
                            .on_click(cx.listener(|this, _, _, _| this.read_remains())),
                    ),
            ),
    )
}

/// The field that finds a saved chat, with what there is to say of what it
/// found. The keys go through the list while the person types.
fn finder(lines: &[Line], shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let (above, below) = (lines.to_vec(), lines.to_vec());
    let says = shown.found.as_ref().map(|(_, found)| found.says());
    v_flex()
        .gap(space::S2)
        .child(
            div()
                .capture_action(cx.listener(move |this, _: &MoveUp, window, cx| {
                    this.step_saved(&above, Step::Up, window, cx);
                }))
                .capture_action(cx.listener(move |this, _: &MoveDown, window, cx| {
                    this.step_saved(&below, Step::Down, window, cx);
                }))
                .child(
                    Input::new(&shown.finding.input)
                        .small()
                        .aria_label(found::FIND),
                ),
        )
        .children(says.map(|says| {
            div()
                .px(space::S3)
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(says)
        }))
}

/// What the list has: the chats that were found, each by itself, with the one
/// the keys are at, or all of them.
fn entries<'a>(shown: &'a Shown<'a>) -> Vec<Entry<'a>> {
    let Some((words, found)) = &shown.found else {
        return all(shown);
    };
    let at = found.place(shown.finding.stop.at.chat());
    let chats = found.chats.iter().enumerate();
    chats
        .map(|(place, chat)| {
            let hit = Hit {
                marked: place == at,
                why: found::why(chat, &format::entry_name(chat), words),
            };
            Entry::Hit(chat, hit)
        })
        .collect()
}

/// The chats that are not saved yet, and the saved ones, the one used last
/// first, each with its earlier versions. The one that is open has its card.
fn all<'a>(shown: &'a Shown<'a>) -> Vec<Entry<'a>> {
    let saved = shown.saved.chats.iter();
    let saved = saved
        .filter(|chat| chat.under.is_none())
        .filter(|chat| shown.open.map(|open| &open.id) != Some(&chat.id))
        .flat_map(|chat| std::iter::once(Entry::Chat(chat)).chain(versions_of(&chat.id, shown)));
    let unlisted = shown.unlisted.iter().map(Entry::Unlisted);
    unlisted.chain(saved).collect()
}

/// A chat that is at work and not saved yet. There is nothing to rename or
/// to delete.
fn unlisted(
    chat: &Unlisted,
    at: AtButton<'_>,
    shown: &Shown<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Div {
    let (id, name) = (chat.id.clone(), &chat.name);
    v_flex()
        .px(space::S3)
        .py(space::S3)
        .gap(space::S1)
        .child(name_line(name, Type::UI))
        .children(calling::mark(chat.shows, palette))
        .child(
            h_flex().ml(-space::S3).child(in_line(
                Button::new(SharedString::from(format!("open-{id}")))
                    .label("Open")
                    .accessibility_label(format!(
                        "Open the chat {name}{}",
                        calling::spoken(chat.shows)
                    ))
                    .tooltip("Goes on with this chat, as it is now.")
                    .ghost()
                    .small()
                    .disabled(shown.moving)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.back_to_the_chat(window, cx);
                        this.go_to(&id, cx);
                    })),
                Does::Open,
                at,
            )),
        )
}

/// What the window does when a key goes one step through some lines.
type Go = fn(&mut ChatWindow, &[Line], Step, &Window, &mut Context<ChatWindow>);

/// `list`, which hears the keys that go through its `lines`.
fn heard(list: Div, lines: Vec<Line>, go: Go, cx: &Context<ChatWindow>) -> Div {
    let this = cx.weak_entity();
    chat_lines::heard(list, move |step, window, cx| {
        // An error means that the window has closed.
        let _ = this.update(cx, |this, cx| go(this, &lines, step, window, cx));
    })
}

/// The chats, as they stand in the sidebar between the folder and the
/// sign-in: a way to a new chat, the chat that is open, and the saved
/// ones, the one used last first.
pub(super) fn panel(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    // A chat in which nothing was said is a new chat already.
    let fresh = shown.turns == 0;
    let waits = shown.waits_in.contains(&None);
    let (chats, lines) = drawn(&entries(shown), &shown.finding.stop, shown, palette, cx);
    let keys = shown.finding.stop.at.place(&lines).map(|(place, _)| place);
    let chats = chats.into_iter().enumerate().map(|(place, line)| {
        if keys == Some(place) {
            shown.finding.reveal.part(found::AT_THE_KEYS, line)
        } else {
            line
        }
    });
    let list = v_flex().id("saved-chats").gap(space::S1).children(chats);
    let list = scrolls::within(
        div().flex_1().min_h_0(),
        shown.finding.reveal.scrolled(),
        list,
    );
    let earlier = shown.open.map(|open| versions_of(&open.id, shown));
    let of_the_open = earlier
        .filter(|entries| !entries.is_empty())
        .map(|entries| {
            let (chats, lines) = drawn(&entries, shown.versions, shown, palette, cx);
            let list = v_flex().gap(space::S1).children(chats);
            heard(list, lines, ChatWindow::step_versions, cx)
        });
    v_flex()
        .flex_1()
        .min_h_0()
        .gap(space::S3)
        .child(
            Button::new("new-chat")
                .label(if waits { "New chat •" } else { "New chat" })
                .tooltip(if shown.moving {
                    "In a moment. This chat is still being changed."
                } else if fresh {
                    "This is a new chat already."
                } else if waits {
                    "Goes back to the new chat with the message you have not sent."
                } else {
                    "Starts a chat with nothing in it (Ctrl N). What runs in the one that is open \
                     goes on."
                })
                .outline()
                .small()
                .disabled(shown.moving || fresh)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.back_to_the_chat(window, cx);
                    this.new_chat(cx);
                })),
        )
        .child(open_card(shown, palette, cx))
        .children(of_the_open)
        .children(format::keeps_note(shown.saved.keeps).map(|note| {
            div()
                .px(space::S3)
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(note)
        }))
        .children(notice(shown, palette, cx))
        .children(remains(shown, palette, cx))
        .when(shown.can_find, |panel| {
            panel.child(
                div()
                    .px(space::S3)
                    .pt(space::S3)
                    .child(label("SAVED CHATS", palette)),
            )
        })
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .gap(space::S3)
                .on_action(cx.listener(|this, _: &StopTurn, window, cx| {
                    this.leave_the_found(window, cx);
                }))
                .when(shown.can_find, |chats| {
                    chats.child(finder(&lines, shown, palette, cx))
                })
                .child(heard(list, lines, ChatWindow::step_saved, cx)),
        )
}
