//! The conversation grouped the way the window shows it: by turn.
//!
//! The session publishes a flat list of rows. On screen, a question and its
//! answer are one numbered turn. This grouping is a pure function of the
//! published view, so the window holds no conversation state of its own.

use std::sync::Arc;

use acton_ai::projects::work::TasksReported;
use acton_ai::session::row::AskedBy;
use acton_ai::shell::MARK;
use acton_ai::skills::SkillsTold;
use acton_ai::types::ProposalId;

use super::reason::Asked;
use crate::chat::{
    ApprovalId, ChatView, Ending, EntryId, LiveView, Retry, Role, Row, RunningView, Said, Step,
    ToolCall, WentWithout,
};
use crate::memory::Checked;

/// The answer half of a turn.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Arriving now.
    Live(LiveView),
    /// Finished, stopped or failed.
    Settled(Row),
    /// Nothing yet, and nothing on its way.
    Missing,
    /// No answer: the turn is a command of the person's own, which runs
    /// now.
    Running(RunningView),
    /// No answer: the turn is a command of the person's own, which is over.
    Ran(Row),
}

/// One question and what came of it, or one command the person ran.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    /// Counted from 1, in the order asked.
    pub number: usize,
    /// What the person asked. An answer with no question before it, which a
    /// restored conversation can start with, has none, and neither has a
    /// command.
    pub question: Option<Row>,
    /// What earlier tries at the question left, oldest first.
    pub earlier: Vec<Row>,
    /// The answer.
    pub answer: Answer,
    /// How the question can be put to the model again. Only the last turn
    /// offers that, and only when nothing runs.
    pub retry: Option<Retry>,
    /// Whether the answer may be the plan the person asked for, and they
    /// can have the model begin with it. Only the last turn's can.
    pub may_be_a_plan: bool,
}

impl Turn {
    fn asked(number: usize, question: Row) -> Self {
        Self {
            number,
            question: Some(question),
            earlier: Vec::new(),
            answer: Answer::Missing,
            retry: None,
            may_be_a_plan: false,
        }
    }

    const fn unasked(number: usize, answer: Answer) -> Self {
        Self {
            number,
            question: None,
            earlier: Vec::new(),
            answer,
            retry: None,
            may_be_a_plan: false,
        }
    }

    /// Puts `answer` in the turn. One that is there already is from an
    /// earlier try at the question.
    fn answer(&mut self, answer: Answer) {
        if let Answer::Settled(before) = std::mem::replace(&mut self.answer, answer) {
            self.earlier.push(before);
        }
    }

    /// Whether this turn's answer is arriving now, or its command runs.
    #[must_use]
    pub const fn is_live(&self) -> bool {
        matches!(self.answer, Answer::Live(_) | Answer::Running(_))
    }

    /// The row of the chat that this turn's answer is, or will be.
    #[must_use]
    pub const fn answer_id(&self) -> Option<&EntryId> {
        match &self.answer {
            Answer::Live(live) => Some(&live.id),
            Answer::Settled(row) => Some(&row.id),
            Answer::Missing | Answer::Running(_) | Answer::Ran(_) => None,
        }
    }

    /// Whether the row `id` is an answer of this turn, or of an earlier try
    /// at it.
    #[must_use]
    pub fn has_answer(&self, id: &EntryId) -> bool {
        self.answer_id() == Some(id) || self.earlier.iter().any(|row| row.id == *id)
    }

    /// The look at the project's memory before this turn's answer, where
    /// there is something to say about it.
    #[must_use]
    pub const fn checked(&self) -> Option<&Checked> {
        match &self.answer {
            Answer::Live(live) => live.checked.as_ref(),
            Answer::Settled(row) => row.memory.checked.as_ref(),
            Answer::Missing | Answer::Running(_) | Answer::Ran(_) => None,
        }
    }

    /// Which skills changed before this turn's question, as the model was
    /// told it.
    #[must_use]
    pub fn skills_changed(&self) -> Option<&SkillsTold> {
        match &self.answer {
            Answer::Live(live) => live.skills_changed.as_deref(),
            Answer::Settled(row) => row.skills.as_deref(),
            Answer::Missing | Answer::Running(_) | Answer::Ran(_) => None,
        }
    }

    /// What became of tasks, as a project's coordinator was told it before
    /// this turn's answer.
    #[must_use]
    pub fn reported(&self) -> Option<&TasksReported> {
        match &self.answer {
            Answer::Live(live) => live.tasks.as_deref(),
            Answer::Settled(row) => row.tasks.as_deref(),
            Answer::Missing | Answer::Running(_) | Answer::Ran(_) => None,
        }
    }

    /// Whether it began by itself, because tasks had news, and not with a
    /// message of the person's.
    #[must_use]
    pub fn is_for_news(&self) -> bool {
        let question = self.question.as_ref();
        self.reported().is_some()
            && question.is_none_or(|row| row.text.is_empty() && row.attached.says() == 0)
    }

