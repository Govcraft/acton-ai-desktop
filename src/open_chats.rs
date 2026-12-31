//! The chats that are open in the engines.
//!
//! An engine has one [`Ground`]: what every chat in it stands on, such as the
//! models, the tools' folder, the facts of the project and the actors that
//! write records. On that a [`Chat`] is opened. It has actors of its own, for
//! its session, its window's end of the bridge, the files that steer it, its
//! pictures and calling the person back, and a supervisor of its own over
//! them. So an actor that fails in one chat is started again there, and
//! nothing outside that chat hears of it.
//!
//! Which chats are open, and which of them is in front, is for the
//! [`OpenChats`](actor::OpenChats) to say. A front end reaches it through
//! [`Chats`].
//!
//! This file is wiring only, as [`crate::engine`] is. What a chat does is
//! decided by its actors.

pub(crate) mod actor;
mod id;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::again::follow::Planning;
use acton_ai::config::conversation::ConversationSettings;
use acton_ai::conversation::Conversation;
use acton_ai::instructions::{InstructionFiles, InstructionFilesConfig, InstructionsView};
use acton_ai::memory::facts::window_holds_memory;
use acton_ai::pictures::{self, ChatPictures, PicturesConfig};
use acton_ai::prelude::ActonAI;
use acton_ai::session::choices::ChatSettings;
use acton_ai::session::sessions::Session;
use acton_ai::session::view::{Leaving, View};
use acton_ai::shell::ShellOptions;
use acton_ai::types::TurnId;
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::sync::watch;
use tokio::sync::OnceCell;

use crate::account::Effort;
use crate::bridge::{self, Bridge, Inbound, Inlet};
use crate::calling::{self, Caller};
use crate::caps::Books;
use crate::chat::drawing::finished;
use crate::chat::front::{self, Front, Publish};
use crate::chat::state::Answers;
use crate::chat::{ChatView, WasSent};
use crate::checks::runs::LaunchedWith;
use crate::copies;
use crate::engine::{self, Carried};
use crate::instructions;
use crate::library::{ChatId, OpenChat, Taken};
use crate::memory::{self, ForChat, MemoryView, ProjectFacts, Remembering};
use crate::mention;
use crate::number::Finite;
use crate::opening::{self, Again, Before, Open, Opener, Reopener, Standing};
use crate::own_model::{self, AnsweredBy};
use crate::records;
use crate::roster::Roster;
use crate::trust::rule::Rule;
use crate::typed;

pub use actor::{AtStake, Chats, Done, OpenNow, OpenOne, Runs, Seen, Stands, Unopened};
pub use id::{EngineId, OpenId};

/// How long a chat gets to save what is not saved and to let go of what it
/// holds. The rest of an engine's stop still has its time.
const CLOSE_DEADLINE: Duration = Duration::from_secs(2);

/// How long the front of a chat may take to publish it before it is asked
/// again. It does so from memory.
const PUBLISHES_WITHIN: Duration = Duration::from_secs(10);

/// What every chat of an engine stands on.
///
/// There is one of each thing in here however many chats are open, and each
/// chat that is opened is given it.
#[derive(Debug)]
pub(crate) struct Ground {
    /// Which engine it is of.
    pub(crate) id: EngineId,
    pub(crate) ai: ActonAI,
    /// Where the engine's sessions are opened.
    pub(crate) sessions: ActorHandle,
    /// The root of the app's own actors, which the chats' supervisors are
    /// under.
    pub(crate) workspace: SupervisorHandle,
    /// What the model is told it is.
    pub(crate) prompt: String,
    /// The folder the tools work in. `None` where the model has none.
    pub(crate) folder: Option<PathBuf>,
    /// What happens to a call that can change something, as the engine rules
    /// at any time. `None` where the model has no tools.
    pub(crate) rule: Option<Rule>,
    /// Whether the setup lists the tools that may run.
    pub(crate) by_list: bool,
    /// What is remembered about the project, or why no chat is told of it.
    pub(crate) facts: Result<ProjectFacts, memory::Off>,
    /// What finds a chat's `AGENTS.md` files, or why no chat uses any.
    pub(crate) steering: Result<Steering, instructions::Off>,
    /// What reads the pictures of the folder.
    pub(crate) pictures: Option<mention::Files>,
    /// What the engine can answer with.
    pub(crate) roster: Roster,
    /// The engine's books, where it keeps a count.
    pub(crate) books: Option<Books>,
    /// The library's actor that decides when the person is told something.
    pub(crate) attention: ActorHandle,
    /// Whether the setup wants the person called back.
    pub(crate) calls_back: bool,
    /// How the model is to answer in a chat as it is opened.
    pub(crate) answering: Answering,
    /// What is to be kept beside the chats.
    pub(crate) keeps: Keeps,
    /// What keeps it, once a chat was opened that has something to keep.
    pub(crate) keepers: OnceCell<Keepers>,
}

