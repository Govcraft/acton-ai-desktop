//! The actor between the window and the engine's own session of the chat.
//!
//! The engine's session ([`acton_ai::session`]) owns the conversation: its
//! queue, its turns, its questions and what is saved of it. This actor
//! holds what the app adds. It hands on what the person does, and each time
//! the session has a new view it publishes the [`ChatView`] that
//! [`Drawing`] makes of it. Between the two it keeps what the session does
//! not say: what a command prints, where the caps stand, which record the
//! person looks at.
//!
//! It never asks the session for an answer inside a handler. What it sends
//! names the front as the place the answer comes back to, and an answer is
//! handled as a message like any other.
//!
//! When the chat goes back to an earlier message its session ends, and the
//! chat is opened again as a shorter one ([`crate::opening`]). The front goes
//! over to the new session as soon as there is one, and keeps what the
//! person does until then.
//!
//! Anything the front knows is in what it published last, or can be asked
//! for again. So one that its supervisor starts again goes on where the
//! last one was, while the chat itself never noticed.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::again::follow::{Followed, NotPlanned, Planning};
use acton_ai::again::{NeedsYes, RunFinished, RunsFinished, RunsStarted, SentWith};
use acton_ai::approval::desk::{self, CallAnswered, DecidedBy};
use acton_ai::case::{EarlierCalls, Expect, Kept, Proposal as CheckProposal};
use acton_ai::config::conversation::{ConversationChoice, NotChosen, OpensOn};
use acton_ai::config::{ConfigChanged, ListSettings, SettingEntry, SettingsList};
use acton_ai::input::{ReadTyped, TypedRead, Unsent, UnsentErrorKind, UnsentKept};
use acton_ai::memory::claims_a_change_it_did_not_make;
use acton_ai::prelude::{ActonAI, LimitsChanged};
use acton_ai::record::ContextAt;
use acton_ai::session::asked::{
    AnswerCall, AnswerSetting, AskedCall, ChatGuarded, GuardChat, SettingAnswer,
};
use acton_ai::session::back::{GoBack, GoneBack, NotBack, Places, WhereTo};
use acton_ai::session::chat::{
    Hold, Pause, Resume, SendNext, Stop, Submit, Submitted, TakeBack, TryAgain,
};
use acton_ai::session::choices::{ChatSettings, ChoiceMade, ChooseForConversation};
use acton_ai::session::next::NextIsSentWith;
use acton_ai::session::note::Dollars;
use acton_ai::session::row::{Question, Row, What};
use acton_ai::session::rules::Refusal;
use acton_ai::session::sessions::Session;
use acton_ai::session::view::{EndedTurn, View, Without};
use acton_ai::shell::{CommandEnded, CommandPrinted, CommandStarted, OutputShown};
use acton_ai::skills::{Starts, called};
use acton_ai::tools::present_plan::{GO_AHEAD, PRESENT_PLAN_TOOL};
use acton_ai::types::{BatchId, CommandId, ConversationId, ProposalId, TurnId};
use acton_reactive::prelude::*;
use runtime::sync::{CancellationToken, watch};

use super::back::{Back, Came, Offer, Outcome, Stands};
use super::checking::{Ask, Checking, Which};
use super::drawing::{self, Drawing, Known, OfRow, Printed};
use super::intent::Intent;
use super::look::Look;
use super::outbox::{Errand, Item, Outbox, Parcel};
use super::proposal::{About, Proposal, Verdict};
use super::state::{Answers, ChatView, EntryId, NotSent, NotTaken, Returned};
use super::tools::{Answer, ApprovalId};
use crate::account::Effort;
use crate::caps::{Books, Caps, Counted, PaidBeside};
use crate::checks::runs::Planned;
use crate::checks::{self, Asking, Checker};
use crate::library::OpenChat;
use crate::mention::{Attached, Files, Unseen};
use crate::number::Finite;
use crate::opening::{Again, Open, OpenAgain, Standing};
use crate::own_command::{Line, Output};
use crate::plan_first::Guard;
use crate::records::{self, News, OnRecord, Recording, Written};
use crate::roster::{self, Roster};
use crate::skills;
use crate::trust::Changes;
use crate::typed::{self, ToKeep};

/// How often the elapsed time of what runs is refreshed.
const TICK: Duration = Duration::from_millis(100);

/// How long the session may take to take a choice. It asks the engine's
/// configuration first and then the store, and each of them ends by itself.
const CHOICE_WAIT: Duration = Duration::from_secs(20);

/// How long the session may take to say that it has a message. It answers
/// from memory, so one that is silent this long never got it.
const ANSWER_WAIT: Duration = Duration::from_secs(20);

/// How long the chat may take to say how it is set now. It reads the
/// instruction files for that.
const SET_WAIT: Duration = Duration::from_secs(30);

/// How long the engine may take to say what was changed since a message. It
/// compares each file with its copy.
const LOOK_WAIT: Duration = Duration::from_secs(60);

/// How long a going back may take. What is not saved is saved first, and
/// files can be on a slow disk.
const BACK_WAIT: Duration = Duration::from_secs(300);

/// The room a command lays its output out for, in columns and rows.
const ROOM: (u16, u16) = (80, 24);

/// The engine's own key for what happens to a call that can change
/// something.
const APPROVAL: &str = "cli.approval";

/// What a front starts with.
#[derive(Clone, Debug)]
pub struct Start {
    /// The engine.
    pub ai: ActonAI,
    /// The chat as it is open, and each time it is opened again.
    pub standing: watch::Receiver<Standing>,
    /// Where the front publishes the engine's view of the chat as it takes
    /// it in. A session has a feed of its own, which ends with it. This one
    /// goes on when the chat is opened again.
    pub sees: watch::Sender<View>,
    /// What stands in the message box, as far as it is known: what came back
    /// with the chat, until whoever shows it says otherwise. It is kept here,
    /// so a front that is started again knows it too.
    pub written: watch::Sender<Option<Unsent>>,
    /// What opens the chat again. `None` for a chat that never is.
    pub reopener: Option<SupervisedChild>,
    /// Which of the saved chats it is, for the list of them. `None` for a
    /// chat that is not saved.
    pub chat: Option<OpenChat>,
    /// What the engine can answer with. The front asks it when it starts,
    /// and again when the chat is handed to a model that joined since.
    pub roster: Roster,
    /// The engine's books, where it keeps a count.
    pub books: Option<Books>,
    /// Where the setup's caps stand as the engine starts.
    pub caps: Arc<Caps>,
    /// What was spent as the engine starts, where the engine can say.
    pub spend: Option<Dollars>,
    /// The engine's configuration keeper. The front asks it what it holds
    /// when it starts, so that one its supervisor starts again goes on by a
    /// rule that was changed while the engine ran.
    pub keeper: Option<ActorHandle>,
    /// What happens to a call that can change something, as the engine
    /// starts. `None` where the model has no tools.
    pub changes: Option<Changes>,
    /// Whether the setup lists the tools that may run, which then need no
    /// yes unless changes are refused.
    pub by_list: bool,
    /// What reads the pictures a question names. `None` where the model
    /// has no files.
    pub pictures: Option<Files>,
    /// Whether the chat has project memory. Only then can an answer claim a
    /// change to it.
    pub remembers: bool,
    /// Whether copies are made of the files the turns change, so that they
    /// can go back.
    pub goes_back: bool,
}

/// The engine's session has something new to show.
#[acton_message]
struct Moved;

/// The clock, while something runs.
#[acton_message]
struct Tick;

/// Has the front publish the chat as it stands. The answer comes once it is
/// published, with everything in it that was sent to the front before this.
#[acton_message]
pub(crate) struct Publish;

/// The chat is published.
#[acton_message]
pub(crate) struct Published;

impl Request for Publish {
    type Response = Published;
}

/// The files that the message at the head of the outbox names are read.
#[acton_message]
struct Read {
    /// What the person sent, with the pictures.
    said: Question,
    attached: Attached,
}

/// It is known which skills there are now, for the message at the head of
/// the outbox.
#[acton_message]
struct HasLooked {
    said: Question,
}

/// The session is closed, and did not get what was sent to it.
#[acton_message]
struct IsClosed {
    /// Which opening of the chat it had.
    opening: usize,
    /// The messages of the person's among that.
    lost: Vec<EntryId>,
}

/// It is time that the session has answered about this message.
#[acton_message]
struct IsDue {
    row: EntryId,
}

/// The session has taken a choice, or will not. `None` when it is not known,
/// which is not to have taken it.
#[acton_message]
struct Chosen {
    made: Option<ChoiceMade>,
}

/// Where the count stands, or `None` when the engine did not say.
#[acton_message]
struct Recounted {
    counted: Option<Counted>,
    /// The turn it was asked for, or `None` when the settings changed.
    after: Option<TurnId>,
}

/// What the chat's records say of a turn, for the front that asked.
#[acton_message]
struct FromTheRecords {
    /// The turn whose record was asked for, or `None` for the last one.
    asked: Option<TurnId>,
    answer: Result<Option<OnRecord>, Arc<str>>,
}

/// What became of the record of a turn that ended.
#[acton_message]
struct IsWritten {
    turn: TurnId,
    written: Written,
}

/// What the records say of a turn that is to be checked.
#[acton_message]
struct ToCheck {
    asked: Which,
    answer: Result<Option<checks::Turn>, Arc<str>>,
}

/// What a model says a right answer to a turn's question must have.
#[acton_message]
struct CheckCame {
    ask: Ask,
    answer: Result<CheckProposal, checks::Not>,
}

/// What became of keeping a turn as a case.
#[acton_message]
struct CheckKept {
    turn: TurnId,
    answer: Result<Kept, checks::Not>,
}

/// What running a turn again would do.
#[acton_message]
struct PlanCame {
    nth: u64,
    answer: Result<Planned, NotPlanned>,
}

/// The runs of a plan were not started, because the chat could not say how
/// it is set now.
#[acton_message]
struct NotBegun {
    batch: BatchId,
    why: NotPlanned,
}

/// What was changed since the message the person thinks of going back to.
#[acton_message]
struct Found {
    at: EntryId,
    /// `None` when the engine did not say.
    places: Option<Places>,
}

/// What became of a going back.
#[acton_message]
struct CameBack {
    /// Which opening of the chat was asked.
    opening: usize,
    at: EntryId,
    /// `None` when the engine did not say.
    answer: Option<Result<GoneBack, NotBack>>,
}

