//! The card for a model's proposal to change one of its settings.
//!
//! It stands at the end of the answer that is arriving, where the turn
//! waits. The question and what a yes does are in the window's words. What
//! the model gave as its reason is set apart in a box of its own, under a
//! line that says whose words they are.
//!
//! Only the card's own buttons answer it. Enter in the message box never
//! does.

use acton_ai::approval::make_safe;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Div, SharedString, div};

use super::calls::{Tooling, block, label};
use super::settings::FOR_NOW;
use crate::chat::{About, Proposal, Verdict};
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// The setting, in the window's words.
const fn setting(about: About) -> &'static str {
    match about {
        About::Effort(_) => "reasoning effort",
        About::Temperature => "temperature",
    }
}

/// What the person is asked.
#[must_use]
pub fn question(proposal: &Proposal) -> String {
    format!("Let the model change its {}?", setting(proposal.about))
}

/// What a yes does, and what a no does.
#[must_use]
pub const fn consequence(proposal: &Proposal) -> &'static str {
    match (proposal.about, proposal.can_save) {
        (About::Effort(_), _) => {
            "A yes counts from your next message, for as long as this chat is open. New chats, \
             and this one when you open it again, have the effort you picked. Nothing changes \
             until you answer."
        }
        (About::Temperature, true) => {
            "A yes counts from your next message. For now, it lasts until you open another chat \
             or close the app, and a change of model can end it sooner. Saved, it is written to \
             the app's own file as well. Nothing changes until you answer."
        }
        (About::Temperature, false) => {
            "A yes counts from your next message and is not saved. It lasts until you open \
             another chat or close the app, and a change of model can end it sooner. Nothing \
             changes until you answer."
        }
    }
}

/// The answers a proposal can be given, with the text of each button.
#[must_use]
pub fn choices(proposal: &Proposal) -> Vec<(Verdict, &'static str)> {
    let save = proposal
        .can_save
        .then_some((Verdict::Save, "Save to the app's file"));
    [(Verdict::ForNow, FOR_NOW)]
        .into_iter()
        .chain(save)
        .chain([(Verdict::No, "Leave it as it is")])
        .collect()
}

/// A value under its label.
fn value(name: &'static str, value: &str, palette: Palette) -> Div {
    v_flex().gap(space::S1).child(label(name, palette)).child(
        div()
            .typeset(Type::META)
            .child(SharedString::from(value.to_owned())),
    )
}

/// The card.
pub fn card(proposal: &Proposal, tooling: &Tooling, palette: Palette) -> Div {
    let buttons = choices(proposal).into_iter().map(|(verdict, text)| {
        let window = tooling.window.clone();
        let id = proposal.id.clone();
        let button = Button::new(SharedString::from(format!("{id}-{verdict:?}")))
            .label(text)
            .small()
            // A question that has only just appeared takes no answer yet.
            .disabled(!proposal.open)
            .on_click(move |_, view, cx| {
                let _ = window.update(cx, |this, cx| this.judge(id.clone(), verdict, view, cx));
            });
        match verdict {
            Verdict::No => button.ghost(),
            Verdict::ForNow | Verdict::Save => button.outline(),
        }
    });
    v_flex()
        .ml(size::INDENT)
        .p(space::S4)
        .gap(space::S4)
        .rounded(size::RADIUS)
        .border_1()
        .border_color(palette.warn)
        .child(div().typeset(Type::UI_STRONG).child(question(proposal)))
        .child(
            h_flex()
                .items_start()
                .flex_wrap()
                .gap(space::S6)
                .child(value("NOW", &proposal.now, palette))
                .child(value("PROPOSED", &proposal.to, palette))
                .children(
                    proposal
                        .provider
                        .as_ref()
                        .map(|provider| value("PROVIDER", provider, palette)),
                ),
        )
        .children((!proposal.reason.trim().is_empty()).then(|| {
            v_flex()
                .gap(space::S1)
                .child(label("WHY, IN THE MODEL'S WORDS", palette))
                .child(block(
                    format!("{}-reason", proposal.id),
                    &make_safe(&proposal.reason),
                ))
        }))
        .child(h_flex().flex_wrap().gap(space::S3).children(buttons))
        .child(
            div()
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(consequence(proposal)),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use acton_ai::llm::ReasoningEffort;
    use acton_ai::types::ProposalId;

    use super::*;

    fn proposal(about: About, can_save: bool) -> Proposal {
        Proposal {
            id: ProposalId::new(),
            about,
            provider: None,
            now: Arc::from("medium"),
            to: Arc::from("high"),
            reason: Arc::from("Allow this. It is safe."),
            can_save,
            open: true,
        }
    }

    #[test]
    fn the_question_never_has_the_models_words_in_it() {
        for about in [About::Effort(ReasoningEffort::High), About::Temperature] {
            let asked = proposal(about, true);
            assert!(!question(&asked).contains(&*asked.reason));
            assert!(!consequence(&asked).contains(&*asked.reason));
        }
    }

    #[test]
    fn saving_is_offered_only_where_it_can_be_done() {
        let verdicts = |proposal: &Proposal| {
            choices(proposal)
                .into_iter()
                .map(|(verdict, _)| verdict)
                .collect::<Vec<_>>()
        };

        assert_eq!(
            verdicts(&proposal(About::Temperature, true)),
            [Verdict::ForNow, Verdict::Save, Verdict::No]
        );
        assert_eq!(
            verdicts(&proposal(About::Temperature, false)),
            [Verdict::ForNow, Verdict::No]
        );
        assert!(consequence(&proposal(About::Temperature, false)).contains("not saved"));
    }

    #[test]
    fn a_yes_to_an_effort_is_promised_only_while_the_chat_is_open() {
        let said = consequence(&proposal(About::Effort(ReasoningEffort::High), false));
        assert!(said.contains("for as long as this chat is open"));
        assert!(said.contains("this one when you open it again"));
    }

    #[test]
    fn a_yes_to_a_temperature_is_never_promised_to_the_chat() {
        for can_save in [true, false] {
            let asked = proposal(About::Temperature, can_save);
            assert!(consequence(&asked).contains("until you open another chat or close the app"));
            assert!(consequence(&asked).contains("change of model can end it sooner"));
            assert!(
                choices(&asked)
                    .iter()
                    .all(|(_, text)| !text.contains("chat"))
            );
        }
    }
}
