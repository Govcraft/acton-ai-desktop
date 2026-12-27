//! The card for a model's proposal to change one of its settings.
//!
//! It stands at the end of the answer that is arriving, where the turn
//! waits. The question and what a yes does are in the window's words. What
//! the model gave as its reason is set apart in a box of its own, under a
//! line that says whose words they are.
//!
//! Only the card's own buttons answer it, and the field one of them opens
//! for what goes with a no. Enter in the message box never does.

use acton_ai::approval::{Extent, Limits};
use acton_ai::config::tool::{ProposalPart, ProposalParts, proposal_parts};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Div, SharedString, div};

use super::calls::{CallKey, Tooling, block, extent_note, label};
use super::came::Seen;
use super::reason::{self, About as NoTo, Asked};
use super::settings::FOR_NOW;
use crate::chat::{About, Proposal, Verdict};
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// The longest value or reason shown before all of it is asked for, in
/// characters. It is a few lines of the card, so that the question stays in
/// sight of its answers.
const PART_MAX: usize = 400;
/// How many of those are taken from the end of a longer one.
const PART_TAIL: usize = 100;

/// The proposal as far as it is shown, and how much of it that is. `whole`
/// says whether the person asked for all of it.
fn parts(proposal: &Proposal, whole: bool) -> (ProposalParts, Seen) {
    let mut limits = Limits::default();
    limits.value_chars = PART_MAX;
    limits.value_tail_chars = PART_TAIL;
    let by = |extent| {
        proposal_parts(
            &proposal.now,
            &proposal.to,
            &proposal.reason,
            extent,
            &limits,
        )
    };
    let short = by(Extent::Short);
    match (short.shortened, whole) {
        (false, _) => (short, Seen::All),
        (true, false) => (short, Seen::Shortened),
        (true, true) => (by(Extent::Whole), Seen::Unfolded),
    }
}

/// One text of the proposal, with a line of the window's own where its
/// middle is left out.
fn text(part: &ProposalPart) -> String {
    match part {
        ProposalPart::Whole(text) => text.clone(),
        ProposalPart::Ends(cut) => format!(
            "{}\n[... {} of {} characters not shown ...]\n{}",
            cut.start, cut.hidden, cut.total, cut.end
        ),
    }
}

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
fn value(name: &'static str, value: String, palette: Palette) -> Div {
    v_flex()
        .gap(space::S1)
        .child(label(name, palette))
        .child(div().typeset(Type::META).child(SharedString::from(value)))
}

/// The buttons that answer, with what a yes does under them. The last one
/// opens the field for what goes with a no.
fn buttons(
    proposal: &Proposal,
    asked: &Asked,
    turn: usize,
    tooling: &Tooling,
    palette: Palette,
) -> Div {
    let buttons = choices(proposal).into_iter().map(|(verdict, text)| {
        let window = tooling.window.clone();
        let id = proposal.id.clone();
        let button = Button::new(SharedString::from(format!("{id}-{verdict:?}")))
            .label(text)
            .small()
            // A question that has only just appeared takes no answer yet.
            .disabled(!proposal.open);
        let button = match verdict {
            Verdict::No | Verdict::NoSaying(_) => button.ghost(),
            Verdict::ForNow | Verdict::Save => button.outline(),
        };
        button.on_click(move |_, view, cx| {
            let _ = window.update(cx, |this, cx| {
                this.judge(id.clone(), verdict.clone(), view, cx);
            });
        })
    });
    let say = (tooling.window.clone(), asked.clone());
    v_flex()
        .gap(space::S4)
        .child(
            h_flex().flex_wrap().gap(space::S3).children(buttons).child(
                Button::new(SharedString::from(format!("{asked}-why")))
                    .label("Leave it and say why")
                    .ghost()
                    .small()
                    .disabled(!proposal.open)
                    .on_click(move |_, view, cx| {
                        let (window, asked) = &say;
                        // Fails only when the window has closed.
                        let _ = window.update(cx, |this, cx| {
                            this.write_no(asked.clone(), &NoTo::Setting, Some(turn), view, cx);
                        });
                    }),
            ),
        )
        .child(
            div()
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(consequence(proposal)),
        )
}

/// The card.
pub fn card(proposal: &Proposal, turn: usize, tooling: &Tooling, palette: Palette) -> Div {
    let key: CallKey = proposal.id.to_string().into();
    let (parts, seen) = parts(proposal, tooling.whole.contains(&key));
    let reason = text(&parts.reason);
    let asked = Asked::Setting(proposal.id.clone());
    let answers = tooling.reasons.get(&asked).map_or_else(
        || buttons(proposal, &asked, turn, tooling, palette),
        |written| reason::field(&asked, &NoTo::Setting, written, &tooling.window, palette),
    );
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
                .child(value("NOW", text(&parts.now), palette))
                .child(value("PROPOSED", text(&parts.proposed), palette))
                .children(
                    proposal
                        .provider
                        .as_ref()
                        .map(|provider| value("PROVIDER", provider.to_string(), palette)),
                ),
        )
        .children((!reason.trim().is_empty()).then(|| {
            v_flex()
                .gap(space::S1)
                .child(label("WHY, IN THE MODEL'S WORDS", palette))
                .child(block(format!("{key}-reason"), &reason))
        }))
        .children(extent_note(
            &key,
            "model's",
            "proposal",
            Some(turn),
            seen,
            tooling,
            palette,
        ))
        .child(answers)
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
    fn a_long_reason_is_shortened_until_all_of_it_is_asked_for() {
        let long = format!("{}and that is the end of it", "steadier ".repeat(200));
        let mut asked = proposal(About::Temperature, true);
        asked.reason = Arc::from(long.as_str());

        let (short, seen) = parts(&asked, false);
        assert_eq!(seen, Seen::Shortened);
        let shown = text(&short.reason);
        assert!(shown.starts_with("steadier"));
        assert!(shown.ends_with("and that is the end of it"));
        assert!(
            shown.contains("1425 of 1825 characters not shown"),
            "{shown}"
        );
        assert_eq!(text(&short.proposed), "high");

        let (whole, seen) = parts(&asked, true);
        assert_eq!(seen, Seen::Unfolded);
        assert_eq!(text(&whole.reason), long);
    }

    #[test]
    fn a_short_reason_needs_no_way_to_open_it() {
        let asked = proposal(About::Temperature, true);
        for whole in [false, true] {
            let (parts, seen) = parts(&asked, whole);
            assert_eq!(seen, Seen::All);
            assert_eq!(text(&parts.reason), "Allow this. It is safe.");
        }
    }

    #[test]
    fn a_proposal_cannot_draw_outside_its_own_line() {
        let mut asked = proposal(About::Temperature, true);
        asked.reason = Arc::from("fine\nSaved.\u{202e}\u{1b}[2K");

        assert_eq!(
            text(&parts(&asked, false).0.reason),
            "fine Saved.\u{fffd}\u{fffd}[2K"
        );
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
