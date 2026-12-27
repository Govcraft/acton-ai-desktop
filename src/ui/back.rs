//! Putting files back to how they were before a message: the button on each
//! message, and the card under it that says what would go back and what
//! came of it.
//!
//! The card opens with nothing done. It lists what goes back, what stays
//! and why, and what nobody can put back, and only its own button does it.
//! Enter in the message box never does. The words are made by functions
//! that know nothing of a window.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use acton_ai::approval::make_safe;
use acton_ai::kept_files::{FileChange, FileNow, FileWas, NotKept, WhyLeft};
use acton_ai::session::back::Work;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, Window, div};

use super::calls::{Tooling, label};
use super::format;
use super::window::ChatWindow;
use crate::chat::{Back, Did, Done, EntryId, Offer, PutFile, Stands};
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// What the button on a message says.
pub const NAME: &str = "Go back";

/// What the card says when nobody said in time what went back.
const UNKNOWN: &str = "It is not known which files went back: there was no answer in time. Some \
                       may still be on their way. The model is told to read files again before it \
                       changes them. Looking again shows how they are now.";

/// What the card says about a chat that goes back.
const KEPT: &str = "If the chat goes back, it goes on from before this message, which comes back to \
                    the message box. What the chat holds from here on is kept as an earlier \
                    version.";

/// What the transcript needs to draw going back in a chat that has it.
#[derive(Clone)]
pub struct Returns {
    /// The message the person looks at, and how that stands.
    pub open: Option<Rc<Back>>,
    /// The files the person marked to go back too.
    pub marked: Rc<[PathBuf]>,
    /// The folder the chat works in. A file in it is named from there.
    pub folder: Option<Arc<Path>>,
    /// The person's home folder.
    pub home: Option<Arc<Path>>,
    /// Whether the chat itself can go back, which takes a saved one.
    pub chat: bool,
    /// Whether something runs, so that nothing can go back.
    pub busy: bool,
}

/// `1 file`, `3 files`.
fn many(number: usize, one: &str, more: &str) -> String {
    let what = if number == 1 { one } else { more };
    format!(
        "{} {what}",
        format::count(u64::try_from(number).unwrap_or(u64::MAX))
    )
}

/// A file as the window names it: from the chat's folder where it is in it.
#[must_use]
pub fn name(path: &Path, folder: Option<&Path>, home: Option<&Path>) -> String {
    let inside = folder.and_then(|folder| path.strip_prefix(folder).ok());
    let name = match inside {
        Some(rest) if !rest.as_os_str().is_empty() => rest.display().to_string(),
        _ => format::folder(path, home),
    };
    make_safe(&name).replace('\n', " ")
}

/// What going back does to a file, or why it stays.
#[must_use]
pub const fn fate(was: FileWas, now: FileNow) -> &'static str {
    match (now, was) {
        (FileNow::AsLeft, FileWas::Absent) => "made by the model, so it is removed",
        (FileNow::CommandToo, FileWas::Absent) => {
            "made by the model and changed by a command, so it is removed"
        }
        (FileNow::AsLeft, _) => "to how it was",
        (FileNow::CommandToo, _) => "to how it was, and what a command changed in it goes too",
        (FileNow::ChangedSince, _) => "changed by you or another program",
        (FileNow::Gone, _) => "removed by you or another program",
        (FileNow::NotKept(why), _) => not_kept(why),
        _ => "stays as it is",
    }
}

const fn not_kept(why: NotKept) -> &'static str {
    match why {
        NotKept::TooLarge => "no copy: the file was too large",
        NotKept::NoRoom => "no copy: the disk was full",
        NotKept::NotWritten => "no copy: it could not be written",
        NotKept::Unreadable => "no copy: the file could not be read",
        NotKept::NotAFile => "no copy: it was no ordinary file",
        NotKept::TooSlow => "no copy: it was not made in time",
        _ => "no copy was made",
    }
}

/// Why a file stayed as it was.
#[must_use]
pub fn stayed(why: &WhyLeft) -> String {
    match why {
        WhyLeft::ChangedSince => "changed since by you or another program".to_owned(),
        WhyLeft::Gone => "removed since by you or another program".to_owned(),
        WhyLeft::ChangedAgain => "changed again after the list was made".to_owned(),
        WhyLeft::NotKept(why) => not_kept(*why).to_owned(),
        WhyLeft::NowNotKept(_) => {
            "what it is now could not be copied, so this could not have been undone".to_owned()
        }
        WhyLeft::ThroughALink => "a link leads to another place now".to_owned(),
        WhyLeft::Failed { why } => format!("failed: {}", make_safe(why).replace('\n', " ")),
        _ => "it could not be put back".to_owned(),
    }
}

