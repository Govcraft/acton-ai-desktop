//! The files of the project beside the message box, and the pictures under
//! a question.
//!
//! When the list is open, what fits and what a pick does are the engine's
//! to say ([`acton_ai::mention`]). Here is what the message box tells it,
//! how it looks and what the window says about it.

use std::ops::Range;

use acton_ai::mention::{
    Coverage, FileMatch, FilesFound, LeftOut, Looking, MatchKind, PasteRead, Pick, Picker,
    ReadPaste, WhyLeftOut,
};
use acton_ai::shell::command_in;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, HighlightStyle, Role, SharedString, StyledText, deferred, div,
    relative,
};

use super::drops::Drops;
use super::format;
use super::window::{ChatWindow, Way};
use crate::mention::{Attached, Intents, Unseen};
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown;

/// The most of a file's name or of a reason that is shown in a sentence.
const SAID_MAX: usize = 200;

/// The keys that work while the list is open.
const KEYS: &str = "Up and Down choose · Enter or Tab picks · Esc closes";

/// The engine's list of files for one message box, and what it says about
/// the pictures that were dropped there.
///
/// The box only says that something in it changed. Whether the person typed
/// it is told from the text that was there before.
#[derive(Debug)]
pub(super) struct Files {
    intents: Intents,
    picker: Picker,
    /// The text as the picker knows it.
    heard: SharedString,
    /// The next change of the text is what was pasted.
    pasting: bool,
    /// Whether the key that waits for the files sends the message when none
    /// of them fits.
    sends: bool,
    pub(super) drops: Drops,
}

impl Files {
    pub(super) fn new(intents: Intents) -> Self {
        Self {
            intents,
            picker: Picker::default(),
            heard: SharedString::default(),
            pasting: false,
            sends: false,
            drops: Drops::default(),
        }
    }

    /// Asks what `paste`, which stands at byte `at` of the text, is.
    pub(super) fn ask_about(
        &mut self,
        at: Option<usize>,
        paste: ReadPaste,
    ) -> impl Future<Output = Option<PasteRead>> + use<> {
        self.drops.asked(at, paste.clone());
        self.intents.read(paste)
    }

    /// The text or the cursor of the box may have changed. Whether the list
    /// did.
    pub(super) fn follow(&mut self, text: &SharedString, cursor: usize) -> bool {
        let changed = *text != self.heard;
        let typed = changed && !std::mem::take(&mut self.pasting);
        self.heard = text.clone();
        self.tell(typed, cursor)
    }

    /// A text was put in the box whole, such as an earlier message. It
    /// opens no list.
    pub(super) fn put_there(&mut self, text: &SharedString, cursor: usize) {
        self.heard = text.clone();
        self.tell(false, cursor);
    }

    /// What comes next is pasted, and opens no list either.
    pub(super) const fn pasting(&mut self) {
        self.pasting = true;
    }

    fn tell(&mut self, typed: bool, cursor: usize) -> bool {
        let text = self.heard.as_str();
        // A command names its files in the shell's way.
        let looking = if command_in(text.trim()).is_some() {
            self.picker.moved("", 0)
        } else if typed {
            self.picker.typed(text, cursor)
        } else {
            self.picker.moved(text, cursor)
        };
        let news = looking != Looking::AsBefore;
        self.intents.send(looking);
        news
    }

    /// The files that fit are here. Gives what became of a pick that
    /// waited for them, and whether its key would send the message.
    pub(super) fn found(&mut self, found: FilesFound) -> Option<(Pick, bool)> {
        let pick = self.picker.found(&self.heard, found)?;
        Some((pick, self.sends))
    }

    /// The list, while it is open.
    pub(super) fn list(&self) -> Option<&Picker> {
        self.picker.is_open().then_some(&self.picker)
    }

    /// Chooses the next file that `way`. Whether there is one.
    pub(super) fn step(&mut self, way: Way) -> bool {
        if self.picker.matches().is_empty() {
            return false;
        }
        match way {
            Way::Up => self.picker.previous(),
            Way::Down => self.picker.next(),
        }
        true
    }

    /// Picks the file at `place` of the list, or the chosen one. `sends` is
    /// whether the key for it sends the message where there is none.
    pub(super) fn pick(&mut self, place: Option<usize>, sends: bool) -> Pick {
        if let Some(place) = place {
            self.picker.choose(place);
        }
        self.sends = sends;
        self.picker.pick(&self.heard)
    }

