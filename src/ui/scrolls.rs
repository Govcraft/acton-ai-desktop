//! What scrolls, with the bar that says so.
//!
//! The kit moves what `Tab` reaches into view only inside something that has
//! its scroll bar. So nothing in the window scrolls without one: a list
//! without it hides that it goes on, and lets the keyboard walk out of sight.

use gpui_kit::component::scroll::{Scrollable, ScrollableElement as _};
use gpui_kit::prelude::*;
use gpui_kit::{Div, ElementId, Pixels, ScrollHandle, Stateful, div, point, px};

use super::window::Way;

/// What stays in view of the page before, when the keys go a page on.
const OVERLAP: Pixels = px(32.0);

/// `content` in a box of at most `tallest`, which scrolls where there is
/// more. Where it is scrolled to is kept under `id`.
#[track_caller]
pub(super) fn short(
    id: impl Into<ElementId>,
    tallest: Pixels,
    content: impl IntoElement,
) -> Scrollable<Div> {
    div()
        .max_h(tallest)
        .child(content)
        .overflow_y_scrollbar()
        .id(id)
}

/// `inside`, which scrolls by `scrolled` and is as large as `frame` allows.
/// For what the window itself scrolls, or brings into view.
#[track_caller]
pub(super) fn within(frame: Div, scrolled: &ScrollHandle, inside: Stateful<Div>) -> Div {
    frame
        .relative()
        .flex()
        .flex_col()
        .child(
            inside
                .size_full()
                .overflow_y_scroll()
                .track_scroll(scrolled),
        )
        .vertical_scrollbar(scrolled)
}

/// How far down something is scrolled once it went a page `way`, where it
/// was at `now` of `most` and shows `seen` of itself.
fn paged(now: Pixels, most: Pixels, seen: Pixels, way: Way) -> Pixels {
    let step = (seen - OVERLAP).max(seen / 2.0);
    let to = match way {
        Way::Up => now - step,
        Way::Down => now + step,
    };
    to.min(most).max(px(0.0))
}

/// Goes a page `way` in what scrolls by `scrolled`.
pub(super) fn page(scrolled: &ScrollHandle, way: Way) {
    let at = scrolled.offset();
    let down = paged(
        -at.y,
        scrolled.max_offset().y,
        scrolled.bounds().size.height,
        way,
    );
    scrolled.set_offset(point(at.x, -down));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn went(now: f32, most: f32, seen: f32, way: Way) -> Pixels {
        paged(px(now), px(most), px(seen), way)
    }

    #[test]
    fn a_page_on_keeps_a_little_of_the_one_before() {
        assert_eq!(went(0.0, 900.0, 200.0, Way::Down), px(168.0));
        assert_eq!(went(500.0, 900.0, 200.0, Way::Up), px(332.0));
    }

    #[test]
    fn it_stops_at_both_ends() {
        assert_eq!(went(850.0, 900.0, 200.0, Way::Down), px(900.0));
        assert_eq!(went(50.0, 900.0, 200.0, Way::Up), px(0.0));
        assert_eq!(went(0.0, 0.0, 200.0, Way::Down), px(0.0));
    }

    #[test]
    fn a_box_of_a_line_or_two_still_moves() {
        assert_eq!(went(0.0, 900.0, 40.0, Way::Down), px(20.0));
    }
}
