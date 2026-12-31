//! The chat as it is open now, and opening it again once it went back.
//!
//! Going back to before a message ends the engine's session of the chat: the
//! saved chat goes on as another conversation under the same name, and what
//! came after the message is set aside as a chat of its own
//! ([`acton_ai::session::back`]). The engine goes on running, with its
//! models, its tools and what it knows of the project. What has to be made
//! anew is what belongs to one conversation: the conversation itself, its
//! session and the tool that proposes settings in it.
//!
//! One actor owns that, the [`Reopener`]. It hears from the engine that the
//! chat goes on as another conversation, opens it, and publishes the chat as
//! it is open then ([`Standing`]). Whoever reads a chat reads which one it is
//! from there, so nobody keeps a session that has closed.
//!
//! ```text
//! engine's session ──SessionClosed{goes_on}──▶ Reopener ──Standing──▶ front
//!        front ──OpenAgain{from}──▶ Reopener                          engine
//! ```

use std::sync::Arc;

use acton_ai::config::conversation::ConversationSettings;
use acton_ai::config::tool::{Asker, Proposable, SettingsTool, StartedSettingsTool, Unasked};
use acton_ai::conversation::Conversation;
use acton_ai::memory::MemoryTools;
use acton_ai::messages::Message;
use acton_ai::prelude::ActonAI;
use acton_ai::record::MemoryUse;
use acton_ai::session::asked::Presence;
use acton_ai::session::chat::{CLOSE_LIMIT, SessionClosed};
use acton_ai::session::row;
use acton_ai::session::sessions::{OpenSession, Session};
use acton_ai::shell::ShellOptions;
use acton_ai::tools::present_plan::PresentPlan;
use acton_ai::types::ConversationId;
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::sync::{CancellationToken, watch};

use crate::chat::Queue;
use crate::library::{NotOpened, OpenChat, Taken};
use crate::memory::Remembering;
use crate::plan_first::Guard;
use crate::records::{self, Recording};
use crate::typed::{Said, Typing};

/// The chat as it is open now.
#[derive(Clone, Debug)]
pub struct Open {
    /// How often it was opened again before this in the same engine. Each
    /// opening has rows of its own.
    pub nth: usize,
    /// The conversation, for its history. What is sent to it is the
    /// session's to decide. `None` for the chat of a task, which no other
    /// engine goes on with.
    pub conversation: Option<Conversation>,
    /// The engine's session of it.
    pub session: Session,
    /// The records of its turns.
    pub recording: Recording,
    /// Where what the person types in it is kept.
    pub typing: Typing,
    /// The conversation the store had for the chat when it was last taken.
    /// `None` where it could not be taken yet.
    pub saved_as: Option<ConversationId>,
    /// Says to the session that a person can be asked, for as long as the
    /// chat is the open one. It is not the front's, so that no question of
    /// the model is turned down because the front starts again.
    pub somebody: Arc<Presence>,
}

/// Whether the chat is being opened again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Again {
    /// It is open.
    #[default]
    No,
    /// It went back and is being opened.
    Opening,
    /// It went back and could not be opened, and why. What was open before
    /// takes nothing any more.
    Failed(Arc<str>),
}

/// The chat as it is open, and what is being done about that.
#[derive(Clone, Debug)]
pub struct Standing {
    /// The chat. While another opening is on its way it is the last one.
    pub open: Open,
    /// Whether another is on its way.
    pub again: Again,
}

impl From<Open> for Standing {
    fn from(open: Open) -> Self {
        Self {
            open,
            again: Again::No,
        }
    }
}

/// What a chat is opened with, whichever conversation of it that is.
///
/// Everything in here belongs to the engine and stays when the chat is
/// opened again.
#[derive(Clone, Debug)]
pub(crate) struct Opener {
    pub(crate) ai: ActonAI,
    /// Where the engine's sessions are opened.
    pub(crate) sessions: ActorHandle,
    /// Which of the saved chats it is. `None` for one that is not saved.
    pub(crate) chat: Option<OpenChat>,
    pub(crate) prompt: String,
    /// How the commands of the person's own run.
    pub(crate) commands: ShellOptions,
    /// Whether the model has tools, and so may propose settings.
    pub(crate) tools: bool,
    /// What is remembered of the project.
    pub(crate) memory: Option<Remembering>,
    /// The engine's actor that has the `AGENTS.md` files.
    pub(crate) instructions: Option<ActorHandle>,
    /// The engine's actor that keeps the copies of changed files.
    pub(crate) copies: Option<ActorHandle>,
    /// The engine's actor that writes the records of the turns.
    pub(crate) records: Option<records::Keeper>,
    /// The engine's actor that keeps what the person types.
    pub(crate) typed: Option<ActorHandle>,
}

