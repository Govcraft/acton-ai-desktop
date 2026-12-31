//! Every model the person can have answer, and what the window says about
//! each: where its requests go and whether it is sent a reasoning effort.
//!
//! Everything here is a pure function of the setup, the sign-in and the
//! engine that runs. The window draws the result and decides nothing.
//!
//! Where a model's requests go and which efforts they can carry are the
//! engine's to say, and the app asks it both ways it answers. For a
//! provider of the engine that runs, [`as_running`] takes them from the
//! engine's own list, [`ActonAI::providers`](acton_ai::prelude::ActonAI::providers).
//! A model that is listed before any engine has it, such as one of the
//! plan's right after a sign-in, gets them from the same functions the
//! engine fills that list with ([`of_setup`], [`of_plan`]). The app works
//! out none of it from an address itself.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::config::ActonAIConfig;
use acton_ai::llm::{ProviderConfig, ReasoningEffort, SamplingParams};
use acton_ai::memory::ContextWindowSource;
use acton_ai::providers::{self, ProviderInfo, ProviderLocation};
use acton_ai::session::note::{AnsweredBy, Dollars, NewPlace, Sent, TokenCap, new_place};

use crate::account::{AccountView, Choice, Effort, Further, Models, Phase, PlanModel};
use crate::caps::Caps;
use crate::number::Finite;
use crate::scripted;
use crate::setup::further_models;

/// The type a setup gives a provider that uses the person's ChatGPT plan.
const SIGNED_TYPE: &str = "chatgpt";

/// What the names of the plan's providers start with.
const PLAN_PREFIX: &str = "chatgpt plan: ";

/// The name one of the plan's models goes by among the engine's providers.
///
/// A provider serves one model, so each of the plan's models is a provider
/// of its own. A provider of that name in the setup gives way to it.
#[must_use]
pub fn plan_provider(model: &str) -> String {
    format!("{PLAN_PREFIX}{model}")
}

/// The model of the plan that goes by `provider` among the engine's
/// providers. `None` for a provider that is no model of the plan.
#[must_use]
pub fn plan_model(provider: &str) -> Option<&str> {
    provider
        .strip_prefix(PLAN_PREFIX)
        .filter(|model| !model.is_empty())
}

/// Where a model's requests go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// To this machine and nowhere else.
    Here,
    /// To another machine or a service, and its name.
    Away(String),
    /// The model is part of the app. It sends nothing anywhere.
    BuiltIn,
}

/// What the window says for an address that names no host.
const UNREADABLE: &str = "an address the app cannot read";

/// What the window says for a provider whose client is not the engine's.
const UNKNOWN: &str = "somewhere only its own client knows";

impl Place {
    /// The place the engine says a provider's requests go to.
    ///
    /// Only what the engine calls this machine counts as here. A machine
    /// on the same network is another machine: what is sent to it has left
    /// this one, and it is named by its address. A place the engine cannot
    /// name is somewhere else too, by its own words.
    #[must_use]
    pub fn of(location: &ProviderLocation) -> Self {
        match location {
            ProviderLocation::ThisMachine => Self::Here,
            ProviderLocation::PrivateNetwork { host } | ProviderLocation::Hosted { host } => {
                if host.is_empty() {
                    Self::Away(UNREADABLE.to_owned())
                } else {
                    Self::Away(host.clone())
                }
            }
            // A client somebody supplied, or a kind of place a later
            // engine adds: nothing says it stays here.
            _ => Self::Away(UNKNOWN.to_owned()),
        }
    }

    /// The place of a provider that sends its requests to `base_url`, as
    /// the engine reads the address.
    #[must_use]
    pub fn at(base_url: &str) -> Self {
        Self::of(&ProviderLocation::at(base_url.trim()))
    }

    /// Whether a request stays on this machine.
    #[must_use]
    pub const fn is_here(&self) -> bool {
        matches!(self, Self::Here | Self::BuiltIn)
    }
}

/// Where a model is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A provider of the setup files.
    Setup,
    /// The person's ChatGPT plan, through the app's sign-in.
    Plan,
    /// The model built into the app.
    Script,
}

/// One model the person can have answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The name the engine knows its provider by.
    pub provider: String,
    /// The provider of the setup it is a further model of. `None` for the
    /// main model of a provider, and for a model of no setup.
    pub service: Option<String>,
    /// The model, as a request names it.
    pub model: String,
    /// The name to show for it.
    pub name: String,
    /// Where it is from.
    pub origin: Origin,
    /// Where its requests go.
    pub place: Place,
    /// The reasoning efforts to offer for it, least first, as the engine
    /// knows them: the model's own where they are known, and every level
    /// there is where only the server can say. Empty when it takes none.
    pub efforts: Vec<ReasoningEffort>,
    /// The effort the setup file sets for it, which goes out when the
    /// person picks none.
    pub own_effort: Option<ReasoningEffort>,
    /// Whether its requests need the ChatGPT sign-in.
    pub signed: bool,
}

impl Offer {
    /// The provider of the setup it is reached through, by its name.
    #[must_use]
    pub fn reached_through(&self) -> &str {
        self.service.as_deref().unwrap_or(&self.provider)
    }

    /// What picking it makes the app remember.
    #[must_use]
    pub fn choice(&self) -> Choice {
        match self.origin {
            Origin::Plan => Choice::Plan {
                model: self.model.clone(),
            },
            Origin::Setup => Choice::Provider {
                name: self.provider.clone(),
                further: self.service.clone().map(|provider| Further {
                    provider,
                    model: self.model.clone(),
                }),
            },
            Origin::Script => Choice::Setup,
        }
    }

    /// Whether there is no effort to pick for the model, by the engine's
    /// own check. The engine sends such a model none.
    #[must_use]
    pub fn takes_no_effort(&self) -> bool {
        providers::takes_no_effort(&self.efforts)
    }

    /// Whether a message sent with `effort` is refused, by the engine's own
    /// check. No effort asked for always fits, and a model that takes none
    /// is sent none.
    #[must_use]
    pub fn lacks(&self, effort: Effort) -> bool {
        !self.takes_no_effort()
            && effort.is_some_and(|level| {
                providers::check_effort(&self.model, &self.efforts, level).is_err()
            })
    }

    /// Whether a message sent with `temperature` is refused, by the engine's
    /// own check. It refuses one on a ChatGPT plan. What another service
    /// says to it, only the service knows.
    #[must_use]
    pub fn refuses(&self, temperature: Finite) -> bool {
        self.signed
            && ProviderConfig::chatgpt_plan(&self.model)
                .setting_rules()
                .check(&SamplingParams::new().with_temperature(temperature.get()))
                .is_err()
    }
}

/// The efforts to offer for the model that answers, least first, after the
/// one that leaves it to the model.
///
/// The effort in force is always among them, also when the model has no
/// such level: a pick the person cannot see is one they cannot undo. For a
/// model that is not among the offers every level is offered.
#[must_use]
pub fn levels(answering: Option<&Offer>, picked: Effort) -> Vec<Effort> {
    let taken = answering.map_or(&ReasoningEffort::ALL[..], |offer| {
        if offer.takes_no_effort() {
            &[]
        } else {
            &offer.efforts
        }
    });
    std::iter::once(None)
        .chain(
            ReasoningEffort::ALL
                .into_iter()
                .filter(|level| taken.contains(level) || picked == Some(*level))
                .map(Some),
        )
        .collect()
}

/// A provider of a setup, with the facts the engine gives a provider that
/// is configured this way.
///
/// The efforts are the engine's for the model by its name. An Ollama
/// server says itself which levels a model has, so the engine that runs
/// can know better: see [`as_running`].
fn of_provider(
    name: &str,
    provider: &ProviderConfig,
    own_effort: Option<ReasoningEffort>,
    signed: bool,
) -> Offer {
    Offer {
        provider: name.to_owned(),
        service: None,
        model: provider.model.clone(),
        name: provider.model.clone(),
        origin: Origin::Setup,
        place: if signed {
            Place::Away(PLAN_PLACE.to_owned())
        } else {
            Place::of(&ProviderLocation::of(provider))
        },
        efforts: provider.reasoning_efforts(),
        own_effort,
        signed,
    }
}