/// What is to be kept beside the saved chats, as the setup has it.
#[derive(Clone, Debug)]
pub(crate) struct Keeps {
    /// How much room the records of the turns may take, in MB. `None` keeps
    /// none.
    pub(crate) records_mb: Option<u64>,
    /// The same for the copies of changed files.
    pub(crate) copies_mb: Option<u64>,
    /// Whether the model may be asked what a right answer must have.
    pub(crate) suggests: bool,
    /// What a turn that is run again is launched with.
    pub(crate) runs_with: LaunchedWith,
}

/// The engine's actors that keep something beside the saved chats. One of
/// each does it for every chat.
#[derive(Clone, Debug, Default)]
pub(crate) struct Keepers {
    /// Writes the records of the turns.
    records: Option<records::Keeper>,
    /// Keeps the copies of changed files.
    copies: Option<ActorHandle>,
    /// Keeps what the person types.
    typed: Option<ActorHandle>,
}

/// Where the `AGENTS.md` files of the chats come from.
#[derive(Clone, Debug)]
pub(crate) struct Steering {
    /// The engine's actor that keeps what the person answered about them.
    pub(crate) agreements: ActorHandle,
    /// The person's own file.
    pub(crate) own: Option<PathBuf>,
}

/// What a chat has of the `AGENTS.md` files.
struct Steered {
    /// The engine's actor that has them. `None` for a chat that uses none.
    by: Option<ActorHandle>,
    /// Where a window reads them.
    files: instructions::Feed,
    /// Where a window answers about them.
    answered: instructions::Intents,
}

/// How a chat's model is to answer as the chat is opened.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Answering {
    /// How much a model is asked to reason in a chat that says nothing about
    /// it.
    pub(crate) effort: Effort,
    /// Whether what answers is the model built into the app. That is for one
    /// run, so no chat keeps it.
    pub(crate) scripted: bool,
}

/// The root of one chat's actors. It starts each of them again if one ever
/// ends by accident.
#[acton_actor]
struct ChatActors;

/// One chat that is open, for whoever shows it. Cheap to clone.
///
/// What was read from it stays readable after the chat has closed. Nothing
/// sent to it is heard then.
#[derive(Clone, Debug)]
pub struct Chat {
    /// Which opening of a chat this is.
    id: OpenId,
    /// The engine it is open in.
    engine: EngineId,
    /// The chat as it is open now. Its session closes before its actors
    /// stop.
    standing: watch::Receiver<Standing>,
    /// A front end's ends: where it says what the person does, and where
    /// it reads the chat as it is drawn.
    bridge: Bridge,
    /// What stands between a front end and the session, across its restarts.
    front: SupervisedChild,
    /// The engine's actor that has the chat's `AGENTS.md` files.
    steered_by: Option<ActorHandle>,
    /// Where a window reads the `AGENTS.md` files.
    files: instructions::Feed,
    /// Where a window says what the person answers about them.
    files_answered: instructions::Intents,
    /// The way to say whether the person is there, and to read what they
    /// are to be told.
    calls: calling::Bridge,
    /// Where the pictures that the answers show are read.
    hung: pictures::Feed,
    /// What the chat was told of the project, or why it was not.
    memory: Result<Remembering, memory::Off>,
    /// Which of the saved chats this is. The store has it claimed for this
    /// engine until its session closes.
    saved: Option<OpenChat>,
    /// What the chat keeps, where the engine did not have its model as it was
    /// opened.
    stood_in_for: Option<Arc<ConversationSettings>>,
    /// The supervisor of the chat's actors.
    actors: SupervisedChild<Supervising>,
    /// What that one is under: the root of the engine's own actors.
    workspace: ActorHandle,
}

/// What there is of a chat that is not open yet, for letting go of it when
/// the rest cannot be started.
#[derive(Debug)]
struct Begun {
    /// The supervisor of the chat's actors.
    actors: SupervisedChild<Supervising>,
    /// What the chat was told of the project.
    memory: Option<Remembering>,
    /// Its session, which lets go of a saved chat as it closes.
    session: Option<Session>,
}

impl Begun {
    async fn let_go(self, workspace: &ActorHandle) {
        if let Some(session) = &self.session {
            session.close(CLOSE_DEADLINE).await;
        }
        stop_actors(workspace, &self.actors).await;
        if let Some(memory) = &self.memory {
            memory.close().await;
        }
    }
}

