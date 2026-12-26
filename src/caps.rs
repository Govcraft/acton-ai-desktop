//! A provider's tokens against the cap its setup puts on them.
//!
//! A setup file can cap a provider in tokens, which is the cap for one
//! that has no price, such as a ChatGPT plan. The engine counts the tokens
//! and refuses the request that would pass the cap. The app asks the
//! engine where the count stands and shows it. It keeps no count of its
//! own, so what it shows is what the engine will act on.
//!
//! The count goes on from one engine of a run to the next: see
//! [`crate::spent`]. A provider that reports no usage is counted by the
//! engine's estimate, and the count is then shown as "about".
//!
//! Dollars are the engine's as well. Where the setup gives a provider a
//! price, the engine says what an answer cost ([`Books::cost`]) and what
//! was spent so far, against the setup's spend cap when it has one
//! ([`spent`]). The app prices nothing itself: a provider with no price
//! has no cost here, and that is never shown as zero.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::accounting::UsageSnapshot;
use acton_ai::messages::Usage;
use acton_ai::prelude::ActonAI;

use crate::library::note::Sent;
use acton_reactive::prelude::*;
use serde::{Deserialize, Serialize};

/// How long the broker has to hand on what the providers reported.
const WAIT: Duration = Duration::from_secs(2);

/// One provider's tokens against its cap, as the engine last counted them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenCap {
    /// The tokens counted so far: what was sent, cached or not, and what
    /// the model wrote.
    pub used: u64,
    /// The cap. The engine refuses the provider's next request once the
    /// count has reached it.
    pub cap: u64,
    /// Whether part of the count is the engine's estimate, because the
    /// provider reported no usage for a request. It is shown as "about".
    /// A count that is exact is written as it always was, without this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub estimated: bool,
}

impl TokenCap {
    /// A count the provider reported itself, against its cap.
    #[must_use]
    pub const fn exact(used: u64, cap: u64) -> Self {
        Self {
            used,
            cap,
            estimated: false,
        }
    }

    /// The same count, part of it the engine's estimate.
    #[must_use]
    pub const fn about(self) -> Self {
        Self {
            estimated: true,
            ..self
        }
    }

    /// How many tokens are left before the cap is reached.
    #[must_use]
    pub const fn left(self) -> u64 {
        self.cap.saturating_sub(self.used)
    }

    /// Whether the cap is reached, so that the next request is refused.
    #[must_use]
    pub const fn reached(self) -> bool {
        self.used >= self.cap
    }
}

/// The providers of an engine that are capped in tokens, by the engine's
/// name for each, and where each stands.
pub type TokenCaps = Arc<BTreeMap<Arc<str>, TokenCap>>;

/// What an answer cost, as the engine priced it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cost {
    /// Nothing is said about dollars: the model runs on this machine, on
    /// a plan or in the app, another provider may have answered in its
    /// place, or the turn was answered before the app showed what an
    /// answer costs.
    #[default]
    NotShown,
    /// The answer came from a service the setup gives no price for, so
    /// what it cost is not known. It is not zero.
    NoPrice,
    /// The setup gives a price, and the provider did not say what the
    /// answer used, so there is nothing to price. It is not zero.
    NotReported,
    /// What the setup's prices make of the tokens the answer took, in
    /// millionths of a dollar.
    Micros(u64),
}

impl Cost {
    /// What an answer cost: `priced` is what the engine's rates make of
    /// `usage`, the tokens its provider reported, and `place` is where
    /// the turn was sent.
    ///
    /// A price in the setup is taken at its word wherever the model runs.
    /// Without one, an answer from another machine or a service by name
    /// cost something nobody here can name. One from this machine, from
    /// the app's own model or on a ChatGPT plan is not paid for by the
    /// token, and one from a place nobody can name is not guessed about.
    ///
    /// A usage of nothing at all means that the provider reported none,
    /// never that none was used. The engine then prices nothing, and that
    /// is not what the answer cost.
    #[must_use]
    pub const fn of(priced: Option<u64>, usage: &Usage, place: &Sent) -> Self {
        match (priced, place) {
            (Some(_), _) if usage.is_empty() => Self::NotReported,
            (Some(micros), _) => Self::Micros(micros),
            (None, Sent::Host(_)) => Self::NoPrice,
            (None, Sent::Here | Sent::BuiltIn | Sent::ChatGptPlan | Sent::Unknown) => {
                Self::NotShown
            }
        }
    }