/// What the person's command has printed so far.
#[derive(Clone, Debug)]
struct Printing {
    id: CommandId,
    /// The command, as the session has it.
    command: String,
    /// The row it will be, as soon as the session has said so.
    row: Option<EntryId>,
    output: Output,
    partial: Option<Arc<Line>>,
}

/// One open chat, as the window has it.
#[acton_actor(no_default)]
#[derive(Default)]
pub struct Front {
    /// Always there: `configure` puts it in before the actor starts.
    start: Option<Start>,
    /// The chat as it is open, as far as this front has taken that in.
    open: Option<Open>,
    /// Whether the session ended with a going back. The chat is opened
    /// again after that.
    ended: bool,
    /// The session's newest view, as it was last taken in.
    view: View,
    drawing: Drawing,
    known: drawing::Known,
    /// Where the window reads the chat from.
    feed: Option<watch::Sender<ChatView>>,
    look: Look,
    /// What the engine last said it has.
    models: roster::Known,
    /// The keeper's revision with the latest change the front heard of. A
    /// list older than that says less than the front knows.
    heard: u64,
    /// The repeating tick, while something runs.
    clock: Option<ScheduledSend>,
    printing: Option<Printing>,
    /// What is on its way to the session, in the order the person did it.
    outbox: Outbox,
    /// The messages the session has not answered about yet, in the order
    /// they were sent, with what the person gets back if it does not take
    /// them.
    unanswered: Vec<(EntryId, Question)>,
    /// What is to be kept of what the person typed, sent or not, and who
    /// keeps it.
    to_keep: Vec<(ActorHandle, ToKeep)>,
    /// The messages that waited when what was not sent was kept last. `None`
    /// where this front has not kept those that were there before it.
    waited: Option<Vec<EntryId>>,
    /// Whether something was said in the chat that is open.
    has_begun: bool,
    /// Whether the person looks for a message they typed.
    looks_for_typed: bool,
    /// Whether the chat is about to go on in another engine.
    leaving: bool,
    /// Whether the session is closed, and so says nothing any more.
    closed: bool,
    /// The turn that ended and is not counted yet. The window is shown its
    /// end together with its count, so an answer never stands beside the
    /// count from before it.
    uncounted: Option<TurnId>,
    /// The questions that were answered with the "always" from another
    /// engine, by the session's names for them.
    settled: BTreeSet<u64>,
    /// The last time a model was asked for a check.
    asking: Option<Asking>,
    /// Says to this incarnation's tasks that it is stopping.
    stopping: CancellationToken,
}

impl Front {
    /// Has the tasks of this incarnation end.
    fn let_go(&self) {
        self.stopping.cancel();
        if let Some(clock) = &self.clock {
            clock.cancel();
        }
    }
}

/// A front that is cut off never gets to `before_stop`. What it had run
/// again would go on asking a model for nobody.
impl Drop for Front {
    fn drop(&mut self) {
        self.let_go();
    }
}

type Running = ManagedActor<Started, Front>;

/// Sets up a front: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation.
pub fn configure(
    front: &mut ManagedActor<Idle, Front>,
    feed: &watch::Sender<ChatView>,
    start: &Start,
) {
    // What was published last is newer than what the engine was started
    // with. It is from the last incarnation, or from another engine that
    // had the chat before this one. Before a first one there is nothing in
    // it.
    let mut before = feed.borrow().clone();
    let Standing { open, again } = start.standing.borrow().clone();
    if before.opening != open.nth {
        // The chat went back since. None of that is in it any more.
        before.settled = Arc::default();
        before.context = None;
        before.records = None;
        before.back = None;
        before.check = None;
        before.unsent = open.typing.left_unsent().clone();
        before.unsent.here = None;
    }
    // Runs that report to the last front have nobody to tell any more.
    let left_out = before.check.as_ref();
    let left_out = left_out.and_then(|check| check.running.left_out());
    let models = start.roster.known();
    let model = &mut front.model;
    model.look = Look::of(before.context.clone(), open.recording.is_kept());
    model.drawing = Drawing::after(&before.settled);
    model.known = drawing::Known {
        caps: if before.caps.is_empty() {
            Arc::clone(&start.caps)
        } else {
            Arc::clone(&before.caps)
        },
        spend: before.spend.or(start.spend),
        unpriced: start.roster.unpriced(&models),
        changes: before.changes.or(start.changes),
        records: before.records,
        goes_back: start.goes_back,
        saved: open.session.name().is_some(),
        back: before.back.and_then(Back::without_its_answer),
        came: before.came.map(Came::without_its_answer),
        opening: open.nth,
        typed_before: open.typing.before(),
        again,
        not_held: before.not_held,
        always: before.always,
        returned: before.returned,
        not_taken: before.not_taken,
        takes_over: before.takes_over,
        rows: Arc::new(drawing::known_of(&before.settled)),
        unsent: before.unsent,
        check: match before.check {
            Some(check) => Some(check.without_answers()),
            None => open.recording.checker().map(Checking::with),
        },
        ..drawing::Known::default()
    };
    model.waited = before.queue.is_empty().then(Vec::new);
    model.has_begun = has_begun(&open.session.view());
    model.models = models;
    model.feed = Some(feed.clone());
    model.start = Some(start.clone());
    model.open = Some(open);

    of_the_person(front);
    of_the_chat(front);
    of_the_engine(front);
    of_the_records(front);
    of_going_back(front);
    of_the_checks(front);
    of_the_runs(front);

    // The window may already be open, so show the chat as it is. The
    // changes are subscribed to before the keeper is asked what it holds,
    // so none falls between the list and the changes after it.
    front.after_start(move |actor| {
        let handle = actor.handle().clone();
        follow(actor);
        if let Some(batch) = &left_out {
            stop_runs(actor, batch.clone());
        }
        read_the_records(actor, None);
        let asked = start_of(actor)
            .and_then(|start| start.keeper.as_ref())
            .map(|keeper| handle.create_envelope(Some(keeper.reply_address())));
        Reply::pending(async move {
            handle.subscribe::<ConfigChanged>().await;
            handle.subscribe::<LimitsChanged>().await;
            handle.subscribe::<PaidBeside>().await;
            handle.subscribe::<CallAnswered>().await;
            if let Some(asked) = asked {
                asked.send(ListSettings).await;
            }
        })
    });

    front.before_stop(|actor| {
        actor.model.let_go();
        Reply::ready()
    });
}

/// What the person does in the window.
fn of_the_person(front: &mut ManagedActor<Idle, Front>) {
    front
        .mutate_on::<Intent>(|actor, ctx| {
            let bundle = did(actor, ctx.message());
            Reply::pending(bundle.go())
        })
        .mutate_on::<HasLooked>(|actor, ctx| {
            let said = ctx.message().said.clone();
            let goes = with_its_skill(actor, said).map(|said| on_its_way(actor, said));
            actor.model.outbox.looked(goes);
            // A message that came back is shown.
            publish(actor);
            Reply::pending(send_on(actor).go())
        })
        .mutate_on::<Read>(|actor, ctx| {
            let Read { said, attached } = ctx.message().clone();
            let submit = submit(actor, said);
            let of_row = OfRow {
                attached: Some(attached),
                ..OfRow::default()
            };
            Arc::make_mut(&mut actor.model.known.rows).insert(submit.row().clone(), of_row);
            actor.model.outbox.read(Parcel::Submit(submit));
            Reply::pending(send_on(actor).go())
        })
        .mutate_on::<Publish>(|actor, ctx| {
            publish(actor);
            let asker = ctx.reply_envelope();
            Reply::pending(async move { asker.send(Published).await })
        });
}

/// What the engine's session says.
fn of_the_chat(front: &mut ManagedActor<Idle, Front>) {
    front
        .mutate_on::<Moved>(|actor, _| Reply::pending(take_in(actor).go()))
        .mutate_on::<Submitted>(|actor, ctx| {
            let Submitted { row, refused } = ctx.message();
            match refused {
                Some(why) => {
                    tracing::warn!(?why, "the chat did not take a message");
                    if let Some(why) = not_sent(why) {
                        give_back(actor, row, why);
                    }
                    actor.model.unanswered.retain(|(it, _)| it != row);
                }
                None => were_taken(&mut actor.model, |it, _| it == row),
            }
            Reply::pending(take_in(actor).go())
        })
        .mutate_on::<IsClosed>(|actor, ctx| {
            let IsClosed { opening, mut lost } = ctx.message().clone();
            let closed = actor.model.known.opening == opening;
            actor.model.closed |= closed;
            // What the session still took is in its last view.
            let news = take_in(actor);
            if closed {
                let unanswered = actor.model.unanswered.iter();
                lost = unanswered.map(|it| it.0.clone()).collect();
            }
            for row in lost {
                give_back(actor, &row, NotSent::Closed);
            }
            publish(actor);
            Reply::pending(news.go())
        })
        .mutate_on::<IsDue>(|actor, ctx| {
            // What the session shows of it by now counts as its answer.
            let news = take_in(actor);
            give_back(actor, &ctx.message().row, NotSent::Unheard);
            publish(actor);
            Reply::pending(news.go())
        })
        // What counts from then on is in the session's view.
        .mutate_on::<Chosen>(|actor, ctx| {
            let refused = match &ctx.message().made {
                Some(ChoiceMade::Refused(why)) => Some(why.clone()),
                Some(_) => None,
                None => Some(NotChosen::NoAnswer),
            };
            actor.model.outbox.chosen(refused.is_none());
            if let Some(why) = refused {
                tracing::warn!(%why, "the chat did not take a choice");
                let not_taken = &mut actor.model.known.not_taken;
                *not_taken = Some(NotTaken {
                    nth: not_taken.as_ref().map_or(1, |last| last.nth + 1),
                    why: Arc::new(why),
                });
            }
            let more = send_on(actor);
            publish(actor);
            Reply::pending(more.go())
        })
        .mutate_on_sync::<ChatGuarded>(|actor, ctx| {
            if !ctx.message().held {
                tracing::warn!("the chat is not held to a plan first");
                actor.model.known.not_held += 1;
                publish(actor);
            }
        })
        .mutate_on_sync::<Tick>(|actor, _| publish(actor))
        .mutate_on_sync::<CommandStarted>(|actor, ctx| {
            actor.model.printing = Some(Printing {
                id: ctx.message().id.clone(),
                command: ctx.message().command.clone(),
                row: None,
                output: Output::default(),
                partial: None,
            });
            find_the_row(actor);
            publish(actor);
        })
        // The next part of the output comes once this one is on screen, so
        // a command that prints without end never gets ahead of the window.
        .mutate_on::<CommandPrinted>(|actor, ctx| {
            let printed = ctx.message();
            let id = printed.id.clone();
            if let Some(printing) = actor.model.printing.as_mut().filter(|it| it.id == id) {
                let output = std::mem::take(&mut printing.output);
                printing.output = output.followed_by(printed.lines.iter().map(Line::from));
                printing.partial = printed
                    .partial
                    .as_ref()
                    .map(|line| Arc::new(Line::from(line)));
            }
            find_the_row(actor);
            publish(actor);
            let shell = ctx.reply_envelope();
            Reply::pending(async move { shell.send(OutputShown { id }).await })
        })
        .mutate_on_sync::<CommandEnded>(|actor, ctx| {
            find_the_row(actor);
            let ended = &ctx.message().id;
            let over = actor.model.printing.take_if(|it| it.id == *ended);
            keep_output(&mut actor.model.known, over);
            publish(actor);
        })
        .mutate_on_sync::<CallAnswered>(|actor, ctx| {
            let answered = ctx.message();
            let open = actor.model.open.as_ref();
            let own = open.map(|open| open.session.conversation().clone());
            let always = answered.by == DecidedBy::PersonAlways;
            if !always || own.is_none() || answered.conversation != own {
                return;
            }
            // The desk outlives a front that is started again, which learns
            // here what the person told the one before it.
            let tool: Arc<str> = Arc::from(answered.tool.as_str());
            if actor.model.known.always.contains(&tool) {
                return;
            }
            Arc::make_mut(&mut actor.model.known.always).insert(tool);
            publish(actor);
        });
}

