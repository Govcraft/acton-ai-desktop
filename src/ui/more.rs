//! The models a provider has besides the ones the setup names, in the list
//! of models.
//!
//! Each provider has one line that says how many more there are, and opens
//! in place. A press on one of them has the engine take it in, and the chat
//! goes to it once the engine has. What a service said and what became of a
//! pick is the catalog's ([`crate::catalog`]): this only draws it, and keeps
//! which list is open and what the person looks for.

use std::sync::Arc;

use acton_ai::prelude::ListedModel;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Div, Entity, Focusable as _, SharedString, Subscription, Task, Window, div,
};

use super::format;
use super::window::ChatWindow;
use crate::catalog::state::fits;
use crate::catalog::{Bridge, Catalog, Intent, Intents, Service, Typed, Wanted, typed};
use crate::theme::{Palette, Type, Typeset as _, space};

/// How many models of one provider are drawn at once. A service that sells
/// models can have hundreds, and past this many typing finds one sooner
/// than scrolling does.
const DRAWN: usize = 40;

/// What the window keeps of the models that can be added.
pub(super) struct More {
    /// What there is, as the catalog last published it.
    catalog: Catalog,
    /// Where the window says what the person does with it.
    intents: Intents,
    /// The provider whose models are listed in full.
    open: Option<Arc<str>>,
    /// What the person types to find a model, or to name one.
    finder: Entity<InputState>,
    /// The number the last pick was asked under.
    asked: u64,
    /// Whether the chat goes to that model once the engine has it. A pick
    /// of another model meanwhile takes this back.
    goes_there: bool,
    _following: Task<()>,
    _typing: Subscription,
}

