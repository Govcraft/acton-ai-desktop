//! What a person does with the kept questions and what comes of it. This
//! decides and starts nothing itself: it says what is to be done.
//!
//! No model is asked before the person has seen what that would do and has
//! said yes to exactly that.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use acton_ai::eval::{DatasetFile, EvalResults, LineupResults, TrialResult};
use acton_ai::record::ContextAt;
use acton_ai::session::note::NewPlace;
use acton_ai::types::{EvalId, TurnId};

use super::came::{Question, Slow, Trial};
use super::plan::{AskingId, Asks, Choice, Picked, Plan, TIMES_MAX, Whom};
use crate::models::Offer;

/// What was found of the project's kept questions.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Found {
    /// Nobody has looked yet.
    #[default]
    NotYet,
    /// The project keeps none.
    Nothing,
    /// The file with them.
    There(Arc<DatasetFile>),
    /// The file is there and cannot be used, and why.
    Unreadable(Arc<str>),
}

/// How an asking came to its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// Every question was asked as often as planned.
    Finished,
    /// The person stopped it.
    Stopped,
    /// The spend cap was reached, in the engine's words.
    Capped(Arc<str>),
    /// What asked them went down without a word.
    BrokeOff,
}

/// What the engine makes of the answers.
#[derive(Clone, Debug, PartialEq)]
pub enum Results {
    /// Of one model.
    One(Box<EvalResults>),
    /// Of several, side by side.
    Several(Box<LineupResults>),
}

/// What came of an asking.
#[derive(Clone, Debug, PartialEq)]
pub struct Over {
    /// How it ended.
    pub ending: Ending,
    /// What the engine makes of the answers, where it came to say so.
    pub results: Option<Results>,
    /// The file the results are in.
    pub file: Option<PathBuf>,
    /// Why they are not where they should be. With a [file](Self::file) they
    /// are in that one instead.
    pub not_written: Option<Arc<str>>,
}

impl Over {
    /// What the engine makes of the answers of one model.
    #[must_use]
    pub fn of_one(&self) -> Option<&EvalResults> {
        match self.results.as_ref()? {
            Results::One(results) => Some(results),
            Results::Several(_) => None,
        }
    }

    /// What it makes of those of several.
    #[must_use]
    pub fn of_several(&self) -> Option<&LineupResults> {
        match self.results.as_ref()? {
            Results::Several(results) => Some(results),
            Results::One(_) => None,
        }
    }
}

/// Whether a model has its turn. Some answer side by side, and others wait
/// for one another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// It has not been asked anything.
    Waits,
    /// It answers.
    Answers,
    /// It is not asked any more.
    Over,
}

/// A wait for a provider that failed several times in a row. No question
/// goes to the model meanwhile, and then a single one does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    /// The provider, by its name in the setup.
    pub provider: Arc<str>,
    /// When it is asked again.
    pub until: Instant,
    /// Which wait in a row this is, counted from 1.
    pub number: usize,
    /// After how many the rest is not sent.
    pub of: usize,
}

impl Wait {
    /// How much of it is left.
    #[must_use]
    pub fn left(&self, now: Instant) -> Duration {
        self.until.saturating_duration_since(now)
    }
}

/// A model that is asked, with what it answered so far.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    /// The engine's name for its answers.
    pub id: EvalId,
    /// Whether it has its turn.
    pub turn: Turn,
    /// What it waits for before anything else is asked.
    pub wait: Option<Wait>,
    /// The questions, in the order of the file.
    pub questions: Vec<Question>,
    /// The file its results are in.
    pub file: Option<PathBuf>,
    /// Why they are not where they should be. With a [file](Self::file) they
    /// are in that one instead.
    pub not_written: Option<Arc<str>>,
}

impl Asked {
    /// How many of its trials are done with, sent or not.
    #[must_use]
    pub fn done(&self) -> usize {
        self.questions.iter().flat_map(Question::results).count()
    }

    /// How many were not sent, because those before them told that the
    /// provider is down, out of reach or refuses the model.
    #[must_use]
    pub fn not_sent(&self) -> usize {
        self.questions.iter().map(Question::not_sent).sum()
    }

    /// How many of its answers are in.
    #[must_use]
    pub fn answered(&self) -> usize {
        self.done() - self.not_sent()
    }

    /// The answers that take long, each with the question it is to.
    pub fn slow(&self) -> impl Iterator<Item = (&str, &Trial, Slow)> {
        self.questions.iter().flat_map(|question| {
            let trials = question.trials.iter();
            trials.filter_map(|trial| Some((&*question.case, trial, trial.slow?)))
        })
    }

    /// Nothing more is asked of it, so nobody waits for anything.
    fn wait_no_more(&mut self) {
        self.wait = None;
        for trial in self.questions.iter_mut().flat_map(|one| &mut one.trials) {
            trial.slow = None;
        }
    }

    /// The records are where the results are, which need not be where they
    /// were written while the questions were asked.
    fn records_beside(&mut self, file: &Path) {
        let trials = self.questions.iter_mut().flat_map(|one| &mut one.trials);
        for trial in trials {
            let result = trial.result.as_ref();
            if let Some(record) = result.and_then(|result| result.record_beside(file)) {
                trial.record = Some(record);
            }
        }
    }
}

/// How many of the models that are asked side by side have all of their
/// answers. Only those keep a result when it is stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Whole {
    /// This many.
    pub models: usize,
    /// Of these.
    pub of: usize,
}

/// How far the person is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    /// They choose how to ask.
    #[default]
    Choosing,
    /// The engine finds out what that would do.
    Preparing,
    /// It would not work, and why.
    NotPlanned(Arc<str>),
    /// The plan waits for their yes. `renewed` says that they gave one, and
    /// `AGENTS.md` had changed since.
    Ready {
        /// What it would do.
        plan: Arc<Plan>,
        /// Whether this takes the place of a plan they said yes to.
        renewed: bool,
    },
    /// They said yes, and what they said it to is looked at once more.
    Starting(Arc<Plan>),
    /// The model answers.
    Asking {
        /// What they said yes to.
        plan: Arc<Plan>,
        /// Whether they want it to stop.
        stopping: bool,
    },
    /// It is over.
    Over {
        /// What they said yes to.
        plan: Arc<Plan>,
        /// What came of it.
        over: Arc<Over>,
    },
}