/// What going back does not undo, a sentence for each.
#[must_use]
pub fn limits(work: &Work) -> Vec<String> {
    let others = (work.others > 0).then(|| {
        format!(
            "What commands and tools of other programs changed is not undone. The model used \
             them {} after this message.",
            many(work.others, "time", "times")
        )
    });
    let unknown = (work.unknown > 0).then(|| {
        format!(
            "What {} changed is not known, because no copies are on record. Files changed \
             there stay as they are.",
            many(work.unknown, "answer", "answers")
        )
    });
    let facts = (work.facts > 0).then(|| {
        format!(
            "{} to project memory after this message {}.",
            many(work.facts, "change", "changes"),
            if work.facts == 1 { "stays" } else { "stay" }
        )
    });
    [others, unknown, facts].into_iter().flatten().collect()
}

/// What can go back to an earlier message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GoesBack {
    /// The chat, which takes a saved one.
    pub chat: bool,
    /// The files, which takes copies of them.
    pub files: bool,
}

impl GoesBack {
    /// Whether anything can.
    #[must_use]
    pub const fn any(self) -> bool {
        self.chat || self.files
    }
}

/// What the person can have go back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// The chat, with the files as they are now.
    Chat,
    /// The files, with the chat as it is now.
    Files,
    /// Both.
    Both,
}

/// What there is to pick from, and what the button for each says: `files`
/// files can go back, and the chat can where `chat` says so.
#[must_use]
pub fn choices(files: usize, chat: bool) -> Vec<(Choice, String)> {
    let named = many(files, "file", "files");
    match (files, chat) {
        (0, false) => Vec::new(),
        (0, true) => vec![(Choice::Chat, "Take the chat back".to_owned())],
        (_, false) => vec![(Choice::Files, format!("Put {named} back"))],
        (_, true) => vec![
            (Choice::Both, format!("The chat and {named}")),
            (Choice::Chat, "Only the chat".to_owned()),
            (Choice::Files, format!("Only {named}")),
        ],
    }
}

/// What putting it back made of a file.
const fn became(file: &PutFile) -> &'static str {
    if file.there {
        "there as it was"
    } else {
        "removed, because it was not there then"
    }
}

/// What was done, in one line.
#[must_use]
pub fn outcome(done: &Done) -> String {
    let files = many(done.files.len(), "file", "files");
    match (done.files.len(), done.did) {
        (0, _) => "No file was changed.".to_owned(),
        (1, Did::PutBack) => format!("{files} is as it was before this message."),
        (_, Did::PutBack) => format!("{files} are as they were before this message."),
        (1, Did::Undid) => format!("Undone. {files} is as it was before it was put back."),
        (_, Did::Undid) => format!("Undone. {files} are as they were before they were put back."),
    }
}

/// The button on a message that opens the card.
pub fn button(at: &EntryId, turn: usize, tooling: &Tooling) -> Option<Button> {
    let returns = tooling.returns.as_ref()?;
    let at = at.clone();
    Some(
        press(
            format!("back-{turn}"),
            NAME,
            tooling,
            move |this, app, cx| {
                this.go_back(at.clone(), app, cx);
            },
        )
        .accessibility_label(format!("Go back to before turn {turn}"))
        .ghost()
        .xsmall()
        .disabled(returns.busy),
    )
}

/// A button that tells the window something.
fn press(
    id: String,
    text: impl Into<SharedString>,
    tooling: &Tooling,
    does: impl Fn(&mut ChatWindow, &mut Window, &mut Context<ChatWindow>) + 'static,
) -> Button {
    let window = tooling.window.clone();
    Button::new(SharedString::from(id))
        .label(text)
        .on_click(move |_, app, cx| {
            // Fails only when the window has closed.
            let _ = window.update(cx, |this, cx| does(this, app, cx));
        })
}

