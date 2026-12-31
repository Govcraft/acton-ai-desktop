//! Whom a chat runs as: the button beside the model under the message box,
//! the list it opens, and the question before that takes the chat elsewhere.
//!
//! The chat keeps its agent whole, as the file was when it took it. So what
//! is drawn here comes from two places: the chat says whom it runs as, and
//! the app's actor for the agents says what their files say by now.

use acton_ai::agents::{AgentFile, AgentList, FoundAgent};
use acton_ai::session::choices::ChatSettings;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FocusHandle, Pixels, ScrollHandle, SharedString, div};

use super::words;
use crate::models::Place;
use crate::theme::{Palette, Type, Typeset as _, space};
use crate::trust::shown::one_line;
use crate::ui::picker::{above_the_box, label};
use crate::ui::sent::quiet;
use crate::ui::window::ChatWindow;

/// What the window keeps for the list.
pub struct Choosing {
    /// Whether it is open.
    pub open: bool,
    /// Where it is scrolled to.
    pub scrolled: ScrollHandle,
    /// What has the keyboard when it opens.
    pub focus: FocusHandle,
}

impl Choosing {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            open: false,
            scrolled: ScrollHandle::new(),
            focus,
        }
    }
}

/// An agent the person picked, or none, which takes the chat somewhere it
/// has not been sent. They are asked first.
pub struct NextAgent {
    /// Whom it would run as.
    pub agent: Option<AgentFile>,
    /// Whom it runs as now.
    pub was: Option<String>,
    /// Where it would go.
    pub place: Place,
}

impl NextAgent {
    /// What the person is asked in a chat of so many turns.
    pub fn question(&self, turns: usize) -> String {
        let agent = self.agent.as_ref().map(|agent| agent.name.as_str());
        words::goes_elsewhere(agent, self.was.as_deref(), &self.place, turns)
    }
}

/// What has become of the file of the agent a chat runs as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Now<'a> {
    /// It is what the chat took, as far as anybody knows.
    Same,
    /// It says something else, and can be taken as it is.
    Another(&'a FoundAgent),
    /// It says something else, and waits for the person's word first.
    Asks(&'a FoundAgent),
    /// It isn't there any more, or can't be read.
    Gone,
}

/// What has become of the file of `kept`, by the agents there are.
pub fn now<'a>(kept: &AgentFile, list: Option<&'a AgentList>) -> Now<'a> {
    let Some(list) = list else {
        return Now::Same;
    };
    match list.changed_since(kept) {
        Some(found) if found.standing.in_force() => Now::Another(found),
        Some(found) => Now::Asks(found),
        None if list.iter().any(|found| found.agent.name == kept.name) => Now::Same,
        None => Now::Gone,
    }
}

/// What the row under the message box says of whom the chat runs as. Empty
/// where there is nobody to run as.
pub fn in_the_row(
    chat: &ChatSettings,
    list: Option<&AgentList>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Vec<AnyElement> {
    let kept = chat.own.agent();
    let any = list.is_some_and(|list| list.iter().next().is_some());
    if kept.is_none() && !any {
        return Vec::new();
    }
    let whom = kept.map_or_else(|| "no agent".to_owned(), shown_name);
    let button = Button::new("runs-as")
        .label(words::runs_as(kept))
        .accessibility_label(format!("The chat runs as {whom}"))
        .tooltip("Change whom the chat runs as")
        .ghost()
        .small()
        .min_w_0()
        .max_w_full()
        .on_click(cx.listener(|this, _, window, cx| this.toggle_agents_list(window, cx)));
    let newer = kept.and_then(|kept| newer_button("runs-as-newer", now(kept, list), palette, cx));
    let button = div().min_w_0().max_w_full().child(button);
    std::iter::once(button.into_any_element())
        .chain(newer.map(IntoElement::into_any_element))
        .collect()
}

/// The button that takes the agent as its file is now, or leads to the
/// question about it.
fn newer_button(
    id: &'static str,
    now: Now<'_>,
    palette: Palette,
    cx: &Context<ChatWindow>,
) -> Option<Button> {
    let button = Button::new(id).outline().small().text_color(palette.warn);
    Some(match now {
        Now::Same | Now::Gone => return None,
        Now::Another(found) => {
            let (name, agent) = (shown_name(&found.agent), found.agent.clone());
            button
                .label("Take its new version")
                .accessibility_label(format!("Take the new version of {name}"))
                .tooltip(words::HAS_CHANGED)
                .on_click(cx.listener(move |this, _, _, cx| this.run_as(Some(&agent), cx)))
        }
        Now::Asks(found) => {
            let (name, found) = (shown_name(&found.agent), found.clone());
            button
                .label("Look at its new version")
                .accessibility_label(format!("Look at the new version of {name}"))
                .tooltip(words::HAS_CHANGED_AND_ASKS)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.look_at_agent(&found, window, cx)),
                )
        }
    })
}

fn shown_name(agent: &AgentFile) -> String {
    one_line(&agent.name, words::LINE_MAX)
}

/// Everything the list shows.
pub struct Shown<'a> {
    /// What the chat has for itself.
    pub chat: &'a ChatSettings,
    /// The agents there are.
    pub list: Option<&'a AgentList>,
    /// What can answer here.
    pub there: &'a words::Answering,
    pub choosing: &'a Choosing,
    /// How tall the window is.
    pub window: Pixels,
}

