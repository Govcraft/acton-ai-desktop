//! The chats that are open in an engine.
//!
//! An engine has one [`Ground`]: what every chat in it stands on, such as the
//! models, the tools' folder, the facts of the project and the actors that
//! write records. On that a [`Chat`] is opened. It has actors of its own, for
//! its session, its window's end of the bridge, the files that steer it, its
//! pictures and calling the person back, and a supervisor of its own over
//! them. So an actor that fails in one chat is started again there, and
//! nothing outside that chat hears of it.
//!
//! This is wiring only, as [`crate::engine`] is. What a chat does is decided
//! by its actors.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::instructions::{InstructionFiles, InstructionFilesConfig, InstructionsView};
use acton_ai::memory::facts::window_holds_memory;
use acton_ai::pictures::{self, ChatPictures, PicturesConfig};
use acton_ai::prelude::ActonAI;
use acton_ai::session::sessions::Session;
use acton_ai::session::view::View;
use acton_ai::shell::ShellOptions;
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::sync::watch;
use tokio::sync::OnceCell;

use crate::account::Effort;
use crate::bridge::{self, Bridge, Inbound, Inlet, Intents};
use crate::calling::{self, Caller};
use crate::caps::Books;
use crate::chat::drawing::finished;
use crate::chat::front::{self, Front};
use crate::chat::state::Answers;
use crate::chat::{ChatView, WasSent};
use crate::checks::runs::LaunchedWith;
use crate::copies;
use crate::engine::Carried;
use crate::instructions;
use crate::library::{OpenChat, Taken};
use crate::memory::{self, ForChat, ProjectFacts, Remembering};
use crate::mention;
use crate::number::Finite;
use crate::opening::{self, Again, Before, Open, Opener, Reopener, Standing};
use crate::own_model;
use crate::records;
use crate::roster::Roster;
use crate::trust::Changes;
use crate::typed;

/// How long a chat gets to save what is not saved and to let go of what it
/// holds. The rest of an engine's stop still has its time.
const CLOSE_DEADLINE: Duration = Duration::from_secs(2);

/// What every chat of an engine stands on.
///
/// There is one of each thing in here however many chats are open, and each
/// chat that is opened is given it.
#[derive(Debug)]
pub(crate) struct Ground {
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
    /// What happens to a call that can change something. `None` where the
    /// model has no tools.
    pub(crate) changes: Option<Changes>,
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
    /// How much the model is asked to reason.
    pub(crate) effort: Effort,
    /// Whether what answers only stands in for the chat's own model, so that
    /// the chat does not keep it.
    pub(crate) for_now: bool,
}

/// The root of one chat's actors. It starts each of them again if one ever
/// ends by accident.
#[acton_actor]
struct ChatActors;

/// One chat that is open.
#[derive(Debug)]
pub(crate) struct Chat {
    /// The chat as it is open now. Its session closes before its actors
    /// stop.
    pub(crate) standing: watch::Receiver<Standing>,
    /// Where the front publishes the chat as the window draws it.
    pub(crate) published: watch::Sender<ChatView>,
    /// For telling the intent carrier that the chat closes.
    intents: Intents,
    /// What stands between the window and the session, across its restarts.
    pub(crate) front: SupervisedChild,
    /// The engine's actor that has the chat's `AGENTS.md` files.
    pub(crate) steered_by: Option<ActorHandle>,
    /// Where a window reads the `AGENTS.md` files.
    pub(crate) files: instructions::Feed,
    /// Where a window says what the person answers about them.
    pub(crate) files_answered: instructions::Intents,
    /// The way to say whether the person is there, and to read what they
    /// are to be told.
    pub(crate) calls: calling::Bridge,
    /// Where the pictures that the answers show are read.
    pub(crate) hung: pictures::Feed,
    /// What the chat was told of the project, or why it was not.
    pub(crate) memory: Result<Remembering, memory::Off>,
    /// Which of the saved chats this is. The store has it claimed for this
    /// engine until its session closes.
    pub(crate) saved: Option<OpenChat>,
    /// The supervisor of the chat's actors.
    actors: SupervisedChild<Supervising>,
}