    /// Whether the person's own words began it, and not news of tasks or what
    /// a project's check said.
    #[must_use]
    pub fn is_the_persons(&self) -> bool {
        let question = self.question.as_ref();
        !self.is_for_news() && question.is_none_or(|row| row.by == AskedBy::ThePerson)
    }

    /// What else this turn's question went to the model without.
    #[must_use]
    pub fn without(&self) -> &[WentWithout] {
        match &self.answer {
            Answer::Live(live) => &live.without,
            Answer::Settled(row) => &row.without,
            Answer::Missing | Answer::Running(_) | Answer::Ran(_) => &[],
        }
    }

    /// What the person said while the model worked on the question, over
    /// all the tries at it, in the order it went in.
    pub fn meanwhile(&self) -> impl Iterator<Item = &Said> {
        let answer = match &self.answer {
            Answer::Live(live) => &live.said[..],
            Answer::Settled(row) => &row.said[..],
            Answer::Missing | Answer::Running(_) | Answer::Ran(_) => &[],
        };
        self.earlier.iter().flat_map(|row| &*row.said).chain(answer)
    }

    /// The command the person ran, if the turn is one.
    #[must_use]
    pub fn command(&self) -> Option<&str> {
        match &self.answer {
            Answer::Running(running) => Some(&running.command),
            Answer::Ran(row) => Some(&row.text),
            Answer::Live(_) | Answer::Settled(_) | Answer::Missing => None,
        }
    }
}

/// The number of the turn the engine calls `turn`. `None` where the window
/// does not know: a turn that did not run to its end keeps no name here.
#[must_use]
pub fn number_of(turns: &[Turn], turn: &str) -> Option<usize> {
    let is_it = |row: &Row| {
        row.receipt
            .as_ref()
            .is_some_and(|receipt| *receipt.turn == *turn)
    };
    turns
        .iter()
        .find(|it| {
            matches!(&it.answer, Answer::Settled(row) if is_it(row)) || it.earlier.iter().any(is_it)
        })
        .map(|it| it.number)
}

impl Turn {
    /// What is happening in this turn, for the status row. `None` for one
    /// that is over.
    #[must_use]
    pub fn status(&self) -> Option<String> {
        let progress = self.progress()?;
        Some(match &self.answer {
            // A narrow window has no margin that says what it waits for.
            Answer::Live(live) if live.step == Step::Stopping => {
                match super::format::still_running(live) {
                    Some(tool) => format!("{progress} · waiting for {tool}"),
                    None => progress,
                }
            }
            Answer::Live(live) if live.step == Step::Asking => {
                format!("{progress} · F6 to answer · Esc stops")
            }
            Answer::Live(live) if live.agents_waiting > 0 => {
                let waiting = super::format::agents_waiting(live.agents_waiting);
                format!("{progress} · {waiting} · Esc stops")
            }
            _ => format!("{progress} · Esc stops"),
        })
    }

    /// Whether this turn waits for the person's yes or no, to a call or to
    /// a change of a setting. The
    /// work stands still until they answer.
    #[must_use]
    pub fn asks(&self) -> bool {
        matches!(&self.answer, Answer::Live(live) if live.step == Step::Asking)
    }

    /// Whether its next request goes out only once others have ended.
    #[must_use]
    pub fn waits_for_room(&self) -> bool {
        matches!(&self.answer, Answer::Live(live) if live.step == Step::WaitingForRoom)
    }

    /// The first question of this turn that waits for the person.
    #[must_use]
    pub fn first_asked(&self) -> Option<Asked> {
        let Answer::Live(live) = &self.answer else {
            return None;
        };
        let mut calls = live.tools.iter().chain(&*live.for_agents);
        let call = calls.find_map(|tool| tool.asking().cloned().map(Asked::Call));
        call.or_else(|| {
            let proposal = live.proposal.as_ref()?;
            Some(Asked::Setting(proposal.id.clone()))
        })
    }

    /// Whether the question `approval` is up in this turn.
    pub fn puts(&self, approval: &ApprovalId) -> bool {
        let Answer::Live(live) = &self.answer else {
            return false;
        };
        let mut calls = live.tools.iter().chain(&*live.for_agents);
        calls.any(|tool| tool.asking() == Some(approval))
    }

    /// Whether the model's proposal `proposal` is up in this turn.
    pub fn proposes(&self, proposal: &ProposalId) -> bool {
        let Answer::Live(live) = &self.answer else {
            return false;
        };
        let up = live.proposal.as_ref();
        up.is_some_and(|up| up.id == *proposal)
    }