    /// The person closed the list. Whether it was open.
    pub(super) fn close(&mut self) -> bool {
        let open = self.picker.is_open();
        self.intents.send(self.picker.close());
        open
    }
}

/// What stands under the list: how much of the project it knows, or else
/// the keys.
fn foot(none: bool, coverage: Coverage) -> String {
    match coverage {
        Coverage::Walking => "Still looking through the project.".to_owned(),
        Coverage::StoppedAt { entries } => format!(
            "Only the first {} files and folders of this project are looked at.",
            format::count(u64::try_from(entries).unwrap_or(u64::MAX))
        ),
        _ if none => "No file of this project fits that.".to_owned(),
        _ => KEYS.to_owned(),
    }
}

/// Where in `text` the characters at the places `letters` stand, in bytes,
/// those next to each other as one.
fn marked(text: &str, letters: &[u32]) -> Vec<Range<usize>> {
    let mut wanted = letters.iter().copied().peekable();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (place, (at, letter)) in (0_u32..).zip(text.char_indices()) {
        if wanted.next_if_eq(&place).is_none() {
            continue;
        }
        let end = at + letter.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == at => last.end = end,
            _ => ranges.push(at..end),
        }
    }
    ranges
}

/// What a match is, where its name alone does not say what a pick does.
const fn kind(kind: MatchKind) -> Option<&'static str> {
    match kind {
        MatchKind::Picture => Some("picture"),
        MatchKind::Folder => Some("folder"),
        _ => None,
    }
}

fn file(
    file: &FileMatch,
    place: usize,
    chosen: bool,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> impl IntoElement {
    let looks = marked(&file.shown, &file.letters).into_iter().map(|at| {
        let look = HighlightStyle {
            color: Some(palette.ink),
            ..HighlightStyle::default()
        };
        (at, look)
    });
    let says = kind(file.kind);
    let name = says.map_or_else(
        || file.shown.clone(),
        |says| format!("{}, {says}", file.shown),
    );
    h_flex()
        .id(("file", place))
        .role(Role::ListBoxOption)
        .aria_label(name)
        .aria_selected(chosen)
        .min_w_0()
        .gap(space::S4)
        .px(space::S3)
        .py(space::S1)
        .justify_between()
        .rounded(size::RADIUS)
        .cursor_pointer()
        .when(chosen, |row| row.bg(palette.wash(palette.ink)))
        .hover(|row| row.bg(palette.wash(palette.ink)))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.pick_file(Some(place), false, window, cx);
        }))
        .child(
            div().min_w_0().truncate().typeset(Type::META).child(
                StyledText::new(SharedString::from(file.shown.clone())).with_highlights(looks),
            ),
        )
        .children(says.map(|says| {
            div()
                .flex_none()
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(says)
        }))
}

/// The list, right above the message box and over what is there. The box
/// is where it is placed from.
pub(super) fn list(picker: &Picker, palette: Palette, cx: &Context<ChatWindow>) -> AnyElement {
    let matches = picker.matches();
    let chosen = picker.chosen();
    let files = matches
        .iter()
        .enumerate()
        .map(|(place, each)| file(each, place, Some(place) == chosen, palette, cx));
    let rows = v_flex()
        .id("files")
        .role(Role::ListBox)
        .aria_label("Files of the project")
        .children(files);
    deferred(
        v_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom(relative(1.0))
            .mb(space::S2)
            .p(space::S3)
            .gap(space::S2)
            .occlude()
            .rounded(size::RADIUS)
            .bg(palette.surf)
            .border_1()
            .border_color(palette.bar)
            .children((!matches.is_empty()).then_some(rows))
            .child(
                div()
                    .px(space::S3)
                    .typeset(Type::SMALL)
                    .text_color(palette.mute)
                    .child(foot(matches.is_empty(), picker.coverage())),
            ),
    )
    .into_any_element()
}

