//! Where the person chooses a first model.
//!
//! The panel draws what the choosing's actor publishes and sends back what
//! the person does. Everything there is to choose from is on it at once:
//! the models on this machine, the providers whose key the app was started
//! with, and a server of the person's own. One press writes the setup and
//! starts the chat.

use std::path::Path;
use std::rc::Rc;

use acton_ai::first_model::{
    AddressProblem, Asked, CreateError, ListedModel, Machine, Provider, Server, ServerAnswer,
    Writing,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, EventEmitter, Hsla, SharedString, Subscription, Task, Window,
    div,
};

use super::account::Picked;
use super::format;
use super::reveal::Reveal;
use crate::account::Choice;
use crate::first_model::{Bridge, Intents, View};
use crate::theme::{self, Palette, Type, Typeset as _, space};

/// How many models of one server are listed before the person asks for the
/// rest, so a long list does not push everything else out of sight.
const LISTED: usize = 6;

/// An address of the usual form, shown where one is typed.
const USUAL_SERVER: &str = "http://localhost:8080/v1";

/// What the panel says about an address that cannot be asked.
pub fn address_problem(problem: AddressProblem) -> &'static str {
    match problem {
        AddressProblem::Spaces => "An address has no spaces in it.",
        AddressProblem::SeveralAddresses => "That reads as more than one address.",
        AddressProblem::Scheme => "Start the address with http:// or https://.",
        AddressProblem::NoHost => "The address names no server.",
        AddressProblem::HoldsSignIn => {
            "The address holds a name or a password. It is written to a file, so leave them out."
        }
        AddressProblem::HoldsQuery => {
            "Leave out the part that starts with ? or #. A key is often there, and the address \
             is written to a file."
        }
        _ => "That is not an address.",
    }
}

/// What the panel says when the setup was not written.
pub fn not_written(why: &CreateError, home: Option<&Path>) -> String {
    match why {
        CreateError::AlreadyThere(file) => format!(
            "{} is there now, so nothing was written over it.",
            format::folder(file, home)
        ),
        CreateError::Io { file, reason } => format!(
            "The app could not write {}: {reason}",
            format::folder(file, home)
        ),
        other => format!("The setup was not written: {other}"),
    }
}

/// What the panel says about the Ollama server of this machine when there
/// is no model of it to list.
pub fn no_local_model(machine: &Machine) -> String {
    match machine.ollama {
        Some(_) => "Ollama is running and has no models yet. Pull one in a terminal, for example \
                    with `ollama pull qwen3`, then look again."
            .to_owned(),
        None => format!(
            "No Ollama server answers at {}. If you have Ollama, start it and look again.",
            machine.ollama_address
        ),
    }
}

/// What the panel says about a server that gave no models to choose from.
/// The second part says whether the name of one can be typed instead.
pub fn no_listed_model(answer: &ServerAnswer) -> (&'static str, bool) {
    match answer {
        ServerAnswer::Unreachable => (
            "No server answers there. Check the address and that the server is running.",
            false,
        ),
        ServerAnswer::WantsKey => (
            "This server answers only to a key, and this page writes no key. Write the setup \
             file yourself, as shown further down: the type is \"openai-compatible\", and \
             api_key_env names the variable that holds your key.",
            false,
        ),
        ServerAnswer::NotAList => (
            "The server answers, but not with a list of its models. Type the name of the one \
             to use.",
            true,
        ),
        ServerAnswer::Models(_) => (
            "The server lists no models. Type the name of the one to use.",
            true,
        ),
    }
}

/// The variables that hold a key the app was not started with, for the
/// providers that need one.
fn missing_keys(machine: &Machine) -> Vec<&'static str> {
    [Provider::Anthropic, Provider::Openai]
        .iter()
        .filter(|provider| !machine.has_key(provider))
        .filter_map(Provider::key_variable)
        .collect()
}

/// What the panel says about keys the app was not started with. `None`
/// when it has them all.
pub fn missing_keys_note(machine: &Machine) -> Option<String> {
    let (names, verb) = match missing_keys(machine).as_slice() {
        [] => return None,
        [one] => ((*one).to_owned(), "is"),
        several => (several.join(" and "), "are"),
    };
    Some(format!(
        "{names} {verb} not set for this app. An app started from a menu often does not get the \
         variables of your terminal. Start the app from a terminal that has the key, or set it \
         for your whole session."
    ))
}

/// The panel.
pub struct FirstModelPanel {
    intents: Intents,
    view: View,
    /// Where the choice is written, as a person writes the path.
    file: SharedString,
    /// Whether every model of this machine is listed.
    all_local: bool,
    /// Whether every model of the person's own server is listed.
    all_served: bool,
    /// Brings what the person's own server answered into view.
    reveal: Rc<Reveal>,
    address: Entity<InputState>,
    openai: Entity<InputState>,
    served: Entity<InputState>,
    _typing: [Subscription; 3],
    _feed: Task<()>,
}

