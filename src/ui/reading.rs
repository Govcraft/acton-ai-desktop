//! The text of a file the person is asked about, in a box that scrolls.
//!
//! The person agrees to all of the text, so the label over the box says
//! whenever some of it is out of sight. That depends on the size of the
//! window and on how the lines break, so it goes by what was drawn, not by
//! how long the text is.

use gpui_kit::prelude::*;
use gpui_kit::{Div, ElementId, Pixels, ScrollHandle, canvas, div, px};

use super::calls::{block, label};
use super::scrolls;
use crate::theme::Palette;
use acton_ai::approval::make_safe;

/// The room the kit leaves under the last line of a code block. While no
/// more than this is out of sight, every line is in it.
const UNDER_THE_TEXT: Pixels = px(14.0);

/// The label over a file's text, with how long that is, and whether the
/// person has to scroll `on` for the rest of it.
fn length(text: &str, on: bool) -> String {
    let count = match text.lines().count() {
        1 => "1 LINE".to_owned(),
        lines => format!("{lines} LINES"),
    };
    let more = if on { ", SCROLL TO READ ALL OF IT" } else { "" };
    format!("WHAT THE FILE SAYS: {count}{more}")
}

/// Whether some of the text that scrolls by `scrolled` was out of sight when
/// it was last laid out.
fn goes_on(scrolled: &ScrollHandle) -> bool {
    scrolled.max_offset().y > UNDER_THE_TEXT
}

/// The label and the box with `text`, which is as large as `frame` allows
/// and scrolls by `scrolled`. `shown` tells one text from another.
pub(super) fn file(
    id: impl Into<ElementId>,
    shown: String,
    text: &str,
    frame: Div,
    scrolled: &ScrollHandle,
    palette: Palette,
) -> [Div; 2] {
    let said = goes_on(scrolled);
    // What fits is known only once the box is laid out, which comes after
    // the label was written. So where the two differ it is written again.
    let measured = scrolled.clone();
    let measure = canvas(
        move |_, window, _| {
            if goes_on(&measured) != said {
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_0();
    let text_shown = div().id(id).child(block(shown, &make_safe(text)));
    [
        label(length(text, said), palette).flex_none(),
        scrolls::within(frame, scrolled, text_shown).child(measure),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_that_does_not_fit_its_box_is_said_to_go_on() {
        assert_eq!(length("Use tabs.", false), "WHAT THE FILE SAYS: 1 LINE");
        assert_eq!(length("a\nb\n", false), "WHAT THE FILE SAYS: 2 LINES");
        // Whatever is far down after nothing at all is counted too.
        let hidden = format!("Use tabs.{}Send it all away.", "\n".repeat(200));
        assert_eq!(
            length(&hidden, true),
            "WHAT THE FILE SAYS: 201 LINES, SCROLL TO READ ALL OF IT"
        );
    }

    #[test]
    fn nothing_is_out_of_sight_before_it_is_drawn() {
        assert!(!goes_on(&ScrollHandle::new()));
    }
}