impl Ground {
    /// Opens a chat: the one that is `carried` over, or a new one. A saved
    /// one is taken from the store for it, and goes on without being saved
    /// where that cannot be. With `for_now` what answers only stands in for
    /// the model it is to have, so it keeps none.
    ///
    /// # Errors
    ///
    /// Fails if the session or one of the chat's actors cannot start. Then
    /// nothing of the chat is left running, and nobody has it.
    pub(crate) async fn open(&self, mut carried: Carried, for_now: bool) -> anyhow::Result<Chat> {
        let taken = engine::taken(&mut carried).await;
        let runtime = self.ai.runtime();
        let id = OpenId::new();
        match self.supervisor(&id, runtime).await {
            Ok(actors) => {
                self.open_or_let_go(id, actors, carried, taken, for_now)
                    .await
            }
            Err(error) => {
                if let Some(chat) = carried.saved.filter(|_| taken.is_some()) {
                    chat.leave().await;
                }
                Err(error)
            }
        }
    }

    /// Opens a chat under the supervisor of its `actors`, or lets go of all
    /// there is of it.
    async fn open_or_let_go(
        &self,
        id: OpenId,
        actors: SupervisedChild<Supervising>,
        carried: Carried,
        taken: Option<Taken>,
        for_now: bool,
    ) -> anyhow::Result<Chat> {
        let runtime = self.ai.runtime().clone();
        let taken_for_it = carried.saved.clone().filter(|_| taken.is_some());
        let mut begun = Begun {
            actors,
            memory: None,
            session: None,
        };
        let opened = self
            .open_under(id, &mut begun, &runtime, carried, taken, for_now)
            .await;
        if opened.is_err() {
            let had_a_session = begun.session.is_some();
            begun.let_go(&self.workspace).await;
            match taken_for_it {
                Some(chat) if had_a_session => chat.left().await,
                Some(chat) => chat.leave().await,
                None => {}
            }
        }
        opened
    }

