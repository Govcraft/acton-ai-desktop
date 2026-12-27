//! The files of the project beside the message box, and the pictures under
//! a question.
//!
//! What fits and what is chosen is decided in [`crate::mention`]. Here is
//! how it looks and what the window says about it.

use std::ops::Range;

use acton_ai::mention::{Coverage, FileMatch, FilesFound, LeftOut, MatchKind, WhyLeftOut};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, HighlightStyle, Role, SharedString, StyledText, deferred, div,
    relative,
};

use super::format;
use super::window::ChatWindow;
use crate::mention::Attached;
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown;

/// The most of a file's name or of a reason that is shown in a sentence.
const SAID_MAX: usize = 200;

/// The keys that work while the list is open.
const KEYS: &str = "Up and Down choose · Enter or Tab picks · Esc closes";

/// What stands under the list: how much of the project it knows, or else
/// the keys.
fn foot(found: &FilesFound) -> String {
    let none = found.matches.is_empty();
    match found.coverage {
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
            this.pick_file(Some(place), window, cx);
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
pub(super) fn list(
    found: &FilesFound,
    chosen: usize,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> AnyElement {
    let files = found
        .matches
        .iter()
        .enumerate()
        .map(|(place, each)| file(each, place, place == chosen, palette, cx));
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
            .children((!found.matches.is_empty()).then_some(rows))
            .child(
                div()
                    .px(space::S3)
                    .typeset(Type::SMALL)
                    .text_color(palette.mute)
                    .child(foot(found)),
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

/// What is said where a question with pictures has a failed answer. The
/// app does not know which models take pictures: a provider says so itself.
const PERHAPS_NONE: &str = "If this model takes no pictures, pick another one below and try again. The picture stays in this chat.";

/// What there is to say about the pictures of a question, and whether it
/// is a warning. `failed` is whether its answer failed.
fn said(attached: &Attached, failed: bool) -> Vec<(String, bool)> {
    let went = match attached.pictures {
        0 => None,
        1 => Some("1 picture is part of this message".to_owned()),
        more => Some(format!("{more} pictures are part of this message")),
    };
    let unread = attached.unread.then(|| {
        "Only the text went to the model: the project's files could not be read just then"
            .to_owned()
    });
    let perhaps = (failed && attached.pictures > 0).then(|| PERHAPS_NONE.to_owned());
    went.map(|says| (says, false))
        .into_iter()
        .chain(attached.left_out.iter().map(|one| (left_out(one), true)))
        .chain(unread.map(|says| (says, true)))
        .chain(perhaps.map(|says| (says, true)))
        .collect()
}

/// The lines under a question about its pictures.
pub(super) fn beside(attached: &Attached, failed: bool, palette: Palette) -> Option<Div> {
    let lines = said(attached, failed);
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

#[cfg(test)]
mod tests {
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
        assert_eq!(foot(&project.found("notes").await), KEYS);
        assert_eq!(
            foot(&project.found("zebra").await),
            "No file of this project fits that."
        );
        project.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn each_picture_is_accounted_for_under_the_question() {
        let project = Project::with(&[("plan.png", PICTURE), ("fake.png", b"only text")]).await;
        let (_, attached) = project.files.prepare("@plan.png and @fake.png").await;
        assert_eq!(
            said(&attached, false),
            [
                ("1 picture is part of this message".to_owned(), false),
                (
                    "fake.png is not part of it: it is not a JPEG, PNG, GIF or WebP picture"
                        .to_owned(),
                    true
                ),
            ]
        );
        let after = said(&attached, true);
        assert_eq!(after.last(), Some(&(PERHAPS_NONE.to_owned(), true)));
        project.close().await;
    }

    #[test]
    fn a_question_without_pictures_has_nothing_under_it() {
        assert_eq!(said(&Attached::default(), true), []);
        let [(says, true)] = &said(&Attached::unread(), true)[..] else {
            panic!("the text went alone, and that is a warning");
        };
        assert!(says.starts_with("Only the text"), "{says}");
    }
}
