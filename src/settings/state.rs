//! What the engine holds, and what changed in it during this run.
//!
//! The state is a pure function of two things the keeper says: its list
//! of settings, and each change it announces. The list is the engine's
//! own, in the engine's order and words: what each setting is called,
//! which heading it stands under, how its value reads and where the value
//! came from. The app adds no setting and names none itself.
//!
//! A change the person asks for on the page goes the same way round: the
//! state says what to ask the keeper, the keeper decides, and what it
//! answers is shown under the setting. Nothing is changed in the list by
//! the app: the keeper announces the change and lists the setting anew.
//!
//! The actor feeds all of it in as [`Event`]s and carries out each
//! [`Effect`].

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use crate::number::Finite;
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
    /// The key in parts, one for each table of the setup file, as the
    /// keeper takes it in a change. A provider's name can have a dot in
    /// it, so the parts cannot be read back out of [`key`](Self::key).
    pub path: Arc<[String]>,
    /// What a change to it takes.
    pub takes: Takes,
    /// Whether the engine says that something running can take a change
    /// to it. That is the engine's word on the setting, and not yet a
    /// promise: whoever owns the value has to carry the change out.
    pub at_once: bool,
}

/// What a change to a setting takes, as far as the page can ask for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Takes {
    /// Something the page has no control for.
    #[default]
    Other,
    /// A number in this range, which is the engine's own. The engine's
    /// keeper takes a number outside it, so the page holds a change to
    /// the range before it asks.
    Number {
        /// The least it may be.
        least: Finite,
        /// The most it may be.
        most: Finite,
    },
}

/// How long a change the person asks for is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// For as long as this engine runs. A new chat starts an engine from
    /// the file again.
    ThisRun,
    /// Written to the setup file, which the keeper does only for a file
    /// the app named to it: the app's own.
    Saved,
}

/// The value a change gives a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    /// A number.
    Number(Finite),
}

/// A change the person asked for on the page, and what became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// The setting it is about.
    pub key: Arc<str>,
    /// How long it was to be kept.
    pub keep: Keep,
    /// What became of it.
    pub standing: Standing,
}

/// What became of a change the person asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The keeper has it and has not answered.
    Asking,
    /// The keeper made it.
    Made {
        /// Something the keeper wants known about how it was saved.
        note: Option<Arc<str>>,
    },
    /// Nothing was changed, and why, in a sentence.
    Refused(Arc<str>),
    /// The keeper did not answer, so it is not known whether it was made.
    Unknown,
}

/// What the keeper said to a change.
///
/// A change the keeper holds for a typed word arrives here as
/// [`Outcome::Held`] and nothing more: the word and what it stands for
/// are for the person's eyes, and this version has no place to show them,
/// so they are not taken in at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It is made.
    Changed {
        /// Something the keeper wants known about how it was saved.
        note: Option<Arc<str>>,
    },
    /// It is not made, and why.
    Refused(Arc<str>),
    /// The keeper holds it until a word is typed.
    Held,
    /// An answer this build does not know.
    Other,
    /// No answer came in the time it was given.
    Unanswered,
}

/// What the page says when the keeper holds a change for a typed word.
pub const NEEDS_A_WORD: &str = "Nothing was changed. The engine holds this change until a word \
    is typed, and this version cannot ask you for one yet.";

/// What the page says when the keeper did not answer a change. The change
/// may have been made all the same, and the list is where that shows.
pub const NOT_KNOWN: &str = "The engine did not answer, so it is not known whether the change \
    was made. Look at the value above.";

/// What the page says to an answer this build does not know.
pub const NOT_UNDERSTOOD: &str =
    "The engine answered in a way this version does not know. Look at the value above.";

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
    /// The change the person last asked for on the page, and what became
    /// of it.
    pub asked: Option<Asked>,
}

