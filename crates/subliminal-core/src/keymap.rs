//! Key bindings: Sublime-style JSON arrays of `{ "keys": [...], "command": ..., "args": ... }`.
//!
//! The modifier `primary` means Cmd on macOS and Ctrl elsewhere, so one default keymap
//! serves every platform.

use serde::Deserialize;
use serde_json::Value;

use crate::settings::strip_json_comments;

pub const DEFAULT_KEYMAP: &str = include_str!("../assets/Default.keymap.json");

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct KeyCombo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Cmd on macOS, the Windows/Super key elsewhere.
    pub logo: bool,
    /// Lowercase key name: "a", "f3", "enter", "up", "[", "space", ...
    pub key: String,
}

impl KeyCombo {
    pub fn parse(s: &str) -> Option<Self> {
        let mut combo = KeyCombo::default();
        let s = s.trim().to_ascii_lowercase();
        // "ctrl++" binds the plus key.
        let (mods, key) = match s.strip_suffix("++") {
            Some(m) => (m, "+"),
            None => match s.rfind('+') {
                Some(i) => (&s[..i], &s[i + 1..]),
                None => ("", s.as_str()),
            },
        };
        for m in mods.split('+').filter(|m| !m.is_empty()) {
            match m {
                "ctrl" | "control" => combo.ctrl = true,
                "alt" | "option" => combo.alt = true,
                "shift" => combo.shift = true,
                "super" | "cmd" | "command" | "win" | "meta" => combo.logo = true,
                "primary" => {
                    if cfg!(target_os = "macos") {
                        combo.logo = true
                    } else {
                        combo.ctrl = true
                    }
                }
                _ => return None,
            }
        }
        if key.is_empty() {
            return None;
        }
        combo.key = normalize_key(key);
        Some(combo)
    }

    /// Human-readable form for menus and the command palette.
    pub fn label(&self) -> String {
        let mac = cfg!(target_os = "macos");
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl {
            parts.push(if mac { "⌃" } else { "Ctrl" }.into());
        }
        if self.alt {
            parts.push(if mac { "⌥" } else { "Alt" }.into());
        }
        if self.shift {
            parts.push(if mac { "⇧" } else { "Shift" }.into());
        }
        if self.logo {
            parts.push(if mac { "⌘" } else { "Super" }.into());
        }
        let key = match self.key.as_str() {
            k if k.len() == 1 => k.to_ascii_uppercase(),
            k => {
                let mut c = k.chars();
                c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
            }
        };
        parts.push(key);
        parts.join(if mac { "" } else { "+" })
    }
}

fn normalize_key(key: &str) -> String {
    match key {
        "return" => "enter",
        "esc" => "escape",
        "del" => "delete",
        "pgup" | "page_up" => "pageup",
        "pgdn" | "page_down" => "pagedown",
        " " => "space",
        "plus" => "+",
        "minus" => "-",
        k => k,
    }
    .to_string()
}

#[derive(Clone, Debug, Deserialize)]
struct RawBinding {
    keys: Vec<String>,
    command: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    context: Vec<String>,
    #[serde(default)]
    platform: Option<String>,
}