    /// What this turn is doing and for how long, while its answer is
    /// arriving. `None` for a turn that has ended.
    #[must_use]
    pub fn progress(&self) -> Option<String> {
        match &self.answer {
            Answer::Live(live) => Some(format!(
                "{} · {}",
                live.step.label(),
                super::format::clock(live.elapsed)
            )),
            Answer::Running(running) => Some(format!(
                "{} · {}",
                running_label(running),
                super::format::clock(running.elapsed)
            )),
            Answer::Settled(_) | Answer::Missing | Answer::Ran(_) => None,
        }
    }

    /// What decides how tall the turn is drawn: how its answer stands, what
    /// text it has, how each of its tool calls stands, which proposal
    /// is in front of the person, how many tries came before, and whether
    /// it offers another or speaks of the project's memory, of the skills
    /// that changed, of tasks, of pictures or of what the question went
    /// without.
    /// Of a command, how much it printed. The text counts and not only its
    /// length: an answer that starts over has another one in its place.
    fn shape(&self) -> Shape<'_> {
        let calls = |tools: &[ToolCall], agents: &[ToolCall]| {
            let calls = tools.iter().chain(agents);
            calls.map(super::calls::shape).collect()
        };
        let (stands, text, printed, calls, proposal) = match &self.answer {
            Answer::Missing => (0, "", 0, Vec::new(), None),
            Answer::Live(live) => (
                1,
                &*live.text,
                0,
                calls(&live.tools, &live.for_agents),
                live.proposal.as_ref().map(|proposal| &proposal.id),
            ),
            Answer::Settled(row) => {
                let calls = calls(&row.tools, &row.for_agents);
                (2, &*row.text, 0, calls, None)
            }
            Answer::Running(running) => {
                let printed = running.output.dropped + running.output.lines.len();
                (3, "", printed, Vec::new(), None)
            }
            Answer::Ran(_) => (4, "", 0, Vec::new(), None),
        };
        let partial = match &self.answer {
            Answer::Running(running) => running.partial.as_ref().map(|line| line.text.len()),
            _ => None,
        };
        Shape {
            stands,
            text,
            printed,
            partial,
            calls,
            proposal,
            earlier: self.earlier.len(),
            offers: (self.retry.is_some(), self.may_be_a_plan),
            checked: self.checked().is_some(),
            skills_changed: self.skills_changed().is_some(),
            reported: self.reported().map_or(0, |told| told.reports.len()),
            without: self.without().len(),
            attached: self
                .question
                .as_ref()
                .map_or(0, |question| question.attached.says()),
            skill: self
                .question
                .as_ref()
                .is_some_and(|question| question.skill.is_some()),
            meanwhile: self
                .meanwhile()
                .map(|said| (said.text.len(), said.attached.says(), said.skill.is_some()))
                .collect(),
        }
    }
}

/// What a turn's height follows from. See [`Turn::shape`].
#[derive(PartialEq, Eq)]
struct Shape<'a> {
    stands: u8,
    text: &'a str,
    printed: usize,
    partial: Option<usize>,
    calls: Vec<u8>,
    proposal: Option<&'a ProposalId>,
    earlier: usize,
    offers: (bool, bool),
    checked: bool,
    skills_changed: bool,
    reported: usize,
    without: usize,
    attached: usize,
    skill: bool,
    meanwhile: Vec<(usize, usize, bool)>,
}

/// What a chat is named after: its first question, or the first command of
/// one in which nothing was asked.
#[must_use]
pub fn opening(turns: &[Turn]) -> Option<String> {
    let asked = turns.iter().find_map(|turn| turn.question.as_ref());
    asked.map(|row| row.text.to_string()).or_else(|| {
        let command = turns.iter().find_map(Turn::command)?;
        Some(format!("{MARK}{command}"))
    })
}

/// What the person sent in these turns, oldest first, the way they would
/// type it: a command has its mark in front. A picture that was sent without
/// a word is nothing they typed.
pub fn sent(turns: &[Turn]) -> impl Iterator<Item = Arc<str>> + '_ {
    turns.iter().flat_map(|turn| {
        let first = turn
            .question
            .as_ref()
            .map(|row| Arc::clone(&row.text))
            .or_else(|| Some(Arc::from(format!("{MARK}{}", turn.command()?))));
        first
            .into_iter()
            .chain(turn.meanwhile().map(|said| Arc::clone(&said.text)))
            .filter(|text| !text.trim().is_empty())
    })
}

/// What a command that has not ended is doing.
#[must_use]
pub const fn running_label(running: &RunningView) -> &'static str {
    if running.stopping {
        "Stopping your command"
    } else {
        "Running your command"
    }
}

/// Why the last answer failed, if it did. A command says nothing about the
/// model, so the answer before it still counts.
///
/// A provider that refuses a request says so here, in its own words: an
/// effort the model does not take, for one. The next answer that is not a
/// failure clears it.
#[must_use]
pub fn last_failure(turns: &[Turn]) -> Option<&str> {
    let last = turns.iter().rfind(|turn| turn.command().is_none())?;
    match &last.answer {
        Answer::Settled(Row {
            ending: Ending::Failed(why),
            ..
        }) => Some(why),
        _ => None,
    }
}