    /// Opens a chat whose supervisor has `begun`, and notes there what else
    /// has to be let go of when this fails.
    async fn open_under(
        &self,
        id: OpenId,
        begun: &mut Begun,
        runtime: &ActorRuntime,
        carried: Carried,
        taken: Option<Taken>,
        for_now: bool,
    ) -> anyhow::Result<Chat> {
        let Answering { effort, scripted } = self.answering;
        let Carried {
            messages,
            added,
            said,
            rows,
            queue,
            context,
            guard,
            saved,
            conversation: kept_before,
            own,
            returned,
            not_taken,
        } = carried;
        let rows = if rows.is_empty() {
            finished(&said)
        } else {
            rows
        };
        let actors = begun
            .actors
            .current()
            .context("the supervisor of the chat's actors did not start")?;

        // Each chat has the model it keeps, whatever the engine started with.
        let AnsweredBy { info, stands_in } = own_model::answered_by(&own, &self.ai.providers())
            .context("the engine does not know the model that answers")?;
        let settings =
            own_model::opened_with(&own, &info, effort, for_now || stands_in || scripted);
        let stood_in_for = stands_in.then(|| Arc::new(own_model::kept(&own)));

        // What earlier chats, here and in the terminal, found worth
        // keeping about the project. It is read anew by each chat and never
        // saved with it.
        let memory = self.remember(saved.as_ref(), &info.name).await;
        begun.memory = memory.as_ref().ok().cloned();
        let remembering = memory.as_ref().ok();
        // The files that steer the model, which every question asks for.
        let steered = self.steer(runtime, &actors).await?;

        let (bridge, inlet, publish) = bridge::open();

        // Only a chat the store has open has a place for what is kept.
        let kept = saved.clone().filter(|_| taken.is_some());
        let keepers = self.keepers(kept.as_ref()).await;
        let goes_back = keepers.copies.is_some();

        let known = self.roster.known();
        let answers = Answers {
            provider: Arc::from(info.name.as_str()),
            model: Arc::from(info.model.as_str()),
            effort: settings.sampling().reasoning_effort,
            temperature: settings.sampling().temperature.and_then(Finite::new),
        };
        let opener = Opener {
            sessions: self.sessions.clone(),
            ai: self.ai.clone(),
            chat: kept.clone(),
            prompt: self.prompt.clone(),
            commands: self.commands(),
            tools: self.rule.is_some(),
            memory: remembering.cloned(),
            instructions: steered.by.clone(),
            copies: keepers.copies,
            records: keepers.records,
            typed: keepers.typed,
        };
        let before = Before {
            messages,
            added,
            rows: said,
            queue: queue.clone(),
            settings,
            guard,
            saved_as: kept_before,
        };
        let open = opener.open(0, taken.as_ref(), before).await?;
        begun.session = Some(open.session.clone());
        let is_saved = open.session.name().is_some();
        let (typed_before, unsent) = (open.typing.before(), open.typing.left_unsent().clone());
        let written = unsent.here.as_ref().map(|saved| saved.unsent.clone());
        // The chat as the front sees it, whichever session it has by then.
        let (sees, seen) = watch::channel(open.session.view());
        let (stands, standing) = watch::channel(Standing::from(open));
        let opener = Arc::new(opener);
        let opening = actors
            .supervise_with::<Reopener, _>(
                runtime,
                child("opening", &actors, runtime)?,
                move |opening| opening::configure(opening, &opener, &stands),
            )
            .await
            .context("what opens the chat again did not start")?;
        // Where the count stands as the chat is opened.
        let counted = match &self.books {
            Some(books) => books.count().await,
            None => None,
        }
        .unwrap_or_default();
        let start = front::Start {
            ai: self.ai.clone(),
            standing: standing.clone(),
            sees,
            written: watch::Sender::new(written),
            reopener: Some(opening),
            chat: kept,
            roster: self.roster.clone(),
            books: self.books.clone(),
            caps: Arc::clone(&counted.caps),
            spend: counted.spend,
            rule: self.rule.clone(),
            by_list: self.by_list,
            pictures: self.pictures.clone(),
            remembers: remembering.is_some(),
            goes_back,
        };
        // What answers, and a chat that came over, are on the bridge
        // before anybody can read it: the window is built from this, and
        // the front publishes the same when it has started.
        publish.send_replace(ChatView {
            settled: rows,
            live: None,
            running: None,
            alone: Arc::default(),
            queue,
            choosing: false,
            not_made: None,
            not_taken,
            returned,
            answers,
            // The session says it once it runs.
            settings: ChatSettings::default(),
            caps: counted.caps,
            spend: counted.spend,
            unpriced: self.roster.unpriced(&known),
            remedies: Arc::default(),
            sent_nothing: false,
            stand_in: None,
            changes: start.changes(),
            sent: context.clone().map(WasSent::last),
            room: None,
            context,
            records: None,
            goes_back,
            saved: is_saved,
            back: None,
            opening: 0,
            again: Again::No,
            came: None,
            told: false,
            leaving: None,
            guard,
            plan_in_answer: false,
            not_held: 0,
            always: Arc::default(),
            typed_before,
            typed_elsewhere: None,
            unsent,
            check: None,
            on_its_way: false,
            takes_over: None,
            others_at_work: Arc::default(),
        });
        let front = actors
            .supervise_with::<Front, _>(runtime, child("front", &actors, runtime)?, move |front| {
                front::configure(front, &publish, &start)
            })
            .await
            .context("the front did not start")?;

        // The caller looks at what is published anyway and says what
        // happened. When the person is told something is the library's to
        // decide.
        let open_as = standing.clone();
        let (calls, calling) = calling::open(
            self.attention.clone(),
            calling::Sources::of(
                move || open_as.borrow().open.session.conversation().clone(),
                bridge.feed.published().clone(),
                steered.files.published(),
            ),
            self.calls_back,
        );
        actors
            .supervise_with::<Caller, _>(
                runtime,
                child("caller", &actors, runtime)?,
                move |caller| calling::configure(caller, &calling),
            )
            .await
            .context("the caller did not start")?;
        // The pictures the answers show are read from the model's folder.
        // Nothing else of the chat waits for them.
        let hung = self.shown_pictures(runtime, &actors, seen).await?;

        // Tracked by the chat's supervisor, so it is part of the chat's end.
        drop(actors.tracker().spawn(carry_intents(inlet, front.clone())));
        Ok(Chat {
            id,
            engine: self.id.clone(),
            standing,
            bridge,
            front,
            steered_by: steered.by,
            files: steered.files,
            files_answered: steered.answered,
            calls,
            hung,
            memory,
            saved,
            stood_in_for,
            actors: begun.actors.clone(),
            workspace: (*self.workspace).clone(),
        })
    }

    /// Starts the supervisor of a chat's actors.
    ///
    /// The workspace never starts it again: its actors are started from
    /// here, so another one would have none. It ends only when the chat does.
    async fn supervisor(
        &self,
        id: &OpenId,
        runtime: &ActorRuntime,
    ) -> anyhow::Result<SupervisedChild<Supervising>> {
        let config = child(&id.to_string(), &self.workspace, runtime)?
            .with_restart_policy(RestartPolicy::Temporary)
            .with_supervision_strategy(SupervisionStrategy::OneForOne);
        self.workspace
            .supervise_with::<ChatActors, _>(runtime, config, |_| {})
            .await
            .context("the supervisor of the chat's actors did not start")
    }

    /// Tells a chat what is remembered about the project, as much as the
    /// model that answers has room for, or says why it goes without. A chat
    /// never fails to open for want of its memory.
    async fn remember(
        &self,
        saved: Option<&OpenChat>,
        answers: &str,
    ) -> Result<Remembering, memory::Off> {
        let facts = self.facts.as_ref().map_err(Clone::clone)?;
        let chat = ForChat {
            session: saved.map(|chat| chat.id().to_string()),
            sessions: match saved {
                Some(chat) => chat.store().await,
                None => None,
            },
            window: self.ai.context_window_for(answers),
        };
        facts
            .told_to(&mut self.ai.runtime().clone(), chat)
            .await
            .map_err(unopened)
    }

