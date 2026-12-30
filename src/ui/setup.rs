//! The window shown when no model could be started.
//!
//! The app still opens. It says what is wrong, where it looked, and what to
//! put there, so the person can fix it without reading a manual.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, EventEmitter, SharedString, Window, div, px};

use super::account::{AccountPanel, Lists, Picked};
use super::chrome;
use super::first_model::FirstModelPanel;
use super::reveal::Reveal;
use super::wordmark::wordmark;
use super::{format, scrolls, transcript};
use super::{in_the_way, others};
use crate::account::{AccountBridge, Choice};
use crate::first_model;
use crate::library::Listed;
use crate::open_chats::OpenId;
use crate::setup::{self, Problem};
use crate::theme::{self, Palette, Type, Typeset as _, size, space};
use crate::trust::Folder;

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
                 Save it, then press **Try again** below. To look around without a model, start \
                 the app with `--scripted`.",
                setup::EXAMPLE
            )
        }
        Problem::Unusable { file: path, reason } => format!(
            "The app read {} and could not start a model from it:\n\n\
             {}\n\n\
             Correct the file and save it, then press **Try again** below. To look around \
             without a model, start the app with `--scripted`.",
            file(path),
            quoted(reason)
        ),
        Problem::NoPrice {
            file: path,
            tables,
            on_plan,
        } => without_prices(&file(path), tables, *on_plan),
        Problem::Engine { reason } => format!(
            "The engine behind the window did not start:\n\n\
             {}\n\n\
             Press **Try again** below. If it happens again, the engine's log says more: on \
             Linux it is in the journal under `acton-ai-desktop`.",
            quoted(reason)
        ),
        Problem::SignIn { model } => format!(
            "The app is set to answer with {} on your ChatGPT plan, and nobody is signed in \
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
            let cap = capped_in.as_deref().map_or_else(String::new, |capped| {
                format!(
                    "{} sets a spend cap, and the cap stays in force when your plan answers. A \
                     cap counts dollars and the plan has no prices, so the engine refuses a cap \
                     it could not keep. That file is where to cap the ChatGPT sign-in in tokens \
                     as well, with `chatgpt_tokens` under `[budget]`, to say that requests \
                     without a price are all right, or to remove the cap.\n\n",
                    file(capped)
                )
            });
            format!(
                "The app could not start {} on your ChatGPT plan:\n\n\
                 {}\n\n\
                 {cap}\
                 Pick another model below, or go back to the model your setup file names.",
                format::plain(model),
                quoted(reason)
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
                 with a cap and a ledger of its own. Then press **Try again** below.\n\n\
                 To look around without a model, start the app with `--scripted`.",
                file(path),
                file(ledger),
            )
        }
    }
}

/// Why a cap in dollars in the setup `file` does not start, and what to
/// write there: the prices in `tables`, and a cap in tokens for a model
/// that is on a ChatGPT plan.
fn without_prices(file: &str, tables: &[String], on_plan: bool) -> String {
    let mut parts = vec![format!(
        "{file} sets a spend cap in dollars, and not every model in it has a price. The cap \
         could not count what those models cost, so the app has not started a model."
    )];
    if !tables.is_empty() {
        let prices: Vec<String> = tables
            .iter()
            .map(|table| format!("{table}\ninput_per_mtok = ...\noutput_per_mtok = ...\n"))
            .collect();
        parts.push(format!(
            "Add these lines to the file, with the price of a million tokens in dollars in the \
             place of the dots. A model that costs nothing has `0.0` for both.\n\n\
             ```toml\n{}```",
            prices.join("\n")
        ));
    }
    if on_plan {
        parts.push(
            "A model on your ChatGPT plan has no price to give. Cap the sign-in in tokens, with \
             `chatgpt_tokens` and a number under `[budget]`."
                .to_owned(),
        );
    }
    parts.push(if tables.is_empty() {
        "Or leave what has no price out of the cap, with `allow_unpriced = true` under `[budget]`."
            .to_owned()
    } else {
        "There are two other ways. Cap the provider in tokens, with its name and a number under \
         `[budget.provider_tokens]`. Or leave what has no price out of the cap, with \
         `allow_unpriced = true` under `[budget]`."
            .to_owned()
    });
    parts.push("Save the file, then press **Try again** below.".to_owned());
    parts.join("\n\n")
}

/// What the engine said, as a quote in Markdown, however many lines it has.
fn quoted(reason: &str) -> String {
    let lines: Vec<String> = reason
        .lines()
        .map(|line| format!("> {}", format::plain(line)))
        .collect();
    lines.join("\n")
}

/// What came before a start that failed.
#[derive(Clone, Debug, Default)]
pub struct Before {
    /// A chat waits for a model: the one it was handed to did not start.
    pub keeps_chat: bool,
    /// The start was one more try of the one before it.
    pub tried_again: bool,
    /// The chats that are open in other folders.
    pub others: Vec<Elsewhere>,
}

