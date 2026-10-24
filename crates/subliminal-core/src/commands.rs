//! Text commands that operate on a single document, addressed by name like Sublime's.

use serde::Deserialize;
use serde_json::Value;

use crate::document::Document;

pub const DEFAULT_COMMANDS: &str = include_str!("../assets/Default.commands.json");

/// Names handled by [`run_text_command`]. These edit or move within the focused
/// document, so the app only dispatches them while the editor has keyboard focus.
pub const TEXT_COMMANDS: &[&str] = &[
    "insert",
    "newline",
    "insert_line_after",
    "insert_line_before",
    "left_delete",
    "right_delete",
    "delete_word",
    "delete_to_line_edge",
    "tab",
    "indent",
    "unindent",
    "toggle_comment",
    "duplicate_line",
    "delete_line",
    "swap_line_up",
    "swap_line_down",
    "join_lines",
    "upper_case",
    "lower_case",
    "title_case",
    "swap_case",
    "sort_lines",
    "trim_trailing_whitespace",
    "undo",
    "redo",
    "select_all",
    "expand_selection",
    "find_under_expand",
    "find_under_expand_skip",
    "find_all_under",
    "select_lines",
    "split_selection_into_lines",
    "single_selection",
    "move",
    "move_to",
    "goto_line",
];

/// Runs a text command. Returns `false` when `name` is not a text command.
pub fn run_text_command(doc: &mut Document, name: &str, args: &Value) -> bool {
    let flag = |k: &str| args.get(k).and_then(Value::as_bool).unwrap_or(false);
    let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let extend = flag("extend");
    match name {
        "insert" => doc.insert_text(&text("characters")),
        "newline" => doc.newline(),
        "insert_line_after" => doc.insert_line_after(),
        "insert_line_before" => doc.insert_line_before(),
        "left_delete" => doc.delete_backward(),
        "right_delete" => doc.delete_forward(),
        "delete_word" => doc.delete_word(flag("forward")),
        "delete_to_line_edge" => doc.delete_to_line_edge(flag("forward")),
        "tab" => doc.tab(),
        "indent" => doc.indent(),
        "unindent" => doc.unindent(),
        "toggle_comment" => doc.toggle_comment(),
        "duplicate_line" => doc.duplicate(),
        "delete_line" => doc.delete_lines(),
        "swap_line_up" => doc.swap_lines(false),
        "swap_line_down" => doc.swap_lines(true),
        "join_lines" => doc.join_lines(),
        "upper_case" => doc.transform_case(str::to_uppercase),
        "lower_case" => doc.transform_case(str::to_lowercase),
        "title_case" => doc.transform_case(title_case),
        "swap_case" => doc.transform_case(swap_case),
        "sort_lines" => doc.sort_lines(flag("case_sensitive")),
        "trim_trailing_whitespace" => doc.trim_trailing_whitespace(),
        "undo" => {
            doc.undo();
        }
        "redo" => {
            doc.redo();
        }
        "select_all" => doc.select_all(),
        "expand_selection" => match text("to").as_str() {
            "word" => doc.expand_to_word(),
            _ => doc.expand_to_line(),
        },
        "find_under_expand" => doc.find_under_expand(),
        "find_under_expand_skip" => doc.find_under_expand_skip(),
        "find_all_under" => doc.find_all_under(),
        "select_lines" => doc.add_cursor_vertical(flag("forward")),
        "split_selection_into_lines" => doc.split_into_lines(),
        "single_selection" => doc.single_selection(),
        "move" => {
            let forward = flag("forward");
            match text("by").as_str() {
                "characters" => doc.move_chars(forward, extend),
                "words" | "subwords" => doc.move_words(forward, extend),
                "lines" => doc.move_lines(1, forward, extend),
                "pages" => doc.move_lines(doc.viewport_lines.max(1), forward, extend),
                _ => return false,
            }
        }
        "move_to" => match text("to").as_str() {
            "bol" => doc.move_to_bol(extend, true),
            "hardbol" => doc.move_to_bol(extend, false),
            "eol" | "hardeol" => doc.move_to_eol(extend),
            "bof" => doc.move_to_doc_edge(false, extend),
            "eof" => doc.move_to_doc_edge(true, extend),
            _ => return false,
        },
        "goto_line" => {
            let line = args.get("line").and_then(Value::as_u64).unwrap_or(1) as usize;
            doc.goto_line(line.saturating_sub(1));
        }
        _ => return false,
    }
    true
}

fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at_start = true;
    for c in s.chars() {
        if c.is_alphanumeric() {
            if at_start {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            at_start = false;
        } else {
            out.push(c);
            at_start = true;
        }
    }
    out
}

fn swap_case(s: &str) -> String {
    s.chars()
        .flat_map(|c| -> Vec<char> {
            if c.is_uppercase() {
                c.to_lowercase().collect()
            } else {
                c.to_uppercase().collect()
            }
        })
        .collect()
}

/// An entry in the command palette.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PaletteEntry {
    pub caption: String,
    pub command: String,
    #[serde(default)]
    pub args: Value,
}

pub fn default_palette() -> Vec<PaletteEntry> {
    serde_json::from_str(&crate::settings::strip_json_comments(DEFAULT_COMMANDS))
        .expect("bundled command list is valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dispatches_by_name() {
        let mut d = Document::from_text("hello world");
        assert!(run_text_command(&mut d, "move_to", &json!({"to": "eol", "extend": true})));
        assert!(run_text_command(&mut d, "upper_case", &Value::Null));
        assert_eq!(d.rope().to_string(), "HELLO WORLD");
        assert!(!run_text_command(&mut d, "no_such_command", &Value::Null));
    }

    #[test]
    fn text_command_list_is_complete() {
        let mut d = Document::from_text("x");
        for name in TEXT_COMMANDS {
            assert!(run_text_command(&mut d, name, &serde_json::json!({"by": "lines", "to": "eol"})), "{name}");
        }
    }

    #[test]
    fn case_helpers() {
        assert_eq!(title_case("hello wORLD-foo"), "Hello World-Foo");
        assert_eq!(swap_case("aBc"), "AbC");
    }

    #[test]
    fn palette_loads() {
        assert!(default_palette().iter().any(|e| e.command == "toggle_comment"));
    }
}
