//! The ChatGPT sign-in as a state machine.
//!
//! Nothing here knows about windows, actors, browsers or OpenAI. An
//! [`Event`] goes in, the state changes, and the [`Effect`]s say what the
//! outside world has to do next. Time and identifiers arrive inside the
//! events, so a test can replay any sequence and get the same answer.
//!
//! The account actor is the only caller in the running app. It owns one
//! [`AccountState`], feeds it every message it receives, carries out the
//! effects and publishes [`AccountState::view`] to the window.

use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use mti::prelude::*;

use super::choice::{Choice, Effort, Remembered};

/// Names one attempt to sign in.
///
/// An attempt ends in its own time: the person may finish in the browser
/// minutes after they cancelled in the window and started over. Every
/// report about an attempt carries its name, so a late one never changes
/// what a newer attempt shows.
///
/// Example: `signin_01h455vb4pex5vsknk084sn02q`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AttemptId(MagicTypeId);

impl AttemptId {
    /// The TypeID prefix for sign-in attempts.
    pub const PREFIX: &'static str = "signin";

    /// A fresh, time-sortable identifier.
    #[must_use]
    pub fn new() -> Self {
        Self(Self::PREFIX.create_type_id::<V7>())
    }
}

impl Default for AttemptId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for AttemptId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The account that is signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Who {
    /// The account's email, to recognize it by.
    pub email: Option<Arc<str>>,
    /// Whether the sign-in includes permission to use the ChatGPT plan.
    /// Without it nobody is asked anything on the account's behalf.
    pub plan: bool,
    /// Whether the person has yet to be told, once, that this app uses
    /// their plan.
    pub untold: bool,
}

/// A model the plan offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanModel {
    /// The name a request is sent with.
    pub slug: Arc<str>,
    /// The name to show.
    pub name: Arc<str>,
}

/// What is known about the models of the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Models {
    /// Nobody asked, because the sign-in may not use the plan.
    NotAsked,
    /// OpenAI is being asked.
    Asking,
    /// The models the plan offers.
    Listed(Arc<[PlanModel]>),
    /// They could not be listed, and why.
    Unlisted(Arc<str>),
}

/// Where the sign-in stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The saved sign-in is being read.
    Reading,
    /// The sign-in cannot be used on this machine, and why.
    Unavailable(Arc<str>),
    /// Nobody is signed in.
    SignedOut {
        /// The account that was last signed in here, if one is on record.
        last: Option<Arc<str>>,
    },
    /// An attempt is being prepared: the address the browser returns to is
    /// being opened.
    Preparing {
        /// The attempt.
        attempt: AttemptId,
    },
    /// The person has to finish in their browser.
    InBrowser {
        /// The attempt.
        attempt: AttemptId,
        /// The address of the sign-in page. It can carry a hint of who is
        /// signing in, so it is shown and never logged.
        url: Arc<str>,
        /// When the wait began.
        since: Instant,
        /// Whether the browser was started. `None` until that is known.
        opened: Option<bool>,
    },
    /// Somebody is signed in.
    SignedIn {
        /// Who.
        who: Who,
        /// The models of their plan.
        models: Models,
    },
    /// The sign-out is under way.
    SigningOut {
        /// Who is being signed out.
        who: Who,
    },
}

/// Why an attempt ended with nobody signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The person cancelled in the window.
    Cancelled,
    /// The person declined in the browser.
    Declined,
    /// Nobody finished in the browser in time.
    TookTooLong,
    /// Another account signed in than the one being signed in again.
    OtherAccount,
    /// Anything else, in the service's words.
    Failed(Arc<str>),
}

/// Something the window says about the sign-in until the person acts again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The last attempt ended with nobody signed in.
    NotSignedIn(Ended),
    /// The sign-in that was in place has ended: it expired or was revoked.
    SessionOver(Arc<str>),
    /// Signed out on this machine, and OpenAI did not confirm that the
    /// session is over on its side.
    SignedOutHereOnly,
    /// The sign-out did not work, and why.
    StillSignedIn(Arc<str>),
}

/// Everything the window needs to draw the sign-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountView {
    /// Where the sign-in stands.
    pub phase: Phase,
    /// What to say about how it got there.
    pub notice: Option<Notice>,
}

impl Phase {
    /// Whether a sign-in can start: nobody is signed in and nothing is
    /// under way, or somebody is without the plan. Signing in again is how
    /// they allow it.
    #[must_use]
    pub const fn takes_a_sign_in(&self) -> bool {
        match self {
            Self::SignedOut { .. } => true,
            Self::SignedIn { who, .. } => !who.plan,
            _ => false,
        }
    }
}

impl Default for AccountView {
    fn default() -> Self {
        Self {
            phase: Phase::Reading,
            notice: None,
        }
    }
}

impl AccountView {
    /// The account that can be asked on the plan's behalf right now.
    #[must_use]
    pub const fn on_plan(&self) -> Option<&Who> {
        match &self.phase {
            Phase::SignedIn { who, .. } if who.plan => Some(who),
            _ => None,
        }
    }
}

/// The saved sign-in, as the service reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    /// The account's email.
    pub email: Option<Arc<str>>,
    /// Whether its sign-in is in place.
    pub signed_in: bool,
    /// Whether the sign-in may use the plan.
    pub plan: bool,
    /// Whether the person has yet to be told that the app uses their plan.
    pub untold: bool,
}

impl Saved {
    fn signed_in(who: Who) -> Self {
        Self {
            email: who.email,
            signed_in: true,
            plan: who.plan,
            untold: who.untold,
        }
    }

    fn who(&self) -> Who {
        Who {
            email: self.email.clone(),
            plan: self.plan,
            untold: self.untold,
        }
    }
}