/// What the engine says of its settings and its count.
fn of_the_engine(front: &mut ManagedActor<Idle, Front>) {
    front
        .mutate_on_sync::<ConfigChanged>(|actor, ctx| {
            let ConfigChanged {
                changes, revision, ..
            } = ctx.message();
            actor.model.heard = actor.model.heard.max(*revision);
            if recapped(changes) {
                count_again(actor);
            }
            if let Some(ruled) = ruled_by(changes) {
                rule(actor, ruled);
            }
        })
        // What the keeper held when the front started.
        .mutate_on_sync::<SettingsList>(|actor, ctx| {
            let listed = ctx.message();
            if listed.revision < actor.model.heard {
                return;
            }
            if let Some(ruled) = ruled_in(&listed.entries) {
                rule(actor, ruled);
            }
        })
        // The engine has other prices. It counts what the run spent with
        // them, for what was used before as well.
        .mutate_on_sync::<LimitsChanged>(|actor, ctx| {
            if !ctx.message().prices.is_empty() {
                price_again(actor);
                publish(actor);
            }
        })
        // What this chat's engine did beside it counts against the same caps.
        .mutate_on_sync::<PaidBeside>(|actor, _| count_again(actor))
        .mutate_on_sync::<Recounted>(|actor, ctx| {
            let Recounted { counted, after } = ctx.message().clone();
            if let Some(Counted { caps, spend }) = counted {
                actor.model.known.caps = caps;
                actor.model.known.spend = spend;
            }
            if after.is_some() && actor.model.uncounted == after {
                actor.model.uncounted = None;
            }
            publish(actor);
        });
}

/// What the records of the chat's turns say.
fn of_the_records(front: &mut ManagedActor<Idle, Front>) {
    front
        .mutate_on_sync::<FromTheRecords>(|actor, ctx| {
            let FromTheRecords { asked, answer } = ctx.message().clone();
            actor.model.look.read(asked.as_ref(), answer);
            publish(actor);
        })
        .mutate_on_sync::<TypedRead>(|actor, ctx| {
            // The person may have found what they looked for by now.
            if actor.model.looks_for_typed {
                let typed = ctx.message().typed.clone();
                actor.model.known.typed_elsewhere = Some(typed.into());
                publish(actor);
            }
        })
        .mutate_on_sync::<UnsentKept>(|actor, ctx| {
            let trouble = match &ctx.message().result {
                Ok(_) => None,
                // The chat, or the place it had, is not there any more.
                Err(why)
                    if matches!(
                        why.kind,
                        UnsentErrorKind::Deleted | UnsentErrorKind::NotTaken
                    ) =>
                {
                    return;
                }
                Err(why) => Some(Arc::from(why.to_string())),
            };
            let unsent = &mut actor.model.known.unsent;
            if unsent.trouble != trouble {
                unsent.trouble = trouble;
                publish(actor);
            }
        })
        .mutate_on_sync::<IsWritten>(|actor, ctx| {
            let IsWritten { turn, written } = ctx.message().clone();
            actor.model.look.is_in(turn, written.file);
            if written.news.is_some() {
                actor.model.known.records = written.news;
            }
            publish(actor);
        });
}

/// What the engine says of going back to an earlier message.
fn of_going_back(front: &mut ManagedActor<Idle, Front>) {
    front
        .mutate_on_sync::<Found>(|actor, ctx| {
            let Found { at, places } = ctx.message().clone();
            let looks = |back: &&mut Back| back.at == at && back.stands == Stands::Looking;
            let Some(back) = actor.model.known.back.as_mut().filter(looks) else {
                return;
            };
            back.stands = match places.map(|places| Offer::of(places, &at)) {
                Some(Some(offer)) => Stands::Offered(offer),
                Some(None) => Stands::Refused(NotBack::NoSuchMessage),
                None => Stands::Unread,
            };
            publish(actor);
        })
        .mutate_on::<CameBack>(|actor, ctx| {
            let CameBack {
                opening,
                at,
                answer,
            } = ctx.message().clone();
            let outcome = Outcome::of(&at, answer);
            let known = &mut actor.model.known;
            let asked = |came: &&mut Came| came.at == at && came.is_undoing();
            if let Some(came) = known.came.as_mut().filter(asked) {
                came.hear(outcome.stands.unwrap_or(Stands::Unknown));
                return Reply::pending(take_in(actor).go());
            }
            if outcome.came.is_some() {
                known.came = outcome.came;
            }
            // The chat may be open again already.
            if known.opening == opening {
                let opens = outcome.ended && open_again(actor);
                // It is being done until the chat is open again.
                let stands = if opens {
                    Some(Stands::Going)
                } else {
                    outcome.stands
                };
                actor.model.ended = opens;
                actor.model.known.back = stands.map(|stands| Back { at, stands });
            }
            Reply::pending(take_in(actor).go())
        });
}

/// What comes back about the turn the person checks.
fn of_the_checks(front: &mut ManagedActor<Idle, Front>) {
    front
        .mutate_on_sync::<ToCheck>(|actor, ctx| {
            let ToCheck { asked, answer } = ctx.message().clone();
            let check = actor.model.known.check.as_mut();
            if check.is_some_and(|check| check.read(&asked, answer)) {
                ask_no_model(&actor.model);
            }
            publish(actor);
        })
        .mutate_on_sync::<CheckCame>(|actor, ctx| {
            let CheckCame { ask, answer } = ctx.message().clone();
            if let Some(check) = &mut actor.model.known.check {
                check.proposed(&ask, answer);
            }
            publish(actor);
        })
        .mutate_on_sync::<CheckKept>(|actor, ctx| {
            let CheckKept { turn, answer } = ctx.message().clone();
            if let Some(check) = &mut actor.model.known.check {
                check.kept(&turn, answer);
            }
            publish(actor);
        });
}

/// What comes back about running a turn again.
fn of_the_runs(front: &mut ManagedActor<Idle, Front>) {
    front
        .mutate_on_sync::<PlanCame>(|actor, ctx| {
            let PlanCame { nth, answer } = ctx.message().clone();
            if let Some(check) = &mut actor.model.known.check {
                check.planned(nth, answer);
            }
            publish(actor);
        })
        .mutate_on_sync::<RunsStarted>(|actor, ctx| {
            let RunsStarted { batch, result, .. } = ctx.message().clone();
            let has_begun = result.is_ok();
            let check = actor.model.known.check.as_mut();
            let wanted = check.is_some_and(|check| {
                let result = result.map_err(|error| error.kind.into());
                check.running.started(&batch, result)
            });
            if has_begun && !wanted {
                stop_runs(actor, batch);
            }
            publish(actor);
        })
        .mutate_on_sync::<NotBegun>(|actor, ctx| {
            let NotBegun { batch, why } = ctx.message().clone();
            if let Some(check) = &mut actor.model.known.check {
                // Nothing started, so there is nothing to stop.
                let _ = check.running.started(&batch, Err(why));
            }
            publish(actor);
        })
        .mutate_on_sync::<RunFinished>(|actor, ctx| {
            if let Some(check) = &mut actor.model.known.check {
                check.running.came_in(ctx.message());
            }
            count_again(actor);
            publish(actor);
        })
        .mutate_on_sync::<RunsFinished>(|actor, ctx| {
            if let Some(check) = &mut actor.model.known.check {
                check.running.finished(ctx.message());
            }
            count_again(actor);
            publish(actor);
        });
}

/// How the chat is set at this moment: what its next question would be sent
/// with. The person is asked nothing.
async fn set_now(session: Option<Session>) -> Result<SentWith, NotPlanned> {
    let said = asked_of(session, NextIsSentWith, SET_WAIT).await;
    let said = said.map_err(|error| {
        tracing::warn!(%error, "the chat did not say how it is set now");
        NotPlanned::Unheard(Arc::from(error.to_string()))
    })?;
    Ok(said.result?)
}

/// Finds out what running the turn at hand again would do. With `compare`,
/// there are as many runs as the chat is set now beside them.
fn plan_runs(actor: &mut Running, times: usize, compare: bool, expect: Option<Expect>) {
    let checker = checker(actor);
    let session = session_of(actor);
    let check = actor.model.known.check.as_mut();
    if let Some(checker) = checker
        && let Some(check) = check
        && let Some(turn) = check.turn.clone()
        && let Some(nth) = check.running.plan()
    {
        tell_the_front(actor, async move {
            let now = if compare {
                set_now(session).await.map(Some)
            } else {
                Ok(None)
            };
            let answer = match now {
                Ok(now) => checker.plan(&turn, times, expect, now).await,
                Err(why) => Err(why),
            };
            PlanCame { nth, answer }
        });
    }
}

