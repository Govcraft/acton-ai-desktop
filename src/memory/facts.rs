//! The facts of a chat's project as a person goes through them, and what
//! they do to them. This decides and starts nothing itself: it says what
//! is to be done.

use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::memory::facts::search_facts;
use acton_ai::memory::{Fact, FactAction, FactError, FactEvent};
use acton_ai::types::MemoryId;

/// What a person can do to the facts. A fact is named by its ID and by the
/// revision they were looking at, so that a fact another chat has changed
/// meanwhile is not written over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Save a new one.
    Add {
        /// What it says.
        content: String,
        /// What it is filed under. The engine tidies these.
        tags: Vec<String>,
    },
    /// Have one say something else, or file it under something else.
    Correct {
        /// The fact.
        fact: MemoryId,
        /// The revision they saw.
        revision: u32,
        /// What it is to say.
        content: String,
        /// What it is to be filed under. None at all takes its tags away.
        tags: Vec<String>,
    },
    /// Remove one.
    Forget {
        /// The fact.
        fact: MemoryId,
        /// The revision they saw.
        revision: u32,
        /// Whether what it said goes from its history too.
        erase: bool,
    },
    /// Have what a fact that is gone once said erased from its history.
    Erase {
        /// The fact.
        fact: MemoryId,
    },
}

/// What came of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The fact is saved.
    Saved {
        /// The fact.
        fact: Fact,
        /// Whether a key or token was taken out of what the person typed.
        lost_a_secret: bool,
    },
    /// It was there already, word for word.
    AlreadySaved {
        /// The fact.
        fact: Fact,
        /// Whether a key or token was taken out of what the person typed.
        lost_a_secret: bool,
    },
    /// The fact is as the person wants it now.
    Corrected {
        /// The fact.
        fact: Fact,
        /// Whether a key or token was taken out of what the person typed.
        lost_a_secret: bool,
    },
    /// The fact is gone.
    Forgotten {
        /// The fact.
        fact: MemoryId,
        /// What became of its history.
        history: History,
    },
    /// What a fact that was gone already once said was to be erased.
    Erased(History),
    /// Nothing was done.
    NotDone(Why),
}

/// Why a change was not made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The fact is not there any more.
    Gone,
    /// The fact was changed elsewhere since the person looked at it. This
    /// is what it says now.
    ChangedSince(Box<Fact>),
    /// The project holds as many facts as it may, which is this many.
    Full(usize),
    /// What the engine says about it, such as what a fact may not hold.
    Said(Arc<str>),
    /// No answer came in time, so nobody knows whether it was made.
    Unknown(Arc<str>),
}

impl From<FactError> for Why {
    fn from(error: FactError) -> Self {
        match error {
            FactError::NotFound { .. } => Self::Gone,
            FactError::ChangedSince { now } => Self::ChangedSince(now),
            FactError::LimitReached { limit } => Self::Full(limit),
            FactError::Unanswered { reason } => Self::Unknown(Arc::from(reason)),
            other => Self::Said(Arc::from(other.to_string())),
        }
    }
}

/// What became of the history of a fact that is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum History {
    /// It still has what the fact said.
    Kept,
    /// What the fact said is erased from it.
    Erased,
    /// It is erased, but this many copies of the file could not be
    /// reached. The engine erases it there the next time.
    CopiesLeft(usize),
    /// It could not be erased, for the reason given.
    NotErased(Arc<str>),
}

/// What was ever done to the facts, as far as it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Past {
    /// The first look has not come back.
    Reading,
    /// Every save, correction and forgetting, the oldest first.
    Read(Arc<[FactEvent]>),
    /// Why it could not be read.
    Unread(Arc<str>),
}

/// What came of saving the facts and their history to a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToFile {
    /// It is being written.
    Writing,
    /// It is written.
    Written {
        /// The file.
        file: PathBuf,
        /// How many facts are in it.
        facts: usize,
        /// How many lines of their history are.
        history: usize,
    },
    /// It is not, for the reason given.
    NotWritten(Arc<str>),
}