/// Something that happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The saved sign-in was read.
    Read(Result<Option<Saved>, Arc<str>>),
    /// The person asked to sign in.
    SignInRequested {
        /// The name the attempt goes by.
        attempt: AttemptId,
        /// Sign in to another account than the one on record.
        another: bool,
    },
    /// An attempt is ready for the browser.
    Prepared {
        /// The attempt.
        attempt: AttemptId,
        /// The address of the sign-in page.
        url: Arc<str>,
        /// When.
        at: Instant,
    },
    /// The browser was started, or could not be.
    BrowserStarted {
        /// The attempt.
        attempt: AttemptId,
        /// Whether it started.
        started: bool,
    },
    /// The person asked for the sign-in page again.
    PageRequested,
    /// The person cancelled the attempt.
    CancelRequested,
    /// An attempt ended.
    Concluded {
        /// The attempt.
        attempt: AttemptId,
        /// Who signed in, or why nobody did.
        outcome: Result<Who, Ended>,
    },
    /// The person asked for the models again.
    ModelsRequested,
    /// The plan's models arrived, or did not.
    ModelsListed(Result<Arc<[PlanModel]>, Arc<str>>),
    /// The person has read that the app uses their plan.
    Told,
    /// The person asked to sign out.
    SignOutRequested,
    /// The sign-out ended. `Ok(true)` when OpenAI confirmed it.
    SignedOut(Result<bool, Arc<str>>),
    /// The service says the sign-in can no longer be renewed.
    SessionOver(Arc<str>),
    /// The person picked what answers.
    Chose(Choice),
    /// The person picked how much the model reasons.
    Reasons(Effort),
}

/// Something the outside world has to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Read the saved sign-in.
    Read,
    /// Start an attempt and wait for its end.
    Begin {
        /// The name every report about it carries.
        attempt: AttemptId,
        /// Sign in to another account than the one on record.
        another: bool,
    },
    /// Open the sign-in page in the person's browser.
    OpenBrowser {
        /// The attempt the page belongs to.
        attempt: AttemptId,
        /// The page.
        url: Arc<str>,
    },
    /// Give an attempt up.
    Cancel {
        /// The attempt.
        attempt: AttemptId,
    },
    /// Ask for the plan's models.
    ListModels,
    /// Record that the person has been told that the app uses their plan.
    RecordTold,
    /// Sign out.
    SignOut,
    /// Remember what the person picked: what answers, and how much it
    /// reasons.
    Remember(Remembered),
}

/// Whether the sign-in service can be handed to an engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grant {
    /// Not known yet: the saved sign-in is still being read.
    NotYet,
    /// No: the sign-in cannot be used on this machine, and why.
    Unavailable(Arc<str>),
    /// Yes. It is only good for requests while somebody is signed in with
    /// permission to use their plan, which `on_plan` says.
    Ready {
        /// Whether somebody is.
        on_plan: bool,
        /// The models of their plan, as far as they are known by now.
        models: Arc<[PlanModel]>,
    },
}

/// The sign-in and the attempt it may have in flight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountState {
    phase: Phase,
    notice: Option<Notice>,
    /// The account on record, signed in or not. An attempt that ends with
    /// nobody signed in goes back to it.
    record: Option<Saved>,
    /// What the person picked to answer with.
    choice: Choice,
    /// How much they picked for it to reason.
    effort: Effort,
    /// The plan model that signing out made the app forget. Signing in
    /// again in the same run brings it back: the chat that answers with it
    /// is still open, and the next start should find it too.
    forgotten: Option<Choice>,
    /// Whether a reading was asked for after an attempt was given up, and
    /// nothing has happened since that is newer than what it will find.
    rechecking: bool,
}

impl Default for AccountState {
    fn default() -> Self {
        Self::new()
    }
}

impl AccountState {
    /// A sign-in nobody has read yet.
    #[must_use]
    pub fn new() -> Self {
        Self::with_choice(Choice::Setup)
    }

    /// A sign-in nobody has read yet, in an app that remembers `choice`.
    #[must_use]
    pub fn with_choice(choice: Choice) -> Self {
        Self::remembering(Remembered {
            choice,
            effort: None,
        })
    }

    /// A sign-in nobody has read yet, in an app that remembers this much
    /// of what the person picked.
    #[must_use]
    pub fn remembering(remembered: Remembered) -> Self {
        Self {
            phase: Phase::Reading,
            notice: None,
            record: None,
            choice: remembered.choice,
            effort: remembered.effort,
            forgotten: None,
            rechecking: false,
        }
    }

    /// Whether the sign-in service can be handed to an engine.
    #[must_use]
    pub fn grant(&self) -> Grant {
        match &self.phase {
            Phase::Reading => Grant::NotYet,
            Phase::Unavailable(why) => Grant::Unavailable(Arc::clone(why)),
            phase => Grant::Ready {
                on_plan: self
                    .record
                    .as_ref()
                    .is_some_and(|saved| saved.signed_in && saved.plan),
                models: match phase {
                    Phase::SignedIn {
                        models: Models::Listed(models),
                        ..
                    } => Arc::clone(models),
                    _ => Arc::from([]),
                },
            },
        }
    }

    /// What starting up asks of the outside world.
    #[must_use]
    pub fn start() -> Vec<Effect> {
        vec![Effect::Read]
    }

    /// What the window draws.
    #[must_use]
    pub fn view(&self) -> AccountView {
        AccountView {
            phase: self.phase.clone(),
            notice: self.notice.clone(),
        }
    }

