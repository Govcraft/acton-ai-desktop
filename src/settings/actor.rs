//! The actor that owns what the window shows of the engine's settings.
//!
//! It talks to the engine's configuration keeper by message and never
//! waits for it: a question goes out in an envelope that names this actor
//! as the place the answer comes back to, and the answer is handled as a
//! message like any other. Each change the keeper makes reaches it through
//! the engine's broker, whoever asked for the change.
//!
//! A change the person asks for on the page goes to the keeper in the
//! person's name. A task of the actor's own asks and waits, for no longer
//! than it is given, and sends what came of it back as a message with the
//! number the change was asked under. So no handler waits, an answer is
//! never taken for another change's, and a keeper that says nothing does
//! not leave the page waiting. The actor changes nothing in what it shows
//! by itself: the keeper announces the change it made, and lists the
//! setting anew.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use acton_ai::config::{
    Caller, ChangeSettings, ConfigChanged, KeepSetting, ListSettings, SettingChange, SettingEntry,
    SettingKind, SettingWhen, SettingsList as Listed, SettingsOutcome, WithdrawChange,
};
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::*;

use super::state::{
    By, Effect, Entry, Event, Keep, Kept, Next, Outcome, SettingsState, SettingsView, Takes, Value,
};
use crate::number::Finite;
use crate::setup::{self, Candidate};

/// What the person does on the settings page.
#[acton_message]
pub enum Intent {
    /// Change a setting.
    Change {
        /// The setting, by the key the page shows it under.
        key: Arc<str>,
        /// The new value, as the person typed it.
        written: Arc<str>,
        /// How long to keep it.
        keep: Keep,
    },
}

/// What travels from the window to the settings actor.
#[derive(Debug)]
pub enum Inbound {
    /// Something the person did.
    Intent(Intent),
    /// The engine is stopping. Nothing after this is carried.
    Closed,
}

/// The window's end for saying what the person does on the settings page.
/// Sending never waits.
#[derive(Clone, Debug)]
pub struct Intents(mpsc::UnboundedSender<Inbound>);

impl Intents {
    /// Sends an intent. Returns at once.
    pub fn send(&self, intent: Intent) {
        self.deliver(Inbound::Intent(intent));
    }

    /// Ends the queue: nothing sent after this is carried to the actor.
    pub(crate) fn close(&self) {
        self.deliver(Inbound::Closed);
    }

    fn deliver(&self, inbound: Inbound) {
        // An error means the actors have already stopped, and then there
        // is nobody left to tell.
        let _ = self.0.send(inbound);
    }
}

/// The actors' end of [`Intents`].
pub type Inlet = mpsc::UnboundedReceiver<Inbound>;

/// Opens the way from the window to the settings actor.
#[must_use]
pub fn intents() -> (Intents, Inlet) {
    let (intents, inlet) = mpsc::unbounded_channel();
    (Intents(intents), inlet)
}

/// Carries what the person does from the window's queue to the actor,
/// until the queue is closed.
///
/// It follows the actor across a restart, because a handle names only one
/// incarnation of an actor.
pub async fn carry(mut inlet: Inlet, settings: SupervisedChild) {
    while let Some(Inbound::Intent(intent)) = inlet.recv().await {
        match settings.current() {
            Some(settings) => settings.send(intent).await,
            None => tracing::warn!("no settings actor is running to take a change"),
        }
    }
}

/// The window's end for reading the settings.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<SettingsView>);

impl Feed {
    /// A feed of what `publish` says.
    #[must_use]
    pub fn of(publish: &watch::Sender<SettingsView>) -> Self {
        Self(publish.subscribe())
    }

    /// The settings as they stand now.
    #[must_use]
    pub fn latest(&mut self) -> SettingsView {
        self.0.borrow_and_update().clone()
    }

