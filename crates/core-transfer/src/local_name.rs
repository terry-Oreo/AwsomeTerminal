use std::path::Path;

/// Can this remote name be joined to a local directory as a single file?
pub fn valid_local_name(name: &str) -> bool {
    if name.contains('\0') || Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name) {
        return false;
    }
    #[cfg(windows)]
    {
        // Win32 strips trailing dots/spaces, interprets ':' as a stream and
        // treats device names as special even when an extension is present.
        if name.ends_with(['.', ' '])
            || name.contains(['<', '>', ':', '"', '|', '?', '*'])
            || name.chars().any(|c| c < ' ')
        {
            return false;
        }
        let stem = name
            .split('.')
            .next()
            .unwrap()
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) {
            return false;
        }
        if let Some(n) = stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            && matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        {
            return false;
        }
    }
    true
}

#[test]
fn accepts_only_single_path_components() {
    for bad in ["", ".", "..", "/path", "a/b", "a\0b"] {
        assert!(!valid_local_name(bad), "{bad:?}");
    }
    for good in ["文件.txt", "summary 1.txt", ".gitignore", "Com10.log"] {
        assert!(valid_local_name(good), "{good}");
    }
}

#[cfg(windows)]
#[test]
fn windows_rejects_devices_streams_and_directory_escapes() {
    for bad in [
        "C:foo",
        r"..\x",
        r"\\host\dir",
        "name:foo",
        "AUX",
        "lpt1.txt",
        "com³",
        "nul .txt",
        "conout$",
        "file.",
        "foo ",
        "abc?",
        "x\ny",
    ] {
        assert!(!valid_local_name(bad), "{bad:?}");
    }
}
