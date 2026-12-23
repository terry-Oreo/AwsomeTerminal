//! Notification tags follow a PTY across tab reordering, window moves and restoration.
use super::{Action, Workspace};
use gpui::{App, SystemNotification, SystemNotificationAction, SystemNotificationResponse, Window};
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

const PREFIX: &str = "oreoterm.command.";
const SHOW: &str = "show";

fn target(response: &SystemNotificationResponse) -> Option<Uuid> {
    match response.action_id.as_deref() {
        None | Some(SHOW) => response.tag.strip_prefix(PREFIX)?.parse().ok(),
        _ => None,
    }
}

pub(crate) fn install(cx: &App) -> mpsc::UnboundedReceiver<Uuid> {
    let (clicks, receiver) = mpsc::unbounded_channel();
    cx.set_app_identity("local.oreoterm.app", "OreoTerm");
    cx.on_system_notification_response(move |response, cx| {
        if let Some(id) = target(&response) {
            cx.dismiss_system_notification(&response.tag).detach();
            let _ = clicks.send(id);
        }
    });
    receiver
}

pub(super) fn command_finished(
    id: Uuid,
    tab: usize,
    pane: usize,
    code: i32,
    duration: Duration,
    cx: &mut App,
) {
    let seconds = duration.as_secs();
    tracing::info!(target: "app_gpui::terminal", exit_code = code, seconds, "command finished");
    // macOS can retain a main window after the app resigns key focus. Check
    // every window, including Settings, instead of only the command's pane.
    if cx.windows().into_iter().any(|handle| {
        handle
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(true)
    }) {
        return;
    }
    cx.show_system_notification(completion(id, tab, pane, code, seconds));
}

fn completion(id: Uuid, tab: usize, pane: usize, code: i32, seconds: u64) -> SystemNotification {
    // Avoid exposing shell arguments in Notification Center or on the lock screen.
    let tab = tab + 1;
    let pane = pane + 1;
    SystemNotification {
        tag: format!("{PREFIX}{id}").into(),
        title: tf!("命令已完成 · {seconds} 秒", "Command finished · {seconds}s").into(),
        body: tf!(
            "标签 {tab} · 分屏 {pane} · 退出码 {code}",
            "Tab {tab} · Pane {pane} · Exit code {code}"
        )
        .into(),
        actions: vec![SystemNotificationAction {
            id: SHOW.into(),
            label: tf!("显示", "Show").into(),
        }],
    }
}

pub(crate) fn reveal_session(id: Uuid, cx: &mut App) -> bool {
    for handle in cx.windows() {
        let Some(workspace) = handle.downcast::<Workspace>() else {
            continue;
        };
        let found = workspace.update(cx, |s, w, cx| {
            let Some((tab, pane)) = s.session_position(id) else {
                return false;
            };
            s.show_files = false;
            s.operations = None;
            s.hovered_link = None;
            s.tabs[tab].active = pane;
            s.action(Action::Select(tab), w, cx);
            raise_window(w);
            true
        });
        if matches!(found, Ok(true)) {
            return true;
        }
    }
    false
}

fn raise_window(window: &Window) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        unsafe extern "C" {
            fn oreo_reveal_workspace(view: *mut std::ffi::c_void);
        }
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(handle) = handle.as_raw()
        {
            // The live NSView is borrowed only for this call on the UI thread.
            unsafe { oreo_reveal_workspace(handle.ns_view.as_ptr()) };
            return;
        }
    }
    window.activate_window();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_and_show_button_point_to_the_same_session_after_a_move() {
        let id = Uuid::new_v4();
        let first = completion(id, 4, 2, 0, 7);
        let moved = completion(id, 0, 0, 1, 11);
        assert_eq!(first.tag, moved.tag);
        assert_ne!(first.tag, completion(Uuid::new_v4(), 4, 2, 0, 7).tag);
        for action_id in [None, Some(first.actions[0].id.clone())] {
            assert_eq!(
                target(&SystemNotificationResponse {
                    tag: first.tag.clone(),
                    action_id
                }),
                Some(id)
            );
        }
    }

    #[test]
    fn unrelated_or_malformed_notifications_do_not_select_a_tab() {
        let id = Uuid::new_v4();
        for (tag, action_id) in [
            (format!("other.{id}"), None),
            (format!("{PREFIX}1"), None),
            (format!("{PREFIX}{id}"), Some("dismiss".into())),
        ] {
            assert_eq!(
                target(&SystemNotificationResponse {
                    tag: tag.into(),
                    action_id
                }),
                None
            );
        }
    }
}
