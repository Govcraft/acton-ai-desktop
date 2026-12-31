//! Acton AI for the desktop.
//!
//! The binary is wiring only: it starts the workers, sets the engine going
//! on them, and opens a window on GPUI's main thread without waiting for it.

// Windows opens a console beside any other kind of program. A debug build
// keeps it, for what is written there.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use anyhow::Context as _;
use gpui_kit::component::TitleBar;
use gpui_kit::{AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};

use std::io::Write as _;
use std::process::ExitCode;

use acton_ai_desktop::account::{self, AccountBridge, choice};
use acton_ai_desktop::agents;
use acton_ai_desktop::console;
use acton_ai_desktop::engine::{self, Background, Source};
use acton_ai_desktop::engines;
use acton_ai_desktop::instructions;
use acton_ai_desktop::library;
use acton_ai_desktop::memory;
use acton_ai_desktop::options::{self, Asked};
use acton_ai_desktop::program_end::ProgramEnd;
use acton_ai_desktop::projects;
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::setup;
use acton_ai_desktop::skills;
use acton_ai_desktop::spent;
use acton_ai_desktop::their_path;
use acton_ai_desktop::theme;
use acton_ai_desktop::ui::{self, Shell, Start};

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
            background: Box::new(background),
        }
    })
}

/// How a program ends that was started with an option it does not have.
const WRONG_USAGE: u8 = 2;

fn main() -> anyhow::Result<ExitCode> {
    // Must come first. The sandbox runs each tool call in a copy of this
    // program: when this is such a copy it does the one call and exits here,
    // and never opens a window.
    acton_ai::tools::sandbox::process::runner::run_if_sandbox_child();

    let asked = match options::read(std::env::args_os().skip(1)) {
        Ok(Asked::Open(options)) => options,
        Ok(Asked::Print(text)) => {
            console::attach();
            writeln!(std::io::stdout(), "{text}").context("nothing could be printed")?;
            return Ok(ExitCode::SUCCESS);
        }
        Err(refused) => {
            console::attach();
            writeln!(std::io::stderr(), "{refused}").context("nothing could be printed")?;
            return Ok(ExitCode::from(WRONG_USAGE));
        }
    };
    // Before anything is started, since what is started finds commands by it.
    //
    // SAFETY: this is the only thread. The first others are the workers below.
    unsafe { their_path::take_over() };
    // The engine and its actors run on these workers. GPUI keeps the main
    // thread for itself. The engine sets up logging when it starts: on Linux
    // it writes to the journal under the app's name.
    let workers = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("acton-ai-worker")
        .build()
        .context("the workers did not start")?;
    // From here on a signal closes the app in order, as its window does.
    let end = ProgramEnd::default();
    end.listen(workers.handle());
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
    // What the person answers about a project's files counts in the command
    // too: the person's own run keeps it where the command does.
    let steering = instructions::wanted(
        library::place::answers_here(asked.scripted),
        dirs::home_dir().as_deref(),
    );
    // So does what they answer about a project's skills.
    let skills = skills::wanted(
        library::place::answers_here(asked.scripted),
        dirs::home_dir().as_deref(),
    );
    // And what they answer about a project's agents.
    let agents = agents::wanted(
        library::place::answers_here(asked.scripted),
        dirs::home_dir().as_deref(),
    );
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
                skills,
                agents,
                projects: dirs::home_dir().as_deref().map(projects::folder_in),
                tasks: library::place::tasks_here(asked.scripted),
            },
        ),
        folder: engine::folder_here(asked.workspace.as_deref()),
        workers: workers.handle().clone(),
        account,
        library,
        spent,
        end: end.clone(),
    };
    let opening = engines::begin(
        start.first(),
        None,
        workers.handle(),
        Some(start.spent.clone()),
    );

    let at_quit = workers.handle().clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::install(cx);
            ui::init(cx);
            // The window has closed its chat by now, unless the desktop went
            // away under it. Then the chat is still open and is saved here,
            // because on macOS nothing after `run` is reached.
            cx.on_app_quit(move |_| {
                at_quit.block_on(end.save_all());
                std::future::ready(())
            })
            .detach();
            cx.set_app_identity(env!("CARGO_PKG_NAME"), ui::APP_NAME);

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
    Ok(ExitCode::SUCCESS)
}