/// Where a request on the person's plan goes, as the window names it.
const PLAN_PLACE: &str = "OpenAI, on your ChatGPT plan";

/// The main models of a setup: one for each of its providers. The one with
/// the setup's default comes first and the others follow by name.
///
/// The further models of a provider come from the engine that runs
/// ([`as_running`]), which works out what each takes over from its provider.
#[must_use]
pub fn of_setup(config: &ActonAIConfig) -> Vec<Offer> {
    let mut offers: Vec<Offer> = config
        .providers
        .iter()
        .map(|(name, provider)| {
            let signed = provider.provider_type.eq_ignore_ascii_case(SIGNED_TYPE);
            of_provider(
                name,
                &provider.to_provider_config(),
                provider.reasoning_effort,
                signed,
            )
        })
        .collect();
    let default = config.default_provider.as_deref();
    let has_the_default = |offer: &Offer| {
        default == Some(&offer.provider)
            || config.providers.get(&offer.provider).is_some_and(|entry| {
                further_models(&offer.provider, entry)
                    .any(|(name, _)| default == Some(name.as_str()))
            })
    };
    offers.sort_by_key(|offer| (!has_the_default(offer), offer.provider.clone()));
    offers
}

/// The models of the person's plan, in the order OpenAI lists them.
#[must_use]
pub fn of_plan(models: &[PlanModel]) -> Vec<Offer> {
    models
        .iter()
        .map(|model| on_plan(&model.slug, &model.name))
        .collect()
}

/// One model of the person's plan, shown under `name`.
#[must_use]
pub fn on_plan(model: &str, name: &str) -> Offer {
    Offer {
        provider: plan_provider(model),
        service: None,
        model: model.to_owned(),
        name: name.to_owned(),
        origin: Origin::Plan,
        place: Place::Away(PLAN_PLACE.to_owned()),
        efforts: ProviderConfig::chatgpt_plan(model).reasoning_efforts(),
        own_effort: None,
        signed: true,
    }
}

/// The same models, as the engine that runs lists the ones it has, with the
/// further models of a provider after its main one.
///
/// The engine's list says what the next request will do, so for a provider
/// it has, its word on where requests go and which efforts they carry
/// replaces what was worked out from the setup. A model the engine does
/// not have is left as it is, and so is the plan's own name for where its
/// requests go, and the place of a client the engine cannot speak for:
/// the app's built-in model.
#[must_use]
pub fn as_running(offers: Vec<Offer>, listed: &[ProviderInfo]) -> Vec<Offer> {
    offers
        .into_iter()
        .map(|mut offer| {
            let Some(info) = listed.iter().find(|info| info.name == offer.provider) else {
                return offer;
            };
            offer.efforts.clone_from(&info.reasoning_efforts);
            if !offer.signed && info.location != ProviderLocation::Unknown {
                offer.place = Place::of(&info.location);
            }
            offer
        })
        .flat_map(|offer| {
            let further: Vec<Offer> = listed
                .iter()
                .filter(|info| info.service == offer.provider && info.name != offer.provider)
                .map(|info| further(&offer, info))
                .collect();
            std::iter::once(offer).chain(further)
        })
        .collect()
}

/// A further model of the provider whose main model is `main`, as the
/// engine that runs lists it.
fn further(main: &Offer, info: &ProviderInfo) -> Offer {
    Offer {
        provider: info.name.clone(),
        service: Some(main.provider.clone()),
        model: info.model.clone(),
        name: info.model.clone(),
        efforts: info.reasoning_efforts.clone(),
        // The engine's list of settings says it ([`Menu::reasoning`]).
        own_effort: None,
        ..main.clone()
    }
}

/// How much a model reads at once: its instructions, the chat and its
/// answer together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextWindow {
    /// Its size in tokens, as the engine goes by it.
    pub tokens: usize,
    /// Whether nothing is known of the model, so that the engine goes by a
    /// careful size. The real one is likely larger.
    pub guessed: bool,
}

/// The context windows of the engine that runs, by the names of its
/// providers. One without a window is left out.
#[must_use]
pub fn windows(listed: &[ProviderInfo]) -> BTreeMap<String, ContextWindow> {
    listed
        .iter()
        .filter_map(|info| {
            let (tokens, source) = info.context_window?;
            let guessed = source == ContextWindowSource::Default;
            Some((info.name.clone(), ContextWindow { tokens, guessed }))
        })
        .collect()
}

/// The model built into the app.
#[must_use]
pub fn scripted() -> Offer {
    Offer {
        provider: scripted::PROVIDER.to_owned(),
        service: None,
        model: scripted::MODEL.to_owned(),
        name: scripted::MODEL.to_owned(),
        origin: Origin::Script,
        place: Place::BuiltIn,
        efforts: Vec::new(),
        own_effort: None,
        signed: false,
    }
}

/// What the engine that runs can answer with, and what the setup offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Running {
    /// The models that need no sign-in list: the setup's, or the app's own.
    pub offers: Vec<Offer>,
    /// The names of the providers the engine was started with. Only these
    /// can take over a chat without a new engine.
    pub providers: BTreeSet<String>,
    /// How much each of them reads at once.
    pub windows: BTreeMap<String, ContextWindow>,
    /// What the engine says of each of them, for a chat that moves from one
    /// to another.
    pub listed: Arc<[ProviderInfo]>,
    /// The setup file whose cap in dollars keeps the plan's listed models
    /// out, if it has one.
    pub capped_in: Option<PathBuf>,
    /// The file the setup's cap keeps its count in, if it names one. A
    /// cap without one is counted by the engine that runs, from nothing.
    pub ledger: Option<PathBuf>,
    /// Whether the app can sign in with ChatGPT in this run at all.
    pub signs_in: bool,
    /// The setup file the offers are from, if there is one.
    pub file: Option<PathBuf>,
    /// A setup file that came with the folder and was not read.
    pub unread: Option<PathBuf>,
}

impl Running {
    /// Where the engine sends what `offer` is asked, for a person who agreed
    /// to the place it was shown with. `None` when the engine does not have
    /// it, or sends that somewhere else by now.
    #[must_use]
    pub fn sends_to(&self, offer: &Offer) -> Option<ProviderLocation> {
        let mut listed = self.listed.iter();
        let info = listed.find(|info| info.name == offer.provider)?;
        // The plan and a client somebody supplied keep the app's own name
        // for their place: see `as_running`.
        let is_named_here = offer.signed || info.location == ProviderLocation::Unknown;
        let is_there = is_named_here || Place::of(&info.location) == offer.place;
        is_there.then(|| info.location.clone())
    }

    /// The same, for a list drawn after the setup was given a cap on the
    /// ChatGPT sign-in, which `held` says it has at the next start. That
    /// cap holds the plan's models where one in dollars cannot, so they
    /// are not kept out any more.
    #[must_use]
    pub fn with_the_sign_in(&self, held: bool) -> Cow<'_, Self> {
        if held && self.capped_in.is_some() {
            Cow::Owned(Self {
                capped_in: None,
                ..self.clone()
            })
        } else {
            Cow::Borrowed(self)
        }
    }
}

/// Why a model cannot be picked right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// Its requests need the ChatGPT sign-in, and nobody is signed in with
    /// a plan.
    SignIn,
    /// This setup file has a cap in dollars, which the requests of a model
    /// from the plan's list cannot be counted against.
    Capped(PathBuf),
    /// The same, of a cap that was set while the engine runs.
    CapSetHere,
    /// It needs a new engine, which has to wait for the answer in flight.
    Busy,
}

/// Why a model that waited for an answer to finish did not take over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missed {
    /// It is not in the list any more, as a plan's model after a sign-out.
    Gone,
    /// It is in the list and cannot be picked now.
    Blocked(Blocked),
}

/// What picking a model does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It answers now.
    Answering,
    /// It takes over with the next message.
    Ready,
    /// It takes over with the next message, after the engine was started
    /// again with it. The chat is carried across.
    Restart,
    /// It cannot be picked, and why.
    Blocked(Blocked),
}

