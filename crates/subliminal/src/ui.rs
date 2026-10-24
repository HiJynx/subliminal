//! Window chrome around the editor: menus, tabs, sidebar, status bar, panels, overlays.

use std::path::{Path, PathBuf};

use eframe::egui::{self, text::LayoutJob, Align, Color32, FontId, Id, Key, Layout, Modifiers, RichText, TextFormat};
use serde_json::{json, Value};
use subliminal_core::fuzzy::{rank, FuzzyMatch};

use crate::app::{App, Modal, OverlayKind, Panel};

const OVERLAY_ROWS: usize = 12;

/// Commands queued by UI elements, run once drawing is done.
type Queue = Vec<(String, Value)>;

impl App {
    pub fn chrome_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut queue: Queue = Vec::new();

        if !self.distraction_free {
            egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui, &mut queue));
            egui::Panel::bottom("status").exact_size(24.0).show(ui, |ui| self.status_bar(ui, &mut queue));
        }
        match self.panel {
            Panel::Find | Panel::Replace => {
                egui::Panel::bottom("find").show(ui, |ui| self.find_panel(ui, &mut queue));
            }
            Panel::Console => {
                egui::Panel::bottom("console")
                    .resizable(true)
                    .default_size(180.0)
                    .show(ui, |ui| self.console_panel(ui));
            }
            Panel::None => {}
        }
        if self.sidebar_visible && !self.distraction_free {
            egui::Panel::left("sidebar")
                .resizable(true)
                .default_size(220.0)
                .size_range(120.0..=600.0)
                .show(ui, |ui| self.sidebar(ui, &mut queue));
        }
        let bg = crate::editor_view::c32(self.colors().background);
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if !self.distraction_free {
                self.tab_bar(ui, &mut queue);
            }
            egui::Frame::NONE.fill(bg).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.editor_ui(ui);
            });
        });

        if self.overlay.is_some() {
            self.overlay_ui(&ctx, &mut queue);
        }
        self.modal_ui(&ctx);

        for (cmd, args) in queue {
            self.run_command(&ctx, &cmd, &args);
        }
    }

    // ---- menu --------------------------------------------------------------------

    fn menu_item(&self, ui: &mut egui::Ui, queue: &mut Queue, label: &str, command: &str, args: Value) {
        let shortcut = self.keymap.label_for(command, &args).unwrap_or_default();
        if ui.add(egui::Button::new(label).shortcut_text(shortcut)).clicked() {
            queue.push((command.to_string(), args));
            ui.close();
        }
    }

    fn menu_bar(&self, ui: &mut egui::Ui, queue: &mut Queue) {
        let n = Value::Null;
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                self.menu_item(ui, queue, "New File", "new_file", n.clone());
                self.menu_item(ui, queue, "Open File…", "prompt_open_file", n.clone());
                self.menu_item(ui, queue, "Open Folder…", "prompt_open_folder", n.clone());
                self.menu_item(ui, queue, "Reopen Closed File", "reopen_last_file", n.clone());
                ui.separator();
                self.menu_item(ui, queue, "Save", "save", n.clone());
                self.menu_item(ui, queue, "Save As…", "prompt_save_as", n.clone());
                self.menu_item(ui, queue, "Save All", "save_all", n.clone());
                self.menu_item(ui, queue, "Revert File", "revert_file", n.clone());
                ui.separator();
                self.menu_item(ui, queue, "Close File", "close_file", n.clone());
                self.menu_item(ui, queue, "Close All Files", "close_all", n.clone());
                self.menu_item(ui, queue, "Close Folder", "close_folder", n.clone());
                ui.separator();
                self.menu_item(ui, queue, "Exit", "exit", n.clone());
            });
            ui.menu_button("Edit", |ui| {
                self.menu_item(ui, queue, "Undo", "undo", n.clone());
                self.menu_item(ui, queue, "Redo", "redo", n.clone());
                ui.separator();
                self.menu_item(ui, queue, "Cut", "cut", n.clone());
                self.menu_item(ui, queue, "Copy", "copy", n.clone());
                self.menu_item(ui, queue, "Paste", "paste", n.clone());
                ui.separator();
                ui.menu_button("Line", |ui| {
                    self.menu_item(ui, queue, "Indent", "indent", n.clone());
                    self.menu_item(ui, queue, "Unindent", "unindent", n.clone());
                    self.menu_item(ui, queue, "Swap Line Up", "swap_line_up", n.clone());
                    self.menu_item(ui, queue, "Swap Line Down", "swap_line_down", n.clone());
                    self.menu_item(ui, queue, "Duplicate Line", "duplicate_line", n.clone());
                    self.menu_item(ui, queue, "Delete Line", "delete_line", n.clone());
                    self.menu_item(ui, queue, "Join Lines", "join_lines", n.clone());
                });
                ui.menu_button("Convert Case", |ui| {
                    self.menu_item(ui, queue, "Upper Case", "upper_case", n.clone());
                    self.menu_item(ui, queue, "Lower Case", "lower_case", n.clone());
                    self.menu_item(ui, queue, "Title Case", "title_case", n.clone());
                    self.menu_item(ui, queue, "Swap Case", "swap_case", n.clone());
                });
                self.menu_item(ui, queue, "Toggle Comment", "toggle_comment", n.clone());
                self.menu_item(ui, queue, "Sort Lines", "sort_lines", json!({"case_sensitive": false}));
                self.menu_item(ui, queue, "Trim Trailing Whitespace", "trim_trailing_whitespace", n.clone());
            });
            ui.menu_button("Selection", |ui| {
                self.menu_item(ui, queue, "Select All", "select_all", n.clone());
                self.menu_item(ui, queue, "Expand Selection to Line", "expand_selection", json!({"to": "line"}));
                self.menu_item(ui, queue, "Expand Selection to Word", "expand_selection", json!({"to": "word"}));
                self.menu_item(ui, queue, "Split into Lines", "split_selection_into_lines", n.clone());
                ui.separator();
                self.menu_item(ui, queue, "Add Next Occurrence", "find_under_expand", n.clone());
                self.menu_item(ui, queue, "Skip Occurrence", "find_under_expand_skip", n.clone());
                self.menu_item(ui, queue, "Select All Occurrences", "find_all_under", n.clone());
                self.menu_item(ui, queue, "Add Cursor Above", "select_lines", json!({"forward": false}));
                self.menu_item(ui, queue, "Add Cursor Below", "select_lines", json!({"forward": true}));
                self.menu_item(ui, queue, "Single Selection", "single_selection", n.clone());
            });
            ui.menu_button("Find", |ui| {
                self.menu_item(ui, queue, "Find…", "show_panel", json!({"panel": "find"}));
                self.menu_item(ui, queue, "Find Next", "find_next", n.clone());
                self.menu_item(ui, queue, "Find Previous", "find_prev", n.clone());
                self.menu_item(ui, queue, "Replace…", "show_panel", json!({"panel": "replace"}));
            });
            ui.menu_button("View", |ui| {
                self.menu_item(ui, queue, "Toggle Side Bar", "toggle_side_bar", n.clone());
                self.menu_item(ui, queue, "Toggle Minimap", "toggle_minimap", n.clone());
                self.menu_item(ui, queue, "Toggle Line Numbers", "toggle_setting", json!({"setting": "line_numbers"}));
                self.menu_item(
                    ui,
                    queue,
                    "Toggle White Space",
                    "toggle_setting",
                    json!({"setting": "draw_white_space"}),
                );
                self.menu_item(ui, queue, "Show Console", "show_panel", json!({"panel": "console"}));
                ui.separator();
                self.menu_item(ui, queue, "Syntax…", "show_overlay", json!({"overlay": "syntax"}));
                self.menu_item(ui, queue, "Color Scheme…", "show_overlay", json!({"overlay": "color_scheme"}));
                ui.menu_button("Indentation", |ui| {
                    self.menu_item(
                        ui,
                        queue,
                        "Convert to Spaces",
                        "set_indentation",
                        json!({"translate_tabs_to_spaces": true}),
                    );
                    self.menu_item(
                        ui,
                        queue,
                        "Convert to Tabs",
                        "set_indentation",
                        json!({"translate_tabs_to_spaces": false}),
                    );
                    for w in [2, 3, 4, 8] {
                        self.menu_item(
                            ui,
                            queue,
                            &format!("Tab Width: {w}"),
                            "set_indentation",
                            json!({"tab_size": w}),
                        );
                    }
                });
                ui.separator();
                self.menu_item(ui, queue, "Increase Font Size", "increase_font_size", n.clone());
                self.menu_item(ui, queue, "Decrease Font Size", "decrease_font_size", n.clone());
                self.menu_item(ui, queue, "Reset Font Size", "reset_font_size", n.clone());
                ui.separator();
                self.menu_item(ui, queue, "Full Screen", "toggle_full_screen", n.clone());
                self.menu_item(ui, queue, "Distraction Free Mode", "toggle_distraction_free", n.clone());
            });
            ui.menu_button("Goto", |ui| {
                self.menu_item(ui, queue, "Goto Anything…", "show_overlay", json!({"overlay": "goto"}));
                self.menu_item(ui, queue, "Goto Symbol…", "show_overlay", json!({"overlay": "goto", "text": "@"}));
                self.menu_item(ui, queue, "Goto Line…", "show_overlay", json!({"overlay": "goto", "text": ":"}));
                ui.separator();
                self.menu_item(ui, queue, "Next File", "next_view", n.clone());
                self.menu_item(ui, queue, "Previous File", "prev_view", n.clone());
            });
            ui.menu_button("Tools", |ui| {
                self.menu_item(ui, queue, "Command Palette…", "show_overlay", json!({"overlay": "command_palette"}));
                ui.separator();
                let commands = self.plugins.commands();
                ui.menu_button("Plugins", |ui| {
                    if commands.is_empty() {
                        ui.label("No plugin commands");
                    }
                    for c in &commands {
                        self.menu_item(ui, queue, &c.caption, &c.name, Value::Null);
                    }
                });
                self.menu_item(ui, queue, "New Plugin…", "new_plugin", n.clone());
                self.menu_item(ui, queue, "Reload Plugins", "reload_plugins", n.clone());
            });
            ui.menu_button("Preferences", |ui| {
                self.menu_item(ui, queue, "Settings", "edit_settings", n.clone());
                self.menu_item(ui, queue, "Key Bindings", "edit_keymap", n.clone());
                self.menu_item(ui, queue, "Browse Packages…", "open_packages_folder", n.clone());
            });
            ui.menu_button("Help", |ui| {
                self.menu_item(ui, queue, "About Subliminal", "show_about", n.clone());
            });
        });
    }

    // ---- tabs --------------------------------------------------------------------

    fn tab_bar(&mut self, ui: &mut egui::Ui, queue: &mut Queue) {
        let mut activate = None;
        let mut close = None;
        egui::Frame::NONE.fill(ui.visuals().panel_fill).inner_margin(egui::Margin::symmetric(4, 3)).show(ui, |ui| {
            egui::ScrollArea::horizontal().id_salt("tabs").auto_shrink([false, true]).show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, tab) in self.tabs.iter().enumerate() {
                        let active = i == self.active;
                        let mut title = tab.title();
                        if tab.read_only {
                            title.push_str(" 🔒");
                        }
                        let text = if active { RichText::new(title).strong() } else { RichText::new(title) };
                        let resp = ui.add(egui::Button::selectable(active, text));
                        let resp = match tab.doc.path() {
                            Some(p) => resp.on_hover_text(p.display().to_string()),
                            None => resp,
                        };
                        if resp.clicked() {
                            activate = Some(i);
                        }
                        if resp.middle_clicked() {
                            close = Some(tab.id);
                        }
                        let mark = if tab.doc.is_dirty() && !tab.read_only { "●" } else { "×" };
                        if ui
                            .add(egui::Button::new(RichText::new(mark).small()).frame(false))
                            .on_hover_text("Close")
                            .clicked()
                        {
                            close = Some(tab.id);
                        }
                        ui.add_space(6.0);
                    }
                    if ui.add(egui::Button::new("+").frame(false)).on_hover_text("New file").clicked() {
                        queue.push(("new_file".into(), Value::Null));
                    }
                });
            });
        });
        if let Some(i) = activate {
            self.active = i;
            self.focus_editor = true;
        }
        if let Some(id) = close {
            self.request_close(vec![id], false);
        }
    }

    // ---- sidebar -----------------------------------------------------------------

    fn sidebar(&mut self, ui: &mut egui::Ui, queue: &mut Queue) {
        let mut open: Option<PathBuf> = None;
        let mut activate = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("OPEN FILES").small().weak());
            for (i, tab) in self.tabs.iter().enumerate() {
                let dirty = if tab.doc.is_dirty() && !tab.read_only { "● " } else { "" };
                if ui.selectable_label(i == self.active, format!("{dirty}{}", tab.title())).clicked() {
                    activate = Some(i);
                }
            }
            ui.add_space(8.0);
            if let Some(project) = &self.project {
                ui.label(RichText::new("FOLDERS").small().weak());
                let root = project.root.clone();
                dir_tree(ui, project, &root, 0, &mut open, queue);
                if project.indexing {
                    ui.label(RichText::new("indexing…").small().weak());
                }
            } else if ui.button("Open Folder…").clicked() {
                queue.push(("prompt_open_folder".into(), Value::Null));
            }
        });
        if let Some(i) = activate {
            self.active = i;
            self.focus_editor = true;
        }
        if let Some(p) = open {
            self.open_file(&p, None);
        }
    }

    // ---- status bar --------------------------------------------------------------

    fn status_bar(&mut self, ui: &mut egui::Ui, queue: &mut Queue) {
        let Some(tab) = self.active_tab() else { return };
        let doc = &tab.doc;
        let left = match self.status_text() {
            Some(s) => s.to_string(),
            None => {
                let p = doc.sels.primary();
                let (line, col) = doc.line_col(p.head);
                let mut s = format!("Line {}, Column {}", line + 1, col + 1);
                if doc.sels.len() > 1 {
                    s.push_str(&format!(" — {} selection regions", doc.sels.len()));
                } else if !p.is_empty() {
                    s.push_str(&format!(" — {} characters selected", p.end() - p.start()));
                }
                s
            }
        };
        let indent = if doc.translate_tabs {
            format!("Spaces: {}", doc.tab_size)
        } else {
            format!("Tab Size: {}", doc.tab_size)
        };
        let syntax = tab.view.syntax.clone();
        let ending = doc.line_ending.label();
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new(left).small());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new(syntax).small()).frame(false)).clicked() {
                    queue.push(("show_overlay".into(), json!({"overlay": "syntax"})));
                }
                ui.separator();
                ui.menu_button(RichText::new(ending).small(), |ui| {
                    if ui.button("Unix (LF)").clicked() {
                        queue.push(("set_line_ending".into(), json!({"type": "unix"})));
                        ui.close();
                    }
                    if ui.button("Windows (CRLF)").clicked() {
                        queue.push(("set_line_ending".into(), json!({"type": "windows"})));
                        ui.close();
                    }
                });
                ui.separator();
                ui.label(RichText::new("UTF-8").small());
                ui.separator();
                ui.menu_button(RichText::new(indent).small(), |ui| {
                    if ui.button("Convert to Spaces").clicked() {
                        queue.push(("set_indentation".into(), json!({"translate_tabs_to_spaces": true})));
                        ui.close();
                    }
                    if ui.button("Convert to Tabs").clicked() {
                        queue.push(("set_indentation".into(), json!({"translate_tabs_to_spaces": false})));
                        ui.close();
                    }
                    ui.separator();
                    for w in 1..=8 {
                        if ui.button(format!("Tab Width: {w}")).clicked() {
                            queue.push(("set_indentation".into(), json!({"tab_size": w})));
                            ui.close();
                        }
                    }
                });
            });
        });
    }

    // ---- find panel --------------------------------------------------------------

    fn find_panel(&mut self, ui: &mut egui::Ui, queue: &mut Queue) {
        let find_id = Id::unique("find-input");
        let replace_id = Id::unique("replace-input");
        let (find_focused, replace_focused) = ui.memory(|m| (m.has_focus(find_id), m.has_focus(replace_id)));
        // Enter variants are consumed before the text fields see them.
        if find_focused || replace_focused {
            let alt_enter = ui.input_mut(|i| i.consume_key(Modifiers::ALT, Key::Enter));
            let shift_enter = ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Enter));
            let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            let cmd = match (find_focused, alt_enter, shift_enter, enter) {
                (true, true, _, _) => Some("find_all"),
                (true, _, true, _) => Some("find_prev"),
                (true, _, _, true) => Some("find_next"),
                (false, true, _, _) => Some("replace_all"),
                (false, _, _, true) => Some("replace_next"),
                _ => None,
            };
            if let Some(cmd) = cmd {
                queue.push((cmd.into(), Value::Null));
            }
        }

        let mut pattern_edited = false;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let o = &mut self.find.opts;
            ui.toggle_value(&mut o.regex, RichText::new(".*").monospace()).on_hover_text("Regular expression");
            ui.toggle_value(&mut o.case_sensitive, RichText::new("Aa").monospace()).on_hover_text("Case sensitive");
            ui.toggle_value(&mut o.whole_word, RichText::new("\"\"").monospace()).on_hover_text("Whole word");
            ui.toggle_value(&mut o.in_selection, RichText::new("≡").monospace()).on_hover_text("In selection");
            let width = (ui.available_width() - 260.0).max(120.0);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.find.pattern)
                    .id(find_id)
                    .hint_text("Find")
                    .font(egui::TextStyle::Monospace)
                    .desired_width(width),
            );
            pattern_edited = resp.changed();
            if self.find.focus_requested {
                resp.request_focus();
                self.find.focus_requested = false;
            }
            if ui.button("Find").clicked() {
                queue.push(("find_next".into(), Value::Null));
            }
            if ui.button("Find Prev").clicked() {
                queue.push(("find_prev".into(), Value::Null));
            }
            if ui.button("Find All").clicked() {
                queue.push(("find_all".into(), Value::Null));
            }
        });
        if self.panel == Panel::Replace {
            ui.horizontal(|ui| {
                ui.add_space(4.0 * 34.0);
                let width = (ui.available_width() - 260.0).max(120.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.find.replacement)
                        .id(replace_id)
                        .hint_text("Replace")
                        .font(egui::TextStyle::Monospace)
                        .desired_width(width),
                );
                if ui.button("Replace").clicked() {
                    queue.push(("replace_next".into(), Value::Null));
                }
                if ui.button("Replace All").clicked() {
                    queue.push(("replace_all".into(), Value::Null));
                }
            });
        }
        let changed = self.update_find_matches();
        if pattern_edited && changed && !self.find.opts.in_selection {
            self.incremental_find();
        }
        let info = match &self.find.error {
            Some(e) => RichText::new(e).color(Color32::from_rgb(230, 90, 90)),
            None if self.find.pattern.is_empty() => RichText::new(""),
            None => RichText::new(format!("{} matches", self.find.matches.len())).weak(),
        };
        ui.label(info.small());
    }

    // ---- console -----------------------------------------------------------------

    fn console_panel(&mut self, ui: &mut egui::Ui) {
        let input_id = Id::unique("console-input");
        let submit =
            ui.memory(|m| m.has_focus(input_id)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        if submit && !self.console_input.trim().is_empty() {
            let code = std::mem::take(&mut self.console_input);
            let doc = self.tabs.get_mut(self.active).map(|t| &mut t.doc);
            self.plugins.eval(&code, doc);
            let ctx = ui.ctx().clone();
            self.process_plugin_requests(&ctx);
        }
        let lines = self.plugins.log_lines();
        egui::Panel::bottom("console-input-row").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Lua>").monospace().weak());
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.console_input)
                        .id(input_id)
                        .font(egui::TextStyle::Monospace)
                        .hint_text("Lua code — `view` is the active file")
                        .desired_width(f32::INFINITY),
                );
                if self.find.focus_requested {
                    resp.request_focus();
                    self.find.focus_requested = false;
                }
            });
        });
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            for line in lines {
                ui.label(RichText::new(line).monospace().small());
            }
        });
    }

    // ---- overlays ----------------------------------------------------------------

    fn overlay_items(&mut self) -> Vec<OverlayItem> {
        let Some(o) = &self.overlay else { return Vec::new() };
        let query = o.query.clone();
        match o.kind {
            OverlayKind::Palette => {
                let mut entries: Vec<(String, String, Value)> =
                    self.palette.iter().map(|e| (e.caption.clone(), e.command.clone(), e.args.clone())).collect();
                entries.extend(self.plugins.commands().into_iter().map(|c| (c.caption, c.name, Value::Null)));
                rank(&query, &entries, |e| e.0.as_str())
                    .into_iter()
                    .map(|(e, m)| OverlayItem {
                        label: e.0.clone(),
                        detail: self.keymap.label_for(&e.1, &e.2).unwrap_or_default(),
                        matched: m,
                        action: OverlayAction::Command(e.1.clone(), e.2.clone()),
                    })
                    .collect()
            }
            OverlayKind::Syntax => named_items(&query, self.registry.syntax_names(), |n| {
                OverlayAction::Command("set_syntax".into(), json!({"syntax": n}))
            }),
            OverlayKind::ColorScheme => named_items(&query, self.registry.theme_names(), |n| {
                OverlayAction::Command("set_color_scheme".into(), json!({"name": n}))
            }),
            OverlayKind::Goto => self.goto_items(&query),
        }
    }

    fn goto_items(&mut self, query: &str) -> Vec<OverlayItem> {
        if let Some(rest) = query.strip_prefix(':') {
            let line = rest.trim().parse::<usize>().ok();
            let label = match line {
                Some(l) => format!("Go to line {l}"),
                None => "Type a line number".to_string(),
            };
            return vec![OverlayItem {
                label,
                detail: String::new(),
                matched: FuzzyMatch { score: 0, indices: vec![] },
                action: line.map_or(OverlayAction::None, OverlayAction::Line),
            }];
        }
        if let Some(rest) = query.strip_prefix('@') {
            let Some(tab) = self.tabs.get_mut(self.active) else { return Vec::new() };
            let syntax = self.registry.by_name(&tab.view.syntax).unwrap_or_else(|| self.registry.plain_text());
            let last = tab.doc.line_count();
            tab.view.highlight.ensure(&tab.doc, &self.registry, syntax, &self.settings.color_scheme, last, None);
            let symbols: Vec<(String, usize, usize)> =
                tab.view.highlight.symbols().map(|s| (s.name.clone(), s.line, s.col)).collect();
            return rank(rest, &symbols, |s| s.0.as_str())
                .into_iter()
                .map(|(s, m)| OverlayItem {
                    label: s.0.clone(),
                    detail: format!("line {}", s.1 + 1),
                    matched: m,
                    action: OverlayAction::Position(s.1, s.2),
                })
                .collect();
        }
        // "file.rs:42" opens a file at a line.
        let (file_query, line) = match query.rsplit_once(':') {
            Some((f, l)) if l.parse::<usize>().is_ok() => (f, l.parse::<usize>().ok()),
            _ => (query, None),
        };
        let mut items = Vec::new();
        let open: Vec<(String, PathBuf)> = self
            .tabs
            .iter()
            .filter_map(|t| {
                t.doc
                    .path()
                    .map(|p| (display_path(p, self.project.as_ref().map(|p| p.root.as_path())), p.to_path_buf()))
            })
            .collect();
        for (label, m) in
            rank(file_query, &open, |o| o.0.as_str()).into_iter().map(|(o, m)| ((o.0.clone(), o.1.clone()), m))
        {
            items.push(OverlayItem {
                label: label.0,
                detail: "open".into(),
                matched: m,
                action: OverlayAction::Open(label.1, line),
            });
        }
        if let Some(project) = &self.project {
            let root = project.root.clone();
            let ranked = rank(file_query, &project.files, |f| f.as_str());
            for (f, m) in ranked.into_iter().take(500) {
                let path = root.join(f);
                if open.iter().any(|o| o.1 == path) {
                    continue;
                }
                items.push(OverlayItem {
                    label: f.clone(),
                    detail: String::new(),
                    matched: m,
                    action: OverlayAction::Open(path, line),
                });
            }
        }
        items
    }

    fn overlay_ui(&mut self, ctx: &egui::Context, queue: &mut Queue) {
        let input_id = Id::unique("overlay-input");
        let focused = ctx.memory(|m| m.has_focus(input_id));
        let (down, up, page_down, page_up, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::PageDown),
                i.consume_key(Modifiers::NONE, Key::PageUp),
                focused && i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });

        let items = self.overlay_items();
        let Some(o) = &mut self.overlay else { return };
        let n = items.len();
        if n > 0 {
            if down {
                o.selected = (o.selected + 1) % n;
            }
            if up {
                o.selected = (o.selected + n - 1) % n;
            }
            if page_down {
                o.selected = (o.selected + OVERLAY_ROWS).min(n - 1);
            }
            if page_up {
                o.selected = o.selected.saturating_sub(OVERLAY_ROWS);
            }
            o.selected = o.selected.min(n - 1);
        }

        let screen = ctx.content_rect();
        let width = (screen.width() - 40.0).clamp(240.0, 640.0);
        let mut accept: Option<usize> = None;
        let mut query_changed = false;
        let placeholder = match o.kind {
            OverlayKind::Palette => "Type a command name",
            OverlayKind::Syntax => "Select syntax",
            OverlayKind::ColorScheme => "Select color scheme",
            OverlayKind::Goto => "Search files — @ symbols, : line",
        };
        egui::Area::new(Id::unique("overlay"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(screen.center().x - width / 2.0, screen.top() + 60.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(8).show(ui, |ui| {
                    ui.set_width(width);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut o.query)
                            .id(input_id)
                            .hint_text(placeholder)
                            .desired_width(f32::INFINITY),
                    );
                    if o.focus_requested {
                        resp.request_focus();
                        // Put the cursor after any prefilled text such as "@" or ":".
                        let mut state = egui::TextEdit::load_state(ui.ctx(), input_id).unwrap_or_default();
                        let end = egui::text::CCursor::new(o.query.chars().count());
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                        state.store(ui.ctx(), input_id);
                        o.focus_requested = false;
                    }
                    query_changed = resp.changed();
                    ui.add_space(4.0);
                    let row_h = 26.0;
                    egui::ScrollArea::vertical()
                        .max_height(row_h * OVERLAY_ROWS as f32)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if items.is_empty() {
                                ui.label(RichText::new("No matches").weak());
                            }
                            for (i, item) in items.iter().enumerate().take(400) {
                                let selected = i == o.selected;
                                let (rect, resp) = ui
                                    .allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::click());
                                let visuals = ui.visuals();
                                if selected || resp.hovered() {
                                    let fill = if selected {
                                        visuals.selection.bg_fill
                                    } else {
                                        visuals.widgets.hovered.weak_bg_fill
                                    };
                                    ui.painter().rect_filled(rect, 4.0, fill);
                                }
                                let job = highlight_label(ui, &item.label, &item.matched.indices);
                                let galley = ui.painter().layout_job(job);
                                let pos = rect.left_center() + egui::vec2(8.0, -galley.size().y / 2.0);
                                ui.painter().galley(pos, galley, visuals.text_color());
                                if !item.detail.is_empty() {
                                    ui.painter().text(
                                        rect.right_center() - egui::vec2(8.0, 0.0),
                                        egui::Align2::RIGHT_CENTER,
                                        &item.detail,
                                        FontId::proportional(11.0),
                                        visuals.weak_text_color(),
                                    );
                                }
                                if selected && (down || up || page_down || page_up) {
                                    resp.scroll_to_me(None);
                                }
                                if resp.clicked() {
                                    accept = Some(i);
                                }
                            }
                        });
                });
            });
        if query_changed {
            o.selected = 0;
        }
        if enter && n > 0 {
            accept = Some(o.selected);
        }

        // Live preview for symbols, lines and color schemes.
        let preview = items.get(o.selected).map(|it| it.label.clone());
        let preview_changed = preview != o.last_preview;
        o.last_preview = preview;
        let kind = o.kind;
        if let (true, Some(item)) =
            (preview_changed && accept.is_none(), items.get(self.overlay.as_ref().map_or(0, |o| o.selected)))
        {
            match (&item.action, kind) {
                (OverlayAction::Line(l), _) => self.preview_position(l.saturating_sub(1), 0),
                (OverlayAction::Position(l, c), _) => self.preview_position(*l, *c),
                (OverlayAction::Command(_, args), OverlayKind::ColorScheme) => {
                    if let Some(name) = args.get("name").and_then(Value::as_str) {
                        self.settings.color_scheme = name.to_string();
                    }
                }
                _ => {}
            }
        }

        if let Some(i) = accept {
            let action = items[i].action.clone();
            self.hide_overlay(false);
            match action {
                OverlayAction::Command(cmd, args) => queue.push((cmd, args)),
                OverlayAction::Open(path, line) => self.open_file(&path, line),
                OverlayAction::Line(l) => self.preview_position(l.saturating_sub(1), 0),
                OverlayAction::Position(l, c) => self.preview_position(l, c),
                OverlayAction::None => {}
            }
        }
    }

    fn preview_position(&mut self, line: usize, col: usize) {
        if let Some(tab) = self.active_tab_mut() {
            let pos = tab.doc.pos_at(line, col);
            tab.doc.set_selections(subliminal_core::Selections::single(subliminal_core::Selection::cursor(pos)));
            tab.view.scroll_to_cursor = true;
            tab.view.center_cursor = true;
        }
    }

    // ---- modals ------------------------------------------------------------------

    fn modal_ui(&mut self, ctx: &egui::Context) {
        enum Choice {
            Save,
            Discard,
            Cancel,
            Dismiss,
        }
        let mut choice = None;
        match &self.modal {
            Modal::None => return,
            Modal::ConfirmClose { tabs, .. } => {
                let name = tabs
                    .first()
                    .and_then(|id| self.tabs.iter().find(|t| t.id == *id))
                    .map(|t| t.title())
                    .unwrap_or_default();
                egui::Modal::new(Id::unique("confirm-close")).show(ctx, |ui| {
                    ui.set_width(360.0);
                    ui.heading("Unsaved changes");
                    ui.label(format!("Save changes to “{name}” before closing?"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            choice = Some(Choice::Save);
                        }
                        if ui.button("Don't Save").clicked() {
                            choice = Some(Choice::Discard);
                        }
                        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            choice = Some(Choice::Cancel);
                        }
                    });
                });
            }
            Modal::Message(msg) => {
                let msg = msg.clone();
                let resp = egui::Modal::new(Id::unique("message")).show(ctx, |ui| {
                    ui.set_width(360.0);
                    ui.label(msg);
                    ui.add_space(8.0);
                    if ui.button("OK").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                        choice = Some(Choice::Dismiss);
                    }
                });
                if resp.should_close() {
                    choice = Some(Choice::Dismiss);
                }
            }
            Modal::About => {
                let resp = egui::Modal::new(Id::unique("about")).show(ctx, |ui| {
                    ui.set_width(360.0);
                    ui.heading("Subliminal");
                    ui.label(format!("Version {}", subliminal_core::VERSION));
                    ui.label("A fast, free text editor written in Rust.");
                    ui.label("Free and open source under the MIT or Apache-2.0 license.");
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("Settings & packages: {}", self.paths.config.display())).small().weak(),
                    );
                    ui.add_space(8.0);
                    if ui.button("Close").clicked() {
                        choice = Some(Choice::Dismiss);
                    }
                });
                if resp.should_close() {
                    choice = Some(Choice::Dismiss);
                }
            }
        }
        let Some(choice) = choice else { return };
        let modal = std::mem::replace(&mut self.modal, Modal::None);
        if let Modal::ConfirmClose { mut tabs, exit } = modal {
            let id = tabs.remove(0);
            match choice {
                Choice::Save => {
                    let index = self.tabs.iter().position(|t| t.id == id);
                    if index.is_some_and(|i| self.save_tab(i, false)) {
                        self.close_tab_now(id);
                    } else {
                        return; // save cancelled: keep the tab and stop closing
                    }
                }
                Choice::Discard => self.close_tab_now(id),
                Choice::Cancel | Choice::Dismiss => return,
            }
            if tabs.is_empty() {
                if exit {
                    self.request_close(Vec::new(), true);
                }
            } else {
                self.modal = Modal::ConfirmClose { tabs, exit };
            }
        }
        self.focus_editor = true;
    }
}

