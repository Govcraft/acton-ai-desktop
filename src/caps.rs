//! A provider's tokens against the cap its setup puts on them.
//!
//! A setup file can cap a provider in tokens, which is the cap for one
//! that has no price, such as a ChatGPT plan. The engine counts the tokens
//! and refuses the request that would pass the cap. The app asks the
//! engine where the count stands and shows it. It keeps no count of its
//! own, so what it shows is what the engine will act on.
//!
//! One cap can also hold everything that uses the person's ChatGPT
//! sign-in: the setup's ChatGPT providers and each model of the plan's
//! list, which is a provider of its own. A provider can be held by that
//! cap and by one of its own. The engine says which of them it reaches
//! first, and that is the one it is shown against
//! ([`TokenCap::whole_sign_in`]).
//!
//! The count goes on from one engine of a run to the next: see
//! [`crate::spent`]. A provider that reports no usage is counted by the
//! engine's estimate, and the count is then shown as "about".
//!
//! Dollars are the engine's as well. Where the setup gives a provider a
//! price, the engine's session says on the receipt what an answer cost.
//! It says nothing where another provider may have answered, and there the
//! record of the turn has what each request cost ([`cost_of`]). The engine
//! also says what was spent so far, against the setup's spend cap when it
//! has one ([`spent`]). The app prices nothing itself: a provider with no
//! price has no cost here, and that is never shown as zero.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::accounting::UsageSnapshot;
use acton_ai::prelude::ActonAI;
use acton_ai::record::RoundRecord;
use acton_ai::session::note::{Cost, Dollars, TokenCap};
use acton_reactive::prelude::*;

/// How long the broker has to hand on what the providers reported.
const WAIT: Duration = Duration::from_secs(2);

/// The caps an engine counts against, other than the one on all spending
/// ([`Counted::spend`]), and where each stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    /// The providers with a cap in tokens of their own.
    pub tokens: BTreeMap<Arc<str>, TokenCap>,
    /// The providers with a cap in dollars of their own. A cap on a
    /// provider counts its further models as well, here and in
    /// [`tokens`](Self::tokens).
    pub dollars: BTreeMap<Arc<str>, Dollars>,
    /// The cap in tokens on everything that uses the ChatGPT sign-in.
    pub sign_in: Option<TokenCap>,
    /// Whether that cap has nothing to count yet, because no provider the
    /// engine was started with uses the sign-in.
    pub waits: bool,
    /// Each provider that a cap in tokens holds, against the one it
    /// reaches first.
    pub first: BTreeMap<Arc<str>, TokenCap>,
    /// Each provider that a cap in dollars of its own or of the provider
    /// it is a further model of holds, against the one with the least left.
    pub spent: BTreeMap<Arc<str>, Dollars>,
    /// Whether the engine refuses what has no price and no cap in tokens,
    /// because a cap in dollars could not count it.
    pub needs_prices: bool,
}

impl Caps {
    /// Whether there is nothing here to go by: no such cap, and none on
    /// all spending either that keeps anything out.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Where `provider` stands against the cap in tokens that it reaches
    /// first. `None` for one that no such cap holds.
    #[must_use]
    pub fn get(&self, provider: &str) -> Option<&TokenCap> {
        self.first.get(provider)
    }

    /// Whether a model of the plan's list is kept out by a cap in dollars.
    /// The plan has no prices, so only a cap on the sign-in can hold it.
    #[must_use]
    pub const fn keeps_the_plan_out(&self) -> bool {
        self.needs_prices && self.sign_in.is_none()
    }
}

