//! The window shown when no model could be started.
//!
//! The app still opens. It says what is wrong, where it looked, and what to
//! put there, so the person can fix it without reading a manual.

use gpui_kit::component::text::TextView;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, Window, div, px};

use super::chrome;
use super::format;
use super::wordmark::wordmark;
use crate::setup::{self, Problem};
use crate::theme::{self, Palette, Type, Typeset as _, size, space};

/// What the window says about a problem, as Markdown. The file names and the
/// example are code, so they can be selected and copied exactly.
fn explanation(problem: &Problem, home: Option<&std::path::Path>) -> String {
    let file = |file: &std::path::Path| format!("`{}`", format::folder(file, home));
    match problem {
        Problem::NoFile { looked_in, unread } => {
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
                 A file like this one is enough:\n\n\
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
}

impl SetupNeeded {
    /// Builds the window for a problem.
    pub fn new(problem: &Problem, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Nothing runs behind this window, so closing it ends the app.
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            true
        });
        Self {
            folder: chrome::folder_here(),
            headline: problem.headline(),
            explanation: explanation(problem, chrome::home().as_deref()).into(),
        }
    }

    fn body(&self, palette: Palette) -> Div {
        v_flex()
            .flex_1()
            .min_h_0()
            .px(space::S7)
            .py(space::S7)
            .gap(space::S5)
            .child(wordmark(
                size::WORDMARK_SQUARE_LARGE,
                palette.brand,
                palette.text,
            ))
            .child(div().typeset(Type::HEADING).child(self.headline))
            .child(div().max_w(px(680.0)).typeset(Type::BODY).child(
                TextView::markdown("explanation", self.explanation.clone()).selectable(true),
            ))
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
            .child(self.body(palette))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    #[test]
    fn a_missing_setup_names_every_file_and_shows_an_example() {
        let problem = Problem::NoFile {
            looked_in: vec![
                PathBuf::from("/home/dana/.config/acton-ai-desktop/config.toml"),
                PathBuf::from("/home/dana/.config/acton-ai/config.toml"),
            ],
            unread: None,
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
}
