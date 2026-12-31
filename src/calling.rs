//! Calling the person back to a chat they have looked away from.
//!
//! The engine's library decides when somebody is told something
//! ([`acton_ai::attention`]). It has to hear what happens in the chat, and
//! what it has to say has to reach a front end. The [`Caller`] stands
//! between the two. It looks at what is published anyway, the
//! conversation, the project's files that wait for an answer and whether
//! the person is at the window, and says what changed from one look to the
//! next. So the session and the files know nothing about any of this.
//!
//! A front end has two ends: [`Here`], to say whether the person is there,
//! and a [`Feed`] of [`Calls`], to read how the chat stands and what the
//! person is to be told. Nothing here says how that looks or which words it
//! has, and nothing in it was written by a person, a model or a tool: a
//! notification can show on a locked screen.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use acton_ai::agreements::FileShown;
use acton_ai::attention::{
    About, Forget, Happened, Happening, Notice, Presence, Standing, StandingChanged, WorkEnd,
};
use acton_ai::instructions::InstructionsView;
use acton_ai::session::row;
use acton_ai::shell::Ending as Ended;
use acton_ai::types::{ConversationId, ProposalId};
use acton_reactive::prelude::*;
use runtime::sync::{CancellationToken, watch};

use crate::chat::drawing::finished;
use crate::chat::tools::ApprovalId;
use crate::chat::{ChatView, Ending, EntryId, Role, Row};

/// A question that waits for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// Whether a call may run.
    Call(ApprovalId),
    /// Whether a setting may be changed as the model proposes.
    Proposal(ProposalId),
    /// Whether a project's file may be used.
    File(FileShown),
}

/// How things stand, as far as calling somebody back goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scene {
    /// Whether the person is at the window.
    pub presence: Presence,
    /// The answer that is arriving, or the person's own command that runs.
    pub work: Option<EntryId>,
    /// What waits for the person's answer.
    pub open: Vec<Question>,
}

impl Scene {
    /// How things stand in what a front end is shown.
    #[must_use]
    pub fn of(presence: Presence, chat: &ChatView, files: &InstructionsView) -> Self {
        let live = chat.live.as_ref();
        let calls = live
            .into_iter()
            .flat_map(|live| live.tools.iter().chain(&*live.for_agents))
            .chain(&*chat.alone)
            .filter_map(|tool| tool.asking().cloned())
            .map(Question::Call);
        let proposal = live
            .and_then(|live| live.proposal.as_ref())
            .map(|proposal| Question::Proposal(proposal.id.clone()));
        let file = files.next().map(|file| Question::File(file.shown.clone()));
        Self {
            presence,
            work: live
                .map(|live| &live.id)
                .or_else(|| chat.running.as_ref().map(|running| &running.id))
                .cloned(),
            open: calls.chain(proposal).chain(file).collect(),
        }
    }
}

/// How the work that filled the row `id` ended, going by the finished
/// `rows`. A row that is not there was lost when the session had to
/// be started again.
#[must_use]
pub fn how_it_ended(rows: &[Row], id: &EntryId) -> WorkEnd {
    let Some(row) = rows.iter().rfind(|row| row.id == *id) else {
        return WorkEnd::Failed;
    };
    if let Some(ran) = &row.ran {
        return match ran.ending {
            Some(Ended::Exited(Some(0))) => WorkEnd::Finished,
            Some(Ended::Stopped) => WorkEnd::Stopped,
            _ => WorkEnd::Failed,
        };
    }
    match row.ending {
        Ending::Complete => WorkEnd::Finished,
        Ending::Stopped | Ending::Left => WorkEnd::Stopped,
        Ending::Failed(_) | Ending::CutOff | Ending::Unanswered => WorkEnd::Failed,
    }
}

/// How the last work ended that did so after the row `since`, going by all
/// the `rows` the engine has. `None` when none did, or that row is gone: the
/// chat went back then.
#[must_use]
pub fn ended_since(rows: &[row::Row], since: Option<&EntryId>) -> Option<WorkEnd> {
    let from = match since {
        Some(id) => rows.iter().position(|row| row.id == *id)? + 1,
        None => 0,
    };
    let news = finished(&rows[from..].into());
    let last = news.iter().rfind(|row| row.role != Role::User)?;
    Some(how_it_ended(&news, &last.id))
}