/// One line of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The model.
    pub offer: Offer,
    /// What picking it does.
    pub standing: Standing,
    /// Where its tokens stand against the cap on them it reaches first,
    /// when one holds it and the engine has said.
    pub cap: Option<TokenCap>,
    /// What it has spent against a cap in dollars of its own.
    pub spent: Option<Dollars>,
    /// How much it reads at once. `None` for a model the engine that runs
    /// does not have.
    pub window: Option<ContextWindow>,
}

/// What the picker says about the person's ChatGPT plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanNote {
    /// The app does not sign in in this run, so there is nothing to say.
    Absent,
    /// The saved sign-in is still being read.
    Reading,
    /// Signing in cannot be used on this machine, and why.
    Unavailable(String),
    /// Nobody is signed in: signing in would add the plan's models.
    SignedOut,
    /// A sign-in or a sign-out is under way.
    Underway,
    /// Somebody is signed in whose sign-in may not use a plan.
    NoPlan,
    /// OpenAI is being asked for the models.
    Asking,
    /// The models could not be listed, and why.
    Unlisted(String),
    /// The plan offers the app no models.
    Empty,
    /// The models are in the list.
    Listed,
}

/// Everything the picker shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    /// The models, the setup's first.
    pub lines: Vec<Line>,
    /// What there is to say about the plan.
    pub plan: PlanNote,
}

impl Menu {
    /// The line of the model that answers.
    #[must_use]
    pub fn answering(&self) -> Option<&Line> {
        self.lines
            .iter()
            .find(|line| line.standing == Standing::Answering)
    }

    /// The model that answers, by the name to show. The provider it is
    /// reached through is named too when another one has a model of that
    /// name. A model of the plan needs no more, for where it runs is said
    /// beside it.
    #[must_use]
    pub fn who_answers(&self) -> Option<String> {
        let offer = &self.answering()?.offer;
        let through = offer.reached_through();
        let same = |line: &Line| {
            line.offer.model == offer.model && line.offer.reached_through() != through
        };
        let twice = offer.origin == Origin::Setup && self.lines.iter().any(same);
        Some(if twice {
            format!("{} from {through}", offer.name)
        } else {
            offer.name.clone()
        })
    }

    /// The same list, with the caps the engine counts against now: where
    /// each model stands, and no model of the plan's list to pick where
    /// the engine would refuse to start it.
    ///
    /// A cap can be set while the engine runs, so what the setup said at
    /// the start ([`Running::capped_in`]) is not the last word.
    #[must_use]
    pub fn held_to(mut self, caps: &Caps) -> Self {
        for line in &mut self.lines {
            let provider = line.offer.provider.as_str();
            // The engine counts only for the models it was started with. The
            // cap on the sign-in waits for the plan's other ones as well.
            line.cap = caps
                .first
                .get(provider)
                .copied()
                .or_else(|| caps.sign_in.filter(|_| line.offer.origin == Origin::Plan));
            line.spent = caps.spent.get(provider).copied();
            if caps.keeps_the_plan_out()
                && line.offer.origin == Origin::Plan
                && !matches!(
                    line.standing,
                    Standing::Answering | Standing::Blocked(Blocked::SignIn | Blocked::Capped(_))
                )
            {
                line.standing = Standing::Blocked(Blocked::CapSetHere);
            }
        }
        self
    }

    /// The name of a ChatGPT provider of the setup whose cap in tokens is
    /// its own, where the list also has models of the same plan that no
    /// cap holds. A cap is on the provider it names, so somebody who
    /// thinks of it as a cap on their plan has to be told.
    #[must_use]
    pub fn capped_alone(&self) -> Option<&str> {
        self.lines
            .iter()
            .any(|line| line.offer.origin == Origin::Plan && line.cap.is_none())
            .then_some(())?;
        self.lines
            .iter()
            .find(|line| {
                line.offer.origin == Origin::Setup && line.offer.signed && line.cap.is_some()
            })
            .map(|line| line.offer.provider.as_str())
    }

    /// Whether the cap on the ChatGPT sign-in that counts now would end
    /// with a pick from this list. It does where it was set for this run
    /// only, which `kept` says is not so, and a model of the plan's list
    /// needs a new engine.
    #[must_use]
    pub fn ends_the_sign_ins_cap(&self, caps: &Caps, kept: bool) -> bool {
        caps.sign_in.is_some()
            && !kept
            && self.lines.iter().any(|line| {
                line.offer.origin == Origin::Plan
                    && matches!(
                        line.standing,
                        Standing::Restart | Standing::Blocked(Blocked::Busy)
                    )
            })
    }

    /// The menu with the efforts the setup sets as they are now. The file
    /// can be edited while the engine runs, and the engine takes another
    /// effort from it. `of` says what a provider has, and `None` for one
    /// the engine lists none for.
    #[must_use]
    pub fn reasoning(mut self, of: impl Fn(&str) -> Option<Effort>) -> Self {
        for line in &mut self.lines {
            if let Some(effort) = of(&line.offer.provider) {
                line.offer.own_effort = effort;
            }
        }
        self
    }

    /// The line of a provider, by the engine's name for it.
    #[must_use]
    pub fn line(&self, provider: &str) -> Option<&Line> {
        self.lines
            .iter()
            .find(|line| line.offer.provider == provider)
    }

    /// The line a model that waited for an answer takes over through, now
    /// that the answer has finished.
    ///
    /// # Errors
    ///
    /// Says why when it cannot take over: the person signed out meanwhile,
    /// or a spend cap came between.
    pub fn after_waiting(&self, provider: &str) -> Result<&Line, Missed> {
        let line = self.line(provider).ok_or(Missed::Gone)?;
        match &line.standing {
            Standing::Blocked(
                why @ (Blocked::SignIn | Blocked::Capped(_) | Blocked::CapSetHere),
            ) => Err(Missed::Blocked(why.clone())),
            // Still busy means it goes on waiting, which picking it does.
            Standing::Blocked(Blocked::Busy)
            | Standing::Answering
            | Standing::Ready
            | Standing::Restart => Ok(line),
        }
    }
}

/// The picker's lines and its note about the plan.
///
/// `answering` is the engine's name for the provider that answers, and
/// `busy` says whether an answer is in flight.
#[must_use]
pub fn menu(running: &Running, account: Option<&AccountView>, answering: &str, busy: bool) -> Menu {
    let (plan, listed) = plan(running, account);
    let on_plan = account.is_some_and(|account| account.on_plan().is_some());
    let lines = running
        .offers
        .iter()
        .cloned()
        .chain(listed)
        .map(|offer| {
            let standing = standing(&offer, running, answering, on_plan, busy);
            Line {
                window: running.windows.get(&offer.provider).copied(),
                offer,
                standing,
                cap: None,
                spent: None,
            }
        })
        .collect();
    Menu { lines, plan }
}

fn plan(running: &Running, account: Option<&AccountView>) -> (PlanNote, Vec<Offer>) {
    let Some(account) = account.filter(|_| running.signs_in) else {
        return (PlanNote::Absent, Vec::new());
    };
    let note = match &account.phase {
        Phase::Reading => PlanNote::Reading,
        Phase::Unavailable(why) => PlanNote::Unavailable(why.to_string()),
        Phase::SignedOut { .. } => PlanNote::SignedOut,
        Phase::Preparing { .. } | Phase::InBrowser { .. } | Phase::SigningOut { .. } => {
            PlanNote::Underway
        }
        Phase::SignedIn { models, .. } => match models {
            Models::NotAsked => PlanNote::NoPlan,
            Models::Asking => PlanNote::Asking,
            Models::Unlisted(why) => PlanNote::Unlisted(why.to_string()),
            Models::Listed(models) if models.is_empty() => PlanNote::Empty,
            Models::Listed(models) => return (PlanNote::Listed, of_plan(models)),
        },
    };
    (note, Vec::new())
}

