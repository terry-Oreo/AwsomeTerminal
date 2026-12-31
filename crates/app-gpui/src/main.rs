#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod activity;
mod app;
mod bridge;
mod browser_state;
mod conflicts;
mod debug;
#[cfg(target_os = "macos")]
mod finder;
mod icons;
mod passwords;
mod sparkline;
mod terminal;
mod text_input;
mod theme;

use gpui::{Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use std::sync::Arc;
use terminal::{Preferences, Workspace};

fn debug_flag_enabled() -> bool {
    if std::env::args().skip(1).any(|arg| arg == "--debug") {
        return true;
    }
    let env_val = std::env::var("OREOTERM_DEBUG")
        .or_else(|_| std::env::var("MYSFTP_DEBUG"))
        .ok();
    matches!(
        env_val.as_deref().map(str::trim),
        Some("1") | Some("true") | Some("TRUE") | Some("yes") | Some("YES")
    )
}

#[cfg(target_os = "macos")]
fn install_app_icon() {
    let in_bundle = std::env::current_exe()
        .ok()
        .is_some_and(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS/"));
    if in_bundle {
        return;
    }
    const ICON_PNG: &[u8] = include_bytes!("../../../ui-design/icon/AppIcon-1024x1024.png");
    unsafe {
        use objc2::{class, msg_send, runtime::AnyObject};
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let data: *mut AnyObject = msg_send![
            class!(NSData),
            dataWithBytes: ICON_PNG.as_ptr().cast::<std::ffi::c_void>(),
            length: ICON_PNG.len()
        ];
        if data.is_null() {
            return;
        }
        let alloc: *mut AnyObject = msg_send![class!(NSImage), alloc];
        if alloc.is_null() {
            return;
        }
        let image: *mut AnyObject = msg_send![alloc, initWithData: data];
        if image.is_null() {
            return;
        }
        let _: () = msg_send![app, setApplicationIconImage: image];
        let _: () = msg_send![image, release];
    }
}

fn main() -> anyhow::Result<()> {
    terminal::askpass::run_if_requested()?;
    if std::env::args().nth(1).as_deref() == Some("--pty-host") {
        let id = std::env::args().nth(2).unwrap_or_default().parse()?;
        if let Err(e) = terminal::host::main(id) {
            println!("{e}");
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--mcp") {
        return Ok(terminal::mcp::stdio()?);
    }
    debug::init_tracing();
    let force_debug = debug_flag_enabled();

    let bridge = Arc::new(std::sync::OnceLock::new());
    let bridge_cleanup = Arc::clone(&bridge);

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            let mut notification_clicks = terminal::notifications::install(cx);
            let mut preferences = Preferences::load();
            preferences.language.activate();
            preferences.install_ui_appearance(cx);
            preferences.install_global_hotkey();
            terminal::install_menu(&preferences,cx);
            #[cfg(target_os = "macos")]
            install_app_icon();
            let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
            if force_debug {
                preferences.debug_mode = true;
            }
            tracing::info!(
                target: "app_gpui",
                version = env!("CARGO_PKG_VERSION"),
                debug_mode = preferences.debug_mode,
                "OreoTerm initialized"
            );
            let saved = if preferences.restore { terminal::restore::windows() } else { vec![] };
            let count = saved.len().max(1);
            let mut saved = saved.into_iter();
            let mut openings = Vec::new();
            for _ in 0..count {
                let snapshot = saved.next();
                let frame = snapshot.as_ref().map(|s| s.bounds())
                    .filter(|b| cx.displays().iter().any(|d|
                        d.bounds().contains(&gpui::point(b.left()+px(80.), b.top()+px(16.)))))
                    .unwrap_or(bounds);
                let options = workspace_options(&preferences, frame);
                let bridge_win = Arc::clone(&bridge);
                let prefs = preferences.clone();
                openings.push(cx.open_window(options, move |window, cx| {
                    cx.new(|cx| Workspace::new(bridge_win, prefs, snapshot, window, cx))
                }));
            }
            cx.spawn(async move |cx| {
                let mut opened = false;
                for opening in openings {
                    match opening.await {
                        Ok(_) => opened = true,
                        Err(err) => tracing::error!(target: "app_gpui", "failed to open OreoTerm window: {err}"),
                    }
                }
                if !opened {
                    cx.update(|cx| cx.quit());
                    return;
                }
                // A click can launch OreoTerm before restored PTYs have windows.
                while let Some(id) = notification_clicks.recv().await {
                    cx.update(|cx| terminal::notifications::reveal_session(id, cx));
                }
            }).detach();
            cx.activate(true);
        });

    if let Some(bridge) = bridge_cleanup.get() {
        bridge.unmount_all_sync();
    }
    Ok(())
}

fn workspace_options(preferences: &Preferences, bounds: Bounds<gpui::Pixels>) -> WindowOptions {
    WindowOptions {
        window_min_size: Some(size(px(960.), px(620.))),
        window_background: preferences.appearance(),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("OreoTerm · Terminal".into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: Some(gpui::point(px(14.), px(12.))),
        }),
        ..Default::default()
    }
}