/// The questions that wait, each with the number the library knows it by.
#[derive(Clone, Debug, Default)]
struct Numbered {
    open: Vec<(Question, u64)>,
    last: u64,
}

impl Numbered {
    /// Takes on the questions that wait now. Returns the numbers of those
    /// that are gone and of those that are new.
    fn turn_to(&mut self, now: &[Question]) -> (Vec<u64>, Vec<u64>) {
        let (stay, gone): (Vec<_>, Vec<_>) = self
            .open
            .drain(..)
            .partition(|(question, _)| now.contains(question));
        self.open = stay;
        let known: BTreeSet<u64> = self.open.iter().map(|(_, number)| *number).collect();
        for question in now {
            if self.open.iter().all(|(open, _)| open != question) {
                self.last += 1;
                self.open.push((question.clone(), self.last));
            }
        }
        let new = self.open.iter().map(|(_, number)| *number);
        (
            gone.into_iter().map(|(_, number)| number).collect(),
            new.filter(|number| !known.contains(number)).collect(),
        )
    }
}

/// What the last look at the chat showed.
#[derive(Clone, Debug, Default)]
struct Seen {
    presence: Presence,
    work: Option<EntryId>,
    questions: Numbered,
}

impl Seen {
    /// What happened between the last look and `scene`, in the order the
    /// library is to hear it: where the person is comes first, and work
    /// that ended before the work that followed it.
    fn turn_to(&mut self, scene: Scene, rows: &[Row]) -> Vec<Happened> {
        let presence = (scene.presence != self.presence).then_some(scene.presence);
        let (ended, began) = if scene.work == self.work {
            (None, false)
        } else {
            let ended = self.work.as_ref().map(|work| how_it_ended(rows, work));
            (ended, scene.work.is_some())
        };
        let (gone, new) = self.questions.turn_to(&scene.open);
        self.presence = scene.presence;
        self.work = scene.work;
        presence
            .map(Happened::Presence)
            .into_iter()
            .chain(gone.into_iter().map(Happened::Answered))
            .chain(ended.map(Happened::WorkEnded))
            .chain(began.then_some(Happened::WorkBegan))
            .chain(new.into_iter().map(Happened::Asked))
            .collect()
    }
}

/// Something to tell the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    /// Which one it is. Each has a higher number than the one before.
    pub number: u64,
    /// What to tell.
    pub about: About,
}

/// What a front end is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Calls {
    /// How the chat stands, for a mark beside its name.
    pub standing: Standing,
    /// What the person was last to be told. `None` before there was
    /// anything, and always where the setup wants nobody called.
    pub last: Option<Call>,
}

impl Calls {
    /// With one more thing to tell.
    #[must_use]
    fn with(self, about: About) -> Self {
        let number = self.last.map_or(0, |call| call.number) + 1;
        Self {
            last: Some(Call { number, about }),
            ..self
        }
    }
}

/// A front end's end for saying whether the person is there. Only where
/// they are now counts, so it holds no more than that.
#[derive(Clone, Debug)]
pub struct Here(watch::Sender<Presence>);

impl Here {
    /// Says where the person is. Returns at once.
    pub fn is(&self, presence: Presence) {
        self.0
            .send_if_modified(|before| std::mem::replace(before, presence) != presence);
    }

    /// Hears where the person is.
    pub(crate) fn listen(&self) -> watch::Receiver<Presence> {
        self.0.subscribe()
    }
}

impl Default for Here {
    /// Nobody has said anything yet.
    fn default() -> Self {
        Self(watch::Sender::new(Presence::default()))
    }
}

/// A front end's end for reading what it is shown.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<Calls>);

impl Feed {
    /// How things stand now.
    #[must_use]
    pub fn latest(&mut self) -> Calls {
        *self.0.borrow_and_update()
    }

    /// Waits until something has changed since it was last read. Returns
    /// `false` once the actors have stopped and nothing ever will again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// Both of a front end's ends.
#[derive(Clone, Debug)]
pub struct Bridge {
    /// For saying whether the person is there.
    pub here: Here,
    /// For reading how the chat stands and what there is to tell.
    pub feed: Feed,
}

/// Says which conversation a chat is open as. It is another one after the
/// chat went back, and the chat is published anew then.
#[derive(Clone)]
struct OpenAs(Arc<dyn Fn() -> ConversationId + Send + Sync>);

impl fmt::Debug for OpenAs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("OpenAs").field(&(self.0)()).finish()
    }
}