#[derive(Clone)]
enum OverlayAction {
    Command(String, Value),
    Open(PathBuf, Option<usize>),
    Line(usize),
    Position(usize, usize),
    None,
}

struct OverlayItem {
    label: String,
    detail: String,
    matched: FuzzyMatch,
    action: OverlayAction,
}

fn named_items(query: &str, names: Vec<String>, action: impl Fn(&str) -> OverlayAction) -> Vec<OverlayItem> {
    if query.is_empty() {
        return names
            .iter()
            .map(|n| OverlayItem {
                label: n.clone(),
                detail: String::new(),
                matched: FuzzyMatch { score: 0, indices: vec![] },
                action: action(n),
            })
            .collect();
    }
    rank(query, &names, |n| n.as_str())
        .into_iter()
        .map(|(n, m)| OverlayItem { label: n.clone(), detail: String::new(), matched: m, action: action(n) })
        .collect()
}

fn display_path(path: &Path, root: Option<&Path>) -> String {
    root.and_then(|r| path.strip_prefix(r).ok())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| path.display().to_string())
}

/// A label with fuzzy-matched characters emphasized.
fn highlight_label(ui: &egui::Ui, label: &str, indices: &[usize]) -> LayoutJob {
    let style = ui.style();
    let font = FontId::proportional(style.text_styles[&egui::TextStyle::Button].size);
    let normal = style.visuals.text_color();
    let strong = style.visuals.selection.stroke.color.lerp_to_gamma(Color32::from_rgb(255, 200, 80), 0.6);
    let mut job = LayoutJob::default();
    for (i, c) in label.chars().enumerate() {
        let color = if indices.contains(&i) { strong } else { normal };
        job.append(&c.to_string(), 0.0, TextFormat { font_id: font.clone(), color, ..Default::default() });
    }
    job
}