/// A project that facts are saved for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Elsewhere {
    /// Its folder.
    pub project: Arc<str>,
    /// How many facts it has.
    pub facts: usize,
}

/// What a front end shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactsView {
    /// Whether they are followed. A front end that shows them and reads
    /// that they are not asks for them again.
    pub open: bool,
    /// The facts, in the order they were saved. `None` before the first
    /// look has come back.
    pub facts: Option<Arc<[Fact]>>,
    /// Why they could not be read.
    pub unread: Option<Arc<str>>,
    /// What was done to them. `None` while nobody wants to see it.
    pub past: Option<Past>,
    /// The other projects that have facts, as they were when this one's
    /// were opened.
    pub elsewhere: Arc<[Elsewhere]>,
    /// What came of the latest saving to a file. `None` before the first
    /// one, and once the facts were changed here after it.
    pub to_file: Option<ToFile>,
    /// Whether a change is being made. Another one waits for it.
    pub changing: bool,
    /// What came of the latest change.
    pub outcome: Option<Outcome>,
    /// How many changes have come to an end, for telling one outcome from
    /// the same one again.
    pub settled: u64,
}

/// What happens to the facts.
#[derive(Clone, Debug)]
pub enum Event {
    /// A front end shows them.
    Opened,
    /// It shows them no more.
    Closed,
    /// They were read, or could not be.
    Read(Result<Arc<[Fact]>, Arc<str>>),
    /// The other projects with facts were read.
    ElsewhereRead(Arc<[Elsewhere]>),
    /// A front end shows what was done to the facts, or shows it no more.
    PastWanted(bool),
    /// What was done to them was read, or could not be. The number is the
    /// one of the [`Effect::ReadPast`] that asked for it.
    PastRead(u64, Result<Arc<[FactEvent]>, Arc<str>>),
    /// The person wants something changed.
    Wanted(Change),
    /// A change has come to its end.
    Settled(Outcome),
    /// The person wants the facts and their history in this file.
    FileWanted(PathBuf),
    /// That has come to its end.
    FileSettled(ToFile),
}

/// What is to be done about an event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Read the facts and follow them.
    Follow,
    /// Follow them no more.
    LetGo,
    /// Read what was done to them, and answer with this number.
    ReadPast(u64),
    /// Make this change.
    Make(Change),
    /// Write the facts and their history to this file.
    Write(PathBuf),
}

/// The facts as they are known here.
#[derive(Clone, Debug, Default)]
pub struct FactsState {
    view: FactsView,
    /// How often what was done to the facts was asked for. Only the latest
    /// answer counts: an older one can come in after it.
    looks: u64,
}

impl FactsState {
    /// What a front end shows.
    #[must_use]
    pub fn view(&self) -> FactsView {
        self.view.clone()
    }

    /// Has what was done to the facts read again, if somebody wants to see
    /// it. What is known of it stays until then.
    fn look_back(&mut self) -> Option<Effect> {
        self.view.past.as_ref()?;
        self.looks += 1;
        Some(Effect::ReadPast(self.looks))
    }