    /// Where the sign-in stands when no attempt is in flight.
    fn settled(&self) -> (Phase, Vec<Effect>) {
        match &self.record {
            Some(saved) if saved.signed_in => {
                let who = saved.who();
                if who.plan {
                    (
                        Phase::SignedIn {
                            who,
                            models: Models::Asking,
                        },
                        vec![Effect::ListModels],
                    )
                } else {
                    (
                        Phase::SignedIn {
                            who,
                            models: Models::NotAsked,
                        },
                        Vec::new(),
                    )
                }
            }
            saved => (
                Phase::SignedOut {
                    last: saved.as_ref().and_then(|saved| saved.email.clone()),
                },
                Vec::new(),
            ),
        }
    }

    fn settle(&mut self) -> Vec<Effect> {
        let (phase, effects) = self.settled();
        self.phase = phase;
        effects
    }

    /// The attempt in flight, if there is one.
    const fn attempt(&self) -> Option<&AttemptId> {
        match &self.phase {
            Phase::Preparing { attempt } | Phase::InBrowser { attempt, .. } => Some(attempt),
            _ => None,
        }
    }

    fn is_current(&self, attempt: &AttemptId) -> bool {
        self.attempt() == Some(attempt)
    }

    /// Takes one event and says what has to happen because of it.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        // A new attempt, or a sign-out, is newer than any reading that was
        // asked for before it.
        if matches!(
            event,
            Event::SignInRequested { .. } | Event::SignOutRequested
        ) {
            self.rechecking = false;
        }
        match event {
            Event::Read(read) => self.read(read),
            Event::SignInRequested { attempt, another } => self.sign_in(attempt, another),
            Event::Prepared { attempt, url, at } => self.prepared(attempt, url, at),
            Event::BrowserStarted { attempt, started } => {
                if let Phase::InBrowser {
                    attempt: current,
                    opened,
                    ..
                } = &mut self.phase
                    && *current == attempt
                {
                    *opened = Some(started);
                }
                Vec::new()
            }
            Event::PageRequested => match &self.phase {
                Phase::InBrowser { attempt, url, .. } => vec![Effect::OpenBrowser {
                    attempt: attempt.clone(),
                    url: Arc::clone(url),
                }],
                _ => Vec::new(),
            },
            Event::CancelRequested => self.cancel(),
            Event::Concluded { attempt, outcome } => self.concluded(&attempt, outcome),
            Event::ModelsRequested => self.ask_models(),
            Event::ModelsListed(listed) => {
                if let Phase::SignedIn { models, .. } = &mut self.phase
                    && *models == Models::Asking
                {
                    *models = match listed {
                        Ok(list) => Models::Listed(list),
                        Err(why) => Models::Unlisted(why),
                    };
                }
                Vec::new()
            }
            Event::Told => self.told(),
            Event::SignOutRequested => self.sign_out(),
            Event::SignedOut(result) => self.signed_out(result),
            Event::SessionOver(why) => self.session_over(why),
            Event::Chose(choice) => {
                // What the person picks now is newer than what was forgotten.
                self.forgotten = None;
                self.remember(choice)
            }
            Event::Reasons(effort) => {
                if self.effort == effort {
                    return Vec::new();
                }
                self.effort = effort;
                vec![Effect::Remember(self.remembered())]
            }
        }
    }

    /// Somebody signed in. A plan model that signing out made the app
    /// forget is remembered again, if this sign-in may use a plan.
    fn signed_in_as(&mut self, who: Who) -> Vec<Effect> {
        let plan = who.plan;
        self.record = Some(Saved::signed_in(who));
        match self.forgotten.take() {
            Some(choice) if plan => self.remember(choice),
            other => {
                self.forgotten = other;
                Vec::new()
            }
        }
    }

    fn remember(&mut self, choice: Choice) -> Vec<Effect> {
        if self.choice == choice {
            return Vec::new();
        }
        self.choice = choice;
        vec![Effect::Remember(self.remembered())]
    }

    /// What the app remembers of what the person picked.
    fn remembered(&self) -> Remembered {
        Remembered {
            choice: self.choice.clone(),
            effort: self.effort,
        }
    }

    fn read(&mut self, read: Result<Option<Saved>, Arc<str>>) -> Vec<Effect> {
        match (&self.phase, &read) {
            // The first reading, or one after the service was unusable,
            // decides.
            (Phase::Reading | Phase::Unavailable(_), _) => {}
            // A reading after an attempt was given up: the service can
            // have saved a sign-in that the attempt itself reported as
            // cancelled. What the window shows must be what the service
            // will act on, so a reading that finds somebody signed in
            // counts. Any other reading is older than what is shown.
            (Phase::SignedOut { .. }, Ok(Some(saved))) if self.rechecking && saved.signed_in => {
                self.notice = None;
            }
            _ => {
                self.rechecking = false;
                return Vec::new();
            }
        }
        self.rechecking = false;
        match read {
            Ok(saved) => {
                self.record = saved;
                self.settle()
            }
            Err(why) => {
                self.phase = Phase::Unavailable(why);
                Vec::new()
            }
        }
    }

    fn sign_in(&mut self, attempt: AttemptId, another: bool) -> Vec<Effect> {
        let may =
            self.phase.takes_a_sign_in() || another && matches!(self.phase, Phase::SignedIn { .. });
        if !may {
            return Vec::new();
        }
        self.notice = None;
        self.phase = Phase::Preparing {
            attempt: attempt.clone(),
        };
        vec![Effect::Begin { attempt, another }]
    }

    fn prepared(&mut self, attempt: AttemptId, url: Arc<str>, at: Instant) -> Vec<Effect> {
        if !matches!(&self.phase, Phase::Preparing { attempt: current } if *current == attempt) {
            return Vec::new();
        }
        self.phase = Phase::InBrowser {
            attempt: attempt.clone(),
            url: Arc::clone(&url),
            since: at,
            opened: None,
        };
        vec![Effect::OpenBrowser { attempt, url }]
    }

    fn cancel(&mut self) -> Vec<Effect> {
        let Some(attempt) = self.attempt().cloned() else {
            return Vec::new();
        };
        // The window goes back at once. The attempt's own end arrives
        // later and finds that it is no longer the one in flight.
        let mut effects = vec![Effect::Cancel { attempt }];
        effects.extend(self.settle());
        effects
    }

    fn concluded(&mut self, attempt: &AttemptId, outcome: Result<Who, Ended>) -> Vec<Effect> {
        if !self.is_current(attempt) {
            return self.concluded_late(outcome);
        }
        let mut effects = match outcome {
            Ok(who) => {
                self.notice = None;
                self.signed_in_as(who)
            }
            Err(Ended::Cancelled) => self.recheck(),
            Err(ended) => {
                self.notice = Some(Notice::NotSignedIn(ended));
                Vec::new()
            }
        };
        effects.extend(self.settle());
        effects
    }

    /// Asks the service who is signed in, after an attempt was cancelled.
    fn recheck(&mut self) -> Vec<Effect> {
        self.rechecking = true;
        vec![Effect::Read]
    }

    /// An attempt that was given up ended.
    ///
    /// Nearly always it ended because it was given up, and nothing changes.
    /// But the person can finish in the browser in the same moment they
    /// cancel in the window, and then the service has their sign-in. What
    /// the window shows must be what the service will act on, so that
    /// sign-in counts. An attempt that reports itself cancelled can have
    /// saved one all the same, so the service is read again to be sure.
    fn concluded_late(&mut self, outcome: Result<Who, Ended>) -> Vec<Effect> {
        let who = match outcome {
            Ok(who) => who,
            Err(Ended::Cancelled) => return self.recheck(),
            Err(_) => return Vec::new(),
        };
        let mut effects = self.signed_in_as(who);
        match self.phase {
            // A newer attempt is in flight. It goes back to this account
            // if it ends with nobody new signed in.
            Phase::Preparing { .. } | Phase::InBrowser { .. } => {}
            // The sign-out covers every account, this one too.
            Phase::SigningOut { .. } => {}
            _ => {
                self.notice = None;
                effects.extend(self.settle());
            }
        }
        effects
    }

    fn ask_models(&mut self) -> Vec<Effect> {
        match &mut self.phase {
            Phase::SignedIn { who, models } if who.plan && *models != Models::Asking => {
                *models = Models::Asking;
                vec![Effect::ListModels]
            }
            _ => Vec::new(),
        }
    }

    fn told(&mut self) -> Vec<Effect> {
        let Phase::SignedIn { who, .. } = &mut self.phase else {
            return Vec::new();
        };
        if !who.untold {
            return Vec::new();
        }
        who.untold = false;
        if let Some(record) = &mut self.record {
            record.untold = false;
        }
        vec![Effect::RecordTold]
    }

    fn sign_out(&mut self) -> Vec<Effect> {
        let Phase::SignedIn { who, .. } = &self.phase else {
            return Vec::new();
        };
        self.notice = None;
        self.phase = Phase::SigningOut { who: who.clone() };
        vec![Effect::SignOut]
    }

    fn signed_out(&mut self, result: Result<bool, Arc<str>>) -> Vec<Effect> {
        if !matches!(self.phase, Phase::SigningOut { .. }) {
            return Vec::new();
        }
        match result {
            Ok(confirmed) => {
                if let Some(record) = &mut self.record {
                    record.signed_in = false;
                }
                self.notice = (!confirmed).then_some(Notice::SignedOutHereOnly);
                // The plan cannot answer for somebody who signed out, so
                // the next start goes back to the setup files' model.
                self.forgotten = self.choice.plan().is_some().then(|| self.choice.clone());
                let mut effects = self.remember(Choice::Setup);
                effects.extend(self.settle());
                effects
            }
            Err(why) => {
                self.notice = Some(Notice::StillSignedIn(why));
                self.settle()
            }
        }
    }

    fn session_over(&mut self, why: Arc<str>) -> Vec<Effect> {
        // An attempt in flight is the person signing in again already, and
        // a sign-out under way ends the same sign-in.
        if !matches!(self.phase, Phase::SignedIn { .. }) {
            return Vec::new();
        }
        if let Some(record) = &mut self.record {
            record.signed_in = false;
        }
        self.notice = Some(Notice::SessionOver(why));
        self.settle()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://auth.example/authorize?state=abc";

    fn saved(signed_in: bool, plan: bool) -> Saved {
        Saved {
            email: Some(Arc::from("dana@example.com")),
            signed_in,
            plan,
            untold: true,
        }
    }

    fn who(plan: bool) -> Who {
        Who {
            email: Some(Arc::from("dana@example.com")),
            plan,
            untold: true,
        }
    }

    fn models() -> Arc<[PlanModel]> {
        Arc::from(vec![PlanModel {
            slug: Arc::from("gpt-stand-in"),
            name: Arc::from("Stand-in"),
        }])
    }

    /// A state that has read that nobody is signed in.
    fn signed_out() -> AccountState {
        let mut state = AccountState::new();
        assert!(state.apply(Event::Read(Ok(None))).is_empty());
        state
    }

    /// A state waiting for the person in the browser.
    fn in_browser() -> (AccountState, AttemptId) {
        let mut state = signed_out();
        let attempt = AttemptId::new();
        state.apply(Event::SignInRequested {
            attempt: attempt.clone(),
            another: false,
        });
        state.apply(Event::Prepared {
            attempt: attempt.clone(),
            url: Arc::from(PAGE),
            at: Instant::now(),
        });
        (state, attempt)
    }

    /// A state signed in on the plan, with its models listed.
    fn signed_in() -> AccountState {
        let (mut state, attempt) = in_browser();
        state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(true)),
        });
        state.apply(Event::ModelsListed(Ok(models())));
        state
    }

    #[test]
    fn starting_reads_the_saved_sign_in() {
        assert_eq!(AccountState::start(), vec![Effect::Read]);
        assert_eq!(AccountState::new().view().phase, Phase::Reading);
    }

    #[test]
    fn nobody_on_record_is_signed_out() {
        let state = signed_out();
        assert_eq!(state.view().phase, Phase::SignedOut { last: None });
        assert_eq!(state.view().on_plan(), None);
    }

    #[test]
    fn a_saved_sign_in_on_the_plan_asks_for_its_models() {
        let mut state = AccountState::new();
        let effects = state.apply(Event::Read(Ok(Some(saved(true, true)))));
        assert_eq!(effects, vec![Effect::ListModels]);
        assert_eq!(
            state.view().phase,
            Phase::SignedIn {
                who: who(true),
                models: Models::Asking,
            }
        );
    }

    #[test]
    fn a_saved_account_that_is_signed_out_is_remembered_by_its_email() {
        let mut state = AccountState::new();
        assert!(
            state
                .apply(Event::Read(Ok(Some(saved(false, true)))))
                .is_empty()
        );
        assert_eq!(
            state.view().phase,
            Phase::SignedOut {
                last: Some(Arc::from("dana@example.com")),
            }
        );
    }

    #[test]
    fn a_sign_in_that_cannot_be_read_says_why_and_can_be_read_again() {
        let mut state = AccountState::new();
        state.apply(Event::Read(Err(Arc::from("the folder cannot be read"))));
        assert_eq!(
            state.view().phase,
            Phase::Unavailable(Arc::from("the folder cannot be read"))
        );
        // Nothing can be started on a service that is not there.
        assert!(
            state
                .apply(Event::SignInRequested {
                    attempt: AttemptId::new(),
                    another: false,
                })
                .is_empty()
        );
        state.apply(Event::Read(Ok(None)));
        assert_eq!(state.view().phase, Phase::SignedOut { last: None });
    }

    #[test]
    fn signing_in_prepares_an_attempt_then_opens_the_browser() {
        let mut state = signed_out();
        let attempt = AttemptId::new();
        let effects = state.apply(Event::SignInRequested {
            attempt: attempt.clone(),
            another: false,
        });
        assert_eq!(
            effects,
            vec![Effect::Begin {
                attempt: attempt.clone(),
                another: false,
            }]
        );
        assert_eq!(
            state.view().phase,
            Phase::Preparing {
                attempt: attempt.clone(),
            }
        );

        let at = Instant::now();
        let effects = state.apply(Event::Prepared {
            attempt: attempt.clone(),
            url: Arc::from(PAGE),
            at,
        });
        assert_eq!(
            effects,
            vec![Effect::OpenBrowser {
                attempt: attempt.clone(),
                url: Arc::from(PAGE),
            }]
        );
        assert_eq!(
            state.view().phase,
            Phase::InBrowser {
                attempt,
                url: Arc::from(PAGE),
                since: at,
                opened: None,
            }
        );
    }

    #[test]
    fn asking_twice_starts_one_attempt() {
        let (mut state, _) = in_browser();
        assert!(
            state
                .apply(Event::SignInRequested {
                    attempt: AttemptId::new(),
                    another: false,
                })
                .is_empty()
        );
    }

    #[test]
    fn a_browser_that_did_not_start_is_on_record() {
        let (mut state, attempt) = in_browser();
        state.apply(Event::BrowserStarted {
            attempt,
            started: false,
        });
        assert!(matches!(
            state.view().phase,
            Phase::InBrowser {
                opened: Some(false),
                ..
            }
        ));
    }

    #[test]
    fn the_page_can_be_opened_again_while_waiting() {
        let (mut state, attempt) = in_browser();
        assert_eq!(
            state.apply(Event::PageRequested),
            vec![Effect::OpenBrowser {
                attempt,
                url: Arc::from(PAGE),
            }]
        );
        // And only then.
        assert!(signed_out().apply(Event::PageRequested).is_empty());
    }

    #[test]
    fn finishing_in_the_browser_signs_in_and_asks_for_the_models() {
        let (mut state, attempt) = in_browser();
        let effects = state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(true)),
        });
        assert_eq!(effects, vec![Effect::ListModels]);
        let view = state.view();
        assert_eq!(view.on_plan(), Some(&who(true)));
        assert_eq!(view.notice, None);

        state.apply(Event::ModelsListed(Ok(models())));
        assert_eq!(
            state.view().phase,
            Phase::SignedIn {
                who: who(true),
                models: Models::Listed(models()),
            }
        );
    }

    #[test]
    fn a_sign_in_without_the_plan_asks_for_no_models_and_can_be_done_again() {
        let (mut state, attempt) = in_browser();
        let effects = state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(false)),
        });
        assert!(effects.is_empty());
        assert_eq!(state.view().on_plan(), None);
        assert_eq!(
            state.view().phase,
            Phase::SignedIn {
                who: who(false),
                models: Models::NotAsked,
            }
        );
        // Asking for the models changes nothing: there is nobody to ask as.
        assert!(state.apply(Event::ModelsRequested).is_empty());

        let again = AttemptId::new();
        assert_eq!(
            state.apply(Event::SignInRequested {
                attempt: again.clone(),
                another: false,
            }),
            vec![Effect::Begin {
                attempt: again,
                another: false,
            }]
        );
    }

    #[test]
    fn declining_goes_back_and_says_so() {
        let (mut state, attempt) = in_browser();
        let effects = state.apply(Event::Concluded {
            attempt,
            outcome: Err(Ended::Declined),
        });
        assert!(effects.is_empty());
        assert_eq!(state.view().phase, Phase::SignedOut { last: None });
        assert_eq!(
            state.view().notice,
            Some(Notice::NotSignedIn(Ended::Declined))
        );
    }

    #[test]
    fn the_next_attempt_clears_what_was_said_about_the_last() {
        let (mut state, attempt) = in_browser();
        state.apply(Event::Concluded {
            attempt,
            outcome: Err(Ended::TookTooLong),
        });
        state.apply(Event::SignInRequested {
            attempt: AttemptId::new(),
            another: false,
        });
        assert_eq!(state.view().notice, None);
    }

    #[test]
    fn cancelling_gives_the_attempt_up_and_goes_back_at_once() {
        let (mut state, attempt) = in_browser();
        assert_eq!(
            state.apply(Event::CancelRequested),
            vec![Effect::Cancel {
                attempt: attempt.clone(),
            }]
        );
        assert_eq!(state.view().phase, Phase::SignedOut { last: None });
        assert_eq!(state.view().notice, None);

        // The attempt's own end arrives later and changes nothing on
        // screen. The service is read again, because an attempt that says
        // it was cancelled can have saved a sign-in all the same.
        assert_eq!(
            state.apply(Event::Concluded {
                attempt,
                outcome: Err(Ended::Cancelled),
            }),
            vec![Effect::Read]
        );
        assert_eq!(state.view().phase, Phase::SignedOut { last: None });
        assert_eq!(state.view().notice, None);
    }

    #[test]
    fn a_sign_in_the_service_saved_despite_a_cancel_is_shown() {
        let (mut state, attempt) = in_browser();
        state.apply(Event::CancelRequested);
        state.apply(Event::Concluded {
            attempt,
            outcome: Err(Ended::Cancelled),
        });

        // The reading after the cancel finds somebody signed in.
        let effects = state.apply(Event::Read(Ok(Some(saved(true, true)))));

        assert_eq!(effects, vec![Effect::ListModels]);
        assert!(state.view().on_plan().is_some());
        assert_eq!(state.grant(), ready(true));
    }

    #[test]
    fn a_reading_asked_for_before_a_sign_out_does_not_undo_it() {
        let (mut state, attempt) = in_browser();
        state.apply(Event::CancelRequested);
        state.apply(Event::Concluded {
            attempt,
            outcome: Err(Ended::Cancelled),
        });
        // Before that reading is back, the person signs in and out again.
        let attempt = AttemptId::new();
        state.apply(Event::SignInRequested {
            attempt: attempt.clone(),
            another: false,
        });
        state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(true)),
        });
        state.apply(Event::SignOutRequested);
        state.apply(Event::SignedOut(Ok(true)));
        let before = state.view();

        // The old reading still saw them signed in.
        assert!(
            state
                .apply(Event::Read(Ok(Some(saved(true, true)))))
                .is_empty()
        );
        assert_eq!(state.view(), before);
        assert_eq!(state.view().on_plan(), None);
    }

    #[test]
    fn a_reading_nobody_asked_for_never_signs_anybody_in() {
        let mut state = signed_out();
        assert!(
            state
                .apply(Event::Read(Ok(Some(saved(true, true)))))
                .is_empty()
        );
        assert_eq!(state.view().phase, Phase::SignedOut { last: None });
    }

    #[test]
    fn a_reading_after_a_cancel_that_finds_nobody_changes_nothing() {
        let (mut state, attempt) = in_browser();
        state.apply(Event::CancelRequested);
        state.apply(Event::Concluded {
            attempt,
            outcome: Err(Ended::Cancelled),
        });
        let before = state.view();

        assert!(state.apply(Event::Read(Ok(None))).is_empty());
        assert!(
            state
                .apply(Event::Read(Ok(Some(saved(false, true)))))
                .is_empty()
        );
        assert!(
            state
                .apply(Event::Read(Err(Arc::from("unreadable"))))
                .is_empty()
        );
        assert_eq!(state.view(), before);
    }

    #[test]
    fn signing_in_again_brings_back_the_plan_model_signing_out_forgot() {
        let plan = Choice::Plan {
            model: "gpt-stand-in".to_owned(),
        };
        let mut state = AccountState::with_choice(plan.clone());
        state.apply(Event::Read(Ok(Some(saved(true, true)))));
        state.apply(Event::SignOutRequested);
        state.apply(Event::SignedOut(Ok(true)));

        // The same run, the chat on that model still open.
        let attempt = AttemptId::new();
        state.apply(Event::SignInRequested {
            attempt: attempt.clone(),
            another: false,
        });
        state.apply(Event::Prepared {
            attempt: attempt.clone(),
            url: Arc::from(PAGE),
            at: Instant::now(),
        });
        let effects = state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(true)),
        });

        assert_eq!(
            effects,
            vec![Effect::Remember(plan.into()), Effect::ListModels]
        );
    }

    #[test]
    fn a_forgotten_plan_model_stays_forgotten_once_something_else_is_picked() {
        let plan = Choice::Plan {
            model: "gpt-stand-in".to_owned(),
        };
        let mut state = AccountState::with_choice(plan);
        state.apply(Event::Read(Ok(Some(saved(true, true)))));
        state.apply(Event::SignOutRequested);
        state.apply(Event::SignedOut(Ok(true)));
        // The person goes back to the setup's model themself.
        assert!(state.apply(Event::Chose(Choice::Setup)).is_empty());

        let attempt = AttemptId::new();
        state.apply(Event::SignInRequested {
            attempt: attempt.clone(),
            another: false,
        });
        let effects = state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(true)),
        });

        assert_eq!(effects, vec![Effect::ListModels]);
    }

    #[test]
    fn a_sign_in_without_the_plan_brings_no_plan_model_back() {
        let plan = Choice::Plan {
            model: "gpt-stand-in".to_owned(),
        };
        let mut state = AccountState::with_choice(plan.clone());
        state.apply(Event::Read(Ok(Some(saved(true, true)))));
        state.apply(Event::SignOutRequested);
        state.apply(Event::SignedOut(Ok(true)));

        let attempt = AttemptId::new();
        state.apply(Event::SignInRequested {
            attempt: attempt.clone(),
            another: false,
        });
        assert!(
            state
                .apply(Event::Concluded {
                    attempt,
                    outcome: Ok(who(false)),
                })
                .is_empty()
        );

        // Allowing plan usage afterwards does.
        let attempt = AttemptId::new();
        state.apply(Event::SignInRequested {
            attempt: attempt.clone(),
            another: false,
        });
        let effects = state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(true)),
        });
        assert_eq!(
            effects,
            vec![Effect::Remember(plan.into()), Effect::ListModels]
        );
    }

    #[test]
    fn cancelling_while_the_attempt_is_prepared_gives_it_up_too() {
        let mut state = signed_out();
        let attempt = AttemptId::new();
        state.apply(Event::SignInRequested {
            attempt: attempt.clone(),
            another: false,
        });
        assert_eq!(
            state.apply(Event::CancelRequested),
            vec![Effect::Cancel {
                attempt: attempt.clone(),
            }]
        );
        // Its page arrives after the cancel and is not opened.
        assert!(
            state
                .apply(Event::Prepared {
                    attempt,
                    url: Arc::from(PAGE),
                    at: Instant::now(),
                })
                .is_empty()
        );
        assert_eq!(state.view().phase, Phase::SignedOut { last: None });
    }

    #[test]
    fn a_sign_in_that_finished_in_spite_of_being_given_up_still_counts() {
        // The person finished in the browser in the moment they cancelled.
        let (mut state, attempt) = in_browser();
        state.apply(Event::CancelRequested);
        let effects = state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(true)),
        });
        assert_eq!(effects, vec![Effect::ListModels]);
        assert_eq!(state.view().on_plan(), Some(&who(true)));
        assert_eq!(state.grant(), ready(true));
    }

    #[test]
    fn a_late_sign_in_does_not_disturb_a_newer_attempt() {
        let (mut state, first) = in_browser();
        state.apply(Event::CancelRequested);
        let second = AttemptId::new();
        state.apply(Event::SignInRequested {
            attempt: second.clone(),
            another: false,
        });

        assert!(
            state
                .apply(Event::Concluded {
                    attempt: first,
                    outcome: Ok(who(true)),
                })
                .is_empty()
        );
        assert_eq!(
            state.view().phase,
            Phase::Preparing {
                attempt: second.clone(),
            }
        );

        // The newer attempt is declined: the account that did sign in is
        // what the window goes back to.
        state.apply(Event::Concluded {
            attempt: second,
            outcome: Err(Ended::Declined),
        });
        assert_eq!(state.view().on_plan(), Some(&who(true)));
    }

    #[test]
    fn cancelling_with_nothing_in_flight_does_nothing() {
        assert!(signed_out().apply(Event::CancelRequested).is_empty());
        assert!(signed_in().apply(Event::CancelRequested).is_empty());
    }

    #[test]
    fn models_that_cannot_be_listed_say_why_and_can_be_asked_for_again() {
        let (mut state, attempt) = in_browser();
        state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(true)),
        });
        state.apply(Event::ModelsListed(Err(Arc::from("no answer"))));
        assert_eq!(
            state.view().phase,
            Phase::SignedIn {
                who: who(true),
                models: Models::Unlisted(Arc::from("no answer")),
            }
        );
        assert_eq!(
            state.apply(Event::ModelsRequested),
            vec![Effect::ListModels]
        );
        // One question at a time.
        assert!(state.apply(Event::ModelsRequested).is_empty());
    }

    #[test]
    fn being_told_is_recorded_once() {
        let mut state = signed_in();
        assert_eq!(state.apply(Event::Told), vec![Effect::RecordTold]);
        assert!(state.apply(Event::Told).is_empty());
        assert!(matches!(
            state.view().phase,
            Phase::SignedIn {
                who: Who { untold: false, .. },
                ..
            }
        ));
    }

    #[test]
    fn signing_out_ends_signed_out_and_remembers_the_account() {
        let mut state = signed_in();
        assert_eq!(state.apply(Event::SignOutRequested), vec![Effect::SignOut]);
        assert_eq!(state.view().phase, Phase::SigningOut { who: who(true) });

        assert!(state.apply(Event::SignedOut(Ok(true))).is_empty());
        let view = state.view();
        assert_eq!(
            view.phase,
            Phase::SignedOut {
                last: Some(Arc::from("dana@example.com")),
            }
        );
        assert_eq!(view.notice, None);
    }

    #[test]
    fn a_sign_out_openai_did_not_confirm_says_so() {
        let mut state = signed_in();
        state.apply(Event::SignOutRequested);
        state.apply(Event::SignedOut(Ok(false)));
        assert_eq!(state.view().notice, Some(Notice::SignedOutHereOnly));
        assert!(matches!(state.view().phase, Phase::SignedOut { .. }));
    }

    #[test]
    fn a_sign_out_that_failed_leaves_the_person_signed_in_and_says_why() {
        let mut state = signed_in();
        state.apply(Event::SignOutRequested);
        let effects = state.apply(Event::SignedOut(Err(Arc::from("the file is locked"))));
        assert_eq!(effects, vec![Effect::ListModels]);
        let view = state.view();
        assert_eq!(view.on_plan(), Some(&who(true)));
        assert_eq!(
            view.notice,
            Some(Notice::StillSignedIn(Arc::from("the file is locked")))
        );
    }

    #[test]
    fn a_sign_in_that_ended_on_its_own_signs_out_and_says_why() {
        let mut state = signed_in();
        assert!(
            state
                .apply(Event::SessionOver(Arc::from("it was revoked")))
                .is_empty()
        );
        let view = state.view();
        assert_eq!(
            view.phase,
            Phase::SignedOut {
                last: Some(Arc::from("dana@example.com")),
            }
        );
        assert_eq!(
            view.notice,
            Some(Notice::SessionOver(Arc::from("it was revoked")))
        );
    }

    #[test]
    fn signing_in_to_another_account_keeps_the_first_until_the_new_one_is_in() {
        let mut state = signed_in();
        let attempt = AttemptId::new();
        assert_eq!(
            state.apply(Event::SignInRequested {
                attempt: attempt.clone(),
                another: true,
            }),
            vec![Effect::Begin {
                attempt: attempt.clone(),
                another: true,
            }]
        );
        // The person declines: the first account is still signed in.
        let effects = state.apply(Event::Concluded {
            attempt,
            outcome: Err(Ended::Declined),
        });
        assert_eq!(effects, vec![Effect::ListModels]);
        assert_eq!(state.view().on_plan(), Some(&who(true)));
    }

    #[test]
    fn signing_in_again_while_signed_in_on_the_plan_does_nothing() {
        let mut state = signed_in();
        assert!(
            state
                .apply(Event::SignInRequested {
                    attempt: AttemptId::new(),
                    another: false,
                })
                .is_empty()
        );
    }

    #[test]
    fn a_late_reading_never_overrules_what_happened_since() {
        let mut state = signed_in();
        assert!(state.apply(Event::Read(Ok(None))).is_empty());
        assert_eq!(state.view().on_plan(), Some(&who(true)));
    }

    #[test]
    fn a_client_is_granted_once_the_sign_in_was_read() {
        let mut state = AccountState::new();
        assert_eq!(state.grant(), Grant::NotYet);
        state.apply(Event::Read(Ok(None)));
        assert_eq!(state.grant(), ready(false));
        assert!(matches!(
            signed_in().grant(),
            Grant::Ready { on_plan: true, .. }
        ));

        let mut state = AccountState::new();
        state.apply(Event::Read(Err(Arc::from("no folder"))));
        assert_eq!(state.grant(), Grant::Unavailable(Arc::from("no folder")));
    }

    #[test]
    fn a_sign_in_without_the_plan_is_not_on_the_plan() {
        let (mut state, attempt) = in_browser();
        state.apply(Event::Concluded {
            attempt,
            outcome: Ok(who(false)),
        });
        assert_eq!(state.grant(), ready(false));
    }

    /// The grant of a sign-in whose plan has listed no models yet.
    fn ready(on_plan: bool) -> Grant {
        Grant::Ready {
            on_plan,
            models: Arc::from([]),
        }
    }

    #[test]
    fn the_models_of_the_plan_go_to_an_engine_once_they_are_listed() {
        let slugs = |state: &AccountState| match state.grant() {
            Grant::Ready { models, .. } => models
                .iter()
                .map(|model| model.slug.to_string())
                .collect::<Vec<_>>(),
            other => panic!("the sign-in was read, and the grant is {other:?}"),
        };
        let mut state = signed_in();
        assert_eq!(slugs(&state), ["gpt-stand-in"]);

        // While they are being asked for again, none are known.
        state.apply(Event::ModelsRequested);
        assert!(slugs(&state).is_empty());
    }

    #[test]
    fn the_effort_is_remembered_with_what_answers() {
        use acton_ai::llm::ReasoningEffort;

        let plan = Choice::Plan {
            model: "gpt-stand-in".to_owned(),
        };
        let mut state = signed_in();
        state.apply(Event::Chose(plan.clone()));
        let high = Some(ReasoningEffort::High);
        assert_eq!(
            state.apply(Event::Reasons(high)),
            vec![Effect::Remember(Remembered {
                choice: plan.clone(),
                effort: high,
            })]
        );
        // Asking for the same again writes nothing.
        assert!(state.apply(Event::Reasons(high)).is_empty());
        // What answers changes, and the effort stays.
        assert_eq!(
            state.apply(Event::Chose(Choice::Setup)),
            vec![Effect::Remember(Remembered {
                choice: Choice::Setup,
                effort: high,
            })]
        );
        // Back to the model's own.
        assert_eq!(
            state.apply(Event::Reasons(None)),
            vec![Effect::Remember(Choice::Setup.into())]
        );
    }

    #[test]
    fn a_choice_is_remembered_once() {
        let plan = Choice::Plan {
            model: "gpt-stand-in".to_owned(),
        };
        let mut state = signed_in();
        assert_eq!(
            state.apply(Event::Chose(plan.clone())),
            vec![Effect::Remember(plan.clone().into())]
        );
        assert!(state.apply(Event::Chose(plan)).is_empty());
    }

    #[test]
    fn signing_out_forgets_a_choice_of_the_plan() {
        let plan = Choice::Plan {
            model: "gpt-stand-in".to_owned(),
        };
        let mut state = AccountState::with_choice(plan);
        state.apply(Event::Read(Ok(Some(saved(true, true)))));
        state.apply(Event::SignOutRequested);
        assert_eq!(
            state.apply(Event::SignedOut(Ok(true))),
            vec![Effect::Remember(Choice::Setup.into())]
        );

        // With nothing picked there is nothing to forget.
        let mut state = signed_in();
        state.apply(Event::SignOutRequested);
        assert!(state.apply(Event::SignedOut(Ok(true))).is_empty());
    }

    #[test]
    fn each_attempt_gets_its_own_name() {
        let attempt = AttemptId::new();
        assert!(attempt.to_string().starts_with("signin_"));
        assert_ne!(attempt, AttemptId::new());
    }
}
