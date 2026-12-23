use super::{Preferences, Shortcuts};
use crate::theme;
use gpui::{Window, WindowBackgroundAppearance, rgba};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const ITERM_FONT: &str = "Hack Nerd Font Mono";
pub(super) const CURSORS: [&str; 4] = ["跟随程序", "方块", "竖线", "下划线"];
pub(super) const IMAGES: [&str; 3] = ["填满", "适应", "拉伸"];
pub(super) const SCROLLBACK_STEPS: [usize; 7] =
    [1_000, 5_000, 10_000, 25_000, 50_000, 100_000, 200_000];

fn default_name() -> String {
    "配置".into()
}
fn default_scrollback() -> usize {
    10_000
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Look {
    #[serde(default = "default_name")]
    pub name: String,
    pub transparency: u8,
    pub blur: bool,
    pub blur_strength: u8,
    pub font_size: u8,
    pub opaque: bool,
    pub font: String,
    pub alternate: String,
    pub scheme: usize,
    pub image: Option<PathBuf>,
    pub opacity: u8,
    pub fit: usize,
    pub cursor: usize,
    pub blink: bool,
    pub solid_ansi: bool,
    #[serde(default = "default_scrollback")]
    pub scrollback: usize,
    #[serde(default)]
    pub match_host: String,
    #[serde(default)]
    pub match_path: String,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            name: "本地".into(),
            transparency: 5,
            blur: false,
            blur_strength: 80,
            font_size: 12,
            opaque: false,
            font: ITERM_FONT.into(),
            alternate: ITERM_FONT.into(),
            scheme: theme::ITERM,
            image: None,
            opacity: 35,
            fit: 0,
            cursor: 1,
            blink: true,
            solid_ansi: true,
            scrollback: default_scrollback(),
            match_host: String::new(),
            match_path: String::new(),
        }
    }
}

impl Look {
    pub fn percent(&self) -> u8 {
        if self.opaque { 0 } else { self.transparency }
    }
    pub fn appearance(&self) -> WindowBackgroundAppearance {
        if self.percent() == 0 {
            WindowBackgroundAppearance::Opaque
        } else if self.blur && self.blur_strength > 0 {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Transparent
        }
    }
    pub fn colors(&self) -> &'static theme::Scheme {
        theme::scheme(self.scheme)
    }
    pub fn background(&self) -> gpui::Rgba {
        rgba((self.colors().base << 8) | ((100 - self.percent() as u32) * 255 + 50) / 100)
    }
    pub fn apply(&self, w: &mut Window) {
        theme::activate(self.scheme);
        w.set_background_appearance(self.appearance());
        #[cfg(target_os = "macos")]
        if self.appearance() == WindowBackgroundAppearance::Blurred {
            use objc2::{class, msg_send, runtime::AnyObject};
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let Ok(handle) = HasWindowHandle::window_handle(w) else {
                return;
            };
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return;
            };
            // GPUI installs a native NSVisualEffectView behind its Metal view.
            // Blend this layer only, keeping text and controls fully opaque.
            unsafe {
                let view = handle.ns_view.as_ptr().cast::<AnyObject>();
                let window: *mut AnyObject = msg_send![view, window];
                if window.is_null() {
                    return;
                }
                let content: *mut AnyObject = msg_send![window, contentView];
                let children: *mut AnyObject = msg_send![content, subviews];
                let n: usize = msg_send![children, count];
                for i in 0..n {
                    let item: *mut AnyObject = msg_send![children,objectAtIndex:i];
                    let effect: bool = msg_send![item,isKindOfClass:class!(NSVisualEffectView)];
                    if effect {
                        let _: () = msg_send![item,setAlphaValue:self.blur_strength as f64 / 100.];
                    }
                }
            }
        }
    }
}

