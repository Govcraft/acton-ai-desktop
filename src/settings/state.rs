//! What the engine holds, and what changed in it during this run.
//!
//! The state is a pure function of two things the keeper says: its list
//! of settings, and each change it announces. The list is the engine's
//! own, in the engine's order and words: what each setting is called,
//! which heading it stands under, how its value reads and where the value
//! came from. The app adds no setting and names none itself. The actor feeds them in as
//! [`Event`]s and carries out the one [`Effect`] there is, which is to ask
//! for the list again.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use crate::setup::Candidate;

/// How many changes the record keeps. An engine that runs for days does
/// not fill memory with them, and the window shows the newest.
pub const RECORD_MAX: usize = 200;

/// One setting of the engine, as its keeper lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// The key as a path through the setup file's tables.
    pub key: Arc<str>,
    /// What the engine calls the setting.
    pub name: Arc<str>,
    /// The heading the engine lists it under.
    pub group: Arc<str>,
    /// The engine's sentence on what it does.
    pub about: Arc<str>,
    /// The value in force as a setup file writes it, which is how a
    /// change is announced too. `None` when nothing sets it, and always
    /// for a credential.
    pub value: Option<Arc<str>>,
    /// The value in force, in the engine's words for a list.
    pub shown: Arc<str>,
    /// Where the value came from, in the engine's words.
    pub source: Arc<str>,
    /// What the next start will have, when that is not what is in force.
    pub next: Option<Next>,
    /// The provider it belongs to, for a setting kept under a provider.
    pub provider: Option<Arc<str>>,
}

/// What the next start of the engine will have for a setting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Next {
    /// The value, in the engine's words for a list.
    pub shown: Arc<str>,
    /// Where it will come from, in the engine's words.
    pub source: Arc<str>,
}

/// The settings under one heading, in the engine's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group<'a> {
    /// The heading.
    pub heading: &'a str,
    /// Its settings.
    pub entries: Vec<&'a Entry>,
}

/// `entries` under their headings. The headings come in the order the
/// engine first names each, and the settings of one stay in its order.
#[must_use]
pub fn grouped(entries: &[Entry]) -> Vec<Group<'_>> {
    let mut groups: Vec<Group<'_>> = Vec::new();
    for entry in entries {
        match groups
            .iter_mut()
            .find(|group| group.heading == &*entry.group)
        {
            Some(group) => group.entries.push(entry),
            None => groups.push(Group {
                heading: &entry.group,
                entries: vec![entry],
            }),
        }
    }
    groups
}

/// Whether the keeper has said what it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Listing {
    /// It was asked and has not answered yet.
    #[default]
    Waiting,
    /// It answered.
    Listed,
}

/// How long a change is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// It was written to the setup file.
    Saved,
    /// It holds for as long as this engine runs.
    ThisRun,
    /// The engine named a way this build does not know.
    Other,
}

/// Who asked for a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// The person.
    Person,
    /// The model, through a tool.
    Model,
    /// The program that runs the engine: this app.
    Program,
    /// The engine named a caller this build does not know.
    Other,
}

/// What a key held before a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Was {
    /// Nothing set it.
    Unset,
    /// This value.
    Value(Arc<str>),
    /// Not known: the change was announced before the list it changed
    /// was here.
    Unknown,
}

/// One key of one change the keeper announced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// When the app heard of it, in seconds since 1970.
    pub at: u64,
    /// The key.
    pub key: Arc<str>,
    /// What it held before.
    pub was: Was,
    /// What it holds now. `None` when the key was taken out, so that its
    /// default applies again.
    pub now: Option<Arc<str>>,
    /// How long the change is kept.
    pub kept: Kept,
    /// Who asked for it.
    pub by: By,
}

/// The settings as the window draws them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsView {
    /// Whether the keeper has answered.
    pub listing: Listing,
    /// The keeper's count of the changes it has made.
    pub revision: u64,
    /// The setup file the engine was started from and whose it is, if it
    /// was started from one.
    pub source: Option<Candidate>,
    /// The file the keeper writes a saved change to, if it has one. The
    /// app names one to the engine only when the file is the app's own.
    pub saves_to: Option<PathBuf>,
    /// The engine's settings, in the order its keeper lists them.
    pub entries: Arc<[Entry]>,
    /// The changes announced in this run, oldest first.
    pub record: Arc<[Change]>,
}

