use core_model::{CoreError, CoreResult};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEditor {
    pub id: String,
    pub name: String,
    pub app_path: Option<PathBuf>,
    pub cli_cmd: Option<String>,
    pub supports_folders: bool,
}

/// Discovers installed macOS editors (Zed, VS Code, Cursor, Sublime Text, Xcode, etc.) + Finder.
#[cfg(not(windows))]
pub fn detect_local_editors() -> Vec<LocalEditor> {
    let mut found = Vec::new();

    let candidates = [
        ("zed", "Zed", "/Applications/Zed.app", Some("zed"), true),
        (
            "zed-preview",
            "Zed Preview",
            "/Applications/Zed Preview.app",
            None,
            true,
        ),
        (
            "vscode",
            "Visual Studio Code",
            "/Applications/Visual Studio Code.app",
            Some("code"),
            true,
        ),
        (
            "cursor",
            "Cursor",
            "/Applications/Cursor.app",
            Some("cursor"),
            true,
        ),
        (
            "sublime",
            "Sublime Text",
            "/Applications/Sublime Text.app",
            Some("subl"),
            true,
        ),
        (
            "webstorm",
            "WebStorm",
            "/Applications/WebStorm.app",
            None,
            true,
        ),
        (
            "idea",
            "IntelliJ IDEA",
            "/Applications/IntelliJ IDEA.app",
            None,
            true,
        ),
        ("xcode", "Xcode", "/Applications/Xcode.app", None, true),
        (
            "textedit",
            "TextEdit",
            "/System/Applications/TextEdit.app",
            None,
            false,
        ),
    ];

    for (id, name, app, cli, supports_folders) in candidates {
        let app_pb = PathBuf::from(app);
        let has_app = app_pb.exists();
        let has_cli = cli.is_some_and(command_in_path);
        if has_app || has_cli {
            found.push(LocalEditor {
                id: id.to_string(),
                name: name.to_string(),
                app_path: has_app.then_some(app_pb),
                cli_cmd: has_cli.then(|| cli.unwrap().to_string()),
                supports_folders,
            });
        }
    }

    if let Ok(editor_env) = std::env::var("EDITOR") {
        let trimmed = editor_env.trim();
        if !trimmed.is_empty() && !found.iter().any(|e| e.cli_cmd.as_deref() == Some(trimmed)) {
            found.push(LocalEditor {
                id: format!("env:{trimmed}"),
                name: format!("$EDITOR ({trimmed})"),
                app_path: None,
                cli_cmd: Some(trimmed.to_string()),
                supports_folders: true,
            });
        }
    }

    found.push(LocalEditor {
        id: "finder".to_string(),
        name: "Finder / 默认应用".to_string(),
        app_path: None,
        cli_cmd: Some("open".to_string()),
        supports_folders: true,
    });

    found
}

/// Start known editors directly, never through the file association of an
/// untrusted downloaded file. Remote folder mounting requires macOS mount_nfs.
#[cfg(windows)]
pub fn detect_local_editors() -> Vec<LocalEditor> {
    let mut found = Vec::new();
    let mut add = |id: &str, name: &str, command: String| {
        found.push(LocalEditor {
            id: id.into(),
            name: name.into(),
            app_path: None,
            cli_cmd: Some(command),
            supports_folders: false,
        });
    };
    if let Ok(editor) = std::env::var("EDITOR")
        && !editor.trim().is_empty()
    {
        add("env:EDITOR", &format!("EDITOR ({editor})"), editor.clone());
    }
    let local = std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs"));
    let system = std::env::var_os("ProgramFiles").map(PathBuf::from);
    for (id, name, exe) in [
        ("zed", "Zed", r"Zed\Zed.exe"),
        (
            "vscode",
            "Visual Studio Code",
            r"Microsoft VS Code\Code.exe",
        ),
        ("cursor", "Cursor", r"cursor\Cursor.exe"),
        ("sublime", "Sublime Text", r"Sublime Text\sublime_text.exe"),
        ("notepadpp", "Notepad++", r"Notepad++\notepad++.exe"),
    ] {
        if let Some(path) = local
            .iter()
            .chain(&system)
            .map(|dir| dir.join(exe))
            .find(|path| path.is_file())
        {
            add(id, name, path.to_string_lossy().into_owned());
        }
    }
    add("notepad", "Notepad", "notepad.exe".into());
    found
}

/// Launches a local editor on the given file or mounted folder path.
pub fn open_path_in_editor(editor: &LocalEditor, path: &Path) -> CoreResult<()> {
    #[cfg(not(windows))]
    if let Some(app_path) = &editor.app_path {
        let status = Command::new("/usr/bin/open")
            .arg("-a")
            .arg(app_path)
            .arg(path)
            .status()?;
        if !status.success() {
            return Err(CoreError::Other(format!(
                "open -a {} failed with status {status}",
                app_path.display()
            )));
        }
        return Ok(());
    }

    if let Some(cli) = &editor.cli_cmd {
        #[cfg(not(windows))]
        if cli == "open" {
            let status = Command::new("/usr/bin/open").arg(path).status()?;
            if !status.success() {
                return Err(CoreError::Other(format!(
                    "open failed with status {status}"
                )));
            }
            return Ok(());
        }

        Command::new(cli)
            .arg(path)
            .spawn()
            .map_err(|e| CoreError::Other(format!("failed to launch `{cli}`: {e}")))?;
        return Ok(());
    }

    Err(CoreError::Config(format!(
        "editor `{}` has no app_path or cli_cmd",
        editor.name
    )))
}

#[cfg(not(windows))]
fn command_in_path(cmd: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(cmd).is_file())
}

#[cfg(windows)]
#[test]
fn windows_offers_file_editors_without_mac_mounts() {
    let editors = detect_local_editors();
    assert!(editors.iter().any(|e| e.id == "notepad"));
    assert!(
        editors
            .iter()
            .all(|e| e.cli_cmd.is_some() && !e.supports_folders)
    );
}
