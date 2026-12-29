//! A plan before anything is changed: the switch for it under the message
//! box, the card the model shows its plan on, and what stands under an
//! answer that may be one.
//!
//! What it means, and what is typed for it, is in
//! [`plan_first`](crate::plan_first).

use acton_ai::approval::{Limits, make_safe};
use acton_ai::tools::present_plan;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, div};

use super::calls::{CallKey, Tooling, label};
use super::reason::{self, About, Asked};
use super::transcript;
use super::window::ChatWindow;
use crate::chat::{Answer, ApprovalId, ToolCall};
use crate::plan_first::Guard;
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// What the buttons that agree to a plan say.
const GO_AHEAD: &str = "Go ahead";
const GO_AHEAD_ASKING: &str = "Go ahead, but ask before each change";

/// What stands under the answers to a plan.
const CONSEQUENCE: &str = "Nothing is changed before you agree. After that the model begins, and \
    you are asked about its calls as always. Esc stops the turn.";

/// What stands under an answer that may be a plan. Nobody can tell.
const MAY_BE_A_PLAN: &str = "You asked for a plan first. If this is it, let the model begin. If \
    not, write what should be different. Nothing is changed before you agree.";

/// Why the chat stays as it was when the engine could not hold it.
pub(super) const NOT_HELD: &str =
    "This chat can't be held to a plan first. You are asked about changes as before.";

/// Why a command about a plan does nothing without tools.
pub(super) const NO_TOOLS: &str =
    "The model has no tools in this chat, so there is nothing it could change without a plan.";

/// Why there is nothing to agree to.
pub(super) const NO_PLAN: &str =
    "There is no plan to go ahead with. /plan asks for one before anything is changed.";

/// What the command that agrees takes.
pub(super) const UNCLEAR: &str =
    "/go lets the model begin with its plan, and /go ask has you asked before each change.";

/// What a typed yes does under an answer that may be a plan.
pub(super) const TYPED_YES: &str = "Sent as a message, this lets nothing be changed yet. Press \
    \"Go ahead\" if you agree to the plan, or send it once more as your answer.";

/// What the switch says.
const fn says(guard: Guard) -> &'static str {
    match guard {
        Guard::PlanFirst => "Plan first is on",
        Guard::EachChange => "Asks before each change",
        _ => "Plan first",
    }
}

/// What a press of the switch does.
const fn does(guard: Guard) -> &'static str {
    match guard {
        Guard::PlanFirst => "Stop asking for a plan first",
        Guard::EachChange => "Ask as the settings say again",
        _ => "Have the model show a plan before it changes anything",
    }
}

/// The switch, in the row under the message box.
pub(super) fn switch(guard: Guard, palette: Palette, cx: &Context<ChatWindow>) -> Button {
    let on = guard != Guard::Nothing;
    Button::new("plan-first")
        .accessibility_label(format!("{}. {}", says(guard), does(guard)))
        .tooltip(does(guard))
        .ghost()
        .xsmall()
        .child(
            div()
                .when(on, |label| label.text_color(palette.ok))
                .child(says(guard)),
        )
        .on_click(cx.listener(|this, _, _, cx| this.switch_plan_first(cx)))
}

/// The plan a call shows, when all of it can be on the screen.
pub(super) fn shown_by(tool: &ToolCall) -> Option<&str> {
    present_plan::plan_in(&tool.name, &tool.arguments)
        .filter(|plan| plan.len() <= Limits::default().whole_bytes)
}

/// The plan, formatted as an answer is.
pub(super) fn text(key: &CallKey, plan: &str, palette: Palette) -> Div {
    v_flex()
        .gap(space::S2)
        .child(label("THE MODEL'S PLAN", palette))
        .child(transcript::text(
            format!("{key}-plan"),
            make_safe(plan),
            false,
            palette,
        ))
}

/// The answers to a plan the model shows. While the person writes what
/// should be different, the field stands in place of the buttons.
pub(super) fn answers(
    approval: &ApprovalId,
    open: bool,
    turn: Option<usize>,
    tooling: &Tooling,
    palette: Palette,
) -> Div {
    let card = v_flex().gap(space::S3).child(
        div()
            .typeset(Type::UI_STRONG)
            .child("Go ahead with this plan?"),
    );
    let asked = Asked::Call(approval.clone());
    if let Some(written) = tooling.reasons.get(&asked) {
        return card.child(reason::field(
            &asked,
            &About::Plan,
            written,
            &tooling.window,
            palette,
        ));
    }
    let button = |id: &str, text: &'static str, answer: Answer| {
        let window = tooling.window.clone();
        let approval = approval.clone();
        Button::new(SharedString::from(format!("{approval}-{id}")))
            .label(text)
            .small()
            // A question that has only just appeared takes no answer yet.
            .disabled(!open)
            .on_click(move |_, view, cx| {
                // Fails only when the window has closed.
                let _ = window.update(cx, |this, cx| {
                    this.answer(approval.clone(), answer.clone(), view, cx);
                });
            })
    };
    let yes = tooling.reached_by_key(button("yes", GO_AHEAD, Answer::Yes).outline(), &asked);
    let say = (tooling.window.clone(), asked);
    card.child(
        h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(yes)
            .child(button("asking", GO_AHEAD_ASKING, Answer::YesAskingEach).outline())
            .child(button("no", "No", Answer::No).ghost())
            .child(
                Button::new(SharedString::from(format!("{approval}-why")))
                    .label("Say what to change")
                    .ghost()
                    .small()
                    .disabled(!open)
                    .on_click(move |_, view, cx| {
                        let (window, asked) = &say;
                        // Fails only when the window has closed.
                        let _ = window.update(cx, |this, cx| {
                            this.write_no(asked.clone(), &About::Plan, turn, view, cx);
                        });
                    }),
            ),
    )
    .child(small(CONSEQUENCE, palette))
}

/// What stands under the last answer when it may be a plan: the model
/// often writes it there and does not ask with it.
pub(super) fn offer(turn: usize, tooling: &Tooling, palette: Palette) -> Div {
    let button = |id: &str, text: &'static str, asks: bool| {
        let window = tooling.window.clone();
        Button::new(SharedString::from(format!("{id}-{turn}")))
            .label(text)
            .accessibility_label(format!("{text}: the plan of turn {turn}"))
            .outline()
            .small()
            .on_click(move |_, view, cx| {
                // Fails only when the window has closed.
                let _ = window.update(cx, |this, cx| this.go_ahead(asks, view, cx));
            })
    };
    v_flex()
        .pl(size::INDENT)
        .gap(space::S3)
        .child(small(MAY_BE_A_PLAN, palette))
        .child(
            h_flex()
                .flex_wrap()
                .gap(space::S3)
                .child(button("go-ahead", GO_AHEAD, false))
                .child(button("go-ahead-asking", GO_AHEAD_ASKING, true)),
        )
}

fn small(text: &'static str, palette: Palette) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(palette.mute)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_says_what_is_on_and_what_a_press_does() {
        assert_eq!(says(Guard::Nothing), "Plan first");
        assert!(does(Guard::Nothing).contains("before it changes anything"));
        assert!(says(Guard::PlanFirst).ends_with("is on"));
        assert!(does(Guard::PlanFirst).starts_with("Stop"));
        assert_ne!(says(Guard::EachChange), says(Guard::PlanFirst));
    }
}
