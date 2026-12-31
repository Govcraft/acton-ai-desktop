//! Going back to before a message, with the files, the chat or both: the
//! button on each message, the card under it that says what would go back,
//! and what the window says of what came of it.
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
use acton_ai::session::back::{Did, NotBack, PutFile, Work};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, WeakEntity, Window, div};

use super::calls::{Tooling, label};
use super::format;
use super::window::ChatWindow;
use crate::chat::{Back, Came, EntryId, Offer, Stands, Went};
use crate::library::Listed;
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// What the button on a message says.
pub const NAME: &str = "Go back";

/// What the card says when nobody said in time what went back.
const UNKNOWN: &str = "It is not known which files went back: there was no answer in time. Some \
                       may still be on their way. The model is told to read files again before it \
                       changes them. Looking again shows how they are now.";

/// The same over the message box, where there is no card to look again on.
const UNKNOWN_UNDONE: &str = "It is not known which files are as they were before: there was no \
                              answer in time. Some may still be on their way. The model is told \
                              to read files again before it changes them.";

/// What the card says when the engine did not say what was changed.
const UNREAD: &str = "It is not known what was changed: there was no answer in time. Nothing went \
                      back.";

/// What the card says about a chat that goes back.
const KEPT: &str = "If the chat goes back, it goes on from before this message, which comes back to \
                    the message box. What the chat holds from here on is kept as an earlier \
                    version.";

/// What the button says that opens the chat as it was before it went back.
pub const OPEN_EARLIER: &str = "Open the earlier version";

/// Said where a going back was undone that had taken the chat back too.
const ONLY_FILES: &str = "Undoing brings only files back. What was said before the chat went back \
                          is in its earlier version.";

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
    /// The chat that holds what was said before this one went back, after
    /// an undoing and while the list has that chat.
    pub earlier: Option<Rc<Listed>>,
    /// Whether another chat can be opened now.
    pub opens: bool,
    /// The window, which goes back.
    pub window: WeakEntity<ChatWindow>,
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

/// What putting it back made of a file, which is `there` now or not.
const fn became(there: bool) -> &'static str {
    if there {
        "there as it was"
    } else {
        "removed, because it was not there then"
    }
}

/// What was done with `number` files, in one line.
#[must_use]
pub fn outcome(did: Did, number: usize) -> String {
    let files = many(number, "file", "files");
    match (number, did) {
        (0, _) => "No file was changed.".to_owned(),
        (1, Did::PutBack) => format!("{files} is as it was before this message."),
        (_, Did::PutBack) => format!("{files} are as they were before this message."),
        (1, Did::Undid) => format!("Undone. {files} is as it was before it was put back."),
        (_, Did::Undid) => format!("Undone. {files} are as they were before they were put back."),
    }
}

/// A reason of the engine's or of the system's, to go on with in a line.
fn reason(why: &str) -> String {
    make_safe(why)
        .replace('\n', " ")
        .trim_end_matches('.')
        .to_owned()
}

/// Why nothing went back.
#[must_use]
pub fn refused(why: &NotBack) -> String {
    let why = match why {
        NotBack::Busy => "something still runs. Stop it or wait for it first",
        NotBack::Waiting => "a message still waits to be sent. Send it or take it back first",
        NotBack::GoingBack => "the chat is going back already",
        NotBack::Closing => "the chat is closed here",
        NotBack::NotSaved { why } => {
            return format!(
                "Nothing went back: something in this chat could not be saved and would be \
                 lost ({}).",
                reason(why)
            );
        }
        NotBack::NoStore => "this chat is not saved, so only its files can go back",
        NotBack::NoSuchMessage => "the chat does not have this message any more",
        NotBack::NothingKept => "there are no copies of what was changed after this message",
        NotBack::CannotUndo => "the last going back can no longer be undone",
        NotBack::Files { why } => {
            return format!(
                "Nothing went back: the files could not be put back ({}).",
                reason(why)
            );
        }
        NotBack::LetGo => {
            return "It is not known what went back: the chat was closed before it was done."
                .to_owned();
        }
        _ => "it cannot be done now",
    };
    format!("Nothing went back: {why}.")
}

/// What came of taking the chat back to an earlier message, and of its
/// files if they went too. Once those were undone from there, what came of
/// that.
#[must_use]
pub fn came(came: &Came) -> String {
    if let Some(stands) = &came.undone {
        return undone(stands, matches!(came.went, Went::Back(_)));
    }
    let chat = match &came.went {
        Went::Back(_) => {
            let message = match came.message.trim() {
                "" => format!("a message of {}", format::pictures(came.pictures.len())),
                text => format!("\"{}\"", make_safe(&format::chat_title(Some(text)))),
            };
            format!(
                "The chat goes on from before {message}. What came from there on is kept as an \
                 earlier version."
            )
        }
        Went::Stayed(Some(why)) => format!(
            "The chat did not go back: {}. It goes on as it was.",
            reason(why)
        ),
        Went::Stayed(None) => {
            "The chat did not go back, because it is not known which files did. It goes on as it \
             was."
                .to_owned()
        }
        Went::Unknown(why) => format!(
            "It was not known whether the chat went back: {}. It was opened again, so what you \
             see is how it is saved.",
            reason(why)
        ),
    };
    let (back, left) = came.files.unwrap_or_default();
    let back = counted(back, "went back.", "went back.");
    let said: Vec<String> = [Some(chat), back, stayed_put(left)]
        .into_iter()
        .flatten()
        .collect();
    said.join(" ")
}