impl More {
    /// Follows the catalog behind `bridge`, for this window.
    pub(super) fn new(bridge: Bridge, window: &mut Window, cx: &mut Context<ChatWindow>) -> Self {
        let Bridge { intents, mut feed } = bridge;
        let catalog = feed.latest();
        let following = cx.spawn_in(window, async move |this, cx| {
            while feed.changed().await {
                let catalog = feed.latest();
                let shown = this.update_in(cx, |this, window, cx| {
                    this.catalogued(catalog, window, cx);
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        let finder =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find a model or type its name"));
        let typing = cx.subscribe_in(
            &finder,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.name_model(window, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );
        Self {
            // The engine has one catalog for all its windows. What came of a
            // model that an earlier window asked for is no answer to this one.
            asked: catalog.came.as_ref().map_or(0, |came| came.ask),
            catalog,
            intents,
            open: None,
            finder,
            goes_there: false,
            _following: following,
            _typing: typing,
        }
    }

    /// The person opened the list of models, so the services are asked.
    pub(super) fn look(&self) {
        self.intents.send(Intent::Look);
    }

    /// The chat was handed to a provider.
    pub(super) fn used(&self, provider: &str) {
        self.intents.send(Intent::Used {
            name: Arc::from(provider),
        });
    }

    /// The person picked something else: a model that is joining still
    /// joins, but the chat does not go to it.
    pub(super) const fn picked_another(&mut self) {
        self.goes_there = false;
    }

    /// Takes in what the catalog published.
    pub(super) fn follow(&mut self, catalog: Catalog) {
        self.catalog = catalog;
    }

    /// What became of the model the person picked, once: the engine's name
    /// for it, which the chat is to go to, or why it is not there.
    pub(super) fn came(&mut self) -> Option<Result<Arc<str>, Arc<str>>> {
        let came = self.catalog.came.as_ref()?;
        if !self.goes_there || came.ask != self.asked {
            return None;
        }
        self.goes_there = false;
        if came.outcome.is_ok() {
            // It stands among the engine's own models now, further up.
            self.open = None;
        }
        Some(match &came.outcome {
            Ok(joined) => Ok(Arc::clone(&joined.name)),
            Err(why) => Err(Arc::clone(why)),
        })
    }

    /// Whether what the person types goes to the field that finds a model.
    pub(super) fn has_keyboard(&self, window: &Window, cx: &Context<ChatWindow>) -> bool {
        self.finder.focus_handle(cx).is_focused(window)
    }

    /// The person picked a model the engine does not have.
    pub(super) fn add(&mut self, wanted: Wanted) {
        self.asked += 1;
        self.goes_there = true;
        self.intents.send(Intent::Add {
            ask: self.asked,
            wanted,
        });
    }

    /// The model the person means by pressing Enter on what they typed, if
    /// it is one and none is on its way in.
    pub(super) fn entered(&self, cx: &Context<ChatWindow>) -> Option<Typed> {
        let service = self.catalog.service(self.open.as_deref()?)?;
        let typed = typed::name(&self.finder.read(cx).value());
        let more: Vec<&ListedModel> = self.catalog.more(service).collect();
        let stands = self.catalog.typed(service, &typed);
        let meant =
            self.catalog.joining.is_none() && stands.is_meant(service, found(&more, &typed).len());
        meant.then_some(stands)
    }

    /// Puts the open list away.
    pub(super) fn put_away(&mut self) {
        self.open = None;
    }

    /// Lists the models of `provider` in full, or puts them away again.
    /// The keyboard goes to the field that finds one.
    pub(super) fn toggle(
        &mut self,
        provider: &Arc<str>,
        window: &mut Window,
        cx: &mut Context<ChatWindow>,
    ) {
        self.open = (self.open.as_ref() != Some(provider)).then(|| Arc::clone(provider));
        // What was typed was for the list that was open.
        let open = self.open.is_some();
        self.finder.update(cx, |finder, cx| {
            finder.set_value("", window, cx);
            if open {
                finder.focus(window, cx);
            }
        });
    }

    /// What stands under the setup's own models. `answering` is the
    /// engine's name for the provider that answers.
    pub(super) fn section(
        &self,
        answering: &str,
        palette: Palette,
        cx: &Context<ChatWindow>,
    ) -> Option<Div> {
        if self.catalog.services.is_empty() {
            return None;
        }
        let now = format::now();
        let kept = self
            .catalog
            .joined
            .get(answering)
            .and_then(|(_, keeping)| format::keeping(keeping));
        let came = self
            .catalog
            .came
            .as_ref()
            .filter(|came| came.ask == self.asked)
            .map(|came| match &came.outcome {
                Ok(joined) => {
                    let keeping = self.catalog.joined.get(&joined.name);
                    let unlisted = (joined.listed == Some(false)).then(|| {
                        format::not_on_its_list(&came.wanted, keeping.map(|(_, keeping)| keeping))
                    });
                    let lines = unlisted.into_iter().chain(joined.notices.iter().cloned());
                    (lines.collect(), palette.mute)
                }
                Err(why) => (
                    vec![format::not_joined(&came.wanted.model, why)],
                    palette.warn,
                ),
            });
        Some(
            v_flex()
                .gap(space::S2)
                .children(kept.map(|kept| said(kept, palette.mute)))
                .children(came.into_iter().flat_map(|(lines, color)| {
                    lines.into_iter().map(move |line| said(line, color))
                }))
                .children(
                    self.catalog
                        .services
                        .iter()
                        .map(|service| self.service(service, now, palette, cx)),
                ),
        )
    }

    /// The line of one provider, with its models under it when it is open.
    /// It opens without any too: a name can be typed there.
    fn service(
        &self,
        service: &Service,
        now: u64,
        palette: Palette,
        cx: &Context<ChatWindow>,
    ) -> Div {
        let more: Vec<&ListedModel> = self.catalog.more(service).collect();
        let open = self.open.as_ref() == Some(&service.provider);
        let provider = Arc::clone(&service.provider);
        let (label, spoken) = match (open, more.is_empty()) {
            (true, _) => ("Hide", format!("Hide more models of {provider}")),
            (false, false) => ("Show", format!("Show more models of {provider}")),
            (false, true) => ("Type a name", format!("Type a model's name for {provider}")),
        };
        let button = Button::new(SharedString::from(format!("more-{provider}")))
            .label(label)
            .accessibility_label(spoken)
            .ghost()
            .small()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.more_of(&provider, window, cx);
            }));
        v_flex()
            .gap(space::S2)
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::S4)
                    .justify_between()
                    .child(
                        said(format::more_models(service, more.len(), now), palette.mute)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(div().flex_none().child(button)),
            )
            .when(open, |section| {
                section.child(self.listed(service, &more, palette, cx))
            })
    }

    /// The models of one provider that can be added, and the field that
    /// finds one of them or takes the name of another.
    fn listed(
        &self,
        service: &Service,
        more: &[&ListedModel],
        palette: Palette,
        cx: &Context<ChatWindow>,
    ) -> Div {
        let typed = typed::name(&self.finder.read(cx).value());
        let mut found = found(more, &typed);
        let stands = self.catalog.typed(service, &typed);
        if let Typed::Listed(wanted) = &stands {
            // The one that was named in full is never among those left out.
            found.sort_by_key(|model| model.name != *wanted.model);
        }
        // A model that is found further up needs no word about this list.
        let elsewhere = found.is_empty() && matches!(stands, Typed::Runs(_));
        let left = (!more.is_empty() && !elsewhere)
            .then(|| format::left_out(found.len(), DRAWN))
            .flatten();
        let named = match stands {
            Typed::Nothing | Typed::Listed(_) => None,
            Typed::Runs(name) => Some(Self::running(&typed, name, palette, cx)),
            Typed::Other(wanted) => {
                Some(self.line(wanted, format::typed_note(service).to_owned(), palette, cx))
            }
        };
        v_flex()
            .pl(space::S4)
            .gap(space::S2)
            .child(
                Input::new(&self.finder)
                    .small()
                    .aria_label(format!("Find a model of {}", service.provider)),
            )
            .children(found.iter().take(DRAWN).map(|model| {
                let wanted = Wanted {
                    provider: Arc::clone(&service.provider),
                    model: Arc::from(model.name.as_str()),
                };
                self.line(wanted, format::listed_note(model), palette, cx)
            }))
            .children(left.map(|left| said(left, palette.mute)))
            .children(named)
    }

    /// The model the person named that the engine has already, under
    /// `name` among its own. It stands further up too, but that may be out
    /// of sight.
    fn running(name: &str, runs: Arc<str>, palette: Palette, cx: &Context<ChatWindow>) -> Div {
        let button = Button::new("typed-runs")
            .label("Use")
            .accessibility_label(format!("Use {name}, which is in the list"))
            .outline()
            .small()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.take_typed(Typed::Runs(Arc::clone(&runs)), window, cx);
            }));
        row(
            name.to_owned(),
            "in the list above".to_owned(),
            div().child(button),
            palette,
        )
    }

    /// One model that can be added.
    fn line(
        &self,
        wanted: Wanted,
        note: String,
        palette: Palette,
        cx: &Context<ChatWindow>,
    ) -> Div {
        let Wanted { provider, model } = &wanted;
        let name = model.to_string();
        let joining = self.catalog.joining.as_ref().map(|(_, wanted)| wanted);
        let end = if joining == Some(&wanted) {
            div()
                .typeset(Type::META)
                .text_color(palette.ok)
                .child("getting ready…")
        } else {
            div().child(
                Button::new(SharedString::from(format!("add-{provider}-{model}")))
                    .label("Use")
                    .accessibility_label(format!("Use {model} from {provider}"))
                    .tooltip("Answers from your next message, once it is ready. The chat stays.")
                    .outline()
                    .small()
                    .disabled(joining.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| this.add(wanted.clone(), cx))),
            )
        };
        row(name, note, end, palette)
    }
}

/// The models of `more` that have what the person `typed`.
fn found<'a>(more: &[&'a ListedModel], typed: &str) -> Vec<&'a ListedModel> {
    more.iter()
        .copied()
        .filter(|model| fits(model, typed))
        .collect()
}

/// A model's name with `note` beside it, and at the `end` what can be done
/// with it.
fn row(name: String, note: String, end: Div, palette: Palette) -> Div {
    h_flex()
        .min_w_0()
        .gap(space::S4)
        .justify_between()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .gap_x(space::S3)
                .items_baseline()
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .typeset(Type::UI)
                        .child(SharedString::from(name)),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .truncate()
                        .typeset(Type::META)
                        .text_color(palette.mute)
                        .child(SharedString::from(note)),
                ),
        )
        .child(end.flex_none())
}

fn said(text: impl Into<SharedString>, color: gpui_kit::Hsla) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(color)
        .child(text.into())
}
