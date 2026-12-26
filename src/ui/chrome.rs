//! What every window of the app has: the title bar, and the folder it shows.

use std::path::{Path, PathBuf};

use gpui_kit::component::TitleBar;
use gpui_kit::prelude::*;
use gpui_kit::{SharedString, div};

use super::format;
use super::wordmark::wordmark;
use crate::theme::{Palette, Type, Typeset as _, size};

/// The person's home folder, if the system names one.
pub fn home() -> Option<PathBuf> {
    dirs::home_dir()
}

/// The folder a window names, as a person writes it: the one the tools
/// work in, and without one the folder the app was started in.
pub fn folder_named(tools: Option<&Path>) -> SharedString {
    tools.map_or_else(folder_here, |folder| {
        format::folder(folder, home().as_deref()).into()
    })
}

/// The folder the app was started in, as a person writes it.
fn folder_here() -> SharedString {
    let here = std::env::current_dir().unwrap_or_default();
    format::folder(&here, home().as_deref()).into()
}

/// The title bar: the wordmark, and the folder in the middle.
pub fn title_bar(folder: SharedString, palette: Palette) -> TitleBar {
    TitleBar::new()
        .child(wordmark(size::WORDMARK_SQUARE, palette.brand, palette.text))
        .child(
            div()
                .flex_1()
                .flex()
                .justify_center()
                .typeset(Type::META)
                .text_color(palette.mute)
                .child(folder),
        )
}
