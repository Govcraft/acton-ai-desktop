//! What a person chooses about asking the kept questions, and what that
//! would do.
//!
//! One model can answer them, or several can, side by side. Either way the
//! person sees a [`Plan`] first, and what they say yes to is that plan.

use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::eval::{DatasetFile, EvalNotice, LineupNotice};
use acton_ai::providers::ProviderLocation;
use acton_ai::session::note::NewPlace;
use acton_ai::types::{EvalId, LineupId};

use super::shelf::Earlier;
use crate::account::choice::Effort;
use crate::number::Finite;

/// The most times each question can be asked.
pub const TIMES_MAX: usize = 20;

/// How often each is asked unless the person says otherwise. Once says
/// little: a model that is right two times out of three looks right.
const TIMES: usize = 3;

/// The fewest models that can be compared.
const FEWEST: usize = 2;

/// How the questions are asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AskedAs {
    /// As this chat would ask them, with its model and its settings.
    #[default]
    Chat,
    /// By this job of the setup.
    Job(Arc<str>),
}

/// A model picked to be compared. One model can stand there twice, with two
/// efforts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    /// The engine's name for the provider that serves it.
    pub provider: Arc<str>,
    /// The effort it is asked for. `None` leaves it as it would be: to the
    /// job, the setup file or the model.
    pub effort: Effort,
}

/// What stands in the way of comparing the models that are picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lacks {
    /// There are not two of them.
    Another,
    /// The one at this place is there before, with the same effort.
    Difference(usize),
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
    /// Whether the tools of one model, where they can change files, get a
    /// fresh copy of the project for each answer. Several models always do.
    pub in_copies: bool,
    /// Whether several models answer, side by side.
    pub several: bool,
    /// Those that do. They are kept while one model answers.
    pub models: Vec<Picked>,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            asked_as: AskedAs::default(),
            times: TIMES,
            compares: true,
            in_copies: false,
            several: false,
            models: Vec::new(),
        }
    }
}

impl Choice {
    /// What has to change before anything can be planned.
    #[must_use]
    pub fn lacks(&self) -> Option<Lacks> {
        if !self.several {
            return None;
        }
        let twice = |at: &usize| self.models[..*at].contains(&self.models[*at]);
        match (0..self.models.len()).find(twice) {
            Some(at) => Some(Lacks::Difference(at)),
            None => (self.models.len() < FEWEST).then_some(Lacks::Another),
        }
    }
}

/// The engine's name for an asking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskingId {
    /// Of one model.
    One(EvalId),
    /// Of several.
    Several(LineupId),
}

impl From<EvalId> for AskingId {
    fn from(id: EvalId) -> Self {
        Self::One(id)
    }
}

impl From<LineupId> for AskingId {
    fn from(id: LineupId) -> Self {
        Self::Several(id)
    }
}

/// A model that is asked, and what asking it would do.
#[derive(Clone, Debug, PartialEq)]
pub struct Asks {
    /// The engine's name for its answers.
    pub id: EvalId,
    /// What it is called. No other model of the plan is called that.
    pub name: Arc<str>,
    /// The engine's name for the provider that answers.
    pub provider: Arc<str>,
    /// The model it serves, where the engine knows.
    pub model: Option<Arc<str>>,
    /// How many answers it is asked for.
    pub trials: usize,
    /// How many are asked at the same time.
    pub at_once: usize,
    /// Where the model runs.
    pub location: ProviderLocation,
    /// Whether the engine has a price for it.
    pub priced: bool,
    /// The last results of the same questions asked the same way. Among
    /// several models they are of this one.
    pub last: Option<Arc<Earlier>>,
    /// That the questions would go where one model alone would not send
    /// them, when they would. The person is asked for each such place.
    pub new: Option<NewPlace>,
}

/// Who answers.
#[derive(Clone, Debug, PartialEq)]
pub enum Whom {
    /// One model.
    One {
        /// This one.
        model: Box<Asks>,
        /// What the person ought to know first.
        notices: Vec<EvalNotice>,
        /// Whether the answers are compared with the last ones.
        compares: bool,
    },
    /// Several, side by side.
    Several {
        /// These, in the order the person picked them.
        models: Vec<Asks>,
        /// What the person ought to know first.
        notices: Vec<LineupNotice>,
        /// The chat's temperature, which all of them are asked for.
        temperature: Option<Finite>,
    },
}

/// What asking the questions would do.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The engine's name for this asking.
    pub id: AskingId,
    /// The questions.
    pub questions: Arc<DatasetFile>,
    /// Who answers them.
    pub whom: Whom,
    /// The folder the tools work in. `None` when no model has tools.
    pub works_in: Option<PathBuf>,
    /// How many answers there will be.
    pub trials: usize,
    /// How often each question is asked.
    pub times: usize,
    /// What is left of the spend cap, in millionths of a dollar. `None`
    /// where there is none.
    pub left: Option<u64>,
    /// Whether the project has an `AGENTS.md` that is left out, because the
    /// person has not said yes to it as it is.
    pub leaves_out_instructions: bool,
    /// Whether the results are kept in a file.
    pub keeps_results: bool,
}