/// What of a chat there is already.
#[derive(Debug, Default)]
pub(crate) struct Before {
    pub(crate) messages: Vec<Message>,
    /// Those of them that were added to the last question while the model
    /// worked on it.
    pub(crate) added: Vec<Message>,
    pub(crate) rows: Arc<[row::Row]>,
    pub(crate) queue: Queue,
    pub(crate) settings: ConversationSettings,
    /// What the chat was held to where it was open last.
    pub(crate) guard: Guard,
    /// The conversation the store had for the chat when it was last taken.
    pub(crate) saved_as: Option<ConversationId>,
}

impl Opener {
    /// Opens the chat with what there is of it, as the store has it where it
    /// was `taken` from there.
    pub(crate) async fn open(
        &self,
        nth: usize,
        taken: Option<&Taken>,
        before: Before,
    ) -> anyhow::Result<Open> {
        let saved_as = taken.map(|taken| taken.opened.session.conversation_id.clone());
        let remembers = self.memory.as_ref();
        // The session puts the instructions and the facts after the prompt.
        let messages = match remembers {
            Some(memory) => memory.told().resume(before.messages),
            None => before.messages,
        };
        // Near a cap a chat waits for the requests that are on their way,
        // whether anybody looks at it or not.
        let conversation = self.ai.conversation().wait_for_room();
        let conversation = match &saved_as {
            Some(id) => conversation.with_id(id.clone()),
            None => conversation,
        };
        let conversation = conversation
            .system(self.prompt.clone())
            .restore(messages)
            .restore_added(before.added);
        // The session stops the tool it is given when it closes, so each
        // opening gets one of its own.
        let settings_tool = if self.tools {
            Some(settings_tool(&self.ai).await)
        } else {
            None
        };
        // A setup that lists the tools that may run is left as it is: the
        // engine does not offer this one to the model unless it is listed.
        let conversation = match &settings_tool {
            Some(tool) => tool
                .install(conversation)
                .context("the model could not be given its settings")?,
            None => conversation,
        };
        let conversation = match remembers {
            Some(memory) => MemoryTools::new(memory.handle().clone())
                .install(conversation)
                .context("the model could not be given its memory")?,
            None => conversation,
        };
        // It stays with the model whether a plan is wanted or not: a list of
        // tools that changes costs the provider's cache of the chat.
        let conversation = if self.tools {
            PresentPlan::install(conversation)
                .context("the model could not be given a way to show its plan")?
        } else {
            conversation
        };
        let conversation = conversation.build().await;
        // The session asks the desk about this as it opens. Within an engine
        // the desk knows it already.
        if let Some(desk) = self
            .ai
            .approvals()
            .filter(|_| before.guard != Guard::Nothing)
            && !desk.guard(conversation.id(), before.guard).await
        {
            anyhow::bail!("the chat could not be held to a plan first any more");
        }
        let recording = match (&self.records, &self.chat, &saved_as) {
            (Some(records), Some(chat), Some(id)) => {
                let keeps_tool_work = conversation.keeps_tool_rounds();
                let told = remembers.map(|memory| MemoryUse::of(memory.told()));
                records.of(chat, id, keeps_tool_work, told).await
            }
            _ => Recording::default(),
        };
        let said = match taken {
            Some(taken) if before.rows.is_empty() && taken.says_nothing() => {
                if nth == 0 {
                    Said::Nothing
                } else {
                    Said::NothingAnyMore
                }
            }
            _ => Said::Something,
        };
        let typing = match (&self.typed, &saved_as) {
            (Some(typed), Some(id)) => {
                let from = before.saved_as.as_ref();
                Typing::of(typed, id, from, &before.rows, said).await
            }
            _ => Typing::default(),
        };
        let typing = typing.beside(before.queue.waiting());

        let mut opening = OpenSession::new(&self.ai, &conversation)
            .with_rows(before.rows)
            .with_queue(before.queue)
            .with_commands(self.commands.clone())
            .with_settings(before.settings);
        if let Some(taken) = taken {
            opening = opening.saved_as(&taken.opened, &taken.store);
        }
        if let Some(files) = &self.instructions {
            opening = opening.with_instructions(files);
        }
        if let Some(memory) = remembers {
            opening = opening.with_memory(memory.handle(), memory.told().clone());
        }
        if let Some(records) = recording.records() {
            opening = opening.with_records(records);
        }
        if let Some(copies) = &self.copies {
            opening = opening.keeping_files(copies);
        }
        if let Some(tool) = &settings_tool {
            opening = opening.with_settings_tool(tool);
        }
        let session = opening
            .ask(&self.sessions)
            .await
            .context("the chat could not be opened")?;
        let somebody = Arc::new(session.attend().await);
        Ok(Open {
            nth,
            conversation: Some(conversation),
            session,
            recording,
            typing,
            saved_as: saved_as.or(before.saved_as),
            somebody,
        })
    }

