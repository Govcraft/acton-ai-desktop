//! The pictures beside what is being written: ones that were copied and are
//! no files, and ones that came back with a message.
//!
//! Nothing stands in the text for them. They go before the words, in the
//! order they were put there ([`crate::mention::copied`] says which can).

use std::fmt;
use std::sync::Arc;

use acton_ai::mention::MAX_PICTURE_BYTES;
use acton_ai::messages::{Image, ImageSource};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, ImageFormat, ObjectFit, ScrollHandle, SharedString, div, img, px};

use super::ChatWindow;
use crate::mention::{self, NotCopied};
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown;

/// The most of a picture's name that is shown, in characters.
const NAMED_MAX: usize = 40;

/// The tallest the row gets before it scrolls. The next line of pictures
/// shows its upper edge.
const TALLEST: f32 = 96.0;

/// A picture the way the window draws it.
type Drawn = Arc<gpui_kit::Image>;

/// A picture that was not sent.
#[derive(Clone)]
pub enum Unsent {
    /// It is as it was on the clipboard, and nobody has looked at it yet.
    Raw(Arc<gpui_kit::Image>),
    /// It can go.
    Ready(Image),
}

// The bytes are large and private.
impl fmt::Debug for Unsent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Raw(raw) => f.debug_tuple("Raw").field(&raw.format()).finish(),
            Self::Ready(picture) => f.debug_tuple("Ready").field(picture).finish(),
        }
    }
}

/// What came of a look at a picture.
pub(super) struct Looked {
    /// The picture as it is sent.
    pub picture: Image,
    /// A small version of it, where it can be drawn.
    pub small: Option<Drawn>,
}

impl Unsent {
    /// What the model gets of the picture. `None` before anybody has looked
    /// at it.
    const fn sent(&self) -> Option<&ImageSource> {
        match self {
            Self::Raw(_) => None,
            Self::Ready(picture) => Some(&picture.source),
        }
    }

    /// Looks at the picture. This takes a while for a large one, so it is
    /// not for the window's own thread.
    pub(super) fn look(self) -> Result<Looked, String> {
        let picture = match self {
            Self::Raw(raw) => {
                mention::copied(raw.bytes()).map_err(|why| refused(raw.format(), why))?
            }
            Self::Ready(picture) => picture,
        };
        let small = mention::small(&picture)
            .map(|small| Arc::new(gpui_kit::Image::from_bytes(ImageFormat::Png, small)));
        Ok(Looked { picture, small })
    }
}

/// Why a picture that was copied as `format` does not go with a message.
fn refused(format: ImageFormat, why: NotCopied) -> String {
    let kind = match format {
        ImageFormat::Svg => "An SVG picture",
        ImageFormat::Ico => "An icon file",
        ImageFormat::Pnm => "A PNM picture",
        _ => "This kind of picture",
    };
    match why {
        NotCopied::Kind => format!(
            "{kind} can't go with a message. PNG, JPEG, GIF, WebP, BMP and TIFF pictures can."
        ),
        NotCopied::Unreadable => {
            "The copied picture can't go with a message: it could not be read.".to_owned()
        }
        NotCopied::TooLarge { bytes } => format!(
            "The copied picture can't go with a message: it has {} MB, and the most is {} MB.",
            bytes.div_ceil(1024 * 1024),
            MAX_PICTURE_BYTES / (1024 * 1024)
        ),
    }
}

/// One of the pictures beside the message box.
struct One {
    /// Which one it is, for as long as the window is there.
    id: usize,
    what: Unsent,
    small: Option<Drawn>,
}

/// The pictures beside the message box, in the order they go.
#[derive(Default)]
pub(super) struct Beside {
    pictures: Vec<One>,
    /// How many there were in this window.
    known: usize,
    /// Whether the person has sent the message, which waits for a picture
    /// that nobody has looked at yet.
    sends: bool,
    /// Where the row is scrolled to.
    place: ScrollHandle,
}

impl Beside {
    /// Puts pictures behind the others, or before them where they come back
    /// with a message whose text goes before what is typed. Gives which
    /// ones they are, to be looked at.
    pub(super) fn put(
        &mut self,
        pictures: impl IntoIterator<Item = Unsent>,
        first: bool,
    ) -> Vec<(usize, Unsent)> {
        let from = self.known;
        let new: Vec<One> = (from..)
            .zip(pictures)
            .map(|(id, what)| One {
                id,
                what,
                small: None,
            })
            .collect();
        self.known += new.len();
        let asked = new.iter().map(|one| (one.id, one.what.clone())).collect();
        self.goes_on();
        let at = if first { 0 } else { self.pictures.len() };
        // The person sees what they have just pasted.
        if !first {
            self.place.scroll_to_bottom();
        }
        self.pictures.splice(at..at, new);
        asked
    }

