//! Acton AI for the desktop.
//!
//! The binary is wiring only: it starts the workers, sets the engine going
//! on them, and opens a window on GPUI's main thread without waiting for it.

use anyhow::Context as _;
use gpui_kit::component::TitleBar;
use gpui_kit::{AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};

use acton_ai_desktop::engine::{self, Source};
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::setup;
use acton_ai_desktop::theme;
use acton_ai_desktop::ui::{self, Shell};

/// The argument that starts the app on its built-in scripted model.
const SCRIPTED: &str = "--scripted";

/// The scripted model if it was asked for, and otherwise the setup files of
/// this machine.
fn source(mut arguments: impl Iterator<Item = String>) -> Source {
    if arguments.any(|argument| argument == SCRIPTED) {
        Source::Script(Pace::DEMO)
    } else {
        Source::Files(setup::candidates_here())
    }
}

fn main() -> anyhow::Result<()> {
    // The engine and its actors run on these workers. GPUI keeps the main
    // thread for itself. The engine sets up logging when it starts: on Linux
    // it writes to the journal under the app's name.
    let workers = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("acton-ai-worker")
        .build()
        .context("the workers did not start")?;
    let opening = engine::begin(source(std::env::args().skip(1)), workers.handle());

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
                cx.new(|cx| Shell::new(opening, window, cx))
            })
            .detach_and_log_err(cx);
        });

    // The window has stopped the engine by now, or was closed while the
    // engine was still starting. Either way nothing is left to wait for, and
    // a worker stuck in a lookup for a server that does not answer must not
    // keep a closed app alive.
    workers.shutdown_background();
    Ok(())
}