/// The list of whom the chat can run as, above the message box.
pub fn panel(shown: &Shown<'_>, palette: Palette, cx: &Context<ChatWindow>) -> AnyElement {
    let kept = shown.chat.own.agent();
    let all = shown.list.into_iter().flat_map(AgentList::iter);
    let is_kept = |found: &&FoundAgent| kept.is_some_and(|kept| kept.name == found.agent.name);
    // One whose file has gone still answers.
    let gone = kept.filter(|kept| now(kept, shown.list) == Now::Gone);
    let nobody = row(
        words::NOBODY.to_owned(),
        kept.is_none(),
        vec![quiet(words::AS_NOBODY, palette)],
        if kept.is_none() {
            is_it(palette)
        } else {
            use_button("nobody", words::NOBODY)
                .on_click(cx.listener(|this, _, _, cx| this.run_as(None, cx)))
                .into_any_element()
        },
    );
    let warn = |says: String| quiet(says, palette).text_color(palette.warn);
    let without = || words::does_without(&shown.chat.tools_not_there).map(warn);
    let rows = all.map(|found| {
        let agent = &found.agent;
        let is_kept = is_kept(&found);
        let (answers, is_there) = words::answers_on(agent, shown.there);
        let since = kept.filter(|_| is_kept).map(|kept| now(kept, shown.list));
        let says = [
            Some(quiet(
                one_line(&agent.description, words::LINE_MAX),
                palette,
            )),
            Some(if is_there {
                quiet(answers, palette)
            } else {
                warn(answers)
            }),
            words::waits(found)
                .filter(|_| !is_kept)
                .map(|says| warn(says.to_owned())),
            since
                .and_then(words::since)
                .map(|says| warn(says.to_owned())),
            without().filter(|_| is_kept),
        ];
        let name = shown_name(agent);
        let button = since.and_then(|since| newer_button("take-newer", since, palette, cx));
        let does = if let Some(button) = button {
            button.into_any_element()
        } else if is_kept {
            is_it(palette)
        } else if !found.standing.in_force() {
            let found = found.clone();
            Button::new(SharedString::from(format!("look-at-{name}")))
                .label("Look at it")
                .accessibility_label(format!("Look at {name}"))
                .outline()
                .small()
                .on_click(
                    cx.listener(move |this, _, window, cx| this.look_at_agent(&found, window, cx)),
                )
                .into_any_element()
        } else if is_there {
            let agent = agent.clone();
            use_button(&name, &name)
                .on_click(cx.listener(move |this, _, _, cx| this.run_as(Some(&agent), cx)))
                .into_any_element()
        } else {
            // Why stands in its line.
            div().into_any_element()
        };
        row(name, is_kept, says.into_iter().flatten().collect(), does)
    });
    let gone = gone.map(|kept| {
        let says = [
            words::since(Now::Gone).map(|says| warn(says.to_owned())),
            without(),
        ];
        row(
            shown_name(kept),
            true,
            says.into_iter().flatten().collect(),
            is_it(palette),
        )
    });
    let list = v_flex()
        .id("whom")
        .gap(space::S4)
        .child(nobody)
        .children(gone)
        .children(rows)
        .child(
            h_flex().child(
                Button::new("to-the-agents")
                    .label("Make or change one")
                    .tooltip("Opens the page with the agents")
                    .outline()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_agents(window, cx))),
            ),
        );
    let done = Button::new("whom-done")
        .label("Done")
        .accessibility_label("Close the list of agents")
        .tooltip("Close the list")
        .outline()
        .small()
        .on_click(cx.listener(|this, _, window, cx| this.toggle_agents_list(window, cx)));
    above_the_box(
        label("RUN THIS CHAT AS", palette),
        done,
        list,
        &shown.choosing.scrolled,
        &shown.choosing.focus,
        shown.window,
        palette,
    )
}

/// The mark of the one the chat runs as.
fn is_it(palette: Palette) -> AnyElement {
    div()
        .flex_none()
        .typeset(Type::META)
        .text_color(palette.ok)
        .child("in this chat")
        .into_any_element()
}

fn use_button(id: &str, name: &str) -> Button {
    Button::new(SharedString::from(format!("run-as-{id}")))
        .label("Use")
        .accessibility_label(format!("Run this chat as {name}"))
        .tooltip("From your next message. The chat stays.")
        .outline()
        .small()
}

/// One of the list, with what can be done about it at its end.
fn row(name: String, is_kept: bool, says: Vec<Div>, does: AnyElement) -> Div {
    h_flex()
        .min_w_0()
        .gap(space::S4)
        .items_start()
        .justify_between()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .max_w_full()
                        .typeset(if is_kept { Type::UI_STRONG } else { Type::UI })
                        .child(name),
                )
                .children(says),
        )
        .child(div().flex_none().child(does))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_that_goes_elsewhere_for_an_agent_says_where_and_with_what() {
        let place = Place::Away("api.example.com".to_owned());
        let mut next = NextAgent {
            agent: Some(AgentFile::new("reviewer", "Looks")),
            was: Some("planner".to_owned()),
            place,
        };
        let says = next.question(2);
        assert!(says.starts_with("reviewer answers from"), "{says}");
        assert!(says.contains("api.example.com"), "{says}");
        assert!(says.contains("all 2 of its turns"), "{says}");

        next.agent = None;
        let says = next.question(1);
        assert!(says.starts_with("Without planner"), "{says}");
        assert!(says.contains("api.example.com"), "{says}");
        assert!(says.contains("its one turn"), "{says}");
    }

    #[test]
    fn a_file_nobody_has_looked_for_is_not_said_to_be_gone() {
        let kept = AgentFile::new("reviewer", "Looks");
        assert_eq!(now(&kept, None), Now::Same);
        assert_eq!(now(&kept, Some(&AgentList::default())), Now::Gone);
    }
}