    /// Somebody has looked at the picture `id`. Gives whether the message
    /// that waited for it goes now, and the small version of a picture that
    /// is not shown any more: this one, if it is gone by now, or the later
    /// of two that are the same, which would go only once. One that can't go
    /// is taken away, and then the message stays: the person may not want to
    /// send it without.
    pub(super) fn looked(&mut self, id: usize, came: Option<Looked>) -> (bool, Option<Drawn>) {
        let Some(at) = self.pictures.iter().position(|one| one.id == id) else {
            return (false, came.and_then(|looked| looked.small));
        };
        let Some(Looked { picture, small }) = came else {
            self.pictures.remove(at);
            self.sends = false;
            return (false, None);
        };
        let one = &mut self.pictures[at];
        one.what = Unsent::Ready(picture);
        one.small = small;
        let gone = self
            .again(at)
            .and_then(|again| self.pictures.remove(again).small);
        let goes = self.sends && !self.is_looking();
        if goes {
            self.sends = false;
        }
        (goes, gone)
    }

    /// Where the later of two pictures is, if the one at `at` is there
    /// twice: the same to the model, whatever each is called.
    fn again(&self, at: usize) -> Option<usize> {
        let this = self.pictures[at].what.sent()?;
        let mut all = self.pictures.iter().enumerate();
        let other = all.position(|(place, one)| place != at && one.what.sent() == Some(this))?;
        Some(at.max(other))
    }

    fn is_looking(&self) -> bool {
        let raw = |one: &One| matches!(one.what, Unsent::Raw(_));
        self.pictures.iter().any(raw)
    }

    /// The person sends the message. Whether it has to wait for a picture.
    pub(super) fn has_to_wait(&mut self) -> bool {
        self.sends = self.is_looking();
        self.sends
    }

    /// The person changes the message, so one that waits is not finished.
    pub(super) const fn goes_on(&mut self) {
        self.sends = false;
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }

    /// The person takes the picture `id` away. Gives what was drawn of it.
    pub(super) fn remove(&mut self, id: usize) -> Option<Drawn> {
        let at = self.pictures.iter().position(|one| one.id == id)?;
        self.goes_on();
        self.pictures.remove(at).small
    }

    /// Takes all of them away: the pictures that can go, and what was drawn
    /// of them.
    pub(super) fn take(&mut self) -> (Vec<Image>, Vec<Drawn>) {
        self.sends = false;
        let taken = std::mem::take(&mut self.pictures);
        let mut drawn = Vec::new();
        let ready = taken.into_iter().filter_map(|one| {
            drawn.extend(one.small);
            match one.what {
                Unsent::Ready(picture) => Some(picture),
                Unsent::Raw(_) => None,
            }
        });
        (ready.collect(), drawn)
    }

    /// What stands under the message box about them, where it is a command
    /// or not.
    pub(super) fn says(&self, command: bool) -> Option<&'static str> {
        match (self.pictures.len(), command) {
            (1, true) => {
                Some("The picture stays here. It goes with your next message, not with a command.")
            }
            (2.., true) => {
                Some("The pictures stay here. They go with your next message, not with a command.")
            }
            _ if self.sends => Some("Sends as soon as the picture is read."),
            _ => None,
        }
    }

    /// All of them, to go beside the message box of another window.
    pub(super) fn unsent(&self) -> impl Iterator<Item = Unsent> + '_ {
        self.pictures.iter().map(|one| one.what.clone())
    }
}

/// What a picture is called beside the message box.
fn name(what: &Unsent) -> String {
    match what {
        Unsent::Ready(Image {
            name: Some(name), ..
        }) if name != mention::COPIED => shown::one_line(name, NAMED_MAX),
        _ => "Copied picture".to_owned(),
    }
}

