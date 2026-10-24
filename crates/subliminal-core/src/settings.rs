//! Editor settings, loaded from JSON files that may contain comments.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DEFAULT_SETTINGS: &str = include_str!("../assets/Preferences.json");

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub font_size: f32,
    /// Path to a TTF/OTF font to use for the editor instead of the built-in monospace font.
    pub font_file: Option<String>,
    pub line_padding: f32,
    pub color_scheme: String,
    pub tab_size: usize,
    pub translate_tabs_to_spaces: bool,
    pub detect_indentation: bool,
    pub auto_indent: bool,
    pub auto_match_enabled: bool,
    pub line_numbers: bool,
    pub highlight_line: bool,
    pub show_minimap: bool,
    pub show_sidebar: bool,
    pub draw_white_space: bool,
    pub rulers: Vec<usize>,
    pub caret_blink: bool,
    pub scroll_past_end: bool,
    pub trim_trailing_white_space_on_save: bool,
    pub ensure_newline_at_eof_on_save: bool,
    pub hot_exit: bool,
    pub folder_exclude_patterns: Vec<String>,
    pub file_exclude_patterns: Vec<String>,
    pub ui_scale: f32,
}

// Keep in sync with assets/Preferences.json (checked by a test).
impl Default for Settings {
    fn default() -> Self {
        let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
        Self {
            font_size: 14.0,
            font_file: None,
            line_padding: 4.0,
            color_scheme: "Monokai Extended".into(),
            tab_size: 4,
            translate_tabs_to_spaces: true,
            detect_indentation: true,
            auto_indent: true,
            auto_match_enabled: true,
            line_numbers: true,
            highlight_line: true,
            show_minimap: true,
            show_sidebar: true,
            draw_white_space: false,
            rulers: Vec::new(),
            caret_blink: true,
            scroll_past_end: true,
            trim_trailing_white_space_on_save: false,
            ensure_newline_at_eof_on_save: false,
            hot_exit: true,
            folder_exclude_patterns: strings(&[
                ".git",
                ".svn",
                ".hg",
                "node_modules",
                "target",
                "__pycache__",
                ".venv",
            ]),
            file_exclude_patterns: strings(&[
                "*.pyc",
                "*.o",
                "*.obj",
                "*.exe",
                "*.dll",
                "*.so",
                "*.dylib",
                ".DS_Store",
            ]),
            ui_scale: 1.0,
        }
    }
}

impl Settings {
    /// Defaults overlaid with the user's settings JSON.
    pub fn with_user_json(user: &str) -> Result<Self, serde_json::Error> {
        let mut base: Value = serde_json::from_str(&strip_json_comments(DEFAULT_SETTINGS))?;
        let user: Value = serde_json::from_str(&strip_json_comments(user))?;
        merge(&mut base, user);
        serde_json::from_value(base)
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

fn merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                merge(b.entry(k).or_insert(Value::Null), v);
            }
        }
        (b, o) => *b = o,
    }
}

/// Removes `//` and `/* */` comments and trailing commas so serde_json accepts
/// Sublime-style settings files.
pub fn strip_json_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                while let Some(&n) = chars.peek() {
                    if n == '\n' {
                        break;
                    }
                    chars.next();
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = '\0';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
            }
            _ => out.push(c),
        }
    }
    remove_trailing_commas(&out)
}

fn remove_trailing_commas(src: &str) -> String {
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut in_string = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 1;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == ',' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) {
                out.push(c);
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_preferences_match_defaults() {
        let bundled: Settings = serde_json::from_str(&strip_json_comments(DEFAULT_SETTINGS)).unwrap();
        assert_eq!(bundled, Settings::default());
        let raw: Value = serde_json::from_str(&strip_json_comments(DEFAULT_SETTINGS)).unwrap();
        let fields = Settings::default().to_value();
        assert_eq!(raw.as_object().unwrap().len(), fields.as_object().unwrap().len());
    }

    #[test]
    fn user_settings_override_defaults() {
        let s = Settings::with_user_json(
            r#"{
                // comments are fine
                "tab_size": 2, /* block too */
                "rulers": [80, 100,],
                "color_scheme": "a // not a comment",
            }"#,
        )
        .unwrap();
        assert_eq!(s.tab_size, 2);
        assert_eq!(s.rulers, vec![80, 100]);
        assert_eq!(s.color_scheme, "a // not a comment");
        assert!(s.auto_indent);
    }
}