    /// Whether there is nothing to say.
    #[must_use]
    pub const fn is_not_shown(&self) -> bool {
        matches!(self, Self::NotShown)
    }
}

/// What was spent so far, as the engine counts it, in millionths of a
/// dollar, and the setup's spend cap when it has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dollars {
    /// Spent so far.
    pub spent: u64,
    /// The cap. The engine refuses the next request once it is reached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<u64>,
    /// Whether part of the figure is the engine's estimate, because a
    /// provider reported no usage for a request. It is shown as "about".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub estimated: bool,
    /// Whether tokens were counted that have no price in the setup, as
    /// those of a model on this machine or on a plan, and so add nothing
    /// to the figure.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

impl Dollars {
    /// A figure the engine counted from what the providers reported, all
    /// of it priced.
    #[must_use]
    pub const fn exact(spent: u64, cap: Option<u64>) -> Self {
        Self {
            spent,
            cap,
            estimated: false,
            partial: false,
        }
    }

    /// The same figure, as one that is partly the engine's estimate.
    #[must_use]
    pub const fn about(self) -> Self {
        Self {
            estimated: true,
            ..self
        }
    }

    /// The same figure, as one that models without a price add nothing to.
    #[must_use]
    pub const fn partly(self) -> Self {
        Self {
            partial: true,
            ..self
        }
    }

    /// Whether the cap is reached, so that the next request is refused.
    #[must_use]
    pub fn reached(self) -> bool {
        self.cap.is_some_and(|cap| self.spent >= cap)
    }
}

/// What the engine says was spent so far in this run: what its own
/// requests cost and what the engines before it in the run used, priced
/// together by the engine at its own rates. Against the setup's spend
/// cap it is what the cap counts, with the cap.
///
/// `None` when there is nothing honest to say: nothing asked yet in a
/// run without a cap, or nothing that was counted has a price. That is
/// no dollars, and it is never shown as zero.
///
/// A run can move from a model with a price to one without, such as a
/// model on this machine. The engine then gives no figure of its own for
/// "spent so far", and what it counted in dollars is still there: the
/// figure stays, and says that the model without a price adds nothing.
#[must_use]
pub fn spent(usage: &UsageSnapshot) -> Option<Dollars> {
    match usage.spend() {
        Some(spend) => Some(Dollars {
            spent: spend.spent_microusd,
            cap: spend.cap_microusd,
            estimated: spend.estimated,
            partial: spend.unpriced,
        })
        // Tokens without a price and no dollars beside them: no figure.
        .filter(|dollars| dollars.cap.is_some() || dollars.spent > 0 || !dollars.partial),
        None => (usage.counted_microusd > 0).then_some(Dollars {
            spent: usage.counted_microusd,
            cap: None,
            estimated: usage.estimated_requests > 0 || usage.carried.estimated,
            partial: !usage.unpriced.is_empty(),
        }),
    }
}

/// What an answer cost and, where the setup caps what may be spent, where
/// that stood when the turn had ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bill {
    /// What the answer cost.
    #[serde(default, skip_serializing_if = "Cost::is_not_shown")]
    pub cost: Cost,
    /// Where the dollars stood against the setup's spend cap. `None` for
    /// a setup with no such cap: a total with no cap to hold it against
    /// is not put on every answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend: Option<Dollars>,
}

impl Bill {
    /// Whether it says nothing.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.cost.is_not_shown() && self.spend.is_none()
    }

    /// The bill of an answer that cost `cost`, with where the count
    /// `stands` when that is against a cap.
    #[must_use]
    pub fn of(cost: Cost, stands: Option<Dollars>) -> Self {
        Self {
            cost,
            spend: stands.filter(|stands| stands.cap.is_some()),
        }
    }
}

/// Where the engine's count stands: its caps in tokens, and its dollars.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    /// The providers capped in tokens, and where each stands.
    pub caps: TokenCaps,
    /// What was spent so far, where the engine can say.
    pub spend: Option<Dollars>,
}

