use super::Endpoint;
use serde_json::json;
use std::io;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::terminal) enum Config {
    Path,
    #[default]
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

    // HTTP previews never read the secret, even if called with the token action.
    pub(in crate::terminal) fn preview(self, http: Option<&Endpoint>) -> io::Result<String> {
        if matches!(self, Self::Url | Self::Token) {
            let url = Self::Url.copy_text(http)?;
            return Ok(format!("{url}\nAuthorization: Bearer ••••••••"));
        }
        let text = self.copy_text(None)?;
        if self == Self::Path {
            Ok(format!("oreoterm\n{text}\n--mcp"))
        } else {
            Ok(text.trim_end().to_owned())
        }
    }

    fn stdio(self, path: &str) -> String {
        let command = json!({"command":path,"args":["--mcp"]});
        match self {
            Self::Path => path.to_owned(),
            Self::Json => {
                format!("{{\n  \"mcpServers\": {{\n    \"oreoterm\": {command}\n  }}\n}}")
            }
            Self::VsCode => {
                let mut server = command;
                server["type"] = json!("stdio");
                format!("{{\n  \"servers\": {{\n    \"oreoterm\": {server}\n  }}\n}}")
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
    fn previews_agree_with_exported_configuration() {
        for kind in [Config::Json, Config::VsCode, Config::Toml] {
            assert_eq!(
                kind.preview(None).unwrap(),
                kind.copy_text(None).unwrap().trim_end()
            );
        }
        assert!(Config::Path.preview(None).unwrap().ends_with("--mcp"));
        assert!(Config::Token.preview(None).is_err());
    }

    #[test]
    fn windows_paths_round_trip_in_client_configs() {
        let path = r"C:\Program Files\OreoTerm\OreoTerm.exe";
        let toml = Config::Toml.stdio(path).parse::<toml::Table>().unwrap();
        assert_eq!(
            toml["mcp_servers"]["oreoterm"]["command"].as_str(),
            Some(path)
        );
        let json: serde_json::Value = serde_json::from_str(&Config::Json.stdio(path)).unwrap();
        assert_eq!(json["mcpServers"]["oreoterm"]["command"], path);
    }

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
