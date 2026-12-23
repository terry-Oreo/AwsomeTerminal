use super::{Chord, Shortcuts};
use gpui::Keystroke;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::terminal) enum MappingKind {
    Text,
    Sequence,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub(in crate::terminal) struct Mapping {
    pub chord: Chord,
    pub kind: MappingKind,
    pub value: String,
}

impl Mapping {
    pub const MAX_CHARS: usize = 1024;

    /// Plain text is literal. Only the sequence editor can emit control bytes,
    /// and even there they must be explicitly escaped in the source string.
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        if self.value.is_empty() {
            return Err(tf!("请输入映射内容", "Enter a value for the mapping"));
        }
        if self.value.chars().nth(Self::MAX_CHARS).is_some() {
            return Err(tf!(
                "映射内容不能超过 {} 个字符",
                "A mapping can contain up to {} characters",
                Self::MAX_CHARS
            ));
        }
        if self
            .value
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return Err(tf!(
                "请输入单行文本。发送控制字符时请使用转义序列。",
                "Use a single line. Escape control characters in sequence mode."
            ));
        }
        if self.kind == MappingKind::Text {
            return Ok(self.value.as_bytes().to_vec());
        }

        let mut input = self.value.bytes();
        let mut output = Vec::with_capacity(self.value.len());
        while let Some(byte) = input.next() {
            if byte != b'\\' {
                output.push(byte);
                continue;
            }
            output.push(match input.next() {
                Some(b'\\') => b'\\',
                Some(b'e') => 0x1b,
                Some(b'r') => b'\r',
                Some(b'n') => b'\n',
                Some(b't') => b'\t',
                Some(b'b') => 0x08,
                Some(b'x') => {
                    let mut digit = || input.next().and_then(|b| char::from(b).to_digit(16));
                    let (Some(high), Some(low)) = (digit(), digit()) else {
                        return Err(tf!(
                            r"\x 后需要两位十六进制数字",
                            r"Use two hexadecimal digits after \x"
                        ));
                    };
                    (high * 16 + low) as u8
                }
                _ => {
                    return Err(tf!(
                        r"无效转义。支持 \\, \e, \r, \n, \t, \b 和 \xNN",
                        r"Invalid escape. Use \\, \e, \r, \n, \t, \b or \xNN"
                    ));
                }
            });
        }
        Ok(output)
    }
}

