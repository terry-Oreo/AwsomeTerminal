//! The recorder, key dispatch and button hints all use this table. IDs, unlike
//! labels and display order, are stable across languages and releases.
use super::{Action, hotkey, tools::Tool};
use crate::i18n::tr;
use gpui::Keystroke;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod mappings;
pub(super) use mappings::{Mapping, MappingKind};

pub(super) struct Command {
    pub id: &'static str,
    pub group: &'static str,
    pub name: &'static str,
    default: &'static str,
    action: Action,
}

const fn command(
    id: &'static str,
    group: &'static str,
    name: &'static str,
    default: &'static str,
    action: Action,
) -> Command {
    Command {
        id,
        group,
        name,
        default,
        action,
    }
}

#[rustfmt::skip]
pub(super) const COMMANDS: &[Command] = &[
    command("tab", "标签与窗口", "新建标签", "cmd-t", Action::Tab),
    command("close", "标签与窗口", "关闭分屏或标签", "cmd-w", Action::Close),
    command("prev_tab", "标签与窗口", "上一个标签", "cmd-shift-[", Action::CycleTab(false)),
    command("next_tab", "标签与窗口", "下一个标签", "cmd-shift-]", Action::CycleTab(true)),
    command("workspaces", "标签与窗口", "命名工作区…", "", Action::NamedLayouts),
    command("split_right", "分屏与外观", "左右分屏", "cmd-d", Action::Split(false)),
    command("split_down", "分屏与外观", "上下分屏", "cmd-shift-d", Action::Split(true)),
    command("prev_pane", "分屏与外观", "上一个分屏", "cmd-[", Action::CyclePane(false)),
    command("next_pane", "分屏与外观", "下一个分屏", "cmd-]", Action::CyclePane(true)),
    command("maximize", "分屏与外观", "放大或还原分屏", "cmd-enter", Action::Maximize),
    command("transparent", "分屏与外观", "切换透明背景", "cmd-u", Action::Toggle),
    command("zoom_in", "分屏与外观", "增大字号", "cmd-=", Action::Zoom(1)),
    command("zoom_out", "分屏与外观", "减小字号", "cmd--", Action::Zoom(-1)),
    command("reset_zoom", "分屏与外观", "重置字号", "cmd-0", Action::ResetZoom),
    command("find", "查找与编辑", "终端内查找", "cmd-f", Action::Find),
    command("search", "查找与编辑", "全局搜索", "cmd-shift-g", Action::Tool(Tool::Global)),
    command("history", "查找与编辑", "命令历史", "cmd-r", Action::Tool(Tool::History)),
    command("directories", "查找与编辑", "目录历史", "cmd-shift-p", Action::Tool(Tool::Dirs)),
    command("complete", "查找与编辑", "单词补全", "cmd-;", Action::Tool(Tool::Complete)),
    command("paste_history", "查找与编辑", "粘贴历史", "cmd-shift-h", Action::Tool(Tool::PasteHistory)),
    command("edit_paste", "查找与编辑", "粘贴前编辑", "cmd-shift-v", Action::EditPaste),
    command("copy_mode", "查找与编辑", "复制模式", "cmd-shift-c", Action::CopyMode),
    command("prev_prompt", "查找与编辑", "上一个提示符", "cmd-shift-up", Action::PromptPrev),
    command("next_prompt", "查找与编辑", "下一个提示符", "cmd-shift-down", Action::PromptNext),
    command("select_output", "查找与编辑", "选择命令输出", "cmd-shift-l", Action::SelectOutput),
    command("clear", "查找与编辑", "清屏", "cmd-k", Action::ClearScreen),
    command("files", "连接与传输", "切换文件传输", "cmd-shift-f", Action::Files),
    command("edit_location", "连接与传输", "编辑地址栏", "cmd-l", Action::EditLocation),
    command("progress", "连接与传输", "显示或隐藏传输进度", "cmd-j", Action::Progress),
    command("bookmarks", "连接与传输", "连接书签", "", Action::Bookmarks),
    command("sidebar", "连接与传输", "SSH 侧栏", "cmd-alt-s", Action::Sidebar),
    command("remote_files", "连接与传输", "打开远端目录", "cmd-shift-o", Action::RemoteFiles),
    command("integrate", "连接与传输", "Shell 集成", "cmd-shift-i", Action::Tool(Tool::Integrate)),
    command("broadcast", "连接与传输", "批量命令广播…", "", Action::Broadcast),
    command("tmux", "连接与传输", "SSH 与 tmux…", "", Action::Tmux),
    command("select_tab_1", "标签定位", "切换到第 1 个标签", "cmd-1", Action::Select(0)),
    command("select_tab_2", "标签定位", "切换到第 2 个标签", "cmd-2", Action::Select(1)),
    command("select_tab_3", "标签定位", "切换到第 3 个标签", "cmd-3", Action::Select(2)),
    command("select_tab_4", "标签定位", "切换到第 4 个标签", "cmd-4", Action::Select(3)),
    command("select_tab_5", "标签定位", "切换到第 5 个标签", "cmd-5", Action::Select(4)),
    command("select_tab_6", "标签定位", "切换到第 6 个标签", "cmd-6", Action::Select(5)),
    command("select_tab_7", "标签定位", "切换到第 7 个标签", "cmd-7", Action::Select(6)),
    command("select_tab_8", "标签定位", "切换到第 8 个标签", "cmd-8", Action::Select(7)),
    command("select_tab_9", "标签定位", "切换到第 9 个标签", "cmd-9", Action::Select(8)),
];