    /// Waits until the settings have changed since they were last read.
    /// Returns `false` once the actors have stopped and they never will
    /// again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// How long the keeper gets to answer a change. It answers in a moment,
/// so this passes only when it has stopped or is being started again.
pub const ANSWER_DEADLINE: Duration = Duration::from_secs(5);

/// What came of a change the keeper was asked for, from the task that
/// asked.
#[acton_message]
struct Answered {
    /// The number the change was asked under.
    ask: u64,
    /// What the keeper said, or that it said nothing in time.
    outcome: Outcome,
    /// A change the keeper holds for a typed word, to be given back.
    withdraw: Option<WithdrawChange>,
}

/// What every incarnation of the actor is started with.
#[derive(Clone, Debug)]
pub struct Start {
    /// The engine's configuration keeper.
    pub keeper: ActorHandle,
    /// How long the keeper gets to answer a change.
    pub answer_within: Duration,
    /// The setup file the engine was started from and whose it is.
    pub source: Option<Candidate>,
    /// Where the window reads the settings from.
    pub feed: watch::Sender<SettingsView>,
}

/// What the engine holds, as its keeper last said.
#[acton_actor(no_default)]
pub struct Settings {
    state: SettingsState,
    feed: watch::Sender<SettingsView>,
    keeper: Option<ActorHandle>,
    answer_within: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            state: SettingsState::default(),
            feed: watch::Sender::new(SettingsView::default()),
            keeper: None,
            answer_within: ANSWER_DEADLINE,
        }
    }
}

/// Sets up the actor: its state, its handlers and its hooks.
///
/// The supervisor calls this for every incarnation. One that had to be
/// started again asks the keeper for its list afresh and goes on with the
/// record of changes the last one published.
pub fn configure(settings: &mut ManagedActor<Idle, Settings>, start: &Start) {
    settings.model.state = SettingsState::of(start.source.clone()).after(&start.feed.borrow());
    settings.model.feed = start.feed.clone();
    settings.model.keeper = Some(start.keeper.clone());
    settings.model.answer_within = start.answer_within;

    settings
        .mutate_on::<Listed>(|actor, ctx| {
            let listed = ctx.message();
            let event = Event::Listed {
                revision: listed.revision,
                file: listed.file.clone(),
                entries: listed.entries.iter().map(entry).collect(),
            };
            Reply::pending(deliver(advance(actor, event)))
        })
        .mutate_on::<Intent>(|actor, ctx| {
            let Intent::Change { key, written, keep } = ctx.message().clone();
            Reply::pending(deliver(advance(
                actor,
                Event::Wanted { key, written, keep },
            )))
        })
        // What came of a change, from the task that asked the keeper.
        .mutate_on::<Answered>(|actor, ctx| {
            let Answered {
                ask,
                outcome,
                withdraw,
            } = ctx.message().clone();
            let withdrawn =
                withdraw.and_then(|withdraw| Some(Outbound::Withdraw(to_keeper(actor)?, withdraw)));
            let outbound = advance(actor, Event::Answered { ask, outcome })
                .into_iter()
                .chain(withdrawn)
                .collect();
            Reply::pending(deliver(outbound))
        })
        .mutate_on::<ConfigChanged>(|actor, ctx| {
            let changed = ctx.message();
            let event = Event::Changed {
                at: seconds_now(),
                revision: changed.revision,
                changes: changed
                    .changes
                    .iter()
                    .map(|(key, value)| (Arc::from(key.as_str()), value.as_deref().map(Arc::from)))
                    .collect(),
                kept: kept(changed.keep),
                by: by(changed.by),
            };
            Reply::pending(deliver(advance(actor, event)))
        });

    // The window may already be open, so say at once what is known. The
    // changes are subscribed to before the list is asked for, so none
    // falls between the two.
    settings.after_start(|actor| {
        actor.model.feed.send_replace(actor.model.state.view());
        let handle = actor.handle().clone();
        let asked = to_keeper(actor).map(Outbound::Read).into_iter().collect();
        Reply::pending(async move {
            handle.subscribe::<ConfigChanged>().await;
            deliver(asked).await;
        })
    });
}

/// Something on its way to the keeper, in an envelope that names this
/// actor as the place the answer comes back to.
enum Outbound {
    /// The question what it holds.
    Read(OutboundEnvelope),
    /// A change the keeper holds for a typed word, given back.
    Withdraw(OutboundEnvelope, WithdrawChange),
}

fn to_keeper(actor: &ManagedActor<Started, Settings>) -> Option<OutboundEnvelope> {
    let keeper = actor.model.keeper.as_ref()?;
    Some(actor.handle().create_envelope(Some(keeper.reply_address())))
}

