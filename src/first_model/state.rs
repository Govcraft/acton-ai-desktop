//! Choosing a first model, as a pure state machine.
//!
//! It holds what this machine was found to have, what a server of the
//! person's own said, and how far the writing of the setup file is. It
//! waits for nothing: what has to be done is handed back as an [`Effect`],
//! and what comes of it arrives as another [`Event`].

use std::path::PathBuf;
use std::sync::Arc;

use acton_ai::first_model::{
    AddressProblem, CreateError, Machine, Provider, Server, ServerAddress, ServerAnswer, Starter,
};

/// What a server of the person's own was asked, and what it said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Asked {
    /// None was asked.
    #[default]
    Nothing,
    /// What was typed is not an address that can be asked.
    Refused(AddressProblem),
    /// It is being asked for its models.
    Asking(Server),
    /// It answered, or did not.
    Answered {
        /// The server.
        server: Server,
        /// What it said.
        answer: ServerAnswer,
    },
}

/// How far the setup file is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Writing {
    /// Nothing was chosen yet.
    #[default]
    NotYet,
    /// The file is being written for this model.
    Underway {
        /// The model.
        model: String,
    },
    /// It was not written, and why. Another choice can be made.
    Failed(CreateError),
    /// It is there, and an engine can be started from it.
    Done,
}

impl Writing {
    /// Whether a model can be chosen now.
    #[must_use]
    pub const fn takes_a_choice(&self) -> bool {
        matches!(self, Self::NotYet | Self::Failed(_))
    }
}

/// What a front end shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    /// What this machine has. `None` until it was looked at.
    pub machine: Option<Machine>,
    /// Whether it is being looked at now.
    pub looking: bool,
    /// What a server of the person's own was asked.
    pub server: Asked,
    /// How far the setup file is.
    pub writing: Writing,
    /// Why nothing can be chosen here at all, when that is so.
    pub unavailable: Option<Arc<str>>,
}

/// Something that happened.
#[derive(Clone, Debug)]
pub enum Event {
    /// The person opened this, or wants the machine looked at again.
    Look,
    /// What the machine has.
    Found(Machine),
    /// The person named a server that speaks OpenAI's API.
    Ask(String),
    /// What a server said about its models.
    Listed {
        /// The server that was asked.
        server: Server,
        /// What it said.
        answer: ServerAnswer,
    },
    /// The person chose a model.
    Use {
        /// Who serves it.
        provider: Provider,
        /// Its name.
        model: String,
    },
    /// Whether the file was written.
    Created(Result<(), CreateError>),
}

/// Something to be done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Look at this machine.
    Look,
    /// Ask a server for its models.
    List(Server),
    /// Write the setup file.
    Create {
        /// The app's own file.
        file: PathBuf,
        /// What it says.
        starter: Starter,
    },
}

/// Choosing a first model, from the first look to the written file.
#[derive(Clone, Debug, Default)]
pub struct State {
    file: PathBuf,
    view: View,
}

impl State {
    /// The start of it: the choice is written to `file`.
    #[must_use]
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            view: View::default(),
        }
    }

    /// What a front end shows now.
    #[must_use]
    pub const fn view(&self) -> &View {
        &self.view
    }

    /// Takes in what happened and says what is to be done about it.
    pub fn on(&mut self, event: Event) -> Option<Effect> {
        match event {
            Event::Look => {
                let first = !std::mem::replace(&mut self.view.looking, true);
                first.then_some(Effect::Look)
            }
            Event::Found(machine) => {
                self.view.looking = false;
                self.view.machine = Some(machine);
                None
            }
            Event::Ask(typed) => match ServerAddress::parse(&typed) {
                Ok(address) => {
                    let server = Server::OpenaiCompatible(address);
                    self.view.server = Asked::Asking(server.clone());
                    Some(Effect::List(server))
                }
                Err(problem) => {
                    self.view.server = Asked::Refused(problem);
                    None
                }
            },
            Event::Listed { server, answer } => {
                // Another server may have been named since.
                if matches!(&self.view.server, Asked::Asking(asked) if *asked == server) {
                    self.view.server = Asked::Answered { server, answer };
                }
                None
            }
            Event::Use { provider, model } => self.choose(provider, &model),
            Event::Created(result) => {
                self.view.writing = match result {
                    Ok(()) => Writing::Done,
                    Err(why) => Writing::Failed(why),
                };
                None
            }
        }
    }

    /// One file is written for one choice. A provider whose key this app
    /// does not have is not taken: the setup could not answer.
    fn choose(&mut self, provider: Provider, model: &str) -> Option<Effect> {
        let has_key = self
            .view
            .machine
            .as_ref()
            .map_or(provider.key_variable().is_none(), |machine| {
                machine.has_key(&provider)
            });
        if !self.view.writing.takes_a_choice() || !has_key {
            return None;
        }
        let starter = Starter::new(provider, model)?;
        self.view.writing = Writing::Underway {
            model: starter.model().to_owned(),
        };
        Some(Effect::Create {
            file: self.file.clone(),
            starter,
        })
    }
}

