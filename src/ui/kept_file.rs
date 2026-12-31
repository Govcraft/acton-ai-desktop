//! What the pages share on which a file of the person's is changed: the
//! settings of its form, and what is said when somebody else changed the
//! file meanwhile.

use std::sync::Arc;

use acton_ai::approval::{Change, Extent, Limits};
use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Div, Pixels, px};

use super::calls::{folded_change, label};
use super::check::said;
use super::{scrolls, sent};
use crate::theme::{Palette, size, space};

/// Said over the form while the file is not what it was.
pub(super) const CHANGED: &str =
    "Not saved: the file was changed outside the app since you opened it.";

/// Said over the form while the file is not there any more.
pub(super) const GONE: &str = "The file is not there any more. If you save, it is made again.";

/// What the lines of a difference show.
const DIFFERS: &str = "+ IS IN THE FILE NOW · − IS ONLY IN YOURS";

/// The most of what differs that is seen at once.
const DIFFERS_MAX: Pixels = px(140.0);

/// How many lines that are the same stand beside one that differs.
const AROUND: usize = 1;

/// A setting of a form: its name, what sets it, and what it is.
pub(super) fn setting(
    name: &'static str,
    about: &'static str,
    sets: impl IntoElement,
    palette: Palette,
) -> Div {
    v_flex()
        .gap(space::S2)
        .child(label(name, palette))
        .child(sets)
        .child(sent::quiet(about, palette))
}

/// What the person typed, and what the file says by now.
pub(super) struct Differs {
    /// All of the text as they would save it.
    pub(super) mine: String,
    /// All of the file's.
    pub(super) now: Arc<str>,
}

/// That the file is not what it was, what differs, and the way to `take` the
/// file's.
pub(super) fn outdated(
    id: &'static str,
    says: &'static str,
    differs: Option<&Differs>,
    take: Option<Button>,
    palette: Palette,
) -> Div {
    // One look for both answers: what stands only in the file goes when
    // theirs is saved over it, and what stands only here when it is not.
    let differs = differs.map(|Differs { mine, now }| {
        let differs = Change::between(mine, now, Extent::Whole, &Limits::default());
        v_flex()
            .gap(space::S1)
            .min_h_0()
            .child(label(DIFFERS, palette).flex_none())
            .child(scrolls::short(
                id,
                DIFFERS_MAX,
                folded_change(&differs, AROUND, palette),
            ))
    });
    v_flex()
        .gap(space::S3)
        .p(space::S4)
        .rounded(size::RADIUS)
        .border_1()
        .border_color(palette.warn)
        .child(said(says, palette.warn).flex_none())
        .children(differs)
        .children(take.map(|take| h_flex().flex_none().child(take)))
}
