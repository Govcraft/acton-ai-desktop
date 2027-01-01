//! What the window draws, made from the engine's own view of an open chat.
//!
//! The engine's chat session ([`acton_ai::session`]) publishes a [`View`]:
//! a whole snapshot, with no sentence for a screen in it. A [`ChatView`] is
//! what this app's front ends draw. [`Drawing::draw`] makes the second out
//! of the first and of what the app knows besides ([`Known`]).
//!
//! No actor and no clock is known here. The time comes in with the view, so
//! a test can say what it is. A [`Drawing`] belongs to whoever publishes the
//! chat to the window. It keeps three things between two views:
//!
//! - since when each question has been open, because an answer to one that
//!   has only just appeared does not count;
//! - what was seen of a turn while it ran and is gone from the view once it
//!   is over, such as the fact a call was about;
//! - what it made last, so that a piece of an answer that arrives does not
//!   make every finished row anew.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::clock::EventTime;
use acton_ai::config::tool::ProposeSetting;
use acton_ai::llm::StoodIn;
use acton_ai::prelude::ActonAIError;
use acton_ai::projects::work::TasksReported;
use acton_ai::record::{ContextAt, SetupNews};
use acton_ai::session::asked::AskedCall;
use acton_ai::session::note::{self, AgentCall, Cost, Dollars, Tool};
use acton_ai::session::row::{self, Added, Answer, AskedBy, Question, What};
use acton_ai::session::view::{self, RunningCommand, RunningTurn, View, Without};
use acton_ai::skills::SkillsTold;
use acton_ai::types::ProposalId;
use serde_json::Value;

use super::back::{Back, Came};
use super::checking::Checking;
use super::look::WasSent;
use super::noted::{CUT_SHORT, agents_call, receipt, restored_call, within};
use super::proposal::Proposal;
use super::state::{
    Answers, ChatView, Ending, EntryId, LiveView, NotTaken, OPENS_AFTER, Returned, Role, Row,
    RunningView, Said, Step, TakesOver, WentWithout,
};
use super::tools::{ApprovalId, Consent, Progress, Shortened, ToolCall};
use crate::caps::Caps;
use crate::memory::{Beside, Checked, InQuestion, lifted_fact};
use crate::mention::{Attached, Unseen};
use crate::opening::Again;
use crate::own_command::{Line, Output, Ran};
use crate::records::News;
use crate::trust::Changes;
use crate::typed::{Elsewhere, LeftUnsent};

/// What the app knows of an open chat that the engine's view of it does not
/// say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    /// What there is to say of single rows, by their names. Whoever changes
    /// it makes a new one.
    pub rows: Arc<HashMap<EntryId, OfRow>>,
    /// What the command that runs has printed. The engine sends that only
    /// to whoever started it.
    pub printed: Option<Printed>,
    /// See [`ChatView::returned`].
    pub returned: Arc<[Returned]>,
    /// See [`ChatView::not_taken`].
    pub not_taken: Option<NotTaken>,
    /// What answers the next message.
    pub answers: Answers,
    /// See [`ChatView::caps`].
    pub caps: Arc<Caps>,
    /// See [`ChatView::spend`].
    pub spend: Option<Dollars>,
    /// See [`ChatView::unpriced`].
    pub unpriced: Arc<[String]>,
    /// See [`ChatView::changes`].
    pub changes: Option<Changes>,
    /// See [`ChatView::context`].
    pub context: Option<Arc<ContextAt>>,
    /// See [`ChatView::sent`].
    pub sent: Option<WasSent>,
    /// See [`ChatView::records`].
    pub records: Option<News>,
    /// See [`ChatView::goes_back`].
    pub goes_back: bool,
    /// See [`ChatView::saved`].
    pub saved: bool,
    /// See [`ChatView::back`].
    pub back: Option<Back>,
    /// See [`ChatView::came`].
    pub came: Option<Came>,
    /// See [`ChatView::opening`].
    pub opening: usize,
    /// See [`ChatView::again`].
    pub again: Again,
    /// See [`ChatView::not_held`].
    pub not_held: usize,
    /// See [`ChatView::always`].
    pub always: Arc<BTreeSet<Arc<str>>>,
    /// The questions that were answered for the person, by an "always" they
    /// gave before, and that the engine still has as open.
    pub answered: Arc<[AskedCall]>,
    /// See [`ChatView::typed_before`].
    pub typed_before: Arc<[Arc<str>]>,
    /// See [`ChatView::typed_elsewhere`].
    pub typed_elsewhere: Option<Elsewhere>,
    /// See [`ChatView::unsent`].
    pub unsent: LeftUnsent,
    /// See [`ChatView::check`].
    pub check: Option<Checking>,
    /// See [`ChatView::on_its_way`].
    pub on_its_way: bool,
    /// See [`ChatView::takes_over`].
    pub takes_over: Option<TakesOver>,
}

/// What there is to say of one row that the engine's row does not hold.
/// None of it is saved with the chat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfRow {
    /// Of a question: the pictures that went with it, and the ones that did
    /// not. The engine's row has only the ones that went.
    pub attached: Option<Attached>,
    /// Of an answer: the pictures the model was not shown.
    pub unseen: Option<Arc<Unseen>>,
    /// Of an answer: whether it speaks of a change to the project's memory
    /// that its turn did not make.
    pub unchanged: bool,
    /// Of an answer: how its turn was asked, where there is something to
    /// say about it.
    pub made_with: Option<Arc<SetupNews>>,
    /// Of an answer: who answered instead of a provider that did not, as
    /// far as that is news.
    pub news_of_stand_ins: Arc<[StoodIn]>,
    /// Of a command: what it printed, as it was shown. The engine's row has
    /// what the model reads of it, which can be less and has no looks.
    pub output: Option<Output>,
}

impl OfRow {
    /// The same, read back from the row it was drawn on. `None` for a row
    /// that shows nothing the engine's row does not hold, as far as that can
    /// be told.
    #[must_use]
    pub fn of(row: &Row) -> Option<Self> {
        let found = Self {
            attached: (row.attached != Attached::default()).then(|| row.attached.clone()),
            unseen: row.unseen.clone(),
            unchanged: row.memory.unchanged,
            made_with: row.made_with.clone(),
            news_of_stand_ins: Arc::clone(&row.news_of_stand_ins),
            output: row.ran.as_ref().map(|ran| ran.output.clone()),
        };
        (found != Self::default()).then_some(found)
    }
}

/// What a command that runs has printed so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Printed {
    /// The row the command will be.
    pub row: EntryId,
    /// The lines it finished.
    pub output: Output,
    /// The line it is still writing, if there is anything on it.
    pub partial: Option<Arc<Line>>,
}

/// The row of `command`, which the person just started: the one that runs, or
/// else the last one that is over and that nobody noted any output of.
#[must_use]
pub fn row_of(view: &View, command: &str, rows: &HashMap<EntryId, OfRow>) -> Option<EntryId> {
    let runs = view.command.as_ref();
    if let Some(runs) = runs.filter(|runs| &*runs.command == command) {
        return Some(runs.row.clone());
    }
    let noted = |row: &EntryId| rows.get(row).is_some_and(|of| of.output.is_some());
    let over = view.rows.iter().rev().find(|row| {
        matches!(&row.what, What::Command(over) if &*over.command == command) && !noted(&row.id)
    });
    over.map(|row| row.id.clone())
}

