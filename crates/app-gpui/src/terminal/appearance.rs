use super::{Action, Preferences, Shortcuts};
use crate::theme;
use gpui::{Window, WindowBackgroundAppearance, rgba};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

const ITERM_FONT: &str = "Hack Nerd Font Mono";
pub(super) const CURSORS: [&str; 4] = ["跟随程序", "方块", "竖线", "下划线"];
pub(super) const IMAGES: [&str; 3] = ["填满", "适应", "拉伸"];
pub(super) const SCROLLBACK_STEPS: [usize; 7] =
    [1_000, 5_000, 10_000, 25_000, 50_000, 100_000, 200_000];

fn default_scrollback() -> usize {
    10_000
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Look {
    #[serde(default)]
    pub name: String,
    pub transparency: u8,
    pub blur: bool,
    pub blur_strength: u8,
    pub font_size: u8,
    pub opaque: bool,
    pub font: String,
    pub alternate: String,
    pub scheme: usize,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub custom_colors: std::collections::BTreeMap<usize, theme::custom::Edits>,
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
/// Each pane remembers its own nonmatching profile. A rule temporarily overlays
/// that choice, and an interactive ssh command temporarily changes the base.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct ProfileRoute {
    pub(super) base: usize,
    pub(super) matched: Option<usize>,
    pub(super) pinned: bool,
    local: Option<usize>,
}

impl ProfileRoute {
    pub(super) fn new(base: usize) -> Self {
        Self {
            base,
            ..Default::default()
        }
    }

    pub(super) fn current(self) -> usize {
        self.matched.unwrap_or(self.base)
    }

    pub(super) fn select(&mut self, index: usize, pinned: bool) {
        self.base = index;
        self.pinned = pinned;
        self.matched = None;
        if pinned && self.local.is_some() {
            self.local = Some(index);
        }
    }

    /// Lock the displayed value without turning a temporary rule into a fallback.
    pub(super) fn pin(&mut self, index: usize) {
        self.matched = Some(index);
        self.pinned = true;
    }

    pub(super) fn enter_ssh(&mut self, prefs: &Preferences) {
        if !self.pinned && self.local.is_none() {
            self.local = Some(self.base);
            self.base = prefs.remote_default_index();
            self.matched = None;
        }
    }

    pub(super) fn leave_ssh(&mut self) {
        if let Some(local) = self.local.take() {
            self.base = local;
            if !self.pinned {
                self.matched = None;
            }
        }
    }

    pub(super) fn update(&mut self, prefs: &Preferences, host: Option<&str>, cwd: Option<&Path>) {
        if !self.pinned {
            self.matched = prefs.matching_profile(host, cwd);
        }
    }

    pub(super) fn remap(&mut self, f: impl Fn(usize) -> usize) {
        self.base = f(self.base);
        self.matched = self.matched.map(&f);
        self.local = self.local.map(f);
    }
}

/// Route changes are keyed by session, so undo also works after moving a tab.
#[derive(Clone)]
pub(super) struct ProfileChange {
    pub index: usize,
    pub replacement: usize,
    pub restore: Option<Arc<HashMap<uuid::Uuid, ProfileRoute>>>,
}

impl ProfileChange {
    pub fn remap(&self, id: uuid::Uuid, route: &mut ProfileRoute) {
        let remove = |i| {
            let i = if i == self.index { self.replacement } else { i };
            i - usize::from(i > self.index)
        };
        if let Some(restore) = &self.restore {
            if let Some(&original) = restore.get(&id) {
                let mut projected = original;
                projected.remap(remove);
                if projected == *route {
                    *route = original;
                    return;
                }
            }
            // A new pane, or a pane that changed context since deletion.
            route.remap(|i| i + usize::from(i >= self.index));
        } else {
            route.remap(remove);
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Self {
            name: theme::scheme(theme::ITERM).name.into(),
            transparency: 5,
            blur: false,
            blur_strength: 80,
            font_size: 12,
            opaque: false,
            font: ITERM_FONT.into(),
            alternate: ITERM_FONT.into(),
            scheme: theme::ITERM,
            custom_colors: Default::default(),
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
    pub(super) fn set_scheme(&mut self, index: usize) {
        if index >= theme::SCHEMES.len() {
            return;
        }
        if self.name == theme::scheme(self.scheme).name {
            self.name = theme::scheme(index).name.into();
        }
        self.scheme = index;
    }

    pub fn percent(&self) -> u8 {
        if self.opaque { 0 } else { self.transparency }
    }
    pub fn appearance(&self) -> WindowBackgroundAppearance {
        if self.percent() == 0 || theme::reduce_transparency() {
            WindowBackgroundAppearance::Opaque
        } else if self.blur && self.blur_strength > 0 {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Transparent
        }
    }
    pub fn colors(&self) -> theme::Scheme {
        let mut colors = *theme::scheme(self.scheme);
        if let Some(edits) = self.custom_colors.get(&self.scheme) {
            edits.apply(&mut colors);
        }
        colors
    }

    pub fn minimum_contrast(&self) -> bool {
        self.custom_colors
            .get(&self.scheme)
            .and_then(|e| e.minimum_contrast)
            .unwrap_or(false)
    }

    /// Foregrounds on the preset base only. Backgrounds and OSC replies always
    /// use the unmodified palette, even with display enhancement enabled.
    pub fn foregrounds(&self, mut colors: theme::Scheme) -> theme::Scheme {
        if self.minimum_contrast() {
            for value in colors.ansi.iter_mut().chain([&mut colors.foreground]) {
                *value = theme::legible_foreground(*value, colors.base);
            }
        }
        colors
    }

    pub(super) fn activate_theme(&self, ui: theme::UiAppearance, w: &Window) {
        theme::activate_colors(
            ui,
            w.appearance(),
            &self.colors(),
            self.custom_colors.get(&self.scheme),
        );
    }
    pub fn background(&self) -> gpui::Rgba {
        let percent = if theme::reduce_transparency() {
            0
        } else {
            self.percent()
        };
        rgba((self.colors().base << 8) | ((100 - percent as u32) * 255 + 50) / 100)
    }
}

impl Preferences {
    pub fn install_ui_appearance(&self, cx: &gpui::App) {
        cx.set_window_appearance(self.ui_appearance.native_override());
        theme::refresh_display_preferences();
    }

    pub(super) fn activate_theme(&self, w: &Window) {
        Look::activate_theme(self, self.ui_appearance, w);
    }

    pub fn apply(&self, w: &mut Window) {
        self.activate_theme(w);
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
    let mut local = Look {
        font_size: 14,
        transparency: 0,
        ..Look::default()
    };
    local.set_scheme(theme::GRAPHITE);
    let mut remote = local.clone();
    remote.set_scheme(1);
    let mut presentation = Look {
        font_size: 19,
        transparency: 0,
        ..Default::default()
    };
    presentation.set_scheme(2);
    vec![local, remote, presentation]
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: crate::i18n::Language::default(),
            ui_appearance: theme::UiAppearance::Terminal,
            settings_page: Default::default(),
            profiles: default_profiles(),
            themed_profiles: true,
            local_default: 0,
            remote_default: 1,
            selected: 0,
            shortcuts: Shortcuts::default(),
            status: Default::default(),
            ssh_sidebar_right: false,
            restore: false,
            confirm_unknown: true,
            debug_mode: false,
            mcp_enabled: false,
            mcp_tabs: None,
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
            s.profiles[0] = serde_json::from_value(v.clone())?;
        }
        // Older versions treated profile names as roles. Resolve those roles
        // only on migration, before replacing the original preset names.
        let legacy = v.get("local_default").is_none() && v.get("remote_default").is_none();
        if legacy {
            s.local_default = s
                .profiles
                .iter()
                .position(|p| p.name == "本地")
                .unwrap_or(0);
            s.remote_default = s
                .profiles
                .iter()
                .position(|p| p.name == "远端")
                .unwrap_or(1);
        }
        if s.local_default >= s.profiles.len() {
            s.local_default = 0;
        }
        if s.remote_default >= s.profiles.len() {
            s.remote_default = 1.min(s.profiles.len() - 1);
        }
        if !s.shortcuts.valid() {
            s.shortcuts = Shortcuts::default();
        }
        s.selected = s.selected.min(s.profiles.len() - 1);
        for (index, p) in s.profiles.iter_mut().enumerate() {
            p.transparency = p.transparency.min(100);
            p.opacity = p.opacity.min(100);
            p.blur_strength = p.blur_strength.min(100);
            p.font_size = p.font_size.clamp(10, 32);
            if p.scheme >= theme::SCHEMES.len() {
                p.scheme = theme::ITERM;
            }
            let old_preset = legacy
                && (["本地", "远端", "演示"].get(index).copied() == Some(p.name.as_str())
                    || p.name == "iTerm2 Default");
            if old_preset || p.name.trim().is_empty() {
                p.name = theme::scheme(p.scheme).name.into();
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
            self.profiles.push(Look {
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
            .map(|mut prefs| {
                prefs.selected = prefs.local_default_index();
                prefs
            })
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
        let mut copy = self.profiles[self.selected].clone();
        copy.name = theme::scheme(copy.scheme).name.into();
        copy.match_host.clear();
        copy.match_path.clear();
        self.profiles.push(copy);
        let idx = self.profiles.len() - 1;
        self.selected = idx;
        idx
    }
    pub(super) fn replace_profile(&mut self, index: usize, replacement: usize) -> bool {
        if index == replacement
            || index >= self.profiles.len()
            || replacement >= self.profiles.len()
        {
            return false;
        }
        for role in [
            &mut self.local_default,
            &mut self.remote_default,
            &mut self.selected,
        ] {
            if *role == index {
                *role = replacement;
            }
        }
        self.remove_profile(index)
    }

    pub fn remove_profile(&mut self, idx: usize) -> bool {
        if self.profiles.len() <= 1 || idx >= self.profiles.len() {
            return false;
        }
        self.profiles.remove(idx);
        let remap = |index: usize, fallback: usize| {
            if index == idx {
                fallback
            } else {
                index - usize::from(index > idx)
            }
        };
        self.local_default = remap(self.local_default, 0);
        self.remote_default = remap(self.remote_default, self.local_default);
        self.selected = remap(self.selected, self.local_default);
        true
    }

    pub(super) fn local_default_index(&self) -> usize {
        self.local_default
    }

    pub(super) fn remote_default_index(&self) -> usize {
        self.remote_default
    }

    pub(super) fn set_default_profile(&mut self, remote: bool, index: usize) {
        if index < self.profiles.len() {
            if remote {
                self.remote_default = index;
            } else {
                self.local_default = index;
            }
        }
    }

    pub(super) fn launch_profile(&self, action: &Action, local_cwd: Option<&Path>) -> usize {
        match action {
            Action::Split(_) => self.selected,
            Action::Ssh(_, server, cwd, _) => self
                .matching_profile(Some(&server.host), cwd.as_deref())
                .unwrap_or_else(|| self.remote_default_index()),
            _ => self
                .matching_profile(None, local_cwd)
                .unwrap_or_else(|| self.local_default_index()),
        }
    }

    pub fn matching_profile(&self, host: Option<&str>, cwd: Option<&Path>) -> Option<usize> {
        self.matched_rule(host, cwd).map(|(index, _)| index)
    }

    pub(super) fn matched_rule(
        &self,
        host: Option<&str>,
        cwd: Option<&Path>,
    ) -> Option<(usize, &str)> {
        if let Some(h) = host.map(str::trim).filter(|s| !s.is_empty()) {
            let h_lower = h.to_ascii_lowercase();
            for (i, p) in self.profiles.iter().enumerate() {
                if let Some(pattern) = p
                    .match_host
                    .split(',')
                    .map(str::trim)
                    .filter(|pat| !pat.is_empty())
                    .find(|pat| {
                        let pat_lower = pat.to_ascii_lowercase();
                        if pat_lower.contains('*') {
                            wild_match(&pat_lower, &h_lower)
                        } else {
                            h_lower == pat_lower
                        }
                    })
                {
                    return Some((i, pattern));
                }
            }
        }
        if let Some(dir) = cwd {
            let dir_str = dir.to_string_lossy();
            for (i, p) in self.profiles.iter().enumerate() {
                if let Some(pattern) = p
                    .match_path
                    .split(',')
                    .map(str::trim)
                    .filter(|pat| !pat.is_empty())
                    .find(|pat| {
                        let expanded = expand_home(pat);
                        dir_str == expanded
                            || dir_str.starts_with(&format!("{}/", expanded.trim_end_matches('/')))
                            || (expanded == "/" && dir_str.starts_with('/'))
                    })
                {
                    return Some((i, pattern));
                }
            }
        }
        None
    }
    pub(super) fn save(&self) -> anyhow::Result<()> {
        // Keep the legacy selected field useful to older app versions, without
        // persisting a transient remote profile as the next local session.
        let mut saved = self.clone();
        saved.selected = self.local_default_index();
        write_json(Self::path(), &saved)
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
    let parent = path.parent().unwrap();
    std::fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(tmp.as_file_mut(), value)?;
    // On Windows a concurrent reader may briefly deny replacement. Retry
    // the same complete temporary file without truncating the old settings.
    #[cfg(windows)]
    for delay in [5, 10, 20, 40] {
        match tmp.persist(&path) {
            Ok(_) => return Ok(()),
            Err(e) if matches!(e.error.raw_os_error(), Some(5 | 32)) => {
                tmp = e.file;
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            Err(e) => return Err(e.into()),
        }
    }
    tmp.persist(path)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::settings::Page;

    #[cfg(windows)]
    #[test]
    fn preferences_survive_a_brief_reader_denying_delete_sharing() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("terminal.json");
        write_json(path.clone(), &true).unwrap();
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(12));
            drop(reader);
        });
        write_json(path.clone(), &false).unwrap();
        release.join().unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "false");
    }

    #[test]
    fn prompt_rules_revert_to_manual_base_and_keep_ssh_and_splits_separate() {
        let mut prefs = Preferences::default();
        let manual = prefs.add_profile();
        prefs.profiles[2].match_path = "/demo".into();
        prefs.profiles[1].match_host = "prod, *.internal".into();
        let mut route = ProfileRoute::new(manual);
        let sibling = route;
        for _ in 0..2 {
            route.update(&prefs, None, Some(Path::new("/demo/data")));
            assert_eq!(route.current(), 2);
            assert_eq!(sibling.current(), manual);
            let saved = serde_json::to_vec(&route).unwrap();
            route = serde_json::from_slice(&saved).unwrap();
            route.update(&prefs, None, Some(Path::new("/outside")));
            assert_eq!(route.current(), manual);
        }
        route.update(&prefs, None, Some(Path::new("/demo")));
        route.enter_ssh(&prefs);
        route.update(&prefs, Some("prod"), Some(Path::new("/demo")));
        assert_eq!(route.current(), 1);
        route.update(&prefs, Some("nonprod"), Some(Path::new("/demo")));
        assert_eq!(route.current(), 2);
        route.update(&prefs, Some("nonprod"), Some(Path::new("/tmp")));
        assert_eq!(route.current(), prefs.remote_default_index());
        route.leave_ssh();
        route.update(&prefs, None, Some(Path::new("/demo")));
        assert_eq!(route.current(), 2);
        route.update(&prefs, None, Some(Path::new("/outside")));
        assert_eq!(route.current(), manual);
        route.pin(2);
        route.update(&prefs, None, Some(Path::new("/outside")));
        assert_eq!(route.current(), 2);
        route.pinned = false;
        route.update(&prefs, None, Some(Path::new("/outside")));
        assert_eq!(route.current(), manual);
        route.select(manual, true);
        route.enter_ssh(&prefs);
        route.update(&prefs, Some("prod"), Some(Path::new("/demo")));
        assert_eq!(route.current(), manual);
        route.leave_ssh();
        assert_eq!(route.current(), manual);
    }

    #[test]
    fn explicit_replacement_and_undo_remap_defaults_and_each_session() {
        let mut prefs = Preferences::default();
        prefs.set_default_profile(false, 1);
        let initial = ProfileRoute {
            base: 2,
            matched: Some(1),
            local: Some(1),
            pinned: false,
        };
        let id = uuid::Uuid::new_v4();
        let mut route = initial;
        let mut change = ProfileChange {
            index: 1,
            replacement: 2,
            restore: None,
        };
        assert!(!prefs.replace_profile(1, 1));
        assert!(!prefs.replace_profile(1, 3));
        assert!(prefs.replace_profile(change.index, change.replacement));
        assert_eq!(prefs.profiles[prefs.remote_default_index()].scheme, 2);
        assert_eq!(prefs.profiles[prefs.local_default_index()].scheme, 2);
        change.remap(id, &mut route);
        assert_eq!(route.current(), 1);
        assert_eq!(route.base, 1);
        change.restore = Some(HashMap::from([(id, initial)]).into());
        let mut after_delete = route;
        change.remap(id, &mut route);
        assert_eq!(route, initial);
        change.remap(uuid::Uuid::new_v4(), &mut after_delete);
        assert_eq!(after_delete.current(), 2);
    }

    #[test]
    fn contrast_enhancement_is_opt_in_per_preset_and_does_not_change_osc_replies() {
        for (i, preset) in theme::SCHEMES.iter().enumerate() {
            let mut look = Look::default();
            look.set_scheme(i);
            assert_eq!(look.foregrounds(look.colors()).ansi, preset.ansi);
            look.custom_colors.entry(i).or_default().minimum_contrast = Some(true);
            let ink = look.foregrounds(look.colors());
            for (slot, (&raw, &adjusted)) in preset.ansi.iter().zip(&ink.ansi).enumerate() {
                assert_eq!(super::super::paint::palette_for(slot, &look), raw);
                assert!(theme::contrast(gpui::rgb(adjusted), gpui::rgb(preset.base)) >= 4.5);
                if theme::contrast(gpui::rgb(raw), gpui::rgb(preset.base)) >= 4.5 {
                    assert_eq!(adjusted, raw);
                }
            }
            look.set_scheme((i + 1) % theme::SCHEMES.len());
            assert!(!look.minimum_contrast());
        }
        for base in [0, 0x747474, 0x767676, 0x777777, 0xabcdef, 0xffffff] {
            let ink = theme::legible_foreground(base, base);
            assert!(theme::contrast(gpui::rgb(ink), gpui::rgb(base)) >= 4.5);
        }
    }

    #[test]
    fn edited_colors_persist_by_profile_and_scheme_and_reach_the_pty_palette() {
        use theme::custom::Slot;
        let mut prefs = Preferences::default();
        prefs.settings_page = Page::Colors;
        let scheme = prefs.scheme;
        let edits = prefs.custom_colors.entry(scheme).or_default();
        edits.preset.insert(Slot::Blue, 0x314159);
        edits.preset.insert(Slot::Background, 0x192433);
        edits.light.insert(Slot::Accent, 0x305501);
        edits.bright_bold = Some(false);
        let mut saved = Preferences::decode(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(saved.settings_page, Page::Colors);
        assert_eq!(saved.custom_colors[&scheme].light[&Slot::Accent], 0x305501);
        assert_eq!(super::super::paint::palette_for(4, &saved), 0x314159);
        assert_eq!(super::super::paint::palette_for(257, &saved), 0x192433);
        assert!(!saved.colors().bright_bold);
        saved.set_scheme(5);
        assert_eq!(saved.colors().base, theme::scheme(5).base);
        saved.set_scheme(scheme);
        assert_eq!(saved.colors().base, 0x192433);
        saved.selected = saved.remote_default_index();
        saved.set_scheme(scheme);
        assert_eq!(saved.colors().base, theme::scheme(scheme).base);
        assert_eq!(
            saved.colors().bright_bold,
            theme::scheme(scheme).bright_bold
        );
        assert!(!saved.custom_colors.contains_key(&scheme));
        saved.selected = saved.local_default_index();
        assert_eq!(saved.colors().ansi[4], 0x314159);
    }

    #[test]
    fn new_graphite_workspace_preserves_saved_appearance_and_legacy_palettes() {
        let new = Preferences::default();
        assert_eq!(new.ui_appearance, theme::UiAppearance::Terminal);
        assert_eq!(
            (new.scheme, new.font_size, new.percent()),
            (theme::GRAPHITE, 14, 0)
        );
        let saved = Preferences::decode(br#"{"ui_appearance":"system","profiles":[{"scheme":4,"font_size":12,"transparency":5}]}"#).unwrap();
        assert_eq!(saved.ui_appearance, theme::UiAppearance::System);
        assert_eq!(
            (saved.scheme, saved.font_size, saved.percent()),
            (theme::ITERM, 12, 5)
        );
        assert_eq!(new.settings_page, Page::Appearance);
        for data in [
            r#"{"scheme":3}"#,
            r#"{"profiles":[{"scheme":3}],"themed_profiles":true}"#,
        ] {
            let old = Preferences::decode(data.as_bytes()).unwrap();
            assert_eq!(old.ui_appearance, theme::UiAppearance::Terminal);
            assert_eq!(old.scheme, 3);
            assert_eq!(old.settings_page, Page::Appearance);
            let saved = Preferences::decode(&serde_json::to_vec(&old).unwrap()).unwrap();
            assert_eq!(saved.ui_appearance, theme::UiAppearance::Terminal);
            assert_eq!(saved.colors().name, "纸白");
        }
    }

    #[test]
    fn interface_and_category_survive_profile_changes() {
        let mut prefs = Preferences::default();
        prefs.ui_appearance = theme::UiAppearance::Light;
        prefs.settings_page = Page::Shortcuts;
        prefs.scheme = 1;
        prefs.selected = 1;
        prefs.scheme = 3;
        let saved = serde_json::to_value(&prefs).unwrap();
        assert_eq!(saved["ui_appearance"], "light");
        assert_eq!(saved["settings_page"], "shortcuts");
        let mut loaded = Preferences::decode(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(loaded.scheme, 3);
        loaded.selected = 0;
        assert_eq!(loaded.scheme, 1);
        assert_eq!(loaded.ui_appearance, theme::UiAppearance::Light);
        assert_eq!(loaded.settings_page, Page::Shortcuts);

        let unknown = Preferences::decode(
            br#"{"ui_appearance":"future","settings_page":"future","scheme":2}"#,
        )
        .unwrap();
        assert_eq!(unknown.ui_appearance, theme::UiAppearance::System);
        assert_eq!(unknown.settings_page, Page::Appearance);
        assert_eq!(unknown.scheme, 2);
    }

    #[test]
    fn iterm_upgrade_keeps_existing_profiles_and_respects_later_choices() {
        let legacy = br#"{"profiles":[{"scheme":3,"font":"Menlo","font_size":16}]}"#;
        let mut p = Preferences::decode(legacy).unwrap().upgrade_themes();
        assert_eq!(p.profiles.len(), 2);
        assert_eq!(p.profiles[0].scheme, 3);
        assert_eq!(p.selected, 0);
        assert_eq!(p.scheme, 3);
        assert_eq!(p.local_default_index(), 0);
        assert_eq!(p.profiles[1].scheme, theme::ITERM);
        p.selected = 1;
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
        assert_eq!(p.profiles[0].name, theme::scheme(theme::ITERM).name);
        assert_eq!(p.profiles[1].name, theme::scheme(1).name);
        p.selected = 1;
        p.transparency = 49;
        let mut p = Preferences::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(p.transparency, 49);
        p.selected = 0;
        assert_eq!(p.transparency, 67);
        assert!(p.blur);
    }

    #[test]
    fn ssh_then_new_local_tab_uses_its_own_defaults_and_matching_rules() {
        use std::sync::Arc;
        let mut prefs = Preferences::default();
        let ssh = |name: &str| {
            Action::Ssh(
                vec![],
                Arc::new(core_model::SftpProfile::new(name)),
                None,
                None,
            )
        };
        prefs.profiles[2].match_host = "prod-*".into();
        prefs.profiles[2].match_path = "/srv/dev".into();
        for (host, expected) in [("staging", 1), ("prod-db", 2)] {
            prefs.selected = prefs.launch_profile(&ssh(host), None);
            assert_eq!(prefs.selected, expected);
            assert_eq!(prefs.launch_profile(&Action::Split(false), None), expected);
            assert_eq!(prefs.launch_profile(&Action::Tab, None), 0);
            assert_eq!(
                prefs.launch_profile(&Action::Tab, Some(Path::new("/srv/dev/sub"))),
                2
            );
            assert_eq!(
                prefs.launch_profile(&Action::Tab, Some(Path::new("/srv/other"))),
                0
            );
            assert_eq!(prefs.launch_profile(&ssh("staging"), None), 1);
        }
    }

    #[test]
    fn default_roles_survive_edits_serialization_and_removal() {
        let mut prefs = Preferences::default();
        let custom = prefs.add_profile();
        prefs.name = "开发".into();
        prefs.set_default_profile(false, custom);
        prefs.set_default_profile(true, 2);
        prefs.set_default_profile(false, 99);
        prefs.selected = 1;
        prefs.name = "远端".into();
        let mut p = Preferences::decode(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(p.local_default_index(), custom);
        assert_eq!(p.remote_default_index(), 2);
        assert_eq!(p.profiles[1].name, "远端");
        p.remove_profile(0);
        assert_eq!(p.local_default_index(), custom - 1);
        assert_eq!(p.remote_default_index(), 1);
        assert_eq!(p.profiles[p.local_default_index()].name, "开发");
        p.remove_profile(1);
        assert_eq!(p.remote_default_index(), p.local_default_index());
        p.remove_profile(p.local_default_index());
        assert_eq!((p.local_default_index(), p.remote_default_index()), (0, 0));
    }

    #[test]
    fn preset_names_follow_palettes_and_preserve_custom_legacy_names() {
        let legacy = r#"{"selected":1,"profiles":[
            {"name":"本地","scheme":4},{"name":"远端","scheme":0},
            {"name":"演示","scheme":2},{"name":"工作站","scheme":1},
            {"scheme":3}
        ]}"#;
        let mut p = Preferences::decode(legacy.as_bytes())
            .unwrap()
            .upgrade_themes();
        assert_eq!(p.launch_profile(&Action::Tab, None), 0);
        assert_eq!(p.remote_default_index(), 1);
        for i in [0, 1, 2, 4, 5] {
            let profile = &p.profiles[i];
            assert_eq!(profile.name, theme::scheme(profile.scheme).name);
        }
        p.set_scheme(1);
        assert_eq!(p.name, theme::scheme(1).name);
        p.selected = 3;
        p.set_scheme(4);
        assert_eq!(p.name, "工作站");
        p.set_scheme(usize::MAX);
        assert_eq!(p.scheme, 4);
        assert_eq!(
            Preferences::default()
                .profiles
                .iter()
                .map(|p| p.scheme)
                .collect::<Vec<_>>(),
            [theme::GRAPHITE, 1, 2]
        );
    }

    #[test]
    fn profile_change_updates_history_on_all_existing_panes() {
        use super::super::{Layout, Pane, Session, Tab};
        use alacritty_terminal::{grid::Dimensions, vte::ansi::Processor};
        use std::io::Write;
        let mut prefs = Preferences::default();
        prefs.profiles[0].scrollback = 1000;
        let remote = prefs.remote_default_index();
        prefs.profiles[remote].scrollback = 50000;
        let mut tab = Tab {
            mcp_id: uuid::Uuid::new_v4(),
            profile: 0,
            name: None,
            panes: vec![],
            active: 0,
            layout: Layout::Pane(0),
        };
        for id in 0..2 {
            let (stream, mut peer) = crate::terminal::host::stream_pair();
            peer.write_all(&0u32.to_be_bytes()).unwrap();
            let (session, mut rx) =
                Session::connect(uuid::Uuid::new_v4(), stream, false, prefs.scrollback).unwrap();
            rx.blocking_recv().unwrap();
            tab.panes.push(Pane {
                event_owner: Default::default(),
                id,
                session,
                mcp_id: uuid::Uuid::new_v4(),
                shell: Default::default(),
                remote: None,
                inferred_remote: None,
                profile_route: Default::default(),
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
    fn mcp_is_off_for_legacy_files_and_survives_restarts() {
        let mut prefs = Preferences::decode(br#"{"transparency":22}"#).unwrap();
        assert!(!prefs.mcp_enabled);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("terminal.json");
        for enabled in [true, false] {
            prefs.mcp_enabled = enabled;
            write_json(path.clone(), &prefs).unwrap();
            prefs = Preferences::decode(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(prefs.mcp_enabled, enabled);
        }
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

    #[test]
    fn replacing_saved_preferences_leaves_one_complete_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("terminal.json");
        for enabled in [true, false] {
            write_json(path.clone(), &enabled).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(serde_json::from_slice::<bool>(&bytes).unwrap(), enabled);
        }
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
