//! The buttons of a row of which one is picked.
//!
//! A filled button means "press this", so what is picked has another look:
//! the violet border and letters over a faint ground. What is not picked
//! is an outlined button like any other.

use gpui_kit::component::Selectable as _;
use gpui_kit::component::button::Button;
use gpui_kit::prelude::*;

use crate::theme::Palette;

/// `button` as one of a row of which one is picked. A screen reader hears
/// whether it is this one.
pub(super) fn one_of(button: Button, is_picked: bool, palette: Palette) -> Button {
    let button = button.outline().toggled(is_picked);
    if is_picked {
        button
            .selected(true)
            .bg(palette.wash(palette.ink))
            .border_color(palette.ink)
            .text_color(palette.ink)
    } else {
        button
    }
}