/// Starts the runs of a plan. They report to this front.
fn start_runs(actor: &mut Running, batch: &BatchId, agreed: &[NeedsYes]) {
    let Some(checker) = checker(actor) else {
        return;
    };
    let check = actor.model.known.check.as_mut();
    let Some(running) = check.map(|check| &mut check.running) else {
        return;
    };
    if !running.start(batch) {
        return;
    }
    let compares = matches!(
        &running.planning,
        Planning::Starting(plan) if plan.compared.is_some()
    );
    let (batch, agreed) = (batch.clone(), agreed.to_vec());
    let runner = checker.runner().clone();
    let stopping = actor.model.stopping.clone();
    if !compares {
        runner.begin(batch, agreed, None, actor.handle(), stopping);
        return;
    }
    // The person can have set the chat otherwise since the plan was made.
    // The engine finds that out from how it is set at this moment.
    let session = session_of(actor);
    let front = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let now = tokio::select! {
            biased;
            () = stopping.cancelled() => return,
            now = set_now(session) => now,
        };
        match now {
            Ok(now) => runner.begin(batch, agreed, Some(now), &front, stopping),
            Err(why) => front.send(NotBegun { batch, why }).await,
        }
    }));
}

fn stop_runs(actor: &Running, batch: BatchId) {
    if let Some(checker) = checker(actor) {
        checker.runner().stop(batch, actor.handle());
    }
}

fn checker(actor: &Running) -> Option<Checker> {
    actor.model.open.as_ref()?.recording.checker().cloned()
}

/// Has the record of a turn read, to check its answer.
fn to_check(actor: &mut Running, which: &Which) {
    let checker = checker(actor);
    let check = actor.model.known.check.as_mut();
    if let Some(checker) = checker
        && check.is_some_and(|check| check.go_to(which))
    {
        let asked = which.clone();
        tell_the_front(actor, async move {
            let answer = checker.turn(asked.clone().id()).await;
            ToCheck { asked, answer }
        });
    }
}

/// Asks a model for a check of the turn at hand.
fn propose_a_check(actor: &mut Running) {
    let checker = checker(actor);
    let check = actor.model.known.check.as_mut();
    if let Some(checker) = checker
        && let Some(ask) = check.and_then(Checking::propose)
    {
        let asking = Asking::until(&actor.model.stopping);
        actor.model.asking = Some(asking.clone());
        let front = actor.handle().clone();
        // Not dropped when the front stops: it has the engine stop asking
        // first, and ends soon after.
        drop(actor.handle().tracker().spawn(async move {
            let answer = checker.propose(ask.turn.clone(), asking).await;
            front.send(CheckCame { ask, answer }).await;
        }));
    }
}

/// Has the engine stop asking a model for a check. The task that asked
/// hears of that, and the chat has gone on by then.
fn ask_no_model(model: &Front) {
    if let Some(asking) = &model.asking {
        asking.give_up();
    }
}

/// Keeps the turn at hand as a case. That goes on when the front stops: the
/// person asked for it.
fn keep_as_a_case(
    actor: &mut Running,
    turn: TurnId,
    expect: Expect,
    earlier: Option<EarlierCalls>,
) {
    let checker = checker(actor);
    let check = actor.model.known.check.as_mut();
    if let Some(checker) = checker
        && check.is_some_and(|check| check.keep(&turn, &expect))
    {
        let front = actor.handle().clone();
        drop(actor.handle().tracker().spawn(async move {
            let answer = checker.keep(turn.clone(), &expect, earlier).await;
            front.send(CheckKept { turn, answer }).await;
        }));
    }
}

/// Has the chat opened again, where the engine has not said so itself: it
/// does not when it is not known whether the chat went back. Asking twice
/// does nothing more. The front is told how that goes, so this only says
/// whether anybody can.
fn open_again(actor: &Running) -> bool {
    let from = actor.model.known.opening;
    let Some(mut reopener) = start_of(actor).and_then(|start| start.reopener.clone()) else {
        return false;
    };
    // Tracked, so stopping the front waits for it. It waits only while the
    // other actor is started again.
    drop(actor.handle().tracker().spawn(async move {
        if let Ok(reopener) = reopener.wait_running().await {
            reopener.send(OpenAgain { from }).await;
        }
    }));
    true
}

/// The person thinks of going back to before `at`. Nothing is done yet.
fn look_back(actor: &mut Running, at: EntryId) {
    if goes(actor) || what_runs(&actor.model.view).is_some() {
        return;
    }
    let session = session_of(actor);
    actor.model.known.back = Some(Back {
        at: at.clone(),
        stands: Stands::Looking,
    });
    tell_the_front(actor, async move {
        let places = asked_of(session, WhereTo, LOOK_WAIT).await;
        let places = places
            .inspect_err(|why| tracing::warn!(%why, "it is not known what was changed"))
            .ok()
            .map(|found| found.places);
        Found { at, places }
    });
}

/// Has `finds` run beside the front, which gets what it finds as a message.
/// It is tracked, so stopping the front waits for it, and it ends when the
/// front stops: nobody would hear what it finds.
fn tell_the_front<M: ActonMessage>(
    actor: &Running,
    finds: impl Future<Output = M> + Send + 'static,
) {
    let front = actor.handle().clone();
    let stopping = actor.model.stopping.clone();
    drop(actor.handle().tracker().spawn(async move {
        tokio::select! {
            biased;
            () = stopping.cancelled() => {}
            found = finds => front.send(found).await,
        }
    }));
}

/// The person picked a going back on the card. `asks` says what that is for
/// the message and what is on offer there, and `None` where it is nothing.
/// It takes a name for what the chat held, which it needs only when the chat
/// goes back too.
fn go_back(actor: &mut Running, asks: impl FnOnce(&Back, Option<String>) -> Option<GoBack>) {
    let busy = has_more_on_its_way(actor);
    // The list knows a chat by a name of its own making, and what is set
    // aside becomes one of them.
    let chat = start_of(actor).and_then(|start| start.chat.as_ref());
    let set_aside_as = chat.map(|chat| chat.another().id().to_string());
    let Some(back) = &mut actor.model.known.back else {
        return;
    };
    let Some(asked) = asks(back, set_aside_as) else {
        return;
    };
    if busy {
        back.stands = Stands::Refused(NotBack::Waiting);
        return;
    }
    back.stands = Stands::Going;
    let at = back.at.clone();
    actor.model.known.came = None;
    have_go_back(actor, at, asked);
}

/// Undoes the last going back where no card offers it: a chat that went back
/// to before its first message has nothing a card could stand under.
fn undo_what_came(actor: &mut Running) {
    let busy = has_more_on_its_way(actor);
    let Some(came) = &mut actor.model.known.came else {
        return;
    };
    let Some(undo) = came.undo.clone() else {
        return;
    };
    if busy {
        came.hear(Stands::Refused(NotBack::Waiting));
        return;
    }
    came.undone = Some(Stands::Going);
    let at = came.at.clone();
    have_go_back(actor, at, GoBack::undoing(undo));
}

/// Whether something the person did before is still on its way.
fn has_more_on_its_way(actor: &Running) -> bool {
    !(actor.model.outbox.is_empty() && actor.model.unanswered.is_empty())
}

/// Asks the session for `asked`, which is about the message `at`. What came
/// of it is a message, and nothing else is sent until then.
fn have_go_back(actor: &mut Running, at: EntryId, asked: GoBack) {
    let session = session_of(actor);
    actor.model.outbox.hold(true);
    let opening = actor.model.known.opening;
    tell_the_front(actor, async move {
        let answer = match asked_of(session, asked, BACK_WAIT).await {
            Ok(went) => Some(went.result),
            Err(NoAnswer::Closed) => Some(Err(NotBack::Closing)),
            Err(why) => {
                tracing::warn!(%why, "it is not known what went back");
                None
            }
        };
        CameBack {
            opening,
            at,
            answer,
        }
    });
}

/// Whether the chat goes back, or is being opened again after that.
fn goes(actor: &Running) -> bool {
    let model = &actor.model;
    let going = |back: &Back| back.stands == Stands::Going;
    model.ended
        || model.known.again == Again::Opening
        || model.known.back.as_ref().is_some_and(going)
        || model.known.came.as_ref().is_some_and(Came::is_undoing)
}

/// Goes over to the chat as it is open now, if it was opened again.
fn turn_over(actor: &mut Running) {
    let Some(start) = start_of(actor) else {
        return;
    };
    let Standing { open, again } = start.standing.borrow().clone();
    let model = &mut actor.model;
    let failed = matches!(again, Again::Failed(_));
    model.known.again = again;
    if failed {
        // What waits here comes back to the person: the chat they had is
        // closed.
        model.ended = false;
        model.known.back = None;
    }
    if open.nth != model.known.opening {
        // Nobody would see what a model says about a turn of the last one.
        ask_no_model(model);
        let running = model.known.check.as_ref().map(|check| &check.running);
        let left_out = running.and_then(Followed::left_out);
        model.known.check = open.recording.checker().map(Checking::with);
        model.view = open.session.view();
        go_along(model, &open);
        model.look = Look::of(None, open.recording.is_kept());
        model.drawing = Drawing::default();
        model.known.opening = open.nth;
        model.known.typed_before = open.typing.before();
        model.known.saved = open.session.name().is_some();
        model.known.rows = Arc::default();
        model.known.records = None;
        model.known.back = None;
        model.open = Some(open);
        model.ended = false;
        model.printing = None;
        model.uncounted = None;
        model.settled = BTreeSet::new();
        model.closed = false;
        model.outbox.begin_anew();
        read_the_records(actor, None);
        if let Some(batch) = left_out {
            stop_runs(actor, batch);
        }
    }
    let holds = goes(actor);
    actor.model.outbox.hold(holds);
}

fn start_of(actor: &Running) -> Option<&Start> {
    actor.model.start.as_ref()
}

fn session_of(actor: &Running) -> Option<Session> {
    actor.model.open.as_ref().map(|open| open.session.clone())
}

/// Starts the task that says when the session has something new, and when
/// the chat has another session.
fn follow(actor: &Running) {
    let Some(mut standing) = start_of(actor).map(|start| start.standing.clone()) else {
        return;
    };
    let stopping = actor.model.stopping.clone();
    let front = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let following = async {
            loop {
                let mut view = standing.borrow_and_update().open.session.watch();
                front.send(Moved).await;
                let another = async {
                    while view.changed().await.is_ok() {
                        front.send(Moved).await;
                    }
                    // This session says nothing any more.
                    std::future::pending::<()>().await;
                };
                tokio::select! {
                    changed = standing.changed() => if changed.is_err() {
                        return;
                    },
                    () = another => {}
                }
            }
        };
        tokio::select! {
            biased;
            () = stopping.cancelled() => {}
            () = following => {}
        }
    }));
}