/// A question about a call, for as long as it is open.
#[derive(Clone, Debug)]
struct Open {
    ticket: u64,
    /// The name it goes by in the window.
    approval: ApprovalId,
    /// Never later than the time it is drawn at: a clock that is set back
    /// must not keep a question from being answered.
    since: EventTime,
    /// What the call will run with, without what the engine added.
    arguments: Arc<Value>,
    fact: Option<Arc<InQuestion>>,
}

/// What was seen of a turn while it ran, for the answer it leaves.
#[derive(Clone, Debug, Default, PartialEq)]
struct Noticed {
    /// The facts its calls were about, by the call's place among them.
    facts: BTreeMap<usize, Arc<InQuestion>>,
    /// What was found of the project's memory before the question.
    checked: Option<Checked>,
    /// Which skills changed before the question, as the model was told it.
    skills: Option<Arc<SkillsTold>>,
    /// What became of tasks, as a project's coordinator was told it.
    tasks: Option<Arc<TasksReported>>,
    /// What else the question went without.
    without: Arc<[WentWithout]>,
}

/// The finished rows, and what they were made from.
#[derive(Clone, Debug)]
struct Settled {
    rows: Arc<[row::Row]>,
    known: Arc<HashMap<EntryId, OfRow>>,
    drawn: Arc<[Row]>,
}

/// Draws one open chat, view after view.
#[derive(Clone, Debug, Default)]
pub struct Drawing {
    open: Vec<Open>,
    /// The proposal that is up, and since when.
    proposed: Option<(ProposalId, EventTime)>,
    noticed: HashMap<EntryId, Noticed>,
    /// The rows with news of the project's memory, of the skills or of tasks
    /// that were taken in.
    heard: HashSet<EntryId>,
    /// What the last question went without, as the engine listed it.
    without: Arc<[Without]>,
    /// Whether the chat was drawn before.
    started: bool,
    /// `None` when something was noticed that changes them.
    settled: Option<Settled>,
    /// The calls of the turn that runs, each with what it was made from.
    calls: Vec<(Arc<Tool>, ToolCall)>,
}

/// The rows of a chat as it is read from the store, before any view of it:
/// what its window shows first.
#[must_use]
pub fn finished(said: &Arc<[row::Row]>) -> Arc<[Row]> {
    let mut view = View::default();
    view.rows = Arc::clone(said);
    let mut drawing = Drawing::default();
    drawing.notice_news(&view);
    drawing.settled(&view.rows, &Known::default().rows)
}

impl Drawing {
    /// One that goes on from rows another drew, with what that one noticed
    /// of them while their turns ran.
    #[must_use]
    pub fn after(rows: &[Row]) -> Self {
        let noticed = rows
            .iter()
            .filter_map(|row| {
                let calls = row.tools.iter().enumerate();
                let facts: BTreeMap<_, _> = calls
                    .filter_map(|(place, call)| Some((place, call.fact.clone()?)))
                    .collect();
                let noticed = Noticed {
                    facts,
                    checked: row.memory.checked.clone(),
                    skills: row.skills.clone(),
                    tasks: row.tasks.clone(),
                    without: Arc::clone(&row.without),
                };
                (noticed != Noticed::default()).then(|| (row.id.clone(), noticed))
            })
            .collect();
        Self {
            noticed,
            ..Self::default()
        }
    }

    /// The chat as the window should show it at `now`.
    pub fn draw(&mut self, view: &View, known: &Known, now: EventTime) -> ChatView {
        self.notice(view, now);
        if view.turn.is_none() {
            self.calls.clear();
        }
        ChatView {
            settled: self.settled(&view.rows, &known.rows),
            live: view
                .turn
                .as_ref()
                .map(|turn| self.live(turn, view, known, now)),
            running: view
                .command
                .as_ref()
                .map(|command| running(command, known.printed.as_ref(), now)),
            alone: self.alone(view, now),
            queue: view.queue.clone(),
            choosing: view.settings.choosing,
            not_made: view.settings.not_made.clone(),
            not_taken: known.not_taken.clone(),
            returned: Arc::clone(&known.returned),
            answers: known.answers.clone(),
            settings: view.settings.clone(),
            caps: Arc::clone(&known.caps),
            spend: known.spend,
            unpriced: Arc::clone(&known.unpriced),
            remedies: failure(view).map_or_else(Arc::default, |why| why.remedies().into()),
            sent_nothing: failure(view).is_some_and(ActonAIError::sent_nothing),
            stand_in: view.stand_in.clone(),
            changes: known.changes,
            context: known.context.clone(),
            sent: known.sent.clone(),
            room: view.room,
            records: known.records.clone(),
            goes_back: known.goes_back,
            saved: known.saved,
            back: known.back.clone(),
            came: known.came.clone(),
            opening: known.opening,
            again: known.again.clone(),
            told: was_told(&view.rows),
            leaving: view.leaving(),
            guard: view.guard,
            plan_in_answer: view.plan_in_answer(),
            not_held: known.not_held,
            always: Arc::clone(&known.always),
            typed_before: Arc::clone(&known.typed_before),
            typed_elsewhere: known.typed_elsewhere.clone(),
            unsent: known.unsent.clone(),
            check: known.check.clone(),
            on_its_way: known.on_its_way,
            takes_over: known.takes_over.clone(),
            others_at_work: Arc::clone(&view.others_at_work),
        }
    }

    /// The engine's name for the question `approval`, when an answer to it
    /// counts at `now`. `None` for one that is not open any more, and for
    /// one nobody has had the time to read.
    #[must_use]
    pub fn ticket(&self, approval: &ApprovalId, now: EventTime) -> Option<u64> {
        self.open
            .iter()
            .find(|open| open.approval == *approval && has_been_read(open.since, now))
            .map(|open| open.ticket)
    }

    /// Whether an answer to the proposal `id` counts at `now`.
    #[must_use]
    pub fn takes(&self, id: &ProposalId, now: EventTime) -> bool {
        matches!(&self.proposed, Some((up, since)) if up == id && has_been_read(*since, now))
    }

    /// Takes in what a later view may not say any more.
    fn notice(&mut self, view: &View, now: EventTime) {
        self.open.retain(|open| {
            view.asked_calls
                .iter()
                .any(|call| call.ticket == open.ticket)
        });
        for open in &mut self.open {
            open.since = open.since.min(now);
        }
        for asked in &*view.asked_calls {
            if self.open_as(asked.ticket).is_none() {
                self.open.push(Open::new(asked, now));
            }
            // The question can come before its turn tells of the call.
            if let Some(turn) = &view.turn {
                self.notice_fact(asked, turn);
            }
        }

        let up = proposal_of(&view.asked_settings);
        self.put_up(up.map(|proposal| proposal.id), now);
        self.notice_news(view);
        self.started = true;
    }

    /// Takes in which proposal is up at `now`.
    fn put_up(&mut self, up: Option<ProposalId>, now: EventTime) {
        let since = match &self.proposed {
            Some((before, since)) if Some(before) == up.as_ref() => (*since).min(now),
            _ => now,
        };
        self.proposed = up.map(|id| (id, since));
    }