/// The change the keeper is asked for, in the person's name: the page is
/// where a person asks, and nothing else sends this.
#[must_use]
pub fn change(path: &[String], value: Value, keep: Keep) -> ChangeSettings {
    let Value::Number(number) = value;
    let change = [SettingChange::set(path.iter().cloned(), number.get())];
    match keep {
        Keep::ThisRun => ChangeSettings::for_this_run(change, Caller::Person),
        Keep::Saved => ChangeSettings::saved(change, Caller::Person),
    }
}

/// Feeds one event to the state and publishes the result. Returns what
/// the event calls for sending to the keeper.
fn advance(actor: &mut ManagedActor<Started, Settings>, event: Event) -> Vec<Outbound> {
    let effects = actor.model.state.apply(event);
    actor.model.feed.send_replace(actor.model.state.view());
    effects
        .into_iter()
        .filter_map(|effect| {
            let envelope = to_keeper(actor)?;
            match effect {
                Effect::Read => Some(Outbound::Read(envelope)),
                Effect::Change {
                    ask,
                    path,
                    value,
                    keep,
                } => {
                    ask_for(actor, ask, change(&path, value, keep));
                    None
                }
            }
        })
        .collect()
}

/// Starts the task that asks the keeper for `change` and tells this actor
/// what came of it.
///
/// The task is the actor's own: the actor does not stop before it has
/// ended, and it ends when the keeper has answered or its time is up.
fn ask_for(actor: &ManagedActor<Started, Settings>, ask: u64, change: ChangeSettings) {
    let Some(keeper) = actor.model.keeper.clone() else {
        return;
    };
    let within = actor.model.answer_within;
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let (outcome, withdraw) = match keeper.ask_with_timeout(change, within).await {
            Ok(answer) => read(answer),
            Err(error) => {
                tracing::debug!(%error, "the keeper did not answer a change");
                (Outcome::Unanswered, None)
            }
        };
        back.send(Answered {
            ask,
            outcome,
            withdraw,
        })
        .await;
    }));
}

/// What the keeper said to a change, as far as the app takes it in.
///
/// Nothing of the answer is logged. Of a change the keeper holds for a
/// typed word only the ticket is read, to give the change back: the word
/// and what it stands for are for the person's eyes, and this version has
/// nowhere to show them.
#[must_use]
pub fn read(answer: SettingsOutcome) -> (Outcome, Option<WithdrawChange>) {
    match answer {
        SettingsOutcome::Changed { note, .. } => (
            Outcome::Changed {
                note: note.as_deref().map(Arc::from),
            },
            None,
        ),
        SettingsOutcome::Refused { why } => (Outcome::Refused(Arc::from(why.as_str())), None),
        SettingsOutcome::Held { ticket, .. } => (Outcome::Held, Some(WithdrawChange { ticket })),
        _ => (Outcome::Other, None),
    }
}

async fn deliver(outbound: Vec<Outbound>) {
    for outbound in outbound {
        match outbound {
            Outbound::Read(envelope) => envelope.send(ListSettings).await,
            Outbound::Withdraw(envelope, withdraw) => envelope.send(withdraw).await,
        }
    }
}

/// One setting, in the engine's own words. A value is written as a setup
/// file writes it, which is how the keeper announces a change to it.
///
/// One thing the engine says is left out: what the next start will have,
/// for a key the app never hands the engine. The engine reads that from
/// its file, and the app starts every engine without that part of the
/// file, so it would not be true here.
fn entry(setting: &SettingEntry) -> Entry {
    Entry {
        key: Arc::from(setting.key.join(".")),
        name: Arc::from(setting.name),
        group: Arc::from(setting.group.name()),
        about: Arc::from(setting.about),
        value: setting
            .value
            .as_ref()
            .map(|value| Arc::from(value.to_string())),
        shown: Arc::from(setting.shown.as_str()),
        source: Arc::from(setting.source.shown()),
        next: setting
            .next
            .as_ref()
            .filter(|_| setup::handed_on(&setting.key))
            .map(|next| Next {
                shown: Arc::from(next.shown.as_str()),
                source: Arc::from(next.source.shown()),
            }),
        provider: setting
            .provider
            .as_ref()
            .map(|provider| Arc::from(provider.name.as_str())),
        path: setting.key.iter().cloned().collect(),
        takes: takes(&setting.kind),
        at_once: setting.when == SettingWhen::AtOnce,
    }
}