impl EventEmitter<Picked> for FirstModelPanel {}

impl FirstModelPanel {
    /// Builds the panel on a front end's ends of the choosing. The choice
    /// is written to `file`. The panel stands in what scrolls by `reveal`.
    pub(super) fn new(
        bridge: Bridge,
        file: &Path,
        reveal: Rc<Reveal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Bridge { intents, mut feed } = bridge;
        let view = feed.latest();
        let listening = cx.spawn(async move |this, cx| {
            while feed.changed().await {
                let view = feed.latest();
                if this.update(cx, |this, cx| this.show(view, cx)).is_err() {
                    break;
                }
            }
        });
        let field = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let address = field(USUAL_SERVER, window, cx);
        let openai = field("The model's name", window, cx);
        let served = field("The model's name", window, cx);
        let typing = [
            Self::on_enter(&address, cx, Self::ask),
            Self::on_enter(&openai, cx, Self::choose_openai),
            Self::on_enter(&served, cx, Self::choose_served),
        ];
        Self {
            intents,
            view,
            file: format::folder(file, super::chrome::home().as_deref()).into(),
            all_local: false,
            all_served: false,
            reveal,
            address,
            openai,
            served,
            _typing: typing,
            _feed: listening,
        }
    }

    /// Does `then` when Enter is pressed in a field, and draws again while
    /// something is typed there.
    fn on_enter(
        field: &Entity<InputState>,
        cx: &mut Context<Self>,
        then: fn(&mut Self, &mut Context<Self>),
    ) -> Subscription {
        cx.subscribe(field, move |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => then(this, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
    }

    /// Draws what the actor published. Once the file is there, whoever
    /// holds the panel starts a chat from it.
    fn show(&mut self, view: View, cx: &mut Context<Self>) {
        let done = |view: &View| matches!(view.choosing.writing, Writing::Done(_));
        let written = done(&view) && !done(&self.view);
        let (said, says) = (&self.view.choosing.server, &view.choosing.server);
        let answered = matches!(says, Asked::Answered { .. } | Asked::Refused(_));
        if answered && said != says {
            self.reveal.show(OWN_SERVER);
        }
        self.view = view;
        if written {
            Self::start(cx);
        }
        cx.notify();
    }

    /// Asks whoever holds the panel to start a chat from the setup file.
    fn start(cx: &mut Context<Self>) {
        cx.emit(Picked(Choice::Setup));
    }

    fn typed(field: &Entity<InputState>, cx: &Context<Self>) -> String {
        field.read(cx).value().trim().to_owned()
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let address = Self::typed(&self.address, cx);
        if !address.is_empty() {
            self.all_served = false;
            self.intents.ask(address);
        }
    }

    fn choose(&self, provider: Provider, model: String) {
        self.intents.choose(provider, model);
    }

    fn choose_openai(&mut self, cx: &mut Context<Self>) {
        self.choose(Provider::Openai, Self::typed(&self.openai, cx));
    }

    fn choose_served(&mut self, cx: &mut Context<Self>) {
        if let Asked::Answered { server, .. } = &self.view.choosing.server {
            let provider = Provider::Server(server.clone());
            self.choose(provider, Self::typed(&self.served, cx));
        }
    }

    fn line(text: impl Into<SharedString>, color: Hsla) -> Div {
        div()
            .typeset(Type::SMALL)
            .text_color(color)
            .child(text.into())
    }

    fn busy(text: impl Into<SharedString>, palette: Palette) -> Div {
        h_flex()
            .gap(space::S3)
            .child(Spinner::new().small().color(palette.brand))
            .child(div().typeset(Type::UI).child(text.into()))
    }

    /// One part of the panel: its name, something at the end of that line,
    /// and what is under it.
    fn part(name: &'static str, end: Option<AnyElement>, under: Div) -> Div {
        v_flex()
            .gap(space::S3)
            .child(
                h_flex()
                    .justify_between()
                    .gap(space::S3)
                    .child(div().typeset(Type::UI_STRONG).child(name))
                    // Its words end where the buttons under it do.
                    .children(end.map(|end| div().flex_none().mr(-space::S3).child(end))),
            )
            .child(under)
    }

    /// One model with the button that chooses it. `place` tells the lines
    /// of one server from those of another.
    fn model(
        &self,
        place: &'static str,
        provider: &Provider,
        model: &ListedModel,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let (chosen, from) = (model.name.clone(), provider.clone());
        h_flex()
            .min_w_0()
            .gap(space::S3)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .typeset(Type::UI)
                    .child(SharedString::from(model.name.clone())),
            )
            .children(model.bytes.map(|bytes| {
                div()
                    .flex_none()
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .child(format::on_disk(bytes))
            }))
            .child(
                div().flex_none().child(
                    Button::new(SharedString::from(format!("first-use-{place}-{chosen}")))
                        .label("Use")
                        .accessibility_label(format!("Use {chosen}"))
                        .outline()
                        .small()
                        .disabled(!self.view.choosing.writing.takes_a_choice())
                        .on_click(cx.listener(move |this, _, _, _| {
                            this.choose(from.clone(), chosen.clone());
                        })),
                ),
            )
    }

    /// The models of a server: the first few, and a button for the rest.
    fn models(
        &self,
        place: &'static str,
        provider: &Provider,
        models: &[ListedModel],
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let all = match place {
            LOCAL => self.all_local,
            _ => self.all_served,
        };
        let shown = if all { models.len() } else { LISTED };
        let more = models.len() > shown;
        v_flex()
            .gap(space::S2)
            .children(
                models
                    .iter()
                    .take(shown)
                    .map(|model| self.model(place, provider, model, palette, cx)),
            )
            .children(more.then(|| {
                // The words of the button stand under the names.
                h_flex().ml(-space::S3).child(
                    Button::new(SharedString::from(format!("first-all-{place}")))
                        .label(format!("Show all {}", models.len()))
                        .ghost()
                        .small()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match place {
                                LOCAL => this.all_local = true,
                                _ => this.all_served = true,
                            }
                            cx.notify();
                        })),
                )
            }))
    }

    /// A field with a button after it. The button waits for something to
    /// be typed.
    fn field(
        field: &Entity<InputState>,
        name: &'static str,
        button: (&'static str, &'static str),
        ready: bool,
        then: fn(&mut Self, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> Div {
        let (id, label) = button;
        let empty = field.read(cx).value().trim().is_empty();
        h_flex()
            .gap(space::S3)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(field).small().aria_label(name)),
            )
            .child(
                Button::new(id)
                    .label(label)
                    .outline()
                    .small()
                    .disabled(empty || !ready)
                    .on_click(cx.listener(move |this, _, _, cx| then(this, cx))),
            )
    }

    fn here(&self, machine: &Machine, palette: Palette, cx: &Context<Self>) -> Div {
        match machine.ollama.as_deref() {
            Some(models) if !models.is_empty() => {
                let provider = Provider::Server(Server::Ollama(machine.ollama_address.clone()));
                self.models(LOCAL, &provider, models, palette, cx)
            }
            _ => Self::line(no_local_model(machine), palette.mute),
        }
    }

    fn with_a_key(&self, machine: &Machine, palette: Palette, cx: &Context<Self>) -> Div {
        let ready = self.view.choosing.writing.takes_a_choice();
        let anthropic = machine.anthropic_key.then(|| {
            let known: Vec<_> = Provider::Anthropic
                .known_models()
                .iter()
                .copied()
                .map(ListedModel::named)
                .collect();
            v_flex()
                .gap(space::S2)
                .child(Self::line("Anthropic", palette.mute))
                .child(self.models("anthropic", &Provider::Anthropic, &known, palette, cx))
        });
        let openai = machine.openai_key.then(|| {
            v_flex()
                .gap(space::S2)
                .child(Self::line("OpenAI", palette.mute))
                .child(Self::field(
                    &self.openai,
                    "The name of the OpenAI model to use",
                    ("first-use-openai", "Use"),
                    ready,
                    Self::choose_openai,
                    cx,
                ))
        });
        v_flex()
            .gap(space::S3)
            .children(anthropic)
            .children(openai)
            .children(missing_keys_note(machine).map(|note| Self::line(note, palette.mute)))
    }

    fn own_server(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let ready = self.view.choosing.writing.takes_a_choice();
        let said = match &self.view.choosing.server {
            Asked::Refused(problem) => Some(Self::line(address_problem(*problem), palette.warn)),
            Asked::Asking(server) => {
                Some(Self::busy(format!("Asking {}", server.address()), palette))
            }
            Asked::Answered {
                server,
                answer: ServerAnswer::Models(models),
            } if !models.is_empty() => {
                let provider = Provider::Server(server.clone());
                Some(self.models("server", &provider, models, palette, cx))
            }
            Asked::Answered { answer, .. } => {
                let (says, can_be_named) = no_listed_model(answer);
                Some(
                    v_flex()
                        .gap(space::S3)
                        .child(Self::line(says, palette.warn))
                        .children(can_be_named.then(|| {
                            Self::field(
                                &self.served,
                                "The name of the model to use on your server",
                                ("first-use-named", "Use"),
                                ready,
                                Self::choose_served,
                                cx,
                            )
                        })),
                )
            }
            _ => None,
        };
        let part = v_flex()
            .gap(space::S3)
            .child(Self::line(
                "Any server that speaks OpenAI's API, by its address with the path of the API. \
                 It is asked without a key.",
                palette.mute,
            ))
            .child(Self::field(
                &self.address,
                "The address of your server",
                ("first-ask", "List its models"),
                ready,
                Self::ask,
                cx,
            ))
            .children(said);
        self.reveal.part(OWN_SERVER, part)
    }

    /// How the writing of the file went, while there is something to say.
    fn writing(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        match &self.view.choosing.writing {
            Writing::Underway(starter) => Some(Self::busy(
                format!("Setting up {}", starter.model()),
                palette,
            )),
            Writing::Done(_) => Some(Self::busy("Starting the chat", palette)),
            Writing::Failed(why) => {
                let there = matches!(why, CreateError::AlreadyThere(_)).then(|| {
                    h_flex().child(
                        Button::new("first-use-file")
                            .label("Start with that file")
                            .outline()
                            .small()
                            .on_click(cx.listener(|_, _, _, cx| Self::start(cx))),
                    )
                });
                let home = super::chrome::home();
                Some(
                    v_flex()
                        .gap(space::S3)
                        .child(Self::line(not_written(why, home.as_deref()), palette.bad))
                        .children(there),
                )
            }
            _ => None,
        }
    }

    fn look_again(&self, cx: &Context<Self>) -> AnyElement {
        Button::new("first-look")
            .label("Look again")
            .accessibility_label("Look for models on this machine again")
            .ghost()
            .small()
            .disabled(self.view.choosing.looking)
            .on_click(cx.listener(|this, _, _, _| this.intents.look()))
            .into_any_element()
    }
}