/// Something the keeper said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Its list of settings.
    Listed {
        /// The keeper's revision of the list.
        revision: u64,
        /// The file it writes a saved change to.
        file: Option<PathBuf>,
        /// The settings, in the keeper's order.
        entries: Vec<Entry>,
    },
    /// A change it made.
    Changed {
        /// When the app heard of it, in seconds since 1970.
        at: u64,
        /// The keeper's revision with the change in it.
        revision: u64,
        /// The keys that changed, each with its new value, or `None` for
        /// a key that was taken out.
        changes: Vec<(Arc<str>, Option<Arc<str>>)>,
        /// How long the change is kept.
        kept: Kept,
        /// Who asked for it.
        by: By,
    },
}

/// What the actor does about an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Ask the keeper for its list.
    Read,
}

/// What the engine holds, as far as the keeper has said.
#[derive(Clone, Debug, Default)]
pub struct SettingsState {
    listing: Listing,
    revision: u64,
    source: Option<Candidate>,
    saves_to: Option<PathBuf>,
    /// In the keeper's order.
    entries: Vec<Entry>,
    record: VecDeque<Change>,
}

impl SettingsState {
    /// The state of an engine that was started from `source`, before its
    /// keeper has said anything.
    #[must_use]
    pub fn of(source: Option<Candidate>) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    /// Goes on from what another incarnation of the actor published: the
    /// record of changes is the run's, not one incarnation's.
    #[must_use]
    pub fn after(mut self, published: &SettingsView) -> Self {
        self.record = published.record.iter().cloned().collect();
        self
    }