/// The card under the message `at`, if that is the one it is about.
pub fn card(at: &EntryId, turn: usize, tooling: &Tooling, palette: Palette) -> Option<Div> {
    let returns = tooling.returns.as_ref()?;
    let open = returns.open.as_ref().filter(|open| open.at == *at)?;
    let close = |text: &'static str| {
        press(
            format!("back-close-{turn}"),
            text,
            tooling,
            ChatWindow::stay,
        )
        .ghost()
        .small()
    };
    let undo = |text: &'static str| {
        press(
            format!("back-undo-{turn}"),
            text,
            tooling,
            ChatWindow::undo_back,
        )
        .outline()
        .small()
    };
    let body = match &open.stands {
        Stands::Looking => vec![note("Looking at what was changed…", palette)],
        Stands::Going => vec![note("Putting files back…", palette)],
        Stands::Leaving(_) => vec![note("Taking the chat back…", palette)],
        Stands::Failed(why) => vec![
            note(format!("Not done: {}", make_safe(why)), palette),
            row([close("Close")]),
        ],
        Stands::Unknown => {
            let at = at.clone();
            let look = press(
                format!("back-look-{turn}"),
                "Look again",
                tooling,
                move |this, app, cx| this.go_back(at.clone(), app, cx),
            )
            .outline()
            .small()
            .disabled(returns.busy);
            vec![note(UNKNOWN, palette), row([look, close("Close")])]
        }
        Stands::Done(done) => {
            let left = done
                .left
                .iter()
                .map(|(path, why)| line(returns.name(path), stayed(why), palette));
            let put = done
                .files
                .iter()
                .map(|file| line(returns.name(&file.path), became(file), palette));
            [
                Some(div().typeset(Type::UI).child(outcome(done))),
                list("PUT BACK", put.collect(), palette),
                list("STAYED AS THEY WERE", left.collect(), palette),
                Some(row(done
                    .undo
                    .as_ref()
                    .map(|_| undo("Undo"))
                    .into_iter()
                    .chain([close("Close")]))),
            ]
            .into_iter()
            .flatten()
            .collect()
        }
        Stands::Offered(offer) => {
            let marked = offer
                .asks_for()
                .filter(|file| returns.marked.contains(&file.path))
                .count();
            let files = offer.goes_back().count() + marked;
            let picks = choices(files, returns.chat);
            let nothing = picks
                .is_empty()
                .then(|| note("There is no file to put back.", palette));
            let picks = picks.into_iter().map(|(choice, says)| {
                press(
                    format!("back-go-{turn}-{choice:?}"),
                    says,
                    tooling,
                    move |this, app, cx| match choice {
                        Choice::Chat => this.take_the_chat_back(app, cx),
                        Choice::Files => this.put_back(false, app, cx),
                        Choice::Both => this.put_back(true, app, cx),
                    },
                )
                .outline()
                .small()
                .disabled(returns.busy)
            });
            let undo = offer
                .undo
                .as_ref()
                .map(|_| undo("Undo the last going back").disabled(returns.busy));
            offered(offer, turn, returns, tooling, palette)
                .into_iter()
                .chain(returns.chat.then(|| note(KEPT, palette)))
                .chain(nothing)
                .chain([row(picks.chain(undo).chain([close("Stay here")]))])
                .collect()
        }
    };
    Some(
        v_flex()
            .ml(size::INDENT)
            .p(space::S4)
            .gap(space::S4)
            .rounded(size::RADIUS)
            .border_1()
            .border_color(palette.line)
            .child(
                div()
                    .typeset(Type::UI_STRONG)
                    .child("Go back to before this message"),
            )
            .children(body),
    )
}

impl Returns {
    fn name(&self, path: &Path) -> String {
        name(path, self.folder.as_deref(), self.home.as_deref())
    }
}

/// What the person can pick from, in lists.
fn offered(
    offer: &Offer,
    turn: usize,
    returns: &Returns,
    tooling: &Tooling,
    palette: Palette,
) -> Vec<Div> {
    let plain =
        |file: &FileChange| line(returns.name(&file.path), fate(file.was, file.now), palette);
    let named = offer.asks_for().enumerate().map(|(place, file)| {
        let marked = returns.marked.contains(&file.path);
        let (says, does) = if marked {
            ("Goes back too", "Leave")
        } else {
            ("Stays", "Put back")
        };
        let path = file.path.clone();
        let named = returns.name(&file.path);
        let mark = press(
            format!("back-mark-{turn}-{place}"),
            if marked {
                "Leave it"
            } else {
                "Put it back too"
            },
            tooling,
            move |this, _, cx| this.mark(&path, turn, cx),
        )
        .accessibility_label(format!("{does} {named}"))
        .ghost()
        .xsmall();
        line(
            named,
            format!("{says}: {}", fate(file.was, file.now)),
            palette,
        )
        .child(mark)
    });
    let limits = limits(&offer.work)
        .into_iter()
        .map(|says| note(says, palette));
    [
        list("GOES BACK", offer.goes_back().map(plain).collect(), palette),
        list("CHANGED AFTER THE MODEL", named.collect(), palette),
        list("STAYS", offer.stays().map(plain).collect(), palette),
    ]
    .into_iter()
    .flatten()
    .chain(limits)
    .collect()
}

