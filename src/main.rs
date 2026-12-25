//! Acton AI for the desktop.
//!
//! `main` only wires things together: it starts the engine and its actors,
//! opens the window on the other end of the bridge, and leaves. Everything
//! that decides something lives in an actor or in the pure state machine the
//! session actor owns.

use std::path::PathBuf;

use anyhow::Context as _;
use gpui_kit::component::TitleBar;
use gpui_kit::{
    AppContext as _, Bounds, SharedString, TaskExt as _, WindowBounds, WindowOptions, px, size,
};

use acton_ai_desktop::engine::{Engine, Shutdown};
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::theme;
use acton_ai_desktop::ui::{self, ChatWindow};

/// The folder the app was started in, as a person writes it.
fn folder() -> SharedString {
    let here = std::env::current_dir().unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    ui::folder(&here, home.as_deref()).into()
}

fn main() -> anyhow::Result<()> {
    // The engine sets up logging when it starts: on Linux it writes to the
    // journal under the app's name.
    // The engine and its actors run on these workers. GPUI keeps the main
    // thread for itself.
    let workers = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("acton-ai-worker")
        .build()
        .context("the workers did not start")?;
    let (engine, bridge) = workers.block_on(Engine::launch(Pace::DEMO))?;
    let shutdown = Shutdown::new(engine, workers.handle().clone());
    let folder = folder();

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
                cx.new(|cx| ChatWindow::new(bridge, shutdown, folder, window, cx))
            })
            .detach_and_log_err(cx);
        });

    Ok(())
}