impl Counted {
    /// The count as the engine's account of what it used gives it.
    #[must_use]
    pub fn of(usage: &UsageSnapshot) -> Self {
        Self {
            caps: Arc::new(counted(usage)),
            spend: spent(usage),
        }
    }
}

/// Where each capped provider stands, from the engine's account of what
/// it used. Empty for an engine with no cap, or with none in tokens.
#[must_use]
pub fn counted(usage: &UsageSnapshot) -> BTreeMap<Arc<str>, TokenCap> {
    usage
        .budget
        .iter()
        .flat_map(|budget| &budget.provider_tokens)
        .map(|(provider, standing)| {
            (
                Arc::from(provider.as_str()),
                TokenCap {
                    used: standing.spent_tokens,
                    cap: standing.limit_tokens,
                    estimated: estimated(usage, provider),
                },
            )
        })
        .collect()
}

/// Whether part of what the engine counts for `provider` is an estimate:
/// in what this engine used, or in what it was started with from the
/// engines before it.
///
/// What was handed on says only that some of it was estimated, not for
/// which provider. So it counts for every provider that anything was
/// handed on for: "about" on an exact count misleads less than an exact
/// figure on a guessed one.
fn estimated(usage: &UsageSnapshot, provider: &str) -> bool {
    let here = usage
        .providers
        .get(provider)
        .is_some_and(|own| own.estimated_requests > 0);
    let before = usage.carried.estimated
        && usage
            .carried
            .providers
            .get(provider)
            .is_some_and(|carried| !carried.is_empty());
    here || before
}

/// What the engine has counted so far. `None` when it did not say, as one
/// that is closing or that counts nothing.
///
/// A provider reports what a request used through the broker before the
/// request's answer is handed back. Once the broker has answered, every
/// report made so far is in the accountant's mailbox, ahead of the
/// question that follows.
///
/// This waits for the engine's accountant, so it is called by a task and
/// never by an actor while it handles a message.
pub async fn usage(ai: &ActonAI) -> Option<UsageSnapshot> {
    if let Err(error) = ai
        .runtime()
        .broker()
        .ask_with_timeout(FlushBroadcasts, WAIT)
        .await
    {
        tracing::debug!(%error, "the broker did not say that the usage was handed on");
    }
    match ai.usage().await {
        Ok(usage) => Some(usage),
        Err(error) => {
            tracing::debug!(%error, "the engine did not say what it has counted");
            None
        }
    }
}

/// The engine's books, for asking where the count stands.
///
/// Asking waits for the engine's accountant, so it is done by a task and
/// never by an actor while it handles a message.
#[derive(Clone, Debug)]
pub struct Books {
    ai: ActonAI,
}

impl Books {
    /// The books of an engine, and where its count stands as it starts:
    /// at nothing, where the engines before it in this run left it, or
    /// where a ledger file left it.
    ///
    /// `None` for an engine that keeps no count. There is nothing to ask
    /// such an engine after a turn.
    pub async fn open(ai: &ActonAI) -> Option<(Self, Counted)> {
        let books = Self { ai: ai.clone() };
        let counted = books.count().await?;
        Some((books, counted))
    }

    /// Where the count stands now. `None` when the engine did not say,
    /// as one that is closing.
    pub async fn count(&self) -> Option<Counted> {
        usage(&self.ai).await.map(|usage| Counted::of(&usage))
    }