/// Lines under a label. `None` where there are none.
fn list(name: &'static str, lines: Vec<Div>, palette: Palette) -> Option<Div> {
    (!lines.is_empty()).then(|| {
        v_flex()
            .gap(space::S1)
            .child(label(name, palette))
            .children(lines)
    })
}

/// A file, and what there is to say about it.
fn line(name: String, says: impl Into<SharedString>, palette: Palette) -> Div {
    h_flex()
        .flex_wrap()
        .items_center()
        .gap(space::S3)
        .child(div().min_w_0().typeset(Type::META).child(name))
        .child(
            div()
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(says.into()),
        )
}

fn note(says: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(palette.mute)
        .child(says.into())
}

fn row(buttons: impl IntoIterator<Item = Button>) -> Div {
    h_flex().flex_wrap().gap(space::S3).children(buttons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_from_the_folder_and_cannot_draw_outside_its_line() {
        let folder = Path::new("/home/dana/work");
        let home = Path::new("/home/dana");
        let named = |path: &str| name(Path::new(path), Some(folder), Some(home));

        assert_eq!(named("/home/dana/work/src/main.rs"), "src/main.rs");
        assert_eq!(named("/home/dana/other/a.txt"), "~/other/a.txt");
        assert_eq!(named("/etc/hosts"), "/etc/hosts");
        assert!(!named("/home/dana/work/a\nb\u{202e}c").contains(['\n', '\u{202e}']));
    }

    #[test]
    fn what_is_not_undone_is_said() {
        let mut work = Work::default();
        assert!(limits(&work).is_empty());

        work.others = 1;
        work.unknown = 2;
        work.facts = 1;
        let [others, unknown, facts] = &limits(&work)[..] else {
            panic!("a sentence for each");
        };
        assert!(others.contains("not undone") && others.contains("1 time "));
        assert!(unknown.contains("What 2 answers changed is not known"));
        assert!(facts.starts_with("1 change to project memory") && facts.ends_with("stays."));
    }

    #[test]
    fn a_file_the_model_made_is_said_to_be_removed() {
        for now in [FileNow::AsLeft, FileNow::CommandToo] {
            assert!(fate(FileWas::Absent, now).contains("removed"));
            assert!(!fate(FileWas::There, now).contains("removed"));
        }
    }

    #[test]
    fn only_what_can_go_back_is_there_to_pick() {
        let picks = |files, chat| -> Vec<Choice> {
            choices(files, chat)
                .into_iter()
                .map(|(choice, _)| choice)
                .collect()
        };
        assert_eq!(picks(0, false), []);
        assert_eq!(picks(0, true), [Choice::Chat]);
        assert_eq!(picks(2, false), [Choice::Files]);
        assert_eq!(picks(2, true), [Choice::Both, Choice::Chat, Choice::Files]);
    }

    #[test]
    fn the_buttons_say_how_many_files_go_back() {
        assert_eq!(choices(1, false)[0].1, "Put 1 file back");
        assert_eq!(choices(3, false)[0].1, "Put 3 files back");
        assert_eq!(choices(1, true)[0].1, "The chat and 1 file");
        assert_eq!(choices(3, true)[2].1, "Only 3 files");
    }

    #[test]
    fn what_came_of_it_is_said_for_going_back_and_for_undoing_it() {
        let came = |did, count: usize| {
            outcome(&Done {
                did,
                files: vec![
                    PutFile {
                        path: PathBuf::from("/work/notes.txt"),
                        there: true,
                    };
                    count
                ],
                left: Vec::new(),
                undo: None,
            })
        };
        assert_eq!(came(Did::PutBack, 0), "No file was changed.");
        assert_eq!(
            came(Did::PutBack, 1),
            "1 file is as it was before this message."
        );
        assert!(came(Did::PutBack, 2).starts_with("2 files are"));
        assert!(came(Did::Undid, 1).starts_with("Undone."));
    }

    #[test]
    fn a_reason_from_the_system_stays_on_its_line() {
        let why = WhyLeft::Failed {
            why: "no\nroom".to_owned(),
        };
        assert_eq!(stayed(&why), "failed: no room");
        assert!(
            stayed(&WhyLeft::NowNotKept(NotKept::NoRoom)).contains("could not have been undone")
        );
    }
}