impl Stage {
    /// Whether the model is asked, or is about to be.
    #[must_use]
    pub const fn asks(&self) -> bool {
        matches!(self, Self::Starting(_) | Self::Asking { .. })
    }
}

/// What the model was sent in one trial.
#[derive(Clone, Debug, PartialEq)]
pub enum Sent {
    /// The record is being read.
    Reading,
    /// This.
    There(Arc<ContextAt>),
    /// The record cannot be read, and why.
    Unreadable(Arc<str>),
}

/// A trial the person looks into.
#[derive(Clone, Debug, PartialEq)]
pub struct Opened {
    /// The trial, by its run.
    pub run: TurnId,
    /// What the model was sent in it.
    pub sent: Sent,
}

/// What a front end shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EvalsView {
    /// What there is to ask.
    pub found: Found,
    /// The jobs of the setup that can ask them, by name.
    pub jobs: Arc<[Arc<str>]>,
    /// The models that can be compared.
    pub offers: Arc<[Offer]>,
    /// What the person chose.
    pub choice: Choice,
    /// How far they are.
    pub stage: Stage,
    /// The models that are asked or were, in the order of the plan.
    pub asked: Arc<[Asked]>,
    /// The places the person said these questions may go to.
    pub settled: Arc<[NewPlace]>,
    /// The trial they look into.
    pub opened: Option<Opened>,
}

impl EvalsView {
    /// How many questions the project keeps.
    #[must_use]
    pub fn kept(&self) -> usize {
        match &self.found {
            Found::There(file) => file.dataset.cases.len(),
            _ => 0,
        }
    }

    /// How many answers are in, of all models.
    #[must_use]
    pub fn answered(&self) -> usize {
        self.asked.iter().map(Asked::answered).sum()
    }

    /// How many trials are done with, of all models, sent or not.
    #[must_use]
    pub fn done(&self) -> usize {
        self.asked.iter().map(Asked::done).sum()
    }

    /// How many were not sent, of all models.
    #[must_use]
    pub fn not_sent(&self) -> usize {
        self.asked.iter().map(Asked::not_sent).sum()
    }

    /// Whether a model waits for its provider.
    #[must_use]
    pub fn waits(&self) -> bool {
        self.asked.iter().any(|asked| asked.wait.is_some())
    }

    /// The questions that are asked or were, with what one model answered.
    #[must_use]
    pub fn questions(&self) -> &[Question] {
        self.asked.first().map_or(&[], |asked| &asked.questions)
    }

    /// The places the plan in sight would have the questions go to, and
    /// that the person has yet to say yes to.
    #[must_use]
    pub fn unsettled(&self) -> Vec<&NewPlace> {
        match &self.stage {
            Stage::Ready { plan, .. } => plan.unsettled(&self.settled),
            _ => Vec::new(),
        }
    }

    /// How many models have a whole result, while several are asked side by
    /// side. What the others answered so far is lost when it is stopped.
    #[must_use]
    pub fn at_stake(&self) -> Option<Whole> {
        let (Stage::Starting(plan) | Stage::Asking { plan, .. }) = &self.stage else {
            return None;
        };
        let Whom::Several { models, .. } = &plan.whom else {
            return None;
        };
        let is_whole = |(asks, asked): &(&Asks, &Asked)| asked.done() >= asks.trials;
        Some(Whole {
            models: models.iter().zip(&*self.asked).filter(is_whole).count(),
            of: models.len(),
        })
    }
}

/// What happens.
#[derive(Clone, Debug)]
pub enum Event {
    /// Something may have changed in the file, or nobody has looked yet.
    LookAgain,
    /// What is in the file.
    Looked(Found),
    /// The person chose how to ask.
    Chose(Choice),
    /// They want to see what it would do.
    PlanWanted,
    /// The engine says what it would do, to the attempt with this number.
    Planned(u64, Result<Arc<Plan>, Arc<str>>),
    /// The questions may go to this place.
    MaySend(NewPlace),
    /// They may not, so the models there are left out.
    LeaveOut(NewPlace),
    /// The person said yes to the plan they see.
    Agreed(AskingId),
    /// What they said yes to was looked at: it still holds, or it does not.
    Checked(AskingId, bool),
    /// The engine began.
    Begun(AskingId),
    /// The engine did not begin, and why.
    NotBegun(AskingId, Arc<str>),
    /// One of several models has its turn.
    ModelBegan(EvalId),
    /// A question goes to the model.
    TrialBegan {
        /// The model it goes to, by the engine's name for its answers.
        id: EvalId,
        /// The question.
        case: Arc<str>,
        /// The trial as it begins.
        trial: Trial,
    },
    /// A question did not go to the model after all, because its provider
    /// is down or out of reach. It does later, or at once.
    TrialPutBack {
        /// The model it was to go to, by the engine's name for its answers.
        id: EvalId,
        /// The question.
        case: Arc<str>,
        /// The run it began as.
        run: TurnId,
    },
    /// A model waits for its provider.
    Waits(EvalId, Wait),
    /// The answer that began as this run takes long.
    TakesLong(TurnId, Slow),
    /// An answer is in, or it is certain that none comes.
    TrialEnded {
        /// The model it is from, by the engine's name for its answers.
        id: EvalId,
        /// The question.
        case: Arc<str>,
        /// What came of it.
        result: Arc<TrialResult>,
    },
    /// One of several models is not asked any more.
    ModelEnded {
        /// The engine's name for its answers.
        id: EvalId,
        /// The file its results are in.
        file: Option<PathBuf>,
        /// Why they are not where they should be.
        not_written: Option<Arc<str>>,
    },
    /// The person wants it to stop.
    StopWanted,
    /// It is over.
    Ended(AskingId, Arc<Over>),
    /// What asked them is gone, and nothing more comes from it.
    WentQuiet(AskingId),
    /// They go back to choosing.
    Back,
    /// They look into a trial.
    Opened(TurnId),
    /// Its record says what the model was sent.
    SentRead(TurnId, Sent),
    /// The record of a trial names these tools as refused for want of a
    /// person.
    RefusedRead(TurnId, Arc<[Arc<str>]>),
}

/// What is to be done about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Read the file with the questions.
    Look,
    /// Let go of what was prepared, and find out what this would do.
    Prepare(u64, Choice),
    /// Look whether what the person said yes to still holds.
    Check(AskingId),
    /// Have the questions asked.
    Begin(AskingId),
    /// Have it stopped.
    Stop,
    /// Let go of what was prepared.
    LetGo,
    /// Read from this record what the model was sent.
    ReadSent(TurnId, PathBuf),
    /// Read from this one which calls were refused.
    ReadRefused(TurnId, PathBuf),
}