    /// Takes in an event and says what is to be done.
    pub fn apply(&mut self, event: Event) -> Option<Effect> {
        let view = &mut self.view;
        match event {
            // Asked for again after they could not be read, too.
            Event::Opened if !view.open || view.unread.is_some() => {
                view.open = true;
                view.unread = None;
                Some(Effect::Follow)
            }
            Event::Closed if view.open => {
                // What is known grows old from here on.
                *view = FactsView {
                    changing: view.changing,
                    settled: view.settled,
                    ..FactsView::default()
                };
                Some(Effect::LetGo)
            }
            Event::Read(_) if !view.open => None,
            Event::Read(Ok(facts)) => {
                view.facts = Some(facts);
                view.unread = None;
                self.look_back()
            }
            Event::Read(Err(why)) => {
                view.unread = Some(why);
                None
            }
            Event::ElsewhereRead(projects) => {
                if view.open {
                    view.elsewhere = projects;
                }
                None
            }
            // Asked for again after it could not be read, too.
            Event::PastWanted(true)
                if view.open && matches!(view.past, None | Some(Past::Unread(_))) =>
            {
                view.past = Some(Past::Reading);
                self.look_back()
            }
            Event::PastWanted(false) => {
                view.past = None;
                None
            }
            Event::PastRead(look, read) => {
                if look == self.looks && view.past.is_some() {
                    view.past = Some(read.map_or_else(Past::Unread, Past::Read));
                }
                None
            }
            Event::Wanted(change) if !view.changing => {
                view.changing = true;
                view.outcome = None;
                // What the file has is about to be out of date.
                view.to_file = view.to_file.take().filter(|it| *it == ToFile::Writing);
                Some(Effect::Make(change))
            }
            Event::Settled(outcome) => {
                view.changing = false;
                view.settled += 1;
                // Shown at once. The look that follows brings the same.
                if let Some(facts) = &view.facts {
                    view.facts = Some(after(facts, &outcome));
                }
                view.outcome = view.open.then_some(outcome);
                self.look_back()
            }
            Event::FileWanted(file) if view.open && view.to_file != Some(ToFile::Writing) => {
                view.to_file = Some(ToFile::Writing);
                Some(Effect::Write(file))
            }
            Event::FileSettled(to_file) => {
                if view.to_file.is_some() {
                    view.to_file = Some(to_file);
                }
                None
            }
            Event::Opened
            | Event::Closed
            | Event::PastWanted(true)
            | Event::Wanted(_)
            | Event::FileWanted(_) => None,
        }
    }
}

/// What stands between two tags on a line.
const BETWEEN_TAGS: [char; 3] = [',', '#', '\n'];

/// The tags in a line that a person typed. What a tag may hold, and how
/// many there may be, is for the engine to say.
#[must_use]
pub fn tags_in(line: &str) -> Vec<String> {
    line.split(BETWEEN_TAGS)
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `tags` as a line that [`tags_in`] reads back.
#[must_use]
pub fn tags_line(tags: &[String]) -> String {
    tags.join(", ")
}

/// The facts that carry every one of `tags`, by the engine's rule, in the
/// order they are in.
#[must_use]
pub fn tagged<'a>(facts: &'a [Fact], tags: &[String]) -> Vec<&'a Fact> {
    let found = search_facts(facts, "", tags, facts.len());
    facts
        .iter()
        .filter(|fact| found.iter().any(|found| found.id == fact.id))
        .collect()
}

/// What was done to `fact`, out of what was done to all of them.
pub fn done_to<'a>(
    events: &'a [FactEvent],
    fact: &'a MemoryId,
) -> impl DoubleEndedIterator<Item = &'a FactEvent> {
    events.iter().filter(move |event| event.fact == *fact)
}

/// Whether `event` is where a person can have what a fact said erased: the
/// fact is gone since then, and its history still has the words.
#[must_use]
pub fn can_be_erased(events: &[FactEvent], event: &FactEvent) -> bool {
    event.action == FactAction::Forgotten
        && event.content.is_some()
        && done_to(events, &event.fact)
            .next_back()
            .is_some_and(|last| last.id == event.id)
}

/// `facts` as they are after `outcome`.
fn after(facts: &Arc<[Fact]>, outcome: &Outcome) -> Arc<[Fact]> {
    match outcome {
        Outcome::Saved { fact: new, .. } => facts
            .iter()
            .filter(|fact| fact.id != new.id)
            .chain([new])
            .cloned()
            .collect(),
        Outcome::Corrected { fact: new, .. } => with(facts, new),
        // What is there now is what the person is to see beside the words
        // they typed.
        Outcome::NotDone(Why::ChangedSince(now)) => with(facts, now),
        Outcome::Forgotten { fact: gone, .. } => facts
            .iter()
            .filter(|fact| &fact.id != gone)
            .cloned()
            .collect(),
        Outcome::AlreadySaved { .. } | Outcome::Erased(_) | Outcome::NotDone(_) => {
            Arc::clone(facts)
        }
    }
}

