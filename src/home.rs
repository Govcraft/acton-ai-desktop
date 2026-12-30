//! What the engines of several folders have in common.
//!
//! The model's tools, their folder and their sandbox belong to an engine, so
//! an app that works in several folders at once has an engine for each. What
//! the person set up for all of their work is there once all the same: the
//! settings, the spend cap and what was spent, what a provider allows, and
//! the sign-in. One engine without tools holds them for as long as the
//! others run, and each of those is launched beside it.

use acton_ai::prelude::{ActonAI, ActonAIBuilder};
use acton_ai::safe_defaults::SafeStart;
use acton_reactive::prelude::*;
use anyhow::Context as _;

use crate::engine::{self, Launch};
use crate::setup;
use crate::spent::Keeper;
use crate::trust::Changes;

/// Holds what the engines beside it share. It must outlive each of them.
#[derive(Debug)]
pub struct Home {
    ai: ActonAI,
    /// Where this run's count against the caps is kept, which is told what
    /// all of them used when this stops.
    spent: Option<Keeper>,
}

/// The way to a [`Home`], for an engine that is launched beside it.
#[derive(Clone, Debug)]
pub struct Shared(ActonAI);

impl Shared {
    /// Has the engine that `builder` launches share what the home holds.
    pub(crate) fn lend(&self, builder: ActonAIBuilder) -> ActonAIBuilder {
        builder.beside(&self.0)
    }
}

impl Home {
    /// Starts what engines launched like `launch` can share: the same setup,
    /// models and sign-ins. Its folder and its chat are of no matter.
    ///
    /// The caps start from what this run used so far.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not accept the setup.
    pub async fn launch(launch: &Launch) -> anyhow::Result<Self> {
        let Launch {
            model,
            tools,
            answer_with,
            closed,
            source,
            spent,
            ..
        } = launch;
        // The rule about changes that the window has is everybody's to begin
        // with. An engine that starts with a stricter one keeps it.
        let changes = tools
            .changes()
            .or_else(|| model.config().map(Changes::in_setup))
            .unwrap_or(Changes::Ask);
        let start = engine::closed_here()
            .and(closed.clone())
            .sign_ins
            .iter()
            .fold(SafeStart::to_share(), SafeStart::sign_in);
        let start = source
            .iter()
            .fold(start, |start, source| start.settings_file(&source.file));
        let builder = ActonAI::builder().app_name(setup::APP);
        let builder = engine::with_model(
            engine::counting_from(builder, spent.as_ref(), model).await,
            model.clone(),
            |config| setup::with_approval(config, changes),
            start,
            answer_with.as_deref(),
        )?;
        let builder = engine::in_no_folder(builder, model.apart());
        let (said, _) = runtime::mpsc::unbounded_channel();
        let ai = engine::hearing(engine::started_from(builder, source.as_ref()), said)
            .start_without_what_failed()
            .launch()
            .await
            .context("what the folders share did not start")?;
        Ok(Self {
            ai,
            spent: spent.clone(),
        })
    }

    /// The way here, for [`Launch::home`].
    #[must_use]
    pub fn shared(&self) -> Shared {
        Shared(self.ai.clone())
    }

    /// Stops it, once every engine beside it has stopped, and says what they
    /// all used to where this run's count is kept.
    ///
    /// # Errors
    ///
    /// Fails if it did not stop in time.
    pub async fn shutdown(self) -> anyhow::Result<()> {
        engine::stop(self.ai, self.spent.as_ref())
            .await
            .context("what the folders share did not stop cleanly")
    }
}
