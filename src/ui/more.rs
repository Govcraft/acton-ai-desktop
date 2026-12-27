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
use crate::catalog::{Bridge, Catalog, Intent, Intents, Service, Wanted};
use crate::theme::{Palette, Type, Typeset as _, space};

/// How many models of one provider are drawn at once. A service that sells
/// models can have hundreds, and past this many typing finds one sooner
/// than scrolling does.
const DRAWN: usize = 40;

/// From how many models on there is a field to find one with.
const FIND_FROM: usize = 9;

/// What the window keeps of the models that can be added.
pub(super) struct More {
    /// What there is, as the catalog last published it.
    catalog: Catalog,
    /// Where the window says what the person does with it.
    intents: Intents,
    /// The provider whose models are listed in full.
    open: Option<Arc<str>>,
    /// What the person types to find a model.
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
        let finder = cx.new(|cx| InputState::new(window, cx).placeholder("Find a model by name"));
        let typing = cx.subscribe(&finder, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            catalog,
            intents,
            open: None,
            finder,
            asked: 0,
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

    /// Lists the models of `provider` in full, or puts them away again.
    pub(super) fn toggle(
        &mut self,
        provider: &Arc<str>,
        window: &mut Window,
        cx: &mut Context<ChatWindow>,
    ) {
        self.open = (self.open.as_ref() != Some(provider)).then(|| Arc::clone(provider));
        // What was typed was for the list that was open.
        self.finder
            .update(cx, |finder, cx| finder.set_value("", window, cx));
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
                Ok(joined) => (joined.notices.to_vec(), palette.mute),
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
    fn service(
        &self,
        service: &Service,
        now: u64,
        palette: Palette,
        cx: &Context<ChatWindow>,
    ) -> Div {
        let more: Vec<&ListedModel> = self.catalog.more(service).collect();
        let open = !more.is_empty() && self.open.as_ref() == Some(&service.provider);
        let provider = Arc::clone(&service.provider);
        let button = (!more.is_empty()).then(|| {
            let label = if open { "Hide" } else { "Show" };
            Button::new(SharedString::from(format!("more-{provider}")))
                .label(label)
                .accessibility_label(format!("{label} more models of {provider}"))
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.more_of(&provider, window, cx);
                }))
        });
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
                    .children(button.map(|button| div().flex_none().child(button))),
            )
            .when(open, |section| {
                section.child(self.listed(service, &more, palette, cx))
            })
    }

    /// The models of one provider that can be added.
    fn listed(
        &self,
        service: &Service,
        more: &[&ListedModel],
        palette: Palette,
        cx: &Context<ChatWindow>,
    ) -> Div {
        let finds = more.len() >= FIND_FROM;
        let typed = if finds {
            self.finder.read(cx).value().to_string()
        } else {
            String::new()
        };
        let found: Vec<&ListedModel> = more
            .iter()
            .copied()
            .filter(|model| fits(model, &typed))
            .collect();
        let left = format::left_out(found.len(), DRAWN);
        v_flex()
            .pl(space::S4)
            .gap(space::S2)
            .children(finds.then(|| {
                Input::new(&self.finder)
                    .small()
                    .aria_label(format!("Find a model of {}", service.provider))
            }))
            .children(
                found
                    .iter()
                    .take(DRAWN)
                    .map(|model| self.line(&service.provider, model, palette, cx)),
            )
            .children(left.map(|left| said(left, palette.mute)))
    }

    /// One model that can be added.
    fn line(
        &self,
        provider: &Arc<str>,
        model: &ListedModel,
        palette: Palette,
        cx: &Context<ChatWindow>,
    ) -> Div {
        let wanted = Wanted {
            provider: Arc::clone(provider),
            model: Arc::from(model.name.as_str()),
        };
        let joining = self.catalog.joining.as_ref().map(|(_, wanted)| wanted);
        let end = if joining == Some(&wanted) {
            div()
                .typeset(Type::META)
                .text_color(palette.ok)
                .child("getting ready…")
        } else {
            div().child(
                Button::new(SharedString::from(format!("add-{provider}-{}", model.name)))
                    .label("Use")
                    .accessibility_label(format!("Use {} from {provider}", model.name))
                    .tooltip("Answers from your next message, once it is ready. The chat stays.")
                    .outline()
                    .xsmall()
                    .disabled(joining.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| this.add(wanted.clone(), cx))),
            )
        };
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
                            .child(SharedString::from(model.name.clone())),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .truncate()
                            .typeset(Type::META)
                            .text_color(palette.mute)
                            .child(format::listed_note(model)),
                    ),
            )
            .child(end.flex_none())
    }
}

fn said(text: impl Into<SharedString>, color: gpui_kit::Hsla) -> Div {
    div()
        .typeset(Type::SMALL)
        .text_color(color)
        .child(text.into())
}
