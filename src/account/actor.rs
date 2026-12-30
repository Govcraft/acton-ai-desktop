//! The actor that owns the ChatGPT sign-in.
//!
//! Everything that can change the sign-in arrives here as a message: what
//! the person does in the window, and what the engine's sign-in service
//! reports. The actor feeds each one to its [`AccountState`], carries out
//! the effects and publishes the new [`AccountView`].
//!
//! It never waits for the service inside a handler. Each question to the
//! service is asked by a task the actor tracks, and the answer comes back
//! as a message. The person can therefore cancel a sign-in that is waiting
//! for their browser, and the window always shows where things stand.
//!
//! The actor also hands the service to an engine that answers with the
//! plan. An engine that asks before the saved sign-in was read is answered
//! when it has been: its reply address waits here until then.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::chatgpt::{ChatGpt, SessionEnded};
use acton_reactive::prelude::*;
use runtime::sync::{oneshot, watch};

use super::choice::{self, Choice, Effort, Remembered};
use super::service::{self, Browser};
use super::state::{AccountState, AccountView, AttemptId, Effect, Event, Grant, PlanModel};

/// Something the person did about the sign-in.
#[acton_message]
pub enum AccountIntent {
    /// Sign in.
    SignIn {
        /// To another account than the one this app last signed in with.
        another: bool,
    },
    /// Open the sign-in page again.
    OpenPage,
    /// Give the sign-in up.
    Cancel,
    /// Ask for the plan's models again.
    ListModels,
    /// They have read that the app uses their plan.
    Told,
    /// Sign out.
    SignOut,
    /// Answer with this from now on.
    Choose(Choice),
    /// Reason this much from now on.
    Reason(Effort),
}

/// The sign-in service for an engine, and whether it can be used right now.
#[derive(Clone, Debug)]
pub struct PlanService {
    /// The engine's sign-in service. Every clone talks to the one actor
    /// that holds the tokens, so an engine that is given this starts no
    /// sign-in of its own.
    pub service: ChatGpt,
    /// Whether somebody is signed in with permission to use their plan.
    pub on_plan: bool,
    /// The models of their plan, as far as they were known when the engine
    /// asked. An engine can only answer with what it was started with.
    pub models: Arc<[PlanModel]>,
}

/// An engine asks for the sign-in service.
#[acton_message]
pub(crate) struct ServiceWanted;

impl Request for ServiceWanted {
    type Response = Granted;
}

/// The answer to [`ServiceWanted`]: the service, or why there is none.
#[acton_message]
pub(crate) struct Granted(pub(crate) Result<PlanService, String>);

/// The actor is up, and reads the sign-in first.
#[acton_message]
struct Up;

/// The service, or a task that asked it something, reports.
#[acton_message]
struct Report(Event);

/// An answer on its way back to an engine.
type Answered = (OutboundEnvelope, Granted);

/// A choice of the person's on its way to its file.
type ToRemember = (PathBuf, Remembered);

/// What every incarnation of the actor is set up with.
#[derive(Clone, Debug)]
pub(crate) struct Parts {
    /// The engine's sign-in service, or why it cannot be used here.
    pub(crate) service: Result<ChatGpt, Arc<str>>,
    /// Where the window reads the sign-in from.
    pub(crate) feed: watch::Sender<AccountView>,
    /// Opens the sign-in page.
    pub(crate) browser: Browser,
    /// Where the person's choice of model is remembered.
    pub(crate) remembered: Option<PathBuf>,
}

/// The sign-in and the attempt it may have in flight.
#[acton_actor(no_default)]
pub struct Account {
    state: AccountState,
    feed: watch::Sender<AccountView>,
    service: Result<ChatGpt, Arc<str>>,
    browser: Browser,
    remembered: Option<PathBuf>,
    /// Gives up each attempt in flight. Dropping an entry gives it up too.
    giving_up: HashMap<AttemptId, oneshot::Sender<()>>,
    /// The engines that asked for the service before the sign-in was read.
    asking: Vec<OutboundEnvelope>,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            state: AccountState::new(),
            feed: watch::Sender::new(AccountView::default()),
            service: Err(Arc::from("the sign-in was not set up")),
            browser: Browser::new(|_| false),
            remembered: None,
            giving_up: HashMap::new(),
            asking: Vec::new(),
        }
    }
}