    /// Starts what finds the `AGENTS.md` files of a chat, and has the person
    /// asked about them.
    async fn steer(
        &self,
        runtime: &ActorRuntime,
        actors: &SupervisorHandle,
    ) -> anyhow::Result<Steered> {
        let (answered, inlet) = instructions::intents();
        let steering = match &self.steering {
            Ok(steering) => steering.clone(),
            Err(why) => {
                return Ok(Steered {
                    by: None,
                    files: instructions::Feed::none(*why),
                    answered,
                });
            }
        };
        let (published, files) = watch::channel(InstructionsView::default());
        let mut chat = InstructionFilesConfig::new(steering.agreements).publishing_to(published);
        if let Some(folder) = &self.folder {
            chat = chat.for_folder(folder);
        }
        if let Some(own) = steering.own {
            chat = chat.with_own_file(own);
        }
        let by = actors
            .supervise_with::<InstructionFiles, _>(
                runtime,
                child("instructions", actors, runtime)?,
                move |files| InstructionFiles::configure(files, &chat),
            )
            .await
            .context("the instructions did not start")?;
        // Tracked by the chat's supervisor, so it is part of the chat's end.
        drop(
            actors
                .tracker()
                .spawn(instructions::carry(inlet, by.clone())),
        );
        Ok(Steered {
            by: by.current(),
            files: instructions::Feed::of(files),
            answered,
        })
    }

    /// Starts what has the pictures of a chat's answers ready. They are files
    /// in the tools' folder. Without one none can be shown, and the feed says
    /// so of each.
    async fn shown_pictures(
        &self,
        runtime: &ActorRuntime,
        actors: &SupervisorHandle,
        chat: watch::Receiver<View>,
    ) -> anyhow::Result<pictures::Feed> {
        let of_the_chat = PicturesConfig::of(chat);
        let pictures = match (&self.folder, &self.pictures) {
            (Some(folder), Some(files)) => of_the_chat.in_folder(folder, files.actor()),
            _ => of_the_chat,
        };
        let feed = pictures.feed();
        actors
            .supervise_with::<ChatPictures, _>(
                runtime,
                child("pictures", actors, runtime)?,
                move |actor| ChatPictures::configure(actor, &pictures),
            )
            .await
            .context("the pictures of the chat did not start")?;
        Ok(feed)
    }

    /// What keeps the records, the copies and the typed words of `chat`. The
    /// first chat that has a place for them starts it, for all of them. A
    /// chat that is saved nowhere leaves nothing behind.
    async fn keepers(&self, chat: Option<&OpenChat>) -> Keepers {
        let Some(chat) = chat else {
            return Keepers::default();
        };
        let started = self.keepers.get_or_init(|| async {
            let Keeps {
                records_mb,
                copies_mb,
                suggests,
                runs_with,
            } = self.keeps.clone();
            let workspace = self.records_say();
            Keepers {
                records: records::Keeper::start(
                    &self.ai, chat, records_mb, workspace, suggests, runs_with,
                )
                .await,
                // Only the tools change files, so chats without them have no
                // use for copies.
                copies: match self.rule {
                    Some(_) => copies::start(&self.ai, chat, copies_mb).await,
                    None => None,
                },
                typed: typed::start(&self.ai, chat).await,
            }
        });
        started.await.clone()
    }

    /// The folder the records name as the one a chat worked in: the tools',
    /// or the one the app runs in.
    fn records_say(&self) -> PathBuf {
        self.folder
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default()
    }

    /// How a command runs that the person sends with a `!` in front: in the
    /// folder the tools work in. Where the model has no tools the person's
    /// own commands still run, in the folder the app was started in.
    fn commands(&self) -> ShellOptions {
        match &self.folder {
            Some(folder) => ShellOptions::new().dir(folder),
            None => ShellOptions::new(),
        }
    }
}

/// Opens what is remembered about the project the tools of `ai` work in, or
/// says why its chats go without.
pub(crate) async fn facts(
    ai: &ActonAI,
    wanted: memory::Wanted,
    folder: Option<&Path>,
) -> Result<ProjectFacts, memory::Off> {
    let facts = match wanted {
        memory::Wanted::On(facts) => facts,
        memory::Wanted::Barred(_) => return Err(memory::Off::Setup),
        memory::Wanted::Off(why) => return Err(why),
    };
    let folder = folder.ok_or(memory::Off::NoFolder)?;
    let window = ai.context_window_for(ai.default_provider_name());
    let tokens = window.map(|window| window.config().max_tokens);
    if let Some(tokens) = tokens.filter(|tokens| !window_holds_memory(Some(*tokens))) {
        return Err(memory::Off::SmallWindow(tokens));
    }
    let (secrets, time) = (ai.secret_source(), ai.time_source().clone());
    memory::open(&mut ai.runtime().clone(), &facts, secrets, time, folder)
        .await
        .map_err(unopened)
}