impl Command {
    pub fn default_key(&self) -> Option<Chord> {
        (!self.default.is_empty()).then(|| {
            Chord::capture(&Keystroke::parse(self.default).expect("default shortcut")).unwrap()
        })
    }

    fn available_on(&self, files: bool) -> bool {
        match self.action {
            Action::EditLocation => files,
            Action::Tab
            | Action::Close
            | Action::CycleTab(_)
            | Action::Select(_)
            | Action::Files
            | Action::Find
            | Action::Bookmarks
            | Action::Progress
            | Action::Sidebar
            | Action::NamedLayouts => true,
            _ => !files,
        }
    }
}

// Command is always required to keep ordinary typing and Ctrl/Option shell input intact.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct Chord {
    key: String,
    #[serde(default)]
    ctrl: bool,
    #[serde(default)]
    alt: bool,
    #[serde(default)]
    shift: bool,
}

impl Chord {
    pub fn capture(ks: &Keystroke) -> Option<Self> {
        let m = ks.modifiers;
        if !m.platform || m.function {
            return None;
        }
        let mut key = ks.key.to_ascii_lowercase();
        let mut shift = m.shift;
        // GPUI on macOS folds Shift into punctuation, e.g. Shift+[ becomes {.
        const SHIFTED: &str = r#"~!@#$%^&*()_+{}|:"<>?"#;
        const BASE: &str = r#"`1234567890-=[]\;',./"#;
        if key.len() == 1
            && let Some(i) = SHIFTED.find(&key)
        {
            key = BASE[i..i + 1].to_owned();
            shift = true;
        }
        // ⌘+ and ⌘= have always shared the same zoom command.
        if key == "=" && !m.control && !m.alt {
            shift = false;
        }
        let chord = Self {
            key,
            ctrl: m.control,
            alt: m.alt,
            shift,
        };
        chord.supported().then_some(chord)
    }

