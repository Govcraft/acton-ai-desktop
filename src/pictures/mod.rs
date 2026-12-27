//! The pictures an answer shows: files in the folder the model's tools work
//! in, such as a graph one of them made.
//!
//! An answer shows a picture with ordinary Markdown, `![what it is](path)`,
//! and [`TOLD`] tells the model so. A front end that can't draw pictures
//! leaves that sentence out and needs nothing else of this.
//!
//! - [`names`] finds the pictures in an answer.
//! - [`place`] says which file in the folder is meant. Nothing outside the
//!   folder is, and nothing on the web: an answer that names an address
//!   would have the app tell its server that the answer was read.
//! - The engine reads the file, with the same check a picture gets that the
//!   person names with an `@`. So the model can show nothing its tools may
//!   not read.
//! - [`Picture`] is what may be drawn, and [`NotShown`] why something is
//!   not.
//! - The [`gallery`] does all of it for a chat, and a front end reads what
//!   came of it from a [`Feed`](gallery::Feed).
//!
//! The model is not told of a picture that could not be shown. The person
//! is, with the path, so that they can open the file themselves.

pub mod gallery;
mod named;
mod picture;

use acton_ai::mention::WhyLeftOut;

pub use named::{names, place};
pub use picture::{Kind, MOST_POINTS, Picture};

/// What the model is told by a front end that shows pictures, when it has
/// tools that work in a folder.
pub const TOLD: &str = "To show the person a picture that is a file in that folder, such as a \
graph you made, write ![what it shows](path) in your answer. Only JPEG, PNG, GIF and WebP files \
in the folder can be shown, never one from the web.";

/// Why a picture an answer names is not shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotShown {
    /// It is an address, on the web or on another computer. Nothing is
    /// loaded because an answer names it.
    Address,
    /// The model works in no folder.
    NoFolder,
    /// There is no picture file of that name in the folder.
    Missing,
    /// The engine doesn't give it, as for a picture the person names.
    Refused(WhyLeftOut),
    /// Drawn, it would take too much memory.
    TooManyPoints {
        /// How wide it is.
        width: u32,
        /// How high it is.
        height: u32,
        /// How many frames it has.
        frames: u64,
    },
    /// The chat has so many pictures that the oldest are not kept.
    PutAway,
}
