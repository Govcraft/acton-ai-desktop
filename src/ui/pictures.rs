//! The pictures in the answers, the way the window draws them, and what
//! there is to say about the ones it can't draw.
//!
//! What an answer names is never loaded from here. The window draws what
//! the engine's [`ChatPictures`](acton_ai::pictures::ChatPictures) has read,
//! and nothing else.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use acton_ai::mention::WhyLeftOut;
use acton_ai::pictures::{Hung, Kind, NotShown, Picture, Pictures, Standing};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, Image, ImageCacheError, ImageFormat, ImageSource, SharedUri, div};

use crate::chat::EntryId;
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::shown;

/// The most of a path that is shown, in characters.
const PATH_MAX: usize = 120;

/// One picture as the window draws it. The image keeps its place in what
/// the window has decoded for as long as it is claimed.
#[derive(Clone)]
enum Drawn {
    Awaited,
    Shown(Picture, Arc<Image>),
    Refused,
}

/// The pictures of one answer.
#[derive(Clone)]
pub struct Album {
    drawn: Arc<HashMap<Arc<str>, Drawn>>,
    says: Rc<[String]>,
}

/// The pictures of every answer that names one.
pub type Albums = Rc<HashMap<EntryId, Album>>;

/// The pictures the window draws.
#[derive(Default)]
pub(super) struct Hanging {
    now: Pictures,
    albums: Albums,
}

impl Hanging {
    /// The pictures, for the transcript.
    pub(super) fn albums(&self) -> Albums {
        Rc::clone(&self.albums)
    }

    /// Takes in how the pictures stand. Gives the answers that are drawn
    /// otherwise than before.
    pub(super) fn take(&mut self, now: Pictures, cx: &mut App) -> Vec<EntryId> {
        let changed: Vec<EntryId> = now.since(&self.now).cloned().collect();
        let albums = Rc::make_mut(&mut self.albums);
        for id in &changed {
            let before = albums.remove(id);
            if let Some(hung) = now.of(id) {
                albums.insert(id.clone(), Album::of(hung, before.as_ref(), cx));
            }
            // After the new ones are claimed, so that one that stays is not
            // decoded anew.
            if let Some(before) = before {
                before.release(cx);
            }
        }
        self.now = now;
        changed
    }

    /// Lets go of all that was decoded.
    pub(super) fn clear(&mut self, cx: &mut App) {
        for album in std::mem::take(&mut self.albums).values() {
            album.release(cx);
        }
        self.now = Pictures::default();
    }
}

impl Album {
    fn of(hung: &[Hung], before: Option<&Self>, cx: &mut App) -> Self {
        let drawn = hung.iter().map(|one| {
            let known = before.and_then(|album| album.drawn.get(&one.name));
            let drawn = match (&one.standing, known) {
                (Standing::Awaited, _) => Drawn::Awaited,
                (Standing::Shown(picture), Some(Drawn::Shown(same, image))) if picture == same => {
                    Drawn::Shown(same.clone(), Arc::clone(image))
                }
                (Standing::Shown(picture), _) => {
                    format_of(picture.kind()).map_or(Drawn::Refused, |format| {
                        let image = Image::from_bytes(format, picture.bytes().to_vec());
                        Drawn::Shown(picture.clone(), Arc::new(image))
                    })
                }
                _ => Drawn::Refused,
            };
            if let Drawn::Shown(_, image) = &drawn {
                image.claim_asset(cx);
            }
            (Arc::clone(&one.name), drawn)
        });
        Self {
            drawn: Arc::new(drawn.collect()),
            says: hung
                .iter()
                .filter_map(|one| said(&one.path, &one.standing, one.changed))
                .collect(),
        }
    }

    fn release(&self, cx: &mut App) {
        for drawn in self.drawn.values() {
            if let Drawn::Shown(_, image) = drawn {
                Arc::clone(image).release_asset(cx);
            }
        }
    }
}

/// What the window decodes a picture as. `None` for a kind it does not know.
const fn format_of(kind: Kind) -> Option<ImageFormat> {
    match kind {
        Kind::Jpeg => Some(ImageFormat::Jpeg),
        Kind::Png => Some(ImageFormat::Png),
        Kind::Gif => Some(ImageFormat::Gif),
        Kind::Webp => Some(ImageFormat::Webp),
        _ => None,
    }
}

/// What a text draws in the place of a picture it names, for an answer with
/// this `album`. It is all there is: the window never goes to the address
/// itself, on the web or on the disk.
pub(super) fn source(
    album: Option<&Album>,
) -> impl Fn(&SharedUri) -> ImageSource + Send + Sync + 'static {
    let drawn = album.map(|album| Arc::clone(&album.drawn));
    move |name| {
        let known = drawn.as_ref().and_then(|drawn| drawn.get(name.as_ref()));
        match known {
            Some(Drawn::Shown(_, image)) => Arc::clone(image).into(),
            Some(Drawn::Refused) => refused(),
            Some(Drawn::Awaited) => ImageSource::Custom(Arc::new(|_, _| None)),
            // The answer has only just named it. An address is refused in
            // any case, also where it stands in a way nobody looked for.
            None if name.contains(':') || name.starts_with("//") => refused(),
            None => ImageSource::Custom(Arc::new(|_, _| None)),
        }
    }
}