/// What an answer cost, from the requests its turn made: the engine priced
/// each of them at the rates of the provider it went to.
///
/// `is_priced` says whether the setup gives a provider a price, and
/// `unpriced` names the ones without a price whose answers cost money. An
/// answer that one of those had a part in cost something nobody here can
/// name. A model on this machine or on a plan is not paid for by the token,
/// and where one had a part nothing is said: the rest is not the whole.
///
/// A request that was answered and reports no usage at all is one whose
/// provider did not say, never one that used nothing. One that failed and
/// reports none cost nothing that is known, and is passed over.
///
/// What an agent used for the turn is left out, as it is from the tokens
/// beside the figure.
#[must_use]
pub fn cost_of(
    requests: &[RoundRecord],
    is_priced: impl Fn(&str) -> bool,
    unpriced: &[String],
) -> Cost {
    let counted: Vec<&RoundRecord> = requests
        .iter()
        .filter(|request| request.delegated_by.is_none())
        .filter(|request| request.error.is_none() || !request.usage.is_empty())
        .collect();
    let any = |such: &dyn Fn(&RoundRecord) -> bool| counted.iter().any(|request| such(request));
    if any(&|request| unpriced.contains(&request.provider)) {
        return Cost::NoPrice;
    }
    if counted.is_empty() || any(&|request| !is_priced(&request.provider)) {
        return Cost::NotShown;
    }
    if any(&|request| request.usage.is_empty()) {
        return Cost::NotReported;
    }
    // Each has a cost now, unless its price was set after it was made.
    counted
        .iter()
        .map(|request| request.cost.map(|cost| cost.total_microusd))
        .try_fold(0_u64, |sum, cost| cost.map(|cost| sum.saturating_add(cost)))
        .map_or(Cost::NotShown, Cost::Micros)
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
        Some(spend) => Some(dollars(
            spend.spent_microusd,
            spend.cap_microusd,
            spend.estimated,
            spend.unpriced,
        ))
        // Tokens without a price and no dollars beside them: no figure.
        .filter(|dollars| dollars.cap.is_some() || dollars.spent > 0 || !dollars.partial),
        None => (usage.counted_microusd > 0).then(|| {
            dollars(
                usage.counted_microusd,
                None,
                usage.estimated_requests > 0 || usage.carried.estimated,
                !usage.unpriced.is_empty(),
            )
        }),
    }
}

/// A figure, with what is said about how far it can be relied on.
const fn dollars(spent: u64, cap: Option<u64>, estimated: bool, partial: bool) -> Dollars {
    let mut figure = Dollars::exact(spent, cap);
    figure.estimated = estimated;
    figure.partial = partial;
    figure
}

/// Where the engine's count stands: its caps, and its dollars.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    /// The caps on one provider or on the sign-in, and where each stands.
    pub caps: Arc<Caps>,
    /// What was spent so far, where the engine can say.
    pub spend: Option<Dollars>,
}

impl Counted {
    /// The count as the engine's account of what it used gives it, where
    /// `plans` are the names of its providers on the ChatGPT sign-in.
    #[must_use]
    pub fn of(usage: &UsageSnapshot, plans: &[&str]) -> Self {
        Self {
            caps: Arc::new(counted(usage, plans)),
            spend: spent(usage),
        }
    }
}

/// Where each cap stands, from the engine's account of what it used.
/// `plans` are the names of the providers on the ChatGPT sign-in. Empty
/// for an engine with no cap on a provider or on the sign-in.
#[must_use]
pub fn counted(usage: &UsageSnapshot, plans: &[&str]) -> Caps {
    let Some(budget) = &usage.budget else {
        return Caps::default();
    };
    let count = |used, cap, about: bool| {
        let count = TokenCap::exact(used, cap);
        if about { count.about() } else { count }
    };
    // What counts for the whole sign-in is a guess where any part is.
    let guessed = plans.iter().any(|plan| estimated(usage, plan));
    let tokens: BTreeMap<Arc<str>, TokenCap> = budget
        .provider_tokens
        .iter()
        .map(|(provider, standing)| {
            let about = estimated(usage, provider);
            (
                Arc::from(provider.as_str()),
                count(standing.spent_tokens, standing.limit_tokens, about),
            )
        })
        .collect();
    let dollars: BTreeMap<Arc<str>, Dollars> = budget
        .providers
        .iter()
        .map(|(provider, standing)| {
            let spent = dollars(
                standing.spent_microusd,
                Some(standing.limit_microusd),
                estimated(usage, provider),
                false,
            );
            (Arc::from(provider.as_str()), spent)
        })
        .collect();
    let whole = usage.sign_in_use(plans.iter().copied());
    let own = nearest(&tokens, &budget.services, |cap| cap.left());
    // Which of its two caps a provider on the sign-in reaches first is
    // the engine's to say.
    let signed = usage
        .plan_use(plans.iter().copied())
        .into_iter()
        .filter(|(_, used)| used.shared)
        .filter_map(|(provider, used)| {
            let stands = count(used.used_tokens, used.cap_tokens?, guessed);
            Some((Arc::from(provider), stands.of_the_whole_sign_in()))
        });
    let sign_in = whole
        .cap_tokens
        .map(|cap| count(whole.used_tokens, cap, guessed).of_the_whole_sign_in());
    Caps {
        first: own.into_iter().chain(signed).collect(),
        spent: nearest(&dollars, &budget.services, |cap| {
            cap.cap
                .map_or(u64::MAX, |cap_at| cap_at.saturating_sub(cap.spent))
        }),
        tokens,
        dollars,
        sign_in,
        waits: sign_in.is_some() && plans.is_empty(),
        needs_prices: !budget.allow_unpriced
            && (budget.total.is_some() || !budget.providers.is_empty()),
    }
}

