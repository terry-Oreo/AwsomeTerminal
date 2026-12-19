mod activity;
mod app;
mod bridge;
mod browser_state;
mod sparkline;
mod terminal;
mod text_input;
mod theme;

use gpui::{Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use std::sync::Arc;
use terminal::{Preferences, Workspace};
use tracing_subscriber::EnvFilter;

fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--pty-host") {
        let id = std::env::args().nth(2).unwrap_or_default().parse()?;
        if let Err(e) = terminal::host::main(id) {
            println!("{e}");
        }
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let bridge = Arc::new(std::sync::OnceLock::new());
    let bridge_cleanup = Arc::clone(&bridge);

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            terminal::install_menu(cx);
            let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
            let preferences = Preferences::load();
            let bounds = if preferences.restore {
                terminal::restore::bounds()
                    .filter(|b| {
                        cx.displays().iter().any(|d| {
                            d.bounds()
                                .contains(&gpui::point(b.left() + px(80.), b.top() + px(16.)))
                        })
                    })
                    .unwrap_or(bounds)
            } else {
                bounds
            };
            let options = WindowOptions {
                window_min_size: Some(size(px(960.), px(620.))),
                window_background: preferences.appearance(),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("MySftp · Terminal".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(gpui::point(px(12.), px(12.))),
                }),
                ..Default::default()
            };

            let bridge_win = Arc::clone(&bridge);
            let opening = cx.open_window(options, move |window, cx| {
                cx.new(|cx| Workspace::new(bridge_win, preferences, window, cx))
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

    if let Some(bridge) = bridge_cleanup.get() {
        bridge.unmount_all_sync();
    }
    Ok(())
}
