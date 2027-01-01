//! What the engines of several folders have in common.
//!
//! The model's tools, their folder and their sandbox belong to an engine, so
//! an app that works in several folders at once has an engine for each. What
//! the person set up for all of their work is there once all the same: the
//! settings, the spend cap and what was spent, what a provider allows, and
//! the sign-in. One engine without tools holds them for as long as the
//! others run, and each of those is launched beside it. The app's own list of
//! the chats that are open is one of those things too.

use acton_ai::config::{ListSettings, SettingSource};
use acton_ai::prelude::{ActonAI, ActonAIBuilder};
use acton_ai::safe_defaults::SafeStart;
use acton_reactive::prelude::*;
use anyhow::Context as _;

use crate::engine::{self, Launch};
use crate::open_chats::actor::OpenList;
use crate::projects;
use crate::settings::APPROVAL;
use crate::setup;
use crate::spent::Keeper;
use crate::tasks;
use crate::trust::Changes;

/// The root of the app's own actors that the folders share.
#[acton_actor]
struct Common;

/// Holds what the engines beside it share. It must outlive each of them.
#[derive(Debug)]
pub struct Home {
    ai: ActonAI,
    /// The one list of the chats that are open, whichever engine they are in.
    chats: OpenList,
    /// What is known of the person's projects. `None` where nobody said which
    /// folder has them.
    projects: Option<projects::actor::Kept>,
    /// What agents do in those projects. `None` where nothing is handed out.
    tasks: Option<tasks::actor::Kept>,
    /// The root of the app's own actors.
    common: SupervisorHandle,
    /// Where this run's count against the caps is kept, which is told what
    /// all of them used when this stops.
    spent: Option<Keeper>,
}

/// The way to a [`Home`], for an engine that is launched beside it.
#[derive(Clone, Debug)]
pub struct Shared {
    ai: ActonAI,
    chats: OpenList,
    projects: Option<projects::actor::Kept>,
    tasks: Option<tasks::actor::Kept>,
}

impl Shared {
    /// Has the engine that `builder` launches share what the home holds.
    pub(crate) fn lend(&self, builder: ActonAIBuilder) -> ActonAIBuilder {
        builder.beside(&self.ai)
    }

    /// The rule about changes that the person has set for this run, in
    /// whichever folder. `None` when they have set none, and then a setup
    /// says it.
    pub(crate) async fn changes(&self) -> Option<Changes> {
        let listed = self.ai.config_keeper().ask(ListSettings).await;
        let listed = listed.inspect_err(
            |error| tracing::warn!(%error, "the settings that the folders share are not known"),
        );
        let entries = listed.ok()?.entries;
        let rule = entries
            .iter()
            .find(|entry| entry.key.join(".") == APPROVAL)?;
        if rule.source != SettingSource::ThisRun {
            return None;
        }
        let written = rule.value.as_ref().and_then(|value| value.as_str());
        Some(Changes::ruled(written))
    }

    /// The list that the engine's chats are put in.
    pub(crate) fn chats(&self) -> OpenList {
        self.chats.clone()
    }

    /// The person's projects, for a window.
    pub(crate) fn projects(&self) -> Option<projects::Bridge> {
        Some(self.projects.as_ref()?.bridge())
    }

    /// What agents do in them, for a window.
    pub(crate) fn tasks(&self) -> Option<tasks::Bridge> {
        Some(self.tasks.as_ref()?.bridge())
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
            projects,
            tasks,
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
        let mut runtime = ai.runtime().clone();
        let common = runtime
            .new_supervisor_with_name::<Common>(
                "common".to_string(),
                SupervisionStrategy::OneForOne,
            )
            .start()
            .await;
        let begun = async {
            let chats = OpenList::start(&runtime, &common).await?;
            let projects = match projects.clone() {
                Some(folder) => {
                    // A run without tasks has none that a project could keep.
                    let work = tasks.as_ref().map(|places| places.tasks.clone());
                    let work = work.unwrap_or_else(|| folder.join("tasks"));
                    let answers = launch.agents.answers.clone();
                    let started =
                        projects::actor::Kept::start(&mut runtime, &common, folder, work, answers);
                    let started = started.await;
                    Some(started?)
                }
                None => None,
            };
            let tasks = match tasks.clone().filter(|_| projects.is_some()) {
                Some(places) => {
                    let setup = engine::for_tasks(&ai, launch, changes, places);
                    Some(tasks::actor::Kept::start(&runtime, &common, setup).await?)
                }
                None => None,
            };
            anyhow::Ok((chats, projects, tasks))
        };
        match begun.await {
            Ok((chats, projects, tasks)) => Ok(Self {
                ai,
                chats,
                projects,
                tasks,
                common,
                spent: spent.clone(),
            }),
            Err(error) => {
                if let Err(error) = ai.shutdown().await {
                    tracing::warn!(%error, "what the folders share did not stop cleanly");
                }
                Err(error)
            }
        }
    }

    /// Where the app's own actors that the folders share are started.
    pub(crate) fn root(&self) -> (&ActorRuntime, &SupervisorHandle) {
        (self.ai.runtime(), &self.common)
    }

    /// The way here, for [`Launch::home`].
    #[must_use]
    pub fn shared(&self) -> Shared {
        Shared {
            ai: self.ai.clone(),
            chats: self.chats.clone(),
            projects: self.projects.clone(),
            tasks: self.tasks.clone(),
        }
    }

    /// Stops it, once every engine beside it has stopped, and says what they
    /// all used to where this run's count is kept.
    ///
    /// # Errors
    ///
    /// Fails if it did not stop in time.
    pub async fn shutdown(self) -> anyhow::Result<()> {
        if let Some(projects) = &self.projects {
            projects.close();
        }
        // Their agents stop and what they did is written down, while there
        // is still something to write it with.
        if let Some(tasks) = &self.tasks {
            tasks.leave().await;
        }
        if let Err(error) = self.common.stop().await {
            tracing::warn!(%error, "what the folders share did not stop cleanly");
        }
        engine::stop(self.ai, self.spent.as_ref())
            .await
            .context("what the folders share did not stop cleanly")
    }
}