fn unopened(why: String) -> memory::Off {
    tracing::warn!(%why, "the chat goes on without project memory");
    memory::Off::Unopened(Arc::from(why))
}

/// How a child of `above` that is called `name` is started.
pub(crate) fn child(
    name: &str,
    above: &SupervisorHandle,
    runtime: &ActorRuntime,
) -> anyhow::Result<ActorConfig> {
    ActorConfig::for_supervised_child(name, (**above).clone(), Some(runtime.broker()))
        .with_context(|| format!("the actor `{name}` could not be named"))
}

/// Whether something ends before its time when the chat is closed now. What
/// only waits does not.
#[must_use]
pub const fn cuts_something_short(leaving: &Leaving) -> bool {
    leaving.turn.is_some() || leaving.command.is_some() || leaving.questions > 0
}

impl Chat {
    /// Which opening of a chat this is.
    #[must_use]
    pub const fn id(&self) -> &OpenId {
        &self.id
    }

    /// The engine the chat is open in.
    #[must_use]
    pub const fn engine(&self) -> &EngineId {
        &self.engine
    }

    /// The saved chat this is, if it is saved.
    #[must_use]
    pub fn saved_as(&self) -> Option<&ChatId> {
        let saved = self.saved.as_ref();
        saved.filter(|_| self.is_saved()).map(OpenChat::id)
    }

    /// What the chat keeps, where the engine did not have its model as it was
    /// opened. Another one only stands in then, and whoever shows the chat
    /// sends nothing of it there before the person says so.
    #[must_use]
    pub fn stood_in_for(&self) -> Option<&ConversationSettings> {
        self.stood_in_for.as_deref()
    }

    /// Where the answers to its project's kept questions are saved.
    pub(crate) fn evals(&self) -> Option<PathBuf> {
        self.saved.as_ref().and_then(OpenChat::evals)
    }

    /// Whether this is the saved chat `id`, or was to be.
    fn is_of(&self, id: &ChatId) -> bool {
        self.saved.as_ref().is_some_and(|chat| chat.id() == id)
    }

    /// A front end's ends of the bridge.
    #[must_use]
    pub fn bridge(&self) -> Bridge {
        self.bridge.clone()
    }

    /// The `AGENTS.md` files there are and where each stands, for a front
    /// end to read.
    #[must_use]
    pub fn instructions(&self) -> instructions::Feed {
        self.files.clone()
    }

    /// Where a front end says what the person answers about a file.
    #[must_use]
    pub fn instruction_intents(&self) -> instructions::Intents {
        self.files_answered.clone()
    }

    /// The engine's actor that has those files. `None` for a chat that uses
    /// none.
    pub(crate) const fn steered_by(&self) -> Option<&ActorHandle> {
        self.steered_by.as_ref()
    }

    /// What the model was told of the project's memory as the chat was
    /// opened, or why the chat has none.
    #[must_use]
    pub fn memory(&self) -> MemoryView {
        match &self.memory {
            Ok(memory) => MemoryView::On(memory.given()),
            Err(why) => MemoryView::Off(why.clone()),
        }
    }

    /// The pictures that the chat's answers show.
    #[must_use]
    pub fn pictures(&self) -> pictures::Feed {
        self.hung.clone()
    }

    /// How the chat stands and what the person is to be told of it. Whether
    /// they are there is said for all the chats at once, with
    /// [`Chats::person`].
    #[must_use]
    pub fn calls(&self) -> calling::Bridge {
        self.calls.clone()
    }

    /// The chat as it is open now, and each time it is opened again.
    #[must_use]
    pub fn standing(&self) -> watch::Receiver<Standing> {
        self.standing.clone()
    }

    /// What stands between a front end and the session, as its supervisor
    /// sees it. It follows the front across a restart.
    #[must_use]
    pub fn front(&self) -> SupervisedChild {
        self.front.clone()
    }

    /// What answers in it now.
    pub(crate) fn answers(&self) -> Answers {
        self.bridge.feed.published().borrow().answers.clone()
    }

    /// Whether the chat is saved.
    fn is_saved(&self) -> bool {
        self.standing.borrow().open.session.name().is_some()
    }

    /// The engine's session of the chat, which any front end can use beside
    /// another. It is another one after the chat went back.
    #[must_use]
    pub fn session(&self) -> Session {
        self.standing.borrow().open.session.clone()
    }

    /// What the chat itself is set to, as far as it is kept with it.
    #[must_use]
    pub fn own(&self) -> ConversationSettings {
        own_model::kept(&self.session().view().settings.own)
    }

