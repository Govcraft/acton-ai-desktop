//! What a person does with the kept questions and what comes of it. This
//! decides and starts nothing itself: it says what is to be done.
//!
//! No model is asked before the person has seen what that would do and has
//! said yes to exactly that.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use acton_ai::eval::{DatasetFile, EvalNotice, EvalResults, TrialResult};
use acton_ai::providers::ProviderLocation;
use acton_ai::record::ContextAt;
use acton_ai::types::{EvalId, TurnId};

use super::came::{Question, Trial};
use super::shelf::Earlier;

/// The most times each question can be asked.
pub const TIMES_MAX: usize = 20;

/// How often each is asked unless the person says otherwise. Once says
/// little: a model that is right two times out of three looks right.
const TIMES: usize = 3;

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

/// How the questions are asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AskedAs {
    /// As this chat would ask them, with its model and its settings.
    #[default]
    Chat,
    /// By this job of the setup.
    Job(Arc<str>),
}

/// What the person chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// How they are asked.
    pub asked_as: AskedAs,
    /// How often each is.
    pub times: usize,
    /// Whether the answers are compared with the last ones.
    pub compares: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            asked_as: AskedAs::default(),
            times: TIMES,
            compares: true,
        }
    }
}

/// What asking the questions would do.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The engine's name for this asking.
    pub id: EvalId,
    /// The questions.
    pub questions: Arc<DatasetFile>,
    /// The engine's name for the provider that answers.
    pub provider: Arc<str>,
    /// The model it serves, where the engine knows.
    pub model: Option<Arc<str>>,
    /// The folder the tools work in. `None` when the model has no tools.
    pub works_in: Option<PathBuf>,
    /// What the person ought to know first.
    pub notices: Vec<EvalNotice>,
    /// How many answers there will be.
    pub trials: usize,
    /// How often each question is asked.
    pub times: usize,
    /// How many are asked at the same time.
    pub at_once: usize,
    /// Where the model runs.
    pub location: ProviderLocation,
    /// Whether the engine has a price for it.
    pub priced: bool,
    /// What is left of the spend cap, in millionths of a dollar. `None`
    /// where there is none.
    pub left: Option<u64>,
    /// The last results of the same questions asked the same way.
    pub last: Option<Arc<Earlier>>,
    /// Whether the answers are compared with those.
    pub compares: bool,
    /// Whether the project has an `AGENTS.md` that is left out, because the
    /// person has not said yes to it as it is.
    pub leaves_out_instructions: bool,
    /// Whether the results are kept in a file.
    pub keeps_results: bool,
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

/// What came of an asking.
#[derive(Clone, Debug, PartialEq)]
pub struct Over {
    /// How it ended.
    pub ending: Ending,
    /// What the engine makes of the answers, where it came to say so.
    pub results: Option<EvalResults>,
    /// The file the results are in.
    pub file: Option<PathBuf>,
    /// Why they are not where they should be. With a [file](Self::file) they
    /// are in that one instead.
    pub not_written: Option<Arc<str>>,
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
    /// What the person chose.
    pub choice: Choice,
    /// How far they are.
    pub stage: Stage,
    /// The questions that are asked or were, in the order of the file.
    pub questions: Arc<[Question]>,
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

    /// How many answers are in.
    #[must_use]
    pub fn answered(&self) -> usize {
        let trials = self.questions.iter().flat_map(|question| &question.trials);
        trials.filter(|trial| trial.result.is_some()).count()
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
    /// The person said yes to the plan they see.
    Agreed(EvalId),
    /// What they said yes to was looked at: it still holds, or it does not.
    Checked(EvalId, bool),
    /// The engine began.
    Begun(EvalId),
    /// The engine did not begin, and why.
    NotBegun(EvalId, Arc<str>),
    /// A question goes to the model.
    TrialBegan {
        /// The asking.
        id: EvalId,
        /// The question.
        case: Arc<str>,
        /// The trial as it begins.
        trial: Trial,
    },
    /// An answer is in.
    TrialEnded {
        /// The asking.
        id: EvalId,
        /// The question.
        case: Arc<str>,
        /// What came of it.
        result: Arc<TrialResult>,
    },
    /// The person wants it to stop.
    StopWanted,
    /// It is over.
    Ended(EvalId, Arc<Over>),
    /// What asked them is gone, and nothing more comes from it.
    WentQuiet(EvalId),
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
    Check(EvalId),
    /// Have the questions asked.
    Begin(EvalId),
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
    choice: Choice,
    stage: Stage,
    questions: Vec<Question>,
    opened: Option<Opened>,
    /// Counts the plans asked for, to know an answer that comes too late.
    attempt: u64,
    /// Whether the plan that is being made takes the place of one the
    /// person said yes to.
    renewing: bool,
}

impl EvalsState {
    /// Nothing known yet but the jobs that could ask.
    #[must_use]
    pub fn with_jobs(jobs: Arc<[Arc<str>]>) -> Self {
        Self {
            jobs,
            ..Self::default()
        }
    }