    /// Opens the chat again as the store has it now, with the choices made
    /// in it while it was open as `last`.
    ///
    /// Nobody has it: the session let go of it before it said that it
    /// closed. Where this fails, nobody has it either.
    async fn again(&self, last: &Open) -> Result<Open, Arc<str>> {
        let Some(chat) = &self.chat else {
            return Err(Arc::from("it is not a saved chat"));
        };
        let taken = chat.take().await.map_err(|why| refused(&why))?;
        let opened = self.as_kept(last, &taken).await;
        if opened.is_err() {
            chat.leave().await;
        }
        opened.map_err(|error| Arc::from(format!("{error:#}")))
    }

    async fn as_kept(&self, last: &Open, taken: &Taken) -> anyhow::Result<Open> {
        let Taken { opened, store } = taken;
        let rows = opened.rows(store).await?;
        let before = Before {
            messages: opened.history.clone(),
            added: opened.added.clone(),
            rows,
            settings: (*last.session.view().settings.own).clone(),
            // What was typed there can be found in this one too.
            saved_as: last.saved_as.clone(),
            ..Before::default()
        };
        self.open(last.nth + 1, Some(taken), before).await
    }
}

/// Why a chat could not be taken, for a person to read.
pub(crate) fn refused(why: &NotOpened) -> Arc<str> {
    match why {
        NotOpened::Elsewhere => Arc::from("the chat is open in another window"),
        NotOpened::Gone => Arc::from("the chat was deleted"),
        NotOpened::Unread(why) => Arc::from(why.as_str()),
    }
}

/// What the model is told about a setting that only the person can change:
/// where in the window they do it. The engine has said before this that
/// nothing changed and that the person was not asked.
///
/// `key` is the setting's place in a setup file, and empty for a name the
/// engine does not know.
fn where_to_change(key: &[&str]) -> String {
    let place = match key {
        // Which model answers, and how much it reasons, is picked where
        // the next message is written.
        ["default_provider"]
        | ["providers", _, "model" | "reasoning_effort"]
        | ["providers", _, "models", _, "reasoning_effort"] => {
            "They pick the model and its effort under the message box."
        }
        _ => {
            "The Settings page, at the foot of the sidebar, lists every setting and says how each \
             one is changed."
        }
    };
    format!("Tell them where it is done. {place}")
}

/// Starts the tool a model looks up its settings with and proposes changes
/// to them.
///
/// The provider is left out of what it may propose: which one answers
/// decides where the chat is sent, and the window asks about that itself.
async fn settings_tool(ai: &ActonAI) -> StartedSettingsTool {
    SettingsTool::for_runtime(ai)
        .asker(Asker::of_the_chat())
        .may_propose([Proposable::Effort, Proposable::Temperature])
        .for_the_person(|unasked: &Unasked| {
            let key: Vec<&str> = unasked.key.iter().flatten().map(String::as_str).collect();
            where_to_change(&key)
        })
        .start()
        .await
}

/// To the [`Reopener`]: the chat ended with its opening `from`, and is to be
/// opened again. Nothing happens when another one is open or on its way.
#[acton_message]
pub struct OpenAgain {
    /// Which opening ended.
    pub from: usize,
}

/// To itself: what came of opening it.
#[acton_message]
struct Opened {
    from: usize,
    result: Result<Open, Arc<str>>,
}

/// Owns which conversation the chat is open as.
#[acton_actor(no_default)]
#[derive(Default)]
pub struct Reopener {
    /// Always there: `configure` puts them in before the actor starts.
    parts: Option<Parts>,
    /// Says to the task that opens the chat that this actor is stopping.
    stopping: CancellationToken,
}

/// An actor that is cut off never gets to `before_stop`, and a chat that is
/// opened for nobody would stay taken.
impl Drop for Reopener {
    fn drop(&mut self) {
        self.stopping.cancel();
    }
}

#[derive(Clone, Debug)]
struct Parts {
    opener: Arc<Opener>,
    standing: watch::Sender<Standing>,
}

type Running = ManagedActor<Started, Reopener>;

