//! Which files are in force and which ones the person is asked about, as a
//! pure state machine.
//!
//! A look at the files and an answer that is being kept are both under way
//! somewhere else and come back as events. Each look has a number. One that
//! comes back after a later one says nothing new and is dropped, and a
//! question to the model waits for a look at least as late as itself.

use std::sync::Arc;

use acton_ai::agreements::{AgreementState, Answer, FileShown};
use acton_ai::audit::ContextSource;
use acton_ai::instructions::{
    AgentInstructions, InstructionLayer, InstructionScope, LeftOutInstructions,
};

use super::Off;

/// Where a file stands with the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It is the person's own, so there is nothing to ask.
    Own,
    /// Nothing was ever answered about a file at this path.
    New,
    /// It is not what the person answered about.
    Changed {
        /// What they said then.
        was: Answer,
    },
    /// What they said could not be read.
    Unread,
    /// They left it out and want to look at it again.
    Again,
    /// This is what they said.
    Answered(Answer),
}

impl Standing {
    /// Whether the person is to be asked about the file.
    #[must_use]
    pub const fn asks(self) -> bool {
        match self {
            Self::New | Self::Changed { .. } | Self::Unread | Self::Again => true,
            Self::Own | Self::Answered(_) => false,
        }
    }

    /// Whether the model is given the file.
    #[must_use]
    pub const fn in_force(self) -> bool {
        matches!(self, Self::Own | Self::Answered(Answer::Use))
    }
}

/// A file as the person is shown it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// The file with its text and where it leads, for the answer to it.
    pub shown: FileShown,
    /// What it says: the text that was read, and the text the model gets.
    pub text: Arc<str>,
    /// Where it stands.
    pub standing: Standing,
}

/// What a front end is shown of the files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstructionsView {
    /// Why there are none, for a run that uses none.
    pub off: Option<Off>,
    /// Whether the files were looked at yet.
    pub looked: bool,
    /// The files, from the least to the most weight.
    pub files: Arc<[File]>,
    /// The files that are there and cannot be used.
    pub left_out: Arc<[LeftOutInstructions]>,
    /// What went wrong, in the engine's words.
    pub trouble: Option<Arc<str>>,
    /// Whether an answer is being kept just now.
    pub keeping: bool,
}

impl InstructionsView {
    /// The view of an engine that uses no such file.
    #[must_use]
    pub fn off(why: Off) -> Self {
        Self {
            off: Some(why),
            ..Self::default()
        }
    }

    /// The files the person is asked about.
    pub fn asking(&self) -> impl Iterator<Item = &File> {
        self.files.iter().filter(|file| file.standing.asks())
    }

    /// The file to ask about now: one the person wants to look at again,
    /// since they just said so, and otherwise the first that waits.
    #[must_use]
    pub fn next(&self) -> Option<&File> {
        self.asking()
            .find(|file| file.standing == Standing::Again)
            .or_else(|| self.asking().next())
    }
}

/// What the model is given with a question.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InForce {
    /// The text of the files in force, as the engine writes it for a
    /// prompt. Empty when there is none.
    pub fragment: Arc<str>,
    /// Their names and fingerprints, for the engine's record of the turn.
    pub sources: Vec<ContextSource>,
}

/// What a look at the files found.
#[derive(Clone, Debug, Default)]
pub struct Found {
    /// The files, as the engine read them.
    pub read: Option<AgentInstructions>,
    /// What the person said about each project file that was read.
    pub said: Vec<(FileShown, Result<AgreementState, Arc<str>>)>,
}

impl Found {
    fn layers(&self) -> &[InstructionLayer] {
        self.read.as_ref().map_or(&[], AgentInstructions::layers)
    }