    /// What a front end shows.
    #[must_use]
    pub fn view(&self) -> EvalsView {
        EvalsView {
            found: self.found.clone(),
            jobs: Arc::clone(&self.jobs),
            choice: self.choice.clone(),
            stage: self.stage.clone(),
            questions: Arc::from(self.questions.as_slice()),
            opened: self.opened.clone(),
        }
    }

    /// The plan that is agreed to, asked or over, if it is the one with
    /// this name.
    fn plan(&self, id: &EvalId) -> Option<Arc<Plan>> {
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
            Event::Agreed(id) => self.agreed(&id),
            Event::Checked(id, holds) => self.checked(&id, holds),
            // A stop that got there first found nothing to stop.
            Event::Begun(id) => {
                self.plan(&id)?;
                matches!(self.stage, Stage::Asking { stopping: true, .. }).then_some(Effect::Stop)
            }
            Event::NotBegun(id, why) => {
                self.plan(&id)?;
                self.questions.clear();
                self.stage = Stage::NotPlanned(why);
                Some(Effect::LetGo)
            }
            Event::TrialBegan { id, case, trial } => {
                self.plan(&id)?;
                if let Some(question) = self.question(&case) {
                    question.trials.push(trial);
                    question.trials.sort_by_key(|trial| trial.number);
                }
                None
            }
            Event::TrialEnded { id, case, result } => {
                self.plan(&id)?;
                self.trial_ended(&case, result)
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
                if let Some(file) = &over.file {
                    self.records_beside(file);
                }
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

    /// A plan for other questions than there are now is not one the person
    /// can say yes to.
    fn looked(&mut self, found: Found) -> Option<Effect> {
        let stale = match (&self.stage, &found) {
            (Stage::Ready { plan, .. }, Found::There(file)) => plan.questions != *file,
            (Stage::Ready { .. }, _) => true,
            _ => false,
        };
        self.found = found;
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
        let only_the_comparison = Choice {
            compares: self.choice.compares,
            ..choice.clone()
        } == self.choice;
        self.choice = choice;
        // The comparison is chosen on the plan itself, which stays in sight.
        if only_the_comparison && matches!(self.stage, Stage::Ready { .. }) {
            return self.prepare(false);
        }
        self.back()
    }

    fn prepare(&mut self, renewing: bool) -> Option<Effect> {
        if self.stage.asks() && !renewing {
            return None;
        }
        self.attempt += 1;
        self.renewing = renewing;
        self.stage = Stage::Preparing;
        self.questions.clear();
        self.opened = None;
        Some(Effect::Prepare(self.attempt, self.choice.clone()))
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
                self.found = Found::There(Arc::clone(&plan.questions));
                Stage::Ready {
                    plan,
                    renewed: self.renewing,
                }
            }
            Err(why) => Stage::NotPlanned(why),
        };
        None
    }

    fn agreed(&mut self, id: &EvalId) -> Option<Effect> {
        let plan = self.plan(id)?;
        if !matches!(self.stage, Stage::Ready { .. }) {
            return None;
        }
        self.stage = Stage::Starting(plan);
        Some(Effect::Check(id.clone()))
    }

    fn checked(&mut self, id: &EvalId, holds: bool) -> Option<Effect> {
        let plan = self.plan(id)?;
        if !matches!(self.stage, Stage::Starting(_)) {
            return None;
        }
        if !holds {
            return self.prepare(true);
        }
        let cases = &plan.questions.dataset.cases;
        self.questions = cases
            .iter()
            .map(|case| Question {
                case: Arc::from(case.id.as_str()),
                trials: Vec::new(),
            })
            .collect();
        self.stage = Stage::Asking {
            plan,
            stopping: false,
        };
        Some(Effect::Begin(id.clone()))
    }