fn default_profiles() -> Vec<Look> {
    vec![
        Look {
            name: "本地".into(),
            ..Default::default()
        },
        Look {
            name: "远端".into(),
            ..Default::default()
        },
        Look {
            name: "演示".into(),
            scheme: 2,
            font_size: 19,
            transparency: 0,
            ..Default::default()
        },
    ]
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: crate::i18n::Language::default(),
            profiles: default_profiles(),
            themed_profiles: true,
            selected: 0,
            shortcuts: Shortcuts::default(),
            status: Default::default(),
            ssh_sidebar_right: false,
            restore: false,
            debug_mode: false,
        }
    }
}
impl std::ops::Deref for Preferences {
    type Target = Look;
    fn deref(&self) -> &Look {
        &self.profiles[self.selected.min(self.profiles.len() - 1)]
    }
}
impl std::ops::DerefMut for Preferences {
    fn deref_mut(&mut self) -> &mut Look {
        let idx = self.selected.min(self.profiles.len() - 1);
        &mut self.profiles[idx]
    }
}
impl Preferences {
    pub(super) fn path() -> PathBuf {
        core_store::default_db_path().with_file_name("terminal.json")
    }
    fn decode(data: &[u8]) -> serde_json::Result<Self> {
        let v: serde_json::Value = serde_json::from_slice(data)?;
        let mut s: Self = serde_json::from_value(v.clone())?;
        if s.profiles.is_empty() {
            s.profiles = default_profiles();
        }
        if v.get("profiles").is_none() {
            let mut first: Look = serde_json::from_value(v)?;
            first.name = "本地".into();
            s.profiles[0] = first;
        } else {
            let legacy_names = ["本地", "远端", "演示"];
            for (i, p) in s.profiles.iter_mut().enumerate() {
                if p.name.trim().is_empty() || (p.name == "配置" && i < 3) {
                    if let Some(raw_name) = v
                        .get("profiles")
                        .and_then(|arr| arr.get(i))
                        .and_then(|item| item.get("name"))
                        .and_then(|n| n.as_str())
                        .filter(|n| !n.trim().is_empty())
                    {
                        p.name = raw_name.trim().to_owned();
                    } else if let Some(default_label) = legacy_names.get(i) {
                        p.name = (*default_label).to_owned();
                    } else {
                        p.name = format!("配置 {}", i + 1);
                    }
                }
            }
        }
        if !s.shortcuts.valid() {
            s.shortcuts = Shortcuts::default();
        }
        s.selected = s.selected.min(s.profiles.len() - 1);
        for p in &mut s.profiles {
            p.transparency = p.transparency.min(100);
            p.opacity = p.opacity.min(100);
            p.blur_strength = p.blur_strength.min(100);
            p.font_size = p.font_size.clamp(10, 32);
            if p.scheme >= theme::SCHEMES.len() {
                p.scheme = theme::ITERM;
            }
            p.cursor = p.cursor.min(CURSORS.len() - 1);
            p.fit = p.fit.min(IMAGES.len() - 1);
            p.scrollback = p.scrollback.clamp(1_000, 200_000);
        }
        Ok(s)
    }
    // Append once so saved tab indices and custom profiles keep their meaning.
    fn upgrade_themes(mut self) -> Self {
        if !self.themed_profiles {
            self.themed_profiles = true;
            let blink = self.blink;
            self.selected = self.profiles.len();
            self.profiles.push(Look {
                name: "iTerm2 Default".into(),
                blink,
                ..Look::default()
            });
        }
        self
    }

    pub fn load() -> Self {
        std::fs::read(Self::path())
            .ok()
            .and_then(|d| Self::decode(&d).ok())
            .map(Self::upgrade_themes)
            .unwrap_or_default()
    }
    pub fn resolve_fonts(&mut self, installed: &[String]) {
        if !installed.iter().any(|font| font == ITERM_FONT) {
            let fallback = theme::preferred_mono_font(installed);
            for profile in &mut self.profiles {
                if profile.font == ITERM_FONT {
                    profile.font.clone_from(&fallback);
                }
                if profile.alternate == ITERM_FONT {
                    profile.alternate.clone_from(&fallback);
                }
            }
        }
    }