impl Ground {
    /// Opens a chat: the one that is `carried` over, or a new one. The store
    /// has it for this engine where it was `taken`.
    ///
    /// # Errors
    ///
    /// Fails if the session or one of the chat's actors cannot start.
    pub(crate) async fn open(
        &self,
        carried: Carried,
        taken: Option<Taken>,
        answering: Answering,
    ) -> anyhow::Result<(Chat, Bridge)> {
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
        } = carried;
        let rows = if rows.is_empty() {
            finished(&said)
        } else {
            rows
        };
        let runtime = self.ai.runtime().clone();
        let root = self.supervisor(&runtime).await?;
        let actors = root
            .current()
            .context("the supervisor of the chat's actors did not start")?;

        // What earlier chats, here and in the terminal, found worth
        // keeping about the project. It is read anew by each chat and never
        // saved with it.
        let memory = self.remember(saved.as_ref()).await;
        let remembering = memory.as_ref().ok();
        // The files that steer the model, which every question asks for.
        let steered = self.steer(&runtime, &actors).await?;

        let (bridge, inlet, publish) = bridge::open();
        let published = publish.clone();

        // Only a chat the store has open has a place for what is kept.
        let kept = saved.clone().filter(|_| taken.is_some());
        let keepers = self.keepers(kept.as_ref()).await;
        let goes_back = keepers.copies.is_some();

        let provider = self.ai.default_provider_name();
        let info = self
            .ai
            .provider_info(provider)
            .context("the engine does not know the model that answers")?;
        let settings = own_model::opened_with(&own, &info, answering.effort, answering.for_now);
        let known = self.roster.known();
        let answers = Answers {
            provider: Arc::from(provider),
            model: Arc::from(known.models.get(provider).map_or("", String::as_str)),
            effort: settings.sampling().reasoning_effort,
            temperature: settings.sampling().temperature.and_then(Finite::new),
        };
        let opener = Opener {
            sessions: self.sessions.clone(),
            ai: self.ai.clone(),
            chat: kept.clone(),
            prompt: self.prompt.clone(),
            commands: self.commands(),
            tools: self.changes.is_some(),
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
        let is_saved = open.session.name().is_some();
        let (typed_before, unsent) = (open.typing.before(), open.typing.left_unsent().clone());
        // The chat as the front sees it, whichever session it has by then.
        let (sees, seen) = watch::channel(open.session.view());
        let (stands, standing) = watch::channel(Standing::from(open));
        let opener = Arc::new(opener);
        let opening = actors
            .supervise_with::<Reopener, _>(
                &runtime,
                child("opening", &actors, &runtime)?,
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
            reopener: Some(opening),
            chat: kept,
            roster: self.roster.clone(),
            books: self.books.clone(),
            caps: Arc::clone(&counted.caps),
            spend: counted.spend,
            keeper: Some(self.ai.config_keeper().clone()),
            changes: self.changes,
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
            not_taken: None,
            returned: Arc::default(),
            answers,
            caps: counted.caps,
            spend: counted.spend,
            unpriced: self.roster.unpriced(&known),
            remedies: Arc::default(),
            sent_nothing: false,
            stand_in: None,
            changes: start.changes,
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
        });
        let front = actors
            .supervise_with::<Front, _>(
                &runtime,
                child("front", &actors, &runtime)?,
                move |front| front::configure(front, &publish, &start),
            )
            .await
            .context("the front did not start")?;