    fn supported(&self) -> bool {
        let key = self.key.as_str();
        (key.len() == 1
            && (key.as_bytes()[0].is_ascii_lowercase()
                || key.as_bytes()[0].is_ascii_digit()
                || r#"`-=[]\;',./"#.contains(key)))
            || matches!(key, "enter" | "space" | "up" | "down" | "left" | "right")
            || key
                .strip_prefix('f')
                .is_some_and(|n| !n.starts_with('0') && matches!(n.parse::<u8>(), Ok(1..=20)))
    }

    fn reserved(&self) -> bool {
        let key = self.key.as_str();
        (!self.ctrl
            && !self.alt
            && !self.shift
            && matches!(key, "a" | "c" | "v" | "q" | "h" | "m" | "," | "space" | "`"))
            || (!self.ctrl && self.alt && !self.shift && matches!(key, "i" | "h" | "m" | "space"))
            || (!self.ctrl && !self.alt && self.shift && matches!(key, "q" | "`" | "3" | "4" | "5"))
            || (self.ctrl && !self.alt && !self.shift && matches!(key, "q" | "space"))
    }

    pub fn from_global(choice: u32) -> Option<Self> {
        let (key, ctrl, alt, shift) = hotkey::decode(choice)?;
        Some(Self {
            key: key.to_owned(),
            ctrl,
            alt,
            shift,
        })
    }

    pub fn global(&self) -> Option<u32> {
        hotkey::encode(&self.key, self.ctrl, self.alt, self.shift)
    }

    pub fn label(&self) -> String {
        let mut label = String::new();
        if self.ctrl {
            label.push('⌃');
        }
        if self.alt {
            label.push('⌥');
        }
        if self.shift {
            label.push('⇧');
        }
        label.push('⌘');
        match self.key.as_str() {
            "space" => label.push_str("Space"),
            "enter" => label.push('↩'),
            "left" => label.push('←'),
            "right" => label.push('→'),
            "up" => label.push('↑'),
            "down" => label.push('↓'),
            _ => label.push_str(&self.key.to_ascii_uppercase()),
        }
        label
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "Saved", into = "Saved")]
pub(super) struct Shortcuts {
    bindings: Vec<Option<Chord>>,
    pub global_hotkey: u32,
    pub mappings: Vec<Mapping>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            bindings: COMMANDS.iter().map(Command::default_key).collect(),
            global_hotkey: 0,
            mappings: Vec::new(),
        }
    }
}

impl Shortcuts {
    pub fn get(&self, index: usize) -> Option<&Chord> {
        self.bindings[index].as_ref()
    }

    pub fn hint(&self, id: &str, label: &str) -> String {
        COMMANDS
            .iter()
            .position(|spec| spec.id == id)
            .and_then(|index| self.get(index))
            .map_or_else(
                || label.to_owned(),
                |key| format!("{label}    {}", key.label()),
            )
    }

    pub fn action(&self, ks: &Keystroke, files: bool) -> Option<Action> {
        let chord = Chord::capture(ks)?;
        let index = self
            .bindings
            .iter()
            .position(|entry| entry.as_ref() == Some(&chord))?;
        let command = &COMMANDS[index];
        command.available_on(files).then(|| command.action.clone())
    }

    pub fn conflict(&self, index: Option<usize>, chord: &Chord, global: u32) -> Option<String> {
        // A missing command index means the global shortcut itself is being edited.
        self.key_conflict(index, None, chord, if index.is_some() { global } else { 0 })
    }

    fn key_conflict(
        &self,
        command: Option<usize>,
        mapping: Option<usize>,
        chord: &Chord,
        global: u32,
    ) -> Option<String> {
        if chord.reserved() {
            return Some(tf!(
                "{} 是系统或应用保留键",
                "{} is reserved by macOS or OreoTerm",
                chord.label()
            ));
        }
        if self
            .mappings
            .iter()
            .enumerate()
            .any(|(i, m)| Some(i) != mapping && &m.chord == chord)
        {
            return Some(tf!(
                "{} 已用于其他按键映射",
                "{} is already used by an input mapping",
                chord.label()
            ));
        }
        let other = if Chord::from_global(global).as_ref() == Some(chord) {
            tr("全局呼出窗口")
        } else {
            let (i, _) = self
                .bindings
                .iter()
                .enumerate()
                .find(|(i, key)| Some(*i) != command && key.as_ref() == Some(chord))?;
            tr(COMMANDS[i].name)
        };
        Some(tf!(
            "{} 已用于「{other}」",
            "{} is already assigned to {other}",
            chord.label()
        ))
    }

