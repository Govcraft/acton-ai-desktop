//! Acton AI for the desktop.
//!
//! The binary is wiring only: it starts the workers, sets the engine going
//! on them, and opens a window on GPUI's main thread without waiting for it.

use anyhow::Context as _;
use gpui_kit::component::TitleBar;
use gpui_kit::{AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};

use std::path::PathBuf;

use acton_ai_desktop::account::{self, AccountBridge, choice};
use acton_ai_desktop::engine::{self, Background, Source};
use acton_ai_desktop::instructions;
use acton_ai_desktop::library;
use acton_ai_desktop::memory;
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::setup;
use acton_ai_desktop::spent;
use acton_ai_desktop::theme;
use acton_ai_desktop::ui::{self, Shell, Start};

/// The argument that starts the app on its built-in scripted model.
const SCRIPTED: &str = "--scripted";

/// The argument that names the folder the model's tools work in.
const WORKSPACE: &str = "--workspace";

/// What the command line asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Asked {
    /// The built-in scripted model instead of the setup files.
    scripted: bool,
    /// The folder for the model's tools.
    workspace: Option<PathBuf>,
}

/// Reads the command line: `--scripted`, and `--workspace DIR` or
/// `--workspace=DIR`. Anything else is left alone.
fn asked(mut arguments: impl Iterator<Item = String>) -> Asked {
    let mut asked = Asked::default();
    while let Some(argument) = arguments.next() {
        if argument == SCRIPTED {
            asked.scripted = true;
        } else if argument == WORKSPACE {
            asked.workspace = arguments.next().map(PathBuf::from);
        } else if let Some(folder) = argument
            .strip_prefix(WORKSPACE)
            .and_then(|rest| rest.strip_prefix('='))
        {
            asked.workspace = Some(PathBuf::from(folder));
        }
    }
    asked
}

/// The scripted model if it was asked for. Otherwise what the person last
/// picked to answer with, and how much to reason: a provider of this
/// machine's setup files, or one of the models of their ChatGPT plan. With
/// it goes the `background` this run gives a model.
fn source(account: Option<&AccountBridge>, background: Background) -> Source {
    account.map_or(Source::Script(Pace::DEMO), |account| {
        let remembered =
            choice::file_here().map_or_else(Default::default, |file| choice::read(&file));
        Source::Picked {
            files: setup::candidates_here(),
            answer_with: remembered.choice,
            effort: remembered.effort,
            account: account.plan.clone(),
            background,
        }
    })
}

fn main() -> anyhow::Result<()> {
    // Must come first. The sandbox runs each tool call in a copy of this
    // program: when this is such a copy it does the one call and exits here,
    // and never opens a window.
    acton_ai::tools::sandbox::process::runner::run_if_sandbox_child();

    let asked = asked(std::env::args().skip(1));
    // The engine and its actors run on these workers. GPUI keeps the main
    // thread for itself. The engine sets up logging when it starts: on Linux
    // it writes to the journal under the app's name.
    let workers = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("acton-ai-worker")
        .build()
        .context("the workers did not start")?;
    // The ChatGPT sign-in lives as long as the app, beside whichever engine
    // is running. The scripted model reads no file and signs in nowhere.
    let (account, closing) = if asked.scripted {
        (None, None)
    } else {
        let (account, closing) = account::begin(account::Setup::here(), workers.handle());
        (Some(account), Some(closing))
    };
    // The saved chats live as long as the app too. Only the person's own
    // run on a real model keeps them in their data folder.
    let place = library::place::place_here(asked.scripted);
    // What the person answers about a project's files is kept beside them.
    let steering = instructions::wanted(&place, dirs::home_dir().as_deref());
    // What is remembered about projects is the command's too: the person's
    // own run finds it where the command keeps it.
    let remembered = memory::wanted(
        library::place::facts_here(asked.scripted),
        setup::of_the_command,
    );
    let (library, chats_closing) = library::begin(place, workers.handle());
    // So does the count against the setup's caps: each engine goes on
    // from where the one before it stopped, until the app closes.
    let (spent, spent_closing) = spent::begin(workers.handle());
    let start = Start {
        source: source(
            account.as_ref(),
            Background {
                instructions: steering,
                memory: remembered,
            },
        ),
        folder: engine::folder_here(asked.workspace.as_deref()),
        workers: workers.handle().clone(),
        account,
        library,
        spent,
    };
    let opening = engine::begin(
        start.source.clone(),
        start.folder.clone(),
        workers.handle(),
        Some(&start.library.shelf),
        Some(&start.spent),
    );

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::install(cx);
            ui::init(cx);

            let bounds = Bounds::centered(None, size(px(1200.0), px(780.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(880.0), px(520.0))),
                app_id: Some(env!("CARGO_PKG_NAME").to_owned()),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Shell::new(opening, start, window, cx))
            })
            .detach_and_log_err(cx);
        });

    // The sign-in's actors stop now that nothing can ask them anything.
    if let Some(closing) = closing {
        workers.block_on(closing.close());
    }
    // The window stopped the engine before it closed, and the engine handed
    // over every turn that ended. The saved chats put those away and stop.
    workers.block_on(chats_closing.close());
    // No engine is left to ask for the count or to add to it.
    workers.block_on(spent_closing.close());
    // The window has stopped the engine by now, or was closed while the
    // engine was still starting. Either way nothing is left to wait for, and
    // a worker stuck in a lookup for a server that does not answer must not
    // keep a closed app alive.
    workers.shutdown_background();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(arguments: &[&str]) -> Asked {
        asked(arguments.iter().map(|argument| (*argument).to_owned()))
    }

    #[test]
    fn nothing_asked_means_the_setup_files_and_the_folder_the_app_started_in() {
        assert_eq!(line(&[]), Asked::default());
    }

    #[test]
    fn the_folder_can_be_named_either_way() {
        let named = Asked {
            scripted: false,
            workspace: Some(PathBuf::from("/work/project")),
        };

        assert_eq!(line(&["--workspace", "/work/project"]), named);
        assert_eq!(line(&["--workspace=/work/project"]), named);
    }

    #[test]
    fn the_scripted_model_and_a_folder_go_together() {
        assert_eq!(
            line(&["--workspace", "/work", "--scripted"]),
            Asked {
                scripted: true,
                workspace: Some(PathBuf::from("/work")),
            }
        );
    }

    #[test]
    fn a_folder_argument_with_no_folder_names_none() {
        assert_eq!(line(&["--workspace"]), Asked::default());
    }
}