    /// What an answer to a turn sent to `provider`, at `place`, cost at
    /// the setup's prices for `usage`.
    ///
    /// The rates and the arithmetic are the engine's, the ones its own
    /// count is made with. They are fixed when the engine starts, so this
    /// asks no actor and waits for nothing.
    ///
    /// Where the setup names others to try when `provider` cannot answer,
    /// nothing is said: the engine does not tell which of them a turn's
    /// tokens went to, and `provider`'s prices may be the wrong ones. The
    /// run's figure is right there too, because the engine counts each
    /// request at the prices of the provider that answered it.
    #[must_use]
    pub fn cost(&self, provider: &str, usage: &Usage, place: &Sent) -> Cost {
        if self.ai.provider_failover(provider).is_some() {
            return Cost::NotShown;
        }
        let priced = self
            .ai
            .pricing()
            .cost_for(provider, usage)
            .map(|cost| cost.total_microusd);
        Cost::of(priced, usage, place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's account of what it used, read the way it writes it:
    /// its caps in tokens, the requests of `plan` it counted by estimate,
    /// and what it was started with.
    fn account(
        provider_tokens: &serde_json::Value,
        estimated_requests: u64,
        carried: &serde_json::Value,
    ) -> UsageSnapshot {
        serde_json::from_value(serde_json::json!({
            "totals": Usage::default(),
            "requests": 1,
            "cost": null,
            "providers": {
                "plan": {
                    "usage": Usage::default(),
                    "requests": 1,
                    "estimated_requests": estimated_requests,
                    "cost": null,
                    "models": {},
                },
            },
            "budget": {
                "total": null,
                "providers": {},
                "provider_tokens": provider_tokens,
                "warn_at_percent": 80,
                "allow_unpriced": false,
            },
            "estimated_requests": estimated_requests,
            "carried": carried,
        }))
        .expect("the engine's account of what it used")
    }

    /// What an earlier engine used for one provider.
    fn handed_on() -> Usage {
        Usage {
            input_tokens: 8_000,
            output_tokens: 1_000,
            ..Usage::default()
        }
    }

    fn nothing_carried() -> serde_json::Value {
        serde_json::json!({ "providers": {} })
    }

    fn capped() -> serde_json::Value {
        serde_json::json!({
            "plan": { "limit_tokens": 2_000_000, "spent_tokens": 412_300 },
            "local": { "limit_tokens": 500_000, "spent_tokens": 9_000 },
        })
    }

    /// The engine's account as [`spent`] reads it: a cap on all spending
    /// or none, what the engine's own requests cost, how many it made,
    /// what it was handed, and what all of it comes to in dollars.
    struct Run<'a> {
        cap: Option<(u64, u64)>,
        own: Option<u64>,
        requests: u64,
        carried: serde_json::Value,
        counted: u64,
        unpriced: &'a [&'a str],
    }