    pub fn set(&mut self, index: usize, key: Option<Chord>) {
        self.bindings[index] = key;
    }

    pub fn valid(&self) -> bool {
        self.bindings.iter().enumerate().all(|(i, key)| {
            key.as_ref()
                .is_none_or(|k| k.supported() && !k.reserved() && !self.bindings[..i].contains(key))
        })
    }
}

// Preserve the historic 8-character field so older installations can still
// open terminal.json. Store additional bindings by ID, never by display order.
const LEGACY: [&str; 8] = [
    "tab",
    "close",
    "split_right",
    "split_down",
    "transparent",
    "find",
    "files",
    "progress",
];
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved {
    shortcuts: Vec<char>,
    global_hotkey: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_hotkey: Option<u32>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    key_bindings: BTreeMap<String, Option<Chord>>,
    #[serde(
        default,
        deserialize_with = "mappings::read",
        skip_serializing_if = "Vec::is_empty"
    )]
    input_mappings: Vec<Mapping>,
}

impl From<Saved> for Shortcuts {
    fn from(mut saved: Saved) -> Self {
        let mut keys = Self::default();
        let mut location_default = None;
        for (i, spec) in COMMANDS.iter().enumerate() {
            if let Some(key) = saved.key_bindings.remove(spec.id) {
                keys.bindings[i] = key;
            } else if matches!(spec.action, Action::EditLocation) {
                location_default = Some(i);
            } else if saved.shortcuts.len() == LEGACY.len()
                && let Some(n) = LEGACY.iter().position(|id| *id == spec.id)
                && saved.shortcuts[n].is_ascii_alphabetic()
            {
                let c = saved.shortcuts[n];
                keys.bindings[i] = Some(Chord {
                    key: c.to_ascii_lowercase().to_string(),
                    shift: c.is_ascii_uppercase(),
                    ctrl: false,
                    alt: false,
                });
            }
        }
        // New global shortcuts live separately because previous versions
        // decode global_hotkey as u8 and reject the whole file on overflow.
        let global = saved
            .custom_hotkey
            .unwrap_or(u32::from(saved.global_hotkey));
        // Older settings may already use ⌘L. In that case leave only the new
        // action unassigned instead of invalidating the user's entire keymap.
        if let Some(i) = location_default
            && let Some(key) = keys.get(i)
            && keys.conflict(Some(i), key, global).is_some()
        {
            keys.set(i, None);
        }
        if let Some(chord) = Chord::from_global(global)
            && keys.conflict(None, &chord, 0).is_none()
        {
            keys.global_hotkey = global;
        }
        // A bad row must not discard the user's other preferences or displace
        // an existing global or app shortcut. The first valid mapping wins.
        for mapping in saved.input_mappings {
            if keys.mappings.len() == Self::MAX_MAPPINGS {
                break;
            }
            let _ = keys.put_mapping(None, mapping);
        }
        keys
    }
}

