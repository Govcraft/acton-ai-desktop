//! A task's chat, as a window draws it and has it answered.
//!
//! The session of the chat is the task's: the engine opened it, and closes it
//! when the task stops. So this only puts a [`Front`] over it, the actor that
//! every chat of the app has between its session and the window. The front
//! lives in the task's own runtime and ends with it.

use std::sync::Arc;

use acton_ai::projects::work::TaskRuns;
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::sync::watch;

use crate::bridge::{self, Bridge};
use crate::caps::Books;
use crate::chat::front::{self, Front};
use crate::instructions;
use crate::missing::Missing;
use crate::models::Offer;
use crate::open_chats::{carry_intents, child};
use crate::opening::{Open, Standing};
use crate::records::Recording;
use crate::roster::Roster;
use crate::servers::{self, Named};
use crate::trust::{Changes, Safeguards, Tools};
use crate::typed::Typing;

/// The root of what the app has of a task's chat.
#[acton_actor]
struct Shown;

/// A window's ends of a task's chat.
#[derive(Clone, Debug)]
pub struct TaskChat {
    /// Where the window says what the person does, and reads the chat.
    pub bridge: Bridge,
    /// The tools the agent has, as the engine itself reports them.
    pub tools: Tools,
    /// The `AGENTS.md` files that the agent is given.
    pub files: instructions::Feed,
    runs: TaskRuns,
    /// The root of what the app has of it.
    shown: SupervisorHandle,
    /// Nobody opens the chat again, because a task doesn't go back. The front
    /// follows the chat for as long as somebody could.
    _stands: Arc<watch::Sender<Standing>>,
}

impl TaskChat {
    /// Whether it is over the session that `runs` has.
    pub(super) fn is_of(&self, runs: &TaskRuns) -> bool {
        let (shown, now) = (&self.runs.session, &runs.session);
        !shown.view().closing && shown.conversation() == now.conversation()
    }

    /// Whether the other is over the same session, which has not ended.
    #[must_use]
    pub fn is_still(&self, other: &Self) -> bool {
        self.is_of(&other.runs)
    }

    /// Whether somebody took the files of its worktree away before, so that
    /// the agent may speak of changes that aren't there.
    #[must_use]
    pub const fn lost_files(&self) -> bool {
        self.runs.lost_files
    }

    /// Whether nothing that the person sent waits to go on.
    pub(super) fn holds_nothing(&self) -> bool {
        self.bridge.feed.published().borrow().queue.is_empty()
    }

    /// Says what the person decided about a file of the project's. The view
    /// of the files says what came of it.
    pub fn about_a_file(&self, said: instructions::Intent) {
        let Some(given) = &self.runs.instructions else {
            return;
        };
        let files = given.files.clone();
        drop(self.shown.tracker().spawn(async move {
            instructions::tell(&files, said).await;
        }));
    }

    /// Puts a front over the chat of `runs`. The models of the setup are
    /// `offers`, and its servers `named`.
    pub(super) async fn open(
        runs: TaskRuns,
        offers: Vec<Offer>,
        named: &[Named],
    ) -> anyhow::Result<Self> {
        let mut runtime = runs.ai.runtime().clone();
        let shown = runtime
            .new_supervisor_with_name::<Shown>("shown".to_owned(), SupervisionStrategy::OneForOne)
            .start()
            .await;
        let (bridge, inlet, publish) = bridge::open();
        let (sees, _) = watch::channel(runs.session.view());
        let open = Open {
            nth: 0,
            conversation: None,
            saved_as: Some(runs.session.conversation().clone()),
            somebody: Arc::new(runs.session.attend().await),
            session: runs.session.clone(),
            recording: Recording::default(),
            typing: Typing::default(),
        };
        let (stands, standing) = watch::channel(Standing::from(open));
        let books = Books::open(&runs.ai).await;
        let counted = match &books {
            Some(books) => books.count().await,
            None => None,
        }
        .unwrap_or_default();
        let start = front::Start {
            ai: runs.ai.clone(),
            standing,
            sees,
            written: watch::Sender::new(None),
            reopener: None,
            chat: None,
            roster: Roster::of(&runs.ai, offers),
            books,
            caps: counted.caps,
            spend: counted.spend,
            // The rule is said on the task's page, which knows whether the
            // folder is the agent's own.
            rule: None,
            by_list: false,
            pictures: None,
            remembers: false,
            goes_back: false,
        };
        let front = shown
            .supervise_with::<Front, _>(&runtime, child("front", &shown, &runtime)?, move |front| {
                front::configure(front, &publish, &start)
            })
            .await
            .context("the front of a task's chat did not start")?;
        // Until the session is closed: nothing sent after that is heard.
        let mut chat = runs.session.watch();
        drop(shown.tracker().spawn(async move {
            tokio::select! {
                () = carry_intents(inlet, front) => {}
                _ = chat.wait_for(|chat| chat.closing) => {}
            }
        }));
        Ok(Self {
            bridge,
            tools: Tools::On {
                folder: runs.folder.clone(),
                confinement: runs.ai.safeguards().confinement,
                changes: Changes::Ask,
                safeguards: Safeguards::of(&runs.ai.safeguards()),
                servers: servers::connected(&runs.ai, named),
                missing: Missing::default(),
            },
            files: runs.instructions.as_ref().map_or_else(
                || instructions::Feed::none(instructions::Off::Setup),
                |given| instructions::Feed::of(given.view.clone()),
            ),
            runs,
            shown,
            _stands: Arc::new(stands),
        })
    }
}