/// `facts` with `new` in the place of the fact it was.
fn with(facts: &[Fact], new: &Fact) -> Arc<[Fact]> {
    facts
        .iter()
        .map(|fact| if fact.id == new.id { new } else { fact })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fact(content: &str, revision: u32) -> Fact {
        serde_json::from_value(json!({
            "id": MemoryId::new(),
            "project": "/work",
            "content": content,
            "source": { "origin": "person" },
            "created_at": "2026-01-01T00:00:00Z",
            "revision": revision,
        }))
        .expect("it is a fact")
    }

    fn saved(fact: Fact) -> Outcome {
        Outcome::Saved {
            fact,
            lost_a_secret: false,
        }
    }

    fn says(state: &FactsState) -> Vec<String> {
        state
            .view()
            .facts
            .iter()
            .flat_map(|facts| facts.iter())
            .map(|fact| fact.content.clone())
            .collect()
    }

    fn open_with(facts: &[Fact]) -> FactsState {
        let mut state = FactsState::default();
        assert_eq!(state.apply(Event::Opened), Some(Effect::Follow));
        assert_eq!(state.apply(Event::Read(Ok(Arc::from(facts)))), None);
        state
    }

    fn add(content: &str) -> Change {
        Change::Add {
            content: content.to_owned(),
            tags: Vec::new(),
        }
    }

    fn filed(content: &str, tags: &[&str]) -> Fact {
        let mut fact = fact(content, 1);
        fact.tags = tags.iter().map(|&tag| tag.to_owned()).collect();
        fact
    }

    #[test]
    fn the_facts_go_to_one_file_at_a_time() {
        let mut state = open_with(&[fact("One.", 1)]);
        let [first, second] = ["first.json", "second.json"].map(PathBuf::from);
        let wanted = |file: &PathBuf| Event::FileWanted(file.clone());

        let effect = state.apply(wanted(&first));
        assert_eq!(effect, Some(Effect::Write(first.clone())));
        assert_eq!(state.apply(wanted(&second)), None);

        let written = ToFile::Written {
            file: first,
            facts: 1,
            history: 1,
        };
        assert_eq!(state.apply(Event::FileSettled(written.clone())), None);
        assert_eq!(state.view().to_file, Some(written));

        // A change here makes the file one of before.
        state.apply(Event::Wanted(add("Two.")));
        assert_eq!(state.view().to_file, None);
        let effect = state.apply(wanted(&second));
        assert_eq!(effect, Some(Effect::Write(second)));
    }

    #[test]
    fn nobody_is_told_of_a_file_they_asked_for_before_they_left() {
        let mut state = open_with(&[]);
        state.apply(Event::FileWanted(PathBuf::from("facts.json")));
        state.apply(Event::Closed);
        state.apply(Event::Opened);

        state.apply(Event::FileSettled(ToFile::NotWritten(Arc::from("no"))));

        assert_eq!(state.view().to_file, None);
    }

    #[test]
    fn a_line_of_tags_is_read_as_people_write_them() {
        for line in [
            "build, code style",
            "build,code style,",
            " #build #code style ",
            "#build, #code style",
        ] {
            assert_eq!(tags_in(line), ["build", "code style"], "{line}");
        }
        for nothing in ["", "  ", ",", "# ,"] {
            assert_eq!(tags_in(nothing), Vec::<String>::new(), "{nothing:?}");
        }
        let tags = filed("Tabs.", &["build", "code-style"]).tags;
        assert_eq!(tags_in(&tags_line(&tags)), tags);
    }

    #[test]
    fn only_the_facts_with_every_tag_are_found_and_they_stay_in_order() {
        let facts = [
            filed("One.", &["build"]),
            filed("Two.", &["build", "style"]),
            filed("Three.", &[]),
            filed("Four.", &["build", "style"]),
        ];
        let found = |tags: &[&str]| -> Vec<String> {
            let tags: Vec<String> = tags.iter().map(|&tag| tag.to_owned()).collect();
            tagged(&facts, &tags)
                .into_iter()
                .map(|fact| fact.content.clone())
                .collect()
        };
        assert_eq!(found(&["style"]), ["Two.", "Four."]);
        assert_eq!(found(&["style", "build"]), ["Two.", "Four."]);
        assert_eq!(found(&["build"]), ["One.", "Two.", "Four."]);
        assert_eq!(found(&["buil"]), Vec::<String>::new());
        assert_eq!(found(&[]).len(), 4);
    }

    #[test]
    fn they_are_followed_only_while_they_are_shown() {
        let mut state = open_with(&[fact("Tabs.", 1)]);
        assert_eq!(state.apply(Event::Opened), None);

        assert_eq!(state.apply(Event::Closed), Some(Effect::LetGo));
        assert_eq!(state.view(), FactsView::default());
        // A look that was under way is too late.
        state.apply(Event::Read(Ok(Arc::from([fact("Tabs.", 1)]))));
        assert_eq!(state.view().facts, None);
        assert_eq!(state.apply(Event::Closed), None);
    }

    #[test]
    fn a_look_that_failed_says_why_and_can_be_asked_for_again() {
        let mut state = FactsState::default();
        state.apply(Event::Opened);
        state.apply(Event::Read(Err(Arc::from("the file is busy"))));
        assert_eq!(state.view().unread.as_deref(), Some("the file is busy"));

        assert_eq!(state.apply(Event::Opened), Some(Effect::Follow));
        assert_eq!(state.view().unread, None);
    }

    fn event(fact: &MemoryId, action: &str, content: Option<&str>) -> FactEvent {
        serde_json::from_value(json!({
            "id": acton_ai::types::MemoryChangeId::new(),
            "fact": fact,
            "project": "/work",
            "action": action,
            "content": content,
            "by": "person",
            "revision": 1,
            "at": "2026-01-01T00:00:00Z",
        }))
        .expect("it is a line of history")
    }

    #[test]
    fn the_history_is_read_only_while_it_is_wanted_and_again_after_a_change() {
        let past: Arc<[FactEvent]> = Arc::from([event(&MemoryId::new(), "saved", Some("Tabs."))]);
        let mut state = FactsState::default();
        // Nobody shows the facts yet.
        assert_eq!(state.apply(Event::PastWanted(true)), None);

        state.apply(Event::Opened);
        assert_eq!(
            state.apply(Event::PastWanted(true)),
            Some(Effect::ReadPast(1))
        );
        assert_eq!(state.view().past, Some(Past::Reading));
        assert_eq!(state.apply(Event::PastWanted(true)), None);

        // Something changes before the first answer, which is then too old.
        let facts = Event::Read(Ok(Arc::from([])));
        assert_eq!(state.apply(facts), Some(Effect::ReadPast(2)));
        state.apply(Event::PastRead(1, Ok(Arc::from([]))));
        assert_eq!(state.view().past, Some(Past::Reading));
        state.apply(Event::PastRead(2, Ok(Arc::clone(&past))));
        assert_eq!(state.view().past, Some(Past::Read(Arc::clone(&past))));

        // What is known stays while it is read again.
        let settled = Event::Settled(saved(fact("Spaces.", 1)));
        assert_eq!(state.apply(settled), Some(Effect::ReadPast(3)));
        assert_eq!(state.view().past, Some(Past::Read(past)));

        assert_eq!(state.apply(Event::PastWanted(false)), None);
        state.apply(Event::PastRead(3, Ok(Arc::from([]))));
        assert_eq!(state.view().past, None);
        assert_eq!(state.apply(Event::Read(Ok(Arc::from([])))), None);
    }

    #[test]
    fn a_history_that_could_not_be_read_can_be_asked_for_again() {
        let mut state = open_with(&[]);
        state.apply(Event::PastWanted(true));
        state.apply(Event::PastRead(1, Err(Arc::from("the file is busy"))));
        assert_eq!(
            state.view().past,
            Some(Past::Unread(Arc::from("the file is busy")))
        );
        assert_eq!(
            state.apply(Event::PastWanted(true)),
            Some(Effect::ReadPast(2))
        );
        assert_eq!(state.view().past, Some(Past::Reading));

        state.apply(Event::Closed);
        assert_eq!(state.view().past, None);
    }

    #[test]
    fn only_the_words_of_a_fact_that_is_gone_can_be_erased() {
        let (gone, kept, erased) = (MemoryId::new(), MemoryId::new(), MemoryId::new());
        let events = [
            event(&gone, "saved", Some("Tabs.")),
            event(&kept, "saved", Some("Spaces.")),
            event(&erased, "forgotten", None),
            event(&gone, "forgotten", Some("Tabs.")),
            event(&erased, "erased", None),
        ];
        let can: Vec<bool> = events
            .iter()
            .map(|event| can_be_erased(&events, event))
            .collect();
        assert_eq!(can, [false, false, false, true, false]);
        assert_eq!(done_to(&events, &gone).count(), 2);
    }

    #[test]
    fn one_change_is_made_at_a_time() {
        let mut state = open_with(&[]);
        assert_eq!(
            state.apply(Event::Wanted(add("Tabs."))),
            Some(Effect::Make(add("Tabs.")))
        );
        assert_eq!(state.apply(Event::Wanted(add("Spaces."))), None);

        state.apply(Event::Settled(saved(fact("Tabs.", 1))));
        assert!(!state.view().changing);
        assert_eq!(says(&state), ["Tabs."]);
        assert!(state.apply(Event::Wanted(add("Spaces."))).is_some());
    }

    #[test]
    fn a_change_shows_before_the_next_look() {
        let (tabs, spaces) = (fact("Tabs.", 1), fact("Spaces.", 1));
        let mut state = open_with(&[tabs.clone(), spaces.clone()]);

        let mut wide = tabs;
        wide.content = "Wide tabs.".to_owned();
        state.apply(Event::Settled(Outcome::Corrected {
            fact: wide.clone(),
            lost_a_secret: false,
        }));
        assert_eq!(says(&state), ["Wide tabs.", "Spaces."]);

        state.apply(Event::Settled(Outcome::Forgotten {
            fact: spaces.id,
            history: History::Kept,
        }));
        assert_eq!(says(&state), ["Wide tabs."]);

        // The look may have brought the new fact first.
        state.apply(Event::Settled(saved(wide)));
        assert_eq!(says(&state), ["Wide tabs."]);
    }

    #[test]
    fn a_refusal_changes_nothing_and_is_told_apart_from_the_same_one_again() {
        let mut state = open_with(&[fact("Tabs.", 1)]);
        let refused = Outcome::NotDone(Why::Said(Arc::from("a fact needs some text")));

        state.apply(Event::Wanted(add(" ")));
        state.apply(Event::Settled(refused.clone()));
        let first = state.view();
        state.apply(Event::Wanted(add(" ")));
        assert_eq!(state.view().outcome, None);
        state.apply(Event::Settled(refused.clone()));

        assert_eq!(says(&state), ["Tabs."]);
        assert_eq!(state.view().outcome, Some(refused));
        assert_ne!(state.view().settled, first.settled);
    }

    #[test]
    fn a_fact_that_was_changed_elsewhere_shows_as_it_is_now() {
        let tabs = fact("Tabs.", 1);
        let mut state = open_with(std::slice::from_ref(&tabs));
        let mut now = tabs;
        now.content = "Spaces.".to_owned();
        now.revision = 2;

        let error = FactError::ChangedSince {
            now: Box::new(now.clone()),
        };
        state.apply(Event::Settled(Outcome::NotDone(Why::from(error))));

        assert_eq!(says(&state), ["Spaces."]);
        assert_eq!(state.view().facts.map(|facts| facts[0].revision), Some(2));
    }

    #[test]
    fn a_change_goes_on_when_the_page_is_closed() {
        let mut state = open_with(&[]);
        state.apply(Event::Wanted(add("Tabs.")));
        state.apply(Event::Closed);
        state.apply(Event::Opened);
        assert_eq!(state.apply(Event::Wanted(add("Tabs."))), None);

        state.apply(Event::Settled(saved(fact("Tabs.", 1))));
        // Not read yet, so there is no list to add it to.
        assert_eq!(state.view().facts, None);
        assert!(!state.view().changing);
    }
}
