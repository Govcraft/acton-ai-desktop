//! Acton AI for the desktop.
//!
//! The binary is wiring only: it finds the model's setup, starts the workers
//! and the engine, and opens a window on GPUI's main thread.

use anyhow::Context as _;
use gpui_kit::component::TitleBar;
use gpui_kit::{AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};

use acton_ai_desktop::engine::{self, Opened, Shutdown};
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::setup::{self, Problem};
use acton_ai_desktop::theme;
use acton_ai_desktop::ui::{self, ChatWindow, SetupNeeded};

/// The argument that starts the app on its built-in scripted model.
const SCRIPTED: &str = "--scripted";

/// Starts the engine on the scripted model if asked to, and otherwise on
/// the model of the first setup file that exists.
async fn open(scripted: bool) -> anyhow::Result<Result<Opened, Problem>> {
    if scripted {
        return engine::open_scripted(Pace::DEMO).await.map(Ok);
    }
    match setup::read(&setup::candidates_here()) {
        Ok(setup) => Ok(engine::open(setup).await),
        Err(problem) => Ok(Err(problem)),
    }
}

fn main() -> anyhow::Result<()> {
    let scripted = std::env::args()
        .skip(1)
        .any(|argument| argument == SCRIPTED);

    // The engine and its actors run on these workers. GPUI keeps the main
    // thread for itself. The engine sets up logging when it starts: on Linux
    // it writes to the journal under the app's name.
    let workers = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("acton-ai-worker")
        .build()
        .context("the workers did not start")?;
    let opened = workers.block_on(open(scripted))?;
    let handle = workers.handle().clone();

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
            match opened {
                Ok(Opened {
                    engine,
                    bridge,
                    using,
                }) => {
                    let shutdown = Shutdown::new(engine, handle);
                    gpui_kit::open_window(options, cx, move |window, cx| {
                        cx.new(|cx| ChatWindow::new(bridge, shutdown, &using, window, cx))
                    })
                    .detach_and_log_err(cx);
                }
                Err(problem) => {
                    gpui_kit::open_window(options, cx, move |window, cx| {
                        cx.new(|cx| SetupNeeded::new(&problem, window, cx))
                    })
                    .detach_and_log_err(cx);
                }
            }
        });

    Ok(())
}