/// A chat that is open in another folder.
#[derive(Clone, Debug)]
pub struct Elsewhere {
    /// Which opening of it that is.
    pub id: OpenId,
    /// What the list calls it.
    pub name: String,
    /// It, as the list has it.
    pub listed: Option<Listed>,
    /// The folder it works in.
    pub folder: Folder,
}

/// The person goes to a chat that is open in another folder.
#[derive(Clone, Debug)]
pub struct GoneTo(pub Elsewhere);

/// The person closes the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Closed;

/// The person has changed something and wants the same start once more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TryAgain;

/// Whether one more try can come out differently. Where nobody is signed in
/// it can't: signing in and picking a model is the way on.
const fn can_try_again(problem: &Problem) -> bool {
    !matches!(problem, Problem::SignIn { .. })
}

/// What stands beside the buttons after one more try.
const STILL: &str = "Tried again. This is what is wrong now.";

/// The window shown in place of the chat when no model could be started.
pub struct SetupNeeded {
    folder: SharedString,
    headline: &'static str,
    explanation: SharedString,
    /// Where the person chooses a first model, when nothing is set up and
    /// the app has a place for a file of its own.
    first: Option<Entity<FirstModelPanel>>,
    /// Where the page is scrolled to.
    reveal: Rc<Reveal>,
    /// Where the person signs in with ChatGPT and picks a model, which is
    /// a way out of every problem this window shows.
    account: Option<Entity<AccountPanel>>,
    before: Before,
    /// Whether the way to one of the open chats came to nothing.
    did_not_go: bool,
    /// The file to change, where one stands in the way.
    file: Option<PathBuf>,
    /// Whether to offer one more try.
    tries_again: bool,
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
impl EventEmitter<TryAgain> for SetupNeeded {}
impl EventEmitter<GoneTo> for SetupNeeded {}
impl EventEmitter<Closed> for SetupNeeded {}

impl SetupNeeded {
    /// Builds the window for a problem. Its title names `folder`, as the
    /// window of a chat does. What there is to choose a first model from is
    /// found out on the workers.
    pub fn new(
        folder: SharedString,
        problem: &Problem,
        workers: &tokio::runtime::Handle,
        account: Option<&AccountBridge>,
        before: Before,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let account = account.map(|account| {
            let panel = cx.new(|cx| {
                let panel = AccountPanel::new(account, Lists::Models, cx);
                // Opening the file is what helps where one is in the way.
                if problem.file().is_some() {
                    panel.stepping_back()
                } else {
                    panel
                }
            });
            // What the person picks there is for whoever starts engines.
            cx.subscribe(&panel, |_, _, picked: &Picked, cx| cx.emit(picked.clone()))
                .detach();
            panel
        });
        let reveal = Rc::new(Reveal::default());
        let first = match problem {
            Problem::NoFile { own: Some(own), .. } => {
                let bridge = first_model::begin(own.clone(), workers);
                let scrolls = Rc::clone(&reveal);
                let panel = cx.new(|cx| FirstModelPanel::new(bridge, own, scrolls, window, cx));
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
            reveal,
            account,
            before,
            did_not_go: false,
            file: problem.file().map(Path::to_path_buf),
            tries_again: can_try_again(problem),
            choices_first: matches!(problem, Problem::NoFile { .. }),
            plan_was_picked: matches!(problem, Problem::SignIn { .. } | Problem::Plan { .. }),
        }
    }

    /// The chat the person went to is not open any more. `others` are.
    pub(super) fn did_not_go(&mut self, others: Vec<Elsewhere>, cx: &mut Context<Self>) {
        self.before.others = others;
        self.did_not_go = true;
        cx.notify();
    }

    /// The ways to the chats that are open in other folders.
    fn others(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        if self.before.others.is_empty() && !self.did_not_go {
            return None;
        }
        let home = chrome::home();
        let others = self.before.others.iter().enumerate().map(|(nth, other)| {
            let folder = in_the_way::folder(&other.folder, home.as_deref());
            let to = other.clone();
            Button::new(("setup-other", nth))
                .label(format!(
                    "Go to {}",
                    others::named(&other.name, Some(&folder))
                ))
                .outline()
                .small()
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(GoneTo(to.clone()))))
        });
        let says = if self.did_not_go {
            "That chat could not be opened."
        } else {
            "Your chats in other folders go on."
        };
        Some(
            v_flex()
                .max_w(px(680.0))
                .items_start()
                .gap(space::S3)
                .child(
                    div()
                        .typeset(Type::BODY)
                        .text_color(palette.mute)
                        .child(says),
                )
                .children(others),
        )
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