/// Messages for the session, from a front that has decided on them.
#[must_use]
struct Bundle {
    session: Option<Session>,
    /// Which opening of the chat the session has.
    opening: usize,
    from: ActorHandle,
    parcels: Vec<Parcel>,
    /// What is to be kept of what the person typed, and who keeps it.
    to_keep: Vec<(ActorHandle, ToKeep)>,
}

impl Bundle {
    /// Sends them in order. Their answers come to the front as messages.
    ///
    /// The one thing a handler of the front waits for. It waits while the
    /// session is started again, which needs nothing from the front.
    async fn go(self) {
        for (keeper, kept) in self.to_keep {
            kept.go(&keeper, &self.from).await;
        }
        if self.parcels.is_empty() {
            return;
        }
        let chat = match &self.session {
            Some(session) => session.running().await,
            None => None,
        };
        let Some(chat) = chat else {
            tracing::warn!("the chat is closed, and takes nothing any more");
            let lost = self.parcels.iter().filter_map(|parcel| match parcel {
                Parcel::Submit(submit) => Some(submit.row().clone()),
                _ => None,
            });
            let closed = IsClosed {
                opening: self.opening,
                lost: lost.collect(),
            };
            drop(self.from.send_after(closed, Duration::ZERO));
            return;
        };
        for parcel in self.parcels {
            let to = self.from.create_envelope(Some(chat.reply_address()));
            match parcel {
                Parcel::Submit(submit) => {
                    let row = submit.row().clone();
                    to.send(submit).await;
                    drop(self.from.send_after(IsDue { row }, ANSWER_WAIT));
                }
                Parcel::TakeBack(row) => to.send(TakeBack { row }).await,
                Parcel::SendNext => to.send(SendNext).await,
                Parcel::Pause => to.send(Pause).await,
                Parcel::Hold => to.send(Hold).await,
                Parcel::Resume => to.send(Resume).await,
                Parcel::TryAgain => to.send(TryAgain).await,
                Parcel::Stop(row) => to.send(Stop { row }).await,
                Parcel::Answer(answer) => to.send(answer).await,
                Parcel::AnswerAndAsk(answer) => {
                    // First what the chat is held to, so that no call of the
                    // plan runs in between.
                    to.send(GuardChat(Guard::EachChange)).await;
                    to.send(answer).await;
                }
                Parcel::Guard(guard) => to.send(GuardChat(guard)).await,
                Parcel::Judge(answer) => to.send(answer).await,
            }
        }
    }
}

fn bundle(actor: &mut Running, parcels: Vec<Parcel>) -> Bundle {
    Bundle {
        session: session_of(actor),
        opening: actor.model.known.opening,
        from: actor.handle().clone(),
        parcels,
        to_keep: std::mem::take(&mut actor.model.to_keep),
    }
}

/// What the person did, as messages for the session.
///
/// An answer and a stop are about what is on screen now, so they go at
/// once. The rest goes in the order it was done.
fn did(actor: &mut Running, intent: &Intent) -> Bundle {
    let goes_on = matches!(
        intent,
        Intent::Submit { .. }
            | Intent::SubmitWith { .. }
            | Intent::SendNext
            | Intent::Retry
            | Intent::GoAhead { .. }
    );
    if goes_on && !goes(actor) {
        put_away(actor);
    }
    let at_once = match intent {
        Intent::Submit { text } => {
            say(actor, Question::new(text.as_str()));
            None
        }
        Intent::SubmitWith { text, pictures } => {
            let said = Question::new(text.as_str());
            say(actor, said.with_images(pictures.clone()));
            None
        }
        Intent::TakeBack { id } => {
            Some(Parcel::TakeBack(id.clone())).and_then(|it| post(actor, it))
        }
        Intent::SendNext => post(actor, Parcel::SendNext),
        Intent::Pause => post(actor, Parcel::Pause),
        Intent::HandOver => {
            actor.model.leaving = true;
            post(actor, Parcel::Pause)
        }
        Intent::GoOn => {
            actor.model.leaving = false;
            post(actor, Parcel::Resume)
        }
        Intent::Hold => {
            actor.model.leaving = false;
            post(actor, Parcel::Hold);
            post(actor, Parcel::Resume)
        }
        Intent::Retry => post(actor, Parcel::TryAgain),
        Intent::AnswerWith { provider } => {
            if let Some(choice) = pick(actor, provider) {
                actor.model.outbox.post_errand(Errand::Choose(choice));
            }
            None
        }
        Intent::TakeOver { next } => {
            actor.model.known.takes_over = next.as_deref().cloned();
            None
        }
        Intent::Reason { effort } => {
            let errand = Errand::Choose(ConversationChoice::Effort(*effort));
            actor.model.outbox.post_errand(errand);
            None
        }
        Intent::Vary { temperature } => {
            let temperature = temperature.map(Finite::get);
            let errand = Errand::Choose(ConversationChoice::Temperature(temperature));
            actor.model.outbox.post_errand(errand);
            None
        }
        Intent::Guard { guard } => post(actor, Parcel::Guard(*guard)),
        Intent::GoAhead { asks } => {
            go_ahead(actor, *asks);
            None
        }
        Intent::Stop => what_runs(&actor.model.view).map(Parcel::Stop),
        Intent::Answer { approval, answer } => answered(actor, approval, answer),
        Intent::Judge { proposal, verdict } => judged(actor, proposal, verdict),
        Intent::Look { turn } => {
            if let Some(turn) = actor.model.look.go_to(turn.clone()) {
                read_the_records(actor, Some(turn));
            }
            None
        }
        Intent::Check { which } => {
            to_check(actor, which);
            None
        }
        Intent::ProposeCheck => {
            propose_a_check(actor);
            None
        }
        Intent::SkipCheck => {
            let check = actor.model.known.check.as_mut();
            if check.is_some_and(Checking::skip) {
                ask_no_model(&actor.model);
            }
            None
        }
        Intent::KeepCheck {
            turn,
            expect,
            earlier,
        } => {
            keep_as_a_case(actor, turn.clone(), Expect::clone(expect), *earlier);
            None
        }
        Intent::PlanRuns {
            times,
            compare,
            expect,
        } => {
            plan_runs(actor, *times, *compare, expect.as_deref().cloned());
            None
        }
        Intent::StartRuns { batch, agreed } => {
            start_runs(actor, batch, agreed);
            None
        }
        Intent::StopRuns => {
            let check = actor.model.known.check.as_mut();
            if let Some(batch) = check.and_then(|check| check.running.stop()) {
                stop_runs(actor, batch);
            }
            None
        }
        Intent::ReadTyped { of } => {
            read_typed(actor, of.clone());
            None
        }
        Intent::Written { unsent } => {
            // It changes nothing that is shown.
            is_written(&mut actor.model, unsent);
            return bundle(actor, Vec::new());
        }
        Intent::GoBack { .. }
        | Intent::PutBack { .. }
        | Intent::TakeTheChatBack
        | Intent::Undo
        | Intent::Stay
        | Intent::OpenAgain => {
            turn_back(actor, intent);
            None
        }
    };
    let mut on_its_way = send_on(actor);
    on_its_way.parcels.splice(0..0, at_once);
    publish(actor);
    on_its_way
}

/// What the person does about going back to an earlier message. Nothing,
/// while that is being done.
fn turn_back(actor: &mut Running, intent: &Intent) {
    if goes(actor) {
        return;
    }
    match intent {
        Intent::GoBack { at } => look_back(actor, at.clone()),
        Intent::PutBack { also, and_the_chat } => go_back(actor, |back, set_aside_as| {
            let Stands::Offered(offer) = &back.stands else {
                return None;
            };
            // A chat that is not saved is kept nowhere to go back in.
            let set_aside_as = match (and_the_chat, set_aside_as) {
                (true, Some(name)) => Some(name),
                (true, None) => return None,
                (false, _) => None,
            };
            offer.put_back(&back.at, also, set_aside_as)
        }),
        Intent::TakeTheChatBack => go_back(actor, |back, set_aside_as| {
            let offered = matches!(back.stands, Stands::Offered(_));
            let name = set_aside_as.filter(|_| offered)?;
            Some(GoBack::conversation(back.at.clone(), name))
        }),
        Intent::Undo => {
            let card = actor.model.known.back.as_ref().and_then(Back::undo);
            match card.cloned() {
                Some(undo) => go_back(actor, |_, _| Some(GoBack::undoing(undo))),
                None => undo_what_came(actor),
            }
        }
        Intent::OpenAgain => {
            open_again(actor);
        }
        _ => put_away(actor),
    }
}

/// Has what the person typed in the chats `of` read. It comes as a message.
fn read_typed(actor: &mut Running, of: Vec<ConversationId>) {
    actor.model.known.typed_elsewhere = None;
    actor.model.looks_for_typed = !of.is_empty();
    let open = actor.model.open.as_ref();
    if of.is_empty() {
        return;
    }
    let Some(keeper) = open.and_then(|open| open.typing.keeper().cloned()) else {
        // Nobody keeps any, so there is nothing to wait for.
        actor.model.known.typed_elsewhere = Some(Arc::default());
        publish(actor);
        return;
    };
    let front = actor.handle().clone();
    let asks = front.create_envelope(Some(keeper.reply_address()));
    let stopping = actor.model.stopping.clone();
    drop(front.tracker().spawn(async move {
        tokio::select! {
            biased;
            () = stopping.cancelled() => {}
            () = asks.send(ReadTyped::new(of)) => {}
        }
    }));
}

/// Takes away what is said of a going back that is over or was not picked.
fn put_away(actor: &mut Running) {
    actor.model.known.back = None;
    actor.model.known.came = None;
}

/// Puts `parcel` behind what the person did before. Nothing goes at once.
fn post(actor: &mut Running, parcel: Parcel) -> Option<Parcel> {
    actor.model.outbox.post(parcel);
    None
}

/// The person sent this. One that calls something by its name may start a
/// skill, and that may be one the engine has not seen yet.
fn say(actor: &mut Running, said: Question) {
    let has_skills = start_of(actor).is_some_and(|start| start.ai.skills().is_some());
    let goes = if has_skills && called(&said.text).is_some() {
        Item::First(Errand::Look(said))
    } else {
        on_its_way(actor, said)
    };
    actor.model.outbox.put(goes);
}