    /// Takes in what changed in the project's memory and of the skills before
    /// a question, each piece of news once, for the answer that was given
    /// after it, and what the question went without.
    fn notice_news(&mut self, view: &View) {
        let turn = view.turn.as_ref().map(|turn| &turn.row);
        for (at, row) in view.rows.iter().enumerate() {
            if !is_news(row) {
                continue;
            }
            if self.heard.contains(&row.id) {
                continue;
            }
            // News that comes while the chat is open is for the turn that
            // runs. Before another try at a question it stands before the
            // earlier tries too.
            let after = view.rows[at..].iter().find(|row| is_answer(row));
            let after = after.map(|row| &row.id);
            let answer = if self.started {
                turn.or(after)
            } else {
                after.or(turn)
            };
            if let Some(answer) = answer {
                self.heard.insert(row.id.clone());
                let noticed = self.noticed.entry(answer.clone()).or_default();
                match &row.what {
                    What::MemoryChanged(changes) => {
                        noticed.checked = Some(Checked::from(changes));
                    }
                    What::SkillsChanged(changes) => {
                        noticed.skills = Some(Arc::new(changes.clone()));
                    }
                    What::Reported(reported) => {
                        noticed.tasks = Some(Arc::new(reported.clone()));
                    }
                    _ => {}
                }
                self.settled = None;
            }
        }

        // The engine keeps the list until the next question has one of its
        // own, so only a new list is about the turn at hand.
        if Arc::ptr_eq(&self.without, &view.went_without) {
            return;
        }
        self.without = Arc::clone(&view.went_without);
        if self.without.is_empty() {
            return;
        }
        // The turn can be over before the first view of it is drawn.
        let last = view.rows.iter().rfind(|row| is_answer(row));
        let Some(answer) = turn.or(last.map(|row| &row.id)) else {
            return;
        };
        let noticed = self.noticed.entry(answer.clone()).or_default();
        noticed.without = self.without.iter().filter_map(WentWithout::of).collect();
        for without in &*self.without {
            if let Without::MemoryNews(why) = without {
                noticed.checked = Some(Checked::Failed(Arc::clone(why)));
            }
        }
        self.settled = None;
    }

    /// Remembers the fact the call is about, for when nobody is asked about
    /// it any more.
    fn notice_fact(&mut self, asked: &AskedCall, turn: &RunningTurn) {
        let fact = self
            .open_as(asked.ticket)
            .and_then(|open| open.fact.clone());
        if let (Some(fact), Some(place)) = (fact, place_of(asked, turn)) {
            let noticed = self.noticed.entry(turn.row.clone()).or_default();
            noticed.facts.insert(place, fact);
        }
    }

    /// The finished rows, as they were made last where nothing about them
    /// changed.
    fn settled(
        &mut self,
        rows: &Arc<[row::Row]>,
        known: &Arc<HashMap<EntryId, OfRow>>,
    ) -> Arc<[Row]> {
        if let Some(last) = &self.settled
            && Arc::ptr_eq(&last.rows, rows)
            && Arc::ptr_eq(&last.known, known)
        {
            return Arc::clone(&last.drawn);
        }
        let drawn = settled(rows, known, &self.noticed);
        self.settled = Some(Settled {
            rows: Arc::clone(rows),
            known: Arc::clone(known),
            drawn: Arc::clone(&drawn),
        });
        drawn
    }

    /// The turn that runs.
    fn live(&mut self, turn: &RunningTurn, view: &View, known: &Known, now: EventTime) -> LiveView {
        let noticed = self.noticed.get(&turn.row);
        self.calls = turn
            .tools
            .iter()
            .enumerate()
            .map(|(place, tool)| {
                let made = self.calls.get(place);
                let made = made.filter(|(from, _)| Arc::ptr_eq(from, tool));
                made.cloned().unwrap_or_else(|| {
                    let mut call = restored_call(tool, &turn.text);
                    if tool.result.is_none() {
                        call.progress = Progress::Running;
                    }
                    call.fact = noticed.and_then(|noticed| noticed.facts.get(&place).cloned());
                    (Arc::clone(tool), call)
                })
            })
            .collect();
        let mut tools: Vec<ToolCall> = self.calls.iter().map(|(_, call)| call.clone()).collect();
        let mut for_agents = of_agents(&turn.for_agents, &turn.text);
        for asked in &*known.answered {
            let call = match belongs(asked, Some(turn)) {
                Belongs::ToTheTurn => place_of(asked, turn).and_then(|at| tools.get_mut(at)),
                Belongs::ToItsAgent => {
                    place_at_agents(asked, turn).and_then(|at| for_agents.get_mut(at))
                }
                Belongs::Nowhere => None,
            };
            // Until the engine has the answer, it says that nobody gave one.
            if let Some(call) = call {
                call.consent = Consent::NotAsked;
                call.progress = Progress::Running;
            }
        }
        for (asked, question) in self.questions(view, now) {
            let (calls, place) = match belongs(asked, Some(turn)) {
                Belongs::ToTheTurn => (&mut tools, place_of(asked, turn)),
                Belongs::ToItsAgent => (&mut for_agents, place_at_agents(asked, turn)),
                Belongs::Nowhere => continue,
            };
            match place.and_then(|place| calls.get_mut(place)) {
                Some(call) => {
                    let at = call.at;
                    *call = ToolCall { at, ..question };
                }
                // The turn has not told of it yet. It stands where the
                // answer has come to.
                None => calls.push(ToolCall {
                    at: turn.text.len(),
                    ..question
                }),
            }
        }
        let proposal = proposal_of(&view.asked_settings).map(|proposal| Proposal {
            open: self.takes(&proposal.id, now),
            ..proposal
        });
        let asks = proposal.is_some()
            || !view.asked_files.is_empty()
            || tools.iter().any(ToolCall::is_asking)
            || for_agents.iter().any(ToolCall::is_asking);
        LiveView {
            id: turn.row.clone(),
            text: Arc::clone(&turn.text),
            said: added(&turn.added, &turn.text),
            tools: tools.into(),
            for_agents: for_agents.into(),
            proposal,
            checked: noticed.and_then(|noticed| noticed.checked.clone()),
            skills_changed: noticed.and_then(|noticed| noticed.skills.clone()),
            tasks: noticed.and_then(|noticed| noticed.tasks.clone()),
            without: noticed
                .map(|noticed| Arc::clone(&noticed.without))
                .unwrap_or_default(),
            step: step(turn.step, asks),
            agents_waiting: turn.agents_waiting_for_room,
            elapsed: elapsed(turn.since, now),
        }
    }

    /// The questions about calls that are open, each as it is drawn at
    /// `now`.
    fn questions<'a>(
        &'a self,
        view: &'a View,
        now: EventTime,
    ) -> impl Iterator<Item = (&'a AskedCall, ToolCall)> {
        view.asked_calls.iter().filter_map(move |asked| {
            let open = self.open_as(asked.ticket)?;
            Some((asked, in_question(asked, open, now)))
        })
    }

    /// The questions that fit nothing the chat shows.
    fn alone(&self, view: &View, now: EventTime) -> Arc<[ToolCall]> {
        let turn = view.turn.as_ref();
        self.questions(view, now)
            .filter(|(asked, _)| belongs(asked, turn) == Belongs::Nowhere)
            .map(|(_, question)| question)
            .collect()
    }

    fn open_as(&self, ticket: u64) -> Option<&Open> {
        self.open.iter().find(|open| open.ticket == ticket)
    }
}

