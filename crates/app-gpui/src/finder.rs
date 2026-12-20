//! Finder asks for the destination only after a successful drop. Never block
//! the GPUI thread on remote I/O or expose a writable remote mount to Finder.
use crate::bridge::BackendBridge;
use core_model::FileEntry;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::{CStr, CString, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;

struct Promise(Arc<BackendBridge>, FileEntry);

unsafe extern "C" {
    fn oreo_drag(
        view: *mut c_void,
        contexts: *const *mut c_void,
        names: *const *const c_char,
        folders: *const bool,
        count: usize,
    );
}

fn name(value: &str) -> Option<CString> {
    if std::path::Path::new(value).file_name()?.to_str()? != value {
        return None;
    }
    CString::new(value).ok()
}

pub fn start(window: &gpui::Window, bridge: Arc<BackendBridge>, entries: Vec<FileEntry>) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let Some(names) = entries
        .iter()
        .map(|e| name(&e.name))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let pointers: Vec<_> = names.iter().map(|s| s.as_ptr()).collect();
    let folders: Vec<_> = entries
        .iter()
        .map(FileEntry::is_dir_or_link_to_dir)
        .collect();
    let contexts: Vec<_> = entries
        .into_iter()
        .map(|e| Box::into_raw(Box::new(Promise(bridge.clone(), e))).cast::<c_void>())
        .collect();
    // AppKit copies the names synchronously and retains a delegate per context.
    unsafe {
        oreo_drag(
            handle.ns_view.as_ptr(),
            contexts.as_ptr(),
            pointers.as_ptr(),
            folders.as_ptr(),
            contexts.len(),
        )
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn oreo_drop_promise(raw: *mut Promise) {
    // Released only by the owning delegate's dealloc.
    unsafe { drop(Box::from_raw(raw)) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn oreo_write_promise(raw: *const Promise, path: *const c_char) -> bool {
    if path.is_null() {
        return false;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // The provider retains this delegate for the operation. AppKit supplies a file URL.
        let Promise(bridge, entry) = unsafe { &*raw };
        let dest = std::ffi::OsStr::from_bytes(unsafe { CStr::from_ptr(path) }.to_bytes());
        // A skipped or renamed file would violate the destination promised to Finder.
        if std::fs::symlink_metadata(dest).is_ok() {
            return false;
        }
        bridge
            .rt
            .block_on(bridge.download_to(entry, dest.into()))
            .is_ok()
    }))
    .unwrap_or(false)
}

#[test]
fn finder_accepts_only_one_path_component() {
    for bad in ["", "..", ".", "a/b", "/abs", "a/", "x\0y"] {
        assert!(name(bad).is_none());
    }
    assert!(name("数据 01.csv").is_some());
}
