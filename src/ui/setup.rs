//! The window shown when no model could be started.
//!
//! The app still opens. It says what is wrong, where it looked, and what to
//! put there, so the person can fix it without reading a manual.

use gpui_kit::component::button::Button;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, EventEmitter, SharedString, Window, div, px};

use super::account::{AccountPanel, Lists, Picked};
use super::chrome;
use super::first_model::FirstModelPanel;
use super::format;
use super::wordmark::wordmark;
use crate::account::{AccountBridge, Choice};
use crate::first_model;
use crate::models::PlanCap;
use crate::setup::{self, Problem};
use crate::theme::{self, Palette, Type, Typeset as _, size, space};

/// What the window says about a problem, as Markdown. The file names and the
/// example are code, so they can be selected and copied exactly.
fn explanation(problem: &Problem, home: Option<&std::path::Path>) -> String {
    let file = |file: &std::path::Path| format!("`{}`", format::folder(file, home));
    match problem {
        Problem::NoFile {
            looked_in, unread, ..
        } => {
            let files: String = looked_in
                .iter()
                .map(|path| format!("- {}\n", file(path)))
                .collect();
            let own = looked_in.first().map_or_else(
                || "a file of your own".to_owned(),
                |own| format!("the first file above, {}", file(own)),
            );
            let unread = unread.as_deref().map_or_else(String::new, |unread| {
                format!(
                    "This folder has a setup of its own, {}. The app did not read it. A \
                     setup names the server your conversation is sent to and what tools may \
                     do, and a file that comes with a folder must not decide that for you. \
                     If it is yours and you want it, copy it to {own}.\n\n",
                    file(unread)
                )
            });
            format!(
                "The app looked for a setup in these files, in this order, and found none:\n\n\
                 {files}\n\
                 The first one is the app's own. The other belongs to the `acton-ai` command, \
                 so a model set up there works here too.\n\n\
                 {unread}\
                 To write the setup yourself, a file like this one is enough:\n\n\
                 ```toml\n{}```\n\n\
                 Save it, then start the app again. To look around without a model, start \
                 the app with `--scripted`.",
                setup::EXAMPLE
            )
        }
        Problem::Unusable { file: path, reason } => format!(
            "The app read {} and could not start a model from it:\n\n\
             > {}\n\n\
             Fix the file, then start the app again. To look around without a model, start \
             the app with `--scripted`.",
            file(path),
            format::plain(reason)
        ),
        Problem::Engine { reason } => format!(
            "The engine behind the window did not start:\n\n\
             > {}\n\n\
             Start the app again. If it happens again, the engine's log says more: on \
             Linux it is in the journal under `acton-ai-desktop`.",
            format::plain(reason)
        ),
        Problem::SignIn { model } => format!(
            "The app is set to answer with `{}` on your ChatGPT plan, and nobody is signed in \
             with permission to use it.\n\n\
             Sign in below, then pick a model. The other button goes back to the model your \
             setup file names.",
            format::plain(model)
        ),
        Problem::Plan {
            model,
            reason,
            capped_in,
        } => {
            let cap = capped_in.as_ref().map_or_else(String::new, |capped| {
                let named = file(&capped.file);
                match capped.cap {
                    PlanCap::Dollars => format!(
                        "{named} sets a spend cap, and the cap stays in force when your plan \
                         answers. A cap counts dollars and the plan has no prices, so the \
                         engine refuses a cap it could not keep. That file is where to say \
                         that requests without a price are all right, or to remove the cap.\n\n"
                    ),
                    PlanCap::Tokens => format!(
                        "{named} caps a ChatGPT provider in tokens. A cap in tokens covers \
                         only the provider it names. To use `{}`, name it as a provider in \
                         that file and give it a cap in tokens, or pick the provider the file \
                         already caps.\n\n",
                        format::plain(model)
                    ),
                }
            });
            format!(
                "The app could not start `{}` on your ChatGPT plan:\n\n\
                 > {}\n\n\
                 {cap}\
                 Pick another model below, or go back to the model your setup file names.",
                format::plain(model),
                format::plain(reason)
            )
        }
        Problem::CapNeedsLedger {
            file: path,
            ledger,
            own,
        } => {
            let own = own.as_deref().map_or_else(
                || "a file of the app's own".to_owned(),
                |own| format!("the app's own file, {}", file(own)),
            );
            format!(
                "{} sets a spend cap and keeps the spending in {}, so the cap lasts \
                 across restarts. That file belongs to the `acton-ai` command, and the app \
                 does not write to the command's files. Without the ledger the cap would \
                 start from zero with every window, so the app has not started a model.\n\n\
                 To use the app, put a setup in {own}. It can name the same providers, \
                 with a cap and a ledger of its own.\n\n\
                 To look around without a model, start the app with `--scripted`.",
                file(path),
                file(ledger),
            )
        }
    }
}