/// `said` with the skill it starts by its name, if it does. `None` when the
/// person has it back, because they have to be asked about that skill.
fn with_its_skill(actor: &mut Running, said: Question) -> Option<Question> {
    let read = start_of(actor).and_then(|start| start.ai.skills());
    let starts = read
        .as_deref()
        .and_then(|read| read.starts(&said.text, skills::is_command));
    match starts {
        Some(Starts::Skill(started)) => Some(said.with_skill(started)),
        // The model is given nothing of it before the person has read it.
        Some(Starts::Asks(theirs)) => {
            let why = NotSent::AsksFirst(Arc::from(theirs.skill.name()));
            hand_back(actor, EntryId::new(), said, why);
            None
        }
        _ => Some(said),
    }
}

/// What `said` is in the outbox. Only an `@` can name a picture.
fn on_its_way(actor: &mut Running, said: Question) -> Item {
    let reads = start_of(actor).is_some_and(|start| start.pictures.is_some());
    if reads && said.text.contains('@') {
        Item::First(Errand::Read(said))
    } else {
        Item::Ready(Parcel::Submit(submit(actor, said)))
    }
}

/// `said` as a message to the session, which answers that it has it. The
/// person gets it back if it does not. The pictures its text names are read
/// again when it is sent again.
fn submit(actor: &mut Running, said: Question) -> Submit {
    let returns = Question::new(Arc::clone(&said.text)).with_images(said.attached());
    let submit = Submit::new(said).printing_to(actor.handle(), ROOM);
    actor.model.unanswered.push((submit.row().clone(), returns));
    submit
}

/// The session has the messages that `is_there` says, so what the person
/// typed is to be kept.
fn were_taken(model: &mut Front, is_there: impl Fn(&EntryId, &View) -> bool) {
    let (taken, unanswered) = std::mem::take(&mut model.unanswered)
        .into_iter()
        .partition(|(row, _)| is_there(row, &model.view));
    model.unanswered = unanswered;
    let taken: Vec<(EntryId, Question)> = taken;
    if let Some(open) = &model.open {
        let typed = taken.iter().map(|(_, said)| open.typing.keeps(&said.text));
        model.to_keep.extend(typed.flatten());
    }
}

/// Whether something was said in the chat `view` is of.
fn has_begun(view: &View) -> bool {
    !view.rows.is_empty() || view.turn.is_some() || view.command.is_some()
}

/// Takes in what stands in the message box now, and has it kept.
fn is_written(model: &mut Front, unsent: &Unsent) {
    // Whoever shows the chat has what was kept before, and it can be large.
    model.known.unsent.here = None;
    if let Some(start) = &model.start {
        start.written.send_replace(Some(unsent.clone()));
    }
    keep_unsent(model);
}

/// Has everything kept that the person wrote in the chat and that was not
/// sent.
fn keep_unsent(model: &mut Front) {
    let keep = model.open.as_ref().zip(unsent(model));
    let keep = keep.and_then(|(open, unsent)| open.typing.keeps_unsent(model.has_begun, unsent));
    model.to_keep.extend(keep);
}

/// The same when other messages wait than before: also in a chat that goes on
/// without the person, where nobody else would say so.
fn keep_what_waits(model: &mut Front) {
    let waiting = model.view.queue.waiting().iter();
    let waits = Some(waiting.map(|message| message.id.clone()).collect());
    if waits != model.waited {
        model.waited = waits;
        if let Some(start) = &model.start {
            // From now on it is known what is kept, so it can go again.
            start.written.send_modify(|written| {
                written.get_or_insert_default();
            });
        }
        keep_unsent(model);
    }
}

/// What was not sent: the messages that wait, and then what stands in the
/// message box. `None` where nobody knows of any.
fn unsent(model: &Front) -> Option<Unsent> {
    let waiting = model.view.queue.waiting();
    let start = model.start.as_ref();
    let written = start.and_then(|start| start.written.borrow().clone());
    let known = written.is_some() || !waiting.is_empty();
    known.then(|| typed::with_waiting(waiting, written.unwrap_or_default()))
}

/// Once something was said in the chat, the words in its message box are its
/// conversation's.
fn begin(model: &mut Front) {
    if model.has_begun || !has_begun(&model.view) {
        return;
    }
    model.has_begun = true;
    if let Some(open) = &model.open {
        let begun = open.typing.has_begun(unsent(model));
        model.to_keep.extend(begun);
    }
}

/// The words in the message box go along with a chat that went back and is
/// `open` as another conversation now. The one before is a chat of its own,
/// in which nobody wrote them. Words this front does not know stay there.
fn go_along(model: &mut Front, open: &Open) {
    let unsent = unsent(model);
    if let (Some(last), Some(_)) = (&model.open, &unsent) {
        let nothing = Unsent::default();
        let empty = last.typing.keeps_unsent(model.has_begun, nothing);
        model.to_keep.extend(empty);
    }
    model.has_begun = has_begun(&model.view);
    model.known.unsent = open.typing.left_unsent().clone();
    model.known.unsent.here = None;
    let keep = unsent.and_then(|unsent| open.typing.keeps_unsent(model.has_begun, unsent));
    model.to_keep.extend(keep);
}

/// Gives the message `row` back to the person, unless the session has said
/// something about it.
fn give_back(actor: &mut Running, row: &EntryId, why: NotSent) {
    let unanswered = &mut actor.model.unanswered;
    let Some(at) = unanswered.iter().position(|(it, _)| it == row) else {
        return;
    };
    let (_, said) = unanswered.remove(at);
    hand_back(actor, row.clone(), said, why);
}

/// Puts a message where whoever shows the chat finds it to give it back.
fn hand_back(actor: &mut Running, id: EntryId, said: Question, why: NotSent) {
    let returned = Returned {
        id,
        text: said.text,
        pictures: said.images.to_vec(),
        why,
    };
    let known = &mut actor.model.known;
    known.returned = known.returned.iter().cloned().chain([returned]).collect();
}

/// What the person is told of a message the session refused. `None` for an
/// empty one, of which there is nothing to give back.
fn not_sent(why: &Refusal) -> Option<NotSent> {
    match why {
        Refusal::Empty => None,
        Refusal::Closing => Some(NotSent::Closed),
        Refusal::GoingBack => Some(NotSent::GoingBack),
        Refusal::Image(why) => Some(NotSent::Picture(Arc::clone(why))),
        _ => Some(NotSent::Refused),
    }
}

/// Whether `view` shows the message `row`: said, running as a command, or
/// waiting for its turn.
fn has(view: &View, row: &EntryId) -> bool {
    view.rows.iter().any(|it| it.id == *row)
        || view.command.as_ref().is_some_and(|it| it.row == *row)
        || view.queue.waiting().iter().any(|it| it.id == *row)
}

/// Has the model take over that waited until nothing runs, where the person
/// is not there to see to it. Should the chat not take it, what waits for it
/// is held for the person.
fn take_over(actor: &mut Running) {
    let is_done = goes_by_itself(&actor.model);
    let next = actor.model.known.takes_over.take_if(|_| is_done);
    if let Some(choice) = next.and_then(|next| pick(actor, &next.provider)) {
        let outbox = &mut actor.model.outbox;
        outbox.post_errand(Errand::Choose(choice));
        outbox.post(Parcel::Resume);
    }
}

/// Whether the model that waits can take over now without the person: what
/// they sent before they left is in the session's queue, which is paused, and
/// the last answer is over.
fn goes_by_itself(front: &Front) -> bool {
    let next = front.known.takes_over.as_ref();
    next.is_some_and(|next| next.by_itself)
        && what_runs(&front.view).is_none()
        && front.view.queue.is_paused()
        && front.outbox.is_empty()
        && front.unanswered.is_empty()
}

/// What of the outbox can go now. Has the errand run that keeps the rest
/// from going.
fn send_on(actor: &mut Running) -> Bundle {
    take_over(actor);
    let parcels = actor.model.outbox.ready();
    if let Some(errand) = actor.model.outbox.begin() {
        let files = start_of(actor).and_then(|start| start.pictures.clone());
        let ai = start_of(actor).map(|start| start.ai.clone());
        let session = session_of(actor);
        let front = actor.handle().clone();
        // Tracked, so stopping the front waits for it. Each errand ends by
        // itself.
        drop(actor.handle().tracker().spawn(async move {
            match errand {
                Errand::Look(said) => {
                    if let Some(ai) = ai {
                        skills::look(&ai).await;
                    }
                    front.send(HasLooked { said }).await;
                }
                Errand::Read(said) => {
                    let (said, attached) = match files {
                        Some(files) => files.prepare(&said).await,
                        None => {
                            let attached = Attached::unread(&said);
                            (said, attached)
                        }
                    };
                    front.send(Read { said, attached }).await;
                }
                Errand::Choose(choice) => {
                    let made = choose(session, choice).await;
                    front.send(Chosen { made }).await;
                }
            }
        }));
    }
    bundle(actor, parcels)
}

/// Why the session gave no answer.
#[derive(Debug)]
enum NoAnswer {
    /// It is closed. It was not asked.
    Closed,
    /// It was asked, and did not say in time.
    Asked(AskError),
}

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => out.write_str("the chat is closed"),
            Self::Asked(error) => error.fmt(out),
        }
    }
}

/// Asks the session, once it runs. Only tasks beside the front wait for
/// that.
async fn asked_of<R: Request>(
    session: Option<Session>,
    request: R,
    limit: Duration,
) -> Result<R::Response, NoAnswer> {
    let session = session.ok_or(NoAnswer::Closed)?;
    let chat = session.running().await.ok_or(NoAnswer::Closed)?;
    let answer = chat.ask_with_timeout(request, limit).await;
    answer.map_err(NoAnswer::Asked)
}

/// Has the session take `choice` for this chat, which keeps it, and says what
/// came of it.
/// `None` when it did not say.
async fn choose(session: Option<Session>, choice: ConversationChoice) -> Option<ChoiceMade> {
    let choose = ChooseForConversation::new(choice);
    let made = asked_of(session, choose, CHOICE_WAIT).await;
    match &made {
        Ok(ChoiceMade::UntilClosed { why: Some(why) }) => {
            tracing::warn!(%why, "a choice is not kept with the chat");
        }
        Err(error) => {
            tracing::warn!(%error, "it is not known whether the chat took a choice");
        }
        Ok(_) => {}
    }
    made.ok()
}

