//! What a project or a task may use: the two fields it is typed in, and how
//! much of it is used.

use acton_ai::accounting::Allowance;
use acton_ai::projects::work::Spending;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, FocusHandle, Focusable as _, Pixels, Subscription, Window, div, px,
};

pub(super) use crate::projects::limit::Typed;
use crate::projects::limit::Unread;
use crate::theme::{Type, Typeset as _, space};
use crate::ui::format;

/// The room for an amount in dollars, and for a number of tokens.
const DOLLARS: Pixels = px(110.0);
const TOKENS: Pixels = px(150.0);

/// The fields of a limit.
pub(super) struct Fields {
    dollars: Entity<InputState>,
    tokens: Entity<InputState>,
}

impl Fields {
    pub(super) fn new<T: 'static>(window: &mut Window, cx: &mut Context<T>) -> Self {
        let mut field =
            |cx: &mut Context<T>| cx.new(|cx| InputState::new(window, cx).placeholder("No limit"));
        Self {
            dollars: field(cx),
            tokens: field(cx),
        }
    }

    /// Has `hears` told whenever something is typed.
    pub(super) fn listen<T: 'static>(
        &self,
        hears: fn(&mut T, &InputEvent, &mut Context<T>),
        cx: &mut Context<T>,
    ) -> [Subscription; 2] {
        [&self.dollars, &self.tokens]
            .map(|field| cx.subscribe(field, move |this, _, event, cx| hears(this, event, cx)))
    }

    pub(super) fn fill(&self, typed: Typed, window: &mut Window, cx: &mut App) {
        let Typed { dollars, tokens } = typed;
        for (field, says) in [(&self.dollars, dollars), (&self.tokens, tokens)] {
            field.update(cx, |field, cx| field.set_value(says, window, cx));
        }
    }

    pub(super) fn typed(&self, cx: &App) -> Typed {
        let says = |field: &Entity<InputState>| field.read(cx).value().to_string();
        Typed {
            dollars: says(&self.dollars),
            tokens: says(&self.tokens),
        }
    }

    /// The limit, or why there is none.
    pub(super) fn read(&self, cx: &App) -> Result<Allowance, &'static str> {
        self.typed(cx).read().map_err(wrong)
    }

    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        self.dollars.read(cx).focus_handle(cx)
    }

    /// The fields in a row, for the limit of `whose`.
    pub(super) fn row(&self, whose: &str, is_off: bool) -> Div {
        let word = |says: &'static str| div().flex_none().typeset(Type::UI).child(says);
        h_flex()
            .flex_wrap()
            .gap(space::S3)
            .child(word("$"))
            .child(
                div().w(DOLLARS).child(
                    Input::new(&self.dollars)
                        .aria_label(format!("Most dollars {whose} may cost"))
                        .disabled(is_off),
                ),
            )
            .child(word("or"))
            .child(
                div().w(TOKENS).child(
                    Input::new(&self.tokens)
                        .aria_label(format!("Most tokens {whose} may use"))
                        .disabled(is_off),
                ),
            )
            .child(word("tokens, whichever is reached first"))
    }
}

const fn wrong(field: Unread) -> &'static str {
    match field {
        Unread::Dollars => {
            "The limit in dollars is an amount above zero, such as 5 or 2.50. Leave the field \
             empty for no limit."
        }
        Unread::Tokens => {
            "The limit in tokens is a whole number above zero, such as 2,000,000. Leave the field \
             empty for no limit."
        }
    }
}

/// A limit in words, as in `$2.50 or 2,000,000 tokens`.
pub(super) fn says(limit: Allowance) -> String {
    let dollars = limit.microusd.map(format::dollars);
    let tokens = limit
        .tokens
        .map(|most| format!("{} tokens", format::count(most)));
    let both: Vec<_> = dollars.into_iter().chain(tokens).collect();
    if both.is_empty() {
        "no limit".to_owned()
    } else {
        both.join(" or ")
    }
}

/// What was used, and of how much where there is a limit. `None` while there
/// is neither.
pub(super) fn used(spending: &Spending) -> Option<String> {
    // Nothing is said to cost nothing where its price is not known.
    let unpriced = if spending.is_unpriced && says_dollars(spending) {
        ", and some tokens without a price"
    } else {
        ""
    };
    figures(spending).map(|figures| format!("{figures} used{unpriced}"))
}

const fn says_dollars(spending: &Spending) -> bool {
    spending.budget.microusd.is_some() || spending.microusd > 0
}

/// The same as nothing but the figures.
pub(super) fn figures(spending: &Spending) -> Option<String> {
    let Allowance { microusd, tokens } = spending.budget;
    let about = if spending.is_estimated { "about " } else { "" };
    let dollars = match microusd {
        Some(most) => Some(format!(
            "{about}{} of {}",
            format::dollars(spending.microusd),
            format::dollars(most)
        )),
        None => {
            says_dollars(spending).then(|| format!("{about}{}", format::dollars(spending.microusd)))
        }
    };
    let count = format::count(spending.tokens);
    let tokens = match tokens {
        Some(most) => Some(format!("{about}{count} of {} tokens", format::count(most))),
        // Dollars say more, where there are any.
        None => {
            (dollars.is_none() && spending.tokens > 0).then(|| format!("{about}{count} tokens"))
        }
    };
    let parts: Vec<_> = [dollars, tokens].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spent(microusd: u64, tokens: u64, budget: Allowance) -> Spending {
        let mut spending = Spending::default();
        spending.microusd = microusd;
        spending.tokens = tokens;
        spending.budget = budget;
        spending
    }

    #[test]
    fn what_was_used_is_said_against_the_limit_there_is() {
        let none = Allowance::default();
        let both = Allowance {
            microusd: Some(2_500_000),
            tokens: Some(2_000_000),
        };
        let says = |spending: &Spending| used(spending).unwrap_or_default();
        assert_eq!(used(&spent(0, 0, none)), None);
        assert_eq!(says(&spent(420_000, 9_000, none)), "$0.42 used");
        assert_eq!(says(&spent(0, 9_000, none)), "9,000 tokens used");
        assert_eq!(
            says(&spent(420_000, 9_000, both)),
            "$0.42 of $2.50, 9,000 of 2,000,000 tokens used"
        );
        let mut guessed = spent(420_000, 9_000, none);
        guessed.is_estimated = true;
        guessed.is_unpriced = true;
        assert_eq!(
            says(&guessed),
            "about $0.42 used, and some tokens without a price"
        );
    }
}