/// What is looked at.
#[derive(Clone, Debug)]
pub(crate) struct Sources {
    open: OpenAs,
    presence: watch::Receiver<Presence>,
    chat: watch::Receiver<ChatView>,
    files: watch::Receiver<InstructionsView>,
}

impl Sources {
    /// What is published of one chat and its project's files.
    pub(crate) fn of(
        open: impl Fn() -> ConversationId + Send + Sync + 'static,
        chat: watch::Receiver<ChatView>,
        files: watch::Receiver<InstructionsView>,
    ) -> Self {
        Self {
            open: OpenAs(Arc::new(open)),
            presence: watch::channel(Presence::default()).1,
            chat,
            files,
        }
    }

    /// How things stand now, with the finished rows.
    fn look(&mut self) -> Look {
        let presence = *self.presence.borrow_and_update();
        let files = self.files.borrow_and_update().clone();
        let chat = self.chat.borrow_and_update();
        Look {
            conversation: (self.open.0)(),
            scene: Scene::of(presence, &chat, &files),
            rows: Arc::clone(&chat.settled),
        }
    }

    /// Waits until there may be something new to see. Returns `false` once
    /// no session is left to publish the chat.
    async fn changed(&mut self) -> bool {
        tokio::select! {
            chat = self.chat.changed() => chat.is_ok(),
            () = turned(&mut self.files) => true,
            () = turned(&mut self.presence) => true,
        }
    }
}