    /// Where `layer` stands. A file nobody asked the answers about counts
    /// as one nobody agreed to.
    fn standing(&self, layer: &InstructionLayer) -> Standing {
        if layer.scope == InstructionScope::User {
            return Standing::Own;
        }
        let shown = FileShown::from(layer);
        let said = self.said.iter().find(|(file, _)| *file == shown);
        match said.map(|(_, said)| said) {
            Some(Ok(AgreementState::Answered(answer))) => Standing::Answered(*answer),
            Some(Ok(AgreementState::ChangedSince { answer, .. })) => {
                Standing::Changed { was: *answer }
            }
            Some(Ok(AgreementState::NeverAsked)) => Standing::New,
            Some(Ok(_) | Err(_)) | None => Standing::Unread,
        }
    }
}

/// Something that happened.
#[derive(Clone, Debug)]
pub enum Event {
    /// Somebody wants the files looked at.
    LookWanted,
    /// A look came back.
    Looked {
        /// Its number.
        look: u64,
        /// What it found, or why it found nothing.
        found: Result<Found, Arc<str>>,
    },
    /// The person answered about a file they were shown.
    Answered {
        /// The file, as they were shown it.
        shown: FileShown,
        /// What they said.
        answer: Answer,
    },
    /// The answer is kept, or why it is not.
    Kept(Result<(), Arc<str>>),
    /// The person wants to be asked again about a file they left out.
    AskAgain(FileShown),
}

/// Something to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Look at the files, under this number.
    Look(u64),
    /// Keep what the person said.
    Keep {
        /// The file, as they were shown it.
        shown: FileShown,
        /// What they said.
        answer: Answer,
    },
}

/// The files and what was said about them.
#[derive(Clone, Debug, Default)]
pub struct InstructionsState {
    found: Found,
    /// The files the person wants to look at again.
    again: Vec<FileShown>,
    /// The number of the latest look that was asked for.
    asked: u64,
    /// The number of the latest look that came back.
    taken: u64,
    /// The file an answer is being kept about.
    keeping: Option<FileShown>,
    /// Why the files could not be looked at.
    unseen: Option<Arc<str>>,
    /// Why the last answer was not kept.
    unkept: Option<Arc<str>>,
}