        // The caller looks at what is published anyway and says what
        // happened. When the person is told something is the library's to
        // decide.
        let (calls, calling) = calling::open(
            self.attention.clone(),
            published.subscribe(),
            steered.files.published(),
            self.calls_back,
        );
        actors
            .supervise_with::<Caller, _>(
                &runtime,
                child("caller", &actors, &runtime)?,
                move |caller| calling::configure(caller, &calling),
            )
            .await
            .context("the caller did not start")?;
        // The pictures the answers show are read from the model's folder.
        // Nothing else of the chat waits for them.
        let hung = self.shown_pictures(&runtime, &actors, seen).await?;

        // Tracked by the chat's supervisor, so it is part of the chat's end.
        drop(actors.tracker().spawn(carry_intents(inlet, front.clone())));
        let chat = Chat {
            standing,
            published,
            intents: bridge.intents.clone(),
            front,
            steered_by: steered.by,
            files: steered.files,
            files_answered: steered.answered,
            calls,
            hung,
            memory,
            saved,
            actors: root,
        };
        Ok((chat, bridge))
    }

    /// Starts the supervisor of a chat's actors.
    ///
    /// The workspace never starts it again: its actors are started from
    /// here, so another one would have none. It ends only when the chat does.
    async fn supervisor(
        &self,
        runtime: &ActorRuntime,
    ) -> anyhow::Result<SupervisedChild<Supervising>> {
        let config = child("chat", &self.workspace, runtime)?
            .with_restart_policy(RestartPolicy::Temporary)
            .with_supervision_strategy(SupervisionStrategy::OneForOne);
        self.workspace
            .supervise_with::<ChatActors, _>(runtime, config, |_| {})
            .await
            .context("the supervisor of the chat's actors did not start")
    }

    /// Tells a chat what is remembered about the project, or says why it goes
    /// without. A chat never fails to open for want of its memory.
    async fn remember(&self, saved: Option<&OpenChat>) -> Result<Remembering, memory::Off> {
        let facts = self.facts.as_ref().map_err(Clone::clone)?;
        let chat = ForChat {
            session: saved.map(|chat| chat.id().to_string()),
            sessions: match saved {
                Some(chat) => chat.store().await,
                None => None,
            },
            window: self.ai.context_window_for(self.ai.default_provider_name()),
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
                copies: match self.changes {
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

impl Chat {
    /// Whether the chat is saved.
    pub(crate) fn is_saved(&self) -> bool {
        self.standing.borrow().open.session.name().is_some()
    }

    /// The engine's session of the chat.
    pub(crate) fn session(&self) -> Session {
        self.standing.borrow().open.session.clone()
    }

    /// The chat as it stands, for an engine that takes it over.
    pub(crate) fn carried(&self) -> Carried {
        let (rows, queue, context) = {
            let view = self.published.borrow();
            (
                Arc::clone(&view.settled),
                view.queue.carried(),
                view.context.clone(),
            )
        };
        let open = self.standing.borrow().open.clone();
        let view = open.session.view();
        Carried {
            messages: open.conversation.history(),
            added: open.conversation.added_while_it_worked(),
            said: view.rows,
            rows,
            queue,
            context,
            guard: view.guard,
            saved: self.saved.clone(),
            conversation: open.saved_as,
            own: own_model::kept(&view.settings.own),
        }
    }

    /// Closes the chat: its session, then its actors, which are under
    /// `workspace`. The engine goes on.
    pub(crate) async fn close(mut self, workspace: &ActorHandle) {
        // A chat that is being opened again has nobody to let go of it
        // until it is open.
        let opened = self
            .standing
            .wait_for(|standing| standing.again != Again::Opening);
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
        self.intents.close();
        self.files_answered.close();
        if let Err(error) = workspace.unsupervise(self.actors.ern()).await {
            tracing::warn!(%error, "a chat's actors did not stop cleanly");
        }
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

/// Carries what the person did from the window to the front, in order.
///
/// It follows the front across a restart, because a handle names only one
/// incarnation of an actor.
async fn carry_intents(mut inlet: Inlet, front: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match front.current() {
            Some(front) => front.send(intent).await,
            None => tracing::warn!(?intent, "no front is running to take this"),
        }
    }
}
