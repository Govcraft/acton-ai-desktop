//! The button that copies something, and says that it has.
//!
//! What was copied is out of sight, so a button that looks the same after a
//! press leaves a person wondering. This one shows a check for a moment. Its
//! label and its width stay, so that nothing beside it moves.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::{App, ClipboardItem, Context, IntoElement, RenderOnce, SharedString, Task, Window};

/// How long the button says that it has copied.
const SAYS_SO: Duration = Duration::from_secs(2);

/// What a screen reader calls the button in that time.
const COPIED: &str = "Copied";

/// Whether the button was pressed a moment ago: the wait until it looks as
/// before.
#[derive(Default)]
struct Pressed(Option<Task<()>>);

impl Pressed {
    /// Says so from now on. A second press starts the wait again.
    fn now(&mut self, cx: &Context<Self>) {
        self.0 = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAYS_SO).await;
            // Fails only when the button is gone.
            let _ = this.update(cx, |this, cx| {
                this.0 = None;
                cx.notify();
            });
        }));
    }
}

/// A button that copies what `what` gives when it is pressed.
#[derive(IntoElement)]
pub(super) struct CopyButton {
    id: SharedString,
    label: SharedString,
    spoken: Option<SharedString>,
    tip: Option<&'static str>,
    is_quiet: bool,
    what: Rc<dyn Fn() -> String>,
}

impl CopyButton {
    /// The button known by `id`, with its `label`.
    pub(super) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        what: impl Fn() -> String + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            spoken: None,
            tip: None,
            is_quiet: false,
            what: Rc::new(what),
        }
    }

    /// What a screen reader calls it, where the label leaves open what is
    /// copied.
    pub(super) fn spoken(mut self, spoken: impl Into<SharedString>) -> Self {
        self.spoken = Some(spoken.into());
        self
    }

    /// What it says when the pointer rests on it.
    pub(super) const fn tip(mut self, tip: &'static str) -> Self {
        self.tip = Some(tip);
        self
    }

    /// Without an edge, for a place where the button is not what matters.
    pub(super) const fn quiet(mut self) -> Self {
        self.is_quiet = true;
        self
    }
}

impl RenderOnce for CopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pressed = window.use_keyed_state(self.id.clone(), cx, |_, _| Pressed::default());
        let has_copied = pressed.read(cx).0.is_some();
        let spoken = if has_copied {
            SharedString::from(COPIED)
        } else {
            self.spoken.unwrap_or_else(|| self.label.clone())
        };
        let what = self.what;
        let button = Button::new(self.id)
            .icon(if has_copied {
                IconName::Check
            } else {
                IconName::Copy
            })
            .label(self.label)
            .accessibility_label(spoken)
            .small()
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(what()));
                pressed.update(cx, |pressed, cx| {
                    pressed.now(cx);
                    cx.notify();
                });
            });
        let button = match self.tip {
            Some(tip) => button.tooltip(tip),
            None => button,
        };
        if self.is_quiet {
            button.ghost()
        } else {
            button.outline()
        }
    }
}