/// What the status row says when nothing is running. `files` is whether an
/// `@` names one: not every model has the project's files. It fits on one
/// line in the narrowest window. The help says all of it.
#[must_use]
pub const fn idle_hint(files: bool) -> &'static str {
    if files {
        "Enter sends · Shift Enter new line · Up earlier messages · @ file · ! command"
    } else {
        "Enter sends · Shift Enter new line · Up earlier messages · ! command"
    }
}

/// How the list of turns changed between two published views, in the terms
/// the transcript's scroller needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Turns were added at the end, an existing one changed height, both,
    /// or neither.
    Grew {
        /// How many turns were added.
        added: usize,
        /// The turn that was last before, if its height may have changed.
        resized: Option<usize>,
    },
    /// The list is a different one. It has `count` turns.
    Replaced {
        /// How many turns there are now.
        count: usize,
    },
}

impl Change {
    /// Compares the turns shown with the turns to show.
    #[must_use]
    pub fn between(shown: &[Turn], next: &[Turn]) -> Self {
        if next.len() < shown.len() {
            return Self::Replaced { count: next.len() };
        }
        // Only the last turn shown can still change: every turn before it
        // has ended.
        let resized = shown
            .len()
            .checked_sub(1)
            .filter(|last| shown[*last].shape() != next[*last].shape());
        Self::Grew {
            added: next.len() - shown.len(),
            resized,
        }
    }
}