/// Why a picture that the question names stayed behind.
fn left_out(picture: &LeftOut) -> String {
    let name = shown::one_line(&picture.shown, SAID_MAX);
    let why = match &picture.why {
        WhyLeftOut::OutOfReach => "the model's tools may not read it".to_owned(),
        WhyLeftOut::NotAPicture => "it is not a JPEG, PNG, GIF or WebP picture".to_owned(),
        WhyLeftOut::TooLarge { bytes } => {
            format!("it is too large, at {} MB", bytes.div_ceil(1024 * 1024))
        }
        WhyLeftOut::Unreadable { reason } => format!(
            "it could not be read: {}",
            shown::one_line(reason, SAID_MAX)
        ),
        _ => "it could not be sent".to_owned(),
    };
    format!("{name} is not part of it: {why}")
}

/// What there is to say about the pictures of a question, and whether it
/// is a warning.
fn said(attached: &Attached) -> Vec<(String, bool)> {
    let went = match attached.pictures {
        0 => None,
        1 => Some("1 picture is part of this message".to_owned()),
        more => Some(format!("{more} pictures are part of this message")),
    };
    let unread = attached.unread.then(|| {
        "What the text names did not go to the model: the project's files could not be read just \
         then"
            .to_owned()
    });
    went.map(|says| (says, false))
        .into_iter()
        .chain(attached.left_out.iter().map(|one| (left_out(one), true)))
        .chain(unread.map(|says| (says, true)))
        .collect()
}

/// The lines under a question about its pictures.
pub(super) fn beside(attached: &Attached, palette: Palette) -> Option<Div> {
    let lines = said(attached);
    (!lines.is_empty()).then(|| {
        v_flex()
            .pl(size::INDENT)
            .typeset(Type::SMALL)
            .children(lines.into_iter().map(|(says, warns)| {
                div()
                    .text_color(if warns { palette.warn } else { palette.mute })
                    .child(says)
            }))
    })
}

/// How many names of pictures one line has room for.
const NAMED_MAX: usize = 4;

/// What stands under an answer that was given without some pictures.
fn unseen(pictures: &Unseen) -> String {
    let some = |count: usize, what: &str| (count > 0).then(|| format!("{count} {what}"));
    let named = pictures.names.iter().take(NAMED_MAX);
    let which: Vec<String> = named
        .map(|name| shown::one_line(name, SAID_MAX))
        .chain(some(
            pictures.names.len().saturating_sub(NAMED_MAX),
            "more by name",
        ))
        .chain(some(pictures.unnamed, "from a tool"))
        .chain(some(pictures.earlier, "from earlier in the chat"))
        .collect();
    let which = which.join(", ");
    if pictures.takes_none {
        format!(
            "This model takes no pictures. It answered without seeing: {which}. Pick a model \
             that takes them, and it is shown them with your next message."
        )
    } else {
        format!(
            "The model's service refused the message with these pictures, so the answer was \
             given without them: {which}."
        )
    }
}

