//! A provider's tokens against the cap its setup puts on them.
//!
//! A setup file can cap a provider in tokens, which is the cap for one
//! that has no price, such as a ChatGPT plan. The engine counts the tokens
//! and refuses the request that would pass the cap. The app asks the
//! engine where the count stands and shows it. It keeps no count of its
//! own, so what it shows is what the engine will act on.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::accounting::BudgetStatus;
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
}

impl TokenCap {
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

/// Where each capped provider stands, from the engine's account of its
/// caps. Empty for an engine with no cap, or with none in tokens.
#[must_use]
pub fn counted(budget: Option<&BudgetStatus>) -> BTreeMap<Arc<str>, TokenCap> {
    budget
        .into_iter()
        .flat_map(|budget| &budget.provider_tokens)
        .map(|(provider, standing)| {
            (
                Arc::from(provider.as_str()),
                TokenCap {
                    used: standing.spent_tokens,
                    cap: standing.limit_tokens,
                },
            )
        })
        .collect()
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
    /// starts: at nothing, or where a ledger file left them.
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
    ///
    /// A provider reports what a request used through the broker before
    /// the request's answer is handed back. Once the broker has answered,
    /// every report made so far is in the accountant's mailbox, ahead of
    /// the question that follows.
    pub async fn caps(&self) -> Option<TokenCaps> {
        if let Err(error) = self
            .ai
            .runtime()
            .broker()
            .ask_with_timeout(FlushBroadcasts, WAIT)
            .await
        {
            tracing::debug!(%error, "the broker did not say that the usage was handed on");
        }
        match self.ai.usage().await {
            Ok(usage) => Some(Arc::new(counted(usage.budget.as_ref()))),
            Err(error) => {
                tracing::debug!(%error, "the engine did not say where its caps stand");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's account of its caps, read the way it writes it.
    fn account(provider_tokens: serde_json::Value) -> BudgetStatus {
        serde_json::from_value(serde_json::json!({
            "total": null,
            "providers": {},
            "provider_tokens": provider_tokens,
            "warn_at_percent": 80,
            "allow_unpriced": false,
        }))
        .expect("the engine's account of its caps")
    }

    #[test]
    fn a_cap_knows_what_is_left_and_when_it_is_reached() {
        let fresh = TokenCap {
            used: 0,
            cap: 1_000,
        };
        let partly = TokenCap {
            used: 250,
            cap: 1_000,
        };
        let spent = TokenCap {
            used: 1_000,
            cap: 1_000,
        };
        // One request can take the count past the cap.
        let past = TokenCap {
            used: 1_400,
            cap: 1_000,
        };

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
        let account = account(serde_json::json!({
            "plan": { "limit_tokens": 2_000_000, "spent_tokens": 412_300 },
        }));

        let caps = counted(Some(&account));

        assert_eq!(caps.len(), 1);
        assert_eq!(
            caps.get("plan"),
            Some(&TokenCap {
                used: 412_300,
                cap: 2_000_000
            })
        );
    }

    #[test]
    fn an_engine_without_a_cap_in_tokens_has_none_to_show() {
        // No cap at all, and a cap that counts dollars only.
        assert!(counted(None).is_empty());
        assert!(counted(Some(&account(serde_json::json!({})))).is_empty());
    }
}