/// The part of the page about the person's own server.
const OWN_SERVER: &str = "own-server";

/// Tells the lines of this machine's Ollama server from the others.
const LOCAL: &str = "local";

impl Render for FirstModelPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if let Some(why) = &self.view.unavailable {
            return Self::line(
                format!("A model cannot be chosen here: {why}"),
                palette.warn,
            );
        }
        let machine = self.view.choosing.machine.as_ref();
        let here = machine.map_or_else(
            || Self::busy("Looking for Ollama", palette),
            |machine| self.here(machine, palette, cx),
        );
        v_flex()
            .gap(space::S5)
            .child(
                v_flex()
                    .gap(space::S2)
                    .child(div().typeset(Type::UI_STRONG).child("Choose a model"))
                    .child(Self::line(
                        format!(
                            "Your choice is written to {}, the app's own file. No key is \
                             written there.",
                            self.file
                        ),
                        palette.mute,
                    )),
            )
            .children(self.writing(palette, cx))
            .child(Self::part(
                "On this machine",
                machine.map(|_| self.look_again(cx)),
                here,
            ))
            .children(machine.map(|machine| {
                Self::part(
                    "With an API key",
                    None,
                    self.with_a_key(machine, palette, cx),
                )
            }))
            .child(Self::part(
                "A server of your own",
                None,
                self.own_server(palette, cx),
            ))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn a_missing_key_is_named_with_why_the_app_may_not_have_it() {
        let mut machine = Machine::default();
        let both = missing_keys_note(&machine).expect("both are missing");
        assert!(both.starts_with("ANTHROPIC_API_KEY and OPENAI_API_KEY are not set for this app."));

        machine.anthropic_key = true;
        let one = missing_keys_note(&machine).expect("one is missing");
        assert!(one.starts_with("OPENAI_API_KEY is not set for this app."));

        machine.openai_key = true;
        assert_eq!(missing_keys_note(&machine), None);
    }

    #[test]
    fn no_local_model_says_what_to_do_about_it() {
        let mut machine = Machine::default();
        assert!(no_local_model(&machine).contains("http://localhost:11434"));

        machine.ollama = Some(Vec::new());
        assert!(no_local_model(&machine).contains("ollama pull"));
    }

    #[test]
    fn a_model_is_named_by_hand_only_where_that_can_work() {
        assert!(no_listed_model(&ServerAnswer::NotAList).1);
        assert!(no_listed_model(&ServerAnswer::Models(Vec::new())).1);
        assert!(!no_listed_model(&ServerAnswer::Unreachable).1);

        // The file this writes names no key, so the chat could not answer.
        let (says, can_be_named) = no_listed_model(&ServerAnswer::WantsKey);
        assert!(!can_be_named);
        assert!(says.contains("api_key_env"));
    }

    #[test]
    fn a_file_that_is_there_was_not_written_over() {
        let file = PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml");
        let home = Some(Path::new("/home/dana"));

        assert_eq!(
            not_written(&CreateError::AlreadyThere(file), home),
            "~/.config/acton-ai-desktop/config.toml is there now, so nothing was written over it."
        );
    }
}