fn dir_tree(
    ui: &mut egui::Ui,
    project: &crate::project::Project,
    dir: &Path,
    depth: usize,
    open: &mut Option<PathBuf>,
    queue: &mut Queue,
) {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string());
    let header = egui::CollapsingHeader::new(RichText::new(name).strong()).id_salt(dir).default_open(depth == 0).show(
        ui,
        |ui| {
            for (path, is_dir) in project.children(dir) {
                if is_dir {
                    dir_tree(ui, project, &path, depth + 1, open, queue);
                } else {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let resp = ui.selectable_label(false, name);
                    if resp.clicked() {
                        *open = Some(path.clone());
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Open").clicked() {
                            *open = Some(path.clone());
                            ui.close();
                        }
                        if ui.button("Copy Path").clicked() {
                            ui.ctx().copy_text(path.display().to_string());
                            ui.close();
                        }
                        if ui.button("Open Containing Folder").clicked() {
                            if let Some(parent) = path.parent() {
                                crate::app::open_in_file_manager(parent);
                            }
                            ui.close();
                        }
                    });
                }
            }
        },
    );
    if depth == 0 {
        header.header_response.context_menu(|ui| {
            if ui.button("Refresh Folder").clicked() {
                queue.push(("refresh_folder".into(), Value::Null));
                ui.close();
            }
            if ui.button("Close Folder").clicked() {
                queue.push(("close_folder".into(), Value::Null));
                ui.close();
            }
        });
    }
}