/// Sets up the actor: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation. One that had to be
/// started again reads the sign-in from the service again, which is where
/// it lives, and the choice from its file.
pub(crate) fn configure(account: &mut ManagedActor<Idle, Account>, parts: &Parts) {
    let remembered = parts
        .remembered
        .as_deref()
        .map_or_else(Default::default, choice::read);
    account.model.state = AccountState::remembering(remembered);
    account.model.feed = parts.feed.clone();
    account.model.service = parts.service.clone();
    account.model.browser = parts.browser.clone();
    account.model.remembered.clone_from(&parts.remembered);

    account
        .mutate_on::<Up>(|actor, _| {
            let read = match &actor.model.service {
                Ok(_) => None,
                Err(why) => Some(Event::Read(Err(Arc::clone(why)))),
            };
            let rest = match read {
                Some(unusable) => advance(actor, unusable),
                None => {
                    let effects = AccountState::start();
                    let to_remember = perform_all(actor, effects);
                    publish(actor);
                    Rest {
                        to_remember,
                        ..Rest::default()
                    }
                }
            };
            Reply::pending(rest.go())
        })
        .mutate_on::<AccountIntent>(|actor, ctx| {
            let event = match ctx.message().clone() {
                AccountIntent::SignIn { another } => Event::SignInRequested {
                    attempt: AttemptId::new(),
                    another,
                },
                AccountIntent::OpenPage => Event::PageRequested,
                AccountIntent::Cancel => Event::CancelRequested,
                AccountIntent::ListModels => Event::ModelsRequested,
                AccountIntent::Told => Event::Told,
                AccountIntent::SignOut => Event::SignOutRequested,
                AccountIntent::Choose(choice) => Event::Chose(choice),
                AccountIntent::Reason(effort) => Event::Reasons(effort),
            };
            Reply::pending(advance(actor, event).go())
        })
        .mutate_on::<Report>(|actor, ctx| {
            let Report(event) = ctx.message().clone();
            if let Event::Concluded { attempt, .. } = &event {
                actor.model.giving_up.remove(attempt);
            }
            Reply::pending(advance(actor, event).go())
        })
        .mutate_on::<SessionEnded>(|actor, ctx| {
            let why = Arc::from(ctx.message().error.to_string());
            Reply::pending(advance(actor, Event::SessionOver(why)).go())
        })
        .mutate_on::<ServiceWanted>(|actor, ctx| {
            let reply = ctx.reply_envelope();
            let answered = match granted(actor) {
                Some(granted) => vec![(reply, granted)],
                None => {
                    actor.model.asking.push(reply);
                    Vec::new()
                }
            };
            Reply::pending(deliver(answered))
        });

    account.after_start(|actor| {
        let handle = actor.handle().clone();
        Reply::pending(async move {
            handle.subscribe::<SessionEnded>().await;
            // The first thing the new incarnation does is read the sign-in.
            handle.send(Up).await;
        })
    });
}

/// The answer to an engine that asks for the service, once there is one.
/// `None` while the saved sign-in is still being read.
fn granted(actor: &ManagedActor<Started, Account>) -> Option<Granted> {
    let (on_plan, models) = match actor.model.state.grant() {
        Grant::NotYet => return None,
        Grant::Unavailable(why) => return Some(Granted(Err(why.to_string()))),
        Grant::Ready { on_plan, models } => (on_plan, models),
    };
    Some(Granted(match &actor.model.service {
        Ok(service) => Ok(PlanService {
            service: service.clone(),
            on_plan,
            models,
        }),
        Err(why) => Err(why.to_string()),
    }))
}

fn publish(actor: &ManagedActor<Started, Account>) {
    actor.model.feed.send_replace(actor.model.state.view());
}

/// Feeds one event to the state machine, carries out what it asks for and
/// publishes the result. Returns what the handler still has to wait for,
/// with the answers that became possible for the engines that were waiting.
fn advance(actor: &mut ManagedActor<Started, Account>, event: Event) -> Rest {
    let effects = actor.model.state.apply(event);
    let to_remember = perform_all(actor, effects);
    publish(actor);
    let answered = if actor.model.state.grant() == Grant::NotYet {
        Vec::new()
    } else {
        std::mem::take(&mut actor.model.asking)
            .into_iter()
            .filter_map(|reply| Some((reply, granted(actor)?)))
            .collect()
    };
    Rest {
        answered,
        to_remember,
    }
}

/// What a handler still has to wait for once the state has changed.
#[derive(Default)]
struct Rest {
    answered: Vec<Answered>,
    to_remember: Vec<ToRemember>,
}