/// Sets up the actor. What it knows is in what it published, so one that its
/// supervisor starts again goes on from there.
pub(crate) fn configure(
    opening: &mut ManagedActor<Idle, Reopener>,
    opener: &Arc<Opener>,
    standing: &watch::Sender<Standing>,
) {
    opening.model.parts = Some(Parts {
        opener: Arc::clone(opener),
        standing: standing.clone(),
    });
    opening
        .mutate_on_sync::<OpenAgain>(|actor, ctx| open_again(actor, ctx.message().from))
        // The engine says this of every session that ends, and only one that
        // went back goes on.
        .mutate_on_sync::<SessionClosed>(|actor, ctx| {
            let closed = ctx.message();
            let from = actor.model.parts.as_ref().and_then(|parts| {
                let open = &parts.standing.borrow().open;
                (*open.session.conversation() == closed.conversation).then_some(open.nth)
            });
            if let (Some(_), Some(from)) = (&closed.goes_on, from) {
                open_again(actor, from);
            }
        })
        .mutate_on::<Opened>(|actor, ctx| {
            let Opened { from, result } = ctx.message().clone();
            let Some(parts) = actor.model.parts.clone() else {
                return Reply::ready();
            };
            let opened = result.is_ok();
            parts.standing.send_if_modified(|standing| {
                let waits = standing.open.nth == from;
                if waits {
                    match result {
                        Ok(open) => *standing = Standing::from(open),
                        Err(why) => standing.again = Again::Failed(why),
                    }
                }
                waits
            });
            Reply::pending(async move {
                // What was set aside is a chat of its own in the list now.
                if let (true, Some(chat)) = (opened, &parts.opener.chat) {
                    chat.was_saved().await;
                }
            })
        });
    opening.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
    opening.after_start(|actor| {
        // The last one of this actor ended before the chat was open.
        let parts = actor.model.parts.as_ref();
        let left = parts.and_then(|parts| {
            let standing = parts.standing.borrow();
            (standing.again == Again::Opening).then_some(standing.open.nth)
        });
        if let (Some(from), Some(parts)) = (left, parts) {
            start_opening(actor, parts, from);
        }
        let handle = actor.handle().clone();
        Reply::pending(async move { handle.subscribe::<SessionClosed>().await })
    });
}

/// Opens the chat again, unless it is no longer open as `from` or that is
/// being done.
fn open_again(actor: &Running, from: usize) {
    let Some(parts) = &actor.model.parts else {
        return;
    };
    let begins = parts.standing.send_if_modified(|standing| {
        let begins = standing.open.nth == from && standing.again != Again::Opening;
        if begins {
            standing.again = Again::Opening;
        }
        begins
    });
    if begins {
        start_opening(actor, parts, from);
    }
}

/// Has it opened beside the actor, which hears what came of it. Tracked, so
/// stopping the actor waits for it. Each step of it ends by itself.
///
/// An actor that stops hears nothing any more. What was opened by then is
/// closed here, so that somebody else can have the chat.
fn start_opening(actor: &Running, parts: &Parts, from: usize) {
    let stopping = actor.model.stopping.clone();
    let handle = actor.handle();
    let opener = Arc::clone(&parts.opener);
    let last = parts.standing.borrow().open.clone();
    let opening = handle.clone();
    drop(handle.tracker().spawn(async move {
        if stopping.is_cancelled() {
            return;
        }
        let result = opener.again(&last).await;
        if let (true, Ok(open)) = (stopping.is_cancelled(), &result) {
            open.session.close(CLOSE_LIMIT).await;
            return;
        }
        if let Err(why) = &result {
            tracing::warn!(%why, "a chat that went back could not be opened again");
        }
        opening.send(Opened { from, result }).await;
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hard_end::cut_off;

    #[tokio::test(flavor = "multi_thread")]
    async fn what_opens_the_chat_hears_that_it_is_for_nobody() -> anyhow::Result<()> {
        let mut app = ActonApp::launch_async().await;
        let mut stopping = CancellationToken::new();

        cut_off::<Reopener>(&mut app, |opening| stopping = opening.stopping.clone()).await?;

        assert!(stopping.is_cancelled());
        app.shutdown_all().await
    }

    #[test]
    fn the_model_can_say_where_the_person_changes_a_setting() {
        for picked in [
            &["default_provider"][..],
            &["providers", "local", "model"],
            &["providers", "local", "reasoning_effort"],
            &["providers", "local", "models", "big", "reasoning_effort"],
        ] {
            assert!(
                where_to_change(picked).contains("under the message box"),
                "{picked:?}"
            );
        }
        for listed in [&["cli", "approval"][..], &["sandbox", "enabled"], &[]] {
            assert!(
                where_to_change(listed).contains("Settings page"),
                "{listed:?}"
            );
        }
    }
}
