//! The actor that owns what the window shows of the engine's settings.
//!
//! It talks to the engine's configuration keeper by message and never
//! waits for it: a question goes out in an envelope that names this actor
//! as the place the answer comes back to, and the answer is handled as a
//! message like any other. Each change the keeper makes reaches it through
//! the engine's broker, whoever asked for the change.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use acton_ai::config::{
    Caller, ConfigChanged, KeepSetting, ListSettings, SettingEntry, SettingsList as Listed,
};
use acton_reactive::prelude::runtime::sync::watch;
use acton_reactive::prelude::*;

use super::state::{By, Effect, Entry, Event, Kept, Next, SettingsState, SettingsView};
use crate::setup::{self, Candidate};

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

/// What every incarnation of the actor is started with.
#[derive(Clone, Debug)]
pub struct Start {
    /// The engine's configuration keeper.
    pub keeper: ActorHandle,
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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            state: SettingsState::default(),
            feed: watch::Sender::new(SettingsView::default()),
            keeper: None,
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
        let asked = ask(actor);
        Reply::pending(async move {
            handle.subscribe::<ConfigChanged>().await;
            deliver(asked).await;
        })
    });
}

/// A question on its way to the keeper, with this actor as the place the
/// answer comes back to.
type Asked = Option<OutboundEnvelope>;

fn ask(actor: &ManagedActor<Started, Settings>) -> Asked {
    let keeper = actor.model.keeper.as_ref()?;
    Some(actor.handle().create_envelope(Some(keeper.reply_address())))
}

/// Feeds one event to the state and publishes the result. Returns the
/// question to send the keeper, if the event calls for one.
fn advance(actor: &mut ManagedActor<Started, Settings>, event: Event) -> Asked {
    let effects = actor.model.state.apply(event);
    actor.model.feed.send_replace(actor.model.state.view());
    effects.into_iter().find_map(|effect| match effect {
        Effect::Read => ask(actor),
    })
}

async fn deliver(asked: Asked) {
    if let Some(envelope) = asked {
        envelope.send(ListSettings).await;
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
    fn the_engines_words_for_a_change_are_taken_as_they_are() {
        assert_eq!(kept(KeepSetting::Saved), Kept::Saved);
        assert_eq!(kept(KeepSetting::ThisRun), Kept::ThisRun);
        assert_eq!(by(Caller::Person), By::Person);
        assert_eq!(by(Caller::Model), By::Model);
        assert_eq!(by(Caller::Program), By::Program);
    }
}