/// The choice that has `provider` answer from the next message on. The
/// engine has a model that joined before it says so, so a name the front does
/// not know is looked up in what the engine has now.
///
/// A name the engine does not have goes to the session all the same. It
/// refuses that, and holds the messages that were meant for it. `None` where
/// the engine has no provider at all.
fn pick(actor: &mut Running, provider: &str) -> Option<ConversationChoice> {
    if !actor.model.models.models.contains_key(provider) {
        know_the_models(actor);
    }
    let ai = &start_of(actor)?.ai;
    let info = ai.provider_info(provider).or_else(|| {
        let mut unknown = ai.providers().into_iter().next()?;
        provider.clone_into(&mut unknown.name);
        Some(unknown)
    })?;
    Some(ConversationChoice::provider(&info))
}

/// The row that runs, which is what a stop is for.
fn what_runs(view: &View) -> Option<EntryId> {
    let turn = view.turn.as_ref().map(|turn| turn.row.clone());
    turn.or_else(|| view.command.as_ref().map(|command| command.row.clone()))
}

/// The person agrees to the plan in the last answer: nothing is held back
/// for it any more, or each change is asked about, and the model hears it as
/// their next message.
///
/// The engine's newest view decides, not the one that is drawn. A second
/// press comes too late there, and does nothing.
fn go_ahead(actor: &mut Running, asks: bool) {
    let all_there = actor.model.outbox.is_empty() && actor.model.unanswered.is_empty();
    let there = session_of(actor).is_some_and(|session| session.view().plan_in_answer());
    if !(all_there && there) || goes(actor) {
        return;
    }
    let guard = Guard::after_a_yes(asks);
    actor.model.outbox.post(Parcel::Guard(guard));
    say(actor, Question::new(GO_AHEAD));
}

/// The person answered a question about a call. `None` when it is not open
/// any more, or was there too short a time to be read.
///
/// The desk takes keys and tokens out of what the person says with a no.
fn answered(actor: &mut Running, approval: &ApprovalId, answer: &Answer) -> Option<Parcel> {
    let now = start_of(actor)?.ai.now();
    let ticket = actor.model.drawing.ticket(approval, now)?;
    let mut asked = actor.model.view.asked_calls.iter();
    let asked = asked.find(|asked| asked.ticket == ticket)?;
    let tool: Arc<str> = Arc::from(asked.tool.as_str());
    // The window offers no "always" for a question that is put every time.
    // One that arrives anyway is a yes to this call alone.
    let once = asked.each_time;
    let said = match answer {
        Answer::YesAskingEach if *tool == *PRESENT_PLAN_TOOL => {
            let yes = AnswerCall::new(ticket, desk::Answer::Yes);
            return Some(Parcel::AnswerAndAsk(yes));
        }
        Answer::Yes | Answer::YesAskingEach => AnswerCall::new(ticket, desk::Answer::Yes),
        Answer::Always if once => AnswerCall::new(ticket, desk::Answer::Yes),
        Answer::Always => {
            Arc::make_mut(&mut actor.model.known.always).insert(tool);
            AnswerCall::new(ticket, desk::Answer::Always)
        }
        Answer::No => AnswerCall::new(ticket, desk::Answer::No),
        Answer::NoSaying(words) => AnswerCall::new(ticket, desk::Answer::No).saying(&**words),
    };
    Some(Parcel::Answer(said))
}

/// The person answered a proposal to change a setting.
fn judged(actor: &Running, id: &ProposalId, verdict: &Verdict) -> Option<Parcel> {
    let now = start_of(actor)?.ai.now();
    if !actor.model.drawing.takes(id, now) {
        return None;
    }
    let mut asked = actor.model.view.asked_settings.iter();
    let proposal = Proposal::of(asked.find(|asked| asked.id == *id)?)?;
    let answer = AnswerSetting::new(id.clone(), told(&proposal, verdict));
    Some(Parcel::Judge(match verdict {
        Verdict::NoSaying(words) => answer.saying(&**words),
        _ => answer,
    }))
}

/// What the engine is told when the person says `verdict`. An effort is
/// picked for a chat, and never saved from one.
const fn told(proposal: &Proposal, verdict: &Verdict) -> SettingAnswer {
    match (verdict, proposal.about) {
        (Verdict::No | Verdict::NoSaying(_), _) => SettingAnswer::No,
        (Verdict::Save, About::Temperature) if proposal.can_save => SettingAnswer::AsDefault,
        (Verdict::ForNow | Verdict::Save, _) => SettingAnswer::ForChat,
    }
}

/// Takes in the session's newest view and shows it.
fn take_in(actor: &mut Running) -> Bundle {
    turn_over(actor);
    let Some(view) = session_of(actor).map(|session| session.view()) else {
        return bundle(actor, Vec::new());
    };
    if let Some(start) = start_of(actor) {
        start.sees.send_replace(view.clone());
    }
    let before = std::mem::replace(&mut actor.model.view, view);
    // An answer is lost with the session that would have given it, when its
    // supervisor starts another. Seeing the message is as good.
    let model = &mut actor.model;
    were_taken(model, |row, view| has(view, row));
    begin(model);
    keep_what_waits(model);
    let row = |view: &View| view.turn.as_ref().map(|turn| turn.row.clone());
    if row(&actor.model.view).is_some() && row(&actor.model.view) != row(&before) {
        // What was said of the last turn's record is not about this one.
        actor.model.known.records = None;
    }
    let last = actor.model.view.last_turn.clone();
    if let Some(last) = last
        && !before
            .last_turn
            .as_ref()
            .is_some_and(|it| Arc::ptr_eq(it, &last))
    {
        ended(actor, &last);
    }
    let why = actor.model.view.unsaved.why.clone();
    if let Some(why) = why.filter(|why| before.unsaved.why.as_ref() != Some(why)) {
        tell_the_library(actor, |chat| async move { chat.was_not_saved(why).await });
    }
    if last_saved(&actor.model.view) != last_saved(&before) {
        tell_the_library(actor, |chat| async move { chat.was_saved().await });
    }
    find_the_row(actor);
    hand_over_output(&mut actor.model);
    keep_time(actor);
    let known = &actor.model.known;
    let asked = &actor.model.view.asked_calls;
    let told = told_before(asked, &known.always);
    let news: Vec<_> = told
        .iter()
        .filter(|ticket| !actor.model.settled.contains(ticket))
        .map(|ticket| Parcel::Answer(AnswerCall::new(*ticket, desk::Answer::Always)))
        .collect();
    actor.model.settled = told;
    let mut on_its_way = send_on(actor);
    on_its_way.parcels.splice(0..0, news);
    publish(actor);
    on_its_way
}

/// Tells the list of chats something of this one, if it is saved at all.
///
/// The list shows when each chat was last used and what it is called once
/// something was said in it, and it says why something is not saved. The
/// session tries that again with the next turn.
fn tell_the_library<F>(actor: &Running, tell: impl FnOnce(OpenChat) -> F)
where
    F: Future<Output = ()> + Send + 'static,
{
    if let Some(chat) = start_of(actor).and_then(|start| start.chat.clone()) {
        drop(actor.handle().tracker().spawn(tell(chat)));
    }
}

/// The last turn or command that ended and is saved, by its row.
fn last_saved(view: &View) -> Option<&EntryId> {
    let ended = |what: &What| matches!(what, What::Answer(_) | What::Command(_));
    let mut rows = view.rows.iter().rev();
    let saved = rows.find(|row| ended(&row.what) && !view.unsaved.rows.contains(&row.id));
    saved.map(|row| &row.id)
}

/// The questions the person has answered already, with an "always" that the
/// desk does not know of: they gave it in the engine before this one. None
/// answers a question that the person is asked every time.
fn told_before(asked: &[AskedCall], always: &BTreeSet<Arc<str>>) -> BTreeSet<u64> {
    asked
        .iter()
        .filter(|asked| !asked.each_time)
        .filter(|asked| always.contains(asked.tool.as_str()))
        .map(|asked| asked.ticket)
        .collect()
}

/// A turn is over: takes in what it leaves beside its answer.
fn ended(actor: &mut Running, last: &EndedTurn) {
    let remembers = start_of(actor).is_some_and(|start| start.remembers);
    let mut of_row = OfRow::default();
    if let Ok(response) = &last.result {
        of_row.unchanged = remembers && claims_a_change_it_did_not_make(response);
        let left_out = response.images_left_out.as_ref();
        of_row.unseen = left_out.and_then(Unseen::of).map(Arc::new);
    }
    of_row.news_of_stand_ins = last.news_of_stand_ins.clone().into();
    let sent = match &last.record {
        Some(Ok(recorded)) => {
            let had_stand_in = had_stand_in(&actor.model.view.rows, &last.row);
            let made_with = records::news_of_setup(
                recorded.earlier_setup.as_ref(),
                &recorded.receipt,
                had_stand_in,
                &last.news_of_stand_ins,
            );
            of_row.made_with = made_with.map(Arc::new);
            Some(Arc::new(ContextAt::of(&last.turn, &recorded.record)))
        }
        Some(Err(why)) => {
            tracing::warn!(%why, "what the model was sent is not known");
            None
        }
        None => None,
    };
    if of_row != OfRow::default() {
        let rows = Arc::make_mut(&mut actor.model.known.rows);
        rows.insert(last.row.clone(), of_row);
    }
    actor.model.look.ended(sent);
    if last.record.is_some() {
        hear_of_the_record(actor, last.turn.clone());
    } else {
        actor.model.known.records = not_kept(&actor.model.view.went_without);
    }
    if start_of(actor).is_some_and(|start| start.books.is_some()) {
        actor.model.uncounted = Some(last.turn.clone());
        count(actor, Some(last.turn.clone()));
    }
}

/// Whether another provider answered in the place of the one that was asked,
/// in the answer `row` or in the one before it.
fn had_stand_in(rows: &[Row], row: &EntryId) -> bool {
    let answers = rows.iter().rev().skip_while(|it| it.id != *row);
    answers
        .filter_map(|row| match &row.what {
            What::Answer(answer) => Some(answer),
            _ => None,
        })
        .take(2)
        .any(|answer| answer.stand_in.is_some())
}

/// Why a turn has no record, where it should have one.
fn not_kept(without: &[Without]) -> Option<News> {
    without.iter().find_map(|without| match without {
        Without::Record(why) => Some(News::NotKept(Arc::clone(why))),
        _ => None,
    })
}

/// Notes which row the command that prints will be. The session has said so
/// by the time it runs. A quick command can be over by the time this front
/// hears of it, and is a row already.
fn find_the_row(actor: &mut Running) {
    let missing = |printing: &&mut Printing| printing.row.is_none();
    let Some(printing) = actor.model.printing.as_mut().filter(missing) else {
        return;
    };
    let view = actor.model.open.as_ref().map(|open| open.session.view());
    printing.row =
        view.and_then(|view| drawing::row_of(&view, &printing.command, &actor.model.known.rows));
}