/// The window shown in place of the chat when no model could be started.
pub struct SetupNeeded {
    folder: SharedString,
    headline: &'static str,
    explanation: SharedString,
    /// Where the person chooses a first model, when nothing is set up and
    /// the app has a place for a file of its own.
    first: Option<Entity<FirstModelPanel>>,
    /// Where the person signs in with ChatGPT and picks a model, which is
    /// a way out of every problem this window shows.
    account: Option<Entity<AccountPanel>>,
    /// Whether a chat is waiting for a model: the one it was handed to did
    /// not start.
    keeps_chat: bool,
    /// Whether the ways to a model come ahead of the explanation: nothing
    /// is set up at all.
    choices_first: bool,
    /// Whether the plan was picked to answer, so there is a way back to
    /// the setup's model to offer.
    plan_was_picked: bool,
}

/// What the window says when a chat is waiting for a model.
const KEEPS_CHAT: &str = "The chat you were in is kept while this window is open. It goes on \
     with the model you pick here.";

impl EventEmitter<Picked> for SetupNeeded {}

impl SetupNeeded {
    /// Builds the window for a problem. Its title names `folder`, as the
    /// window of a chat does. What there is to choose a first model from is
    /// found out on the workers.
    pub fn new(
        folder: SharedString,
        problem: &Problem,
        workers: &tokio::runtime::Handle,
        account: Option<&AccountBridge>,
        keeps_chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // No engine runs behind this window, so closing it ends the app.
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            true
        });
        let account = account.map(|account| {
            let panel = cx.new(|cx| AccountPanel::new(account, Lists::Models, cx));
            // What the person picks there is for whoever starts engines.
            cx.subscribe(&panel, |_, _, picked: &Picked, cx| cx.emit(picked.clone()))
                .detach();
            panel
        });
        let first = match problem {
            Problem::NoFile { own: Some(own), .. } => {
                let bridge = first_model::begin(own.clone(), workers);
                let panel = cx.new(|cx| FirstModelPanel::new(bridge, own, window, cx));
                cx.subscribe(&panel, |_, _, picked: &Picked, cx| cx.emit(picked.clone()))
                    .detach();
                Some(panel)
            }
            _ => None,
        };
        Self {
            folder,
            headline: problem.headline(),
            explanation: explanation(problem, chrome::home().as_deref()).into(),
            first,
            account,
            keeps_chat,
            choices_first: matches!(problem, Problem::NoFile { .. }),
            plan_was_picked: matches!(problem, Problem::SignIn { .. } | Problem::Plan { .. }),
        }
    }

    /// A panel in a box of its own.
    fn boxed(panel: impl IntoElement, palette: Palette) -> Div {
        div()
            .p(space::S5)
            .rounded(size::RADIUS)
            .bg(palette.surf)
            .border_1()
            .border_color(palette.line)
            .child(panel)
    }

    /// The ways to a model: choosing a first one, and signing in with
    /// ChatGPT, with the way back to the setup's model when the plan was
    /// picked and did not start.
    fn choices(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        if self.first.is_none() && self.account.is_none() {
            return None;
        }
        let back = self.plan_was_picked.then(|| {
            h_flex().child(
                Button::new("setup-use-setup")
                    .label("Use the setup's model")
                    .outline()
                    .small()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Picked(Choice::Setup)))),
            )
        });
        Some(
            v_flex()
                .max_w(px(680.0))
                .gap(space::S4)
                .children(self.first.clone().map(|panel| Self::boxed(panel, palette)))
                .children(
                    self.account
                        .clone()
                        .map(|panel| Self::boxed(panel, palette)),
                )
                .children(back),
        )
    }

    fn body(&self, palette: Palette, cx: &Context<Self>) -> impl IntoElement {
        let explanation = div()
            .max_w(px(680.0))
            .typeset(Type::BODY)
            .child(TextView::markdown("explanation", self.explanation.clone()).selectable(true));
        let choices = self.choices(palette, cx);
        let (first, second) = if self.choices_first {
            (
                choices.map(IntoElement::into_any_element),
                Some(explanation.into_any_element()),
            )
        } else {
            (
                Some(explanation.into_any_element()),
                choices.map(IntoElement::into_any_element),
            )
        };
        div()
            .id("setup-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .px(space::S7)
                    .py(space::S7)
                    .gap(space::S5)
                    .child(wordmark(
                        size::WORDMARK_SQUARE_LARGE,
                        palette.brand,
                        palette.text,
                    ))
                    .child(div().typeset(Type::HEADING).child(self.headline))
                    .children(self.keeps_chat.then(|| {
                        div()
                            .max_w(px(680.0))
                            .typeset(Type::BODY)
                            .text_color(palette.ok)
                            .child(KEEPS_CHAT)
                    }))
                    .children(first)
                    .children(second),
            )
    }
}

