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

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::accounting::UsageSnapshot;
use acton_ai::prelude::ActonAI;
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
    /// The books of an engine, and where its capped providers stand as it
    /// starts: at nothing, where the engines before it in this run left
    /// them, or where a ledger file left them.
    ///
    /// `None` for an engine that caps no provider in tokens. There is
    /// nothing to ask such an engine after a turn.
    pub async fn open(ai: &ActonAI) -> Option<(Self, TokenCaps)> {
        let books = Self { ai: ai.clone() };
        let caps = books.caps().await.filter(|caps| !caps.is_empty())?;
        Some((books, caps))
    }

    /// Where the capped providers stand now. `None` when the engine did
    /// not say, as one that is closing.
    pub async fn caps(&self) -> Option<TokenCaps> {
        usage(&self.ai).await.map(|usage| Arc::new(counted(&usage)))
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::messages::Usage;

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