impl Rest {
    /// Answers first, because an engine waits for that.
    ///
    /// The choice is written before the next message is handled. Two writes
    /// side by side could end in either order, and the older choice would
    /// then be the one the next start finds.
    async fn go(self) {
        deliver(self.answered).await;
        for (file, remembered) in self.to_remember {
            let written =
                tokio::task::spawn_blocking(move || choice::write(&file, &remembered)).await;
            match written {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(%error, "the choice of model was not saved"),
                Err(error) => tracing::warn!(%error, "saving the choice was interrupted"),
            }
        }
    }
}

/// Hands answers back, each to the engine that asked.
///
/// Each send goes into a channel whose other end is a request waiting for
/// exactly this, so it never waits on another actor's mailbox.
async fn deliver(answered: Vec<Answered>) {
    for (reply, granted) in answered {
        reply.send(granted).await;
    }
}

/// Runs a question to the service on a task the actor tracks, so stopping
/// the actor waits for it to let go, and sends what it found back as a
/// message.
fn ask<Question, Answer>(actor: &ManagedActor<Started, Account>, question: Question)
where
    Question: FnOnce(ChatGpt, ActorHandle) -> Answer + Send + 'static,
    Answer: Future<Output = Option<Event>> + Send + 'static,
{
    let Ok(service) = actor.model.service.clone() else {
        return;
    };
    let account = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        if let Some(event) = question(service, account.clone()).await {
            account.send(Report(event)).await;
        }
    }));
}

/// Carries out the effects in order. Returns the choices that are to be
/// written, which the handler waits for.
fn perform_all(
    actor: &mut ManagedActor<Started, Account>,
    effects: impl IntoIterator<Item = Effect>,
) -> Vec<ToRemember> {
    let effects = effects.into_iter();
    effects
        .filter_map(|effect| perform(actor, effect))
        .collect()
}

fn perform(actor: &mut ManagedActor<Started, Account>, effect: Effect) -> Option<ToRemember> {
    match effect {
        Effect::Remember(remembered) => {
            let file = actor.model.remembered.clone()?;
            return Some((file, remembered));
        }
        Effect::Read => ask(actor, |service, _| async move {
            Some(Event::Read(
                service
                    .status()
                    .await
                    .map(service::saved)
                    .map_err(|error| Arc::from(error.to_string())),
            ))
        }),
        Effect::Begin { attempt, another } => {
            let (give_up, given_up) = oneshot::channel();
            actor.model.giving_up.insert(attempt.clone(), give_up);
            ask(actor, move |service, account| async move {
                let begun = if another {
                    service.begin_sign_in_as_another_account().await
                } else {
                    service.begin_sign_in().await
                };
                let outcome = match begun {
                    Ok(sign_in) => {
                        account
                            .send(Report(Event::Prepared {
                                attempt: attempt.clone(),
                                url: Arc::from(sign_in.url()),
                                at: account.clock().now(),
                            }))
                            .await;
                        service::concluded(sign_in, given_up).await
                    }
                    Err(error) => Err(service::ended(&error)),
                };
                Some(Event::Concluded { attempt, outcome })
            });
        }
        Effect::OpenBrowser { attempt, url } => {
            let browser = actor.model.browser.clone();
            ask(actor, move |_, _| async move {
                // Starting a program can wait on the system.
                let started = tokio::task::spawn_blocking(move || browser.open(&url))
                    .await
                    .unwrap_or(false);
                Some(Event::BrowserStarted { attempt, started })
            });
        }
        Effect::Cancel { attempt } => {
            if let Some(give_up) = actor.model.giving_up.remove(&attempt) {
                // An error means the attempt has already ended on its own.
                let _ = give_up.send(());
            }
        }
        Effect::ListModels => ask(actor, |service, _| async move {
            Some(Event::ModelsListed(
                service
                    .models()
                    .await
                    .map(service::models)
                    .map_err(|error| Arc::from(error.to_string())),
            ))
        }),
        Effect::RecordTold => ask(actor, |service, _| async move {
            service.mark_welcomed().await;
            None
        }),
        Effect::SignOut => ask(actor, |service, _| async move {
            Some(Event::SignedOut(
                service
                    .sign_out()
                    .await
                    .map(|signed_out| service::sign_out_confirmed(&signed_out))
                    .map_err(|error| Arc::from(error.to_string())),
            ))
        }),
    }
    None
}