impl Render for SetupNeeded {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        v_flex()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .typeset(Type::UI)
            .child(
                chrome::title_bar(self.folder.clone(), palette)
                    .on_close_window(|_, _, cx| cx.quit()),
            )
            .child(self.body(palette, cx))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::models::Capped;

    #[test]
    fn a_missing_setup_names_every_file_and_shows_an_example() {
        let problem = Problem::NoFile {
            looked_in: vec![
                PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml"),
                PathBuf::from("/home/dana/.config/acton-ai/config.toml"),
            ],
            unread: None,
            own: None,
        };

        let text = explanation(&problem, Some(Path::new("/home/dana")));

        assert!(text.contains("- `~/.config/acton-ai-desktop/config.toml`\n"));
        assert!(text.contains("- `~/.config/acton-ai/config.toml`\n"));
        assert!(text.contains(setup::EXAMPLE));
        assert!(text.contains("`--scripted`"));
        assert!(!text.contains("did not read"));
    }

    #[test]
    fn a_setup_that_came_with_the_folder_is_named_as_left_unread() {
        let problem = Problem::NoFile {
            looked_in: vec![PathBuf::from(
                "/home/dana/.config/acton-ai-desktop/config.toml",
            )],
            unread: Some(PathBuf::from("/home/dana/code/cloned/acton-ai.toml")),
            own: None,
        };

        let text = explanation(&problem, Some(Path::new("/home/dana")));

        assert!(text.contains("`~/code/cloned/acton-ai.toml`. The app did not read it."));
        assert!(text.contains("copy it to the first file above"));
    }

    #[test]
    fn an_unusable_setup_names_the_file_and_quotes_the_reason() {
        let problem = Problem::Unusable {
            file: PathBuf::from("/home/dana/.config/acton-ai/config.toml"),
            reason: "default provider 'x' not found".to_owned(),
        };

        let text = explanation(&problem, Some(Path::new("/home/dana")));

        assert!(text.contains("`~/.config/acton-ai/config.toml`"));
        assert!(text.contains("> default provider \\'x\\' not found"));
    }

    #[test]
    fn a_cap_the_app_cannot_keep_says_why_and_what_starts_it() {
        let problem = Problem::CapNeedsLedger {
            file: PathBuf::from("/home/dana/.config/acton-ai/config.toml"),
            ledger: PathBuf::from("spend.db"),
            own: Some(PathBuf::from(
                "/home/dana/.config/acton-ai-desktop/config.toml",
            )),
        };

        let text = explanation(&problem, Some(Path::new("/home/dana")));

        assert!(text.starts_with("`~/.config/acton-ai/config.toml` sets a spend cap"));
        assert!(text.contains("`spend.db`"));
        assert!(text.contains("the app's own file, `~/.config/acton-ai-desktop/config.toml`"));
    }

    #[test]
    fn a_plan_nobody_is_signed_in_for_says_what_to_do() {
        let problem = Problem::SignIn {
            model: "gpt-stand-in".to_owned(),
        };

        let text = explanation(&problem, None);

        assert!(text.contains("`gpt\\-stand\\-in` on your ChatGPT plan"));
        assert!(text.contains("Sign in below"));
        assert_eq!(problem.headline(), "Sign in with ChatGPT to go on");
    }

    #[test]
    fn a_plan_that_did_not_start_quotes_the_engine_and_explains_a_cap() {
        let problem = |capped_in| Problem::Plan {
            model: "gpt-stand-in".to_owned(),
            reason: "provider `chatgpt` has no pricing".to_owned(),
            capped_in,
        };
        let home = Some(Path::new("/home/dana"));

        let capped_by = |cap| {
            explanation(
                &problem(Some(Capped {
                    file: PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml"),
                    cap,
                })),
                home,
            )
        };
        let capped = capped_by(PlanCap::Dollars);
        assert!(capped.contains("> provider \\`chatgpt\\` has no pricing"));
        assert!(capped.contains("`~/.config/acton-ai-desktop/config.toml` sets a spend cap"));

        // A cap in tokens says what it covers, and the way to the model.
        let counted = capped_by(PlanCap::Tokens);
        assert!(counted.contains(
            "`~/.config/acton-ai-desktop/config.toml` caps a ChatGPT provider in tokens"
        ));
        assert!(counted.contains("To use `gpt\\-stand\\-in`, name it as a provider in that file"));
        assert!(!counted.contains("spend cap"));

        let free = explanation(&problem(None), home);
        assert!(!free.contains("spend cap"));
        assert!(free.contains("Pick another model below"));
    }
}