fn standing(
    offer: &Offer,
    running: &Running,
    answering: &str,
    on_plan: bool,
    busy: bool,
) -> Standing {
    if offer.provider == answering {
        return Standing::Answering;
    }
    if offer.signed && !on_plan {
        return Standing::Blocked(Blocked::SignIn);
    }
    if running.providers.contains(&offer.provider) {
        return Standing::Ready;
    }
    match &running.capped_in {
        // The setup's own ChatGPT providers are among the engine's. What
        // is left here is a model from the plan's list.
        Some(capped) if offer.signed => Standing::Blocked(Blocked::Capped(capped.clone())),
        _ if busy => Standing::Blocked(Blocked::Busy),
        _ => Standing::Restart,
    }
}

/// Whether a chat that may go to `at` reaches somebody new at `to`.
///
/// The whole chat goes to the model that answers next. A chat that moves
/// to this machine, or between two models of one place, reaches nobody
/// new. One that moves from this machine to a service does, and so does
/// one that moves from one service to another. With no `at` it is not
/// known where the chat may go, and any place but this machine is new.
#[must_use]
pub fn is_new_place(at: Option<&Place>, to: &Place) -> bool {
    !to.is_here() && at != Some(to)
}

/// What the window says for the place of a model it cannot find among
/// the ones it lists.
pub const UNLISTED: &str = "a place the app cannot name";

/// Where a turn that `offer` answers is sent, as a saved chat keeps it.
///
/// A place is kept by what it is, apart from the words the window has
/// for it: this machine, the app itself, the person's plan, or a host by
/// its name as the engine reads it from the address. A place the app
/// only has words for, because the engine could not name it, is kept as
/// not known, and nothing is ever taken to have been sent there before.
#[must_use]
pub fn sent(offer: &Offer) -> Sent {
    match &offer.place {
        Place::Here => Sent::Here,
        Place::BuiltIn => Sent::BuiltIn,
        Place::Away(_) if offer.signed || offer.origin == Origin::Plan => Sent::ChatGptPlan,
        Place::Away(place) if [UNREADABLE, UNKNOWN, UNLISTED, PLAN_PLACE].contains(&&**place) => {
            Sent::Unknown
        }
        Place::Away(host) => Sent::Host(host.clone()),
    }
}

/// The providers among `running` whose answers cost money, by name: the
/// ones the engine has that send to another machine or a service by name.
/// A model on this machine, in the app or on a plan is not one of them.
#[must_use]
pub fn paid(running: &[Offer], has: &BTreeSet<String>) -> Vec<String> {
    let names: BTreeSet<&str> = running
        .iter()
        .filter(|offer| has.contains(&offer.provider))
        .filter(|offer| matches!(sent(offer), Sent::Host(_)))
        .map(|offer| offer.provider.as_str())
        .collect();
    names.into_iter().map(str::to_owned).collect()
}

/// Where each provider of the engine that runs sends its turns, by the
/// provider's name, for the notes a session keeps with its turns.
///
/// `offers` are the models of the setup the engine was started from and
/// `listed` is the engine's own list. A provider of the setup is kept as
/// the window lists it ([`as_running`], [`sent`]), so that a chat's note
/// and the window agree on what the same place is. One of the plan's
/// models is the plan. Any other provider the engine has is where the
/// engine says it is.
#[must_use]
pub fn places(offers: Vec<Offer>, listed: &[ProviderInfo]) -> BTreeMap<String, Sent> {
    placed(
        &as_running(offers, listed),
        listed
            .iter()
            .map(|info| (info.name.as_str(), &info.location)),
    )
}

/// [`places`], from the models as the engine that runs lists them and
/// from each of its providers' names and places.
fn placed<'a>(
    running: &[Offer],
    listed: impl IntoIterator<Item = (&'a str, &'a ProviderLocation)>,
) -> BTreeMap<String, Sent> {
    let mut places: BTreeMap<String, Sent> = running
        .iter()
        .map(|offer| (offer.provider.clone(), sent(offer)))
        .collect();
    for (name, location) in listed {
        if places.contains_key(name) {
            continue;
        }
        let place = if name.starts_with(PLAN_PREFIX) {
            Sent::ChatGptPlan
        } else {
            match Place::of(location) {
                Place::Here => Sent::Here,
                Place::BuiltIn => Sent::BuiltIn,
                Place::Away(place) if [UNREADABLE, UNKNOWN].contains(&&*place) => Sent::Unknown,
                Place::Away(host) => Sent::Host(host),
            }
        };
        places.insert(name.to_owned(), place);
    }
    places
}

/// Where an answer's question went. The engine does not know where a client
/// of the app's own sends anything, and the app does: the built-in model
/// sends nothing anywhere.
#[must_use]
pub fn went_to(by: &AnsweredBy) -> Sent {
    match &by.place {
        Sent::Unknown if by.provider == scripted::PROVIDER => Sent::BuiltIn,
        place => place.clone(),
    }
}

/// The place a saved chat says it was sent to, as the window names
/// places. `None` when the chat does not say.
#[must_use]
pub fn place_of(sent: &Sent) -> Option<Place> {
    match sent {
        Sent::Here => Some(Place::Here),
        Sent::BuiltIn => Some(Place::BuiltIn),
        Sent::Host(host) => Some(Place::Away(host.clone())),
        Sent::ChatGptPlan => Some(Place::Away(PLAN_PLACE.to_owned())),
        // Nor is a place named that this version has no word for.
        _ => None,
    }
}

/// Where a saved chat would be sent, and by which model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaves {
    /// The model that would be sent the chat, by the name it is shown
    /// under. `None` for a model the app cannot find among the listed
    /// ones.
    pub model: Option<String>,
    /// Where its requests go, as the window names it.
    pub place: Place,
    /// The same as the engine tells places apart.
    new: NewPlace,
}

/// The place a saved chat would be sent to with the next message, if the
/// model that answers now goes on with it. `None` when the chat reaches
/// nobody new.
///
/// `last` is where the chat's latest question was sent, as the chat's
/// own record says, and `None` when it does not say. What is new is the
/// engine's to say ([`new_place`]), as for the `acton-ai` command. A model
/// that is not among the listed ones is not known to be here.
#[must_use]
pub fn opens_away(answering: Option<&Offer>, last: Option<&Sent>) -> Option<Leaves> {
    let by = answering.map_or_else(
        || AnsweredBy::new("", "", Sent::Unknown),
        |offer| AnsweredBy::new(&offer.provider, &offer.name, sent(offer)),
    );
    Some(Leaves {
        new: new_place(&by, last)?,
        model: answering.map(|offer| offer.name.clone()),
        place: answering.map_or_else(
            || Place::Away(UNLISTED.to_owned()),
            |offer| offer.place.clone(),
        ),
    })
}