    /// What had come in stays, and the rest is not waited for.
    fn went_quiet(&mut self, id: &EvalId) -> Option<Effect> {
        let plan = self.plan(id)?;
        if !self.stage.asks() {
            return None;
        }
        let over = Arc::new(Over {
            ending: Ending::BrokeOff,
            results: None,
            file: None,
            not_written: None,
        });
        self.stage = Stage::Over { plan, over };
        Some(Effect::LetGo)
    }

    fn trial_ended(&mut self, case: &str, result: Arc<TrialResult>) -> Option<Effect> {
        let question = self.question(case)?;
        let mut trials = question.trials.iter_mut();
        let trial = trials.find(|trial| trial.number == result.trial)?;
        // Which calls were refused stands in the record alone.
        let reads = !result.tool_calls.is_empty();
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
        self.questions.clear();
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

    fn question(&mut self, case: &str) -> Option<&mut Question> {
        self.questions
            .iter_mut()
            .find(|question| &*question.case == case)
    }

    fn trial(&mut self, run: &TurnId) -> Option<&mut Trial> {
        let mut trials = self
            .questions
            .iter_mut()
            .flat_map(|question| &mut question.trials);
        trials.find(|trial| trial.run.as_ref() == Some(run))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

    use super::super::came::Stands;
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
        Arc::new(Plan {
            id: EvalId::new(),
            questions: file(cases),
            provider: Arc::from("local"),
            model: Some(Arc::from("model-a")),
            works_in: None,
            notices: Vec::new(),
            trials: cases.len() * 3,
            times: 3,
            at_once: 1,
            location: ProviderLocation::ThisMachine,
            priced: false,
            left: None,
            last: None,
            compares: true,
            leaves_out_instructions: false,
            keeps_results: true,
        })
    }

    fn over() -> Arc<Over> {
        let results = shelf::tests::results("chat", &["a"]);
        Arc::new(Over {
            ending: Ending::Finished,
            results: Some(
                serde_json::from_value(results).expect("results as the engine writes them"),
            ),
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
        let id = plan.id.clone();
        (run, Event::TrialBegan { id, case, trial })
    }

    fn ended(plan: &Plan, case: &str, result: TrialResult) -> Event {
        Event::TrialEnded {
            id: plan.id.clone(),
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
        assert_eq!(state.apply(Event::Agreed(EvalId::new())), None);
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
    fn only_the_comparison_can_be_changed_on_the_plan() {
        let mut state = ready(&plan(&["a"]));
        let choice = Choice {
            compares: false,
            ..Choice::default()
        };

        let effect = state.apply(Event::Chose(choice.clone()));

        assert!(matches!(effect, Some(Effect::Prepare(_, made)) if made == choice));
        assert_eq!(state.view().stage, Stage::Preparing);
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
        assert_eq!(state.view().questions[0].stands(), Stands::Unasked);
        assert_eq!(state.view().questions[1].stands(), Stands::Failed);

        // One that called tools has its record read for refused calls.
        result.tool_calls = vec!["bash".to_owned()];
        let effect = state.apply(ended(&plan, "b", result));
        let record = PathBuf::from("b-1.json");
        assert_eq!(effect, Some(Effect::ReadRefused(run.clone(), record)));
        state.apply(Event::RefusedRead(run, Arc::from([Arc::from("bash")])));
        assert_eq!(state.view().questions[1].trials[0].refused.len(), 1);
    }

    #[test]
    fn what_another_asking_reports_is_not_taken_for_this_one() {
        let plan = plan(&["a"]);
        let mut state = asking(&plan);
        let (_, stray) = began(&super::tests::plan(&["a"]), "a", 1);

        state.apply(stray);
        state.apply(Event::Ended(EvalId::new(), over()));

        assert!(state.view().questions[0].trials.is_empty());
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
        assert!(state.view().questions.is_empty());
    }

    #[test]
    fn an_asking_whose_engine_goes_quiet_ends_with_what_had_come_in() {
        let plan = plan(&["a", "b"]);
        let mut state = asking(&plan);
        let (_, event) = began(&plan, "a", 1);
        state.apply(event);
        state.apply(ended(&plan, "a", came::tests::result(1, true, None)));

        // That of an earlier asking says nothing about this one.
        assert_eq!(state.apply(Event::WentQuiet(EvalId::new())), None);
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
}
