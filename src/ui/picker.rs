//! The list of models and the effort levels, in the chat window.
//!
//! One place lists everything that can answer: the providers of the setup
//! and the models of the person's ChatGPT plan, with where each one runs.
//! The effort is picked in the same place. The list is drawn from a
//! [`Menu`], which is a pure function of the setup, the sign-in and the
//! engine that runs, and every press goes back to the window as a call.

use std::path::Path;

use acton_ai::session::note::Dollars;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, FocusHandle, Pixels, ScrollHandle, SharedString, Stateful, div, px,
};

use super::account::plan_notice;
use super::choice::one_of;
use super::format;
use super::more::More;
use super::window::ChatWindow;
use crate::account::Effort;
use crate::models::{Blocked, Line, Menu, Offer, Origin, PlanNote, Standing, levels};
use crate::number::Finite;
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// How tall the list gets before it scrolls.
const TALLEST: f32 = 340.0;

/// How much of the window's height the list takes at most, so that the end
/// of the chat, where a question may wait, stays in sight above it.
const SHARE: f32 = 0.4;

/// How tall the list gets in a window of this height.
fn tallest(window: Pixels) -> Pixels {
    px(TALLEST).min(window * SHARE)
}

/// Everything the list shows.
pub(super) struct Shown<'a> {
    /// The models and the note about the plan.
    pub(super) menu: &'a Menu,
    /// The effort asked for from the next message on.
    pub(super) effort: Effort,
    /// The temperature the chat has for itself.
    pub(super) temperature: Option<Finite>,
    /// The model that takes over when the answer that is arriving has
    /// finished, by its provider, if the person picked one meanwhile.
    pub(super) queued: Option<&'a str>,
    /// Whether the person has yet to be told that the app uses their plan.
    pub(super) untold: bool,
    /// Why the last answer failed, if it did. A provider that refuses an
    /// effort says so there.
    pub(super) failed: Option<&'a str>,
    /// The person's home folder, for writing paths the way they do.
    pub(super) home: Option<&'a Path>,
    /// The file the setup's cap keeps its count in, if it names one.
    pub(super) ledger: Option<&'a Path>,
    /// Whether a pick from the plan's list ends the cap on the sign-in.
    pub(super) ends_the_cap: bool,
    /// What was spent so far, where the engine can say.
    pub(super) spend: Option<Dollars>,
    /// The models the setup's providers have besides these.
    pub(super) more: &'a More,
    /// The engine's name for the provider that answers.
    pub(super) answers: &'a str,
    /// Where the list is scrolled to.
    pub(super) scrolled: &'a ScrollHandle,
    /// What has the keyboard when the list was opened by a key.
    pub(super) focus: &'a FocusHandle,
    /// How tall the window is.
    pub(super) window: Pixels,
}

pub(super) fn label(text: &'static str, palette: Palette) -> Div {
    div()
        .typeset(Type::LABEL)
        .text_color(palette.mute)
        .child(text)
}

fn note(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(palette.mute)
        .child(text.into())
}

/// What stands at the end of a model's line: that it answers, the button
/// that picks it, or why it cannot be picked.
fn action(line: &Line, queued: Option<&str>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let said = |text: &'static str, color| {
        div()
            .flex_none()
            .typeset(Type::META)
            .text_color(color)
            .child(text)
    };
    let Offer { provider, name, .. } = &line.offer;
    let tooltip = match &line.standing {
        Standing::Answering => return said("answers", palette.ok),
        // A model that needs a new engine can be picked while an answer is
        // arriving: the window keeps the pick until the answer has finished.
        Standing::Blocked(why @ Blocked::Busy) if queued == Some(provider.as_str()) => {
            return h_flex()
                .flex_none()
                .gap(space::S3)
                .child(said(format::blocked(why), palette.ok))
                .child(
                    Button::new("waiting-cancel")
                        .label("Cancel")
                        .accessibility_label(format!("Cancel the switch to {name}"))
                        .tooltip("What answers now goes on answering.")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.keep_answering(cx))),
                );
        }
        Standing::Blocked(Blocked::Busy) => {
            "Answers once nothing runs any more, here and in the other chats of this folder, and \
             you have looked at what their runs came to. The chat stays, and the folder's engine \
             starts again with this model."
        }
        Standing::Blocked(why) => return said(format::blocked(why), palette.warn),
        Standing::Ready => "Answers from your next message. The chat stays.",
        Standing::Restart => {
            "Answers from your next message. The chat stays, and the engine starts again \
             with this model."
        }
    };
    let picked = provider.clone();
    div().flex_none().child(
        Button::new(SharedString::from(format!("use-{provider}")))
            .label("Use")
            .accessibility_label(format!("Use {name}"))
            .tooltip(tooltip)
            .outline()
            .small()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick(&picked, cx);
                this.make_room_for_the_question(window, cx);
            })),
    )
}