impl From<Shortcuts> for Saved {
    fn from(keys: Shortcuts) -> Self {
        let mut saved = Saved {
            shortcuts: "twdDufFj".chars().collect(),
            input_mappings: keys.mappings,
            ..Default::default()
        };
        if keys.global_hotkey <= 3 {
            saved.global_hotkey = keys.global_hotkey as u8;
        } else {
            saved.custom_hotkey = Some(keys.global_hotkey);
        }
        for (i, spec) in COMMANDS.iter().enumerate() {
            let key = &keys.bindings[i];
            if let Some(n) = LEGACY.iter().position(|id| *id == spec.id)
                && let Some(k) = key
                && !k.ctrl
                && !k.alt
                && k.key.len() == 1
                && k.key.as_bytes()[0].is_ascii_alphabetic()
            {
                let c = k.key.as_bytes()[0] as char;
                saved.shortcuts[n] = if k.shift { c.to_ascii_uppercase() } else { c };
            } else if *key != spec.default_key() {
                saved.key_bindings.insert(spec.id.to_owned(), key.clone());
            }
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Preferences;

    fn press(key: &'static str) -> Keystroke {
        Keystroke::parse(key).unwrap()
    }
    fn index(id: &str) -> usize {
        COMMANDS.iter().position(|spec| spec.id == id).unwrap()
    }
    fn chord(key: &'static str) -> Chord {
        Chord::capture(&press(key)).unwrap()
    }

    #[test]
    fn every_default_and_custom_binding_has_one_dispatch_target() {
        let mut keys = Shortcuts::default();
        assert!(keys.valid());
        for (i, spec) in COMMANDS.iter().enumerate() {
            assert_eq!(i, index(spec.id));
            let replacement = chord("ctrl-alt-cmd-n");
            assert!(keys.conflict(Some(i), &replacement, 0).is_none());
            keys.set(i, Some(replacement));
            for files in [false, true] {
                assert_eq!(
                    keys.action(&press("ctrl-alt-cmd-n"), files).is_some(),
                    spec.available_on(files)
                );
                if !spec.default.is_empty() {
                    assert!(
                        keys.action(&press(spec.default), files).is_none(),
                        "{}",
                        spec.id
                    );
                }
            }
            keys.set(i, None);
            assert!(keys.action(&press("ctrl-alt-cmd-n"), false).is_none());
            keys.set(i, spec.default_key());
        }
    }

    #[test]
    fn numbered_tabs_support_rebinding_and_releasing_their_defaults() {
        let mut keys = Shortcuts::default();
        for (i, digit) in [
            "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
        ]
        .into_iter()
        .enumerate()
        {
            let slot = COMMANDS
                .iter()
                .position(|spec| matches!(spec.action, Action::Select(n) if n==i))
                .unwrap();
            for files in [false, true] {
                assert!(
                    matches!(keys.action(&press(digit), files), Some(Action::Select(n)) if n == i)
                );
            }
            assert!(keys.mapping_conflict(None, &chord(digit)).is_some());
            keys.set(slot, None);
            assert!(keys.mapping_conflict(None, &chord(digit)).is_none());
        }
        keys.set(index("select_tab_3"), Some(chord("cmd-alt-3")));
        keys.put_mapping(
            None,
            Mapping {
                chord: chord("cmd-3"),
                kind: MappingKind::Text,
                value: "logs".into(),
            },
        )
        .unwrap();
        let loaded: Shortcuts =
            serde_json::from_value(serde_json::to_value(keys).unwrap()).unwrap();
        assert!(loaded.valid());
        for files in [false, true] {
            assert!(loaded.action(&press("cmd-1"), files).is_none());
            assert!(loaded.action(&press("cmd-3"), files).is_none());
            assert!(matches!(
                loaded.action(&press("cmd-alt-3"), files),
                Some(Action::Select(2))
            ));
        }
        assert_eq!(loaded.mapping(&press("cmd-3")).unwrap().value, "logs");
    }

    #[test]
    fn find_follows_the_current_workspace_and_its_binding() {
        let mut keys = Shortcuts::default();
        for files in [true, false] {
            assert!(matches!(
                keys.action(&press("cmd-f"), files),
                Some(Action::Find)
            ));
        }
        keys.set(index("find"), Some(chord("cmd-alt-f")));
        for files in [true, false] {
            assert!(keys.action(&press("cmd-f"), files).is_none());
            assert!(matches!(
                keys.action(&press("cmd-alt-f"), files),
                Some(Action::Find)
            ));
        }
    }

    #[test]
    fn location_shortcut_is_exclusive_to_the_file_page_even_after_rebinding() {
        let mut keys = Shortcuts::default();
        let i = index("edit_location");
        assert!(keys.action(&press("cmd-l"), false).is_none());
        assert!(matches!(
            keys.action(&press("cmd-l"), true),
            Some(Action::EditLocation)
        ));
        assert!(matches!(
            keys.action(&press("cmd-shift-l"), false),
            Some(Action::SelectOutput)
        ));
        keys.set(i, Some(chord("cmd-alt-l")));
        let loaded: Shortcuts =
            serde_json::from_value(serde_json::to_value(keys).unwrap()).unwrap();
        assert!(loaded.action(&press("cmd-l"), true).is_none());
        assert!(loaded.action(&press("cmd-alt-l"), false).is_none());
        assert!(matches!(
            loaded.action(&press("cmd-alt-l"), true),
            Some(Action::EditLocation)
        ));
    }

    #[test]
    fn existing_bindings_take_priority_over_the_new_location_default() {
        let global = chord("cmd-ctrl-alt-l").global().unwrap();
        let legacy: Preferences = serde_json::from_value(serde_json::json!({
            "shortcuts": ["l","w","d","D","u","f","F","j"],
            "custom_hotkey": global
        }))
        .unwrap();
        assert!(legacy.shortcuts.valid());
        assert!(legacy.shortcuts.get(index("edit_location")).is_none());
        assert_eq!(legacy.shortcuts.global_hotkey, global);
        for files in [true, false] {
            assert!(matches!(
                legacy.shortcuts.action(&press("cmd-l"), files),
                Some(Action::Tab)
            ));
        }
        let saved = serde_json::to_value(legacy).unwrap();
        assert_eq!(
            saved["key_bindings"]["edit_location"],
            serde_json::Value::Null
        );
        let reloaded: Preferences = serde_json::from_value(saved).unwrap();
        assert_eq!(reloaded.shortcuts.global_hotkey, global);
        assert!(reloaded.shortcuts.valid());

        let mapped: Preferences =
            serde_json::from_str(r#"{"key_bindings":{"tmux":{"key":"l"}},"global_hotkey":2}"#)
                .unwrap();
        assert!(mapped.shortcuts.valid());
        assert!(mapped.shortcuts.action(&press("cmd-l"), true).is_none());
        assert!(matches!(
            mapped.shortcuts.action(&press("cmd-l"), false),
            Some(Action::Tmux)
        ));
        assert_eq!(mapped.shortcuts.global_hotkey, 2);
    }

    #[test]
    fn settings_round_trip_old_and_new_bindings_by_id() {
        let mut prefs: Preferences = serde_json::from_str(
            r#"{"shortcuts":["b","w","d","D","u","f","F","j"],"global_hotkey":1}"#,
        )
        .unwrap();
        let keys = &mut prefs.shortcuts;
        assert!(matches!(
            keys.action(&press("cmd-b"), true),
            Some(Action::Tab)
        ));
        assert!(matches!(
            keys.action(&press("cmd-shift-d"), false),
            Some(Action::Split(true))
        ));
        assert!(keys.action(&press("cmd-d"), true).is_none());
        keys.set(index("split_down"), None);
        keys.set(index("search"), Some(chord("cmd-ctrl-alt-7")));
        keys.set(index("broadcast"), Some(chord("cmd-shift-d")));
        keys.set(index("progress"), Some(chord("cmd-f8")));
        let data = serde_json::to_value(&prefs).unwrap();
        assert_eq!(data["shortcuts"][0], "b");
        assert_eq!(data["shortcuts"].as_array().unwrap().len(), 8);
        assert!(data["key_bindings"]["split_down"].is_null());
        let loaded: Preferences = serde_json::from_value(data).unwrap();
        assert_eq!(loaded.shortcuts.bindings, prefs.shortcuts.bindings);
        assert_eq!(loaded.shortcuts.global_hotkey, 1);
        assert!(loaded.shortcuts.valid());
        assert!(matches!(
            loaded.shortcuts.action(&press("cmd-shift-d"), false),
            Some(Action::Broadcast)
        ));
        assert!(matches!(
            loaded.shortcuts.action(&press("cmd-f8"), true),
            Some(Action::Progress)
        ));
        assert!(loaded.shortcuts.action(&press("cmd-j"), false).is_none());
        assert_eq!(loaded.shortcuts.hint("progress", "test"), "test    ⌘F8");
    }

    #[test]
    fn custom_global_shortcuts_remain_readable_by_legacy_versions() {
        let mut prefs = Preferences::default();
        let key = chord("cmd-alt-ctrl-9");
        prefs.shortcuts.global_hotkey = key.global().unwrap();
        let json = serde_json::to_value(&prefs).unwrap();
        assert_eq!(json["global_hotkey"], 0);
        assert_eq!(json["custom_hotkey"], prefs.shortcuts.global_hotkey);
        let mut loaded: Preferences = serde_json::from_value(json).unwrap();
        assert_eq!(
            loaded.shortcuts.global_hotkey,
            prefs.shortcuts.global_hotkey
        );
        loaded.shortcuts.set(index("tab"), Some(key));
        let conflict: Preferences =
            serde_json::from_value(serde_json::to_value(loaded).unwrap()).unwrap();
        assert_eq!(conflict.shortcuts.global_hotkey, 0);
        assert!(conflict.shortcuts.valid());
    }

    #[test]
    fn macos_folded_symbols_and_aliases_share_one_shortcut() {
        for (key, folded) in [
            ("cmd-shift-[", "cmd-{"),
            ("cmd-shift-]", "cmd-}"),
            ("cmd-shift-2", "cmd-@"),
            ("cmd-shift-/", "cmd-?"),
            ("cmd-=", "cmd-+"),
            ("cmd-shift--", "cmd-_"),
        ] {
            assert_eq!(chord(key), chord(folded), "{folded}");
        }
        assert_ne!(chord("cmd-alt-="), chord("cmd-alt-+"));
        assert_ne!(chord("cmd-d"), chord("cmd-shift-d"));
        let keys = Shortcuts::default();
        assert!(matches!(
            keys.action(&press("cmd-+"), false),
            Some(Action::Zoom(1))
        ));
        assert!(matches!(
            keys.action(&press("cmd--"), false),
            Some(Action::Zoom(-1))
        ));
        assert!(matches!(
            keys.action(&press("cmd-shift-up"), false),
            Some(Action::PromptPrev)
        ));
    }

    #[test]
    fn conflicts_cover_menu_clipboard_global_and_already_bound_keys() {
        let mut keys = Shortcuts::default();
        for key in [
            "cmd-,",
            "cmd-q",
            "cmd-alt-i",
            "cmd-c",
            "cmd-v",
            "cmd-a",
            "cmd-1",
            "cmd-9",
            "cmd-space",
            "cmd-alt-s",
            "cmd-shift-g",
            "cmd-}",
        ] {
            assert!(
                keys.conflict(Some(index("tab")), &chord(key), 0).is_some(),
                "{key}"
            );
        }
        for key in ["ctrl-c", "v", "alt-u", "esc", "enter", "cmd-tab"] {
            assert!(Chord::capture(&press(key)).is_none(), "{key}");
        }
        for key in ["cmd-alt-ctrl-t", "cmd-ctrl-9", "cmd-alt-shift-left"] {
            let binding = chord(key);
            let choice = binding.global().unwrap();
            assert!(
                keys.conflict(Some(index("tab")), &binding, choice)
                    .is_some()
            );
            assert!(keys.conflict(None, &binding, choice).is_none());
            keys.set(index("tab"), Some(binding.clone()));
            assert!(keys.conflict(None, &binding, 0).is_some());
        }
    }
}
