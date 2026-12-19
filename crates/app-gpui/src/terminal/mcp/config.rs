use super::Endpoint;
use serde_json::json;
use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::terminal) enum Config {
    Path,
    Json,
    VsCode,
    Toml,
    Url,
    Token,
}

impl Config {
    pub(in crate::terminal) fn copy_text(self, http: Option<&Endpoint>) -> io::Result<String> {
        if matches!(self, Self::Url | Self::Token) {
            let http = http.ok_or(io::ErrorKind::NotConnected)?;
            return Ok(if self == Self::Url {
                http.url()
            } else {
                http.token().into()
            });
        }
        let exe = std::env::current_exe()?;
        Ok(self.stdio(&exe.to_string_lossy()))
    }

    fn stdio(self, path: &str) -> String {
        let command = json!({"command":path,"args":["--mcp"]});
        match self {
            Self::Path => path.to_owned(),
            Self::Json => json!({"mcpServers":{"oreoterm":command}}).to_string(),
            Self::VsCode => {
                let mut server = command;
                server["type"] = json!("stdio");
                json!({"servers":{"oreoterm":server}}).to_string()
            }
            Self::Toml => format!(
                "[mcp_servers.oreoterm]\ncommand = {}\nargs = [\"--mcp\"]\n",
                json!(path)
            ),
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_and_arguments_remain_separate() {
        let path = "/Applications/My Terminal/OreoTerm.app/Contents/MacOS/OreoTerm";
        for (config, key) in [(Config::Json, "mcpServers"), (Config::VsCode, "servers")] {
            let v: serde_json::Value = serde_json::from_str(&config.stdio(path)).unwrap();
            assert_eq!(v[key]["oreoterm"]["command"], path);
            assert_eq!(v[key]["oreoterm"]["args"], json!(["--mcp"]));
        }
        assert!(
            Config::Toml
                .stdio(path)
                .contains(&format!("command = \"{path}\""))
        );
        assert_eq!(Config::Path.stdio(path), path);
        assert!(Config::Token.copy_text(None).is_err());
    }
}
