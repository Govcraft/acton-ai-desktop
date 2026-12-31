//! The frame of every page that stands in the place of the chat.
//!
//! A page has its name and the way back at the top, where they stay while
//! the rest of the page scrolls under them, and Done is in the same place on
//! every page. What else must stay in sight stands at its [`Edges`]. Above the name stands the chat's question, when the chat
//! behind the page waits for the person.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FocusHandle, ScrollHandle, SharedString, div};

use super::scrolls;
use super::window::ChatWindow;
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// What the frame says while the chat behind the page waits for the person.
pub const WAITS: &str =
    "There is a question for you in the chat. What it is about waits until you answer.";

/// What Done says when the pointer rests on it.
pub const DONE_TIP: &str = "Back to the chat (Esc)";

/// The chat behind a page, while an answer arrives there.
pub(super) struct Behind {
    /// What it is doing and for how long.
    pub(super) doing: String,
    /// Whether it waits for the person's yes or no to a tool call.
    pub(super) asks: bool,
}

/// A page, as the frame needs to know it.
pub(super) struct Page<'a> {
    /// What the part that scrolls is known by.
    pub(super) id: &'static str,
    /// The page's name, at its top.
    pub(super) name: &'static str,
    /// Where the part that scrolls is scrolled to.
    pub(super) scroll: &'a ScrollHandle,
    /// The chat behind the page, while it is doing something.
    pub(super) chat: Option<&'a Behind>,
    /// What has the keyboard while the page is in front.
    pub(super) focus: &'a FocusHandle,
}

/// What the head says of the chat behind the page. Nothing while the chat
/// asks, because its question stands above the head then.
#[must_use]
pub(super) fn doing_line(chat: Option<&Behind>) -> Option<String> {
    chat.filter(|chat| !chat.asks)
        .map(|chat| format!("In the chat: {}", chat.doing))
}

/// `body` in the frame of `page`: the chat's question when it waits, the
/// head that stays, and the body, which alone scrolls.
pub(super) fn frame(
    page: &Page<'_>,
    body: impl IntoElement,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> AnyElement {
    frame_with(page, Edges::default(), body, palette, cx)
}

/// What stays in sight at the edges of a page while the rest scrolls.
#[derive(Default)]
pub(super) struct Edges {
    /// Under the head: what a long page is gone through by, such as its
    /// sections and a search.
    pub(super) bar: Option<AnyElement>,
    /// At the bottom: what the page is there to have done.
    pub(super) foot: Option<AnyElement>,
    /// Whether the body has all the room between the two and scrolls by
    /// itself, as a text that is edited does. The page doesn't scroll then.
    pub(super) fills: bool,
}

/// The same, with what stays at the page's edges.
pub(super) fn frame_with(
    page: &Page<'_>,
    Edges { bar, foot, fills }: Edges,
    body: impl IntoElement,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> AnyElement {
    let inner = div().px(space::S7).pt(space::S5);
    let middle = if fills {
        inner
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .pb(space::S5)
            .child(body)
    } else {
        // The bar that shows how long the page is stands beside what
        // scrolls, not in it.
        scrolls::within(
            div().flex_1().min_h_0(),
            page.scroll,
            inner.id(page.id).pb(space::S6).child(body),
        )
    };
    v_flex()
        .track_focus(page.focus)
        .flex_1()
        .min_h_0()
        .children(
            page.chat
                .filter(|chat| chat.asks)
                .map(|chat| waiting(chat, palette, cx)),
        )
        .child(head(page, palette, cx))
        .children(bar.map(|bar| {
            div()
                .flex_none()
                .px(space::S7)
                .py(space::S3)
                .border_b_1()
                .border_color(palette.line)
                .child(bar)
        }))
        .child(middle)
        .children(foot.map(|foot| {
            div()
                .flex_none()
                .px(space::S7)
                .py(space::S4)
                .border_t_1()
                .border_color(palette.line)
                .child(foot)
        }))
        .into_any_element()
}

/// The page's name and the way back, across the whole pane, so that Done
/// stands in the same place on every page.
fn head(page: &Page<'_>, palette: Palette, cx: &Context<ChatWindow>) -> impl IntoElement {
    v_flex()
        .flex_none()
        .px(space::S7)
        .pt(space::S5)
        .pb(space::S4)
        .gap(space::S1)
        .border_b_1()
        .border_color(palette.line)
        .child(
            h_flex()
                .justify_between()
                .gap(space::S5)
                .child(div().min_w_0().typeset(Type::HEADING).child(page.name))
                .child(
                    Button::new("page-done")
                        .label("Done")
                        .accessibility_label("Back to the chat")
                        .tooltip(DONE_TIP)
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.back_to_the_chat(window, cx);
                        })),
                ),
        )
        .children(doing_line(page.chat).map(|line| {
            div()
                .typeset(Type::META)
                .text_color(palette.mute)
                .child(SharedString::from(line))
        }))
}

/// The chat's question, above the page wherever the page is scrolled to.
/// All of it leads back to the chat, where the question is answered.
fn waiting(chat: &Behind, palette: Palette, cx: &Context<ChatWindow>) -> AnyElement {
    h_flex()
        .id("page-chat-waits")
        .flex_none()
        .mx(space::S7)
        .mt(space::S5)
        .px(space::S4)
        .py(space::S3)
        .gap(space::S4)
        .justify_between()
        .rounded(size::RADIUS)
        .bg(palette.surf)
        .border_1()
        .border_color(palette.warn)
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| {
            this.back_to_the_chat(window, cx);
        }))
        .child(
            v_flex()
                .min_w_0()
                .gap(space::S1)
                .child(
                    div()
                        .typeset(Type::LABEL)
                        .text_color(palette.warn)
                        .child("THE CHAT WAITS ON YOU"),
                )
                .child(div().typeset(Type::UI).child(WAITS))
                .child(
                    div()
                        .typeset(Type::SMALL)
                        .text_color(palette.mute)
                        .child(SharedString::from(chat.doing.clone())),
                ),
        )
        .child(
            div().flex_none().child(
                Button::new("page-answer")
                    .label("Answer in the chat")
                    .outline()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.back_to_the_chat(window, cx);
                    })),
            ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn behind(doing: &str, asks: bool) -> Behind {
        Behind {
            doing: doing.to_owned(),
            asks,
        }
    }

    #[test]
    fn the_head_says_what_the_chat_behind_is_doing() {
        let chat = behind("Writing the answer, 12 s", false);
        assert_eq!(
            doing_line(Some(&chat)).as_deref(),
            Some("In the chat: Writing the answer, 12 s")
        );
    }

    #[test]
    fn a_chat_that_asks_is_not_also_named_in_the_head() {
        // Its question stands above the head, which says it once.
        let chat = behind("Asking", true);
        assert_eq!(doing_line(Some(&chat)), None);
    }

    #[test]
    fn an_idle_chat_leaves_the_head_alone() {
        assert_eq!(doing_line(None), None);
    }
}