/// Everything there is to know about the kept questions of a chat.
#[derive(Clone, Debug, Default)]
pub struct EvalsState {
    found: Found,
    jobs: Arc<[Arc<str>]>,
    offers: Arc<[Offer]>,
    choice: Choice,
    stage: Stage,
    asked: Vec<Asked>,
    settled: Vec<NewPlace>,
    opened: Option<Opened>,
    /// Counts the plans asked for, to know an answer that comes too late.
    attempt: u64,
    /// Whether the plan that is being made takes the place of one the
    /// person said yes to.
    renewing: bool,
}

impl EvalsState {
    /// Nothing known yet but the jobs that could ask and the models that
    /// could answer.
    #[must_use]
    pub fn new(jobs: Arc<[Arc<str>]>, offers: Arc<[Offer]>) -> Self {
        Self {
            jobs,
            offers,
            ..Self::default()
        }
    }

    /// What a front end shows.
    #[must_use]
    pub fn view(&self) -> EvalsView {
        EvalsView {
            found: self.found.clone(),
            jobs: Arc::clone(&self.jobs),
            offers: Arc::clone(&self.offers),
            choice: self.choice.clone(),
            stage: self.stage.clone(),
            asked: Arc::from(self.asked.as_slice()),
            settled: Arc::from(self.settled.as_slice()),
            opened: self.opened.clone(),
        }
    }

    /// The plan that is agreed to, asked or over, if it is the one with
    /// this name.
    fn plan(&self, id: &AskingId) -> Option<Arc<Plan>> {
        match &self.stage {
            Stage::Ready { plan, .. }
            | Stage::Starting(plan)
            | Stage::Asking { plan, .. }
            | Stage::Over { plan, .. }
                if plan.id == *id =>
            {
                Some(Arc::clone(plan))
            }
            _ => None,
        }
    }

    /// Takes in what happened, and says what is to be done about it.
    pub fn apply(&mut self, event: Event) -> Option<Effect> {
        match event {
            Event::LookAgain => Some(Effect::Look),
            Event::Looked(found) => self.looked(found),
            Event::Chose(choice) => self.chose(choice),
            Event::PlanWanted => self.prepare(false),
            Event::Planned(attempt, made) => self.planned(attempt, made),
            Event::MaySend(place) => {
                self.settled.push(place);
                None
            }
            Event::LeaveOut(place) => self.leave_out(&place),
            Event::Agreed(id) => self.agreed(&id),
            Event::Checked(id, holds) => self.checked(&id, holds),
            // A stop that got there first found nothing to stop.
            Event::Begun(id) => {
                self.plan(&id)?;
                matches!(self.stage, Stage::Asking { stopping: true, .. }).then_some(Effect::Stop)
            }
            Event::NotBegun(id, why) => {
                self.plan(&id)?;
                self.asked.clear();
                self.stage = Stage::NotPlanned(why);
                Some(Effect::LetGo)
            }
            Event::ModelBegan(id) => {
                self.asked(&id)?.turn = Turn::Answers;
                None
            }
            Event::TrialBegan { id, case, trial } => {
                self.asked(&id)?.wait = None;
                let trials = &mut self.question(&id, &case)?.trials;
                trials.push(trial);
                trials.sort_by_key(|trial| trial.number);
                None
            }
            Event::TrialPutBack { id, case, run } => {
                let trials = &mut self.question(&id, &case)?.trials;
                trials.retain(|trial| trial.run.as_ref() != Some(&run));
                None
            }
            Event::Waits(id, wait) => {
                self.asked(&id)?.wait = Some(wait);
                None
            }
            Event::TakesLong(run, slow) => {
                let trial = self.trial(&run).filter(|trial| trial.result.is_none())?;
                trial.slow = Some(slow);
                None
            }
            Event::TrialEnded { id, case, result } => self.trial_ended(&id, &case, result),
            Event::ModelEnded {
                id,
                file,
                not_written,
            } => {
                let asked = self.asked(&id)?;
                asked.turn = Turn::Over;
                asked.wait_no_more();
                asked.not_written = not_written;
                if let Some(file) = &file {
                    asked.records_beside(file);
                }
                asked.file = file;
                None
            }
            Event::StopWanted => match &mut self.stage {
                Stage::Asking { stopping, .. } if !*stopping => {
                    *stopping = true;
                    Some(Effect::Stop)
                }
                _ => None,
            },
            Event::Ended(id, over) => {
                let plan = self.plan(&id)?;
                self.asked.iter_mut().for_each(Asked::wait_no_more);
                self.settle_records(&over);
                self.stage = Stage::Over { plan, over };
                Some(Effect::LetGo)
            }
            Event::WentQuiet(id) => self.went_quiet(&id),
            Event::Back => self.back(),
            Event::Opened(run) => self.open(run),
            Event::SentRead(run, sent) => {
                let opened = self.opened.as_mut().filter(|opened| opened.run == run)?;
                opened.sent = sent;
                None
            }
            Event::RefusedRead(run, refused) => {
                if let Some(trial) = self.trial(&run) {
                    trial.refused = refused;
                }
                None
            }
        }
    }

    /// Finds the records again when it is over: the engine may have moved
    /// them with the results.
    fn settle_records(&mut self, over: &Over) {
        let Some(file) = &over.file else {
            return;
        };
        match &over.results {
            Some(Results::Several(results)) => {
                for candidate in &results.finished {
                    let file = candidate.file_beside(file);
                    let asked = candidate.id.as_ref().and_then(|id| self.asked(id));
                    if let (Some(file), Some(asked)) = (file, asked) {
                        asked.records_beside(&file);
                    }
                }
            }
            _ => {
                for asked in &mut self.asked {
                    asked.records_beside(file);
                }
            }
        }
    }

    /// Takes in which questions there are. That some others may go to a
    /// place says nothing about these.
    fn found(&mut self, found: Found) {
        if let (Found::There(before), Found::There(now)) = (&self.found, &found)
            && before != now
        {
            self.settled.clear();
        }
        self.found = found;
    }

    /// A plan for other questions than there are now is not one the person
    /// can say yes to.
    fn looked(&mut self, found: Found) -> Option<Effect> {
        let stale = match (&self.stage, &found) {
            (Stage::Ready { plan, .. }, Found::There(file)) => plan.questions != *file,
            (Stage::Ready { .. }, _) => true,
            _ => false,
        };
        self.found(found);
        if stale { self.back() } else { None }
    }