    impl Run<'_> {
        fn account(&self) -> UsageSnapshot {
            let mut usage = account(&serde_json::json!({}), 0, &self.carried);
            usage.requests = self.requests;
            usage.cost =
                serde_json::from_value(self.own.map_or(serde_json::Value::Null, |micros| {
                    serde_json::json!({
                        "input_microusd": micros,
                        "output_microusd": 0,
                        "cache_read_microusd": 0,
                        "cache_creation_microusd": 0,
                        "total_microusd": micros,
                    })
                }))
                .expect("a cost");
            let budget = usage.budget.as_mut().expect("the account has a budget");
            budget.total = serde_json::from_value(self.cap.map_or(
                serde_json::Value::Null,
                |(spent, limit)| {
                    serde_json::json!({ "limit_microusd": limit, "spent_microusd": spent })
                },
            ))
            .expect("a cap in dollars");
            usage.counted_microusd = self.counted;
            usage.unpriced = self.unpriced.iter().map(|&name| name.to_owned()).collect();
            usage
        }
    }

    fn handed() -> serde_json::Value {
        serde_json::json!({ "providers": { "plan": handed_on() } })
    }

    #[test]
    fn an_answer_costs_what_the_engine_priced_or_is_said_to_have_no_price() {
        let far = Sent::Host("api.example.com".to_owned());
        let used = Usage {
            input_tokens: 14_210,
            output_tokens: 1_932,
            ..Usage::default()
        };
        // A price is taken at its word, wherever the model runs.
        for place in [&far, &Sent::Here, &Sent::Unknown] {
            assert_eq!(Cost::of(Some(42_100), &used, place), Cost::Micros(42_100));
        }
        // An answer the setup prices at nothing cost nothing, and says so.
        assert_eq!(Cost::of(Some(0), &used, &Sent::Here), Cost::Micros(0));
        // No price for a service: not known, which is not nothing.
        assert_eq!(Cost::of(None, &used, &far), Cost::NoPrice);
        // No price for what is not paid for by the token: nothing is said.
        for place in [Sent::Here, Sent::BuiltIn, Sent::ChatGptPlan, Sent::Unknown] {
            assert_eq!(Cost::of(None, &used, &place), Cost::NotShown, "{place:?}");
        }
    }

    #[test]
    fn an_answer_whose_tokens_were_not_reported_is_not_said_to_be_free() {
        let far = Sent::Host("api.example.com".to_owned());
        let silent = Usage::default();
        // The engine prices no tokens at nothing. That is not the cost.
        for place in [&far, &Sent::Here, &Sent::Unknown] {
            assert_eq!(Cost::of(Some(0), &silent, place), Cost::NotReported);
        }
        // Without a price it is the price that is missing, or nothing is.
        assert_eq!(Cost::of(None, &silent, &far), Cost::NoPrice);
        assert_eq!(Cost::of(None, &silent, &Sent::Here), Cost::NotShown);
        // Tokens from a cache alone are a report.
        let cached = Usage {
            cache_read_tokens: 10,
            ..silent
        };
        assert_eq!(Cost::of(Some(3), &cached, &far), Cost::Micros(3));
    }

    #[test]
    fn against_a_spend_cap_the_figure_is_what_the_cap_counts() {
        // What this engine's own requests cost is less: the cap also
        // counts what the engines before it used.
        let run = Run {
            cap: Some((420_000, 5_000_000)),
            own: Some(240_000),
            requests: 1,
            carried: handed(),
            counted: 420_000,
            unpriced: &[],
        };
        assert_eq!(
            spent(&run.account()),
            Some(Dollars::exact(420_000, Some(5_000_000)))
        );
        // It is there before the first request, at what was handed on.
        let fresh = Run {
            own: None,
            requests: 0,
            ..run
        };
        assert_eq!(
            spent(&fresh.account()),
            Some(Dollars::exact(420_000, Some(5_000_000)))
        );
        // And at nothing in a run that has spent nothing: a cap stands
        // at zero, which is where it stands.
        let untouched = Run {
            cap: Some((0, 5_000_000)),
            own: None,
            requests: 0,
            carried: nothing_carried(),
            counted: 0,
            unpriced: &[],
        };
        assert_eq!(
            spent(&untouched.account()),
            Some(Dollars::exact(0, Some(5_000_000)))
        );
    }

    #[test]
    fn without_a_cap_the_figure_is_the_runs_and_goes_on_from_chat_to_chat() {
        let first = Run {
            cap: None,
            own: Some(240_000),
            requests: 1,
            carried: nothing_carried(),
            counted: 240_000,
            unpriced: &[],
        };
        assert_eq!(spent(&first.account()), Some(Dollars::exact(240_000, None)));
        // The next engine of the run was handed what the first one used,
        // and the engine counts it in.
        let later = Run {
            carried: handed(),
            counted: 480_000,
            ..first
        };
        assert_eq!(spent(&later.account()), Some(Dollars::exact(480_000, None)));
        // Before it is asked anything, it stands where the run stood.
        let fresh = Run {
            own: None,
            requests: 0,
            carried: handed(),
            counted: 240_000,
            ..first
        };
        assert_eq!(spent(&fresh.account()), Some(Dollars::exact(240_000, None)));
        // Nothing asked in a run that has spent nothing: nothing to say.
        let untouched = Run {
            own: None,
            requests: 0,
            counted: 0,
            ..first
        };
        assert_eq!(spent(&untouched.account()), None);
    }

    #[test]
    fn a_move_to_a_model_without_a_price_keeps_the_runs_dollars() {
        // This engine answered with a model on this machine, which has
        // no price, so it has no cost of its own to give. What the run
        // spent before is still what it spent.
        let moved = Run {
            cap: None,
            own: None,
            requests: 2,
            carried: handed(),
            counted: 240_000,
            unpriced: &["local"],
        };
        assert_eq!(
            spent(&moved.account()),
            Some(Dollars::exact(240_000, None).partly())
        );
        // The other way round: tokens without a price were handed on,
        // and this engine's model has one.
        let back = Run {
            own: Some(240_000),
            requests: 1,
            ..moved
        };
        assert_eq!(
            spent(&back.account()),
            Some(Dollars::exact(240_000, None).partly())
        );
    }

    #[test]
    fn tokens_without_a_price_and_no_dollars_beside_them_are_not_shown_as_zero() {
        // Only a model without a price has answered in this run.
        let local_only = Run {
            cap: None,
            own: None,
            requests: 3,
            carried: nothing_carried(),
            counted: 0,
            unpriced: &["local"],
        };
        assert_eq!(spent(&local_only.account()), None);
        // The same, handed on to an engine whose own model has a price
        // and has not been asked yet: the engine says zero, and says
        // that tokens are left out.
        let handed_on = Run {
            own: Some(0),
            requests: 0,
            carried: handed(),
            ..local_only
        };
        assert_eq!(
            handed_on.account().spend().map(|s| s.spent_microusd),
            Some(0)
        );
        assert_eq!(spent(&handed_on.account()), None);
        // A setup that prices its model at nothing is taken at its word.
        let free = Run {
            own: Some(0),
            requests: 1,
            unpriced: &[],
            ..local_only
        };
        assert_eq!(spent(&free.account()), Some(Dollars::exact(0, None)));
    }

    #[test]
    fn an_estimate_in_the_figure_is_said_to_be_one() {
        let mut usage = Run {
            cap: None,
            own: Some(240_000),
            requests: 1,
            carried: nothing_carried(),
            counted: 240_000,
            unpriced: &[],
        }
        .account();
        usage.estimated_requests = 1;
        assert_eq!(spent(&usage), Some(Dollars::exact(240_000, None).about()));

        // And where the engine has no figure of its own, what was handed
        // on as an estimate stays one.
        let mut moved = Run {
            cap: None,
            own: None,
            requests: 1,
            carried: serde_json::json!({
                "providers": { "plan": handed_on() },
                "estimated": true,
            }),
            counted: 240_000,
            unpriced: &["local"],
        }
        .account();
        assert_eq!(
            spent(&moved),
            Some(Dollars::exact(240_000, None).about().partly())
        );
        moved.carried.estimated = false;
        assert_eq!(spent(&moved), Some(Dollars::exact(240_000, None).partly()));
    }

    #[test]
    fn a_spend_cap_is_reached_at_the_cap_and_past_it() {
        let stands = |spent, cap| Dollars::exact(spent, cap);
        assert!(!stands(4_999_999, Some(5_000_000)).reached());
        assert!(stands(5_000_000, Some(5_000_000)).reached());
        assert!(stands(5_010_000, Some(5_000_000)).reached());
        // Without a cap there is nothing to reach.
        assert!(!stands(5_010_000, None).reached());
    }

    #[test]
    fn a_total_goes_on_a_bill_only_against_a_cap() {
        let stands = |cap| Dollars::exact(420_000, cap);
        let capped = Bill::of(Cost::Micros(42_100), Some(stands(Some(5_000_000))));
        assert_eq!(capped.spend, Some(stands(Some(5_000_000))));
        assert_eq!(capped.cost, Cost::Micros(42_100));
        // A total with no cap to hold it against is not on every answer.
        assert_eq!(
            Bill::of(Cost::Micros(42_100), Some(stands(None))).spend,
            None
        );
        assert!(Bill::of(Cost::NotShown, Some(stands(None))).is_empty());
        assert!(!Bill::of(Cost::NoPrice, None).is_empty());
    }

    #[test]
    fn a_bill_is_kept_in_few_words_and_read_back() {
        let bill = Bill::of(
            Cost::Micros(42_100),
            Some(Dollars::exact(420_000, Some(5_000_000))),
        );
        let text = serde_json::to_string(&bill).expect("a bill as text");
        assert_eq!(
            text,
            r#"{"cost":{"micros":42100},"spend":{"spent":420000,"cap":5000000}}"#
        );
        assert_eq!(
            serde_json::from_str::<Bill>(&text).expect("read back"),
            bill
        );
        // A missing price is a word of its own, never a number.
        let unknown = serde_json::to_string(&Bill::of(Cost::NoPrice, None)).expect("as text");
        assert_eq!(unknown, r#"{"cost":"no_price"}"#);
        assert_eq!(
            serde_json::from_str::<Bill>(&unknown)
                .expect("read back")
                .cost,
            Cost::NoPrice
        );
        // And a bill that says nothing is nothing.
        assert_eq!(
            serde_json::to_string(&Bill::default()).expect("as text"),
            "{}"
        );
        assert_eq!(
            serde_json::from_str::<Bill>("{}").expect("read back"),
            Bill::default()
        );
    }

    #[test]
    fn a_cap_knows_what_is_left_and_when_it_is_reached() {
        let fresh = TokenCap::exact(0, 1_000);
        let partly = TokenCap::exact(250, 1_000);
        let spent = TokenCap::exact(1_000, 1_000);
        // One request can take the count past the cap.
        let past = TokenCap::exact(1_400, 1_000);

        assert_eq!(fresh.left(), 1_000);
        assert_eq!(partly.left(), 750);
        assert_eq!(spent.left(), 0);
        assert_eq!(past.left(), 0);
        assert!(!fresh.reached());
        assert!(!partly.reached());
        assert!(spent.reached());
        assert!(past.reached());
    }

    #[test]
    fn the_engines_count_is_taken_as_it_is() {
        let caps = counted(&account(&capped(), 0, &nothing_carried()));

        assert_eq!(caps.len(), 2);
        assert_eq!(caps.get("plan"), Some(&TokenCap::exact(412_300, 2_000_000)));
        assert_eq!(caps.get("local"), Some(&TokenCap::exact(9_000, 500_000)));
    }

    #[test]
    fn a_count_the_engine_estimated_is_said_to_be_about() {
        // The provider reported no usage for one request of this engine.
        let caps = counted(&account(&capped(), 1, &nothing_carried()));

        assert_eq!(
            caps.get("plan"),
            Some(&TokenCap::exact(412_300, 2_000_000).about())
        );
        // The other provider's count is its own.
        assert_eq!(caps.get("local"), Some(&TokenCap::exact(9_000, 500_000)));
    }

    #[test]
    fn an_estimate_handed_on_from_an_earlier_engine_stays_one() {
        let carried = serde_json::json!({
            "providers": { "local": handed_on() },
            "estimated": true,
        });
        let caps = counted(&account(&capped(), 0, &carried));

        assert_eq!(
            caps.get("local"),
            Some(&TokenCap::exact(9_000, 500_000).about())
        );
        // Nothing was handed on for this one, so its count is exact.
        assert_eq!(caps.get("plan"), Some(&TokenCap::exact(412_300, 2_000_000)));

        // What was handed on as exact stays exact.
        let exact = serde_json::json!({
            "providers": { "local": handed_on() },
        });
        let caps = counted(&account(&capped(), 0, &exact));
        assert_eq!(caps.get("local"), Some(&TokenCap::exact(9_000, 500_000)));
    }

    #[test]
    fn an_engine_without_a_cap_in_tokens_has_none_to_show() {
        // A cap that counts dollars only, and no cap at all.
        let dollars_only = account(&serde_json::json!({}), 0, &nothing_carried());
        assert!(counted(&dollars_only).is_empty());
        let mut uncapped = dollars_only;
        uncapped.budget = None;
        assert!(counted(&uncapped).is_empty());
    }

    #[test]
    fn a_cap_saved_before_estimates_were_told_apart_reads_as_exact() {
        let saved: TokenCap = serde_json::from_str(r#"{"used":412300,"cap":2000000}"#)
            .expect("a cap as an earlier version saved it");
        assert_eq!(saved, TokenCap::exact(412_300, 2_000_000));
        // And an exact count is still written that way.
        assert_eq!(
            serde_json::to_string(&saved).expect("a cap as text"),
            r#"{"used":412300,"cap":2000000}"#
        );
        let about = serde_json::to_string(&saved.about()).expect("a cap as text");
        assert_eq!(about, r#"{"used":412300,"cap":2000000,"estimated":true}"#);
        assert_eq!(
            serde_json::from_str::<TokenCap>(&about).expect("a cap read back"),
            saved.about()
        );
    }
}