/// How many files it was, with what is said of `one` and of `more` of them.
fn counted(count: usize, one: &str, more: &str) -> Option<String> {
    match count {
        0 => None,
        1 => Some(format!("1 file {one}")),
        _ => Some(format!("{} {more}", many(count, "file", "files"))),
    }
}

fn stayed_put(left: usize) -> Option<String> {
    counted(left, "stayed as it is.", "stayed as they are.")
}

/// The same with the reason, where it is only one file: no card has it.
fn stayed_because(left: &[(PathBuf, WhyLeft)]) -> Option<String> {
    let [(path, why)] = left else {
        return stayed_put(left.len());
    };
    let name = path.file_name().unwrap_or(path.as_os_str());
    let name = make_safe(&name.to_string_lossy()).replace('\n', " ");
    Some(format!("{name} stayed as it is: {}.", stayed(why)))
}

/// What came of undoing, said over the message box. `went` is whether the
/// chat had gone back too.
fn undone(stands: &Stands, went: bool) -> String {
    match stands {
        Stands::Done { done, .. } => {
            let what = Some(outcome(done.did, done.files.len()));
            let chat = went.then(|| ONLY_FILES.to_owned());
            let said: Vec<String> = [what, stayed_because(&done.left), chat]
                .into_iter()
                .flatten()
                .collect();
            said.join(" ")
        }
        Stands::Refused(why) => refused(why),
        Stands::Going => "Undoing…".to_owned(),
        _ => UNKNOWN_UNDONE.to_owned(),
    }
}

/// What the window says of a chat that went back and could not be opened
/// after it.
#[must_use]
pub fn not_opened(why: &str) -> String {
    format!(
        "This chat could not be opened again after it went back: {}. Nothing can be sent in it \
         until it is.",
        reason(why)
    )
}

/// The button on a message that opens the card.
pub fn button(at: &EntryId, turn: usize, tooling: &Tooling) -> Option<Button> {
    let returns = tooling.returns.as_ref()?;
    let at = at.clone();
    Some(
        press(
            format!("back-{turn}"),
            NAME,
            returns,
            move |this, app, cx| {
                this.go_back(at.clone(), app, cx);
            },
        )
        .accessibility_label(format!("Go back to before turn {turn}"))
        .ghost()
        .small()
        .disabled(returns.busy),
    )
}