impl Plan {
    /// Every model that answers, in the order they were picked.
    #[must_use]
    pub fn models(&self) -> &[Asks] {
        match &self.whom {
            Whom::One { model, .. } => std::slice::from_ref(model.as_ref()),
            Whom::Several { models, .. } => models,
        }
    }

    /// Whether the tools of the one model work in a fresh copy of the
    /// project for each answer. `None` where that is no question: the tools
    /// change no files, or several models answer.
    #[must_use]
    pub fn in_copies(&self) -> Option<bool> {
        let Whom::One { notices, .. } = &self.whom else {
            return None;
        };
        notices.iter().find_map(|notice| match notice {
            EvalNotice::WorksInPlace => Some(false),
            EvalNotice::WorksInCopies { .. } => Some(true),
            _ => None,
        })
    }

    /// The places the questions would go to that the person has not said
    /// yes to, each once.
    #[must_use]
    pub fn unsettled(&self, settled: &[NewPlace]) -> Vec<&NewPlace> {
        let mut open: Vec<&NewPlace> = Vec::new();
        for place in self.models().iter().filter_map(|asks| asks.new.as_ref()) {
            let mut known = settled.iter().chain(open.iter().copied());
            if !known.any(|other| place.is_settled_by(other)) {
                open.push(place);
            }
        }
        open
    }

    /// The models that would send the questions to `place`.
    pub fn at<'a>(&'a self, place: &'a NewPlace) -> impl Iterator<Item = &'a Asks> {
        self.models().iter().filter(|asks| asks.goes_to(place))
    }
}

impl Asks {
    /// Whether it would send the questions to this new place.
    #[must_use]
    pub fn goes_to(&self, place: &NewPlace) -> bool {
        self.new
            .as_ref()
            .is_some_and(|new| new.is_settled_by(place))
    }
}

/// What each of these models is called beside the others: by its own name,
/// the provider where another of them has that name too, and the effort it
/// is asked for. Each is a provider, the name of its model, and an effort.
#[must_use]
pub fn names(models: &[(&str, &str, Effort)]) -> Vec<Arc<str>> {
    models
        .iter()
        .map(|(provider, model, effort)| {
            let is_twin = |other: &&(&str, &str, Effort)| other.1 == *model && other.0 != *provider;
            let from = models.iter().find(is_twin);
            let from = from.map_or_else(String::new, |_| format!(" from {provider}"));
            let effort = effort.map_or_else(String::new, |effort| format!(", effort {effort}"));
            Arc::from(format!("{model}{from}{effort}"))
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use acton_ai::llm::ReasoningEffort;
    use acton_ai::session::note::{AnsweredBy, Sent, new_place};

    use super::*;

    /// A model that would be asked `trials` times on this machine.
    pub(crate) fn asks(name: &str, trials: usize) -> Asks {
        Asks {
            id: EvalId::new(),
            name: Arc::from(name),
            provider: Arc::from("local"),
            model: Some(Arc::from("model-a")),
            trials,
            at_once: 1,
            location: ProviderLocation::ThisMachine,
            priced: false,
            last: None,
            new: None,
        }
    }

    /// The same at a host where one model alone would not send anything.
    pub(crate) fn away(name: &str, trials: usize, host: &str) -> Asks {
        let by = AnsweredBy::new(name, name, Sent::Host(host.to_owned()));
        Asks {
            provider: Arc::from(name),
            model: Some(Arc::from(name)),
            location: ProviderLocation::Hosted {
                host: host.to_owned(),
            },
            new: new_place(&by, Some(&Sent::Here)),
            ..asks(name, trials)
        }
    }

    /// The pick of a provider and an effort.
    pub(crate) fn pick(provider: &str, effort: Effort) -> Picked {
        Picked {
            provider: Arc::from(provider),
            effort,
        }
    }

    #[test]
    fn two_models_or_two_efforts_can_be_compared() {
        let of = |models: &[Picked]| Choice {
            several: true,
            models: models.to_vec(),
            ..Choice::default()
        };
        let high = Some(ReasoningEffort::High);
        let (one, other) = (pick("local", None), pick("far", None));

        assert_eq!(Choice::default().lacks(), None);
        assert_eq!(of(&[]).lacks(), Some(Lacks::Another));
        assert_eq!(of(std::slice::from_ref(&one)).lacks(), Some(Lacks::Another));
        assert_eq!(of(&[one.clone(), other.clone()]).lacks(), None);
        assert_eq!(of(&[one.clone(), pick("local", high)]).lacks(), None);
        let twice = of(&[one.clone(), other, one]);
        assert_eq!(twice.lacks(), Some(Lacks::Difference(2)));
    }

    #[test]
    fn each_model_has_a_name_that_tells_it_from_the_others() {
        let high = Some(ReasoningEffort::High);
        let called = names(&[
            ("local", "gemma", None),
            ("local", "gemma", high),
            ("groq", "luna", None),
            ("open", "luna", high),
        ]);
        let called: Vec<&str> = called.iter().map(AsRef::as_ref).collect();
        assert_eq!(
            called,
            [
                "gemma",
                "gemma, effort high",
                "luna from groq",
                "luna from open, effort high"
            ]
        );
    }
}
