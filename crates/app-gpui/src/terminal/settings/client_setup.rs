//! Stage the official CLI in an isolated home. Only publish its output when
//! the requested entry is the sole semantic change and the original is current.
use crate::i18n::tr;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Client {
    Codex,
    Antigravity,
}

#[derive(Clone)]
pub(super) struct Plan {
    pub client: Client,
    pub version: String,
    pub target: PathBuf,
    pub installed: bool,
    pub exe: PathBuf,
    cli: PathBuf,
}

fn fallback() -> &'static str {
    tr("未检测到支持的 CLI，请使用下方手动配置。")
}
fn conflict() -> &'static str {
    tr("已有其他 oreoterm 配置或配置无法解析，已停止操作。")
}
fn changed() -> &'static str {
    tr("配置或 CLI 已变化，请重新检测。")
}

impl Client {
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Antigravity => "agy",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Codex => "mcp_servers",
            Self::Antigravity => "mcpServers",
        }
    }
    fn path(self, home: &Path) -> PathBuf {
        home.join(match self {
            Self::Codex => ".codex/config.toml",
            Self::Antigravity => ".gemini/config/mcp_config.json",
        })
    }
    fn parse(self, bytes: Option<&[u8]>) -> Result<Value> {
        let Some(bytes) = bytes else {
            return Ok(json!({}));
        };
        let text = std::str::from_utf8(bytes).map_err(|_| conflict())?;
        let mut document: Value = match self {
            Self::Codex => {
                serde_json::to_value(toml::from_str::<toml::Table>(text).map_err(|_| conflict())?)
                    .map_err(|_| conflict())?
            }
            Self::Antigravity => serde_json::from_str(text).map_err(|_| conflict())?,
        };
        let root = document.as_object_mut().ok_or_else(conflict)?;
        if let Some(servers) = root.get(self.key()) {
            if servers.as_object().ok_or_else(conflict)?.is_empty() {
                root.remove(self.key());
            }
        }
        Ok(document)
    }

    fn inspect(self, mut doc: Value, exe: &Path) -> Result<(bool, Value)> {
        let Some(servers) = doc.get_mut(self.key()).and_then(Value::as_object_mut) else {
            return Ok((false, doc));
        };
        let Some(entry) = servers.remove("oreoterm") else {
            return Ok((false, doc));
        };
        let expected = json!({"command":exe,"args":["--mcp"]});
        if entry != expected
            && !(self == Self::Antigravity
                && entry == json!({"command":exe,"args":["--mcp"],"disabled":false}))
        {
            return Err(conflict());
        }
        if servers.is_empty() {
            doc.as_object_mut().unwrap().remove(self.key());
        }
        Ok((true, doc))
    }

    pub fn detect(self) -> Result<Plan> {
        let home = dirs::home_dir().ok_or_else(fallback)?;
        let target = match self {
            Self::Codex => std::env::var_os("CODEX_HOME")
                .filter(|p| !p.is_empty())
                .map(|d| PathBuf::from(d).join("config.toml"))
                .unwrap_or_else(|| self.path(&home)),
            Self::Antigravity => self.path(&home),
        };
        #[cfg(not(windows))]
        let dirs = [
            home.join(".local/bin"),
            home.join(".cargo/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]
        .into_iter();
        #[cfg(windows)]
        let dirs = [home.join(".local/bin"), home.join(".cargo/bin")]
            .into_iter()
            .chain(
                std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                    .collect::<Vec<_>>(),
            );
        // Only use absolute native binaries. Do not pass a user path to cmd.exe.
        let cli = dirs
            .filter(|dir| dir.is_absolute())
            .map(|d| d.join(format!("{}{}", self.name(), std::env::consts::EXE_SUFFIX)))
            .find(|p| p.is_file())
            .ok_or_else(fallback)?;
        self.plan(
            cli,
            target,
            std::env::current_exe().map_err(|_| fallback())?,
        )
    }
    fn plan(self, cli: PathBuf, target: PathBuf, exe: PathBuf) -> Result<Plan> {
        if !target.is_absolute() || !exe.is_absolute() {
            return Err(fallback());
        }
        let sandbox = tempfile::tempdir().map_err(|_| fallback())?;
        let mut plan = Plan {
            client: self,
            version: String::new(),
            target,
            installed: false,
            exe,
            cli,
        };
        let version = plan.run(sandbox.path(), &["--version"])?;
        plan.version = version
            .split_whitespace()
            .find(|s| {
                s.split('.')
                    .take(3)
                    .filter(|p| p.parse::<u32>().is_ok())
                    .count()
                    == 3
            })
            .ok_or_else(fallback)?
            .into();
        for verb in ["add", "remove"] {
            let usage = plan.run(sandbox.path(), &["mcp", verb, "--help"])?;
            if !usage.contains(&format!("{} mcp {verb}", self.name()))
                || (verb == "add" && !usage.contains("--"))
            {
                return Err(fallback());
            }
        }
        let doc = self.parse(plan.read()?.as_deref())?;
        plan.installed = self.inspect(doc, &plan.exe)?.0;
        Ok(plan)
    }
}

impl Plan {
    fn read(&self) -> Result<Option<Vec<u8>>> {
        match self.target.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Ok(m) if m.is_file() => fs::read(&self.target).map(Some).map_err(|_| conflict()),
            _ => Err(conflict()),
        }
    }

    fn run(&self, home: &Path, args: &[&str]) -> Result<String> {
        let codex = home.join(".codex");
        fs::create_dir_all(&codex).map_err(|_| fallback())?;
        let capture = tempfile::tempfile().map_err(|_| fallback())?;
        let mut cmd = Command::new(&self.cli);
        cmd.args(args)
            .current_dir(home)
            .env_clear()
            .env("HOME", home)
            .env("CODEX_HOME", codex)
            .env("XDG_CONFIG_HOME", home.join(".config"));
        #[cfg(not(windows))]
        cmd.env("PATH", "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(fallback)?);
            cmd.creation_flags(0x08000000) // CREATE_NO_WINDOW
                .env("SystemRoot", &system)
                .env("PATH", system.join("System32"))
                .env("USERPROFILE", home)
                .env("APPDATA", home.join("AppData/Roaming"))
                .env("LOCALAPPDATA", home.join("AppData/Local"))
                .env("TEMP", home)
                .env("TMP", home);
        }
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(capture.try_clone().map_err(|_| fallback())?)
            .stderr(capture.try_clone().map_err(|_| fallback())?)
            .spawn()
            .map_err(|_| fallback())?;
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().map_err(|_| fallback())? {
                if !status.success() {
                    return Err(fallback());
                }
                break;
            }
            if start.elapsed() > Duration::from_secs(8) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fallback());
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        use std::io::{Read, Seek};
        let mut capture = capture;
        capture.rewind().map_err(|_| fallback())?;
        let mut text = String::new();
        capture
            .take(32768)
            .read_to_string(&mut text)
            .map_err(|_| fallback())?;
        Ok(text)
    }

    pub fn apply(&self, install: bool) -> Result<()> {
        let original = self.read()?;
        let (installed, other) = self
            .client
            .inspect(self.client.parse(original.as_deref())?, &self.exe)?;
        if installed == install {
            return Ok(());
        }
        let sandbox = tempfile::tempdir().map_err(|_| fallback())?;
        let staged = self.client.path(sandbox.path());
        // agy normalizes other entries and drops unknown fields. Give it
        // only our own entry, then merge that single change ourselves.
        let json = self.client == Client::Antigravity;
        if json && installed {
            fs::create_dir_all(staged.parent().unwrap()).map_err(|_| fallback())?;
            fs::write(
                &staged,
                json!({"mcpServers":{"oreoterm":{"command":self.exe,"args":["--mcp"]}}})
                    .to_string(),
            )
            .map_err(|_| fallback())?;
        } else if !json && let Some(bytes) = &original {
            fs::create_dir_all(staged.parent().unwrap()).map_err(|_| fallback())?;
            fs::write(&staged, bytes).map_err(|_| fallback())?;
        }
        if install {
            self.run(
                sandbox.path(),
                &[
                    "mcp",
                    "add",
                    "oreoterm",
                    "--",
                    self.exe.to_str().ok_or_else(fallback)?,
                    "--mcp",
                ],
            )?;
        } else {
            self.run(sandbox.path(), &["mcp", "remove", "oreoterm"])?;
        }
        let output = fs::read(staged).map_err(|_| fallback())?;
        let output = if json {
            let doc = self.client.parse(Some(&output))?;
            if self.client.inspect(doc.clone(), &self.exe)? != (install, json!({})) {
                return Err(conflict());
            }
            let mut merged = other.clone();
            if install {
                merged["mcpServers"]["oreoterm"] = doc["mcpServers"]["oreoterm"].clone();
            }
            serde_json::to_vec_pretty(&merged).map_err(|_| conflict())?
        } else {
            output
        };
        let (now, remaining) = self
            .client
            .inspect(self.client.parse(Some(&output))?, &self.exe)?;
        if now != install || other != remaining {
            return Err(conflict());
        }
        let parent = self.target.parent().ok_or_else(fallback)?;
        fs::create_dir_all(parent).map_err(|_| fallback())?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|_| fallback())?;
        tmp.write_all(&output).map_err(|_| fallback())?;
        tmp.as_file().sync_all().map_err(|_| fallback())?;
        if self.read()? != original {
            return Err(changed());
        }
        if original.is_some() {
            tmp.persist(&self.target).map_err(|_| changed())?;
        } else {
            tmp.persist_noclobber(&self.target).map_err(|_| changed())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_or_customized_entries_are_protected() {
        for client in [Client::Codex, Client::Antigravity] {
            for entry in [
                json!({"command":"other"}),
                json!({"command":"/demo","args":["--mcp"],"env":{"extra":"test"}}),
                json!({"command":"/demo","args":["--mcp"],"disabled":true}),
            ] {
                assert!(
                    client
                        .inspect(
                            json!({(client.key()):{"oreoterm":entry}}),
                            Path::new("/demo")
                        )
                        .is_err()
                );
            }
            assert!(client.parse(Some(b"broken [")).is_err());
        }
    }

    #[test]
    #[ignore = "requires installed codex and agy CLIs"]
    fn isolated_cli_round_trip() {
        let bin = PathBuf::from(std::env::var_os("OREOTERM_TEST_BIN").unwrap());
        let exe = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/OreoTerm.app/Contents/MacOS/OreoTerm")
            .canonicalize()
            .unwrap();
        for client in [Client::Codex, Client::Antigravity] {
            let dir = tempfile::tempdir().unwrap();
            let path = client.path(dir.path());
            let cli = bin.join(client.name());
            let plan = client.plan(cli.clone(), path.clone(), exe.clone()).unwrap();
            assert!(!plan.installed);
            plan.apply(true).unwrap();
            plan.apply(true).unwrap();
            assert!(
                client
                    .plan(cli, path.clone(), exe.clone())
                    .unwrap()
                    .installed
            );
            plan.apply(false).unwrap();
            plan.apply(false).unwrap();
            let other = match client {
                Client::Codex => "[mcp_servers.other]\ncommand = \"other\"",
                Client::Antigravity => {
                    r#"{"mcpServers":{"other":{"command":"other","args":[],"disabled":false}}}"#
                }
            };
            fs::write(&path, other).unwrap();
            plan.apply(true).unwrap();
            plan.apply(false).unwrap();
            assert_eq!(
                client.parse(plan.read().unwrap().as_deref()).unwrap(),
                client.parse(Some(other.as_bytes())).unwrap()
            );
            let foreign = other.replace("other", "oreoterm");
            fs::write(&path, &foreign).unwrap();
            assert!(plan.apply(true).is_err() && plan.apply(false).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), foreign);
        }
    }
}