impl InstructionsState {
    /// Takes in what happened and says what to do about it.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::LookWanted => {
                self.asked += 1;
                // What is being kept has to be in the answers before they
                // are read, so the look waits for it.
                if self.keeping.is_some() {
                    Vec::new()
                } else {
                    vec![Effect::Look(self.asked)]
                }
            }
            Event::Looked { look, found } => {
                if look > self.taken {
                    self.taken = look;
                    self.take(found);
                }
                Vec::new()
            }
            Event::Answered { shown, answer } => {
                let known = self
                    .found
                    .layers()
                    .iter()
                    .filter(|layer| layer.scope == InstructionScope::Project)
                    .any(|layer| FileShown::from(layer) == shown);
                if self.keeping.is_some() || !known {
                    return Vec::new();
                }
                self.keeping = Some(shown.clone());
                self.unkept = None;
                vec![Effect::Keep { shown, answer }]
            }
            Event::Kept(kept) => {
                let about = self.keeping.take();
                match kept {
                    // The look that follows shows the answer that was kept.
                    Ok(()) => self.again.retain(|shown| Some(shown) != about.as_ref()),
                    Err(why) => self.unkept = Some(why),
                }
                self.apply(Event::LookWanted)
            }
            Event::AskAgain(shown) => {
                if !self.again.contains(&shown) {
                    self.again.push(shown);
                }
                Vec::new()
            }
        }
    }

    fn take(&mut self, found: Result<Found, Arc<str>>) {
        match found {
            Ok(found) => {
                self.found = found;
                self.unseen = None;
            }
            // Files that cannot be looked at are not used as they were.
            Err(why) => {
                self.found = Found::default();
                self.unseen = Some(why);
            }
        }
        let layers = self.found.layers();
        self.again
            .retain(|shown| layers.iter().any(|layer| FileShown::from(layer) == *shown));
    }

    /// The number a look has to have for somebody who wants one now.
    #[must_use]
    pub const fn latest_asked(&self) -> u64 {
        self.asked
    }

    /// The number of the latest look that came back.
    #[must_use]
    pub const fn latest_taken(&self) -> u64 {
        self.taken
    }

    /// What the model is given with a question asked now.
    #[must_use]
    pub fn in_force(&self) -> InForce {
        let Some(read) = self.found.read.clone() else {
            return InForce::default();
        };
        let kept = read.keeping(|layer| self.found.standing(layer).in_force());
        InForce {
            fragment: Arc::from(kept.context_fragment()),
            sources: kept.context_sources(),
        }
    }

    /// What a front end is shown.
    #[must_use]
    pub fn view(&self) -> InstructionsView {
        let files = self.found.layers().iter().map(|layer| {
            let shown = FileShown::from(layer);
            let standing = match self.found.standing(layer) {
                Standing::Answered(Answer::LeaveOut) if self.again.contains(&shown) => {
                    Standing::Again
                }
                standing => standing,
            };
            File {
                shown,
                text: Arc::from(layer.content.as_str()),
                standing,
            }
        });
        let unread = self
            .found
            .said
            .iter()
            .find_map(|(_, said)| said.clone().err());
        InstructionsView {
            off: None,
            looked: self.taken > 0,
            files: files.collect(),
            left_out: self
                .found
                .read
                .as_ref()
                .map_or(&[][..], AgentInstructions::left_out)
                .into(),
            trouble: self
                .unkept
                .clone()
                .or_else(|| self.unseen.clone())
                .or(unread),
            keeping: self.keeping.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A project with `text` in its file, as the engine reads it, and the
    /// person's own file.
    fn project(folder: &Path, text: &str) -> Result<AgentInstructions, Box<dyn std::error::Error>> {
        let inside = folder.join("project");
        std::fs::create_dir_all(&inside)?;
        std::fs::write(inside.join("AGENTS.md"), text)?;
        let own = folder.join("own.md");
        std::fs::write(&own, "Mine.")?;
        Ok(AgentInstructions::discover_with_root(
            &inside,
            &inside,
            Some(&own),
        )?)
    }

    fn found(read: AgentInstructions, said: Result<AgreementState, Arc<str>>) -> Found {
        let said = read
            .layers()
            .iter()
            .filter(|layer| layer.scope == InstructionScope::Project)
            .map(|layer| (FileShown::from(layer), said.clone()))
            .collect();
        Found {
            read: Some(read),
            said,
        }
    }

    fn looked(look: u64, found: Found) -> Event {
        Event::Looked {
            look,
            found: Ok(found),
        }
    }

    fn standings(state: &InstructionsState) -> Vec<Standing> {
        state
            .view()
            .files
            .iter()
            .map(|file| file.standing)
            .collect()
    }

    #[test]
    fn a_project_file_is_used_only_once_the_person_said_so() -> Outcome {
        let folder = tempfile::tempdir()?;
        let read = project(folder.path(), "Theirs.")?;
        let changed = |answer| AgreementState::ChangedSince {
            answer,
            at: "2026-01-01T00:00:00Z".to_owned(),
        };
        let cases = [
            (Ok(AgreementState::NeverAsked), Standing::New, false),
            (
                Ok(AgreementState::Answered(Answer::Use)),
                Standing::Answered(Answer::Use),
                true,
            ),
            (
                Ok(AgreementState::Answered(Answer::LeaveOut)),
                Standing::Answered(Answer::LeaveOut),
                false,
            ),
            // A yes to what the file said before is no yes to what it
            // says now.
            (
                Ok(changed(Answer::Use)),
                Standing::Changed { was: Answer::Use },
                false,
            ),
            (Err(Arc::from("out of reach")), Standing::Unread, false),
        ];
        for (said, standing, used) in cases {
            let mut state = InstructionsState::default();
            assert_eq!(state.apply(Event::LookWanted), [Effect::Look(1)]);
            state.apply(looked(1, found(read.clone(), said)));

            assert_eq!(standings(&state), [standing, Standing::Own]);
            let given = state.in_force();
            assert_eq!(given.fragment.contains("Theirs."), used, "{standing:?}");
            assert!(given.fragment.contains("Mine."));
            assert_eq!(given.sources.len(), if used { 2 } else { 1 });
            assert_eq!(state.view().asking().count(), usize::from(standing.asks()));
        }
        Ok(())
    }

    #[test]
    fn a_file_whose_answer_was_not_asked_for_is_not_used() -> Outcome {
        let folder = tempfile::tempdir()?;
        let mut state = InstructionsState::default();
        state.apply(Event::LookWanted);
        state.apply(looked(
            1,
            Found {
                read: Some(project(folder.path(), "Theirs.")?),
                said: Vec::new(),
            },
        ));

        assert_eq!(standings(&state), [Standing::Unread, Standing::Own]);
        assert!(!state.in_force().fragment.contains("Theirs."));
        Ok(())
    }

    #[test]
    fn a_look_that_comes_back_late_changes_nothing() -> Outcome {
        let folder = tempfile::tempdir()?;
        let before = project(folder.path(), "Before.")?;
        let after = project(folder.path(), "After.")?;
        let agreed = || Ok(AgreementState::Answered(Answer::Use));
        let mut state = InstructionsState::default();
        state.apply(Event::LookWanted);
        state.apply(Event::LookWanted);

        state.apply(looked(2, found(after, agreed())));
        state.apply(looked(1, found(before, agreed())));

        assert!(state.in_force().fragment.contains("After."));
        Ok(())
    }

    #[test]
    fn a_look_waits_for_the_answer_that_is_being_kept() -> Outcome {
        let folder = tempfile::tempdir()?;
        let read = project(folder.path(), "Theirs.")?;
        let mut state = InstructionsState::default();
        state.apply(Event::LookWanted);
        state.apply(looked(
            1,
            found(read.clone(), Ok(AgreementState::NeverAsked)),
        ));
        let shown = state.view().files[0].shown.clone();
        let answered = Event::Answered {
            shown: shown.clone(),
            answer: Answer::Use,
        };

        assert_eq!(
            state.apply(answered.clone()),
            [Effect::Keep {
                shown,
                answer: Answer::Use
            }]
        );
        assert!(state.view().keeping);
        // A second click says nothing new.
        assert!(state.apply(answered).is_empty());
        // A question sent right after the click waits for the answer.
        assert!(state.apply(Event::LookWanted).is_empty());
        let waits_for = state.latest_asked();
        let effects = state.apply(Event::Kept(Ok(())));
        assert!(matches!(effects[..], [Effect::Look(look)] if look >= waits_for));
        Ok(())
    }

    #[test]
    fn an_answer_that_was_not_kept_is_said_and_not_used() -> Outcome {
        let folder = tempfile::tempdir()?;
        let read = project(folder.path(), "Theirs.")?;
        let mut state = InstructionsState::default();
        state.apply(Event::LookWanted);
        state.apply(looked(
            1,
            found(read.clone(), Ok(AgreementState::NeverAsked)),
        ));
        let shown = state.view().files[0].shown.clone();
        state.apply(Event::Answered {
            shown,
            answer: Answer::Use,
        });

        state.apply(Event::Kept(Err(Arc::from("the disk is full"))));
        state.apply(looked(2, found(read, Ok(AgreementState::NeverAsked))));

        assert_eq!(state.view().trouble.as_deref(), Some("the disk is full"));
        assert_eq!(state.view().asking().count(), 1);
        assert!(!state.in_force().fragment.contains("Theirs."));
        Ok(())
    }

    #[test]
    fn only_a_file_the_person_was_shown_takes_an_answer() -> Outcome {
        let folder = tempfile::tempdir()?;
        let mut state = InstructionsState::default();
        state.apply(Event::LookWanted);
        state.apply(looked(
            1,
            found(
                project(folder.path(), "Now.")?,
                Ok(AgreementState::NeverAsked),
            ),
        ));
        let path = state.view().files[0].shown.path.clone();

        let effects = state.apply(Event::Answered {
            shown: FileShown::new(path, "Before."),
            answer: Answer::Use,
        });

        assert!(effects.is_empty());
        Ok(())
    }

    #[test]
    fn a_file_that_was_left_out_can_be_looked_at_again() -> Outcome {
        let folder = tempfile::tempdir()?;
        let read = project(folder.path(), "Theirs.")?;
        let left_out = found(read, Ok(AgreementState::Answered(Answer::LeaveOut)));
        let mut state = InstructionsState::default();
        state.apply(Event::LookWanted);
        state.apply(looked(1, left_out.clone()));
        let shown = state.view().files[0].shown.clone();

        state.apply(Event::AskAgain(shown.clone()));

        assert_eq!(standings(&state), [Standing::Again, Standing::Own]);
        // It comes before a file that only happens to wait.
        let mut view = state.view();
        let mut waits = view.files[0].clone();
        waits.standing = Standing::New;
        view.files = std::iter::once(waits)
            .chain(view.files.iter().cloned())
            .collect();
        assert_eq!(view.next().map(|file| file.standing), Some(Standing::Again));
        // Asking is no yes.
        assert!(!state.in_force().fragment.contains("Theirs."));
        // Left out once more, it is no longer asked about.
        state.apply(Event::Answered {
            shown,
            answer: Answer::LeaveOut,
        });
        state.apply(Event::Kept(Ok(())));
        state.apply(looked(2, left_out));
        assert_eq!(state.view().asking().count(), 0);
        Ok(())
    }

    #[test]
    fn an_answer_about_one_file_leaves_the_wish_to_see_another() -> Outcome {
        let folder = tempfile::tempdir()?;
        let inside = folder.path().join("app");
        std::fs::create_dir_all(&inside)?;
        std::fs::write(folder.path().join("AGENTS.md"), "Outer.")?;
        std::fs::write(inside.join("AGENTS.md"), "Inner.")?;
        let read = AgentInstructions::discover_with_root(&inside, folder.path(), None)?;
        let left_out = found(read, Ok(AgreementState::Answered(Answer::LeaveOut)));
        let mut state = InstructionsState::default();
        state.apply(Event::LookWanted);
        state.apply(looked(1, left_out.clone()));
        let files = state.view().files;
        for file in files.iter() {
            state.apply(Event::AskAgain(file.shown.clone()));
        }

        state.apply(Event::Answered {
            shown: files[0].shown.clone(),
            answer: Answer::LeaveOut,
        });
        state.apply(Event::Kept(Ok(())));
        state.apply(looked(2, left_out));

        assert_eq!(
            standings(&state),
            [Standing::Answered(Answer::LeaveOut), Standing::Again]
        );
        Ok(())
    }

    #[test]
    fn files_that_cannot_be_looked_at_are_no_longer_used() -> Outcome {
        let folder = tempfile::tempdir()?;
        let mut state = InstructionsState::default();
        state.apply(Event::LookWanted);
        state.apply(looked(
            1,
            found(
                project(folder.path(), "Theirs.")?,
                Ok(AgreementState::Answered(Answer::Use)),
            ),
        ));

        state.apply(Event::LookWanted);
        state.apply(Event::Looked {
            look: 2,
            found: Err(Arc::from("the folder is gone")),
        });

        assert_eq!(state.in_force(), InForce::default());
        assert_eq!(state.view().trouble.as_deref(), Some("the folder is gone"));
        Ok(())
    }
}