/// What a yes to "send the chat there" is worth once it is given: `None`
/// when the chat may be opened, or what to ask about instead.
///
/// The question named a place. If what answers has changed since and the
/// chat would go somewhere else, the yes was not for that place. Two places
/// that nobody can name are one only when the same provider is there.
#[must_use]
pub fn asks_again(asked: &Leaves, now: Option<Leaves>) -> Option<Leaves> {
    now.filter(|leaves| !leaves.new.is_settled_by(&asked.new))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use acton_ai::session::note::TokenCap;

    use super::*;
    use crate::account::Who;

    fn offered(name: &str, place: Place) -> Offer {
        Offer {
            name: name.to_owned(),
            place,
            ..scripted()
        }
    }

    #[test]
    fn a_yes_counts_where_the_model_was_said_to_run() {
        let config =
            acton_ai::llm::ProviderConfig::openai_compatible("https://api.example.com/v1", "large");
        let running = Running {
            listed: [ProviderInfo::of("cloud", &config)].into(),
            ..Running::default()
        };
        let named = |place| Offer {
            provider: "cloud".to_owned(),
            ..offered("large", place)
        };
        let far = named(Place::Away("api.example.com".to_owned()));
        let to = ProviderLocation::at("https://api.example.com/v1");
        assert_eq!(running.sends_to(&far), Some(to.clone()));
        // The person read another place, or the engine has it no more.
        assert_eq!(running.sends_to(&named(Place::Here)), None);
        assert_eq!(Running::default().sends_to(&far), None);
        // The plan has a name of its own for where it is.
        let plan = Offer {
            signed: true,
            ..named(Place::Away(PLAN_PLACE.to_owned()))
        };
        assert_eq!(running.sends_to(&plan), Some(to));
    }

    #[test]
    fn an_answer_costs_money_from_a_service_or_another_machine_by_name() {
        let named = |provider: &str, place: Place| Offer {
            provider: provider.to_owned(),
            ..offered(provider, place)
        };
        let far = || Place::Away("api.example.com".to_owned());
        let offers = [
            named("zeta", far()),
            named("local", Place::Here),
            named("built-in", Place::BuiltIn),
            // Its requests go on the plan, which is not paid for by the token.
            Offer {
                signed: true,
                ..named("plan", far())
            },
            // A place nobody can name is not guessed about.
            named("somewhere", Place::Away(UNKNOWN.to_owned())),
            // The setup offers it, and the engine that runs has not got it.
            named("not-running", far()),
            named("alpha", far()),
        ];
        let has: BTreeSet<String> = offers
            .iter()
            .map(|offer| offer.provider.clone())
            .filter(|name| name != "not-running")
            .collect();

        // By name, in order.
        assert_eq!(paid(&offers, &has), ["alpha", "zeta"]);
    }

    /// What the question names: the model and the place.
    type Named = (Option<String>, Place);

    fn leaves(model: &str, place: &Place) -> Option<Named> {
        Some((Some(model.to_owned()), place.clone()))
    }

    fn named(leaves: Option<Leaves>) -> Option<Named> {
        leaves.map(|leaves| (leaves.model, leaves.place))
    }

    fn opens_away(answering: Option<&Offer>, last: Option<&Sent>) -> Option<Named> {
        named(super::opens_away(answering, last))
    }

    #[test]
    fn a_saved_chat_is_asked_about_before_it_goes_to_a_model_somewhere_else() {
        // On this machine, or built into the app, nothing leaves.
        assert_eq!(opens_away(Some(&offered("gemma", Place::Here)), None), None);
        assert_eq!(opens_away(Some(&scripted()), None), None);
        // Anywhere else the whole chat would go, so the place is asked
        // about: another machine on the network as much as a service.
        let service = Place::Away(PLAN_PLACE.to_owned());
        assert_eq!(
            opens_away(Some(&offered("gpt", service.clone())), None),
            leaves("gpt", &service)
        );
        let network = Place::at("http://192.168.1.20:11434");
        assert!(!network.is_here());
        assert_eq!(
            opens_away(Some(&offered("llama", network.clone())), None),
            leaves("llama", &network)
        );
        // A model the app cannot find is not known to be here.
        let unlisted = Some((None, Place::Away(UNLISTED.to_owned())));
        assert_eq!(opens_away(None, None), unlisted);
        // Wherever the chat says it was.
        assert_eq!(opens_away(None, Some(&Sent::Here)), unlisted);
    }

    fn host(name: &str) -> Sent {
        Sent::Host(name.to_owned())
    }

    #[test]
    fn a_chat_is_not_asked_about_where_its_latest_question_already_went() {
        let far = offered("far", Place::Away("api.example.com".to_owned()));

        // Its latest question was answered from there: nobody new.
        assert_eq!(opens_away(Some(&far), Some(&host("api.example.com"))), None);
        // From anywhere else, or from nowhere the chat can name, the
        // whole chat would be new there.
        for last in [
            host("api.example.org"),
            Sent::Here,
            Sent::BuiltIn,
            Sent::ChatGptPlan,
            Sent::Unknown,
        ] {
            assert_eq!(
                opens_away(Some(&far), Some(&last)),
                leaves("far", &far.place),
                "{last:?}"
            );
        }
        assert_eq!(opens_away(Some(&far), None), leaves("far", &far.place));
        // A model on this machine is never asked about, wherever the
        // chat has been: nothing leaves.
        let here = offered("gemma", Place::Here);
        assert_eq!(
            opens_away(Some(&here), Some(&host("api.example.com"))),
            None
        );
    }

    #[test]
    fn a_chat_sent_away_and_then_answered_here_is_asked_about_when_opened_with_away() {
        use acton_ai::messages::Message;
        use acton_ai::session::note::{self, AnsweredBy, Kept, Note};
        use acton_ai::types::TurnId;

        let kept = |question: usize, place: Sent| {
            let mut note = Note::default();
            note.answered_by = Some(AnsweredBy::new("", "", place));
            Kept::new(question, TurnId::new(), note)
        };
        let far = offered("far", Place::Away("api.example.com".to_owned()));
        let said = [
            Message::user("one"),
            Message::assistant("1"),
            Message::user("two"),
            Message::assistant("2"),
            Message::user("three"),
            Message::assistant("3"),
        ];
        // Turn one went to api.example.com. Turns two and three stayed on
        // this machine.
        let notes = [
            kept(0, sent(&far)),
            kept(1, Sent::Here),
            kept(2, Sent::Here),
        ];

        // Opened with the model at api.example.com: turns two and three
        // have never been there, so it is asked about.
        let last = note::latest(&said, &notes);
        assert_eq!(last, Some(Sent::Here));
        assert_eq!(
            opens_away(Some(&far), last.as_ref()),
            leaves("far", &far.place)
        );

        // Had the latest turn gone there too, the chat is there already.
        let notes = [
            kept(0, Sent::Here),
            kept(1, Sent::Here),
            kept(2, sent(&far)),
        ];
        let last = note::latest(&said, &notes);
        assert_eq!(opens_away(Some(&far), last.as_ref()), None);

        // And a chat whose latest turn has no note is asked about,
        // whatever the turns before it say.
        let notes = [kept(0, sent(&far)), kept(1, sent(&far))];
        let last = note::latest(&said, &notes);
        assert_eq!(last, None);
        assert_eq!(
            opens_away(Some(&far), last.as_ref()),
            leaves("far", &far.place)
        );
    }

    #[test]
    fn a_place_is_kept_by_what_it_is_and_not_by_what_the_window_calls_it() {
        assert_eq!(sent(&offered("gemma", Place::Here)), Sent::Here);
        assert_eq!(sent(&scripted()), Sent::BuiltIn);
        assert_eq!(
            sent(&offered("far", Place::at("https://api.example.com/v1"))),
            host("api.example.com")
        );
        // The plan, however its provider came to be listed.
        let plan = of_plan(&[PlanModel {
            slug: Arc::from("gpt-5.5"),
            name: Arc::from("GPT-5.5"),
        }]);
        assert_eq!(sent(&plan[0]), Sent::ChatGptPlan);
        let signed = Offer {
            signed: true,
            ..offered("gpt", Place::Away(PLAN_PLACE.to_owned()))
        };
        assert_eq!(sent(&signed), Sent::ChatGptPlan);
        // What the app only has words for is no place a chat was sent to.
        for words in [UNREADABLE, UNKNOWN, UNLISTED] {
            assert_eq!(
                sent(&offered("odd", Place::Away(words.to_owned()))),
                Sent::Unknown
            );
        }

        // And back, for saying where a chat was.
        assert_eq!(place_of(&Sent::Here), Some(Place::Here));
        assert_eq!(place_of(&Sent::BuiltIn), Some(Place::BuiltIn));
        assert_eq!(
            place_of(&host("api.example.com")),
            Some(Place::Away("api.example.com".to_owned()))
        );
        assert_eq!(
            place_of(&Sent::ChatGptPlan),
            Some(Place::Away(PLAN_PLACE.to_owned()))
        );
        assert_eq!(place_of(&Sent::Unknown), None);
    }

    #[test]
    fn each_provider_of_the_engine_has_the_place_its_turns_are_noted_with() {
        let host = |name: &str| ProviderLocation::Hosted {
            host: name.to_owned(),
        };
        let config = setup(
            r#"
            default_provider = "local"
            [providers.local]
            type = "ollama"
            model = "gemma3:27b"
            base_url = "http://127.0.0.1:11434"
            [providers.far]
            type = "openai"
            model = "far-model"
            base_url = "https://api.example.com/v1"
            api_key_env = "FAR_KEY"
            "#,
        );
        let plan = plan_provider("gpt-5.5");
        let here = ProviderLocation::ThisMachine;
        let (far, at_plan, extra) = (
            host("api.example.com"),
            host("chatgpt.com"),
            host("extra.example.com"),
        );
        let running = [
            ("local", &here),
            ("far", &far),
            (plan.as_str(), &at_plan),
            // One the setup did not name.
            ("extra", &extra),
            ("odd", &ProviderLocation::Unknown),
        ];

        let offers = of_setup(&config);
        let by_name = placed(&offers, running);
        assert_eq!(by_name.get("local"), Some(&Sent::Here));
        assert_eq!(by_name.get("far"), Some(&host_sent("api.example.com")));
        assert_eq!(by_name.get(&plan), Some(&Sent::ChatGptPlan));
        assert_eq!(by_name.get("extra"), Some(&host_sent("extra.example.com")));
        assert_eq!(by_name.get("odd"), Some(&Sent::Unknown));

        // The window's word for the same model is the same place.
        let far = offers.iter().find(|offer| offer.provider == "far");
        assert_eq!(far.map(sent).as_ref(), by_name.get("far"));

        let built_in = places(vec![scripted()], &[]);
        assert_eq!(built_in.get(scripted::PROVIDER), Some(&Sent::BuiltIn));
    }

    fn host_sent(name: &str) -> Sent {
        Sent::Host(name.to_owned())
    }

    #[test]
    fn a_yes_counts_only_for_the_place_that_was_asked_about() {
        let at = |provider: &str, place: &str| {
            let offer = Offer {
                provider: provider.to_owned(),
                ..offered(provider, Place::Away(place.to_owned()))
            };
            super::opens_away(Some(&offer), None).expect("it is somewhere else")
        };
        let asked = at("far", "api.example.com");
        // Still the same place, whichever model is there: the chat may go.
        assert_eq!(asks_again(&asked, Some(asked.clone())), None);
        assert_eq!(
            asks_again(&asked, Some(at("another", "api.example.com"))),
            None
        );
        // What answers is on this machine by now: nothing leaves.
        assert_eq!(asks_again(&asked, None), None);
        // What answers changed to another place: that one is asked about.
        let other = at("gpt", PLAN_PLACE);
        assert_eq!(asks_again(&asked, Some(other.clone())), Some(other));

        // Two places nobody can name look the same and may not be.
        let odd = at("odd", UNKNOWN);
        assert_eq!(asks_again(&odd, Some(odd.clone())), None);
        let another = at("another", UNKNOWN);
        assert_eq!(asks_again(&odd, Some(another.clone())), Some(another));
        let unlisted = super::opens_away(None, None).expect("it may be anywhere");
        assert_eq!(asks_again(&unlisted, Some(unlisted.clone())), None);
    }

    fn setup(toml: &str) -> ActonAIConfig {
        acton_ai::config::from_str(toml).expect("the setup parses")
    }

    const TWO: &str = r#"
default_provider = "local"

[providers.local]
type = "ollama"
model = "gemma3"
base_url = "http://127.0.0.1:11434"

[providers.claude]
type = "anthropic"
model = "claude-sonnet"
api_key = "not-a-key"

[providers.box]
type = "openai"
model = "qwen"
base_url = "http://gpu-box.lan:8000/v1"
"#;

    fn signed_in(models: Models) -> AccountView {
        AccountView {
            phase: Phase::SignedIn {
                who: Who {
                    email: Some(Arc::from("dana@example.com")),
                    plan: true,
                    untold: false,
                },
                models,
            },
            notice: None,
        }
    }

    fn listed() -> Models {
        Models::Listed(Arc::from([
            PlanModel {
                slug: Arc::from("gpt-stand-in"),
                name: Arc::from("GPT stand-in"),
            },
            PlanModel {
                slug: Arc::from("gpt-other"),
                name: Arc::from("GPT other"),
            },
        ]))
    }

    fn running(providers: &[&str]) -> Running {
        Running {
            offers: of_setup(&setup(TWO)),
            providers: providers.iter().map(|name| (*name).to_owned()).collect(),
            capped_in: None,
            signs_in: true,
            ..Running::default()
        }
    }

    fn standing_of(menu: &Menu, provider: &str) -> Standing {
        menu.line(provider)
            .unwrap_or_else(|| panic!("{provider} is in the list"))
            .standing
            .clone()
    }

    #[test]
    fn only_this_machine_itself_is_here() {
        for here in [
            "http://127.0.0.1:11434",
            "http://localhost:8080/v1",
            "http://LOCALHOST/v1",
            "http://[::1]:8080/v1",
            "http://models.localhost/v1",
            "127.0.0.1:18892",
            // Every address of this machine, which a request reaches here.
            "http://0.0.0.0:8000",
            " http://127.0.0.1:11434 ",
        ] {
            assert_eq!(Place::at(here), Place::Here, "{here}");
        }
        // A machine on the same network is another machine, and is named.
        for (away, host) in [
            ("https://api.openai.com/v1", "api.openai.com"),
            ("http://192.168.1.20:8000/v1", "192.168.1.20"),
            ("http://gpu-box.lan:8000", "gpu-box.lan"),
            ("http://gpu-box", "gpu-box"),
            ("https://localhost.example.com/v1", "localhost.example.com"),
            ("https://[2001:db8::1]/v1", "2001:db8::1"),
        ] {
            assert_eq!(Place::at(away), Place::Away(host.to_owned()), "{away}");
        }
    }

    #[test]
    fn a_sign_in_in_an_address_is_never_taken_for_the_host_or_shown() {
        assert_eq!(
            Place::at("https://dana:secret@api.example.com/v1"),
            Place::Away("api.example.com".to_owned())
        );
        // What stands before the `@` does not make an address local.
        assert_eq!(
            Place::at("https://localhost@api.example.com/v1"),
            Place::Away("api.example.com".to_owned())
        );
        assert_eq!(Place::at(""), Place::Away(UNREADABLE.to_owned()));
        // Nothing says a client somebody supplied keeps a chat here.
        assert_eq!(
            Place::of(&ProviderLocation::Unknown),
            Place::Away(UNKNOWN.to_owned())
        );
    }

    #[test]
    fn only_the_levels_a_model_has_are_offered() {
        use ReasoningEffort::{High, Low, Minimal};

        let with = |efforts: &[ReasoningEffort]| Offer {
            efforts: efforts.to_vec(),
            ..offered("one", Place::Here)
        };
        let two = with(&[Low, High]);
        assert_eq!(levels(Some(&two), None), [None, Some(Low), Some(High)]);
        assert!(!two.lacks(None));
        assert!(!two.lacks(Some(High)));

        // A pick from another model stays in view, so it can be undone.
        assert!(two.lacks(Some(Minimal)));
        assert_eq!(
            levels(Some(&two), Some(Minimal)),
            [None, Some(Minimal), Some(Low), Some(High)]
        );

        // Nothing to pick from: none is sent, so nothing is refused.
        for bare in [with(&[]), with(&[ReasoningEffort::None])] {
            assert!(bare.takes_no_effort());
            assert!(!bare.lacks(Some(High)));
            assert_eq!(levels(Some(&bare), None), [None]);
            assert_eq!(levels(Some(&bare), Some(High)), [None, Some(High)]);
        }

        // Nothing is known of a model that is not listed.
        assert_eq!(levels(None, None).len(), 1 + ReasoningEffort::ALL.len());
    }

    #[test]
    fn an_effort_the_setup_sets_for_a_provider_is_known() {
        let config = setup(
            r#"
[providers.local]
type = "ollama"
model = "gemma3"
base_url = "http://127.0.0.1:11434"
reasoning_effort = "medium"

[providers.plain]
type = "ollama"
model = "qwen"
base_url = "http://127.0.0.1:11434"
"#,
        );
        let offers = of_setup(&config);

        assert_eq!(offers[0].own_effort, Some(ReasoningEffort::Medium));
        assert_eq!(offers[1].own_effort, None);
    }

    #[test]
    fn a_setup_offers_each_of_its_providers_with_its_facts() {
        let offers = of_setup(&setup(TWO));
        let names: Vec<&str> = offers.iter().map(|offer| offer.provider.as_str()).collect();
        // The setup's default first, then by name.
        assert_eq!(names, ["local", "box", "claude"]);

        let local = &offers[0];
        assert_eq!(local.model, "gemma3");
        assert_eq!(local.place, Place::Here);
        assert_eq!(local.efforts, ReasoningEffort::ALL);
        assert_eq!(
            local.choice(),
            Choice::Provider {
                name: "local".to_owned(),
                further: None,
            }
        );

        // The levels are the model's own where its name says them, and a
        // hosted service is not this machine.
        let claude = &offers[2];
        assert!(claude.efforts.contains(&ReasoningEffort::High));
        assert!(!claude.efforts.contains(&ReasoningEffort::Minimal));
        assert_eq!(claude.place, Place::Away("api.anthropic.com".to_owned()));

        // A machine on the same network is another machine.
        assert_eq!(offers[1].place, Place::Away("gpu-box.lan".to_owned()));
    }

    #[test]
    fn a_line_has_the_context_window_the_engine_goes_by() {
        let window = ContextWindow {
            tokens: 32_000,
            guessed: false,
        };
        let running = Running {
            offers: of_setup(&setup(TWO)),
            windows: BTreeMap::from([("local".to_owned(), window)]),
            ..Running::default()
        };
        let menu = menu(&running, None, "local", false);
        let of = |provider: &str| menu.line(provider).and_then(|line| line.window);

        assert_eq!(of("local"), Some(window));
        // Nothing is said of a model the engine says nothing about.
        assert_eq!(of("box"), None);
    }

    #[test]
    fn a_model_two_providers_have_is_named_with_the_one_that_answers() {
        let offers = of_setup(&setup(
            r#"
[providers.box]
type = "openai"
model = "qwen"
base_url = "http://127.0.0.1:8000/v1"

[providers.local]
type = "ollama"
model = "qwen"

[providers.small]
type = "ollama"
model = "gemma3"
"#,
        ));
        let running = Running {
            offers,
            ..Running::default()
        };
        let named = |provider: &str| menu(&running, None, provider, false).who_answers();

        assert_eq!(named("box").as_deref(), Some("qwen from box"));
        assert_eq!(named("local").as_deref(), Some("qwen from local"));
        assert_eq!(named("small").as_deref(), Some("gemma3"));
        assert_eq!(named("other"), None);
    }

    #[test]
    fn a_provider_of_the_setup_that_uses_the_plan_needs_the_sign_in() {
        let config = setup(
            r#"
[providers.plan]
type = "chatgpt"
model = "gpt-stand-in"
"#,
        );
        let offers = of_setup(&config);
        assert!(offers[0].signed);
        assert_eq!(offers[0].place, Place::Away(PLAN_PLACE.to_owned()));

        let running = Running {
            offers,
            providers: BTreeSet::from(["plan".to_owned()]),
            capped_in: None,
            signs_in: true,
            ..Running::default()
        };
        let signed_out = AccountView {
            phase: Phase::SignedOut { last: None },
            notice: None,
        };
        let menu = menu(&running, Some(&signed_out), "other", false);
        assert_eq!(
            standing_of(&menu, "plan"),
            Standing::Blocked(Blocked::SignIn)
        );
    }

    #[test]
    fn before_signing_in_the_setups_models_are_there_and_the_plan_is_named() {
        let signed_out = AccountView {
            phase: Phase::SignedOut { last: None },
            notice: None,
        };
        let menu = menu(
            &running(&["box", "claude", "local"]),
            Some(&signed_out),
            "local",
            false,
        );
        assert_eq!(menu.plan, PlanNote::SignedOut);
        assert_eq!(menu.lines.len(), 3);
        assert_eq!(standing_of(&menu, "local"), Standing::Answering);
        assert_eq!(standing_of(&menu, "claude"), Standing::Ready);
        assert_eq!(
            menu.answering().map(|line| line.offer.model.as_str()),
            Some("gemma3")
        );
    }

    #[test]
    fn the_plans_models_join_the_list_once_they_are_listed() {
        let account = signed_in(listed());
        // The engine was started with one of the two.
        let menu = menu(
            &running(&["box", "claude", "local", &plan_provider("gpt-stand-in")]),
            Some(&account),
            "local",
            false,
        );
        assert_eq!(menu.plan, PlanNote::Listed);
        assert_eq!(menu.lines.len(), 5);
        assert_eq!(
            standing_of(&menu, &plan_provider("gpt-stand-in")),
            Standing::Ready
        );
        // The other needs an engine that knows it.
        assert_eq!(
            standing_of(&menu, &plan_provider("gpt-other")),
            Standing::Restart
        );
        let other = &menu
            .line(&plan_provider("gpt-other"))
            .expect("it is listed")
            .offer;
        assert_eq!(other.name, "GPT other");
        assert_eq!(
            other.choice(),
            Choice::Plan {
                model: "gpt-other".to_owned()
            }
        );
    }

    #[test]
    fn a_new_engine_waits_for_the_answer_in_flight() {
        let account = signed_in(listed());
        let menu = menu(&running(&["local"]), Some(&account), "local", true);
        assert_eq!(
            standing_of(&menu, &plan_provider("gpt-other")),
            Standing::Blocked(Blocked::Busy)
        );
        // A model the engine has takes over without one, answer or not.
        let menu = menu_of(&["local", "claude"], &account, true);
        assert_eq!(standing_of(&menu, "claude"), Standing::Ready);
    }

    #[test]
    fn a_model_that_waited_takes_over_or_says_why_it_cannot() {
        let account = signed_in(listed());
        let waited = plan_provider("gpt-other");

        // The answer has finished: it takes over the way its line says.
        let menu = menu_of(&["local"], &account, false);
        assert_eq!(
            menu.after_waiting(&waited).map(|line| &line.standing),
            Ok(&Standing::Restart)
        );

        let offer = menu
            .after_waiting(&waited)
            .expect("it is listed")
            .offer
            .clone();

        // The person signed out meanwhile, so the plan's models are gone.
        let signed_out = AccountView {
            phase: Phase::SignedOut { last: None },
            notice: None,
        };
        let menu = menu_of(&["local"], &signed_out, false);
        assert_eq!(menu.after_waiting(&waited).err(), Some(Missed::Gone));

        // One the engine has stays in the list, and needs the sign-in.
        let held = Running {
            offers: vec![offer],
            ..running(&["local", &waited])
        };
        let menu = super::menu(&held, Some(&signed_out), "local", false);
        assert_eq!(
            menu.after_waiting(&waited).err(),
            Some(Missed::Blocked(Blocked::SignIn))
        );

        // A spend cap that came between keeps it out.
        let file = PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml");
        let capped = Running {
            capped_in: Some(file.clone()),
            ..running(&["local"])
        };
        let menu = super::menu(&capped, Some(&account), "local", false);
        assert_eq!(
            menu.after_waiting(&waited).err(),
            Some(Missed::Blocked(Blocked::Capped(file)))
        );
    }

    fn menu_of(providers: &[&str], account: &AccountView, busy: bool) -> Menu {
        menu(&running(providers), Some(account), "local", busy)
    }

    #[test]
    fn a_spend_cap_keeps_the_plans_models_out_and_says_where_it_is() {
        let account = signed_in(listed());
        let file = PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml");
        let capped = Running {
            capped_in: Some(file.clone()),
            ..running(&["box", "claude", "local"])
        };
        let menu = menu(&capped, Some(&account), "local", false);
        assert_eq!(
            standing_of(&menu, &plan_provider("gpt-stand-in")),
            Standing::Blocked(Blocked::Capped(file))
        );
        // The setup's own models are not held back by its cap.
        assert_eq!(standing_of(&menu, "claude"), Standing::Ready);
    }

    #[test]
    fn a_first_cap_set_here_keeps_the_plans_models_out_at_once() {
        let account = signed_in(listed());
        let from_the_list = plan_provider("gpt-stand-in");
        // The engine that runs has the plan's model already.
        let mut running = running(&["local", "plan", &from_the_list]);
        running.offers.push(Offer {
            provider: "plan".to_owned(),
            origin: Origin::Setup,
            signed: true,
            ..scripted()
        });
        let kept_out = Standing::Blocked(Blocked::CapSetHere);
        let listing = || super::menu(&running, Some(&account), "local", false);
        let sign_in = Some(TokenCap::exact(0, 100));

        // Without a cap in dollars nothing keeps them out, and beside one
        // the cap on the sign-in holds them.
        for caps in [
            Caps::default(),
            Caps {
                sign_in,
                ..Caps::default()
            },
            Caps {
                sign_in,
                needs_prices: true,
                ..Caps::default()
            },
        ] {
            let menu = listing().held_to(&caps);
            assert_eq!(standing_of(&menu, &from_the_list), Standing::Ready);
        }
        let in_dollars = Caps {
            needs_prices: true,
            ..Caps::default()
        };
        let menu = listing().held_to(&in_dollars);
        assert_eq!(standing_of(&menu, &from_the_list), kept_out);
        assert_eq!(standing_of(&menu, "local"), Standing::Answering);
        // One that was picked during an answer does not take over.
        assert_eq!(
            menu.after_waiting(&from_the_list).err(),
            Some(Missed::Blocked(Blocked::CapSetHere))
        );
    }

    #[test]
    fn a_cap_on_one_provider_of_the_plan_is_said_to_leave_the_others_free() {
        let account = signed_in(listed());
        let from_the_list = plan_provider("gpt-stand-in");
        let mut running = running(&["local", "plan", &from_the_list]);
        running.offers.push(Offer {
            provider: "plan".to_owned(),
            origin: Origin::Setup,
            signed: true,
            ..scripted()
        });
        let own = |provider: &str| (Arc::<str>::from(provider), TokenCap::exact(0, 100));
        let menu_of =
            |caps: &Caps| super::menu(&running, Some(&account), "local", false).held_to(caps);
        let held_to = |first: &[(Arc<str>, TokenCap)]| {
            menu_of(&Caps {
                first: first.iter().cloned().collect(),
                ..Caps::default()
            })
        };

        let menu = held_to(&[own("plan")]);
        assert_eq!(menu.capped_alone(), Some("plan"));
        // The cap is no reason to keep the others from being picked.
        assert_eq!(standing_of(&menu, &from_the_list), Standing::Ready);
        // One cap on the whole sign-in leaves nothing free, also not a
        // model that the engine was not started with and doesn't count for.
        let whole = TokenCap::exact(40, 90).of_the_whole_sign_in();
        let menu = menu_of(&Caps {
            sign_in: Some(whole),
            first: [own("plan"), (Arc::from(&*from_the_list), whole)].into(),
            ..Caps::default()
        });
        assert_eq!(menu.capped_alone(), None);
        for provider in [&from_the_list, &plan_provider("gpt-other")] {
            assert!(
                menu.line(provider)
                    .and_then(|line| line.cap)
                    .is_some_and(|cap| cap.whole_sign_in),
                "{provider}"
            );
        }
        assert_eq!(menu.line("local").and_then(|line| line.cap), None);
        // Nor is there anything to say of a cap on a provider that is not
        // on the plan, or of none.
        assert_eq!(held_to(&[own("local")]).capped_alone(), None);
        assert_eq!(held_to(&[]).capped_alone(), None);
    }

    #[test]
    fn a_cap_on_the_sign_in_for_this_run_ends_with_a_pick_that_needs_a_start() {
        let account = signed_in(listed());
        let capped = Caps {
            sign_in: Some(TokenCap::exact(10, 40)),
            ..Caps::default()
        };
        let ends = |busy, caps: &Caps, kept| {
            super::menu(&running(&["local"]), Some(&account), "local", busy)
                .held_to(caps)
                .ends_the_sign_ins_cap(caps, kept)
        };

        assert!(ends(false, &capped, false));
        assert!(ends(true, &capped, false));
        // It is in the file, there is none, or nothing needs a start.
        assert!(!ends(false, &capped, true));
        assert!(!ends(false, &Caps::default(), false));
        let alone = super::menu(&running(&["local"]), None, "local", false);
        assert!(!alone.held_to(&capped).ends_the_sign_ins_cap(&capped, false));
    }

    #[test]
    fn a_cap_on_the_sign_in_in_the_setup_lets_the_plans_models_in() {
        let account = signed_in(listed());
        let from_the_list = plan_provider("gpt-stand-in");
        let running = Running {
            capped_in: Some(PathBuf::from("/x")),
            ..running(&["local"])
        };
        let standing = |held| {
            let running = running.with_the_sign_in(held);
            standing_of(
                &super::menu(&running, Some(&account), "local", false),
                &from_the_list,
            )
        };

        assert!(matches!(
            standing(false),
            Standing::Blocked(Blocked::Capped(_))
        ));
        assert_eq!(standing(true), Standing::Restart);
    }

    #[test]
    fn every_state_of_the_sign_in_has_something_to_say() {
        let note = |phase: Phase| {
            menu(
                &running(&["local"]),
                Some(&AccountView {
                    phase,
                    notice: None,
                }),
                "local",
                false,
            )
            .plan
        };
        assert_eq!(note(Phase::Reading), PlanNote::Reading);
        assert_eq!(
            note(Phase::Unavailable(Arc::from("no folder"))),
            PlanNote::Unavailable("no folder".to_owned())
        );
        assert_eq!(
            menu_of(&["local"], &signed_in(Models::Asking), false).plan,
            PlanNote::Asking
        );
        assert_eq!(
            menu_of(&["local"], &signed_in(Models::NotAsked), false).plan,
            PlanNote::NoPlan
        );
        assert_eq!(
            menu_of(
                &["local"],
                &signed_in(Models::Unlisted(Arc::from("offline"))),
                false
            )
            .plan,
            PlanNote::Unlisted("offline".to_owned())
        );
        assert_eq!(
            menu_of(&["local"], &signed_in(Models::Listed(Arc::from([]))), false).plan,
            PlanNote::Empty
        );
        // The scripted model signs in nowhere.
        let scripted = Running {
            offers: vec![scripted()],
            providers: BTreeSet::from([scripted::PROVIDER.to_owned()]),
            capped_in: None,
            signs_in: false,
            ..Running::default()
        };
        let menu = menu(&scripted, None, scripted::PROVIDER, false);
        assert_eq!(menu.plan, PlanNote::Absent);
        assert_eq!(standing_of(&menu, scripted::PROVIDER), Standing::Answering);
    }

    #[test]
    fn a_chat_leaves_when_it_goes_somewhere_it_has_not_been_sent() {
        let offers = of_setup(&setup(TWO));
        let (local, remote, claude) = (&offers[0], &offers[1], &offers[2]);
        let plan = &of_plan(&[PlanModel {
            slug: Arc::from("gpt-stand-in"),
            name: Arc::from("GPT stand-in"),
        }])[0];

        let scripted = &scripted();
        let moves = |from: &Offer, to: &Offer| is_new_place(Some(&from.place), &to.place);

        for (from, to) in [
            (local, claude),
            (local, remote),
            (local, plan),
            (scripted, plan),
            // From one service to another is somewhere new too.
            (claude, plan),
        ] {
            assert!(moves(from, to), "{} to {}", from.name, to.name);
        }
        // Coming home, staying, or another model of the same place is not.
        for (from, to) in [
            (claude, local),
            (local, local),
            (plan, plan),
            (local, scripted),
        ] {
            assert!(!moves(from, to), "{} to {}", from.name, to.name);
        }
        // Not knowing where the chat has been is not a yes.
        assert!(is_new_place(None, &claude.place));
        assert!(!is_new_place(None, &local.place));
    }
}