    fn chose(&mut self, choice: Choice) -> Option<Effect> {
        if self.stage.asks() {
            return None;
        }
        let choice = Choice {
            times: choice.times.clamp(1, TIMES_MAX),
            ..choice
        };
        let only_on_the_plan = Choice {
            compares: self.choice.compares,
            in_copies: self.choice.in_copies,
            ..choice.clone()
        } == self.choice;
        self.choice = choice;
        // These two are chosen on the plan itself, so there is one again. The
        // copies are also given up where they kept it from being made.
        if only_on_the_plan && matches!(self.stage, Stage::Ready { .. } | Stage::NotPlanned(_)) {
            return self.prepare(false);
        }
        self.back()
    }

    /// The models at this place go from the plan in sight, and from what
    /// the person picked.
    fn leave_out(&mut self, place: &NewPlace) -> Option<Effect> {
        let Stage::Ready { plan, .. } = &self.stage else {
            return None;
        };
        let stay = |(pick, asks): (&Picked, &Asks)| (!asks.goes_to(place)).then(|| pick.clone());
        let picks = self.choice.models.iter().zip(plan.models());
        self.choice.models = picks.filter_map(stay).collect();
        self.prepare(false).or_else(|| self.back())
    }

    fn prepare(&mut self, renewing: bool) -> Option<Effect> {
        if (self.stage.asks() && !renewing) || self.choice.lacks().is_some() {
            return None;
        }
        self.attempt += 1;
        self.renewing = renewing;
        self.stage = Stage::Preparing;
        self.asked.clear();
        self.opened = None;
        Some(Effect::Prepare(self.attempt, self.choice.clone()))
    }

    /// Whether several models are to answer.
    #[must_use]
    pub const fn compares_models(&self) -> bool {
        self.choice.several
    }

    /// Whether the plan with this number is still waited for.
    #[must_use]
    pub fn awaits(&self, attempt: u64) -> bool {
        attempt == self.attempt && self.stage == Stage::Preparing
    }

    fn planned(&mut self, attempt: u64, made: Result<Arc<Plan>, Arc<str>>) -> Option<Effect> {
        if !self.awaits(attempt) {
            return None;
        }
        self.stage = match made {
            Ok(plan) => {
                self.found(Found::There(Arc::clone(&plan.questions)));
                Stage::Ready {
                    plan,
                    renewed: self.renewing,
                }
            }
            Err(why) => Stage::NotPlanned(why),
        };
        None
    }

    fn agreed(&mut self, id: &AskingId) -> Option<Effect> {
        let plan = self.plan(id)?;
        let is_ready = matches!(self.stage, Stage::Ready { .. });
        if !is_ready || !plan.unsettled(&self.settled).is_empty() {
            return None;
        }
        self.stage = Stage::Starting(plan);
        Some(Effect::Check(id.clone()))
    }

    fn checked(&mut self, id: &AskingId, holds: bool) -> Option<Effect> {
        let plan = self.plan(id)?;
        if !matches!(self.stage, Stage::Starting(_)) {
            return None;
        }
        if !holds {
            return self.prepare(true);
        }
        let cases = plan.questions.dataset.cases.iter();
        let questions: Vec<Question> = cases
            .map(|case| Question {
                case: Arc::from(case.id.as_str()),
                trials: Vec::new(),
            })
            .collect();
        let turn = match &plan.whom {
            Whom::One { .. } => Turn::Answers,
            Whom::Several { .. } => Turn::Waits,
        };
        let models = plan.models().iter();
        self.asked = models
            .map(|asks| Asked {
                id: asks.id.clone(),
                turn,
                wait: None,
                questions: questions.clone(),
                file: None,
                not_written: None,
            })
            .collect();
        self.stage = Stage::Asking {
            plan,
            stopping: false,
        };
        Some(Effect::Begin(id.clone()))
    }

    /// What had come in stays, and the rest is not waited for.
    fn went_quiet(&mut self, id: &AskingId) -> Option<Effect> {
        let plan = self.plan(id)?;
        if !self.stage.asks() {
            return None;
        }
        self.asked.iter_mut().for_each(Asked::wait_no_more);
        let over = Arc::new(Over {
            ending: Ending::BrokeOff,
            results: None,
            file: None,
            not_written: None,
        });
        self.stage = Stage::Over { plan, over };
        Some(Effect::LetGo)
    }

    fn trial_ended(&mut self, id: &EvalId, case: &str, result: Arc<TrialResult>) -> Option<Effect> {
        let trials = &mut self.question(id, case)?.trials;
        let number = result.trial;
        // One that is not sent need not have begun.
        if result.not_sent && trials.iter().all(|trial| trial.number != number) {
            trials.push(Trial {
                number,
                ..Trial::default()
            });
            trials.sort_by_key(|trial| trial.number);
        }
        let trial = trials.iter_mut().find(|trial| trial.number == number)?;
        // Which calls were refused stands in the record alone.
        let reads = !result.tool_calls.is_empty();
        trial.slow = None;
        if result.not_sent {
            // The engine removed the one it had begun.
            trial.record = None;
        }
        trial.result = Some(result);
        let run = trial.run.clone()?;
        let record = trial.record.clone().filter(|_| reads)?;
        Some(Effect::ReadRefused(run, record))
    }

    fn back(&mut self) -> Option<Effect> {
        if self.stage.asks() {
            return None;
        }
        let holds = matches!(self.stage, Stage::Ready { .. } | Stage::Preparing);
        self.stage = Stage::Choosing;
        self.asked.clear();
        self.opened = None;
        holds.then_some(Effect::LetGo)
    }

    fn open(&mut self, run: TurnId) -> Option<Effect> {
        let record = self.trial(&run)?.record.clone()?;
        self.opened = Some(Opened {
            run: run.clone(),
            sent: Sent::Reading,
        });
        Some(Effect::ReadSent(run, record))
    }

    /// The model whose answers go by this name.
    fn asked(&mut self, id: &EvalId) -> Option<&mut Asked> {
        self.asked.iter_mut().find(|asked| asked.id == *id)
    }

    fn question(&mut self, id: &EvalId, case: &str) -> Option<&mut Question> {
        let mut questions = self.asked(id)?.questions.iter_mut();
        questions.find(|question| &*question.case == case)
    }