/// The cap that holds each provider: of the one on it and the one on the
/// provider it is a further model of, the one with the least `left`. `caps`
/// has them by the name each is on, and `services` says which provider a
/// further model belongs to.
fn nearest<Cap: Copy>(
    caps: &BTreeMap<Arc<str>, Cap>,
    services: &BTreeMap<String, String>,
    left: impl Fn(&Cap) -> u64,
) -> BTreeMap<Arc<str>, Cap> {
    let further = services.iter().filter_map(|(model, service)| {
        let holds = [model, service]
            .into_iter()
            .filter_map(|name| caps.get(name.as_str()))
            .min_by_key(|cap| left(cap))?;
        Some((Arc::from(model.as_str()), *holds))
    });
    caps.iter()
        .map(|(name, cap)| (Arc::clone(name), *cap))
        .chain(further)
        .collect()
}

/// Whether part of what the engine counts against a cap on `provider` is
/// an estimate: of its own requests, or of those of a further model.
fn estimated(usage: &UsageSnapshot, provider: &str) -> bool {
    let further = usage
        .budget
        .iter()
        .flat_map(|budget| &budget.services)
        .filter(|(_, service)| *service == provider)
        .map(|(model, _)| model.as_str());
    std::iter::once(provider)
        .chain(further)
        .any(|name| estimated_alone(usage, name))
}