/// Gives the row of a command that is over what it printed.
///
/// The session hears of the end before this front does, so its row can come
/// first. Everything the command printed is here by then.
fn hand_over_output(model: &mut Front) {
    let rows = &model.view.rows;
    let is_there = |it: &mut Printing| rows.iter().any(|row| Some(&row.id) == it.row.as_ref());
    let over = model.printing.take_if(is_there);
    keep_output(&mut model.known, over);
}

/// Keeps what a command printed with its row.
fn keep_output(known: &mut Known, over: Option<Printing>) {
    let Some(Printing {
        row: Some(row),
        output,
        ..
    }) = over
    else {
        return;
    };
    let rows = Arc::make_mut(&mut known.rows);
    rows.entry(row).or_default().output = Some(output);
}

/// Has the clock run while there is something to time.
fn keep_time(actor: &mut Running) {
    let runs = what_runs(&actor.model.view).is_some();
    if runs && actor.model.clock.is_none() {
        actor.model.clock = Interval::new(TICK)
            .map(|every| actor.handle().send_every(Tick, every, Cadence::FixedRate));
    } else if !runs && let Some(clock) = actor.model.clock.take() {
        clock.cancel();
    }
}

/// Shows the window the chat as it stands. A turn that has just ended waits
/// for its count.
fn publish(actor: &mut Running) {
    let model = &mut actor.model;
    let (Some(start), Some(feed)) = (&model.start, &model.feed) else {
        return;
    };
    let all_there = model.outbox.is_empty() && model.unanswered.is_empty();
    model.known.on_its_way = !all_there;
    if model.uncounted.is_some() {
        // Whoever waits for it has nothing to do with the count.
        feed.send_if_modified(|shown| {
            std::mem::replace(&mut shown.on_its_way, !all_there) == all_there
        });
        return;
    }
    let default = start.ai.default_provider_name();
    model.known.answers = answers(&model.view.settings, default, &model.models);
    model.known.context = model.look.last().cloned();
    model.known.sent = model.look.shown();
    model.known.printed = model.printing.as_ref().and_then(|printing| {
        Some(Printed {
            row: printing.row.clone()?,
            output: printing.output.clone(),
            partial: printing.partial.clone(),
        })
    });
    // Nobody is asked what they have answered already.
    let asked = model.view.asked_calls.iter().cloned();
    let (answered, open): (Vec<_>, Vec<_>) =
        asked.partition(|asked| model.settled.contains(&asked.ticket));
    let mut view = model.view.clone();
    view.asked_calls = open.into();
    model.known.answered = answered.into();
    let mut drawn = model.drawing.draw(&view, &model.known, start.ai.now());
    // Everything the person sent before they left is in the queue now.
    if model.leaving && all_there && (drawn.queue.is_paused() || model.closed) {
        drawn.queue.hand_over();
    }
    feed.send_replace(drawn);
}

/// What answers the next message.
fn answers(settings: &ChatSettings, default: &str, models: &roster::Known) -> Answers {
    let provider = match &settings.provider {
        OpensOn::Chosen(provider) => provider,
        _ => default,
    };
    Answers {
        provider: Arc::from(provider),
        model: Arc::from(models.models.get(provider).map_or("", String::as_str)),
        effort: effort_of(settings),
        temperature: settings.own.sampling().temperature.and_then(Finite::new),
    }
}

/// The effort the person picked for this chat, if they picked one.
fn effort_of(settings: &ChatSettings) -> Effort {
    settings.own.sampling().reasoning_effort
}

/// What happens to a call that can change something is another thing now.
/// Every "always" ends with that, so that going back to asking asks again.
/// A question that is on screen stays for the person.
fn rule(actor: &mut Running, ruled: Changes) {
    let by_list = start_of(actor).is_some_and(|start| start.by_list);
    let known = &mut actor.model.known;
    let now = known.changes.map(|_| ruled.with_list(by_list));
    if now != known.changes {
        known.changes = now;
        known.always = Arc::default();
        publish(actor);
    }
}

/// What a change to the engine's settings does to the window's rule about
/// calls that can change something. `None` when the change is to other
/// settings. Whatever the new value is, the window asks, unless it is
/// `deny`.
#[must_use]
pub fn ruled_by(changes: &[(String, Option<String>)]) -> Option<Changes> {
    changes
        .iter()
        .rfind(|(key, _)| key == APPROVAL)
        .map(|(_, written)| Changes::ruled(written.as_deref()))
}

/// The same from the keeper's list: what it holds for the rule, where it
/// holds anything. A list that has nothing for it leaves the rule the
/// engine was started with.
#[must_use]
pub fn ruled_in(entries: &[SettingEntry]) -> Option<Changes> {
    let held = entries
        .iter()
        .find(|entry| entry.key.join(".") == APPROVAL)?
        .value
        .as_ref()?
        .to_string();
    Some(Changes::ruled(Some(&held)))
}

/// Whether a change to the engine's settings changed a cap. The engine
/// follows such a change itself. The app reads the count again, so that
/// what stands under the message box is the cap the next request meets.
#[must_use]
pub fn recapped(changes: &[(String, Option<String>)]) -> bool {
    changes.iter().any(|(key, _)| key.starts_with("budget."))
}

/// Has the count read again, for settings that changed.
fn count_again(actor: &Running) {
    count(actor, None);
}

/// Starts a task that asks the engine where its count stands and tells the
/// front, which hears back also when the engine does not say. The engine's accountant hears of a change before the question
/// reaches it: the task asks the broker first, which has handed the change
/// on by the time it answers.
fn count(actor: &Running, after: Option<TurnId>) {
    let Some(books) = start_of(actor).and_then(|start| start.books.clone()) else {
        return;
    };
    let front = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let counted = books.count().await;
        front.send(Recounted { counted, after }).await;
    }));
}

/// Asks the engine which models it has now.
fn know_the_models(actor: &mut Running) {
    if let Some(models) = start_of(actor).map(|start| start.roster.known()) {
        actor.model.models = models;
        price_again(actor);
    }
}

/// Takes in which providers have no price now, and has the count made again
/// with the prices there are.
fn price_again(actor: &mut Running) {
    let models = &actor.model.models;
    if let Some(unpriced) = start_of(actor).map(|start| start.roster.unpriced(models)) {
        actor.model.known.unpriced = unpriced;
    }
    count_again(actor);
}

/// Has the record of `turn`, or the last one, read. Nothing happens in a
/// chat whose turns leave none.
fn read_the_records(actor: &Running, turn: Option<TurnId>) {
    let Some(recording) = kept_records(actor) else {
        return;
    };
    let front = actor.handle().clone();
    // Tracked, so stopping the front waits for it, and the chat is let go
    // of after that. Each step of it ends by itself.
    drop(actor.handle().tracker().spawn(async move {
        let answer = recording.read(turn.clone()).await;
        let asked = turn;
        front.send(FromTheRecords { asked, answer }).await;
    }));
}

/// Has the front told where the record of `turn` is, once it is on the disk,
/// and what the person should know of it.
fn hear_of_the_record(actor: &Running, turn: TurnId) {
    let Some(recording) = kept_records(actor) else {
        return;
    };
    let front = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        if let Some(written) = recording.written(turn.clone()).await {
            front.send(IsWritten { turn, written }).await;
        }
    }));
}

fn kept_records(actor: &Running) -> Option<Recording> {
    let open = actor.model.open.as_ref()?;
    open.recording.is_kept().then(|| open.recording.clone())
}

#[cfg(test)]
mod tests {
    use acton_ai::input::Waiting;
    use acton_ai::session::row::{Answer, Command, Printed, Row, RowId};
    use acton_ai::shell::Ending;

    use super::*;
    use crate::hard_end::cut_off;

    #[tokio::test(flavor = "multi_thread")]
    async fn what_the_front_has_run_hears_of_it_when_the_front_is_cut_off() -> anyhow::Result<()> {
        let mut app = ActonApp::launch_async().await;
        let mut stopping = CancellationToken::new();

        cut_off::<Front>(&mut app, |front| stopping = front.stopping.clone()).await?;

        assert!(stopping.is_cancelled());
        app.shutdown_all().await
    }

    fn unsaved(view: &View, rows: &[RowId]) -> View {
        let mut view = view.clone();
        view.unsaved.rows = Arc::from(rows);
        view
    }

    #[test]
    fn what_was_saved_last_is_a_turn_or_a_command_the_store_has() {
        let rows = [
            Row::new(What::Question(Question::new("one"))),
            Row::new(What::Answer(Arc::new(Answer::default()))),
            Row::new(What::Command(Command::new(
                "true",
                Printed::default(),
                Ending::Exited(Some(0)),
            ))),
            Row::new(What::Question(Question::new("two"))),
        ];
        let (answer, command) = (rows[1].id.clone(), rows[2].id.clone());
        let mut view = View::default();
        assert_eq!(last_saved(&view), None);
        view.rows = Arc::from(rows);

        // A question alone is not a sign that something was saved.
        assert_eq!(last_saved(&view), Some(&command));
        let waits = unsaved(&view, std::slice::from_ref(&command));
        assert_eq!(last_saved(&waits), Some(&answer));
        assert_eq!(last_saved(&unsaved(&view, &[answer, command])), None);
    }

    #[test]
    fn a_message_the_chat_refuses_goes_back_to_the_person_with_the_reason() {
        let why: Arc<str> = Arc::from("too large");
        let picture = not_sent(&Refusal::Image(Arc::clone(&why)));
        assert_eq!(picture, Some(NotSent::Picture(why)));
        assert_eq!(not_sent(&Refusal::GoingBack), Some(NotSent::GoingBack));
        assert_eq!(not_sent(&Refusal::Closing), Some(NotSent::Closed));
        assert_eq!(not_sent(&Refusal::Empty), None);
    }

    #[test]
    fn a_message_the_view_shows_needs_no_answer() {
        let mut view = View::default();
        let said = Row::new(What::Question(Question::new("one")));
        let (said_as, waits_as) = (said.id.clone(), RowId::new());
        assert!(!has(&view, &said_as) && !has(&view, &waits_as));
        view.rows = Arc::from([said]);
        let later = Waiting::new(waits_as.clone(), Arc::from("two"));
        view.queue.push(later);
        assert!(has(&view, &said_as) && has(&view, &waits_as));
        assert!(!has(&view, &RowId::new()));
    }
}