impl Open {
    /// The question the engine asks, first seen at `now`.
    fn new(asked: &AskedCall, now: EventTime) -> Self {
        let (arguments, fact) = lifted_fact(&asked.tool, (*asked.arguments).clone());
        Self {
            ticket: asked.ticket,
            approval: ApprovalId::new(),
            since: now,
            arguments: Arc::new(arguments),
            fact: fact.map(Arc::new),
        }
    }
}

/// How long it is from `since` to `now`. A clock that was set back counts
/// as no time at all.
fn elapsed(since: EventTime, now: EventTime) -> Duration {
    (now.as_utc() - since.as_utc()).to_std().unwrap_or_default()
}

/// Whether a question has been up for long enough that an answer to it is
/// one.
fn has_been_read(since: EventTime, now: EventTime) -> bool {
    elapsed(since, now) >= OPENS_AFTER
}

/// The first proposal this app can carry out. There is never more than one
/// up in the window.
fn proposal_of(asked: &[ProposeSetting]) -> Option<Proposal> {
    asked.iter().find_map(Proposal::of)
}

/// Where a question about a call is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Belongs {
    /// Among the calls of the turn that runs, which made it.
    ToTheTurn,
    /// Among the calls of the agents that work for the turn that runs.
    ToItsAgent,
    /// In a place of its own. The turn it was begun for is over, or is none
    /// of this chat's.
    Nowhere,
}

/// Where the question `asked` belongs while `turn` runs, or nothing does.
fn belongs(asked: &AskedCall, turn: Option<&RunningTurn>) -> Belongs {
    match turn {
        Some(turn) if asked.turn == turn.turn => Belongs::ToTheTurn,
        Some(turn) if asked.begun_by.as_ref() == Some(&turn.turn) => Belongs::ToItsAgent,
        _ => Belongs::Nowhere,
    }
}

/// The place, among the calls the agents of `turn` made, of the one the
/// question is about. `None` for one the turn has not told of yet.
fn place_at_agents(asked: &AskedCall, turn: &RunningTurn) -> Option<usize> {
    let unanswered = |call: &AgentCall| call.tool.consent == note::Consent::Unanswered;
    turn.for_agents.iter().rposition(|call| {
        call.turn == asked.turn && call.tool.call == asked.call && unanswered(call)
    })
}

/// The calls agents made for a turn that has written `text`.
fn of_agents(calls: &[AgentCall], text: &str) -> Vec<ToolCall> {
    calls.iter().map(|call| agents_call(call, text)).collect()
}

/// The place, among the calls of `turn`, of the one the question is about.
/// `None` for a call of an agent's, and for one the turn has not told of
/// yet.
fn place_of(asked: &AskedCall, turn: &RunningTurn) -> Option<usize> {
    if asked.turn != turn.turn {
        return None;
    }
    // A model server may use a name again in a later round, so the newest
    // counts.
    turn.tools
        .iter()
        .rposition(|tool| tool.call == asked.call && tool.result.is_none())
}

/// The call a question is about, as the question shows it: what will run,
/// name and arguments both.
fn in_question(asked: &AskedCall, open: &Open, now: EventTime) -> ToolCall {
    ToolCall {
        call: Arc::from(asked.call.as_str()),
        name: Arc::from(asked.tool.as_str()),
        arguments: Arc::clone(&open.arguments),
        at: 0,
        consent: Consent::Asking {
            approval: open.approval.clone(),
            waited: elapsed(open.since, now),
            open: has_been_read(open.since, now),
            each_time: asked.each_time,
        },
        progress: Progress::Running,
        shortened: Shortened::default(),
        fact: open.fact.clone(),
        agent: asked.agent.as_deref().map(Arc::from),
    }
}

/// What the turn is doing, as the window names it. A question that is open
/// comes first: nothing else moves until it is answered.
const fn step(step: view::Step, asks: bool) -> Step {
    match step {
        view::Step::Stopping => Step::Stopping,
        _ if asks => Step::Asking,
        view::Step::Sending => Step::Sending,
        view::Step::Answering => Step::Answering,
        view::Step::WaitingForRoom => Step::WaitingForRoom,
        view::Step::Working => Step::Working,
        // And whatever else a later engine tells apart.
        _ => Step::Thinking,
    }
}

/// What the person said while an answer was on its way.
fn added(added: &[Added], text: &str) -> Arc<[Said]> {
    added
        .iter()
        .map(|added| Said {
            text: Arc::clone(&added.said.text),
            at: within(text, added.at),
            after: added.calls,
            attached: pictures_of(&added.said),
            skill: added.said.skill.clone(),
        })
        .collect()
}

fn pictures_of(said: &Question) -> Attached {
    Attached {
        pictures: said.images.len(),
        ..Attached::default()
    }
}

/// The command that runs.
fn running(command: &RunningCommand, printed: Option<&Printed>, now: EventTime) -> RunningView {
    let printed = printed.filter(|printed| printed.row == command.row);
    RunningView {
        id: command.row.clone(),
        command: Arc::clone(&command.command),
        output: printed.map_or_else(Output::default, |printed| printed.output.clone()),
        partial: printed.and_then(|printed| printed.partial.clone()),
        elapsed: elapsed(command.since, now),
        stopping: command.stopping,
    }
}

/// Why the last turn failed, if it did. Nothing once something else was
/// started.
fn failure(view: &View) -> Option<&ActonAIError> {
    let busy = view.turn.is_some() || view.command.is_some();
    let ended = view.last_turn.as_deref().filter(|ended| {
        let last = view.rows.last();
        !busy && last.is_some_and(|last| last.id == ended.row)
    });
    ended?.result.as_ref().err()
}

/// Whether the last thing in the chat is something the model was told that
/// the person did not say.
fn was_told(rows: &[row::Row]) -> bool {
    matches!(
        rows.last().map(|row| &row.what),
        Some(What::Noted(_) | What::MemoryChanged(_) | What::SkillsChanged(_) | What::Reported(_))
    )
}

/// Whether the row is something that changed before a question and that the
/// person is told of, too.
fn is_news(row: &row::Row) -> bool {
    matches!(
        row.what,
        What::MemoryChanged(_) | What::SkillsChanged(_) | What::Reported(_)
    )
}

fn is_answer(row: &row::Row) -> bool {
    matches!(row.what, What::Answer(_))
}

/// What there is to say of rows that were drawn before, for a drawing that
/// goes on from them.
#[must_use]
pub fn known_of(rows: &[Row]) -> HashMap<EntryId, OfRow> {
    rows.iter()
        .filter_map(|row| Some((row.id.clone(), OfRow::of(row)?)))
        .collect()
}