// Decode rows independently so a malformed mapping cannot invalidate terminal.json.
pub(super) fn read<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Mapping>, D::Error> {
    let serde_json::Value::Array(rows) = serde_json::Value::deserialize(d)? else {
        return Ok(Vec::new());
    };
    Ok(rows
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

impl Shortcuts {
    pub const MAX_MAPPINGS: usize = 128;

    pub fn mapping(&self, ks: &Keystroke) -> Option<&Mapping> {
        let chord = Chord::capture(ks)?;
        self.mappings.iter().find(|m| m.chord == chord)
    }

    pub fn mapping_conflict(&self, editing: Option<usize>, chord: &Chord) -> Option<String> {
        if !chord.supported() || (chord.key == "=" && chord.shift && !chord.ctrl && !chord.alt) {
            return Some(tf!("不支持此组合键", "Unsupported shortcut"));
        }
        self.key_conflict(None, editing, chord, self.global_hotkey)
    }

    pub fn put_mapping(&mut self, editing: Option<usize>, mapping: Mapping) -> Result<(), String> {
        if let Some(error) = self.mapping_conflict(editing, &mapping.chord) {
            return Err(error);
        }
        mapping.bytes()?;
        if let Some(index) = editing {
            let existing = self.mappings.get_mut(index).ok_or_else(|| {
                tf!(
                    "此映射已删除，请重新添加",
                    "Mapping removed. Add a new one."
                )
            })?;
            *existing = mapping;
        } else if self.mappings.len() < Self::MAX_MAPPINGS {
            self.mappings.push(mapping);
        } else {
            return Err(tf!(
                "最多支持 {} 条映射",
                "You can add up to {} mappings",
                Self::MAX_MAPPINGS
            ));
        }
        Ok(())
    }

    pub fn reset_actions(&mut self) -> Result<(), String> {
        let mut defaults = Self::default();
        for mapping in &self.mappings {
            if defaults
                .bindings
                .iter()
                .flatten()
                .any(|key| key == &mapping.chord)
            {
                return Err(tf!(
                    "请先更改使用默认快捷键 {} 的按键映射",
                    "Change the input mapping using {} before restoring defaults",
                    mapping.chord.label()
                ));
            }
        }
        defaults.mappings = std::mem::take(&mut self.mappings);
        *self = defaults;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{Preferences, shortcuts::COMMANDS};
    use serde_json::json;

    fn key(name: &'static str) -> Keystroke {
        Keystroke::parse(name).unwrap()
    }

    fn text(name: &'static str, value: &str) -> Mapping {
        Mapping {
            chord: Chord::capture(&key(name)).unwrap(),
            kind: MappingKind::Text,
            value: value.into(),
        }
    }

    #[test]
    fn literal_text_never_inserts_return_or_decodes_escapes() {
        let mut mapping = text("cmd-b", r"  你好 \r\n\e[A\x00 ");
        assert_eq!(mapping.bytes().unwrap(), mapping.value.as_bytes());
        mapping.kind = MappingKind::Sequence;
        assert_eq!(mapping.bytes().unwrap(), "  你好 \r\n\x1b[A\0 ".as_bytes());
        mapping.value = r"\\\t\b\xFF\x1b[1;5D".into();
        assert_eq!(mapping.bytes().unwrap(), b"\\\t\x08\xff\x1b[1;5D");
        for invalid in [r"\x", r"\x1", r"\xGf", r"\x中", r"\u", "\\"] {
            mapping.value = invalid.into();
            assert!(mapping.bytes().is_err());
        }
        for mode in [MappingKind::Text, MappingKind::Sequence] {
            mapping.kind = mode;
            for invalid in ["", "\r", "a\nb", "a\x1b", "\t", "\u{2028}", "\u{2029}"] {
                mapping.value = invalid.into();
                assert!(mapping.bytes().is_err());
            }
            mapping.value = "中".repeat(Mapping::MAX_CHARS);
            assert!(mapping.bytes().is_ok());
            mapping.value.push('x');
            assert!(mapping.bytes().is_err());
        }
    }

    #[test]
    fn reject_shortcut_conflicts_in_both_directions_and_keep_previous_values() {
        let mut keys = Shortcuts::default();
        keys.global_hotkey = 1;
        for taken in ["cmd-q", "cmd-t", "cmd-l", "cmd-v", "cmd-ctrl-alt-t"] {
            assert!(keys.put_mapping(None, text(taken, "a")).is_err());
        }
        let original = text("cmd-alt-b", "private content");
        keys.put_mapping(None, original.clone()).unwrap();
        let collision = keys.conflict(None, &original.chord, 1).unwrap();
        assert!(!collision.contains(&original.value));
        assert!(keys.conflict(Some(0), &original.chord, 1).is_some());
        assert!(keys.put_mapping(None, original.clone()).is_err());
        assert!(keys.put_mapping(Some(1), text("cmd-b", "new")).is_err());
        assert!(keys.put_mapping(Some(0), text("cmd-t", "new")).is_err());
        assert!(keys.mapping(&key("cmd-alt-b")) == Some(&original));
        assert!(keys.mapping(&key("alt-b")).is_none());
        keys.put_mapping(Some(0), text("cmd-alt-b", "updated"))
            .unwrap();
        assert_eq!(keys.mapping(&key("cmd-alt-b")).unwrap().value, "updated");
        keys.put_mapping(Some(0), text("cmd-b", "moved")).unwrap();
        assert!(keys.mapping(&key("cmd-alt-b")).is_none());
        keys.reset_actions().unwrap();
        assert_eq!(keys.global_hotkey, 0);
        assert_eq!(keys.mapping(&key("cmd-b")).unwrap().value, "moved");
        let tab = COMMANDS.iter().position(|s| s.id == "tab").unwrap();
        keys.set(tab, None);
        keys.put_mapping(None, text("cmd-t", "in use")).unwrap();
        assert!(keys.reset_actions().is_err());
        assert_eq!(keys.mapping(&key("cmd-t")).unwrap().value, "in use");
        assert!(keys.get(tab).is_none());
    }

    #[test]
    fn full_mapping_list_allows_edits_but_rejects_extra_rows() {
        let make = |i: usize| Mapping {
            chord: Chord {
                key: format!("f{}", i % 20 + 1),
                shift: i / 20 & 1 != 0,
                ctrl: i / 20 & 2 != 0,
                alt: i / 20 & 4 != 0,
            },
            kind: MappingKind::Text,
            value: i.to_string(),
        };
        let mut keys = Shortcuts::default();
        for index in 0..Shortcuts::MAX_MAPPINGS {
            keys.put_mapping(None, make(index)).unwrap();
        }
        let next = make(Shortcuts::MAX_MAPPINGS);
        assert!(keys.put_mapping(None, next.clone()).is_err());
        keys.put_mapping(Some(0), next.clone()).unwrap();
        assert!(keys.mappings[0] == next);
        assert_eq!(keys.mappings.len(), Shortcuts::MAX_MAPPINGS);
    }

    #[test]
    fn mapping_load_is_independent_of_legacy_shortcuts_and_bad_rows() {
        let old = json!({"global_hotkey":1,"shortcuts":["b","w","d","D","u","f","F","j"]});
        let mut data = old.clone();
        data["input_mappings"] = json!([
            null,
            {"kind":"unknown", "chord":{"key":"t"}, "value":"ignored"},
            {"kind":"text", "chord":{"key":"bogus"}, "value":"ignored"},
            {"kind":"sequence", "chord":{"key":"t"}, "value":r"\x"},
            text("cmd-b", "used by new tab"),
            text("cmd-ctrl-alt-t", "used by global"),
            text("cmd-t", "已改键"),
            text("cmd-t", "duplicate"),
            {"kind":"sequence","chord":{"key":"g","alt":true},"value":r"\e[A"}
        ]);
        let prefs: Preferences = serde_json::from_value(data).unwrap();
        assert_eq!(prefs.shortcuts.mappings.len(), 2);
        assert_eq!(prefs.shortcuts.global_hotkey, 1);
        assert!(prefs.shortcuts.action(&key("cmd-b"), false).is_some());
        assert_eq!(
            prefs.shortcuts.mapping(&key("cmd-t")).unwrap().value,
            "已改键"
        );
        assert_eq!(
            prefs
                .shortcuts
                .mapping(&key("cmd-alt-g"))
                .unwrap()
                .bytes()
                .unwrap(),
            b"\x1b[A"
        );
        let saved = serde_json::to_value(&prefs).unwrap();
        assert_eq!(saved["shortcuts"], old["shortcuts"]);
        let reloaded: Preferences = serde_json::from_value(saved).unwrap();
        assert!(reloaded.shortcuts.mappings == prefs.shortcuts.mappings);
        let mut malformed = old;
        malformed["input_mappings"] = json!({"broken":true});
        let mut restored: Preferences = serde_json::from_value(malformed).unwrap();
        assert!(restored.shortcuts.mappings.is_empty());
        assert_eq!(restored.shortcuts.global_hotkey, 1);
        restored
            .shortcuts
            .put_mapping(None, text("cmd-t", "new"))
            .unwrap();
        restored.shortcuts.mappings.remove(0);
        assert!(
            serde_json::to_value(restored)
                .unwrap()
                .get("input_mappings")
                .is_none()
        );
    }
}