#[cfg(test)]
mod tests {
    use acton_ai::first_model::ListedModel;

    use super::*;

    const FILE: &str = "/home/dana/.config/acton-ai-desktop/config.toml";

    fn state() -> State {
        State::new(PathBuf::from(FILE))
    }

    fn server(address: &str) -> Server {
        Server::OpenaiCompatible(ServerAddress::parse(address).expect("an address"))
    }

    fn local() -> Provider {
        Provider::Server(Server::Ollama(ServerAddress::usual_ollama()))
    }

    fn choice(provider: Provider, model: &str) -> Event {
        Event::Use {
            provider,
            model: model.to_owned(),
        }
    }

    #[test]
    fn a_machine_is_looked_at_once_at_a_time() {
        let mut state = state();
        assert_eq!(state.on(Event::Look), Some(Effect::Look));
        assert!(state.view().looking);
        assert_eq!(state.on(Event::Look), None);

        assert_eq!(state.on(Event::Found(Machine::default())), None);
        assert!(!state.view().looking);
        assert_eq!(state.view().machine, Some(Machine::default()));

        // Looking again keeps what is shown until the answer is there.
        assert_eq!(state.on(Event::Look), Some(Effect::Look));
        assert_eq!(state.view().machine, Some(Machine::default()));
    }

    #[test]
    fn only_the_server_that_was_named_last_is_listened_to() {
        let mut state = state();
        let first = server("http://localhost:8080/v1");
        let second = server("http://localhost:9090/v1");
        assert_eq!(
            state.on(Event::Ask("http://localhost:8080/v1/".to_owned())),
            Some(Effect::List(first.clone()))
        );
        assert_eq!(
            state.on(Event::Ask(" http://localhost:9090/v1 ".to_owned())),
            Some(Effect::List(second.clone()))
        );

        let answer = ServerAnswer::Models(vec![ListedModel::named("gemma")]);
        state.on(Event::Listed {
            server: first,
            answer: answer.clone(),
        });
        assert_eq!(state.view().server, Asked::Asking(second.clone()));

        state.on(Event::Listed {
            server: second.clone(),
            answer: answer.clone(),
        });
        assert_eq!(
            state.view().server,
            Asked::Answered {
                server: second,
                answer
            }
        );
    }

    #[test]
    fn an_address_with_a_password_in_it_is_asked_nothing() {
        let mut state = state();

        let typed = "http://dana:secret@box.example/v1".to_owned();
        assert_eq!(state.on(Event::Ask(typed)), None);

        assert_eq!(
            state.view().server,
            Asked::Refused(AddressProblem::HoldsSignIn)
        );
        assert!(!format!("{:?}", state.view()).contains("secret"));
    }

    #[test]
    fn a_choice_is_written_once() {
        let mut state = state();
        let Some(Effect::Create { file, starter }) = state.on(choice(local(), " qwen3:8b ")) else {
            panic!("a local model needs no key, so it is taken before the first look too");
        };
        assert_eq!(file, PathBuf::from(FILE));
        assert_eq!(starter.model(), "qwen3:8b");
        assert_eq!(
            state.view().writing,
            Writing::Underway {
                model: "qwen3:8b".to_owned()
            }
        );

        assert_eq!(state.on(choice(local(), "another")), None);
        state.on(Event::Created(Ok(())));
        assert_eq!(state.view().writing, Writing::Done);
        assert_eq!(state.on(choice(local(), "another")), None);
    }

    #[test]
    fn a_file_that_was_not_written_leaves_the_choice_open() {
        let mut state = state();
        state.on(choice(local(), "qwen3:8b"));
        let why = CreateError::AlreadyThere(PathBuf::from(FILE));
        state.on(Event::Created(Err(why.clone())));

        assert_eq!(state.view().writing, Writing::Failed(why));
        assert!(state.on(choice(local(), "qwen3:8b")).is_some());
    }

    #[test]
    fn a_provider_without_its_key_and_a_model_without_a_name_are_not_taken() {
        let mut state = state();
        assert_eq!(state.on(choice(Provider::Anthropic, "a-model")), None);
        state.on(Event::Found(Machine::default()));
        assert_eq!(state.on(choice(Provider::Openai, "a-model")), None);
        assert_eq!(state.on(choice(local(), "  ")), None);
        assert_eq!(state.view().writing, Writing::NotYet);

        let mut machine = Machine::default();
        machine.openai_key = true;
        state.on(Event::Found(machine));
        assert!(state.on(choice(Provider::Openai, "a-model")).is_some());
    }
}