    fn trial(&mut self, run: &TurnId) -> Option<&mut Trial> {
        let questions = self.asked.iter_mut().flat_map(|one| &mut one.questions);
        let mut trials = questions.flat_map(|question| &mut question.trials);
        trials.find(|trial| trial.run.as_ref() == Some(run))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

    use acton_ai::types::LineupId;

    use super::super::came::Stands;
    use super::super::plan::tests::{asks, away, pick};
    use super::super::plan::{AskedAs, Lacks};
    use super::super::{came, shelf};
    use super::*;

    fn file(cases: &[&str]) -> Arc<DatasetFile> {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("cases.jsonl");
        let lines = cases.iter().map(|id| {
            format!("{{\"id\":\"{id}\",\"input\":\"hi\",\"expect\":{{\"contains\":[\"a\"]}}}}\n")
        });
        fs::write(&path, lines.collect::<String>()).expect("the file");
        let mut file = DatasetFile::read(&path).expect("kept questions");
        // The same questions are the same, wherever the test wrote them.
        file.info.path = "cases.jsonl".to_owned();
        Arc::new(file)
    }

    /// What asking these questions three times each would do.
    pub(crate) fn plan(cases: &[&str]) -> Arc<Plan> {
        let model = asks("model-a", cases.len() * 3);
        Arc::new(Plan {
            id: model.id.clone().into(),
            questions: file(cases),
            trials: model.trials,
            whom: Whom::One {
                model: Box::new(model),
                notices: Vec::new(),
                compares: true,
            },
            works_in: None,
            times: 3,
            left: None,
            leaves_out_instructions: false,
            keeps_results: true,
        })
    }

    /// What asking them of these models side by side would do.
    pub(crate) fn beside(cases: &[&str], models: Vec<Asks>) -> Arc<Plan> {
        Arc::new(Plan {
            id: LineupId::new().into(),
            trials: models.iter().map(|asks| asks.trials).sum(),
            whom: Whom::Several {
                models,
                notices: Vec::new(),
                temperature: None,
            },
            ..Plan::clone(&plan(cases))
        })
    }

    /// The choice of the models that `plan` asks.
    fn choice_of(plan: &Plan) -> Choice {
        let several = matches!(plan.whom, Whom::Several { .. });
        let picks = plan.models().iter().filter(|_| several);
        Choice {
            several,
            models: picks.map(|asks| pick(&asks.name, None)).collect(),
            ..Choice::default()
        }
    }

    fn over() -> Arc<Over> {
        let results = shelf::tests::results("chat", &["a"]);
        Arc::new(Over {
            ending: Ending::Finished,
            results: Some(Results::One(Box::new(
                serde_json::from_value(results).expect("results as the engine writes them"),
            ))),
            file: None,
            not_written: None,
        })
    }

    /// The attempt a call for a plan started.
    fn attempt(effect: Option<Effect>) -> u64 {
        match effect {
            Some(Effect::Prepare(attempt, _)) => attempt,
            other => panic!("a plan was to be made, not {other:?}"),
        }
    }

    /// One whose person sees `plan`.
    fn ready(plan: &Arc<Plan>) -> EvalsState {
        let mut state = EvalsState::default();
        state.apply(Event::Looked(Found::There(Arc::clone(&plan.questions))));
        state.apply(Event::Chose(choice_of(plan)));
        let attempt = attempt(state.apply(Event::PlanWanted));
        state.apply(Event::Planned(attempt, Ok(Arc::clone(plan))));
        state
    }

    /// One whose questions are asked as `plan` says.
    fn asking(plan: &Arc<Plan>) -> EvalsState {
        let mut state = ready(plan);
        state.apply(Event::Agreed(plan.id.clone()));
        let effect = state.apply(Event::Checked(plan.id.clone(), true));
        assert_eq!(effect, Some(Effect::Begin(plan.id.clone())));
        state
    }

    fn began(plan: &Plan, case: &str, number: usize) -> (TurnId, Event) {
        let run = TurnId::new();
        let trial = Trial {
            number,
            run: Some(run.clone()),
            record: Some(PathBuf::from(format!("{case}-{number}.json"))),
            ..Trial::default()
        };
        let case = Arc::from(case);
        let id = plan.models()[0].id.clone();
        (run, Event::TrialBegan { id, case, trial })
    }

    fn ended(plan: &Plan, case: &str, result: TrialResult) -> Event {
        Event::TrialEnded {
            id: plan.models()[0].id.clone(),
            case: Arc::from(case),
            result: Arc::new(result),
        }
    }

    #[test]
    fn nothing_is_asked_without_a_yes_to_the_plan_in_sight() {
        let plan = plan(&["a"]);
        let mut state = EvalsState::default();

        assert_eq!(state.apply(Event::Agreed(plan.id.clone())), None);
        assert_eq!(state.apply(Event::Checked(plan.id.clone(), true)), None);

        let mut state = ready(&plan);
        assert_eq!(state.apply(Event::Agreed(EvalId::new().into())), None);
        // What they said yes to is looked at once more before it begins.
        let effect = state.apply(Event::Agreed(plan.id.clone()));
        assert_eq!(effect, Some(Effect::Check(plan.id.clone())));
        // A second press starts nothing twice.
        assert_eq!(state.apply(Event::Agreed(plan.id.clone())), None);
    }

    #[test]
    fn a_plan_that_no_longer_holds_is_made_again_and_needs_a_new_yes() {
        let first = plan(&["a"]);
        let mut state = ready(&first);
        state.apply(Event::Agreed(first.id.clone()));

        let attempt = attempt(state.apply(Event::Checked(first.id.clone(), false)));
        let second = plan(&["a"]);
        assert_eq!(
            state.apply(Event::Planned(attempt, Ok(Arc::clone(&second)))),
            None
        );

        let Stage::Ready { plan, renewed } = state.view().stage else {
            panic!("the new plan waits for a yes");
        };
        assert_eq!(plan, second);
        assert!(renewed);
    }

    #[test]
    fn a_plan_that_comes_too_late_is_no_longer_wanted() {
        let mut state = EvalsState::default();
        let first = attempt(state.apply(Event::PlanWanted));
        assert_eq!(state.apply(Event::Back), Some(Effect::LetGo));
        state.apply(Event::Planned(first, Ok(plan(&["a"]))));
        assert_eq!(state.view().stage, Stage::Choosing);

        let second = attempt(state.apply(Event::PlanWanted));
        state.apply(Event::Planned(first, Ok(plan(&["a"]))));
        assert_eq!(state.view().stage, Stage::Preparing);
        state.apply(Event::Planned(second, Err(Arc::from("no such job"))));
        assert_eq!(
            state.view().stage,
            Stage::NotPlanned(Arc::from("no such job"))
        );
    }

    #[test]
    fn a_plan_goes_when_the_choice_or_the_questions_change() {
        let plan = plan(&["a"]);
        let mut state = ready(&plan);
        let choice = Choice {
            times: 500,
            ..Choice::default()
        };
        assert_eq!(state.apply(Event::Chose(choice)), Some(Effect::LetGo));
        assert_eq!(state.view().stage, Stage::Choosing);
        assert_eq!(state.view().choice.times, TIMES_MAX);

        let mut state = ready(&plan);
        let same = Found::There(file(&["a"]));
        assert_eq!(state.apply(Event::Looked(same)), None);
        let more = Found::There(file(&["a", "b"]));
        assert_eq!(state.apply(Event::Looked(more)), Some(Effect::LetGo));
        assert_eq!(state.view().kept(), 2);
        assert_eq!(state.view().stage, Stage::Choosing);
    }

    #[test]
    fn the_comparison_and_the_copies_can_be_changed_on_the_plan() {
        let not_compared = Choice {
            compares: false,
            ..Choice::default()
        };
        let in_copies = Choice {
            in_copies: true,
            ..Choice::default()
        };
        for choice in [not_compared, in_copies] {
            let mut state = ready(&plan(&["a"]));
            let effect = state.apply(Event::Chose(choice.clone()));
            assert!(matches!(effect, Some(Effect::Prepare(_, made)) if made == choice));
            assert_eq!(state.view().stage, Stage::Preparing);
        }
    }

    #[test]
    fn copies_that_can_not_be_made_are_given_up_for_a_new_plan() {
        let mut state = ready(&plan(&["a"]));
        let in_copies = Choice {
            in_copies: true,
            ..Choice::default()
        };
        let attempt = attempt(state.apply(Event::Chose(in_copies)));
        let why: Arc<str> = Arc::from("the folder is in no git repository");
        state.apply(Event::Planned(attempt, Err(why)));
        assert!(matches!(state.view().stage, Stage::NotPlanned(_)));

        let effect = state.apply(Event::Chose(Choice::default()));

        assert!(matches!(effect, Some(Effect::Prepare(_, made)) if made == Choice::default()));
    }

    #[test]
    fn the_answers_fill_the_questions_as_they_come() {
        let plan = plan(&["a", "b"]);
        let mut state = asking(&plan);
        let (_, second) = began(&plan, "b", 2);
        let (run, first) = began(&plan, "b", 1);
        state.apply(second);
        state.apply(first);

        let mut result = came::tests::result(1, false, None);
        assert_eq!(state.apply(ended(&plan, "b", result.clone())), None);
        assert_eq!(state.view().answered(), 1);
        assert_eq!(state.view().questions()[0].stands(), Stands::Unasked);
        assert_eq!(state.view().questions()[1].stands(), Stands::Failed);

        // One that called tools has its record read for refused calls.
        result.tool_calls = vec!["bash".to_owned()];
        let effect = state.apply(ended(&plan, "b", result));
        let record = PathBuf::from("b-1.json");
        assert_eq!(effect, Some(Effect::ReadRefused(run.clone(), record)));
        state.apply(Event::RefusedRead(run, Arc::from([Arc::from("bash")])));
        assert_eq!(state.view().questions()[1].trials[0].refused.len(), 1);
    }

    #[test]
    fn what_another_asking_reports_is_not_taken_for_this_one() {
        let plan = plan(&["a"]);
        let mut state = asking(&plan);
        let (_, stray) = began(&super::tests::plan(&["a"]), "a", 1);

        state.apply(stray);
        state.apply(Event::Ended(EvalId::new().into(), over()));

        assert!(state.view().questions()[0].trials.is_empty());
        assert!(state.view().stage.asks());
    }

    #[test]
    fn it_is_stopped_once_and_ends_when_the_engine_says_so() {
        let plan = plan(&["a"]);
        let mut state = asking(&plan);
        // Nothing else is chosen or planned meanwhile.
        assert_eq!(state.apply(Event::PlanWanted), None);
        assert_eq!(state.apply(Event::Back), None);
        assert_eq!(state.apply(Event::Chose(Choice::default())), None);

        assert_eq!(state.apply(Event::StopWanted), Some(Effect::Stop));
        assert_eq!(state.apply(Event::StopWanted), None);
        // It may have been too early for the engine to stop anything.
        let begun = Event::Begun(plan.id.clone());
        assert_eq!(state.apply(begun), Some(Effect::Stop));
        assert!(state.view().stage.asks());

        let effect = state.apply(Event::Ended(plan.id.clone(), over()));
        assert_eq!(effect, Some(Effect::LetGo));
        assert!(matches!(state.view().stage, Stage::Over { .. }));
        // There is nothing left to let go of.
        assert_eq!(state.apply(Event::Back), None);
        assert!(state.view().asked.is_empty());
    }

    #[test]
    fn an_asking_whose_engine_goes_quiet_ends_with_what_had_come_in() {
        let plan = plan(&["a", "b"]);
        let mut state = asking(&plan);
        let (_, event) = began(&plan, "a", 1);
        state.apply(event);
        state.apply(ended(&plan, "a", came::tests::result(1, true, None)));

        // That of an earlier asking says nothing about this one.
        assert_eq!(state.apply(Event::WentQuiet(EvalId::new().into())), None);
        assert!(state.view().stage.asks());

        let quiet = Event::WentQuiet(plan.id.clone());
        assert_eq!(state.apply(quiet.clone()), Some(Effect::LetGo));
        let view = state.view();
        assert_eq!(view.answered(), 1);
        let Stage::Over { over, .. } = &view.stage else {
            panic!("it is over, not {:?}", view.stage);
        };
        assert_eq!(over.ending, Ending::BrokeOff);

        // One that did say how it ended keeps that.
        let mut state = asking(&plan);
        state.apply(Event::Ended(plan.id.clone(), super::tests::over()));
        assert_eq!(state.apply(quiet), None);
        let Stage::Over { over, .. } = state.view().stage else {
            panic!("it is over");
        };
        assert_eq!(over.ending, Ending::Finished);
    }

    #[test]
    fn records_are_looked_for_beside_the_results() {
        let plan = plan(&["a"]);
        let mut state = asking(&plan);
        let (run, event) = began(&plan, "a", 1);
        state.apply(event);
        let mut result = came::tests::result(1, true, None);
        result.record = Some("records/a-1.json".to_owned());
        state.apply(ended(&plan, "a", result));

        // The engine put them in their place when it was over.
        let done = Over {
            file: Some(PathBuf::from("asking/results.json")),
            ..Over::clone(&over())
        };
        state.apply(Event::Ended(plan.id.clone(), Arc::new(done)));

        let effect = state.apply(Event::Opened(run.clone()));
        let record = PathBuf::from("asking/records/a-1.json");
        assert_eq!(effect, Some(Effect::ReadSent(run, record)));
    }

    #[test]
    fn a_trial_is_opened_from_its_own_record() {
        let plan = plan(&["a"]);
        let mut state = asking(&plan);
        let (run, event) = began(&plan, "a", 1);
        state.apply(event);

        assert_eq!(state.apply(Event::Opened(TurnId::new())), None);
        let effect = state.apply(Event::Opened(run.clone()));
        let record = PathBuf::from("a-1.json");
        assert_eq!(effect, Some(Effect::ReadSent(run.clone(), record)));

        // What was read of one that is no longer looked at is dropped.
        let gone = Sent::Unreadable(Arc::from("gone"));
        state.apply(Event::SentRead(TurnId::new(), gone.clone()));
        assert_eq!(
            state.view().opened.map(|opened| opened.sent),
            Some(Sent::Reading)
        );
        state.apply(Event::SentRead(run, gone.clone()));
        assert_eq!(state.view().opened.map(|opened| opened.sent), Some(gone));
    }

    #[test]
    fn one_that_does_not_begin_says_why() {
        let plan = plan(&["a"]);
        let mut state = asking(&plan);

        let why: Arc<str> = Arc::from("it was started before");
        let effect = state.apply(Event::NotBegun(plan.id.clone(), Arc::clone(&why)));

        assert_eq!(effect, Some(Effect::LetGo));
        assert_eq!(state.view().stage, Stage::NotPlanned(why));
    }

    /// Three models, two of them where the chat's own does not send anything.
    fn three() -> Arc<Plan> {
        let far = |name| away(name, 3, "api.example.com");
        beside(&["a"], vec![asks("near", 3), far("far"), far("farther")])
    }

    /// The one place the plan in sight still asks about.
    fn asked_about(state: &EvalsState) -> NewPlace {
        let view = state.view();
        let open = view.unsettled();
        assert_eq!(open.len(), 1, "one question for each place");
        open[0].clone()
    }

    #[test]
    fn questions_go_to_a_new_place_only_after_a_yes_to_it() {
        let plan = three();
        let mut state = ready(&plan);
        let place = asked_about(&state);

        assert_eq!(state.apply(Event::Agreed(plan.id.clone())), None);
        assert!(matches!(state.view().stage, Stage::Ready { .. }));

        state.apply(Event::MaySend(place));
        assert!(state.view().unsettled().is_empty());
        let effect = state.apply(Event::Agreed(plan.id.clone()));
        assert_eq!(effect, Some(Effect::Check(plan.id.clone())));
    }

    #[test]
    fn a_yes_to_a_place_holds_for_these_questions_only() {
        let plan = three();
        let mut state = ready(&plan);
        let place = asked_about(&state);
        state.apply(Event::MaySend(place));

        // The same questions as before need no second yes.
        state.apply(Event::Looked(Found::There(file(&["a"]))));
        assert_eq!(state.view().settled.len(), 1);
        state.apply(Event::Looked(Found::There(file(&["a", "b"]))));
        assert!(state.view().settled.is_empty());
    }

    #[test]
    fn a_place_that_is_refused_takes_its_models_along() {
        let near = |name| asks(name, 3);
        let models = vec![near("one"), away("far", 3, "a.example.com"), near("two")];
        let mut state = ready(&beside(&["a"], models));

        let place = asked_about(&state);
        let effect = state.apply(Event::LeaveOut(place));

        // The rest is planned anew.
        assert!(matches!(effect, Some(Effect::Prepare(..))));
        let left = [pick("one", None), pick("two", None)];
        assert_eq!(state.view().choice.models, left);

        // With one model left there is nothing to compare.
        let mut state = ready(&three());
        let place = asked_about(&state);
        assert_eq!(state.apply(Event::LeaveOut(place)), Some(Effect::LetGo));
        let view = state.view();
        assert_eq!(view.stage, Stage::Choosing);
        assert_eq!(view.choice.lacks(), Some(Lacks::Another));
    }

    #[test]
    fn nothing_is_planned_for_models_that_cannot_be_compared() {
        let mut state = EvalsState::default();
        let choice = Choice {
            several: true,
            models: vec![pick("local", None)],
            asked_as: AskedAs::Chat,
            ..Choice::default()
        };
        state.apply(Event::Chose(choice));

        assert_eq!(state.apply(Event::PlanWanted), None);
        assert_eq!(state.view().stage, Stage::Choosing);
    }

    #[test]
    fn each_model_has_its_own_answers_and_its_turn() {
        let plan = beside(&["a"], vec![asks("one", 1), asks("two", 1)]);
        let mut state = asking(&plan);
        let (one, two) = (&plan.models()[0], &plan.models()[1]);
        let turns = |state: &EvalsState| -> Vec<Turn> {
            state.view().asked.iter().map(|asked| asked.turn).collect()
        };
        assert_eq!(turns(&state), [Turn::Waits, Turn::Waits]);
        let whole = |models| Some(Whole { models, of: 2 });
        assert_eq!(state.view().at_stake(), whole(0));

        state.apply(Event::ModelBegan(one.id.clone()));
        let (run, event) = began(&plan, "a", 1);
        state.apply(event);
        let mut result = came::tests::result(1, true, None);
        result.record = Some("records/a-1.json".to_owned());
        state.apply(ended(&plan, "a", result));
        assert_eq!(turns(&state), [Turn::Answers, Turn::Waits]);
        assert_eq!(state.view().asked[1].answered(), 0);
        assert_eq!(state.view().at_stake(), whole(1));

        // Its records are beside its own results.
        state.apply(Event::ModelEnded {
            id: one.id.clone(),
            file: Some(PathBuf::from("asking/one/results.json")),
            not_written: None,
        });
        state.apply(Event::ModelBegan(two.id.clone()));
        assert_eq!(turns(&state), [Turn::Over, Turn::Answers]);
        let effect = state.apply(Event::Opened(run.clone()));
        let record = PathBuf::from("asking/one/records/a-1.json");
        assert_eq!(effect, Some(Effect::ReadSent(run, record)));
    }

    fn waits(plan: &Plan, model: usize, number: usize) -> Event {
        let wait = Wait {
            provider: Arc::from("local"),
            until: Instant::now() + Duration::from_secs(30),
            number,
            of: 3,
        };
        Event::Waits(plan.models()[model].id.clone(), wait)
    }

    #[test]
    fn a_question_that_was_put_back_does_not_run_and_is_asked_after_the_wait() {
        let plan = plan(&["a"]);
        let mut state = asking(&plan);
        let (run, event) = began(&plan, "a", 1);
        state.apply(event);
        let (_, other) = began(&plan, "a", 2);
        state.apply(other);

        state.apply(Event::TrialPutBack {
            id: plan.models()[0].id.clone(),
            case: Arc::from("a"),
            run,
        });
        state.apply(waits(&plan, 0, 1));

        let view = state.view();
        let numbers = view.questions()[0].trials.iter().map(|trial| trial.number);
        assert_eq!(numbers.collect::<Vec<_>>(), [2]);
        let wait = view.asked[0].wait.clone().expect("it waits");
        assert_eq!((&*wait.provider, wait.number, wait.of), ("local", 1, 3));
        assert!(wait.left(Instant::now()) <= Duration::from_secs(30));
        assert_eq!(wait.left(wait.until), Duration::ZERO);

        // One that was out before says nothing about the wait.
        state.apply(ended(&plan, "a", came::tests::result(2, true, None)));
        assert!(state.view().waits());
        let (_, again) = began(&plan, "a", 1);
        state.apply(again);
        assert!(!state.view().waits());
        assert_eq!(state.view().questions()[0].trials.len(), 2);
    }

    #[test]
    fn what_was_never_sent_is_no_answer_and_still_done_with() {
        let plan = plan(&["a"]);
        let mut state = asking(&plan);
        let (_, event) = began(&plan, "a", 2);
        state.apply(event);
        state.apply(ended(&plan, "a", came::tests::result(2, true, None)));
        // These two never began, and come in whatever order.
        state.apply(ended(&plan, "a", came::tests::not_sent(3)));
        state.apply(ended(&plan, "a", came::tests::not_sent(1)));

        let view = state.view();
        assert_eq!((view.answered(), view.not_sent(), view.done()), (1, 2, 3));
        let numbers = view.questions()[0].trials.iter().map(|trial| trial.number);
        assert_eq!(numbers.collect::<Vec<_>>(), [1, 2, 3]);
    }

    #[test]
    fn a_question_that_began_and_was_never_sent_has_no_record() {
        let plan = plan(&["a"]);
        let mut state = asking(&plan);
        let (run, event) = began(&plan, "a", 1);
        state.apply(event);
        state.apply(ended(&plan, "a", came::tests::not_sent(1)));

        assert_eq!(state.view().questions()[0].trials[0].record, None);
        assert_eq!(state.apply(Event::Opened(run)), None);
    }

    /// The answers of the first model that take long, by their number.
    fn slow(state: &EvalsState) -> Vec<usize> {
        let view = state.view();
        view.asked[0]
            .slow()
            .map(|(_, trial, _)| trial.number)
            .collect()
    }

    #[test]
    fn an_answer_takes_long_until_it_is_in_or_nobody_waits_for_it() {
        let plan = plan(&["a"]);
        let takes_long = |run: &TurnId| {
            let slow = Slow {
                after: Duration::from_secs(60),
                limit: Duration::from_secs(300),
            };
            Event::TakesLong(run.clone(), slow)
        };
        let mut state = asking(&plan);
        let runs = [1, 2, 3].map(|number| {
            let (run, event) = began(&plan, "a", number);
            state.apply(event);
            run
        });
        assert!(slow(&state).is_empty());
        for run in &runs {
            state.apply(takes_long(run));
        }
        assert_eq!(slow(&state), [1, 2, 3]);

        state.apply(ended(&plan, "a", came::tests::result(1, true, None)));
        // This one crossed with the answer.
        state.apply(takes_long(&runs[0]));
        assert_eq!(slow(&state), [2, 3]);
        state.apply(Event::TrialPutBack {
            id: plan.models()[0].id.clone(),
            case: Arc::from("a"),
            run: runs[1].clone(),
        });
        assert_eq!(slow(&state), [3]);
        // It begins anew.
        state.apply(began(&plan, "a", 2).1);
        assert_eq!(slow(&state), [3]);
        state.apply(Event::Ended(plan.id.clone(), over()));
        assert!(slow(&state).is_empty());
    }

    #[test]
    fn nobody_waits_once_it_is_over() {
        let one = plan(&["a"]);
        for end in [
            Event::Ended(one.id.clone(), over()),
            Event::WentQuiet(one.id.clone()),
        ] {
            let mut state = asking(&one);
            state.apply(waits(&one, 0, 1));
            // It can be stopped meanwhile.
            assert_eq!(state.apply(Event::StopWanted), Some(Effect::Stop));
            state.apply(end);
            assert!(!state.view().waits());
        }

        // Each of several models waits for its own provider.
        let plan = beside(&["a"], vec![asks("one", 1), asks("two", 1)]);
        let mut state = asking(&plan);
        state.apply(waits(&plan, 0, 1));
        state.apply(waits(&plan, 1, 2));
        state.apply(Event::ModelEnded {
            id: plan.models()[0].id.clone(),
            file: None,
            not_written: None,
        });
        let view = state.view();
        let numbers = view.asked.iter().map(|asked| asked.wait.as_ref());
        let numbers = numbers.map(|wait| wait.map(|wait| wait.number));
        assert_eq!(numbers.collect::<Vec<_>>(), [None, Some(2)]);
    }

    #[test]
    fn nothing_is_at_stake_while_one_model_answers() {
        let mut state = asking(&plan(&["a"]));
        assert_eq!(state.view().at_stake(), None);
        state.apply(Event::StopWanted);
        assert_eq!(state.view().at_stake(), None);
        assert_eq!(ready(&three()).view().at_stake(), None);
    }
}
