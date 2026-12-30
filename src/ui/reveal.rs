//! Brings what has just opened on a page that scrolls into view.
//!
//! A field that opens near the bottom of the page, or the answer under it,
//! would otherwise be below its edge and out of sight. The page scrolls only as
//! far as it takes to show all of it, and only once: from then on it stays
//! where the person scrolls it.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Div, ParentElement, Pixels, ScrollHandle, Styled, Window, canvas, point, px};

use crate::theme::space;

/// How far the page's content has to move, for all of `item` to be inside
/// `view` with `edge` to spare. Up is negative. `None` when it is in view
/// already.
///
/// An item that is taller than the view shows its beginning.
fn shift(view: &Range<Pixels>, item: &Range<Pixels>, edge: Pixels) -> Option<Pixels> {
    let (top, bottom) = (view.start + edge, view.end - edge);
    let fits = item.end - item.start <= bottom - top;
    if item.start < top || !fits {
        Some(top - item.start).filter(|by| *by != px(0.0))
    } else if item.end > bottom {
        Some(bottom - item.end)
    } else {
        None
    }
}

/// Where a page is scrolled to, and which part of it is still to be
/// brought into view.
#[derive(Default)]
pub(super) struct Reveal {
    scrolled: ScrollHandle,
    due: Rc<RefCell<Option<Arc<str>>>>,
}

impl Reveal {
    /// What the page that scrolls is tracked by.
    pub(super) const fn scrolled(&self) -> &ScrollHandle {
        &self.scrolled
    }

    /// The part under `key` has something new to show. It is brought into
    /// view when it is next drawn.
    pub(super) fn show(&self, key: &str) {
        self.due.replace(Some(Arc::from(key)));
    }

    /// The same, for a button that leads to the part under `key`.
    pub(super) fn shower(&self, key: &'static str) -> impl Fn(&mut Window) + 'static {
        let due = Rc::clone(&self.due);
        move |window| {
            due.replace(Some(Arc::from(key)));
            window.refresh();
        }
    }

    /// The page starts at its top, with nothing to bring into view.
    pub(super) fn rewind(&self) {
        self.due.replace(None);
        self.scrolled.set_offset(point(px(0.0), px(0.0)));
    }

    /// `content` as the part under `key`. The first time it is drawn after
    /// [`Reveal::show`] named it, the page scrolls to show it.
    pub(super) fn part(&self, key: &str, content: Div) -> Div {
        if self.due.borrow().as_deref() != Some(key) {
            return content;
        }
        let scrolled = self.scrolled.clone();
        let due = Rc::clone(&self.due);
        // Where the content is, is known only once it is laid out.
        let measure = canvas(
            move |item, window, _| {
                due.replace(None);
                let view = scrolled.bounds();
                let by = shift(
                    &(view.top()..view.bottom()),
                    &(item.top()..item.bottom()),
                    space::S4,
                );
                if let Some(by) = by {
                    window.on_next_frame(move |window, _| {
                        let now = scrolled.offset();
                        scrolled.set_offset(point(now.x, now.y + by));
                        window.refresh();
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
        .top_0()
        .left_0();
        content.relative().child(measure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(view: (f32, f32), item: (f32, f32)) -> Option<Pixels> {
        shift(
            &(px(view.0)..px(view.1)),
            &(px(item.0)..px(item.1)),
            px(10.0),
        )
    }

    #[test]
    fn what_is_in_view_does_not_move_the_page() {
        assert_eq!(moved((100.0, 500.0), (200.0, 300.0)), None);
        // Right up to the space that is kept free at each edge.
        assert_eq!(moved((100.0, 500.0), (110.0, 490.0)), None);
    }

    #[test]
    fn what_opens_below_the_edge_is_moved_up_just_far_enough() {
        assert_eq!(moved((100.0, 500.0), (450.0, 550.0)), Some(px(-60.0)));
        // Out of sight altogether.
        assert_eq!(moved((100.0, 500.0), (900.0, 950.0)), Some(px(-460.0)));
        // In view, but closer to the edge than it should be.
        assert_eq!(moved((100.0, 500.0), (400.0, 495.0)), Some(px(-5.0)));
    }

    #[test]
    fn what_is_above_the_edge_is_moved_down() {
        assert_eq!(moved((100.0, 500.0), (60.0, 160.0)), Some(px(50.0)));
    }

    #[test]
    fn what_is_taller_than_the_page_shows_its_beginning() {
        assert_eq!(moved((100.0, 500.0), (300.0, 900.0)), Some(px(-190.0)));
        assert_eq!(moved((100.0, 500.0), (110.0, 900.0)), None);
    }

    #[test]
    fn the_page_opens_at_its_top_and_owes_nothing() {
        let reveal = Reveal::default();
        reveal.scrolled().set_offset(point(px(0.0), px(-300.0)));
        reveal.show(&Arc::from("budget.total_usd"));
        reveal.rewind();
        assert_eq!(reveal.scrolled().offset(), point(px(0.0), px(0.0)));
        assert_eq!(*reveal.due.borrow(), None);
    }
}