fn platform_matches(spec: &str) -> bool {
    let current = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
    match spec.strip_prefix('!') {
        Some(neg) => neg != current,
        None => spec == current,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub keys: Vec<KeyCombo>,
    pub command: String,
    pub args: Value,
    /// Every listed context must hold (e.g. "overlay_visible", "!has_multiple_selections").
    pub context: Vec<String>,
}

pub enum Lookup<'a> {
    None,
    /// The keys typed so far start a longer chord.
    Prefix,
    Match(&'a Binding),
}

#[derive(Clone, Debug, Default)]
pub struct Keymap {
    bindings: Vec<Binding>,
}

impl Keymap {
    pub fn default_keymap() -> Self {
        Self::from_json(DEFAULT_KEYMAP).expect("bundled keymap is valid")
    }

    pub fn from_json(src: &str) -> Result<Self, String> {
        let raw: Vec<RawBinding> = serde_json::from_str(&strip_json_comments(src)).map_err(|e| e.to_string())?;
        let mut bindings = Vec::with_capacity(raw.len());
        for r in raw {
            if !r.platform.as_deref().is_none_or(platform_matches) {
                continue;
            }
            let keys: Option<Vec<KeyCombo>> = r.keys.iter().map(|k| KeyCombo::parse(k)).collect();
            let keys = keys.ok_or_else(|| format!("invalid key in {:?}", r.keys))?;
            if keys.is_empty() {
                continue;
            }
            bindings.push(Binding { keys, command: r.command, args: r.args, context: r.context });
        }
        Ok(Self { bindings })
    }

    /// Adds bindings that take precedence over the existing ones.
    pub fn extend(&mut self, other: Keymap) {
        self.bindings.extend(other.bindings);
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn lookup(&self, typed: &[KeyCombo], context: impl Fn(&str) -> bool) -> Lookup<'_> {
        let applies = |b: &Binding| {
            b.context.iter().all(|c| match c.strip_prefix('!') {
                Some(neg) => !context(neg),
                None => context(c),
            })
        };
        let mut prefix = false;
        for b in self.bindings.iter().rev().filter(|b| applies(b)) {
            if b.keys == typed {
                return Lookup::Match(b);
            }
            if b.keys.len() > typed.len() && b.keys[..typed.len()] == *typed {
                prefix = true;
            }
        }
        if prefix {
            Lookup::Prefix
        } else {
            Lookup::None
        }
    }

    /// The first binding for a command (with matching args, if given), for display.
    pub fn binding_for(&self, command: &str, args: &Value) -> Option<&Binding> {
        self.bindings
            .iter()
            .rev()
            .filter(|b| b.context.is_empty())
            .find(|b| b.command == command && (args.is_null() || b.args == *args))
    }

    pub fn label_for(&self, command: &str, args: &Value) -> Option<String> {
        self.binding_for(command, args).map(|b| b.keys.iter().map(KeyCombo::label).collect::<Vec<_>>().join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(s: &str) -> KeyCombo {
        KeyCombo::parse(s).unwrap()
    }

    #[test]
    fn parses_combos() {
        let c = k("ctrl+shift+P");
        assert!(c.ctrl && c.shift && !c.alt);
        assert_eq!(c.key, "p");
        assert_eq!(k("ctrl++").key, "+");
        assert_eq!(k("alt+return").key, "enter");
        assert!(KeyCombo::parse("hyper+x").is_none());
    }

    #[test]
    fn default_keymap_loads() {
        let km = Keymap::default_keymap();
        assert!(km.bindings().len() > 50);
    }

    #[test]
    fn chords_and_context() {
        let km = Keymap::from_json(
            r#"[
                {"keys": ["ctrl+k", "ctrl+u"], "command": "upper_case"},
                {"keys": ["escape"], "command": "single_selection"},
                {"keys": ["escape"], "command": "hide_overlay", "context": ["overlay_visible"]},
            ]"#,
        )
        .unwrap();
        assert!(matches!(km.lookup(&[k("ctrl+k")], |_| false), Lookup::Prefix));
        match km.lookup(&[k("ctrl+k"), k("ctrl+u")], |_| false) {
            Lookup::Match(b) => assert_eq!(b.command, "upper_case"),
            _ => panic!("expected match"),
        }
        match km.lookup(&[k("escape")], |c| c == "overlay_visible") {
            Lookup::Match(b) => assert_eq!(b.command, "hide_overlay"),
            _ => panic!("expected match"),
        }
        match km.lookup(&[k("escape")], |_| false) {
            Lookup::Match(b) => assert_eq!(b.command, "single_selection"),
            _ => panic!("expected match"),
        }
    }
}