/// Waits until `source` has changed. One that never will again keeps this
/// waiting: a chat without files goes on like any other.
async fn turned<T: Send + Sync>(source: &mut watch::Receiver<T>) {
    if source.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// What every incarnation of the actor is started with.
#[derive(Clone, Debug)]
pub struct Start {
    attention: ActorHandle,
    sources: Sources,
    feed: watch::Sender<Calls>,
    tells: bool,
}

/// Opens the way between a front end and the actor.
///
/// `attention` is the actor that decides when the person is told. The
/// `sources` are looked at as they are published. Where the setup wants
/// nobody called, `tells` is false, and then only how the chat stands is
/// published.
#[must_use]
pub(crate) fn open(attention: ActorHandle, sources: Sources, tells: bool) -> (Bridge, Start) {
    let (here, presence) = watch::channel(Presence::default());
    let (feed, calls) = watch::channel(Calls::default());
    (
        Bridge {
            here: Here(here),
            feed: Feed(calls),
        },
        Start {
            attention,
            sources: Sources {
                presence,
                ..sources
            },
            feed,
            tells,
        },
    )
}

/// One look at how things stand.
#[acton_message]
struct Look {
    /// The conversation it is about.
    conversation: ConversationId,
    scene: Scene,
    /// The finished rows, which say how work ended.
    rows: Arc<[Row]>,
}

/// The actor between the chat, the library's rules and a front end.
#[acton_actor(no_default)]
pub struct Caller {
    /// The conversation the library was told of. `None` before the first
    /// look.
    about: Option<ConversationId>,
    seen: Seen,
    feed: watch::Sender<Calls>,
    attention: Option<ActorHandle>,
    tells: bool,
    /// Says to this incarnation's task that it is stopping.
    stopping: CancellationToken,
}

impl Default for Caller {
    fn default() -> Self {
        Self {
            about: None,
            seen: Seen::default(),
            feed: watch::Sender::new(Calls::default()),
            attention: None,
            tells: false,
            stopping: CancellationToken::new(),
        }
    }
}

/// Sets up the actor: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation. One that had to be
/// started again has seen nothing yet, so the library is told to forget
/// what the last one said, and hears how things stand as from the start.
/// The same goes for a chat that went back, which is another conversation
/// from then on.
///
/// Every chat of an engine has one of these, and the library tells all of
/// them about each. So each listens for its own conversation only.
pub fn configure(caller: &mut ManagedActor<Idle, Caller>, start: &Start) {
    caller.model.feed = start.feed.clone();
    caller.model.attention = Some(start.attention.clone());
    caller.model.tells = start.tells;
    let sources = start.sources.clone();

    caller
        .mutate_on::<Look>(|actor, ctx| {
            let Look {
                conversation,
                scene,
                rows,
            } = ctx.message().clone();
            let conversation = Some(conversation);
            let forgets = if actor.model.about == conversation {
                Vec::new()
            } else {
                actor.model.seen = Seen::default();
                let before = actor.model.about.clone();
                actor.model.about.clone_from(&conversation);
                // What the library says of the one before is not listened
                // to from here on, not even that it is quiet now.
                actor
                    .model
                    .feed
                    .send_modify(|calls| calls.standing = Standing::default());
                before
                    .map(Some)
                    .into_iter()
                    .chain([conversation.clone()])
                    .collect()
            };
            let happened = actor.model.seen.turn_to(scene, &rows);
            let attention = actor.model.attention.clone();
            Reply::pending(async move {
                let Some(attention) = attention else {
                    return;
                };
                for conversation in forgets {
                    attention.send(Forget { conversation }).await;
                }
                for what in happened {
                    let conversation = conversation.clone();
                    attention.send(Happening { conversation, what }).await;
                }
            })
        })
        .mutate_on_sync::<StandingChanged>(|actor, ctx| {
            let StandingChanged {
                conversation,
                standing,
                ..
            } = ctx.message().clone();
            if conversation != actor.model.about {
                return;
            }
            actor
                .model
                .feed
                .send_modify(|calls| calls.standing = standing);
        })
        .mutate_on_sync::<Notice>(|actor, ctx| {
            let Notice {
                conversation,
                about,
                ..
            } = ctx.message().clone();
            if actor.model.tells && conversation == actor.model.about {
                actor
                    .model
                    .feed
                    .send_modify(|calls| *calls = calls.with(about));
            }
        });

    caller.before_stop(|actor| {
        actor.model.stopping.cancel();
        let attention = actor.model.attention.clone();
        let conversation = actor.model.about.clone();
        Reply::pending(async move {
            if let (Some(attention), Some(_)) = (attention, &conversation) {
                attention.send(Forget { conversation }).await;
            }
        })
    });
    caller.after_start(move |actor| {
        actor
            .model
            .feed
            .send_modify(|calls| calls.standing = Standing::default());
        let handle = actor.handle().clone();
        let stopping = actor.model.stopping.clone();
        let sources = sources.clone();
        Reply::pending(async move {
            // Before anything is said to the library, so that nothing it
            // answers is missed.
            handle.subscribe::<StandingChanged>().await;
            handle.subscribe::<Notice>().await;
            let looking = follow(sources, handle.clone(), stopping);
            drop(handle.tracker().spawn(looking));
        })
    });
}

/// Looks whenever something is published, and tells the actor when things
/// stand differently than at the last look.
///
/// A chat is published with every piece of an answer that arrives, and few
/// of those are news here.
async fn follow(mut sources: Sources, caller: ActorHandle, stopping: CancellationToken) {
    let mut told = None;
    loop {
        let look = sources.look();
        let news = Some((look.conversation.clone(), look.scene.clone()));
        if told != news {
            told = news;
            caller.send(look).await;
        }
        let more = tokio::select! {
            () = stopping.cancelled() => false,
            more = sources.changed() => more,
        };
        if !more {
            break;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Duration;

    use acton_ai::prelude::ActorHost;

    use super::*;
    use crate::chat::{About as Setting, LiveView, Proposal, Role, RunningView, Step};
    use crate::own_command::{Output, Ran};

    /// Long enough for any machine, short enough to fail a hung test.
    const PATIENCE: Duration = Duration::from_secs(60);

    fn question() -> Question {
        Question::Proposal(ProposalId::new())
    }

    fn working(work: &EntryId, open: &[Question]) -> Scene {
        Scene {
            presence: Presence::Away,
            work: Some(work.clone()),
            open: open.to_vec(),
        }
    }

    /// An answer that waits for the person's word on a setting.
    pub(crate) fn asking() -> LiveView {
        LiveView {
            id: EntryId::new(),
            text: Arc::default(),
            tools: Arc::default(),
            for_agents: Arc::default(),
            said: Arc::default(),
            proposal: Some(Proposal {
                id: ProposalId::new(),
                about: Setting::Temperature,
                provider: None,
                now: Arc::from("0.5"),
                to: Arc::from("1"),
                reason: Arc::default(),
                can_save: false,
                open: true,
            }),
            checked: None,
            skills_changed: None,
            tasks: None,
            without: Arc::default(),
            step: Step::Asking,
            agents_waiting: 0,
            elapsed: Duration::ZERO,
        }
    }

    /// The finished row the work `id` became.
    fn row(id: &EntryId, ending: Ending, ran: Option<Option<Ended>>) -> Row {
        Row {
            id: id.clone(),
            ending,
            ran: ran.map(|ending| {
                Arc::new(Ran {
                    output: Output::default(),
                    ending,
                    left_out: 0,
                    took: None,
                })
            }),
            ..Row::complete(Role::Assistant, "")
        }
    }

    #[test]
    fn an_answer_that_begins_asks_and_ends_is_told_step_by_step() {
        let mut seen = Seen::default();
        let work = EntryId::new();
        let (first, second) = (question(), question());

        assert_eq!(
            seen.turn_to(working(&work, &[]), &[]),
            [Happened::Presence(Presence::Away), Happened::WorkBegan]
        );
        let both = [first, second.clone()];
        assert_eq!(
            seen.turn_to(working(&work, &both), &[]),
            [Happened::Asked(1), Happened::Asked(2)]
        );
        // Looking again at the same thing is no news.
        assert_eq!(seen.turn_to(working(&work, &both), &[]), []);
        // One is answered while another comes up.
        assert_eq!(
            seen.turn_to(working(&work, &[second, question()]), &[]),
            [Happened::Answered(1), Happened::Asked(3)]
        );
        let over = Scene {
            presence: Presence::Here,
            ..Scene::default()
        };
        assert_eq!(
            seen.turn_to(over, &[row(&work, Ending::Complete, None)]),
            [
                Happened::Presence(Presence::Here),
                Happened::Answered(2),
                Happened::Answered(3),
                Happened::WorkEnded(WorkEnd::Finished)
            ]
        );
    }

    #[test]
    fn work_that_follows_at_once_ends_the_work_before_it() {
        let mut seen = Seen::default();
        let (first, next) = (EntryId::new(), EntryId::new());
        seen.turn_to(working(&first, &[]), &[]);
        assert_eq!(
            seen.turn_to(working(&next, &[]), &[row(&first, Ending::Stopped, None)]),
            [Happened::WorkEnded(WorkEnd::Stopped), Happened::WorkBegan]
        );
    }

    #[test]
    fn work_ends_as_its_row_says() {
        let id = EntryId::new();
        let ended = |ending, ran| how_it_ended(&[row(&id, ending, ran)], &id);
        assert_eq!(ended(Ending::Complete, None), WorkEnd::Finished);
        assert_eq!(ended(Ending::Stopped, None), WorkEnd::Stopped);
        assert_eq!(ended(Ending::Left, None), WorkEnd::Stopped);
        assert_eq!(ended(Ending::Failed("no".into()), None), WorkEnd::Failed);
        assert_eq!(ended(Ending::Unanswered, None), WorkEnd::Failed);

        // A command goes by its own ending.
        let command = |ending| ended(Ending::Complete, Some(ending));
        assert_eq!(command(Some(Ended::Exited(Some(0)))), WorkEnd::Finished);
        assert_eq!(command(Some(Ended::Exited(Some(3)))), WorkEnd::Failed);
        assert_eq!(command(Some(Ended::Stopped)), WorkEnd::Stopped);
        assert_eq!(command(None), WorkEnd::Failed);

        // A row that is gone is one nobody can say more about.
        assert_eq!(how_it_ended(&[], &id), WorkEnd::Failed);
    }

    #[test]
    fn what_ended_since_is_the_last_work_after_the_row_the_person_saw() {
        use acton_ai::session::row::{Answer, Command, Printed, Question as Asked, Row, What};

        let asked = || Row::new(What::Question(Asked::new("Sort the notes")));
        let answered = || Row::new(What::Answer(Arc::new(Answer::complete("Done."))));
        let ran = |ending| {
            let ran = Command::new("make", Printed::default(), ending);
            Row::new(What::Command(ran))
        };
        let rows = [
            ran(Ended::Exited(Some(2))),
            asked(),
            answered(),
            ran(Ended::Stopped),
            asked(),
        ];
        let since = |nth: usize| ended_since(&rows[..], Some(&rows[nth].id));

        // What failed before the person looked away is no news.
        assert_eq!(
            ended_since(&rows[..3], Some(&rows[0].id)),
            Some(WorkEnd::Finished)
        );
        assert_eq!(ended_since(&rows[..1], None), Some(WorkEnd::Failed));
        assert_eq!(since(0), Some(WorkEnd::Stopped));
        // A question alone is no work that ended.
        assert_eq!(since(3), None);
        assert_eq!(since(4), None);
        assert_eq!(ended_since(&[], None), None);
        // The chat went back behind it.
        assert_eq!(ended_since(&rows[..], Some(&asked().id)), None);
    }

    #[test]
    fn whoever_asks_the_person_is_called_for() {
        let call = |agent: Option<&str>| crate::chat::ToolCall {
            call: "call".into(),
            name: "bash".into(),
            arguments: Arc::default(),
            at: 0,
            consent: crate::chat::Consent::Asking {
                approval: crate::chat::ApprovalId::new(),
                waited: Duration::ZERO,
                open: true,
                each_time: false,
            },
            progress: crate::chat::Progress::Running,
            shortened: crate::chat::Shortened::default(),
            fact: None,
            agent: agent.map(Arc::from),
        };
        let mut live = asking();
        live.proposal = None;
        live.tools = Arc::from([call(None)]);
        live.for_agents = Arc::from([call(Some("scout"))]);
        let chat = ChatView {
            live: Some(live),
            alone: Arc::from([call(Some("late"))]),
            ..ChatView::default()
        };
        let scene = Scene::of(Presence::Away, &chat, &InstructionsView::default());
        assert_eq!(scene.open.len(), 3);

        // With no answer on its way, the question still calls.
        let chat = ChatView { live: None, ..chat };
        let scene = Scene::of(Presence::Away, &chat, &InstructionsView::default());
        assert_eq!((scene.work, scene.open.len()), (None, 1));
    }

    #[test]
    fn a_later_call_has_a_higher_number() {
        let one = Calls::default().with(About::Question);
        let two = one.with(About::Question);
        assert_eq!(one.last.map(|call| call.number), Some(1));
        assert_eq!(two.last.map(|call| call.number), Some(2));
        assert_ne!(one, two);
    }

    #[acton_actor]
    struct Above;

    /// A caller under a supervisor, and what stands around it.
    struct Stage {
        _host: Arc<ActorHost>,
        runtime: ActorRuntime,
        attention: ActorHandle,
        above: SupervisorHandle,
        /// The conversation the chat is open as.
        open: watch::Sender<ConversationId>,
        caller: SupervisedChild,
        chat: watch::Sender<ChatView>,
        bridge: Bridge,
        _files: watch::Sender<InstructionsView>,
    }

    impl Stage {
        async fn set(tells: bool) -> anyhow::Result<Self> {
            let (host, mut runtime) = ActorHost::launch().await?;
            let above = runtime
                .new_supervisor::<Above>(SupervisionStrategy::OneForOne)
                .start()
                .await;
            let attention = acton_ai::attention::Attention::start(&mut runtime).await;
            let attention = attention.handle().clone();
            Self::on(Arc::new(host), runtime, attention, above, "caller", tells).await
        }

        /// Another chat's caller beside this one.
        async fn beside(&self) -> anyhow::Result<Self> {
            let (host, runtime) = (Arc::clone(&self._host), self.runtime.clone());
            let (attention, above) = (self.attention.clone(), self.above.clone());
            Self::on(host, runtime, attention, above, "another", true).await
        }

        async fn on(
            host: Arc<ActorHost>,
            runtime: ActorRuntime,
            attention: ActorHandle,
            above: SupervisorHandle,
            name: &str,
            tells: bool,
        ) -> anyhow::Result<Self> {
            let (open_as, opened) = watch::channel(ConversationId::new());
            let (chat, chats) = watch::channel(ChatView::default());
            let (files, looked) = watch::channel(InstructionsView::default());
            let (bridge, start) = open(
                attention.clone(),
                Sources::of(move || opened.borrow().clone(), chats, looked),
                tells,
            );
            let config =
                ActorConfig::for_supervised_child(name, (*above).clone(), Some(runtime.broker()))?;
            let caller = above
                .supervise_with::<Caller, _>(&runtime, config, move |caller| {
                    configure(caller, &start);
                })
                .await?;
            Ok(Self {
                _host: host,
                runtime,
                attention,
                above,
                open: open_as,
                caller,
                chat,
                bridge,
                _files: files,
            })
        }

        /// The person's own command runs.
        fn run(&self) {
            self.chat.send_modify(|chat| {
                chat.running = Some(RunningView {
                    id: EntryId::new(),
                    command: Arc::from("make"),
                    output: Output::default(),
                    partial: None,
                    elapsed: Duration::ZERO,
                    stopping: false,
                });
            });
        }

        /// Waits until what a front end is shown is as `wanted`.
        async fn until(&mut self, wanted: impl Fn(Calls) -> bool) -> anyhow::Result<Calls> {
            let feed = &mut self.bridge.feed;
            tokio::time::timeout(PATIENCE, async {
                loop {
                    let calls = feed.latest();
                    if wanted(calls) {
                        return Ok(calls);
                    }
                    anyhow::ensure!(feed.changed().await, "the caller stopped first");
                }
            })
            .await?
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_caller_that_was_started_again_says_how_things_stand() -> anyhow::Result<()> {
        let mut stage = Stage::set(true).await?;
        stage.bridge.here.is(Presence::Away);
        stage.run();
        stage
            .until(|calls| calls.standing == Standing::Working)
            .await?;

        // While none runs, the command ends. The next one takes no notice
        // of work it never saw, and the library has forgotten it.
        let first = stage.caller.wait_running().await?;
        let next = stage.caller.status().generation().next();
        first.stop().await?;
        stage.chat.send_modify(|chat| chat.running = None);
        tokio::time::timeout(PATIENCE, stage.caller.wait_generation(next)).await??;
        stage
            .until(|calls| calls.standing == Standing::Quiet)
            .await?;

        // And it goes on from there.
        stage.run();
        stage
            .until(|calls| calls.standing == Standing::Working)
            .await?;
        stage.runtime.shutdown_all().await
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_hears_nothing_of_another() -> anyhow::Result<()> {
        let mut one = Stage::set(true).await?;
        let mut other = one.beside().await?;
        for stage in [&one, &other] {
            stage.bridge.here.is(Presence::Away);
        }
        one.chat.send_modify(|chat| chat.live = Some(asking()));
        let told = one.until(|calls| calls.last.is_some()).await?;
        assert_eq!(told.standing, Standing::NeedsAnswer);

        // What the library says next is of the other, which has heard all
        // of the first by then.
        other.run();
        let calls = other.until(|calls| calls != Calls::default()).await?;
        assert_eq!((calls.standing, calls.last), (Standing::Working, None));
        assert_eq!(one.bridge.feed.latest(), told);
        one.runtime.shutdown_all().await
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_that_went_back_starts_as_a_new_one() -> anyhow::Result<()> {
        let mut stage = Stage::set(true).await?;
        stage.bridge.here.is(Presence::Away);
        stage.run();
        stage
            .until(|calls| calls.standing == Standing::Working)
            .await?;

        // Nothing that went on before is said of what it is now.
        stage.open.send_replace(ConversationId::new());
        stage.chat.send_modify(|chat| chat.running = None);
        stage
            .until(|calls| calls.standing == Standing::Quiet)
            .await?;
        stage.run();
        stage
            .until(|calls| calls.standing == Standing::Working)
            .await?;
        stage.runtime.shutdown_all().await
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn where_nobody_is_to_be_called_only_the_mark_is_shown() -> anyhow::Result<()> {
        for (tells, last) in [(true, Some(About::Question)), (false, None)] {
            let mut stage = Stage::set(tells).await?;
            stage.bridge.here.is(Presence::Away);
            // The library tells of a question after some seconds.
            stage.chat.send_modify(|chat| {
                chat.live = Some(asking());
            });
            stage
                .until(|calls| calls.standing == Standing::NeedsAnswer)
                .await?;
            let calls = if tells {
                stage.until(|calls| calls.last.is_some()).await?
            } else {
                // Longer than the library waits, and then something that
                // comes after what it would have told.
                tokio::time::sleep(Duration::from_secs(4)).await;
                stage.chat.send_modify(|chat| chat.live = None);
                stage
                    .until(|calls| calls.standing != Standing::NeedsAnswer)
                    .await?
            };
            assert_eq!(calls.last.map(|call| call.about), last);
            stage.runtime.shutdown_all().await?;
        }
        Ok(())
    }
}