/// Something the keeper said, or the person asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The person asked for a setting to be changed.
    Wanted {
        /// The setting.
        key: Arc<str>,
        /// The new value, as the person typed it.
        written: Arc<str>,
        /// How long to keep it.
        keep: Keep,
    },
    /// The keeper answered the change that was asked for.
    Answered {
        /// Which change it answers, by the number the change was asked
        /// under.
        ask: u64,
        /// What the keeper said, or that it said nothing.
        outcome: Outcome,
    },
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Ask the keeper for its list.
    Read,
    /// Ask the keeper to change a setting, as the person.
    Change {
        /// The number this change is asked under. Its answer comes back
        /// with it, so an answer is never taken for another change's.
        ask: u64,
        /// The setting's key in parts.
        path: Arc<[String]>,
        /// Its new value.
        value: Value,
        /// How long to keep it.
        keep: Keep,
    },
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
    asked: Option<Asked>,
    /// How many changes the keeper was asked for. The last one's number
    /// is the one an answer has to carry.
    asks: u64,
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
        // The answer to a change that was waiting went to the incarnation
        // that asked, which is gone.
        self.asked = published.asked.clone().map(|asked| Asked {
            standing: match asked.standing {
                Standing::Asking => Standing::Unknown,
                other => other,
            },
            ..asked
        });
        self
    }

    /// Takes in what the keeper said or the person asked for.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Wanted { key, written, keep } => self.wanted(key, &written, keep),
            Event::Answered { ask, outcome } => {
                // An answer nobody waits for is not about what is shown.
                let awaited = ask == self.asks;
                if let Some(asked) = self
                    .asked
                    .as_mut()
                    .filter(|asked| awaited && asked.standing == Standing::Asking)
                {
                    asked.standing = match outcome {
                        Outcome::Changed { note } => Standing::Made { note },
                        Outcome::Refused(why) => Standing::Refused(why),
                        Outcome::Held => Standing::Refused(Arc::from(NEEDS_A_WORD)),
                        Outcome::Other => Standing::Refused(Arc::from(NOT_UNDERSTOOD)),
                        Outcome::Unanswered => Standing::Unknown,
                    };
                }
                Vec::new()
            }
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

    /// The person asked for `key` to be `written`.
    ///
    /// What can be told here without the keeper is told here: that the
    /// setting is not one the page can change, that what was typed is not
    /// a number or is outside the range the engine lists for it, that
    /// there is no file to save to. Everything else is the keeper's to
    /// judge.
    fn wanted(&mut self, key: Arc<str>, written: &str, keep: Keep) -> Vec<Effect> {
        // One at a time, so the line under the setting is about one
        // change.
        if self
            .asked
            .as_ref()
            .is_some_and(|asked| asked.standing == Standing::Asking)
        {
            return Vec::new();
        }
        let judged = self.judge(&key, written, keep);
        let (standing, effects) = match judged {
            Ok((path, value)) => {
                self.asks += 1;
                let change = Effect::Change {
                    ask: self.asks,
                    path,
                    value,
                    keep,
                };
                (Standing::Asking, vec![change])
            }
            Err(why) => (Standing::Refused(Arc::from(why)), Vec::new()),
        };
        self.asked = Some(Asked {
            key,
            keep,
            standing,
        });
        effects
    }

    fn judge(
        &self,
        key: &str,
        written: &str,
        keep: Keep,
    ) -> Result<(Arc<[String]>, Value), String> {
        let entry = self
            .entries
            .iter()
            .find(|entry| &*entry.key == key)
            .ok_or("The engine does not list this setting any more.")?;
        if keep == Keep::Saved && self.saves_to.is_none() {
            return Err("There is no file of the app's own to save to.".to_owned());
        }
        match &entry.takes {
            Takes::Other => Err("This setting is not changed here.".to_owned()),
            Takes::Number { least, most } => {
                let number = Finite::written(written).ok_or_else(|| {
                    format!(
                        "\"{}\" is not a number. It takes one from {least} to {most}.",
                        written.trim()
                    )
                })?;
                if number.within(*least, *most) {
                    Ok((Arc::clone(&entry.path), Value::Number(number)))
                } else {
                    Err(format!(
                        "{number} is outside what it takes: a number from {least} to {most}."
                    ))
                }
            }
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
            asked: self.asked.clone(),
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

    /// A list with one temperature the page can change, saved to `file`.
    fn with_a_temperature(file: Option<&str>) -> SettingsState {
        let number = |written| Finite::written(written).expect("a number");
        let mut state = SettingsState::default();
        state.apply(Event::Listed {
            revision: 0,
            file: file.map(PathBuf::from),
            entries: vec![
                Entry {
                    path: ["providers", "gpt-5.2", "temperature"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    takes: Takes::Number {
                        least: number("0"),
                        most: number("2"),
                    },
                    at_once: true,
                    ..entry("providers.gpt-5.2.temperature", "0.7")
                },
                entry("providers.gpt-5.2.model", "\"gpt-5.2\""),
            ],
        });
        state
    }

    fn wanted(key: &str, written: &str, keep: Keep) -> Event {
        Event::Wanted {
            key: Arc::from(key),
            written: Arc::from(written),
            keep,
        }
    }

    /// The keeper's answer to the change `state` asked for last.
    fn answered(state: &SettingsState, outcome: Outcome) -> Event {
        Event::Answered {
            ask: state.asks,
            outcome,
        }
    }

    fn standing(state: &SettingsState) -> Option<Standing> {
        state.view().asked.map(|asked| asked.standing)
    }

    const WARMTH: &str = "providers.gpt-5.2.temperature";

    #[test]
    fn a_change_the_person_asks_for_goes_to_the_keeper_by_the_keys_own_parts() {
        let mut state = with_a_temperature(None);

        let effects = state.apply(wanted(WARMTH, " 0.2 ", Keep::ThisRun));

        // The provider's name has a dot in it: the parts are the keeper's
        // own, and not read back out of the key as it is shown.
        assert_eq!(
            effects,
            vec![Effect::Change {
                ask: 1,
                path: ["providers", "gpt-5.2", "temperature"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                value: Value::Number(Finite::written("0.2").expect("a number")),
                keep: Keep::ThisRun,
            }]
        );
        assert_eq!(standing(&state), Some(Standing::Asking));
        // Nothing in the list is changed by asking.
        assert_eq!(
            state.view().entries[0].value.as_deref(),
            Some("0.7"),
            "the keeper says what a setting holds"
        );
    }

    #[test]
    fn the_keepers_answer_is_shown_under_the_setting() {
        let mut state = with_a_temperature(None);
        state.apply(wanted(WARMTH, "0.2", Keep::ThisRun));

        assert!(
            state
                .apply(answered(&state, Outcome::Changed { note: None }))
                .is_empty()
        );
        assert_eq!(standing(&state), Some(Standing::Made { note: None }));

        state.apply(wanted(WARMTH, "0.3", Keep::ThisRun));
        state.apply(answered(&state, Outcome::Refused(Arc::from("Not now."))));
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from("Not now.")))
        );
    }

    #[test]
    fn a_change_the_keeper_holds_for_a_word_reads_as_not_made() {
        let mut state = with_a_temperature(None);
        state.apply(wanted(WARMTH, "0.2", Keep::ThisRun));

        state.apply(answered(&state, Outcome::Held));

        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from(NEEDS_A_WORD)))
        );
        assert!(NEEDS_A_WORD.starts_with("Nothing was changed."));
    }

    #[test]
    fn what_is_not_a_number_or_out_of_range_never_reaches_the_keeper() {
        let mut state = with_a_temperature(None);

        for (written, says) in [
            (
                "warm",
                "\"warm\" is not a number. It takes one from 0 to 2.",
            ),
            ("", "\"\" is not a number. It takes one from 0 to 2."),
            ("5", "5 is outside what it takes: a number from 0 to 2."),
            (
                "-0.1",
                "-0.1 is outside what it takes: a number from 0 to 2.",
            ),
        ] {
            assert!(
                state
                    .apply(wanted(WARMTH, written, Keep::ThisRun))
                    .is_empty(),
                "{written}"
            );
            assert_eq!(standing(&state), Some(Standing::Refused(Arc::from(says))));
        }
        // The ends of the range are in it.
        for written in ["0", "2"] {
            assert_eq!(
                state.apply(wanted(WARMTH, written, Keep::ThisRun)).len(),
                1,
                "{written}"
            );
            state.apply(answered(&state, Outcome::Changed { note: None }));
        }
    }

    #[test]
    fn a_setting_the_page_has_no_control_for_is_not_changed() {
        let mut state = with_a_temperature(None);

        assert!(
            state
                .apply(wanted("providers.gpt-5.2.model", "0.2", Keep::ThisRun))
                .is_empty()
        );
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from(
                "This setting is not changed here."
            )))
        );
        assert!(
            state
                .apply(wanted("cli.approval", "\"auto\"", Keep::ThisRun))
                .is_empty()
        );
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from(
                "The engine does not list this setting any more."
            )))
        );
    }

    #[test]
    fn a_change_is_saved_only_where_the_keeper_has_a_file_to_write() {
        let mut none = with_a_temperature(None);
        assert!(none.apply(wanted(WARMTH, "0.2", Keep::Saved)).is_empty());
        assert_eq!(
            standing(&none),
            Some(Standing::Refused(Arc::from(
                "There is no file of the app's own to save to."
            )))
        );

        let mut own = with_a_temperature(Some("/home/dana/own.toml"));
        let effects = own.apply(wanted(WARMTH, "0.2", Keep::Saved));
        assert!(
            matches!(
                effects.as_slice(),
                [Effect::Change {
                    keep: Keep::Saved,
                    ..
                }]
            ),
            "{effects:?}"
        );
    }

    #[test]
    fn one_change_is_asked_at_a_time_and_a_stray_answer_changes_nothing() {
        let mut state = with_a_temperature(None);

        // An answer nobody waits for.
        state.apply(answered(&state, Outcome::Changed { note: None }));
        assert_eq!(standing(&state), None);

        assert_eq!(state.apply(wanted(WARMTH, "0.2", Keep::ThisRun)).len(), 1);
        // A second is not sent while the first waits.
        assert!(state.apply(wanted(WARMTH, "0.9", Keep::ThisRun)).is_empty());
        assert_eq!(standing(&state), Some(Standing::Asking));
        state.apply(answered(&state, Outcome::Changed { note: None }));
        // A second answer is not about what is shown.
        state.apply(answered(&state, Outcome::Refused(Arc::from("Late."))));
        assert_eq!(standing(&state), Some(Standing::Made { note: None }));
    }

    #[test]
    fn a_change_the_keeper_never_answers_stops_waiting_and_says_so() {
        let mut state = with_a_temperature(None);
        state.apply(wanted(WARMTH, "0.2", Keep::ThisRun));

        state.apply(answered(&state, Outcome::Unanswered));

        // Not "refused": the keeper may have made it all the same.
        assert_eq!(standing(&state), Some(Standing::Unknown));
        assert!(NOT_KNOWN.contains("not known"));
        assert!(NOT_KNOWN.contains("Look at the value above"));

        // The page takes another change, under a number of its own.
        let again = state.apply(wanted(WARMTH, "0.3", Keep::ThisRun));
        assert!(
            matches!(again.as_slice(), [Effect::Change { ask: 2, .. }]),
            "{again:?}"
        );
        // An answer to the first, late, is not taken for the second's.
        state.apply(Event::Answered {
            ask: 1,
            outcome: Outcome::Changed { note: None },
        });
        assert_eq!(standing(&state), Some(Standing::Asking));
        state.apply(answered(&state, Outcome::Refused(Arc::from("Not now."))));
        assert_eq!(
            standing(&state),
            Some(Standing::Refused(Arc::from("Not now.")))
        );
    }

    #[test]
    fn an_actor_that_starts_again_does_not_go_on_waiting_for_an_answer() {
        let mut first = with_a_temperature(None);
        first.apply(wanted(WARMTH, "0.2", Keep::ThisRun));

        // The answer goes to the incarnation that asked.
        let second = SettingsState::default().after(&first.view());
        assert_eq!(standing(&second), Some(Standing::Unknown));

        // What was already said about a change is kept as it was.
        first.apply(answered(&first, Outcome::Changed { note: None }));
        let third = SettingsState::default().after(&first.view());
        assert_eq!(standing(&third), Some(Standing::Made { note: None }));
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