    pub fn add_profile(&mut self) -> usize {
        let mut n = self.profiles.len() + 1;
        let name = loop {
            let candidate = tf!("配置 {n}", "Profile {n}");
            if !self.profiles.iter().any(|p| p.name == candidate) {
                break candidate;
            }
            n += 1;
        };
        let mut copy = self.profiles[self.selected.min(self.profiles.len() - 1)].clone();
        copy.name = name;
        copy.match_host.clear();
        copy.match_path.clear();
        self.profiles.push(copy);
        let idx = self.profiles.len() - 1;
        self.selected = idx;
        idx
    }
    pub fn remove_profile(&mut self, idx: usize) -> bool {
        if self.profiles.len() <= 1 || idx >= self.profiles.len() {
            return false;
        }
        self.profiles.remove(idx);
        if self.selected >= self.profiles.len() {
            self.selected = self.profiles.len() - 1;
        } else if self.selected > idx {
            self.selected -= 1;
        }
        true
    }
    pub fn remote_default_index(&self) -> usize {
        self.profiles
            .iter()
            .position(|p| p.name == "远端")
            .unwrap_or_else(|| 1.min(self.profiles.len() - 1))
    }
    pub fn matching_profile(&self, host: Option<&str>, cwd: Option<&Path>) -> Option<usize> {
        if let Some(h) = host.map(str::trim).filter(|s| !s.is_empty()) {
            let h_lower = h.to_ascii_lowercase();
            for (i, p) in self.profiles.iter().enumerate() {
                if p.match_host
                    .split(',')
                    .map(str::trim)
                    .filter(|pat| !pat.is_empty())
                    .any(|pat| {
                        let pat_lower = pat.to_ascii_lowercase();
                        if pat_lower.contains('*') {
                            wild_match(&pat_lower, &h_lower)
                        } else {
                            h_lower == pat_lower || h_lower.contains(&pat_lower)
                        }
                    })
                {
                    return Some(i);
                }
            }
        }
        if let Some(dir) = cwd {
            let dir_str = dir.to_string_lossy();
            for (i, p) in self.profiles.iter().enumerate() {
                if p.match_path
                    .split(',')
                    .map(str::trim)
                    .filter(|pat| !pat.is_empty())
                    .any(|pat| {
                        let expanded = expand_home(pat);
                        dir_str == expanded
                            || dir_str.starts_with(&format!("{}/", expanded.trim_end_matches('/')))
                            || (expanded == "/" && dir_str.starts_with('/'))
                    })
                {
                    return Some(i);
                }
            }
        }
        None
    }
    pub(super) fn save(&self) -> anyhow::Result<()> {
        write_json(Self::path(), self)
    }
}

fn expand_home(path: &str) -> String {
    if path == "~" {
        return dirs::home_dir()
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_owned());
    }
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    path.to_owned()
}