/// Groups the rows of a conversation into turns.
///
/// An answer belongs to the question before it. A question that was tried
/// more than once has several, and they are all in its turn. A command the
/// person ran is a turn of its own.
#[must_use]
pub fn turns(view: &ChatView) -> Vec<Turn> {
    let mut turns = view.settled.iter().fold(Vec::new(), |mut turns, row| {
        let number = turns.len() + 1;
        match (row.role, turns.last_mut()) {
            (Role::User, _) => turns.push(Turn::asked(number, row.clone())),
            (Role::Assistant, Some(turn)) => turn.answer(Answer::Settled(row.clone())),
            (Role::Assistant, None) => {
                turns.push(Turn::unasked(number, Answer::Settled(row.clone())));
            }
            (Role::Command, _) => turns.push(Turn::unasked(number, Answer::Ran(row.clone()))),
        }
        turns
    });
    if let Some(live) = &view.live {
        let answer = Answer::Live(live.clone());
        match turns.last_mut() {
            Some(turn) => turn.answer(answer),
            None => turns.push(Turn::unasked(1, answer)),
        }
    }
    if let Some(running) = &view.running {
        let number = turns.len() + 1;
        turns.push(Turn::unasked(number, Answer::Running(running.clone())));
    }
    if let Some(last) = turns.last_mut() {
        last.retry = view.retry();
        last.may_be_a_plan = view.can_go_ahead();
    }
    turns
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::chat::EntryId;
    use crate::own_command::{Line, Output};
    use crate::plan_first::Guard;

    fn view(rows: &[(Role, &str)], live: Option<&str>) -> ChatView {
        ChatView {
            caps: Arc::default(),
            choosing: false,
            settings: acton_ai::session::choices::ChatSettings::default(),
            not_made: None,
            not_taken: None,
            spend: None,
            unpriced: Arc::default(),
            remedies: Arc::default(),
            sent_nothing: false,
            stand_in: None,
            changes: None,
            context: None,
            sent: None,
            room: None,
            records: None,
            goes_back: false,
            back: None,
            came: None,
            opening: 0,
            again: crate::opening::Again::No,
            told: false,
            leaving: None,
            saved: false,
            guard: Guard::Nothing,
            plan_in_answer: false,
            not_held: 0,
            always: Arc::default(),
            typed_before: Arc::default(),
            typed_elsewhere: None,
            unsent: crate::typed::LeftUnsent::default(),
            check: None,
            on_its_way: false,
            takes_over: None,
            others_at_work: Arc::default(),
            settled: rows
                .iter()
                .map(|(role, text)| Row::complete(*role, text))
                .collect(),
            live: live.map(|text| LiveView {
                id: EntryId::new(),
                text: Arc::from(text),
                tools: Arc::default(),
                for_agents: Arc::default(),
                said: Arc::default(),
                checked: None,
                skills_changed: None,
                tasks: None,
                without: Arc::default(),
                proposal: None,
                step: Step::Answering,
                agents_waiting: 0,
                elapsed: Duration::from_secs(1),
            }),
            running: None,
            alone: Arc::default(),
            queue: crate::chat::Queue::default(),
            returned: Arc::default(),
            answers: crate::chat::state::Answers::default(),
        }
    }

    fn running(command: &str, printed: &[&str], partial: Option<&str>) -> RunningView {
        RunningView {
            id: EntryId::new(),
            command: Arc::from(command),
            output: Output::plain(printed.iter().copied()),
            partial: partial.map(|text| Arc::new(Line::plain(text))),
            elapsed: Duration::from_secs(3),
            stopping: false,
        }
    }

    #[test]
    fn a_turn_for_news_of_tasks_is_told_from_one_the_person_asked_for() {
        let told = Arc::new(TasksReported::default());
        let mut said = view(
            &[(Role::User, "how far is it?"), (Role::Assistant, "done")],
            None,
        );
        assert!(!turns(&said)[0].is_for_news());

        let with = |text: &str| {
            let mut answer = Row::complete(Role::Assistant, "done");
            answer.tasks = Some(told.clone());
            vec![Row::complete(Role::User, text), answer]
        };
        said.settled = with("how far is it?").into_iter().collect();
        assert!(!turns(&said)[0].is_for_news());
        said.settled = with("").into_iter().collect();
        assert!(turns(&said)[0].is_for_news());
    }

    #[test]
    fn a_command_is_a_turn_of_its_own() {
        let mut said = view(
            &[
                (Role::User, "one"),
                (Role::Assistant, "first"),
                (Role::Command, "ls"),
            ],
            None,
        );
        let ran = turns(&said);
        assert_eq!(ran.len(), 2);
        assert_eq!((ran[1].number, ran[1].command()), (2, Some("ls")));
        assert!(!ran[1].is_live());
        // The question before it can be asked again, from the last turn.
        assert_eq!(ran[0].retry, None);
        assert_eq!(ran[1].retry, Some(Retry::AskAgain));

        said.running = Some(running("cargo test", &[], None));
        let busy = turns(&said);
        assert_eq!(busy.len(), 3);
        assert!(busy[2].is_live());
        assert_eq!(busy[2].retry, None);
        assert_eq!(
            busy[2].status().as_deref(),
            Some("Running your command · 0:03 · Esc stops")
        );
    }

    #[test]
    fn only_the_last_answer_may_be_a_plan_and_only_while_nothing_runs() {
        let rows = [
            (Role::User, "one"),
            (Role::Assistant, "first"),
            (Role::User, "two"),
            (Role::Assistant, "a plan"),
        ];
        let mut said = view(&rows, None);
        let before = turns(&said);
        said.plan_in_answer = true;
        let after = turns(&said);
        let offered: Vec<bool> = after.iter().map(|turn| turn.may_be_a_plan).collect();
        assert_eq!(offered, [false, true]);
        // The buttons make the turn taller, so it is measured again.
        assert!(before[1].shape() != after[1].shape());

        said.running = Some(running("ls", &[], None));
        assert!(turns(&said).iter().all(|turn| !turn.may_be_a_plan));
    }

    #[test]
    fn a_chat_is_named_after_its_first_question_or_else_its_first_command() {
        let named = |rows: &[(Role, &str)]| opening(&turns(&view(rows, None)));
        assert_eq!(named(&[]), None);
        assert_eq!(
            named(&[(Role::Command, "ls"), (Role::Command, "pwd")]).as_deref(),
            Some("!ls")
        );
        assert_eq!(
            named(&[(Role::Command, "ls"), (Role::User, "one")]).as_deref(),
            Some("one")
        );
    }

    #[test]
    fn an_answer_that_starts_over_is_measured_again() {
        let asked = |text| turns(&view(&[(Role::User, "who?")], Some(text)));
        let resized = Change::Grew {
            added: 0,
            resized: Some(0),
        };
        let shown = asked("Salt\n\nand sand");
        assert_eq!(Change::between(&shown, &asked("")), resized);
        // As long as what stood there, and not as tall.
        let anew = asked("Elias was a man");
        assert_eq!(Change::between(&shown, &anew), resized);
        let same = asked("Elias was a man");
        assert_ne!(Change::between(&anew, &same), resized);
    }

    #[test]
    fn a_command_grows_as_it_prints() {
        let mut said = view(&[], None);
        let mut shown = |printed: &[&str], partial| {
            said.running = Some(running("make", printed, partial));
            turns(&said)
        };
        let quiet = shown(&[], None);
        let writing = shown(&[], Some("compi"));
        let wrote = shown(&["compiled"], None);
        let resized = |resized| Change::Grew { added: 0, resized };
        assert_eq!(Change::between(&quiet, &writing), resized(Some(0)));
        assert_eq!(Change::between(&writing, &wrote), resized(Some(0)));
        assert_eq!(Change::between(&wrote, &wrote), resized(None));
    }

    #[test]
    fn a_command_does_not_hide_why_the_last_answer_failed() {
        let refused = Row {
            ending: Ending::Failed(Arc::from("no key")),
            ..Row::complete(Role::Assistant, "")
        };
        let mut said = view(&[(Role::User, "one")], None);
        said.settled = said
            .settled
            .iter()
            .cloned()
            .chain([refused, Row::complete(Role::Command, "ls")])
            .collect();
        assert_eq!(last_failure(&turns(&said)), Some("no key"));
    }

    fn question(turn: &Turn) -> Option<&str> {
        turn.question.as_ref().map(|row| row.text.as_ref())
    }

    fn asking_call(open: &ApprovalId) -> ToolCall {
        ToolCall {
            call: Arc::from("call_1"),
            name: Arc::from("bash"),
            arguments: Arc::new(serde_json::json!({ "command": "ls" })),
            at: 0,
            consent: crate::chat::Consent::Asking {
                approval: open.clone(),
                waited: Duration::ZERO,
                open: true,
                each_time: false,
            },
            progress: crate::chat::Progress::Running,
            shortened: crate::chat::Shortened::default(),
            fact: None,
            agent: None,
        }
    }

    #[test]
    fn the_first_question_of_a_turn_is_the_first_call_that_asks() {
        let rows = [(Role::User, "write notes.txt")];
        let mut running = view(&rows, Some(""));
        let first = |view: &ChatView| turns(view).last().and_then(Turn::first_asked);
        assert_eq!(first(&running), None);

        let (own, agents) = (ApprovalId::new(), ApprovalId::new());
        if let Some(live) = running.live.as_mut() {
            live.for_agents = vec![asking_call(&agents)].into();
        }
        assert_eq!(first(&running), Some(Asked::Call(agents.clone())));

        // The chat's own calls stand before those of its agents, and one
        // that was answered asks no more.
        let answered = ToolCall {
            consent: crate::chat::Consent::Allowed,
            ..asking_call(&ApprovalId::new())
        };
        if let Some(live) = running.live.as_mut() {
            live.tools = vec![answered, asking_call(&own)].into();
        }
        assert_eq!(first(&running), Some(Asked::Call(own)));

        if let Some(live) = running.live.as_mut() {
            live.tools = Arc::default();
            live.for_agents = Arc::default();
        }
        assert_eq!(first(&running), None);
    }

    #[test]
    fn a_turn_says_when_it_waits_for_the_persons_answer() {
        let rows = [(Role::User, "write notes.txt")];
        let mut running = view(&rows, Some(""));
        let writing = turns(&running);
        let last = writing.last().expect("a turn");
        assert!(!last.asks());
        assert_eq!(
            last.progress().as_deref(),
            Some("Writing the answer · 0:01")
        );
        assert_eq!(
            last.status().as_deref(),
            Some("Writing the answer · 0:01 · Esc stops")
        );

        if let Some(live) = running.live.as_mut() {
            live.step = Step::Asking;
        }
        let asking = turns(&running);
        let last = asking.last().expect("a turn");
        assert!(last.asks());
        assert_eq!(last.progress().as_deref(), Some("Waiting on you · 0:01"));
        assert_eq!(
            last.status().as_deref(),
            Some("Waiting on you · 0:01 · F6 to answer · Esc stops")
        );

        // One that waits for other requests goes on by itself.
        if let Some(live) = running.live.as_mut() {
            live.step = Step::WaitingForRoom;
        }
        let waiting = turns(&running);
        let last = waiting.last().expect("a turn");
        assert!(last.waits_for_room() && !last.asks());
        assert_eq!(
            last.status().as_deref(),
            Some("Waiting for other requests · 0:01 · Esc stops")
        );
        if let Some(live) = running.live.as_mut() {
            (live.step, live.agents_waiting) = (Step::Working, 2);
        }
        let agents = turns(&running);
        let last = agents.last().expect("a turn");
        assert!(!last.waits_for_room(), "its other agents may be at work");
        assert_eq!(
            last.status().as_deref(),
            Some("Running a tool · 0:01 · 2 agents wait for other requests · Esc stops")
        );

        // A turn that has ended is doing nothing and asks nothing.
        let ended = turns(&view(
            &[(Role::User, "one"), (Role::Assistant, "first")],
            None,
        ));
        let last = ended.last().expect("a turn");
        assert!(!last.asks());
        assert_eq!(last.progress(), None);
    }

    #[test]
    fn a_new_question_adds_a_turn() {
        let shown = turns(&view(
            &[(Role::User, "one"), (Role::Assistant, "first")],
            None,
        ));
        let next = turns(&view(
            &[
                (Role::User, "one"),
                (Role::Assistant, "first"),
                (Role::User, "two"),
            ],
            Some(""),
        ));

        assert_eq!(
            Change::between(&shown, &next),
            Change::Grew {
                added: 1,
                // It no longer offers another try.
                resized: Some(0)
            }
        );
    }

    #[test]
    fn every_try_at_a_question_is_in_its_turn() {
        let rows = [
            (Role::User, "one"),
            (Role::Assistant, "half"),
            (Role::Assistant, "whole"),
        ];
        let tried = turns(&view(&rows, None));
        assert_eq!(tried.len(), 1);
        assert_eq!(question(&tried[0]), Some("one"));
        assert_eq!(tried[0].earlier.len(), 1);
        assert_eq!(&*tried[0].earlier[0].text, "half");
        assert!(matches!(&tried[0].answer, Answer::Settled(row) if &*row.text == "whole"));

        // The try that runs is the answer, and the turn gets taller.
        let stopped = turns(&view(&rows[..2], None));
        let trying = turns(&view(&rows[..2], Some("")));
        assert_eq!(trying.len(), 1);
        assert!(trying[0].is_live());
        assert_eq!(trying[0].earlier.len(), 1);
        assert_eq!(
            Change::between(&stopped, &trying),
            Change::Grew {
                added: 0,
                resized: Some(0)
            }
        );
    }

    #[test]
    fn only_the_last_turn_offers_another_try_and_not_while_one_runs() {
        let rows = [
            (Role::User, "one"),
            (Role::Assistant, "first"),
            (Role::User, "two"),
            (Role::Assistant, "second"),
        ];
        let offers = |turns: &[Turn]| turns.iter().map(|turn| turn.retry).collect::<Vec<_>>();
        assert_eq!(
            offers(&turns(&view(&rows, None))),
            [None, Some(Retry::AskAgain)]
        );
        assert_eq!(offers(&turns(&view(&rows[..3], Some("")))), [None, None]);
        assert_eq!(turns(&view(&[], None)), []);
    }

    #[test]
    fn a_growing_answer_resizes_only_its_own_turn() {
        let shown = turns(&view(&[(Role::User, "one")], Some("fir")));
        let next = turns(&view(&[(Role::User, "one")], Some("first")));

        assert_eq!(
            Change::between(&shown, &next),
            Change::Grew {
                added: 0,
                resized: Some(0)
            }
        );
    }

    #[test]
    fn a_tick_of_the_clock_resizes_nothing() {
        let shown = turns(&view(&[(Role::User, "one")], Some("first")));
        let mut later = view(&[(Role::User, "one")], Some("first"));
        if let Some(live) = later.live.as_mut() {
            live.elapsed = Duration::from_secs(9);
        }

        assert_eq!(
            Change::between(&shown, &turns(&later)),
            Change::Grew {
                added: 0,
                resized: None
            }
        );
    }

    #[test]
    fn a_proposal_that_comes_or_goes_resizes_its_turn() {
        use crate::chat::{About, Proposal};
        let shown = turns(&view(&[(Role::User, "one")], Some("first")));
        let mut asking = view(&[(Role::User, "one")], Some("first"));
        if let Some(live) = asking.live.as_mut() {
            live.proposal = Some(Proposal {
                id: ProposalId::new(),
                about: About::Temperature,
                provider: None,
                now: Arc::from("0.7"),
                to: Arc::from("0.2"),
                reason: Arc::default(),
                can_save: false,
                open: false,
            });
        }
        let asked = turns(&asking);
        let up = asking.live.as_ref().and_then(|live| live.proposal.as_ref());
        let up = up.map(|proposal| &proposal.id);
        assert!(up.is_some_and(|id| asked[0].proposes(id)));
        assert!(!asked[0].proposes(&ProposalId::new()));
        assert!(up.is_some_and(|id| !shown[0].proposes(id)));
        let resized = Change::Grew {
            added: 0,
            resized: Some(0),
        };

        assert_eq!(Change::between(&shown, &asked), resized);
        assert_eq!(Change::between(&asked, &shown), resized);

        // Its buttons begin to take an answer: nothing changes height.
        if let Some(proposal) = asking.live.as_mut().and_then(|live| live.proposal.as_mut()) {
            proposal.open = true;
        }
        assert_eq!(
            Change::between(&asked, &turns(&asking)),
            Change::Grew {
                added: 0,
                resized: None
            }
        );
    }

    #[test]
    fn a_finished_answer_resizes_its_turn_for_the_receipt() {
        let shown = turns(&view(&[(Role::User, "one")], Some("first")));
        let next = turns(&view(
            &[(Role::User, "one"), (Role::Assistant, "first")],
            None,
        ));

        assert_eq!(
            Change::between(&shown, &next),
            Change::Grew {
                added: 0,
                resized: Some(0)
            }
        );
    }

    #[test]
    fn a_shorter_list_is_a_different_conversation() {
        let shown = turns(&view(&[(Role::User, "one"), (Role::User, "two")], None));

        assert_eq!(Change::between(&shown, &[]), Change::Replaced { count: 0 });
    }

    #[test]
    fn the_status_row_names_the_step_and_the_time() {
        let turns = turns(&view(&[(Role::User, "one")], Some("fir")));

        assert_eq!(
            turns[0].status().as_deref(),
            Some("Writing the answer · 0:01 · Esc stops")
        );
    }

    #[test]
    fn the_status_row_of_a_stopped_turn_offers_no_second_stop() {
        let mut stopping = view(&[(Role::User, "one")], Some(""));
        if let Some(live) = stopping.live.as_mut() {
            live.step = Step::Stopping;
        }
        assert_eq!(
            turns(&stopping)[0].status().as_deref(),
            Some("Stopping · 0:01")
        );
    }

    #[test]
    fn only_the_last_answer_says_why_it_failed() {
        let refused = Row {
            ending: Ending::Failed(Arc::from("this model does not take the effort \"none\"")),
            ..Row::complete(Role::Assistant, "")
        };
        let mut said = view(&[(Role::User, "one")], None);
        said.settled = said.settled.iter().cloned().chain([refused]).collect();

        assert_eq!(
            last_failure(&turns(&said)),
            Some("this model does not take the effort \"none\"")
        );

        // An answer after it clears it, and so does one that is arriving.
        said.settled = said
            .settled
            .iter()
            .cloned()
            .chain([
                Row::complete(Role::User, "two"),
                Row::complete(Role::Assistant, "fine"),
            ])
            .collect();
        assert_eq!(last_failure(&turns(&said)), None);
        assert_eq!(last_failure(&[]), None);
    }

    #[test]
    fn what_was_said_meanwhile_comes_after_its_question_among_what_was_sent() {
        let mut said = view(&[(Role::User, "one"), (Role::Assistant, "first")], None);
        let first = Row {
            said: [Said {
                text: Arc::from("and also"),
                at: 0,
                after: 1,
                attached: crate::mention::Attached::default(),
                skill: None,
            }]
            .into(),
            ..Row::complete(Role::Assistant, "first")
        };
        said.settled = [
            Row::complete(Role::User, "one"),
            first,
            Row::complete(Role::User, "two"),
        ]
        .into();

        let texts: Vec<_> = sent(&turns(&said)).collect();
        assert_eq!(
            texts.iter().map(|text| &**text).collect::<Vec<_>>(),
            ["one", "and also", "two"]
        );
    }

    #[test]
    fn an_empty_conversation_has_no_turns() {
        assert!(turns(&ChatView::default()).is_empty());
    }

    #[test]
    fn a_question_and_its_answer_are_one_turn() {
        let turns = turns(&view(
            &[
                (Role::User, "one"),
                (Role::Assistant, "first"),
                (Role::User, "two"),
                (Role::Assistant, "second"),
            ],
            None,
        ));

        assert_eq!(turns.len(), 2);
        assert_eq!(question(&turns[0]), Some("one"));
        assert_eq!(turns[1].number, 2);
        assert!(matches!(&turns[1].answer, Answer::Settled(row) if row.text.as_ref() == "second"));
    }

    #[test]
    fn the_answer_in_flight_belongs_to_the_last_question() {
        let turns = turns(&view(
            &[
                (Role::User, "one"),
                (Role::Assistant, "first"),
                (Role::User, "two"),
            ],
            Some("sec"),
        ));

        assert_eq!(turns.len(), 2);
        assert!(!turns[0].is_live());
        assert!(turns[1].is_live());
        assert_eq!(question(&turns[1]), Some("two"));
    }

    #[test]
    fn a_question_with_no_answer_yet_is_still_a_turn() {
        let turns = turns(&view(&[(Role::User, "one")], None));

        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].answer, Answer::Missing);
    }

    #[test]
    fn an_answer_with_no_question_gets_its_own_turn() {
        let turns = turns(&view(
            &[(Role::Assistant, "hello"), (Role::User, "one")],
            None,
        ));

        assert_eq!(turns.len(), 2);
        assert_eq!(question(&turns[0]), None);
        assert_eq!(question(&turns[1]), Some("one"));
    }

    #[test]
    fn a_turn_is_found_by_the_name_the_engine_gave_it() {
        let named = |name: &str| Row {
            receipt: Some(crate::chat::Receipt {
                elapsed: std::time::Duration::from_secs(1),
                input_tokens: 1,
                cached_tokens: 0,
                output_tokens: 1,
                incomplete: false,
                turn: Arc::from(name),
                cap: None,
                bill: acton_ai::session::note::Bill::default(),
                agents: acton_ai::session::note::Agents::default(),
            }),
            ..Row::complete(Role::Assistant, "Yes.")
        };
        let question = || Row::complete(Role::User, "Is it?");
        let mut view = view(&[], None);
        // The second question was asked twice.
        view.settled = [
            question(),
            named("turn_a"),
            question(),
            named("turn_b"),
            named("turn_c"),
        ]
        .into();
        let turns = turns(&view);

        assert_eq!(number_of(&turns, "turn_a"), Some(1));
        assert_eq!(number_of(&turns, "turn_b"), Some(2));
        assert_eq!(number_of(&turns, "turn_c"), Some(2));
        assert_eq!(number_of(&turns, "turn_d"), None);
    }
}
