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
//!
//! A change that loosens something is held by the keeper until the person
//! has typed a word. The actor hands the keeper what they typed, as they
//! typed it, and gives a held change back when nobody is going to answer
//! it: the person left it, the page closed, the answer came after its
//! time, or the actor was started again.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use acton_ai::config::{
    Caller, ChangeSettings, ConfigChanged, ConfigFileInvalid, ConfigReloaded, ConfirmChange,
    KeepSetting, ListSettings, SettingChange, SettingEntry, SettingKind, SettingSource,
    SettingWhen, SettingsList as Listed, SettingsOutcome, WithdrawChange,
};
use acton_ai::types::SettingsTicket;
use acton_reactive::prelude::runtime::mpsc;
use acton_reactive::prelude::runtime::sync::{CancellationToken, watch};
use acton_reactive::prelude::*;

use super::held::{ForEyes, Held};
use super::here;
use super::state::{
    By, Came, Choice, Effect, Entry, Event, FileNews, Found, Keep, Kept, Next, NotTaken, Outcome,
    Price, SettingsState, SettingsView, Takes, Value,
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
    /// Go back from a setting's value to what the file has, or to the
    /// engine's default ([`Entry::back`]).
    Back {
        /// The setting, by the key the page shows it under.
        key: Arc<str>,
    },
    /// Go ahead with the change the keeper holds, with what the person
    /// typed for its word. Only what a person typed is ever sent here.
    Confirm {
        /// What they typed, as they typed it.
        typed: ForEyes<Arc<str>>,
    },
    /// Leave the change that waits as it is: the person said so, or the
    /// page it was on is gone.
    Leave,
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

/// How long an answer is listened for after the page was told that none
/// came, to give back a change the keeper turns out to hold.
pub const GIVE_BACK_WITHIN: Duration = Duration::from_secs(30);

/// What came of a change the keeper was asked for, from the task that
/// asked.
#[acton_message]
struct Answered {
    /// The number the change was asked under.
    ask: u64,
    /// What the keeper said, or that it said nothing in time.
    outcome: Outcome,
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
    /// Whether that file lists the tools that may run.
    pub lists_tools: bool,
    /// The keys whose values the app read from a file the keeper is not told
    /// of, the `acton-ai` command's. The keeper can only say of those that
    /// the program set them.
    pub from_the_file: Arc<BTreeSet<String>>,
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
    /// Says to this incarnation's tasks that it is stopping.
    stopping: CancellationToken,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            state: SettingsState::default(),
            feed: watch::Sender::new(SettingsView::default()),
            keeper: None,
            answer_within: ANSWER_DEADLINE,
            stopping: CancellationToken::new(),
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
    let lists_tools = start.lists_tools;
    let from_the_file = Arc::clone(&start.from_the_file);

    settings
        .mutate_on::<Listed>(move |actor, ctx| {
            let listed = ctx.message();
            let event = Event::Listed {
                revision: listed.revision,
                file: listed.file.clone(),
                entries: entries(listed, lists_tools, &from_the_file),
            };
            Reply::pending(deliver(advance(actor, event)))
        })
        .mutate_on::<Intent>(|actor, ctx| {
            let event = match ctx.message().clone() {
                Intent::Change { key, written, keep } => Event::Wanted { key, written, keep },
                Intent::Back { key } => Event::Back { key },
                Intent::Confirm { typed } => Event::Typed(typed),
                Intent::Leave => Event::LeftAlone,
            };
            Reply::pending(deliver(advance(actor, event)))
        })
        // What came of a change or of a typed word, from the task that
        // asked the keeper.
        .mutate_on::<Answered>(|actor, ctx| {
            let Answered { ask, outcome } = ctx.message().clone();
            Reply::pending(deliver(advance(actor, Event::Answered { ask, outcome })))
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
        })
        // The app's own file was edited while the engine ran. What counts
        // of it at once came as a change before this.
        .mutate_on::<ConfigReloaded>(move |actor, ctx| {
            let rule = actor.model.state.value(here::APPROVAL);
            let event = Event::FileRead(FileNews {
                at: seconds_now(),
                found: waiting(ctx.message(), rule, lists_tools),
            });
            Reply::pending(deliver(advance(actor, event)))
        })
        .mutate_on::<ConfigFileInvalid>(|actor, ctx| {
            let event = Event::FileRead(FileNews {
                at: seconds_now(),
                found: Found::Unusable(Arc::from(ctx.message().why.as_str())),
            });
            Reply::pending(deliver(advance(actor, event)))
        });

    // The window may already be open, so say at once what is known. The
    // changes are subscribed to before the list is asked for, so none
    // falls between the two.
    settings.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
    settings.after_start(|actor| {
        actor.model.feed.send_replace(actor.model.state.view());
        let handle = actor.handle().clone();
        // A change the last incarnation left held is given back first.
        let given_back = actor.model.state.left_held().map(Effect::Withdraw);
        let asked = carry_out(
            actor,
            given_back.into_iter().chain([Effect::Read]).collect(),
        );
        Reply::pending(async move {
            handle.subscribe::<ConfigChanged>().await;
            handle.subscribe::<ConfigReloaded>().await;
            handle.subscribe::<ConfigFileInvalid>().await;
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
    let key = path.iter().cloned();
    let change = [match value {
        Value::Number(number) => SettingChange::set(key, number.get()),
        // A count the page took is one a setup file can hold.
        Value::Whole(whole) => SettingChange::set(key, i64::try_from(whole).unwrap_or(i64::MAX)),
        Value::Word(word) => SettingChange::set(key, word.to_string()),
        Value::Switch(on) => SettingChange::set(key, on),
        Value::Unset => SettingChange::unset(key),
        // Prices for cached input that stand beside the two stay.
        Value::Price(price) => SettingChange::set(
            key,
            SettingKind::price(price.input.get(), price.output.get()),
        ),
    }];
    match keep {
        Keep::ThisRun => ChangeSettings::for_this_run(change, Caller::Person),
        Keep::Saved => ChangeSettings::saved(change, Caller::Person),
    }
}

/// What the keeper is handed for the word of a change it holds: what the
/// person typed, with nothing done to it. The keeper is the one who
/// decides what counts as the word.
#[must_use]
pub fn confirm(ticket: SettingsTicket, typed: &ForEyes<Arc<str>>) -> ConfirmChange {
    ConfirmChange {
        ticket,
        word: typed.shown().to_string(),
    }
}

/// Feeds one event to the state and publishes the result. Returns what
/// the event calls for sending to the keeper.
fn advance(actor: &mut ManagedActor<Started, Settings>, event: Event) -> Vec<Outbound> {
    let effects = actor.model.state.apply(event);
    actor.model.feed.send_replace(actor.model.state.view());
    carry_out(actor, effects)
}

/// Starts what `effects` call for and returns what is left to send.
fn carry_out(actor: &ManagedActor<Started, Settings>, effects: Vec<Effect>) -> Vec<Outbound> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Read => Some(Outbound::Read(to_keeper(actor)?)),
            Effect::Change {
                ask,
                path,
                value,
                keep,
            } => {
                ask_for(actor, ask, Question::Change(change(&path, value, keep)));
                None
            }
            Effect::Confirm { ask, ticket, typed } => {
                ask_for(actor, ask, Question::Word(confirm(ticket, &typed)));
                None
            }
            Effect::Withdraw(ticket) => Some(Outbound::Withdraw(
                to_keeper(actor)?,
                WithdrawChange { ticket },
            )),
        })
        .collect()
}

/// What a task asks the keeper.
enum Question {
    /// For a change.
    Change(ChangeSettings),
    /// To go ahead with a change it holds, with the person's word.
    Word(ConfirmChange),
}

/// Starts the task that asks the keeper `question` and tells this actor
/// what came of it.
///
/// The task is the actor's own: the actor does not stop before it has
/// ended, and it ends when the keeper has answered or stopped, or when
/// [`GIVE_BACK_WITHIN`] is up. Once the actor is stopping it listens no
/// longer for an answer that is already late, so a stop never waits for a
/// keeper that says nothing for longer than the page does.
fn ask_for(actor: &ManagedActor<Started, Settings>, ask: u64, question: Question) {
    let Some(keeper) = actor.model.keeper.clone() else {
        return;
    };
    let within = actor.model.answer_within;
    let stopping = actor.model.stopping.clone();
    let back = actor.handle().clone();
    drop(actor.handle().tracker().spawn(async move {
        let asked = keeper.clone();
        let keeper = asked.clone();
        let answer = async move {
            let answer = match question {
                Question::Change(change) => asked.ask_with_timeout(change, GIVE_BACK_WITHIN).await,
                Question::Word(word) => asked.ask_with_timeout(word, GIVE_BACK_WITHIN).await,
            };
            answer
                .inspect_err(|error| tracing::debug!(%error, "the keeper did not answer"))
                .ok()
        };
        let tell = async |outcome| back.send(Answered { ask, outcome }).await;
        let give_back = async |ticket| keeper.send(WithdrawChange { ticket }).await;
        heard(answer, within, &stopping, tell, give_back).await;
    }));
}

/// Waits for the keeper's `answer` and tells the actor what came of it.
///
/// The actor is told within `within`, with the answer or that none came,
/// so the page does not go on waiting. The answer is still listened for
/// after that, until the actor is `stopping`. A late one cannot be shown
/// as the answer to anything, so all that is done about it is to give
/// back a change the keeper holds: nobody is going to type a word for it.
/// The same goes for a held change told to an actor that is stopping,
/// which may not take it in.
async fn heard(
    answer: impl Future<Output = Option<SettingsOutcome>>,
    within: Duration,
    stopping: &CancellationToken,
    tell: impl AsyncFnOnce(Outcome),
    give_back: impl AsyncFnOnce(SettingsTicket),
) {
    let mut answer = std::pin::pin!(answer);
    // The runtime's own clock: this runs in a task of the actor's.
    let for_nobody = match runtime::time::timeout(within, &mut answer).await {
        Ok(Some(answer)) => {
            let held = ticket_of(&answer);
            tell(read(answer)).await;
            held.filter(|_| stopping.is_cancelled())
        }
        Ok(None) => {
            tell(Outcome::Unanswered).await;
            None
        }
        Err(_) => {
            tell(Outcome::Unanswered).await;
            tokio::select! {
                biased;
                late = &mut answer => late.as_ref().and_then(ticket_of),
                () = stopping.cancelled() => None,
            }
        }
    };
    if let Some(ticket) = for_nobody {
        give_back(ticket).await;
    }
}

/// The ticket of a change the keeper holds, if `answer` says it holds
/// one.
fn ticket_of(answer: &SettingsOutcome) -> Option<SettingsTicket> {
    match answer {
        SettingsOutcome::Held { ticket, .. } => Some(ticket.clone()),
        _ => None,
    }
}

/// What the keeper said to a change, as the page takes it in.
///
/// Nothing of the answer is logged. The word of a change the keeper holds
/// and what the change means go on in a type that cannot be printed.
#[must_use]
pub fn read(answer: SettingsOutcome) -> Outcome {
    match answer {
        SettingsOutcome::Changed { note, .. } => Outcome::Changed {
            note: note.as_deref().map(Arc::from),
        },
        SettingsOutcome::Refused { why } => Outcome::Refused(Arc::from(why.as_str())),
        SettingsOutcome::Held {
            ticket,
            word,
            means,
        } => Outcome::Held(Held::new(ticket, &word, &means)),
        _ => Outcome::Other,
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
    let key = setting.key.join(".");
    Entry {
        name: Arc::from(setting.name),
        group: Arc::from(setting.group.name()),
        about: Arc::from(setting.about),
        value: written(setting),
        shown: Arc::from(setting.shown.as_str()),
        source: Arc::from(setting.source.shown()),
        came: came(&setting.source),
        stands: would_give(
            &setting.kind,
            &setting.source,
            setting.value.as_ref().map(ToString::to_string).as_deref(),
            |name| Some(setting.value.as_ref()?.get(name)?.to_string()),
        ),
        next: setting
            .next
            .as_ref()
            .filter(|_| setup::handed_on(&setting.key))
            .map(|next| Next {
                shown: Arc::from(next.shown.as_str()),
                source: Arc::from(next.source.shown()),
                came: came(&next.source),
                value: would_give(
                    &setting.kind,
                    &next.source,
                    next.value.as_ref().map(ToString::to_string).as_deref(),
                    |name| Some(next.value.as_ref()?.get(name)?.to_string()),
                ),
            }),
        resets: setting.resets,
        // Whether there is a file to write to is said beside the list.
        like_the_file: false,
        saves: false,
        provider: setting
            .provider
            .as_ref()
            .map(|provider| Arc::from(provider.name.as_str())),
        path: setting.key.iter().cloned().collect(),
        takes: here::taken_here(&key, takes(&setting.kind)),
        at_once: setting.when == SettingWhen::AtOnce,
        key: Arc::from(key),
    }
}

/// The keeper's list as the page's entries.
///
/// What the next start has for the rule about changes is the window's
/// own reading of the file, and it is said only where the keeper has the
/// file the app starts from: the app's own. Of any other file the keeper
/// knows nothing, so what it concludes about a next start would not be
/// true here. `lists_tools` says whether the setup lists the tools that
/// may run, which the next start goes by where it does not refuse.
/// `from_the_file` has the keys of [`Start::from_the_file`].
fn entries(listed: &Listed, lists_tools: bool, from_the_file: &BTreeSet<String>) -> Vec<Entry> {
    listed
        .entries
        .iter()
        .map(|setting| {
            let mut listed_as = entry(setting);
            if setting.source == SettingSource::Host && from_the_file.contains(&*listed_as.key) {
                listed_as.came = Came::File;
            }
            if &*listed_as.key != here::APPROVAL {
                return listed_as;
            }
            let next = setting
                .next
                .as_ref()
                .filter(|_| listed.file.is_some())
                .and_then(|next| {
                    let rule = here::next_rule(
                        setting.value.as_ref().map(ToString::to_string).as_deref(),
                        next.value.as_ref().map(ToString::to_string).as_deref(),
                        lists_tools,
                    )?;
                    Some(Next {
                        shown: Arc::from(rule.label()),
                        source: Arc::from(next.source.shown()),
                        came: came(&next.source),
                        // One of the two rules is picked for this one, and
                        // it goes back no other way.
                        value: None,
                    })
                });
            Entry { next, ..listed_as }
        })
        .collect()
}

/// The value in force, as the page writes it: a price as its two amounts,
/// and any other as a file has it.
fn written(setting: &SettingEntry) -> Option<Arc<str>> {
    let value = setting.value.as_ref()?;
    if setting.kind != SettingKind::Price {
        return Some(Arc::from(value.to_string()));
    }
    let price = price_of(|name| Some(value.get(name)?.to_string()))?;
    Some(Arc::from(price.to_string()))
}

/// The price a setup file has in a table whose fields `field` reads.
fn price_of(field: impl Fn(&str) -> Option<String>) -> Option<Price> {
    let amount = |name| Finite::written(&field(name)?);
    Some(Price {
        input: amount("input_per_mtok")?,
        output: amount("output_per_mtok")?,
    })
}

/// Where the engine says a value came from, as far as the page goes by it.
fn came(source: &SettingSource) -> Came {
    match source {
        SettingSource::File => Came::File,
        SettingSource::ThisRun => Came::ThisRun,
        SettingSource::Default | SettingSource::Because(_) => Came::Default,
        _ => Came::Elsewhere,
    }
}

/// What a change would have to give a setting of this `kind` for it to have
/// the value that came from `source`, which a setup file writes as `text`,
/// or in a table with a `field` for each amount of a price. `None` where the
/// page has no such change.
fn would_give(
    kind: &SettingKind,
    source: &SettingSource,
    text: Option<&str>,
    field: impl Fn(&str) -> Option<String>,
) -> Option<Value> {
    match (came(source), kind) {
        (Came::Default, _) => Some(Value::Unset),
        (_, SettingKind::Price) => price_of(field).map(Value::Price),
        _ => Value::in_a_file(text?),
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
        SettingKind::Whole { least, most } => Takes::Whole {
            least: *least,
            most: *most,
        },
        SettingKind::Tokens => Takes::Tokens,
        SettingKind::Dollars => Takes::Dollars,
        SettingKind::Price => Takes::Price,
        SettingKind::Choice(choices) => choices
            .iter()
            .map(|choice| {
                let (word, value) = match choice.value.as_bool() {
                    // The engine's list calls the two on and off.
                    Some(on) => (choice.label.as_str(), Value::Switch(on)),
                    None => {
                        let word = choice.value.as_str()?;
                        (word, Value::Word(Arc::from(word)))
                    }
                };
                Some(Choice {
                    word: Arc::from(word),
                    value,
                    means: Arc::from(choice.note.as_str()),
                })
            })
            .collect::<Option<Arc<[Choice]>>>()
            // A choice between anything else has no control here.
            .map_or(Takes::Other, Takes::OneOf),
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
        Caller::File => By::File,
        _ => By::Other,
    }
}

/// What of an edited setup file does not count yet, as far as it makes a
/// difference to the app. `rule` is what the engine holds for the rule
/// about changes.
///
/// The window has its own reading of that rule: "auto" asks, like "ask".
/// So an edit that comes to the same rule is not told, and what the engine
/// says the edit would mean is left out.
fn waiting(read: &ConfigReloaded, rule: Option<&str>, lists_tools: bool) -> Found {
    let loosens = read.held.iter().filter_map(|held| {
        let key: Arc<str> = Arc::from(held.key.join("."));
        if &*key == here::APPROVAL {
            let file = held.value.as_ref().map(ToString::to_string);
            here::next_rule(rule, file.as_deref(), lists_tools)?;
            return Some(NotTaken {
                key,
                means: Arc::from([]),
            });
        }
        setup::counts_here(&held.key).then(|| NotTaken {
            key,
            means: held.means.iter().map(|one| Arc::from(&**one)).collect(),
        })
    });
    Found::Waiting {
        loosens: loosens.collect(),
        later: read
            .next_start
            .iter()
            .filter(|key| setup::counts_here(key))
            .map(|key| Arc::from(key.join(".")))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_asked_in_the_persons_name_and_kept_as_they_said() {
        let path = ["providers", "gpt-5.2", "temperature"].map(str::to_owned);
        let value = Value::Number(Finite::written("0.2").expect("a number"));

        let for_now = change(&path, value.clone(), Keep::ThisRun);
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

        // A count of tokens goes as a whole number, the way a setup file
        // writes one.
        let cap = ["budget", "provider_tokens", "local"].map(str::to_owned);
        assert_eq!(
            change(&cap, Value::Whole(2_000_000), Keep::ThisRun).changes,
            [SettingChange::set(
                ["budget", "provider_tokens", "local"],
                2_000_000_i64
            )]
        );

        // A price goes as the engine's own form of one.
        let price = ["providers", "local", "pricing"].map(str::to_owned);
        let costs = Value::Price(Price::written("3/15").expect("a price"));
        assert_eq!(
            change(&price, costs, Keep::ThisRun).changes,
            [SettingChange::set(
                ["providers", "local", "pricing"],
                SettingKind::price(3.0, 15.0)
            )]
        );
    }

    #[test]
    fn the_page_has_a_control_for_a_number_in_a_range_and_a_count_of_tokens() {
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
        assert_eq!(takes(&SettingKind::Tokens), Takes::Tokens);
        assert_eq!(takes(&SettingKind::Dollars), Takes::Dollars);
        assert_eq!(takes(&SettingKind::Price), Takes::Price);
        assert_eq!(
            takes(&SettingKind::Whole { least: 1, most: 9 }),
            Takes::Whole { least: 1, most: 9 }
        );
    }

    #[test]
    fn the_keepers_answer_to_a_change_is_read_for_what_the_page_says() {
        assert_eq!(
            read(SettingsOutcome::Changed {
                revision: 4,
                note: Some("Written without a lock.".to_owned()),
            }),
            Outcome::Changed {
                note: Some(Arc::from("Written without a lock."))
            }
        );
        // A refusal is the keeper's sentence.
        assert_eq!(
            read(SettingsOutcome::Refused {
                why: "Not now.".to_owned(),
            }),
            Outcome::Refused(Arc::from("Not now."))
        );
        // A held change keeps its ticket, its word and what it means.
        let ticket = SettingsTicket::new();
        let Outcome::Held(held) = read(held_with(&ticket)) else {
            panic!("a held change is read as held");
        };
        assert_eq!(held.ticket, ticket);
        assert_eq!(&**held.word.shown(), "raise");
        assert_eq!(&*held.means.shown()[0], "The cap goes up.");
    }

    #[test]
    fn the_keeper_is_handed_what_the_person_typed_as_they_typed_it() {
        let ticket = SettingsTicket::new();
        let handed = confirm(ticket.clone(), &ForEyes::new(Arc::from(" Raise\t")));
        assert_eq!(handed.ticket, ticket);
        assert_eq!(handed.word, " Raise\t");
    }

    fn held_with(ticket: &SettingsTicket) -> SettingsOutcome {
        SettingsOutcome::Held {
            ticket: ticket.clone(),
            word: "raise".to_owned(),
            means: vec!["The cap goes up.".to_owned()],
        }
    }

    /// What `heard` told the actor and gave back to the keeper, when the
    /// keeper answers `answer` after `after` and the page waits `within`.
    async fn heard_after(
        answer: Option<SettingsOutcome>,
        after: Duration,
        within: Duration,
    ) -> (Vec<Outcome>, Vec<SettingsTicket>) {
        heard_until(answer, after, within, &CancellationToken::new()).await
    }

    /// [`heard_after`], for an actor that says through `stopping` when it
    /// stops.
    async fn heard_until(
        answer: Option<SettingsOutcome>,
        after: Duration,
        within: Duration,
        stopping: &CancellationToken,
    ) -> (Vec<Outcome>, Vec<SettingsTicket>) {
        let (told, mut tellings) = mpsc::channel(4);
        let (given, mut givings) = mpsc::channel(4);
        heard(
            async move {
                tokio::time::sleep(after).await;
                answer
            },
            within,
            stopping,
            async |outcome| drop(told.send(outcome).await),
            async |ticket| drop(given.send(ticket).await),
        )
        .await;
        let mut outcomes = Vec::new();
        while let Ok(outcome) = tellings.try_recv() {
            outcomes.push(outcome);
        }
        let mut tickets = Vec::new();
        while let Ok(ticket) = givings.try_recv() {
            tickets.push(ticket);
        }
        (outcomes, tickets)
    }

    const SOON: Duration = Duration::from_millis(1);
    const LATER: Duration = Duration::from_millis(60);
    const A_WHILE: Duration = Duration::from_millis(20);

    #[tokio::test]
    async fn an_answer_in_time_is_told_and_nothing_is_given_back() {
        let ticket = SettingsTicket::new();
        let (told, given_back) = heard_after(Some(held_with(&ticket)), SOON, A_WHILE).await;

        // The held change is the page's to show: it is not given back.
        assert!(matches!(told.as_slice(), [Outcome::Held(held)] if held.ticket == ticket));
        assert!(given_back.is_empty());
    }

    #[tokio::test]
    async fn a_held_change_that_is_answered_too_late_is_given_back() {
        let ticket = SettingsTicket::new();
        let (told, given_back) = heard_after(Some(held_with(&ticket)), LATER, A_WHILE).await;

        // The page was told in time that no answer came, and nothing else.
        assert_eq!(told, [Outcome::Unanswered]);
        // Nobody will type a word for the change, so the keeper has it back.
        assert_eq!(given_back, [ticket]);
    }

    #[tokio::test]
    async fn an_actor_that_stops_no_longer_listens_for_a_late_answer() {
        let ticket = SettingsTicket::new();
        let stopping = CancellationToken::new();
        let stops = stopping.clone();
        let stop = tokio::spawn(async move {
            tokio::time::sleep(LATER).await;
            stops.cancel();
        });
        let began = std::time::Instant::now();

        // The keeper would answer after a time no test waits for.
        let never = Duration::from_secs(600);
        let (told, given_back) =
            heard_until(Some(held_with(&ticket)), never, A_WHILE, &stopping).await;

        assert_eq!(told, [Outcome::Unanswered]);
        assert!(given_back.is_empty());
        assert!(began.elapsed() < Duration::from_secs(60));
        stop.await.expect("the stop was said");
    }

    #[tokio::test]
    async fn a_held_change_told_to_an_actor_that_is_stopping_is_given_back() {
        let ticket = SettingsTicket::new();
        let stopping = CancellationToken::new();
        stopping.cancel();

        let (told, given_back) =
            heard_until(Some(held_with(&ticket)), SOON, A_WHILE, &stopping).await;

        // It is told, in case the actor still takes it in, and given back
        // in case it does not. Giving back twice changes nothing.
        assert!(matches!(told.as_slice(), [Outcome::Held(held)] if held.ticket == ticket));
        assert_eq!(given_back, [ticket]);
    }

    #[tokio::test]
    async fn a_late_answer_that_holds_nothing_changes_nothing() {
        let late = SettingsOutcome::Changed {
            revision: 1,
            note: None,
        };
        let (told, given_back) = heard_after(Some(late), LATER, A_WHILE).await;
        assert_eq!(told, [Outcome::Unanswered]);
        assert!(given_back.is_empty());

        // A keeper that is gone is told of the same way, at once.
        let (told, given_back) = heard_after(None, SOON, A_WHILE).await;
        assert_eq!(told, [Outcome::Unanswered]);
        assert!(given_back.is_empty());
    }

    #[test]
    fn the_engines_words_for_a_change_are_taken_as_they_are() {
        assert_eq!(kept(KeepSetting::Saved), Kept::Saved);
        assert_eq!(kept(KeepSetting::ThisRun), Kept::ThisRun);
        assert_eq!(by(Caller::Person), By::Person);
        assert_eq!(by(Caller::Model), By::Model);
        assert_eq!(by(Caller::Program), By::Program);
        assert_eq!(by(Caller::File), By::File);
    }
}