    /// The ways on that stay in sight however long the explanation is: the
    /// file, and one more try. The file comes first where there is one,
    /// because nothing changes until it does.
    fn ways_on(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        if self.file.is_none() && !self.tries_again {
            return None;
        }
        let file_buttons = self.file.clone().map(|file| {
            let shown = file.clone();
            [
                Button::new("setup-open-file")
                    .label("Open the file")
                    .primary()
                    .small()
                    .on_click(move |_, _, cx| cx.open_with_system(&file)),
                Button::new("setup-show-file")
                    .label("Show in its folder")
                    .outline()
                    .small()
                    .on_click(move |_, _, cx| cx.reveal_path(&shown)),
            ]
        });
        let again = self.tries_again.then(|| {
            Button::new("setup-try-again")
                .label("Try again")
                .outline()
                .small()
                .on_click(cx.listener(|_, _, _, cx| cx.emit(TryAgain)))
        });
        Some(
            h_flex()
                .flex_none()
                .flex_wrap()
                .gap(space::S3)
                .px(space::S7)
                .py(space::S4)
                .border_t_1()
                .border_color(palette.line)
                .children(file_buttons.into_iter().flatten())
                .children(again)
                .children(self.before.tried_again.then(|| {
                    div()
                        .typeset(Type::SMALL)
                        .text_color(palette.warn)
                        .child(STILL)
                })),
        )
    }

    fn body(&self, palette: Palette, cx: &Context<Self>) -> impl IntoElement {
        let explanation = div()
            .max_w(px(680.0))
            .typeset(Type::BODY)
            .child(transcript::text(
                "explanation",
                self.explanation.clone(),
                false,
                palette,
            ));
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
        scrolls::within(
            div().flex_1().min_h_0(),
            self.reveal.scrolled(),
            div().id("setup-body").child(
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
                    .children(self.before.keeps_chat.then(|| {
                        div()
                            .max_w(px(680.0))
                            .typeset(Type::BODY)
                            .text_color(palette.ok)
                            .child(KEEPS_CHAT)
                    }))
                    .children(self.others(palette, cx))
                    .children(first)
                    .children(second),
            ),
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
                    .on_close_window(cx.listener(|_, _, _, cx| cx.emit(Closed))),
            )
            .child(self.body(palette, cx))
            .children(self.ways_on(palette, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_cap_without_prices_says_what_to_write_in_the_file() {
        let file = PathBuf::from("/home/dana/.config/acton-ai/config.toml");
        let problem = Problem::NoPrice {
            file: file.clone(),
            tables: vec!["[providers.far.pricing]".to_owned()],
            on_plan: false,
        };

        let text = explanation(&problem, Some(Path::new("/home/dana")));

        assert!(text.starts_with("`~/.config/acton-ai/config.toml` sets a spend cap in dollars"));
        assert!(text.contains("[providers.far.pricing]\ninput_per_mtok = ...\n"));
        assert!(text.contains("`allow_unpriced = true` under `[budget]`"));
        assert!(!text.contains("chatgpt_tokens"));
        assert_eq!(problem.file(), Some(file.as_path()));

        // There is no price to write for a plan, only another cap.
        let on_plan = Problem::NoPrice {
            file,
            tables: Vec::new(),
            on_plan: true,
        };
        let text = explanation(&on_plan, None);
        assert!(text.contains("`chatgpt_tokens` and a number under `[budget]`"));
        assert!(!text.contains("```"));
    }

    #[test]
    fn a_file_that_can_be_corrected_is_tried_again_and_a_missing_sign_in_is_not() {
        let unusable = Problem::Unusable {
            file: PathBuf::from("config.toml"),
            reason: "bad".to_owned(),
        };
        assert!(can_try_again(&unusable));
        assert!(explanation(&unusable, None).contains("**Try again**"));
        let engine = Problem::Engine {
            reason: "bad".to_owned(),
        };
        assert!(can_try_again(&engine));
        assert_eq!(engine.file(), None);
        let signed_out = Problem::SignIn {
            model: "gpt-stand-in".to_owned(),
        };
        assert!(!can_try_again(&signed_out));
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

        assert!(text.contains("with gpt\\-stand\\-in on your ChatGPT plan"));
        assert!(text.contains("Sign in below"));
        assert_eq!(problem.headline(), "Sign in with ChatGPT to go on");
    }

    #[test]
    fn a_plan_that_did_not_start_quotes_the_engine_and_explains_a_cap() {
        let problem = |capped_in| Problem::Plan {
            model: "gpt-stand-in".to_owned(),
            reason: "provider `chatgpt` has no pricing\n\nchatgpt_tokens = 1".to_owned(),
            capped_in,
        };
        let home = Some(Path::new("/home/dana"));

        let file = PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml");
        let capped = explanation(&problem(Some(file)), home);
        assert!(capped.contains("> provider \\`chatgpt\\` has no pricing\n> \n> chatgpt"));
        assert!(capped.contains("`~/.config/acton-ai-desktop/config.toml` sets a spend cap"));
        assert!(capped.contains("`chatgpt_tokens` under `[budget]`"));

        let free = explanation(&problem(None), home);
        assert!(!free.contains("spend cap"));
        assert!(free.contains("Pick another model below"));
    }
}