    /// Takes in what the keeper said.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Listed {
                revision,
                file,
                entries,
            } => {
                // A list that was on its way while a newer change arrived
                // says less than what is already held.
                if self.listing == Listing::Listed && revision < self.revision {
                    return Vec::new();
                }
                self.listing = Listing::Listed;
                self.revision = revision;
                self.saves_to = file;
                self.entries = entries;
                Vec::new()
            }
            Event::Changed {
                at,
                revision,
                changes,
                kept,
                by,
            } => self.changed(at, revision, changes, kept, by),
        }
    }

    fn changed(
        &mut self,
        at: u64,
        revision: u64,
        changes: Vec<(Arc<str>, Option<Arc<str>>)>,
        kept: Kept,
        by: By,
    ) -> Vec<Effect> {
        let listed = self.listing == Listing::Listed;
        // Whether the list in hand does not have this change yet.
        let ahead = listed && revision > self.revision;
        // What a key held before is known only when this is the change
        // that follows the list in hand.
        let next = listed && revision == self.revision.saturating_add(1);
        for (key, now) in changes {
            // A key the keeper does not list is not patched in: what it
            // held is not known, and the keeper's next list says whether
            // it is a setting at all.
            let was = match self.entries.iter_mut().find(|entry| entry.key == key) {
                Some(entry) if next => {
                    let was = entry.value.take().map_or(Was::Unset, Was::Value);
                    // Kept so that a change right behind this one says
                    // what it replaced. How the value reads in the list
                    // is the keeper's to say, and its list is on its way.
                    entry.value.clone_from(&now);
                    was
                }
                _ => Was::Unknown,
            };
            if self.record.len() == RECORD_MAX {
                self.record.pop_front();
            }
            self.record.push_back(Change {
                at,
                key,
                was,
                now,
                kept,
                by,
            });
        }
        if next {
            self.revision = revision;
        }
        // A list is on its way to an actor that is still waiting. Any
        // other gets the keeper's own list after a change: only the
        // keeper knows how each setting reads now, where its value comes
        // from and what else the change touched.
        if ahead {
            vec![Effect::Read]
        } else {
            Vec::new()
        }
    }

    /// The settings as the window draws them.
    #[must_use]
    pub fn view(&self) -> SettingsView {
        SettingsView {
            listing: self.listing,
            revision: self.revision,
            source: self.source.clone(),
            saves_to: self.saves_to.clone(),
            entries: self.entries.iter().cloned().collect(),
            record: self.record.iter().cloned().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::Origin;

    fn entry(key: &str, value: &str) -> Entry {
        Entry {
            key: Arc::from(key),
            value: Some(Arc::from(value)),
            ..Entry::default()
        }
    }

    /// A setting nothing sets: the keeper lists it all the same.
    fn unset(key: &str) -> Entry {
        Entry {
            key: Arc::from(key),
            ..Entry::default()
        }
    }

    fn under(group: &str, key: &str) -> Entry {
        Entry {
            group: Arc::from(group),
            ..unset(key)
        }
    }

    fn listed(revision: u64, entries: &[(&str, &str)]) -> Event {
        Event::Listed {
            revision,
            file: None,
            entries: entries
                .iter()
                .map(|(key, value)| entry(key, value))
                .collect(),
        }
    }

    fn changed(revision: u64, changes: &[(&str, Option<&str>)]) -> Event {
        Event::Changed {
            at: 1_000,
            revision,
            changes: changes
                .iter()
                .map(|(key, value)| (Arc::from(*key), value.map(Arc::from)))
                .collect(),
            kept: Kept::ThisRun,
            by: By::Person,
        }
    }

    const TWO: &[(&str, &str)] = &[
        ("default_provider", "\"local\""),
        ("providers.local.temperature", "0.7"),
    ];

    #[test]
    fn nothing_is_listed_until_the_keeper_has_answered() {
        let source = Candidate {
            origin: Origin::Own,
            file: PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml"),
        };
        let mut state = SettingsState::of(Some(source.clone()));

        let before = state.view();
        assert_eq!(before.listing, Listing::Waiting);
        assert!(before.entries.is_empty());
        // Where the setup came from is the app's to say, and is there
        // from the start.
        assert_eq!(before.source, Some(source));

        assert!(state.apply(listed(0, TWO)).is_empty());
        let after = state.view();
        assert_eq!(after.listing, Listing::Listed);
        assert_eq!(after.revision, 0);
        assert_eq!(after.entries.len(), 2);
        assert!(after.record.is_empty());
    }

    #[test]
    fn a_change_is_recorded_with_what_the_key_held_and_the_list_is_asked_for_again() {
        let mut state = SettingsState::default();
        state.apply(listed(4, TWO));

        let effects = state.apply(changed(5, &[("providers.local.temperature", Some("0.2"))]));

        // The keeper's own list follows every change.
        assert_eq!(effects, [Effect::Read]);
        let view = state.view();
        assert_eq!(view.revision, 5);
        // What the key holds is kept at once, for the change that may
        // follow before the list is back.
        assert_eq!(view.entries[1], entry("providers.local.temperature", "0.2"));
        assert_eq!(
            view.record.as_ref(),
            [Change {
                at: 1_000,
                key: Arc::from("providers.local.temperature"),
                was: Was::Value(Arc::from("0.7")),
                now: Some(Arc::from("0.2")),
                kept: Kept::ThisRun,
                by: By::Person,
            }]
        );
    }

    #[test]
    fn a_setting_that_is_set_for_the_first_time_or_taken_out_says_so() {
        let mut state = SettingsState::default();
        state.apply(Event::Listed {
            revision: 0,
            file: None,
            entries: vec![
                entry("default_provider", "\"local\""),
                entry("providers.local.temperature", "0.7"),
                unset("providers.local.max_tokens"),
            ],
        });

        state.apply(changed(
            1,
            &[
                ("providers.local.max_tokens", Some("4096")),
                ("providers.local.temperature", None),
            ],
        ));

        let view = state.view();
        let keys: Vec<&str> = view.entries.iter().map(|entry| &*entry.key).collect();
        // The list stays the keeper's: nothing is added to it or taken
        // from it, and it stays in the keeper's order.
        assert_eq!(
            keys,
            [
                "default_provider",
                "providers.local.temperature",
                "providers.local.max_tokens"
            ]
        );
        assert_eq!(view.record[0].was, Was::Unset);
        assert_eq!(view.record[0].now.as_deref(), Some("4096"));
        assert_eq!(view.record[1].was, Was::Value(Arc::from("0.7")));
        assert_eq!(view.record[1].now, None);
        assert_eq!(view.entries[1].value, None);
    }

    #[test]
    fn a_key_the_keeper_does_not_list_is_recorded_without_a_guess() {
        let mut state = SettingsState::default();
        state.apply(listed(0, TWO));

        let effects = state.apply(changed(1, &[("providers.local.top_p", Some("0.9"))]));

        // The keeper's list says whether it is a setting. Nothing is
        // made up for it here.
        assert_eq!(effects, [Effect::Read]);
        let view = state.view();
        assert_eq!(view.entries.len(), 2);
        assert_eq!(view.record[0].was, Was::Unknown);
        assert_eq!(view.record[0].now.as_deref(), Some("0.9"));
    }

    #[test]
    fn two_changes_before_the_list_is_back_each_say_what_they_replaced() {
        let mut state = SettingsState::default();
        state.apply(listed(0, TWO));

        state.apply(changed(1, &[("providers.local.temperature", Some("0.2"))]));
        state.apply(changed(2, &[("providers.local.temperature", Some("0.4"))]));

        let view = state.view();
        assert_eq!(view.record[0].was, Was::Value(Arc::from("0.7")));
        assert_eq!(view.record[1].was, Was::Value(Arc::from("0.2")));
    }

    #[test]
    fn the_settings_stand_under_the_engines_headings_in_its_order() {
        let entries = [
            under("Model", "default_provider"),
            under("Model", "providers.local.temperature"),
            under("Safety", "sandbox.enabled"),
            under("Context", "context.auto_compact"),
            // A heading the engine comes back to keeps its place.
            under("Safety", "budget.total_usd"),
        ];

        let groups = grouped(&entries);

        let seen: Vec<(&str, Vec<&str>)> = groups
            .iter()
            .map(|group| {
                (
                    group.heading,
                    group.entries.iter().map(|entry| &*entry.key).collect(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "Model",
                    vec!["default_provider", "providers.local.temperature"]
                ),
                ("Safety", vec!["sandbox.enabled", "budget.total_usd"]),
                ("Context", vec!["context.auto_compact"]),
            ]
        );
        assert!(grouped(&[]).is_empty());
    }

    #[test]
    fn a_change_heard_before_its_list_is_recorded_without_a_guess() {
        // The change is announced through the broker and the list comes
        // straight back, so either can be first.
        let mut early = SettingsState::default();
        let effects = early.apply(changed(1, &[("providers.local.temperature", Some("0.2"))]));
        // A list is already on its way.
        assert!(effects.is_empty());
        assert_eq!(early.view().record[0].was, Was::Unknown);
        assert_eq!(early.view().listing, Listing::Waiting);

        // The list that already has the change in it, and then the change.
        let mut late = SettingsState::default();
        late.apply(listed(1, &[("providers.local.temperature", "0.2")]));
        let effects = late.apply(changed(1, &[("providers.local.temperature", Some("0.2"))]));
        assert!(effects.is_empty());
        let view = late.view();
        assert_eq!(view.record[0].was, Was::Unknown);
        assert_eq!(view.revision, 1);
        assert_eq!(view.entries.len(), 1);
    }

    #[test]
    fn a_change_that_skips_a_revision_leaves_the_list_to_the_keeper() {
        let mut state = SettingsState::default();
        state.apply(listed(1, TWO));

        let effects = state.apply(changed(3, &[("providers.local.temperature", Some("0.2"))]));

        assert_eq!(effects, [Effect::Read]);
        let view = state.view();
        // What is held is not patched with a change it may not follow.
        assert_eq!(view.revision, 1);
        assert_eq!(view.entries[1], entry("providers.local.temperature", "0.7"));
        assert_eq!(view.record[0].was, Was::Unknown);

        // The keeper's list settles it.
        state.apply(listed(3, &[("providers.local.temperature", "0.2")]));
        assert_eq!(state.view().revision, 3);
        assert_eq!(state.view().entries.len(), 1);
    }

    #[test]
    fn a_list_older_than_what_is_held_is_let_go() {
        let mut state = SettingsState::default();
        state.apply(listed(2, TWO));
        state.apply(changed(3, &[("providers.local.temperature", Some("0.2"))]));

        // Asked for before the change, answered after it was heard.
        state.apply(listed(2, TWO));

        let view = state.view();
        assert_eq!(view.revision, 3);
        assert_eq!(view.entries[1], entry("providers.local.temperature", "0.2"));
    }

    #[test]
    fn the_record_keeps_the_newest_changes_only() {
        let mut state = SettingsState::default();
        state.apply(listed(0, TWO));
        let turns = u64::try_from(RECORD_MAX).expect("a small number") + 5;
        for revision in 1..=turns {
            let value = revision.to_string();
            state.apply(changed(
                revision,
                &[("providers.local.max_tokens", Some(value.as_str()))],
            ));
        }

        let view = state.view();
        assert_eq!(view.record.len(), RECORD_MAX);
        assert_eq!(view.record[0].now.as_deref(), Some("6"));
        let last = turns.to_string();
        assert_eq!(
            view.record[RECORD_MAX - 1].now.as_deref(),
            Some(last.as_str())
        );
    }

    #[test]
    fn an_actor_that_starts_again_goes_on_with_the_runs_record() {
        let mut first = SettingsState::default();
        first.apply(listed(0, TWO));
        first.apply(changed(1, &[("providers.local.temperature", Some("0.2"))]));
        let published = first.view();

        let second = SettingsState::of(None).after(&published);

        let view = second.view();
        // The list is asked for afresh, and the record is kept.
        assert_eq!(view.listing, Listing::Waiting);
        assert!(view.entries.is_empty());
        assert_eq!(view.record, published.record);
    }
}