/// The line under an answer that was given without some pictures.
pub(super) fn after(pictures: Option<&Unseen>, palette: Palette) -> Option<Div> {
    pictures.map(|pictures| {
        div()
            .pl(size::INDENT)
            .typeset(Type::SMALL)
            .text_color(palette.warn)
            .child(unseen(pictures))
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use acton_ai::session::row::Question;

    use super::*;
    use crate::mention::testing::{PICTURE, Project};

    #[test]
    fn the_letters_that_fit_are_marked_as_runs_of_bytes() {
        assert_eq!(marked("src/main.rs", &[0, 4, 5, 6]), [0..1, 4..7]);
        assert_eq!(marked("größe.txt", &[0, 2, 3, 4]), [0..1, 2..7]);
        assert!(marked("a", &[7]).is_empty());
        assert!(marked("a", &[]).is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_foot_says_when_nothing_fits_and_else_the_keys() {
        let mut project = Project::with(&[("notes.txt", b"hello")]).await;
        let mut says = async |typed| {
            let found = project.found(typed).await;
            foot(found.matches.is_empty(), found.coverage)
        };
        assert_eq!(says("notes").await, KEYS);
        assert_eq!(says("zebra").await, "No file of this project fits that.");
        project.close().await;
    }

    /// A box with `text` in it and the cursor behind it.
    fn typed(files: &mut Files, text: &'static str) {
        files.follow(&SharedString::from(text), text.len());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_list_opens_for_what_is_typed_and_not_for_what_is_put_there() {
        let project = Project::with(&[("notes.txt", b"hello")]).await;
        let mut files = Files::new(project.bridge.intents.clone());
        let text = SharedString::from("See @no");

        // An earlier message comes back, and the box says that it changed.
        files.put_there(&text, text.len());
        assert!(!files.follow(&text, text.len()));
        assert!(files.list().is_none());
        // Going on with it opens the list.
        typed(&mut files, "See @not");
        assert!(files.list().is_some());
        assert!(files.close());
        assert!(!files.close());

        typed(&mut files, "");
        files.pasting();
        typed(&mut files, "See @no");
        assert!(files.list().is_none());
        // Only the paste itself is one.
        typed(&mut files, "See @not");
        assert!(files.list().is_some());

        // The person's own command is the shell's.
        typed(&mut files, "!cat @not");
        assert!(files.list().is_none());
        project.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_key_that_was_faster_than_the_files_does_what_it_would_have_done() {
        let mut project = Project::with(&[("notes.txt", b"hello")]).await;
        let mut files = Files::new(project.bridge.intents.clone());

        typed(&mut files, "See @not");
        assert_eq!(files.pick(None, true), Pick::Waits);
        let Some((Pick::Put(put), _)) = files.found(project.found("not").await) else {
            panic!("the file that fits is picked");
        };
        assert_eq!(put.applied_to("See @not"), "See @notes.txt ");

        // Nothing fits, so Enter sends the message and Tab does nothing.
        for sends in [true, false] {
            typed(&mut files, "Ask");
            typed(&mut files, "Ask @zebra");
            assert_eq!(files.pick(None, sends), Pick::Waits);
            let found = project.found("zebra").await;
            assert_eq!(files.found(found), Some((Pick::Nothing, sends)));
        }
        project.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_click_picks_the_file_it_is_on() {
        let mut project = Project::with(&[("a.txt", b""), ("ab.txt", b"")]).await;
        let mut files = Files::new(project.bridge.intents.clone());
        typed(&mut files, "@a");
        assert!(!files.step(Way::Down), "there is no file yet");
        assert_eq!(files.found(project.found("a").await), None);
        let second = files.list().expect("the list is open").matches()[1]
            .insert
            .clone();
        let Pick::Put(put) = files.pick(Some(1), false) else {
            panic!("there is a second file");
        };
        assert_eq!(put.text, format!("{second} "));
        project.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn each_picture_is_accounted_for_under_the_question() {
        let project = Project::with(&[("plan.png", PICTURE), ("fake.png", b"only text")]).await;
        let (_, attached) = project
            .files
            .prepare(&Question::new("@plan.png and @fake.png"))
            .await;
        assert_eq!(
            said(&attached),
            [
                ("1 picture is part of this message".to_owned(), false),
                (
                    "fake.png is not part of it: it is not a JPEG, PNG, GIF or WebP picture"
                        .to_owned(),
                    true
                ),
            ]
        );
        project.close().await;
    }

    #[test]
    fn a_question_without_pictures_has_nothing_under_it() {
        assert_eq!(said(&Attached::default()), []);
        let [(says, true)] = &said(&Attached::unread(&Question::new("@plan.png")))[..] else {
            panic!("the text went alone, and that is a warning");
        };
        assert!(says.starts_with("What the text names did not go"), "{says}");
    }

    #[test]
    fn an_answer_given_without_pictures_says_which_and_what_to_do() {
        let named = |names: &[&str]| names.iter().map(|name| Arc::from(*name)).collect();
        let blind = Unseen {
            takes_none: true,
            names: named(&["plan.png", "a.png", "b.png", "c.png", "d.png"]),
            unnamed: 1,
            earlier: 2,
        };
        let says = unseen(&blind);
        assert!(
            says.contains(
                "without seeing: plan.png, a.png, b.png, c.png, 1 more by name, 1 from a tool, \
                 2 from earlier in the chat."
            ),
            "{says}"
        );
        assert!(says.contains("Pick a model that takes them"), "{says}");

        // Another picture may be taken, so no other model is called for.
        let refused = Unseen {
            names: named(&["plan.png"]),
            ..Unseen::default()
        };
        let says = unseen(&refused);
        assert!(says.ends_with("without them: plan.png."), "{says}");
        assert!(!says.contains("Pick a model"), "{says}");
    }
}