/// A button that tells the window something.
fn press(
    id: String,
    text: impl Into<SharedString>,
    returns: &Returns,
    does: impl Fn(&mut ChatWindow, &mut Window, &mut Context<ChatWindow>) + 'static,
) -> Button {
    let window = returns.window.clone();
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
            returns,
            ChatWindow::stay,
        )
        .ghost()
        .small()
    };
    let undo = |text: &'static str| {
        press(
            format!("back-undo-{turn}"),
            text,
            returns,
            ChatWindow::undo_back,
        )
        .outline()
        .small()
    };
    let body = match &open.stands {
        Stands::Looking => vec![note("Looking at what was changed…", palette)],
        Stands::Going => vec![note("Going back…", palette)],
        Stands::Refused(why) => vec![note(refused(why), palette), row([close("Close")])],
        Stands::Unread | Stands::Unknown => {
            let says = match open.stands {
                Stands::Unread => UNREAD,
                _ => UNKNOWN,
            };
            let at = at.clone();
            let look = press(
                format!("back-look-{turn}"),
                "Look again",
                returns,
                move |this, app, cx| this.go_back(at.clone(), app, cx),
            )
            .outline()
            .small()
            .disabled(returns.busy);
            vec![note(says, palette), row([look, close("Close")])]
        }
        Stands::Done { done, earlier } => {
            let left = done
                .left
                .iter()
                .map(|(path, why)| line(returns.name(path), stayed(why), palette));
            let open_earlier = returns.earlier.clone().map(|chat| {
                press(
                    format!("back-earlier-{turn}"),
                    OPEN_EARLIER,
                    returns,
                    move |this, _, cx| this.open_saved(&chat, cx),
                )
                .outline()
                .small()
                .disabled(!returns.opens)
            });
            let put = done.files.iter().map(|PutFile { path, there, .. }| {
                line(returns.name(path), became(*there), palette)
            });
            [
                Some(
                    div()
                        .typeset(Type::UI)
                        .child(outcome(done.did, done.files.len())),
                ),
                list("PUT BACK", put.collect(), palette),
                list("STAYED AS THEY WERE", left.collect(), palette),
                earlier.as_ref().map(|_| note(ONLY_FILES, palette)),
                Some(row(done
                    .undo
                    .as_ref()
                    .map(|_| undo("Undo"))
                    .into_iter()
                    .chain(open_earlier)
                    .chain([close("Close")]))),
            ]
            .into_iter()
            .flatten()
            .collect()
        }
        Stands::Offered(offer) => {
            let marked = offer
                .work
                .asks_for()
                .filter(|file| returns.marked.contains(&file.path))
                .count();
            let files = offer.work.goes_back().count() + marked;
            let picks = choices(files, returns.chat);
            let nothing = picks
                .is_empty()
                .then(|| note("There is no file to put back.", palette));
            let picks = picks.into_iter().map(|(choice, says)| {
                press(
                    format!("back-go-{turn}-{choice:?}"),
                    says,
                    returns,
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
            offered(offer, turn, returns, palette)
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
fn offered(offer: &Offer, turn: usize, returns: &Returns, palette: Palette) -> Vec<Div> {
    let plain =
        |file: &FileChange| line(returns.name(&file.path), fate(file.was, file.now), palette);
    let named = offer.work.asks_for().enumerate().map(|(place, file)| {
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
            returns,
            move |this, _, cx| this.mark(&path, turn, cx),
        )
        .accessibility_label(format!("{does} {named}"))
        .ghost()
        .small();
        line(
            named,
            format!("{says}: {}", fate(file.was, file.now)),
            palette,
        )
        .child(mark)
    });
    let unknown = offer.files_unknown.as_ref().map(|why| {
        format!(
            "It is not known which files were changed ({}), so they stay as they are.",
            reason(why)
        )
    });
    let limits = unknown
        .into_iter()
        .chain(limits(&offer.work))
        .map(|says| note(says, palette));
    [
        list(
            "GOES BACK",
            offer.work.goes_back().map(plain).collect(),
            palette,
        ),
        list("CHANGED AFTER THE MODEL", named.collect(), palette),
        list("STAYS", offer.work.stays().map(plain).collect(), palette),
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
    use acton_ai::messages::Image;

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
        assert_eq!(outcome(Did::PutBack, 0), "No file was changed.");
        assert_eq!(
            outcome(Did::PutBack, 1),
            "1 file is as it was before this message."
        );
        assert!(outcome(Did::PutBack, 2).starts_with("2 files are"));
        assert!(outcome(Did::Undid, 1).starts_with("Undone."));
    }

    #[test]
    fn what_came_of_going_back_is_said() {
        let of = |message: &str, pictures, went, files| {
            came(&Came {
                at: EntryId::new(),
                message: Arc::from(message),
                pictures,
                went,
                files,
                undo: None,
                undone: None,
            })
        };
        let said = |went, files| of("make it blue\nand green", Vec::new(), went, files);
        assert_eq!(
            said(Went::Back(None), Some((1, 2))),
            "The chat goes on from before \"make it blue\". What came from there on is kept as \
             an earlier version. 1 file went back. 2 files stayed as they are."
        );
        let stayed = said(Went::Stayed(Some(Arc::from("no room.\nSorry."))), None);
        assert_eq!(
            stayed,
            "The chat did not go back: no room. Sorry. It goes on as it was."
        );
        let picture = Image::from_url("https://example.com/a.png");
        assert!(
            of("", vec![picture], Went::Back(None), None)
                .starts_with("The chat goes on from before a message of 1 picture. What")
        );
        assert!(said(Went::Stayed(None), None).contains("not known which files"));
        assert!(said(Went::Unknown(Arc::from("no answer")), None).contains("opened again"));
    }

    #[test]
    fn what_came_of_undoing_takes_the_place_of_what_was_said() {
        let of = |went, stands| {
            came(&Came {
                at: EntryId::new(),
                message: Arc::from("make it blue"),
                pictures: Vec::new(),
                went,
                files: Some((1, 0)),
                undo: None,
                undone: Some(stands),
            })
        };
        assert_eq!(of(Went::Back(None), Stands::Going), "Undoing…");
        let refused = Stands::Refused(NotBack::CannotUndo);
        assert_eq!(
            of(Went::Back(None), refused),
            "Nothing went back: the last going back can no longer be undone."
        );
        let unknown = of(Went::Back(None), Stands::Unknown);
        assert!(unknown.starts_with("It is not known which files"));
        assert!(!unknown.contains("Looking again"));

        let left = |name: &str| (PathBuf::from("/work").join(name), WhyLeft::ChangedSince);
        assert_eq!(stayed_because(&[]), None);
        assert_eq!(
            stayed_because(&[left("notes.txt")]).as_deref(),
            Some("notes.txt stayed as it is: changed since by you or another program.")
        );
        assert_eq!(
            stayed_because(&[left("a.txt"), left("b.txt")]).as_deref(),
            Some("2 files stayed as they are.")
        );
    }

    #[test]
    fn nothing_is_said_to_be_as_it_was_when_that_is_not_known() {
        assert!(refused(&NotBack::Busy).starts_with("Nothing went back: something still runs"));
        let full = NotBack::Files {
            why: Arc::from("the disk is full."),
        };
        assert!(refused(&full).ends_with("(the disk is full)."));
        assert!(!refused(&NotBack::LetGo).contains("Nothing"));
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