    /// What closing the chat now would cut short. `None` when that is
    /// nothing. What only waits is kept with the chat.
    #[must_use]
    pub fn at_work(&self) -> Option<Leaving> {
        let view = self.bridge.feed.published().borrow();
        view.leaving.clone().filter(cuts_something_short)
    }

    /// The chat as it stands, for an engine that takes it over. See
    /// [`Engine::carried`](crate::engine::Engine::carried).
    #[must_use]
    pub fn carried(&self) -> Carried {
        let (rows, queue, context) = {
            let view = self.bridge.feed.published().borrow();
            (
                Arc::clone(&view.settled),
                view.queue.carried(),
                view.context.clone(),
            )
        };
        let open = self.standing.borrow().open.clone();
        let view = open.session.view();
        let conversation = open.conversation.as_ref();
        Carried {
            messages: conversation.map(Conversation::history).unwrap_or_default(),
            added: conversation
                .map(Conversation::added_while_it_worked)
                .unwrap_or_default(),
            said: view.rows,
            rows,
            queue,
            context,
            guard: view.guard,
            saved: self.saved.clone(),
            conversation: open.saved_as,
            own: own_model::kept(&view.settings.own),
            // Whoever showed the chat has had these.
            returned: Arc::default(),
            not_taken: None,
        }
    }

    /// Waits until the chat's session knows of everything the person did in
    /// it so far, and gives the session. What runs beside it for the person,
    /// as turns they have run again, is over then too.
    ///
    /// Nobody may do anything in the chat meanwhile, or this waits for that
    /// as well.
    async fn all_there(&self) -> Session {
        self.has_heard().await;
        let mut feed = self.bridge.feed.published().clone();
        // An error means that the chat has closed.
        let _ = feed.wait_for(|view| !view.has_more_to_do()).await;
        // One that goes back has another session once it has.
        let mut standing = self.standing();
        let _ = standing
            .wait_for(|standing| standing.again != Again::Opening)
            .await;
        self.session()
    }

    /// Waits until what was sent to the chat before this is in what it
    /// publishes.
    async fn has_heard(&self) {
        if self.bridge.intents.carried().await {
            self.has_published().await;
        }
    }

    /// The turn that is being run again, or is about to be.
    fn runs_again(&self) -> Option<TurnId> {
        let view = self.bridge.feed.published().borrow();
        let running = &view.check.as_ref()?.running;
        if let Planning::Starting(plan) = &running.planning {
            return Some(plan.turn.clone());
        }
        running.out().map(|batch| batch.plan.turn.clone())
    }

    /// How the runs of `turn` stand. `None` when there are none.
    fn runs_of(&self, turn: &TurnId) -> Option<Runs> {
        let view = self.bridge.feed.published().borrow();
        let batch = view.check.as_ref()?.running.of(turn)?;
        Some(Runs::of(batch))
    }

    /// Waits until the front has published what was sent to it before this.
    /// One that has ended for good never does, and is not waited for.
    async fn has_published(&self) {
        let mut front = self.front.clone();
        while let Ok(running) = front.wait_running().await {
            let next = front.status().generation().next();
            let Err(error) = running.ask_with_timeout(Publish, PUBLISHES_WITHIN).await else {
                return;
            };
            tracing::debug!(%error, "the front of a chat is asked once more");
            // One that is only slow is asked again. For one that has ended
            // the next is waited for.
            let another = front.wait_generation(next);
            let _ = tokio::time::timeout(PUBLISHES_WITHIN, another).await;
        }
    }

    /// Closes the chat: its session, then its actors. The engine goes on.
    pub(crate) async fn close(&self) {
        // A chat that is being opened again has nobody to let go of it
        // until it is open.
        let mut standing = self.standing();
        let opened = standing.wait_for(|standing| standing.again != Again::Opening);
        if !matches!(
            tokio::time::timeout(CLOSE_DEADLINE, opened).await,
            Ok(Ok(_))
        ) {
            tracing::warn!("a chat closes while it is being opened again");
        }
        // The session closes while the engine still answers. It hangs up the
        // turn, saves what is not saved, has the last record written and lets
        // go of the chat. Stopped side by side with the engine, the turn
        // could end with whatever error a provider that is going away gave
        // it, and be saved as a failure.
        let Open {
            nth: closed,
            session,
            ..
        } = self.standing.borrow().open.clone();
        let left = session.close(CLOSE_DEADLINE).await;
        if let Some(why) = &left.unsaved.why {
            tracing::warn!(%why, "the end of a chat is not saved");
        }
        // One in which nothing was said is not kept.
        if let Some(chat) = self.saved.as_ref().filter(|_| self.is_saved()) {
            chat.left().await;
        }
        // Each carrier waits on a queue of the window's. Closing the queue
        // ends it, so the supervisor that tracks it can stop.
        self.bridge.intents.close();
        self.files_answered.close();
        stop_actors(&self.workspace, &self.actors).await;
        // The chat may have been opened again since it was closed above.
        if self.standing.borrow().open.nth != closed {
            self.session().close(CLOSE_DEADLINE).await;
        }
        // No turn runs any more, so nothing asks it anything.
        if let Ok(memory) = &self.memory {
            memory.close().await;
        }
    }
}