/// What a change to a setting of this kind takes, as far as the page has
/// a control for it.
#[must_use]
pub fn takes(kind: &SettingKind) -> Takes {
    match kind {
        SettingKind::Decimal { least, most } => {
            match (Finite::new(*least), Finite::new(*most)) {
                (Some(least), Some(most)) => Takes::Number { least, most },
                // A range the page cannot hold a number to.
                _ => Takes::Other,
            }
        }
        _ => Takes::Other,
    }
}

/// The time on the person's clock, for saying how long ago a change was.
fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// How long the engine says a change is kept.
#[must_use]
pub fn kept(keep: KeepSetting) -> Kept {
    match keep {
        KeepSetting::Saved => Kept::Saved,
        KeepSetting::ThisRun => Kept::ThisRun,
        _ => Kept::Other,
    }
}

/// Who the engine says asked for a change.
#[must_use]
pub fn by(caller: Caller) -> By {
    match caller {
        Caller::Person => By::Person,
        Caller::Model => By::Model,
        Caller::Program => By::Program,
        _ => By::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_asked_in_the_persons_name_and_kept_as_they_said() {
        let path = ["providers", "gpt-5.2", "temperature"].map(str::to_owned);
        let value = Value::Number(Finite::written("0.2").expect("a number"));

        let for_now = change(&path, value, Keep::ThisRun);
        assert_eq!(for_now.by, Caller::Person);
        assert_eq!(for_now.keep, KeepSetting::ThisRun);
        assert_eq!(
            for_now.changes,
            [SettingChange::set(
                ["providers", "gpt-5.2", "temperature"],
                0.2
            )]
        );

        let saved = change(&path, value, Keep::Saved);
        assert_eq!(saved.by, Caller::Person);
        assert_eq!(saved.keep, KeepSetting::Saved);
    }

    #[test]
    fn the_page_has_a_control_for_a_number_in_a_range_and_nothing_else_yet() {
        let number = |written| Finite::written(written).expect("a number");
        assert_eq!(
            takes(&SettingKind::Decimal {
                least: 0.0,
                most: 2.0
            }),
            Takes::Number {
                least: number("0"),
                most: number("2")
            }
        );
        // A range that is not one cannot hold a number to anything.
        assert_eq!(
            takes(&SettingKind::Decimal {
                least: 0.0,
                most: f64::INFINITY
            }),
            Takes::Other
        );
        assert_eq!(takes(&SettingKind::Text), Takes::Other);
        assert_eq!(takes(&SettingKind::Tokens), Takes::Other);
        assert_eq!(
            takes(&SettingKind::Whole { least: 1, most: 9 }),
            Takes::Other
        );
    }

    #[test]
    fn the_keepers_answer_to_a_change_is_read_for_what_the_page_says() {
        let (made, given_back) = read(SettingsOutcome::Changed {
            revision: 4,
            note: Some("Written without a lock.".to_owned()),
        });
        assert_eq!(
            made,
            Outcome::Changed {
                note: Some(Arc::from("Written without a lock."))
            }
        );
        assert!(given_back.is_none());

        // A refusal is the keeper's sentence, and nothing is given back.
        let (refused, given_back) = read(SettingsOutcome::Refused {
            why: "Not now.".to_owned(),
        });
        assert_eq!(refused, Outcome::Refused(Arc::from("Not now.")));
        assert!(given_back.is_none());
    }

    #[test]
    fn the_engines_words_for_a_change_are_taken_as_they_are() {
        assert_eq!(kept(KeepSetting::Saved), Kept::Saved);
        assert_eq!(kept(KeepSetting::ThisRun), Kept::ThisRun);
        assert_eq!(by(Caller::Person), By::Person);
        assert_eq!(by(Caller::Model), By::Model);
        assert_eq!(by(Caller::Program), By::Program);
    }
}