fn wild_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub(super) fn write_json(path: PathBuf, value: &impl Serialize) -> anyhow::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn iterm_upgrade_keeps_existing_profiles_and_respects_later_choices() {
        let legacy = br#"{"profiles":[{"scheme":3,"font":"Menlo","font_size":16}]}"#;
        let mut p = Preferences::decode(legacy).unwrap().upgrade_themes();
        assert_eq!(p.profiles.len(), 2);
        assert_eq!(p.profiles[0].scheme, 3);
        assert_eq!(p.selected, 1);
        assert_eq!(p.scheme, theme::ITERM);
        assert_eq!(
            (p.font_size, p.percent(), p.cursor, p.blink),
            (12, 5, 1, true)
        );
        p.resolve_fonts(&["Menlo".into()]);
        assert_eq!(p.font, "Menlo");
        assert_eq!(p.alternate, "Menlo");
        p.selected = 0;
        let p = Preferences::decode(&serde_json::to_vec(&p).unwrap())
            .unwrap()
            .upgrade_themes();
        assert_eq!((p.profiles.len(), p.selected, p.font_size), (2, 0, 16));
        assert_eq!(Preferences::default().upgrade_themes().profiles.len(), 3);
    }

    #[test]
    fn explicit_steady_cursor_survives_theme_upgrade() {
        for data in [
            r#"{"blink":false}"#,
            r#"{"profiles":[{},{"blink":false}],"selected":1}"#,
            r#"{"profiles":[{"blink":false}],"themed_profiles":true}"#,
        ] {
            let p = Preferences::decode(data.as_bytes())
                .unwrap()
                .upgrade_themes();
            assert!(!p.blink);
        }
        assert!(Preferences::default().blink);
    }

    #[test]
    fn old_settings_migrate_and_profiles_are_independent() {
        let mut p = Preferences::decode(
            br#"{"transparency":67,"blur":true,"font_size":21,"quick_controls":true}"#,
        )
        .unwrap();
        assert_eq!(p.font_size, 21);
        assert_eq!(p.profiles[0].name, "本地");
        assert_eq!(p.profiles[1].name, "远端");
        p.selected = 1;
        p.transparency = 49;
        let mut p = Preferences::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(p.transparency, 49);
        p.selected = 0;
        assert_eq!(p.transparency, 67);
        assert!(p.blur);
    }

    #[test]
    fn profile_change_updates_history_on_all_existing_panes() {
        use super::super::{Layout, Pane, Session, Tab};
        use alacritty_terminal::{grid::Dimensions, vte::ansi::Processor};
        use std::{io::Write, os::unix::net::UnixStream};
        let mut prefs = Preferences::default();
        prefs.profiles[0].scrollback = 1000;
        let remote = prefs.remote_default_index();
        prefs.profiles[remote].scrollback = 50000;
        let mut tab = Tab {
            profile: 0,
            name: None,
            panes: vec![],
            active: 0,
            layout: Layout::Pane(0),
        };
        for id in 0..2 {
            let (stream, mut peer) = UnixStream::pair().unwrap();
            peer.write_all(&0u32.to_be_bytes()).unwrap();
            let (session, mut rx) =
                Session::connect(uuid::Uuid::new_v4(), stream, false, prefs.scrollback).unwrap();
            rx.blocking_recv().unwrap();
            tab.panes.push(Pane {
                event_owner: Default::default(),
                id,
                session,
                mcp: None,
                shell: Default::default(),
                remote: None,
                inferred_remote: None,
                saved_local_profile: None,
                title: String::new(),
                exited: false,
                bounds: Default::default(),
                cursor: Default::default(),
                wheel: 0.,
                mouse_down: None,
            });
        }
        tab.apply_profile(remote, &prefs);
        for pane in &tab.panes {
            let mut term = pane.session.term.lock();
            let mut parser: Processor = Processor::new();
            parser.advance(&mut *term, &b"line\r\n".repeat(2000));
            assert!(term.grid().history_size() > 1900);
        }
        tab.apply_profile(0, &prefs);
        for pane in &tab.panes {
            assert_eq!(pane.session.term.lock().grid().history_size(), 1000);
        }
    }

    #[test]
    fn dynamic_profiles_and_match_rules() {
        let mut p = Preferences::default();
        let idx = p.add_profile();
        assert_eq!(idx, 3);
        p.profiles[idx].name = "生产".into();
        p.profiles[idx].match_host = "prod*, *.internal".into();
        p.profiles[idx].match_path = "/srv/app".into();
        p.profiles[idx].scrollback = 500;
        let decoded = Preferences::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(decoded.profiles[idx].scrollback, 1_000);
        assert_eq!(decoded.matching_profile(Some("prod-db-1"), None), Some(idx));
        assert_eq!(
            decoded.matching_profile(Some("api.INTERNAL"), None),
            Some(idx)
        );
        assert_eq!(
            decoded.matching_profile(None, Some(Path::new("/srv/app/logs"))),
            Some(idx)
        );
        assert_eq!(
            decoded.matching_profile(Some("dev-box"), Some(Path::new("/tmp"))),
            None
        );

        let mut p = decoded;
        assert!(p.remove_profile(idx));
        assert_eq!(p.profiles.len(), 3);
        assert!(p.remove_profile(2));
        assert!(p.remove_profile(1));
        assert!(!p.remove_profile(0));
    }

    #[test]
    fn language_migrates_without_changing_profiles() {
        use crate::i18n::Language;
        let mut p = Preferences::decode(br#"{"font_size":19}"#).unwrap();
        assert_eq!(p.language, Language::Chinese);
        p.language = Language::English;
        p.profiles[0].name = "业务专用".into();
        let encoded = serde_json::to_value(&p).unwrap();
        assert_eq!(encoded["language"], "en");
        let p = Preferences::decode(&serde_json::to_vec(&encoded).unwrap()).unwrap();
        assert_eq!(p.language, Language::English);
        assert_eq!(p.profiles[0].name, "业务专用");
        let p = Preferences::decode(br#"{"language":"future","font_size":18}"#).unwrap();
        assert_eq!(p.language, Language::Chinese);
        assert_eq!(p.font_size, 18);
    }

    #[test]
    fn debug_mode_defaults_false_and_round_trips() {
        let legacy = Preferences::decode(br#"{"transparency":22}"#).unwrap();
        assert!(!legacy.debug_mode);

        let mut p = Preferences::default();
        p.debug_mode = true;
        let decoded = Preferences::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(decoded.debug_mode);
    }
}