/// One model of the list. This is where a long name is read in full: it
/// goes on over as many lines as it takes, and the note stands under it
/// where both do not fit side by side. The note goes on as well: a number
/// that is cut off reads as a smaller one.
fn line(line: &Line, queued: Option<&str>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let answers = line.standing == Standing::Answering;
    h_flex()
        .min_w_0()
        .gap(space::S4)
        .justify_between()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .gap_x(space::S3)
                .items_baseline()
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .typeset(if answers { Type::UI_STRONG } else { Type::UI })
                        .child(SharedString::from(line.offer.name.clone())),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .typeset(Type::META)
                        .text_color(palette.mute)
                        .child(format::line_note(line)),
                ),
        )
        .child(action(line, queued, palette, cx))
}

/// The part of the list about the person's ChatGPT plan: its models when
/// somebody is signed in, and otherwise what signing in would add.
fn plan(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Option<Div> {
    let menu = shown.menu;
    if menu.plan == PlanNote::Absent {
        return None;
    }
    let listed = menu
        .lines
        .iter()
        .filter(|line| line.offer.origin == Origin::Plan);
    // The file is named once, however many models its cap keeps out.
    let capped = menu.lines.iter().find_map(|line| match &line.standing {
        Standing::Blocked(Blocked::Capped(file)) => Some(format::capped_note(file, shown.home)),
        Standing::Blocked(Blocked::CapSetHere) => Some(format::CAP_SET_HERE.to_owned()),
        _ => None,
    });
    let alone = menu.capped_alone().map(format::capped_alone);
    // OpenAI asks an app to say this before the first request on a plan.
    let told = (shown.untold && menu.plan == PlanNote::Listed).then(plan_notice);
    Some(
        v_flex()
            .gap(space::S2)
            .child(label("YOUR CHATGPT PLAN", palette))
            .children(told.map(|told| note(told, palette)))
            .children(listed.map(|each| line(each, shown.queued, palette, cx)))
            .children(format::plan_note(&menu.plan).map(|said| note(said, palette)))
            .children(
                shown
                    .ends_the_cap
                    .then(|| note(format::CAP_FOR_NOW, palette).text_color(palette.warn)),
            )
            .children(capped.or(alone).map(|capped| {
                div()
                    .typeset(Type::SMALL)
                    .text_color(palette.warn)
                    .child(capped)
            })),
    )
}

fn level(
    effort: Effort,
    chosen: Effort,
    own: Effort,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Button {
    // No pick leaves the effort to the setup file, if it sets one.
    let named = effort.map_or_else(|| format::own_effort(own), |_| format::effort(effort));
    let id = effort.map_or_else(|| "own".to_owned(), |effort| effort.to_string());
    let button = Button::new(SharedString::from(format!("effort-{id}")))
        .label(named.clone())
        .accessibility_label(format!("Effort: {named}"))
        .small()
        .on_click(cx.listener(move |this, _, _, cx| this.reason(effort, cx)));
    one_of(button, effort == chosen, palette)
}

fn efforts(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
    let answering = shown.menu.answering().map(|line| &line.offer);
    let refused = answering.is_some_and(|offer| offer.lacks(shown.effort));
    let said = format::effort_note(answering, shown.effort);
    let own = answering.and_then(|offer| offer.own_effort);
    v_flex()
        .gap(space::S3)
        .child(label("REASONING EFFORT", palette))
        .child(
            h_flex().flex_wrap().gap(space::S3).children(
                levels(answering, shown.effort)
                    .into_iter()
                    .map(|effort| level(effort, shown.effort, own, palette, cx)),
            ),
        )
        .child(if refused {
            div()
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .child(said)
        } else {
            note(said, palette)
        })
        .children(shown.failed.map(|why| {
            div()
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .child(format!("The last answer failed: {why}"))
        }))
}

/// The temperature the chat has for itself, with the way to leave it to the
/// setup again. A chat that has none shows nothing here.
fn own_temperature(
    temperature: Finite,
    answering: Option<&Offer>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> impl IntoElement + use<> {
    let refused = answering.is_some_and(|offer| offer.refuses(temperature));
    let said = note(format::own_temperature(temperature, answering), palette);
    v_flex()
        .gap(space::S3)
        .child(label("TEMPERATURE", palette))
        .child(if refused {
            said.text_color(palette.warn)
        } else {
            said
        })
        .child(
            h_flex().child(
                Button::new("temperature-of-the-setup")
                    .label("Go by the settings again")
                    .accessibility_label("Take this chat's own temperature away")
                    .tooltip("Counts from your next message.")
                    .outline()
                    .small()
                    .on_click(cx.listener(|this, _, _, _| this.leave_temperature())),
            ),
        )
}

/// The list, as it stands above the message box while it is open. Its name
/// and the way out stay at its top while the rest scrolls.
pub(super) fn panel(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> AnyElement {
    let own = shown
        .menu
        .lines
        .iter()
        .filter(|line| line.offer.origin != Origin::Plan);
    let counted = shown.menu.lines.iter().any(|line| line.cap.is_some());
    let done = Button::new("models-done")
        .label("Done")
        .accessibility_label("Close the list of models")
        .tooltip("Close the list")
        .outline()
        .small()
        .on_click(cx.listener(|this, _, window, cx| this.toggle_models(window, cx)));
    let list = v_flex()
        .id("models")
        .gap(space::S5)
        .child(
            v_flex()
                .gap(space::S2)
                .children(own.map(|each| line(each, shown.queued, palette, cx)))
                // Said once, under the models the count is shown on.
                .children(
                    counted.then(|| note(format::cap_scope(shown.ledger, shown.home), palette)),
                )
                // The dollars are the engine's count, at the setup's prices.
                .children(
                    shown
                        .spend
                        .map(|spend| note(format::spend_line(spend), palette)),
                ),
        )
        // Rare, and the settings page leads here for it: above the lists that
        // can be long, so that it is in view when the list opens.
        .children(shown.temperature.map(|temperature| {
            let answering = shown.menu.answering().map(|line| &line.offer);
            own_temperature(temperature, answering, palette, cx)
        }))
        .children(shown.more.section(shown.answers, palette, cx))
        .children(plan(shown, palette, cx))
        .child(efforts(shown, palette, cx));
    above_the_box(
        label("ANSWER WITH", palette),
        done,
        list,
        shown.scrolled,
        shown.focus,
        shown.window,
        palette,
    )
}

/// A list as it stands above the message box in a window of the height
/// `window`, with its name and the way out at its top.
pub(super) fn above_the_box(
    name: Div,
    done: Button,
    list: Stateful<Div>,
    scrolled: &ScrollHandle,
    focus: &FocusHandle,
    window: Pixels,
    palette: Palette,
) -> AnyElement {
    let head = h_flex()
        .flex_none()
        .justify_between()
        .px(space::S4)
        .pt(space::S3)
        .pb(space::S2)
        .child(name)
        .child(done);
    let list = list
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scrolled)
        .pl(space::S4)
        // Room for the bar that shows how far the list is scrolled.
        .pr(space::S5)
        .pb(space::S4);
    v_flex()
        .track_focus(focus)
        .min_h_0()
        .max_h(tallest(window))
        .mx(space::S7)
        .mb(space::S3)
        .rounded(size::RADIUS)
        .bg(palette.surf)
        .border_1()
        .border_color(palette.line)
        .child(head)
        // In a low window the list gives way and scrolls, so that the
        // message box under it stays whole.
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list)
                .vertical_scrollbar(scrolled),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_leaves_some_of_the_chat_in_a_low_window() {
        assert_eq!(tallest(px(520.0)), px(208.0));
        assert_eq!(tallest(px(1200.0)), px(TALLEST));
    }
}