/// The row of pictures over the message box, each with the way to take it
/// away.
pub(super) fn row(
    beside: &Beside,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Option<impl IntoElement> {
    let pictures = beside.pictures.iter().enumerate().map(|(place, one)| {
        let id = one.id;
        let name = name(&one.what);
        let label = format!("Remove {name}, picture {} of the message", place + 1);
        h_flex()
            .gap(space::S3)
            .p(space::S2)
            .rounded(size::RADIUS)
            .bg(palette.surf)
            .border_1()
            .border_color(palette.line)
            .children(one.small.clone().map(|small| {
                img(small)
                    .h(size::PICTURE)
                    .max_w(size::PICTURE_WIDEST)
                    .object_fit(ObjectFit::Contain)
            }))
            .child(
                div()
                    .typeset(Type::SMALL)
                    .text_color(palette.mute)
                    .child(SharedString::from(name)),
            )
            .child(
                Button::new(("remove-picture", id))
                    .label("Remove")
                    .accessibility_label(label)
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.remove_picture(id, window, cx);
                    })),
            )
    });
    (!beside.is_empty()).then(|| {
        h_flex()
            .id("pictures-beside")
            .flex_wrap()
            .gap(space::S3)
            .max_h(px(TALLEST))
            .overflow_y_scroll()
            .track_scroll(&beside.place)
            .children(pictures)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mention::testing::PICTURE;

    fn raw(format: ImageFormat, data: &[u8]) -> Unsent {
        Unsent::Raw(Arc::new(gpui_kit::Image::from_bytes(format, data.to_vec())))
    }

    /// A picture that is like no other of another name.
    fn ready(name: &str) -> Unsent {
        let data = [PICTURE, name.as_bytes()].concat();
        Unsent::Ready(Image::from_bytes("image/png", &data).with_name(name))
    }

    fn names(beside: &mut Beside) -> Vec<String> {
        let (pictures, _) = beside.take();
        pictures.into_iter().filter_map(|it| it.name).collect()
    }

    #[test]
    fn pictures_go_in_the_order_they_were_pasted_whichever_is_read_first() {
        let mut beside = Beside::default();
        let one = raw(ImageFormat::Png, PICTURE);
        let asked = beside.put([one, ready("b.png")], false);
        assert_eq!(asked.len(), 2);
        beside.put([ready("before.png")], true);
        assert!(beside.has_to_wait());
        for (id, what) in asked.into_iter().rev() {
            let (goes, _) = beside.looked(id, what.look().ok());
            // It waits for the last one.
            assert_eq!(goes, id == 0);
        }
        assert!(!beside.has_to_wait());
        assert_eq!(
            names(&mut beside),
            ["before.png", "copied picture", "b.png"]
        );
        assert!(beside.is_empty());
    }

    #[test]
    fn a_message_does_not_go_without_a_picture_the_person_gave_it() {
        let mut beside = Beside::default();
        let asked = beside.put([raw(ImageFormat::Svg, b"<svg/>")], false);
        assert!(beside.has_to_wait());
        let (id, what) = asked.into_iter().next().expect("one is to be looked at");
        let why = what.look().err().expect("it can't go");
        assert!(why.starts_with("An SVG picture can't go"), "{why}");
        assert!(!beside.looked(id, None).0);
        assert!(beside.is_empty());

        // Nor when the person went on writing.
        let asked = beside.put([raw(ImageFormat::Png, PICTURE)], false);
        assert!(beside.has_to_wait());
        beside.goes_on();
        for (id, what) in asked {
            assert!(!beside.looked(id, what.look().ok()).0);
        }
        assert!(!beside.is_empty());
    }

    #[test]
    fn a_picture_that_was_taken_away_does_not_come_back() {
        let mut beside = Beside::default();
        let asked = beside.put([raw(ImageFormat::Png, PICTURE), ready("b.png")], false);
        assert!(beside.has_to_wait());
        beside.remove(asked[0].0);
        assert_eq!(beside.says(false), None);
        for (id, what) in asked {
            beside.looked(id, what.look().ok());
        }
        assert_eq!(beside.unsent().count(), 1);
        assert_eq!(names(&mut beside), ["b.png"]);
    }

    #[test]
    fn a_picture_that_was_copied_twice_is_there_once() {
        let mut beside = Beside::default();
        let copied = || raw(ImageFormat::Png, PICTURE);
        let asked = beside.put([copied(), ready("b.png"), copied()], false);
        assert!(beside.has_to_wait());
        // Whichever is read first, the later of the two goes.
        for (id, what) in asked.into_iter().rev() {
            beside.looked(id, what.look().ok());
        }
        assert_eq!(names(&mut beside), ["copied picture", "b.png"]);

        // The message that waits for the second one goes with the first.
        let first = beside.put([copied()], false);
        for (id, what) in first {
            assert!(!beside.looked(id, what.look().ok()).0);
        }
        let again = beside.put([copied()], false);
        assert!(beside.has_to_wait());
        for (id, what) in again {
            assert!(beside.looked(id, what.look().ok()).0);
        }
        assert_eq!(beside.unsent().count(), 1);
    }

    #[test]
    fn a_picture_that_does_not_go_is_told_with_its_size() {
        let bytes = MAX_PICTURE_BYTES + 1;
        let says = refused(ImageFormat::Bmp, NotCopied::TooLarge { bytes });
        assert!(
            says.ends_with("it has 21 MB, and the most is 20 MB."),
            "{says}"
        );
    }

    #[test]
    fn a_picture_with_a_name_of_its_own_is_called_by_it() {
        assert_eq!(name(&ready("plan.png")), "plan.png");
        assert_eq!(name(&ready(mention::COPIED)), "Copied picture");
        assert_eq!(name(&raw(ImageFormat::Png, PICTURE)), "Copied picture");
    }
}