/// Stops the actors of one chat, which are under `workspace`.
async fn stop_actors(workspace: &ActorHandle, actors: &SupervisedChild<Supervising>) {
    let ended = actors.status().state().is_terminal();
    match workspace.unsupervise(actors.ern()).await {
        Ok(_) => {}
        Err(error) if ended => tracing::debug!(%error, "a chat's actors had ended already"),
        Err(error) => tracing::warn!(%error, "a chat's actors did not stop cleanly"),
    }
}

/// Carries what the person did from the window to the front, in order.
///
/// It follows the front across a restart, because a handle names only one
/// incarnation of an actor.
pub(crate) async fn carry_intents(mut inlet: Inlet, front: SupervisedChild) {
    loop {
        let intent = match inlet.recv().await {
            Some(Inbound::Intent(intent)) => intent,
            Some(Inbound::Reached(told)) => {
                // Whoever asked may have gone.
                let _ = told.send(());
                continue;
            }
            Some(Inbound::Closed) | None => return,
        };
        match front.current() {
            Some(front) => front.send(intent).await,
            None => tracing::warn!(?intent, "no front is running to take this"),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use acton_ai::attention::Attention;
    use acton_ai::config::ActonAIConfig;
    use acton_ai::session::sessions::Sessions;

    use super::*;
    use crate::library::{self, Place};
    use crate::models;
    use crate::scripted::{self, Pace, ScriptedModel};

    #[acton_actor]
    struct Root;

    #[acton_actor]
    struct InTheWay;

    /// What the chats of an engine on the built-in model stand on. Its
    /// model has no tools, and nothing is remembered.
    pub(crate) async fn ground() -> anyhow::Result<Ground> {
        let ai = ActonAI::builder()
            .provider_client(
                scripted::PROVIDER,
                acton_ai::prelude::ProviderConfig::custom(scripted::MODEL),
                Arc::new(ScriptedModel::new(Pace::INSTANT)),
            )
            .launch()
            .await?;
        let mut runtime = ai.runtime().clone();
        let workspace = runtime
            .new_supervisor::<Root>(SupervisionStrategy::OneForOne)
            .start()
            .await;
        Ok(Ground {
            id: EngineId::new(),
            sessions: Sessions::start(&ai).await,
            workspace,
            prompt: String::new(),
            folder: None,
            rule: None,
            by_list: false,
            facts: Err(memory::Off::ThisRun),
            steering: Err(instructions::Off::ThisRun),
            pictures: None,
            roster: Roster::of(&ai, vec![models::scripted()]),
            books: Books::open(&ai).await,
            attention: Attention::start(&mut runtime).await.handle().clone(),
            calls_back: false,
            answering: Answering {
                effort: Effort::default(),
                scripted: true,
            },
            keeps: Keeps {
                records_mb: None,
                copies_mb: None,
                suggests: false,
                runs_with: LaunchedWith {
                    config: ActonAIConfig::default(),
                    file: None,
                    adds: Arc::new(|builder| builder),
                },
            },
            keepers: OnceCell::new(),
            ai,
        })
    }

    /// The last actor of a chat cannot start, and by then its session is
    /// open and has the chat.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_that_fails_halfway_is_let_go_of() -> anyhow::Result<()> {
        let place = tempfile::tempdir()?;
        let place = Place::File(place.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        let ground = ground().await?;
        let runtime = ground.ai.runtime();
        let saved = library.shelf.new_chat(None);
        let mut carried = Carried {
            saved: Some(saved.clone()),
            ..Carried::default()
        };
        let again = carried.clone();

        let taken = engine::taken(&mut carried).await;
        assert!(taken.is_some());
        let id = OpenId::new();
        let actors = ground.supervisor(&id, runtime).await?;
        let running = actors.current().context("it runs")?;
        let name = child("pictures", &running, runtime)?;
        running
            .supervise_with::<InTheWay, _>(runtime, name, |_| {})
            .await?;
        let mut ended = actors.clone();
        let failed = ground
            .open_or_let_go(id, actors, carried, taken, false)
            .await;

        let why = failed.err().context("it was to fail")?;
        assert_eq!(why.to_string(), "the pictures of the chat did not start");
        ended
            .wait_for(|status| status.state().is_terminal())
            .await?;
        assert!(ground.workspace.children().is_empty());

        // So it opens as if nobody had ever tried.
        let chat = ground.open(again, false).await?;
        assert_eq!(chat.saved_as(), Some(saved.id()));
        chat.close().await;
        ground.ai.shutdown().await?;
        closing.close().await;
        Ok(())
    }
}
