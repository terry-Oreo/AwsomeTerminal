mod app;
mod bridge;
mod browser_state;
mod sparkline;
mod text_input;
mod theme;

use app::MySftpApp;
use bridge::BackendBridge;
use gpui::{Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let bridge = BackendBridge::new()?;
    let bridge_cleanup = Arc::clone(&bridge);

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("MySftp".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                ..Default::default()
            };

            let bridge_win = Arc::clone(&bridge);
            let opening = cx.open_window(options, move |window, cx| {
                cx.new(|cx| MySftpApp::new(bridge_win, window, cx))
            });

            cx.spawn(async move |cx| {
                if let Err(err) = opening.await {
                    eprintln!("failed to open MySftp window: {err}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();

            cx.activate(true);
        });

    bridge_cleanup.unmount_all_sync();
    Ok(())
}