/// The finished rows.
///
/// What the engine told the model gets no row. What changed in the
/// project's memory or of the skills, and what became of tasks, stands with
/// the answer that comes after it, and any other note is not drawn.
fn settled(
    rows: &[row::Row],
    known: &HashMap<EntryId, OfRow>,
    noticed: &HashMap<EntryId, Noticed>,
) -> Arc<[Row]> {
    let nothing = OfRow::default();
    // That the setup has no price for the service that answers is said once
    // in a chat, on the first answer it holds for.
    let mut priceless = false;
    rows.iter()
        .filter_map(|row| {
            let of = known.get(&row.id).unwrap_or(&nothing);
            match &row.what {
                What::Question(said) => Some(Row {
                    id: row.id.clone(),
                    attached: of.attached.clone().unwrap_or_else(|| pictures_of(said)),
                    skill: said.skill.clone(),
                    by: said.by,
                    ..Row::complete(Role::User, &said.text)
                }),
                What::Answer(answer) => {
                    let noticed = noticed.get(&row.id);
                    let mut drawn = answered(&row.id, answer, of, noticed);
                    if let Some(receipt) = &mut drawn.receipt
                        && receipt.bill.cost == Cost::NoPrice
                        && std::mem::replace(&mut priceless, true)
                    {
                        receipt.bill.cost = Cost::NotShown;
                    }
                    Some(drawn)
                }
                What::Command(command) => {
                    let ran = Ran {
                        output: of.output.clone().unwrap_or_else(|| printed(command)),
                        ending: command.ending.clone(),
                        left_out: command.left_out,
                        took: command.took,
                    };
                    Some(Row::command(row.id.clone(), &command.command, ran))
                }
                // And whatever else a later engine keeps in a chat.
                _ => None,
            }
        })
        .collect()
}

/// What a command printed, as the engine's row has it.
fn printed(command: &row::Command) -> Output {
    Output {
        lines: command
            .printed
            .lines
            .iter()
            .map(|line| Arc::new(Line::from(&**line)))
            .collect(),
        dropped: command.printed.dropped,
    }
}

