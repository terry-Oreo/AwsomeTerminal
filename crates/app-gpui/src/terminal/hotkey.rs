//! System shortcut for the most recently active workspace. The registration
//! lives at app scope, independently of which workspace owns Settings.
use super::Preferences;
use gpui::Window;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn oreo_global_hotkey(choice: u32) -> i32;
    fn oreo_record_hotkey(view: *mut std::ffi::c_void, capture: extern "C" fn(u32) -> bool);
    fn oreo_workspace_window(view: *mut std::ffi::c_void);
}

// Keep the working global registration in place during recording. Dropping
// the receiver on cancel/blur makes Carbon resume normal dispatch immediately.
#[cfg(target_os = "macos")]
pub(super) fn capture(window: &Window) -> Option<tokio::sync::mpsc::UnboundedReceiver<u32>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::RefCell;
    use tokio::sync::mpsc;
    thread_local! {
        static RECORDER: RefCell<Option<mpsc::UnboundedSender<u32>>> = const { RefCell::new(None) };
    }
    extern "C" fn send(choice: u32) -> bool {
        RECORDER.with_borrow(|tx| tx.as_ref().is_some_and(|tx| tx.send(choice).is_ok()))
    }
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    let (tx, rx) = mpsc::unbounded_channel();
    RECORDER.replace(Some(tx));
    // The native side retains only a weak reference to this settings window.
    unsafe { oreo_record_hotkey(handle.ns_view.as_ptr(), send) };
    Some(rx)
}

pub(super) fn track(window: &Window) {
    #[cfg(not(target_os = "macos"))]
    let _ = window;
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(handle) = handle.as_raw()
        {
            // GPUI owns the view and AppKit retains only weak window references.
            unsafe { oreo_workspace_window(handle.ns_view.as_ptr()) }
        }
    }
}

// The low byte stores a character (including Carbon's arrow/return character
// codes), not a physical US key position. Command is implicit. Other bits
// match the EventModifiers masks in HIToolbox/Events.h.
const CTRL: u32 = 1 << 12;
const ALT: u32 = 1 << 11;
const SHIFT: u32 = 1 << 9;
const KEYS: &[&str] = &[
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s",
    "t", "u", "v", "w", "x", "y", "z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "-", "=",
    "[", "]", "\\", ";", "'", ",", ".", "/", "`", "space", "enter", "left", "right", "up", "down",
];
const PRESETS: [&str; 3] = ["t", "o", "space"];

fn character(key: &str) -> u32 {
    match key {
        "enter" => 13,
        "left" => 28,
        "right" => 29,
        "up" => 30,
        "down" => 31,
        "space" => 32,
        _ => key.as_bytes()[0].into(),
    }
}

pub(super) fn encode(key: &str, ctrl: bool, alt: bool, shift: bool) -> Option<u32> {
    if !(ctrl || alt) || !KEYS.contains(&key) {
        return None;
    }
    // Keep the three original shortcuts byte-for-byte compatible.
    if ctrl
        && alt
        && !shift
        && let Some(i) = PRESETS.iter().position(|&k| k == key)
    {
        return Some(i as u32 + 1);
    }
    Some(
        character(key)
            | (u32::from(ctrl) * CTRL)
            | (u32::from(alt) * ALT)
            | (u32::from(shift) * SHIFT),
    )
}

pub(super) fn decode(choice: u32) -> Option<(&'static str, bool, bool, bool)> {
    if (1..=3).contains(&choice) {
        return Some((PRESETS[choice as usize - 1], true, true, false));
    }
    let key = KEYS
        .iter()
        .copied()
        .find(|key| character(key) == choice & 0xff)?;
    let (ctrl, alt, shift) = (choice & CTRL != 0, choice & ALT != 0, choice & SHIFT != 0);
    // Reject unknown flags, missing modifiers and noncanonical preset aliases.
    (encode(key, ctrl, alt, shift)? == choice).then_some((key, ctrl, alt, shift))
}

pub(super) fn register(choice: u32) -> Result<(), i32> {
    if choice != 0 && decode(choice).is_none() {
        return Err(-50);
    }
    #[cfg(target_os = "macos")]
    {
        // Called by app initialization and Settings callbacks on the UI thread.
        let status = unsafe { oreo_global_hotkey(choice) };
        if status != 0 {
            return Err(status);
        }
    }
    Ok(())
}

impl Preferences {
    pub(crate) fn install_global_hotkey(&mut self) {
        if let Err(status) = register(self.shortcuts.global_hotkey) {
            tracing::warn!(target:"app_gpui", status, "failed to register global shortcut");
            self.shortcuts.global_hotkey = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_does_not_reserve_a_global_key() {
        let mut json = serde_json::to_value(Preferences::default()).unwrap();
        json.as_object_mut().unwrap().remove("global_hotkey");
        let mut prefs: Preferences = serde_json::from_value(json).unwrap();
        assert_eq!(prefs.shortcuts.global_hotkey, 0);
        prefs.shortcuts.global_hotkey = 2;
        let encoded = serde_json::to_value(&prefs).unwrap();
        let loaded: Preferences = serde_json::from_value(encoded).unwrap();
        assert_eq!(loaded.shortcuts.global_hotkey, 2);
        assert!(register(4).is_err());
    }

    #[test]
    fn global_combinations_are_unique_and_keep_the_original_presets() {
        for (id, key) in [(1, "t"), (2, "o"), (3, "space")] {
            assert_eq!(encode(key, true, true, false), Some(id));
            assert_eq!(decode(id), Some((key, true, true, false)));
        }
        let mut seen = std::collections::HashSet::new();
        for &key in KEYS {
            for (ctrl, alt) in [(true, false), (false, true), (true, true)] {
                for shift in [false, true] {
                    let id = encode(key, ctrl, alt, shift).unwrap();
                    assert!(seen.insert(id));
                    assert_eq!(decode(id), Some((key, ctrl, alt, shift)));
                }
            }
        }
        assert!(encode("x", false, false, true).is_none());
        assert!(encode("", true, true, false).is_none());
        assert!(encode("escape", true, true, false).is_none());
        for id in [0, 4, CTRL, ALT | CTRL | character("t"), u32::MAX] {
            assert!(decode(id).is_none());
        }
    }
}