/// What a text that shows no pictures draws in the place of one.
pub(super) fn none(_: &SharedUri) -> ImageSource {
    refused()
}

/// A picture that is not drawn: a small mark and the words that go with it
/// stand in its place.
fn refused() -> ImageSource {
    ImageSource::Custom(Arc::new(|_, _| {
        Some(Err(ImageCacheError::Asset("it is not shown".into())))
    }))
}

/// What there is to say about the picture at `path`, so that the person can
/// open the file themselves. `changed` says that the file is another one than
/// when the answer was written.
fn said(path: &str, standing: &Standing, changed: bool) -> Option<String> {
    let path = shown::one_line(path, PATH_MAX);
    match standing {
        Standing::Not(why) => Some(format!("{path} is not shown: {}.", reason(why))),
        Standing::Shown(picture) if format_of(picture.kind()).is_none() => {
            Some(format!("{path} is not shown: {UNKNOWN}."))
        }
        Standing::Shown(_) if changed => Some(format!("{path} has changed since the answer.")),
        Standing::Shown(_) | Standing::Awaited => None,
        _ => Some(format!("{path} is not shown: {UNKNOWN}.")),
    }
}

/// Said where the engine has something this version of the app has no words
/// for.
const UNKNOWN: &str = "this version of the app cannot draw it";

/// Why a picture is not shown.
fn reason(why: &NotShown) -> String {
    let megabytes = |bytes: u64| bytes.div_ceil(1024 * 1024);
    match why {
        NotShown::Address => {
            "pictures come from this chat's folder only, and nothing is loaded from the web"
                .to_owned()
        }
        NotShown::NoFolder => "this chat has no folder to take pictures from".to_owned(),
        NotShown::Missing => {
            "there is no JPEG, PNG, GIF or WebP file of that name in this chat's folder".to_owned()
        }
        NotShown::Refused(WhyLeftOut::OutOfReach) => "the model's tools may not read it".to_owned(),
        NotShown::Refused(WhyLeftOut::NotAPicture) => {
            "it is not a JPEG, PNG, GIF or WebP picture".to_owned()
        }
        NotShown::Refused(WhyLeftOut::TooLarge { bytes }) => {
            format!("it is too large, at {} MB", megabytes(*bytes))
        }
        NotShown::Refused(WhyLeftOut::Unreadable { reason }) => {
            let reason = shown::one_line(reason, PATH_MAX);
            format!("it could not be read, {reason}")
        }
        NotShown::Refused(_) => "it could not be read".to_owned(),
        NotShown::TooManyPoints {
            width,
            height,
            frames,
        } => {
            let frames = if *frames > 1 {
                format!(" in {frames} frames")
            } else {
                String::new()
            };
            format!("it is too large to draw, at {width} by {height}{frames}")
        }
        NotShown::PutAway => "only the newest pictures of a long chat are kept".to_owned(),
        _ => UNKNOWN.to_owned(),
    }
}

/// The lines under an answer about its pictures.
pub(super) fn after(album: Option<&Album>, palette: Palette) -> Option<Div> {
    let says = album.filter(|album| !album.says.is_empty())?;
    Some(
        v_flex()
            .pl(size::INDENT)
            .gap(space::S2)
            .typeset(Type::SMALL)
            .text_color(palette.warn)
            .children(says.says.iter().map(|line| div().child(line.clone()))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_is_not_shown_is_named_with_its_path_and_why() {
        let says = |why| said("out/plot.png", &Standing::Not(why), false);
        assert_eq!(
            says(NotShown::Refused(WhyLeftOut::NotAPicture)).as_deref(),
            Some("out/plot.png is not shown: it is not a JPEG, PNG, GIF or WebP picture.")
        );
        assert_eq!(
            says(NotShown::TooManyPoints {
                width: 9000,
                height: 8000,
                frames: 1
            })
            .as_deref(),
            Some("out/plot.png is not shown: it is too large to draw, at 9000 by 8000.")
        );
        assert_eq!(said("out/plot.png", &Standing::Awaited, false), None);
    }

    #[test]
    fn nothing_an_answer_names_is_ever_loaded_by_the_window() {
        let source = source(None);
        for name in [
            "https://example.com/a.png",
            "//example.com/a.png",
            "data:image/png;base64,AAAA",
            "file:///etc/a.png",
            "/etc/a.png",
            "a.png",
        ] {
            let source = source(&SharedUri::from(name));
            assert!(matches!(source, ImageSource::Custom(_)), "{name}");
        }
    }
}