/// The row of an answer.
fn answered(id: &EntryId, answer: &Answer, of: &OfRow, noticed: Option<&Noticed>) -> Row {
    let mut tools: Vec<ToolCall> = answer
        .tools
        .iter()
        .map(|tool| match restored_call(tool, &answer.text) {
            call if answer.ending == note::Ending::CutOff => call.cut_off(),
            call => call,
        })
        .collect();
    for (place, fact) in noticed.iter().flat_map(|noticed| &noticed.facts) {
        if let Some(call) = tools.get_mut(*place) {
            call.fact = Some(Arc::clone(fact));
        }
    }
    let text = match answer.clipped {
        Some(_) => Arc::from(format!("{}{CUT_SHORT}", answer.text)),
        None => Arc::clone(&answer.text),
    };
    let asked = answer.answered_by.as_ref();
    Row {
        id: id.clone(),
        role: Role::Assistant,
        text,
        by: AskedBy::ThePerson,
        said: added(&answer.added, &answer.text),
        tools: tools.into(),
        for_agents: of_agents(&answer.for_agents, &answer.text).into(),
        sources: Arc::clone(&answer.sources),
        ending: match answer.ending {
            note::Ending::Complete => Ending::Complete,
            note::Ending::Stopped => Ending::Stopped,
            note::Ending::Left => Ending::Left,
            note::Ending::CutOff => Ending::CutOff,
            note::Ending::Failed => Ending::Failed(answer.why.clone().unwrap_or_default()),
            // And whatever word a later engine has for it.
            _ => Ending::Unanswered,
        },
        receipt: answer
            .receipt
            .map(|took| receipt(took, answer.turn.as_ref())),
        ran: None,
        memory: Beside {
            checked: noticed.and_then(|noticed| noticed.checked.clone()),
            unchanged: of.unchanged,
        },
        skills: noticed.and_then(|noticed| noticed.skills.clone()),
        tasks: noticed.and_then(|noticed| noticed.tasks.clone()),
        without: noticed
            .map(|noticed| Arc::clone(&noticed.without))
            .unwrap_or_default(),
        attached: Attached::default(),
        skill: None,
        unseen: of.unseen.clone(),
        made_with: of.made_with.clone(),
        news_of_stand_ins: Arc::clone(&of.news_of_stand_ins),
        asked_of: Arc::from(asked.map_or("", |by| &*by.model)),
        agent: asked.and_then(|by| by.agent.as_deref()).map(Arc::from),
        stand_in: answer.stand_in.clone(),
        elapsed: answer.elapsed,
        truncated: answer.cut_at_limit,
        turn: answer.turn.clone(),
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::approval::desk;
    use acton_ai::input::Goes;
    use acton_ai::memory::MemoryChanges;
    use acton_ai::policy::ToolInvocation;
    use acton_ai::session::note::{AnsweredBy, Receipt, Returned, Sent};
    use acton_ai::session::rules::{Effect, Event, Outcome, Rules};
    use acton_ai::shell;
    use acton_ai::types::{CorrelationId, TurnId};
    use serde_json::json;

    use super::*;

    /// `millis` after the chat was opened.
    fn at(millis: u64) -> EventTime {
        let opened = EventTime::parse_rfc3339("2026-01-01T10:00:00Z").expect("a time");
        let since = Duration::from_millis(millis);
        EventTime::from_utc(opened.as_utc() + since)
    }

    /// Sends `text`, and gives the turn it began, if it did.
    fn send(rules: &mut Rules, text: &str, millis: u64) -> Option<TurnId> {
        let effects = rules.apply(Event::Submitted {
            row: EntryId::new(),
            said: Question::new(text),
            goes: Goes::AfterTheTurn,
            at: at(millis),
        });
        turn_of(&effects)
    }

    fn turn_of(effects: &[Effect]) -> Option<TurnId> {
        effects.iter().find_map(|effect| match effect {
            Effect::Ask { turn, .. } => Some(turn.clone()),
            _ => None,
        })
    }

    fn chat() -> Rules {
        Rules::new(Arc::default()).unstored()
    }

    fn wrote(rules: &mut Rules, turn: &TurnId, text: &str) {
        rules.apply(Event::Wrote {
            turn: turn.clone(),
            text: text.to_owned(),
        });
    }

    fn calls(rules: &mut Rules, turn: &TurnId, call: &str) {
        rules.apply(Event::ToolStarted {
            turn: turn.clone(),
            call: call.to_owned(),
            name: "read_file".to_owned(),
            arguments: json!({ "path": "notes.txt" }),
        });
    }

    fn returned(rules: &mut Rules, turn: &TurnId, call: &str) {
        rules.apply(Event::ToolEnded {
            turn: turn.clone(),
            call: call.to_owned(),
            returned: Returned::new(true, "3 lines"),
            refused: None,
        });
    }

    fn ends(rules: &mut Rules, turn: &TurnId, outcome: Outcome, millis: u64) {
        rules.apply(Event::TurnEnded {
            turn: turn.clone(),
            outcome,
            at: at(millis),
        });
        rules.apply(Event::TurnSettled { turn: turn.clone() });
    }

    fn prepared(rules: &mut Rules, turn: &TurnId, news: Option<&str>, without: Vec<Without>) {
        hears(rules, turn, news, None, without);
    }

    fn hears(
        rules: &mut Rules,
        turn: &TurnId,
        news: Option<&str>,
        skills: Option<&str>,
        without: Vec<Without>,
    ) {
        rules.apply(Event::Prepared {
            turn: turn.clone(),
            memory: news.map(MemoryChanges::read),
            skills: skills.map(SkillsTold::read),
            reports: None,
            without,
        });
    }

    fn draw(drawing: &mut Drawing, rules: &Rules, millis: u64) -> ChatView {
        drawing.draw(&rules.view(), &Known::default(), at(millis))
    }

    fn live(view: &ChatView) -> &LiveView {
        view.live.as_ref().expect("a turn runs")
    }

    /// An answer with the receipt of a service that has no price.
    fn unpriced(text: &str) -> Outcome {
        let mut receipt = Receipt::default();
        receipt.elapsed_ms = 1500;
        receipt.input_tokens = 20;
        receipt.output_tokens = 7;
        receipt.bill.cost = Cost::NoPrice;
        let mut outcome = Outcome::answered(text);
        outcome.receipt = Some(receipt);
        outcome.answered_by = Some(Arc::new(AnsweredBy::new("local", "model-a", Sent::Here)));
        outcome
    }

    #[test]
    fn a_chat_nobody_wrote_in_is_drawn_as_nothing() {
        let view = draw(&mut Drawing::default(), &chat(), 0);
        assert_eq!(view, ChatView::default());
    }

    #[test]
    fn an_answer_of_a_stand_in_names_it_and_who_was_asked() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "hello", 0).expect("it goes");
        let by = Arc::new(AnsweredBy::new("backup", "small", Sent::Here));
        let mut outcome = unpriced("Hi.");
        outcome.stand_in = Some(Arc::clone(&by));
        ends(&mut rules, &turn, outcome, 1500);
        let view = draw(&mut drawing, &rules, 1500);

        let row = &view.settled[1];
        assert_eq!((&*row.asked_of, &row.stand_in), ("model-a", &Some(by)));
    }

    #[test]
    fn a_running_answer_is_drawn_with_its_calls_and_its_time() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "read it", 0).expect("it goes");
        let view = draw(&mut drawing, &rules, 40);
        assert_eq!(live(&view).step, Step::Sending);
        assert_eq!(&*view.settled[0].text, "read it");

        wrote(&mut rules, &turn, "Let me look.");
        calls(&mut rules, &turn, "call_1");
        let view = draw(&mut drawing, &rules, 1500);
        let shown = live(&view);
        assert_eq!(&*shown.text, "Let me look.");
        assert_eq!(shown.step, Step::Working);
        assert_eq!(shown.elapsed, Duration::from_millis(1500));
        assert_eq!(shown.tools.len(), 1);
        assert_eq!(shown.tools[0].at, "Let me look.".len());
        assert_eq!(shown.tools[0].progress, Progress::Running);
        let id = shown.id.clone();

        returned(&mut rules, &turn, "call_1");
        let view = draw(&mut drawing, &rules, 1600);
        let progress = &live(&view).tools[0].progress;
        assert!(matches!(progress, Progress::Finished { success: true, .. }));

        ends(&mut rules, &turn, Outcome::answered("Let me look."), 2000);
        let view = draw(&mut drawing, &rules, 2000);
        assert_eq!(view.live, None);
        // The answer keeps the name it had while it ran.
        assert_eq!(view.settled[1].id, id);
        assert_eq!(view.settled[1].ending, Ending::Complete);
        assert_eq!(view.settled[1].turn, Some(turn));
    }

    #[test]
    fn a_turn_that_waits_for_room_is_drawn_as_that_and_so_are_its_agents() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "one", 0).expect("it goes");
        let waits = |rules: &mut Rules, by: &TurnId| {
            let turn = turn.clone();
            let by = by.clone();
            rules.apply(Event::WaitsForRoom { turn, by });
        };
        waits(&mut rules, &turn);
        let view = draw(&mut drawing, &rules, 10);
        assert_eq!(live(&view).step, Step::WaitingForRoom);
        assert!(view.waits_for_room());

        rules.apply(Event::WaitForRoomOver { by: turn.clone() });
        waits(&mut rules, &TurnId::new());
        let view = draw(&mut drawing, &rules, 20);
        assert_eq!(live(&view).agents_waiting, 1);
        assert!(!view.waits_for_room(), "its other agents may be at work");
    }

    #[test]
    fn a_turn_that_is_stopped_or_fails_is_drawn_as_that() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "one", 0).expect("it goes");
        let row = rules.view().turn.expect("it runs").row;
        rules.apply(Event::StopRequested { row });
        assert_eq!(live(&draw(&mut drawing, &rules, 10)).step, Step::Stopping);
        ends(&mut rules, &turn, Outcome::stopped(), 20);
        let turn = send(&mut rules, "two", 30).expect("it goes");
        ends(&mut rules, &turn, Outcome::failed("no route"), 40);
        let view = draw(&mut drawing, &rules, 50);
        assert_eq!(view.settled[1].ending, Ending::Stopped);
        assert_eq!(view.settled[3].ending, Ending::Failed("no route".into()));
    }

    #[test]
    fn finished_rows_are_made_once_for_all_the_pieces_of_an_answer() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "read it", 0).expect("it goes");
        calls(&mut rules, &turn, "call_1");
        returned(&mut rules, &turn, "call_1");
        let known = Known::default();
        let before = drawing.draw(&rules.view(), &known, at(10));
        wrote(&mut rules, &turn, "Three lines.");
        let after = drawing.draw(&rules.view(), &known, at(50));
        assert!(Arc::ptr_eq(&before.settled, &after.settled));
        assert!(Arc::ptr_eq(
            &live(&before).tools[0].arguments,
            &live(&after).tools[0].arguments
        ));

        // What the app learns of a row changes it all the same.
        let pictures = Attached {
            pictures: 2,
            ..Attached::default()
        };
        let of = OfRow {
            attached: Some(pictures.clone()),
            ..OfRow::default()
        };
        let known = Known {
            rows: Arc::new(HashMap::from([(after.settled[0].id.clone(), of)])),
            ..Known::default()
        };
        let view = drawing.draw(&rules.view(), &known, at(60));
        assert_eq!(view.settled[0].attached, pictures);

        // Another drawing makes the same rows once it has read them back.
        let known = Known {
            rows: Arc::new(known_of(&view.settled)),
            ..Known::default()
        };
        let again = Drawing::after(&view.settled).draw(&rules.view(), &known, at(70));
        assert_eq!(again.settled, view.settled);
    }

    #[test]
    fn what_was_noticed_of_an_answer_is_read_back_from_its_row() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "one", 0).expect("it goes");
        ends(&mut rules, &turn, unpriced("Yes."), 1500);
        let mut rows = draw(&mut drawing, &rules, 2000).settled.to_vec();
        rows[1].memory = Beside {
            checked: Some(Checked::Failed(Arc::from("it is closed"))),
            unchanged: true,
        };

        let known = Known {
            rows: Arc::new(known_of(&rows)),
            ..Known::default()
        };
        let again = Drawing::after(&rows).draw(&rules.view(), &known, at(2000));
        assert_eq!(*again.settled, *rows);
    }

    #[test]
    fn that_there_is_no_price_is_said_on_the_first_answer_alone() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        for text in ["one", "two"] {
            let turn = send(&mut rules, text, 0).expect("it goes");
            ends(&mut rules, &turn, unpriced("Yes."), 1500);
        }
        let view = draw(&mut drawing, &rules, 2000);
        let receipt = |row: usize| view.settled[row].receipt.clone().expect("a receipt");
        assert_eq!(receipt(1).bill.cost, Cost::NoPrice);
        assert_eq!(receipt(3).bill.cost, Cost::NotShown);
        assert_eq!(&*view.settled[1].asked_of, "model-a");
        assert_eq!(receipt(1).elapsed, Duration::from_millis(1500));
        let turn = view.settled[1].turn.as_ref().expect("a turn");
        assert_eq!(*receipt(1).turn, *turn.to_string());
    }

    #[test]
    fn news_of_the_projects_memory_stands_with_the_answer_it_was_for() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let one = |saved, forgotten| {
            Some(Checked::News {
                saved,
                corrected: 0,
                forgotten,
                not_shown: 0,
            })
        };
        draw(&mut drawing, &rules, 0);
        let turn = send(&mut rules, "one", 0).expect("it goes");
        prepared(&mut rules, &turn, Some("- new: a"), Vec::new());
        assert_eq!(live(&draw(&mut drawing, &rules, 5)).checked, one(1, 0));
        ends(&mut rules, &turn, Outcome::failed("no route"), 10);

        // The engine puts any news of another try before the question, and
        // so before the first try.
        let again = rules.apply(Event::Retried {
            row: EntryId::new(),
            at: at(20),
        });
        let turn = turn_of(&again).expect("it goes");
        assert_eq!(live(&draw(&mut drawing, &rules, 21)).checked, None);
        prepared(&mut rules, &turn, Some("- forgotten: b"), Vec::new());
        assert_eq!(live(&draw(&mut drawing, &rules, 25)).checked, one(0, 1));
        ends(&mut rules, &turn, Outcome::answered("Yes."), 30);

        let view = draw(&mut drawing, &rules, 40);
        let checked: Vec<_> = view
            .settled
            .iter()
            .map(|row| row.memory.checked.clone())
            .collect();
        assert_eq!(checked, [None, one(1, 0), one(0, 1)]);
        assert!(!view.told);
    }

    #[test]
    fn the_skills_that_changed_stand_with_the_answer_they_were_for() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "one", 0).expect("it goes");
        draw(&mut drawing, &rules, 1);
        let skills = "- new: `review` (Reads a change)\n- gone: `old`";
        hears(
            &mut rules,
            &turn,
            Some("- new: a"),
            Some(skills),
            Vec::new(),
        );

        let drawn = draw(&mut drawing, &rules, 5);
        // Both kinds of news stand before the one answer.
        assert!(live(&drawn).checked.is_some());
        let told = live(&drawn).skills_changed.clone().expect("skills changed");
        assert_eq!(told.added, ["review"]);
        assert_eq!(told.gone, ["old"]);
        ends(&mut rules, &turn, Outcome::answered("Yes."), 10);
        let turn = send(&mut rules, "two", 20).expect("it goes");
        prepared(&mut rules, &turn, None, Vec::new());
        ends(&mut rules, &turn, Outcome::answered("Yes."), 30);

        // Somebody who opens the chat later reads the same, as does whoever
        // goes on from what was drawn.
        let first = draw(&mut drawing, &rules, 40);
        let opened = draw(&mut Drawing::default(), &rules, 40);
        let after = draw(&mut Drawing::after(&first.settled), &rules, 40);
        for view in [first, opened, after] {
            let skills: Vec<_> = view.settled.iter().map(|row| row.skills.clone()).collect();
            assert_eq!(skills, [None, Some(Arc::clone(&told)), None, None]);
        }
    }

    #[test]
    fn a_look_at_memory_that_failed_is_said_for_its_own_turn_alone() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let failed = Some(Checked::Failed(Arc::from("it is busy")));
        let turn = send(&mut rules, "one", 0).expect("it goes");
        let without = vec![Without::MemoryNews(Arc::from("it is busy"))];
        prepared(&mut rules, &turn, None, without);
        // The turn is over before it is drawn.
        ends(&mut rules, &turn, Outcome::answered("Yes."), 10);
        let view = draw(&mut drawing, &rules, 20);
        assert_eq!(view.settled[1].memory.checked, failed);

        // The engine still lists it when the next turn begins.
        let turn = send(&mut rules, "two", 30).expect("it goes");
        assert_eq!(live(&draw(&mut drawing, &rules, 31)).checked, None);
        prepared(&mut rules, &turn, None, Vec::new());
        ends(&mut rules, &turn, Outcome::answered("Yes."), 40);
        let view = draw(&mut drawing, &rules, 50);
        assert_eq!(view.settled[1].memory.checked, failed);
        assert_eq!(view.settled[3].memory.checked, None);
    }

    #[test]
    fn a_command_is_drawn_with_what_the_app_heard_of_it() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        send(&mut rules, "!make", 0);
        let row = rules.view().command.expect("it runs").row;
        let printed = Printed {
            row: row.clone(),
            output: Output::plain(["one", "two"]),
            partial: None,
        };
        let known = Known {
            printed: Some(printed.clone()),
            ..Known::default()
        };
        let view = drawing.draw(&rules.view(), &known, at(700));
        let running = view.running.expect("it is drawn");
        assert_eq!((&running.id, &*running.command), (&row, "make"));
        let none = HashMap::new();
        assert_eq!(row_of(&rules.view(), "make", &none), Some(row.clone()));
        assert_eq!(row_of(&rules.view(), "ls", &none), None);
        assert_eq!(running.output, printed.output);
        assert_eq!(running.elapsed, Duration::from_millis(700));

        // What another command printed is not this one's.
        let known = Known {
            printed: Some(Printed {
                row: EntryId::new(),
                ..printed.clone()
            }),
            ..Known::default()
        };
        let view = drawing.draw(&rules.view(), &known, at(800));
        assert_eq!(view.running.expect("it is drawn").output, Output::default());

        let ran = row::Command::new(
            "make",
            row::Printed::default(),
            shell::Ending::Exited(Some(0)),
        );
        rules.apply(Event::CommandEnded {
            row: row.clone(),
            ran,
            at: at(900),
        });
        // It can still be found, unless its output is known.
        assert_eq!(row_of(&rules.view(), "make", &none), Some(row.clone()));
        assert_eq!(row_of(&rules.view(), "ls", &none), None);
        let known = Known {
            rows: Arc::new(HashMap::from([(
                row,
                OfRow {
                    output: Some(printed.output.clone()),
                    ..OfRow::default()
                },
            )])),
            ..Known::default()
        };
        let view = drawing.draw(&rules.view(), &known, at(1000));
        assert_eq!(view.settled[0].role, Role::Command);
        assert_eq!(row_of(&rules.view(), "make", &known.rows), None);
        let ran = view.settled[0].ran.clone().expect("it ran");
        assert_eq!(ran.output, printed.output);
    }

    #[test]
    fn a_proposal_takes_an_answer_once_it_can_have_been_read() {
        let mut drawing = Drawing::default();
        let (first, second) = (ProposalId::new(), ProposalId::new());
        drawing.put_up(Some(first.clone()), at(1000));
        assert!(!drawing.takes(&first, at(1499)));
        // It is still the same one, up since the same time.
        drawing.put_up(Some(first.clone()), at(1400));
        assert!(drawing.takes(&first, at(1500)));
        assert!(!drawing.takes(&second, at(1500)));

        drawing.put_up(Some(second.clone()), at(1600));
        assert!(!drawing.takes(&first, at(5000)));
        assert!(!drawing.takes(&second, at(1700)));
        // The clock was set back, and the question can still be answered.
        drawing.put_up(Some(second.clone()), at(200));
        assert!(drawing.takes(&second, at(700)));

        drawing.put_up(None, at(1800));
        assert!(!drawing.takes(&second, at(5000)));
    }

    #[test]
    fn what_was_said_meanwhile_is_drawn_behind_what_stood_there() {
        let text = "Lé fin.";
        // The second stands inside a character.
        let said = [
            Added::new(Question::new("one"), 0).after_calls(1),
            Added::new(Question::new("two"), 2).after_calls(2),
        ];
        let drawn = added(&said, text);
        assert_eq!((drawn[0].at, drawn[0].after), (0, 1));
        assert_eq!((drawn[1].at, drawn[1].after), (1, 2));
    }

    /// A call the agent named scout wants to make, for the turn `begun_by`.
    fn an_agent_asks(rules: &mut Rules, ticket: u64, begun_by: Option<&TurnId>) -> AskedCall {
        let its_own = TurnId::new();
        let arguments = json!({ "command": "ls" });
        let call = format!("agents_call_{ticket}");
        let call = ToolInvocation::new("bash", arguments, call, CorrelationId::new(), its_own);
        let mut asked = AskedCall::new(ticket, call);
        asked.agent = Some("scout".into());
        asked.begun_by = begun_by.cloned();
        rules.apply(Event::CallAsked(asked.clone()));
        asked
    }

    fn answers(rules: &mut Rules, ticket: u64, answer: desk::Answer) {
        rules.apply(Event::CallAnswered {
            ticket,
            answer,
            words: None,
        });
    }

    #[test]
    fn an_agents_question_stands_in_the_answer_it_works_for() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "look around", 0).expect("it goes");
        wrote(&mut rules, &turn, "I sent a scout.");
        an_agent_asks(&mut rules, 7, Some(&turn));

        let view = draw(&mut drawing, &rules, 10);
        let shown = live(&view);
        assert!(shown.tools.is_empty() && view.alone.is_empty());
        assert_eq!(shown.for_agents.len(), 1);
        let call = &shown.for_agents[0];
        assert_eq!(call.agent.as_deref(), Some("scout"));
        assert_eq!(call.at, "I sent a scout.".len());
        assert_eq!(shown.step, Step::Asking);
        // It takes an answer like any other question.
        let approval = call.asking().expect("it asks").clone();
        assert_eq!(drawing.ticket(&approval, at(20)), None);
        draw(&mut drawing, &rules, 600);
        assert_eq!(drawing.ticket(&approval, at(600)), Some(7));

        answers(&mut rules, 7, desk::Answer::Yes);
        wrote(&mut rules, &turn, " It is back.");
        let view = draw(&mut drawing, &rules, 700);
        assert_eq!(live(&view).for_agents[0].consent, Consent::Allowed);
        assert_ne!(live(&view).step, Step::Asking);

        // The finished answer keeps it, at its place.
        ends(
            &mut rules,
            &turn,
            Outcome::answered("I sent a scout. It is back."),
            800,
        );
        let view = draw(&mut drawing, &rules, 900);
        let kept = &view.settled[1].for_agents[0];
        assert_eq!(kept.agent.as_deref(), Some("scout"));
        assert_eq!((kept.at, &kept.consent), (15, &Consent::Allowed));
        assert_eq!(kept.progress, Progress::Unfinished);
    }

    #[test]
    fn a_question_that_fits_no_answer_stands_alone() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let over = send(&mut rules, "one", 0).expect("it goes");
        ends(&mut rules, &over, Outcome::answered("Yes."), 10);
        an_agent_asks(&mut rules, 1, Some(&over));
        an_agent_asks(&mut rules, 2, None);

        // Nothing runs, and both can be answered.
        let view = draw(&mut drawing, &rules, 20);
        assert_eq!((view.live.as_ref(), view.alone.len()), (None, 2));
        assert!(view.settled[1].for_agents.is_empty());
        let view = draw(&mut drawing, &rules, 600);
        let approval = view.alone[0].asking().expect("it asks").clone();
        assert_eq!(drawing.ticket(&approval, at(600)), Some(1));

        // The next answer does not wait for them, and has none of them.
        send(&mut rules, "two", 610).expect("it goes");
        let view = draw(&mut drawing, &rules, 620);
        assert_eq!(view.alone.len(), 2);
        assert!(live(&view).for_agents.is_empty());
        assert_ne!(live(&view).step, Step::Asking);

        answers(&mut rules, 1, desk::Answer::No);
        assert_eq!(draw(&mut drawing, &rules, 630).alone.len(), 1);
    }

    #[test]
    fn a_question_answered_for_the_person_is_drawn_as_a_call_that_runs() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "look around", 0).expect("it goes");
        let asked = an_agent_asks(&mut rules, 7, Some(&turn));
        // The answer is on its way to the engine, which still asks.
        let mut view = rules.view();
        view.asked_calls = Arc::default();
        let known = Known {
            answered: Arc::from([asked]),
            ..Known::default()
        };
        let drawn = drawing.draw(&view, &known, at(10));
        let call = &live(&drawn).for_agents[0];
        assert_eq!(call.consent, Consent::NotAsked);
        assert_eq!(call.progress, Progress::Running);
        assert_ne!(live(&drawn).step, Step::Asking);
    }

    #[test]
    fn what_a_question_went_without_is_said_for_its_own_answer_alone() {
        let (mut rules, mut drawing) = (chat(), Drawing::default());
        let turn = send(&mut rules, "one", 0).expect("it goes");
        let missing = vec![
            Without::Instructions("it is busy".into()),
            Without::Record("said elsewhere".into()),
            Without::KeptFiles("the disk is full".into()),
            Without::Skills("it took too long".into()),
        ];
        prepared(&mut rules, &turn, None, missing);
        let expected = [
            WentWithout::Instructions("it is busy".into()),
            WentWithout::KeptFiles("the disk is full".into()),
            WentWithout::Skills("it took too long".into()),
        ];
        assert_eq!(*live(&draw(&mut drawing, &rules, 5)).without, expected);
        ends(&mut rules, &turn, Outcome::answered("Yes."), 10);
        let view = draw(&mut drawing, &rules, 20);
        assert_eq!(*view.settled[1].without, expected);
        // Whoever draws the chat next has it from the row.
        let again = Drawing::after(&view.settled).draw(&rules.view(), &Known::default(), at(20));
        assert_eq!(*again.settled[1].without, expected);

        let turn = send(&mut rules, "two", 30).expect("it goes");
        prepared(&mut rules, &turn, None, Vec::new());
        ends(&mut rules, &turn, Outcome::answered("Yes."), 40);
        let view = draw(&mut drawing, &rules, 50);
        assert_eq!(*view.settled[1].without, expected);
        assert!(view.settled[3].without.is_empty());
    }
}