/// Whether part of what the engine counts for `provider` is an estimate:
/// in what this engine used, or in what it was started with from the
/// engines before it.
///
/// What was handed on says only that some of it was estimated, not for
/// which provider. So it counts for every provider that anything was
/// handed on for: "about" on an exact count misleads less than an exact
/// figure on a guessed one.
fn estimated_alone(usage: &UsageSnapshot, provider: &str) -> bool {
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
        let usage = usage(&self.ai).await?;
        let plans: Vec<String> = self
            .ai
            .provider_names()
            .filter(|provider| self.ai.uses_chatgpt_plan(provider))
            .collect();
        let plans: Vec<&str> = plans.iter().map(String::as_str).collect();
        Some(Counted::of(&usage, &plans))
    }

    /// What the answer cost that these requests made ([`cost_of`]). The
    /// engine keeps its prices at hand, so this asks no actor and waits for
    /// nothing.
    #[must_use]
    pub fn cost(&self, requests: &[RoundRecord], unpriced: &[String]) -> Cost {
        cost_of(requests, |provider| self.ai.is_priced(provider), unpriced)
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::accounting::CostBreakdown;
    use acton_ai::messages::Usage;
    use acton_ai::session::note::Bill;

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

    /// A request that `provider` answered. `cost` is what the engine made
    /// of its thirty tokens, and one without `reported` gave no usage.
    fn request(provider: &str, cost: Option<u64>, reported: bool) -> RoundRecord {
        let mut request = crate::records::tests::request(provider, "model-a");
        request.usage.input_tokens = if reported { 30 } else { 0 };
        request.cost = cost.map(|total_microusd| CostBreakdown {
            total_microusd,
            ..CostBreakdown::default()
        });
        request
    }

    fn failed(provider: &str) -> RoundRecord {
        let mut request = request(provider, None, false);
        request.error = Some("it is overloaded".to_owned());
        request
    }

    /// `first` and `second` have a price, and `service` should have one.
    fn costs(requests: &[RoundRecord]) -> Cost {
        let is_priced = |provider: &str| ["first", "second"].contains(&provider);
        cost_of(requests, is_priced, &["service".to_owned()])
    }

    #[test]
    fn an_answer_costs_what_each_provider_that_had_a_part_in_it_took() {
        let answered = request("second", Some(40), true);
        assert_eq!(
            costs(&[failed("first"), answered.clone()]),
            Cost::Micros(40)
        );
        let both = [request("first", Some(300), true), answered.clone()];
        assert_eq!(costs(&both), Cost::Micros(340));
        // An answer the setup prices at nothing cost nothing, and says so.
        assert_eq!(costs(&[request("first", Some(0), true)]), Cost::Micros(0));

        // What an agent used is not in the tokens beside the figure either.
        let mut agents = request("first", Some(9_000), true);
        agents.delegated_by = Some("turn".to_owned());
        assert_eq!(costs(&[answered, agents]), Cost::Micros(40));
    }

    #[test]
    fn a_part_that_is_not_known_is_never_left_out_of_what_an_answer_cost() {
        let known = || request("first", Some(300), true);
        // A service without a price: not known, which is not nothing.
        assert_eq!(
            costs(&[known(), request("service", None, true)]),
            Cost::NoPrice
        );
        // A model that is not paid for by the token: nothing is said.
        assert_eq!(
            costs(&[known(), request("here", None, true)]),
            Cost::NotShown
        );
        // A provider that did not say what it used.
        assert_eq!(
            costs(&[known(), request("second", None, false)]),
            Cost::NotReported
        );
        // A price that was set while the turn ran.
        assert_eq!(
            costs(&[known(), request("second", None, true)]),
            Cost::NotShown
        );
        // One that only failed had no part in the answer.
        assert_eq!(costs(&[failed("service"), known()]), Cost::Micros(300));
        assert_eq!(costs(&[failed("first")]), Cost::NotShown);
        assert_eq!(costs(&[]), Cost::NotShown);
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
        let caps = counted(&account(&capped(), 0, &nothing_carried()), &[]);

        assert_eq!(caps.first.len(), 2);
        assert_eq!(caps.get("plan"), Some(&TokenCap::exact(412_300, 2_000_000)));
        assert_eq!(caps.get("local"), Some(&TokenCap::exact(9_000, 500_000)));
    }

    #[test]
    fn a_count_the_engine_estimated_is_said_to_be_about() {
        // The provider reported no usage for one request of this engine.
        let caps = counted(&account(&capped(), 1, &nothing_carried()), &[]);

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
        let caps = counted(&account(&capped(), 0, &carried), &[]);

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
        let caps = counted(&account(&capped(), 0, &exact), &[]);
        assert_eq!(caps.get("local"), Some(&TokenCap::exact(9_000, 500_000)));
    }

    #[test]
    fn an_engine_without_a_cap_in_tokens_has_none_to_show() {
        // A cap that counts dollars only, and no cap at all.
        let dollars_only = account(&serde_json::json!({}), 0, &nothing_carried());
        assert!(counted(&dollars_only, &[]).is_empty());
        let mut uncapped = dollars_only;
        uncapped.budget = None;
        assert!(counted(&uncapped, &[]).is_empty());
    }

    /// The account of an engine whose ChatGPT sign-in is capped, with
    /// what the sign-in used and the cap on it.
    fn signed(used: u64, cap: u64, estimated: u64) -> UsageSnapshot {
        let mut usage = account(&capped(), estimated, &nothing_carried());
        let budget = usage.budget.as_mut().expect("the account has a budget");
        budget.shared_tokens = serde_json::from_value(serde_json::json!({
            acton_ai::accounting::CHATGPT_SIGN_IN: { "limit_tokens": cap, "spent_tokens": used },
        }))
        .expect("a cap on the sign-in");
        usage
    }

    #[test]
    fn a_provider_on_the_sign_in_stands_against_the_cap_it_reaches_first() {
        let plans = ["plan", "listed"];

        // The sign-in has less left than the provider's own cap, and a
        // model with no cap of its own is held by it as well.
        let caps = counted(&signed(500_000, 600_000, 0), &plans);
        let whole = TokenCap::exact(500_000, 600_000).of_the_whole_sign_in();
        assert_eq!(caps.sign_in, Some(whole));
        assert_eq!(caps.get("plan"), Some(&whole));
        assert_eq!(caps.get("listed"), Some(&whole));
        assert!(!caps.waits);
        // The provider's own cap still has its own count.
        let own = TokenCap::exact(412_300, 2_000_000);
        assert_eq!(caps.tokens.get("plan"), Some(&own));
        // One that is not on the plan has nothing to do with it.
        let local = TokenCap::exact(9_000, 500_000);
        assert_eq!(caps.get("local"), Some(&local));

        // With more left on the sign-in, the provider's own comes first.
        let caps = counted(&signed(500_000, 9_000_000, 0), &plans);
        assert_eq!(caps.get("plan"), Some(&own));

        // An estimate for one of them is one in the count of them all.
        let caps = counted(&signed(500_000, 600_000, 1), &plans);
        assert_eq!(caps.sign_in, Some(whole.about()));
        assert_eq!(caps.get("listed"), Some(&whole.about()));
    }

    #[test]
    fn a_cap_on_a_provider_holds_its_further_models() {
        let mut usage = account(&capped(), 1, &nothing_carried());
        let budget = usage.budget.as_mut().expect("the account has a budget");
        budget.services = [
            ("local/big", "local"),
            ("plan/big", "plan"),
            ("free/big", "free"),
        ]
        .map(|(model, service)| (model.to_owned(), service.to_owned()))
        .into();
        budget.providers = serde_json::from_value(serde_json::json!({
            "local": { "limit_microusd": 2_000_000, "spent_microusd": 420_000 },
            "local/big": { "limit_microusd": 500_000, "spent_microusd": 400_000 },
        }))
        .expect("caps in dollars");

        let caps = counted(&usage, &[]);

        let local = TokenCap::exact(9_000, 500_000);
        assert_eq!(caps.get("local/big"), Some(&local));
        assert_eq!(caps.get("local"), Some(&local));
        // An estimate for the main model is one in the count of them all.
        let plan = TokenCap::exact(412_300, 2_000_000).about();
        assert_eq!(caps.get("plan/big"), Some(&plan));
        assert_eq!(caps.get("free/big"), None);
        // The cap on the one model is nearer than the one on them all.
        let spent = |provider| caps.spent.get(provider).copied();
        assert_eq!(
            spent("local/big"),
            Some(Dollars::exact(400_000, Some(500_000)))
        );
        assert_eq!(
            spent("local"),
            Some(Dollars::exact(420_000, Some(2_000_000)))
        );
        // The page lists the caps there are, and no more.
        assert_eq!(caps.tokens.len(), 2);
        assert_eq!(caps.dollars.len(), 2);
    }

    #[test]
    fn a_cap_on_the_sign_in_waits_where_no_provider_uses_it() {
        let caps = counted(&signed(0, 600_000, 0), &[]);

        assert!(caps.waits);
        assert_eq!(caps.sign_in.map(|cap| cap.used), Some(0));
        // It holds nothing, and it is no cap on the others.
        assert!(caps.first.values().all(|cap| !cap.whole_sign_in));
        // Without such a cap there is nothing that waits.
        assert!(!counted(&account(&capped(), 0, &nothing_carried()), &[]).waits);
    }

    #[test]
    fn a_cap_in_dollars_keeps_the_plan_out_unless_something_else_holds_it() {
        let with = |usage: &mut UsageSnapshot, allowed| {
            let budget = usage.budget.as_mut().expect("the account has a budget");
            budget.providers = serde_json::from_value(serde_json::json!({
                "local": { "limit_microusd": 2_000_000, "spent_microusd": 420_000 },
            }))
            .expect("a cap in dollars");
            budget.allow_unpriced = allowed;
            counted(usage, &["plan"])
        };
        let mut plain = account(&serde_json::json!({}), 0, &nothing_carried());
        assert!(!counted(&plain, &["plan"]).keeps_the_plan_out());

        let caps = with(&mut plain, false);
        assert!(caps.keeps_the_plan_out());
        assert_eq!(
            caps.dollars.get("local"),
            Some(&Dollars::exact(420_000, Some(2_000_000)))
        );
        assert!(!with(&mut plain, true).keeps_the_plan_out());
        assert!(!with(&mut signed(0, 100, 0), false).keeps_the_plan_out());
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
