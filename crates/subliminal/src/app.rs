//! Application state and command dispatch.

use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use eframe::egui::{self, Color32, FontId, Id, Visuals};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use subliminal_core::commands::{default_palette, run_text_command, PaletteEntry, TEXT_COMMANDS};
use subliminal_core::highlight::{SyntaxRegistry, ThemeColors};
use subliminal_core::keymap::{KeyCombo, Keymap, Lookup};
use subliminal_core::search::{self, SearchOptions};
use subliminal_core::settings::{strip_json_comments, DEFAULT_SETTINGS};
use subliminal_core::{Document, LineEnding, Selection, Selections, Settings};
use subliminal_plugin::{HostRequest, PluginHost};

use crate::editor_view::{self, c32, RenderContext, ViewState};
use crate::paths::Paths;
use crate::project::Project;

pub const EDITOR_ID: &str = "subliminal-editor";

const NEW_PLUGIN_TEMPLATE: &str = r#"-- A Subliminal plugin. Save it in Packages/User and it loads automatically.
-- Positions are 0-based character offsets. See docs/PLUGINS.md for the full API.

subliminal.command("example_hello", "Example: Say Hello", function(view, args)
  local sels = view:sel()
  -- Edit from the last selection backwards so earlier offsets stay valid.
  for i = #sels, 1, -1 do
    local s = sels[i]
    view:replace(math.min(s.a, s.b), math.max(s.a, s.b), "Hello, world!")
  end
  subliminal.status("Said hello " .. #sels .. " time(s)")
end)

-- Events: load, pre_save, post_save, modified, activated, close.
-- subliminal.on("pre_save", function(view) end)
"#;

pub struct Tab {
    pub id: u64,
    pub doc: Document,
    pub view: ViewState,
    pub untitled: Option<String>,
    pub read_only: bool,
    pub mtime: Option<SystemTime>,
    last_revision: u64,
}

impl Tab {
    pub fn title(&self) -> String {
        self.doc.file_name().or_else(|| self.untitled.clone()).unwrap_or_else(|| "untitled".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    Goto,
    Palette,
    Syntax,
    ColorScheme,
}

pub struct OverlayState {
    pub kind: OverlayKind,
    pub query: String,
    pub selected: usize,
    pub focus_requested: bool,
    /// Selections and scroll to restore if a previewing overlay is cancelled.
    pub restore: Option<(Selections, f32)>,
    pub original_scheme: Option<String>,
    pub last_preview: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    None,
    Find,
    Replace,
    Console,
}

#[derive(Default)]
pub struct FindState {
    pub pattern: String,
    pub replacement: String,
    pub opts: SearchOptions,
    pub matches: Vec<(usize, usize)>,
    pub error: Option<String>,
    pub focus_requested: bool,
    key: Option<(String, SearchOptions, u64, u64)>,
}

pub enum Modal {
    None,
    /// Ask whether to save each of these tabs; then close them (and exit if set).
    ConfirmClose {
        tabs: Vec<u64>,
        exit: bool,
    },
    Message(String),
    About,
}

#[derive(Serialize, Deserialize, Default)]
struct Session {
    folder: Option<PathBuf>,
    tabs: Vec<SessionTab>,
    active: usize,
    sidebar: bool,
    minimap: bool,
}

#[derive(Serialize, Deserialize)]
struct SessionTab {
    path: Option<PathBuf>,
    untitled: Option<String>,
    /// Unsaved contents; `None` means reload from disk.
    contents: Option<String>,
    selections: Vec<(usize, usize)>,
    scroll: f32,
    syntax: String,
}

pub struct App {
    pub paths: Paths,
    pub settings: Settings,
    pub keymap: Keymap,
    pub registry: SyntaxRegistry,
    pub plugins: PluginHost,
    pub tabs: Vec<Tab>,
    pub active: usize,
    next_id: u64,
    untitled_count: usize,
    pub project: Option<Project>,
    pub overlay: Option<OverlayState>,
    pub panel: Panel,
    pub find: FindState,
    pub console_input: String,
    pub modal: Modal,
    status: Option<(String, Instant)>,
    pending_keys: Vec<KeyCombo>,
    closed_files: Vec<PathBuf>,
    /// The last text copied as whole lines, so pasting it inserts lines.
    clipboard_lines: Option<String>,
    pub sidebar_visible: bool,
    pub minimap_visible: bool,
    pub distraction_free: bool,
    fullscreen: bool,
    pub focus_editor: bool,
    caret_epoch: Instant,
    pub palette: Vec<PaletteEntry>,
    exit_confirmed: bool,
    window_title: String,
    applied_scheme: String,
    applied_font: (f32, Option<String>),
    command_depth: usize,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Vec<String>) -> Self {
        let paths = Paths::new();
        let (registry, syntax_errors) = SyntaxRegistry::load(&[paths.packages()]);
        let mut app = Self {
            paths,
            settings: Settings::default(),
            keymap: Keymap::default_keymap(),
            registry,
            plugins: PluginHost::new(),
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            untitled_count: 0,
            project: None,
            overlay: None,
            panel: Panel::None,
            find: FindState::default(),
            console_input: String::new(),
            modal: Modal::None,
            status: None,
            pending_keys: Vec::new(),
            closed_files: Vec::new(),
            clipboard_lines: None,
            sidebar_visible: true,
            minimap_visible: true,
            distraction_free: false,
            fullscreen: false,
            focus_editor: true,
            caret_epoch: Instant::now(),
            palette: default_palette(),
            exit_confirmed: false,
            window_title: String::new(),
            applied_scheme: String::new(),
            applied_font: (0.0, None),
            command_depth: 0,
        };
        app.reload_config();
        for e in syntax_errors {
            app.plugins.log(format!("package error: {e}"));
        }
        app.sidebar_visible = app.settings.show_sidebar;
        app.minimap_visible = app.settings.show_minimap;
        app.plugins.reload(&app.paths.packages(), app.settings.to_value());
        if app.settings.hot_exit {
            app.restore_session();
        }
        for arg in args {
            app.open_path_arg(&arg);
        }
        if app.tabs.is_empty() {
            app.new_file();
        }
        app.apply_style(&cc.egui_ctx);
        app
    }

    // ---- configuration ---------------------------------------------------

    /// Loads user settings and key bindings from disk.
    pub fn reload_config(&mut self) {
        match std::fs::read_to_string(self.paths.user_settings()) {
            Ok(src) => match Settings::with_user_json(&src) {
                Ok(s) => self.settings = s,
                Err(e) => self.set_status(format!("Error in Preferences.json: {e}")),
            },
            Err(_) => self.settings = Settings::default(),
        }
        let mut keymap = Keymap::default_keymap();
        if let Ok(src) = std::fs::read_to_string(self.paths.user_keymap()) {
            match Keymap::from_json(&src) {
                Ok(user) => keymap.extend(user),
                Err(e) => self.set_status(format!("Error in Default.keymap.json: {e}")),
            }
        }
        self.keymap = keymap;
        self.plugins.set_settings(self.settings.to_value());
        let settings = self.settings.clone();
        for tab in &mut self.tabs {
            apply_doc_settings(&mut tab.doc, &settings, false);
        }
    }

    /// Persists one setting to the user's Preferences.json.
    pub fn save_user_setting(&mut self, key: &str, value: Value) {
        let path = self.paths.user_settings();
        let src = std::fs::read_to_string(&path).unwrap_or_else(|_| "{}".into());
        let mut obj: Value = serde_json::from_str(&strip_json_comments(&src)).unwrap_or_else(|_| json!({}));
        if !obj.is_object() {
            obj = json!({});
        }
        obj[key] = value;
        let text = serde_json::to_string_pretty(&obj).unwrap_or_default();
        if let Err(e) = std::fs::write(&path, text + "\n") {
            self.set_status(format!("Could not save settings: {e}"));
        }
    }

    pub fn colors(&self) -> ThemeColors {
        ThemeColors::from_theme(self.registry.theme(&self.settings.color_scheme))
    }

    pub fn editor_font(&self) -> FontId {
        let family = if self.settings.font_file.is_some() {
            egui::FontFamily::Name("user-mono".into())
        } else {
            egui::FontFamily::Monospace
        };
        FontId::new(self.settings.font_size, family)
    }

    /// Applies colors, fonts and zoom whenever the relevant settings change.
    pub fn apply_style(&mut self, ctx: &egui::Context) {
        let font_key = (self.settings.ui_scale, self.settings.font_file.clone());
        if self.applied_font != font_key {
            self.applied_font = font_key;
            let mut fonts = egui::FontDefinitions::default();
            if let Some(path) = &self.settings.font_file {
                match std::fs::read(path) {
                    Ok(bytes) => {
                        fonts.font_data.insert("user-mono".into(), egui::FontData::from_owned(bytes).into());
                        let mut family = vec!["user-mono".to_string()];
                        family.extend(fonts.families[&egui::FontFamily::Monospace].iter().cloned());
                        fonts.families.insert(egui::FontFamily::Name("user-mono".into()), family);
                    }
                    Err(e) => {
                        self.settings.font_file = None;
                        self.set_status(format!("Could not load font_file: {e}"));
                    }
                }
            }
            ctx.set_fonts(fonts);
            ctx.set_zoom_factor(self.settings.ui_scale.clamp(0.5, 3.0));
        }
        if self.applied_scheme == self.settings.color_scheme {
            return;
        }
        self.applied_scheme = self.settings.color_scheme.clone();
        let colors = self.colors();
        let bg = c32(colors.background);
        let fg = c32(colors.foreground);
        let shade = |t: f32| lerp_color(bg, fg, t);
        let mut visuals = if colors.is_dark() { Visuals::dark() } else { Visuals::light() };
        visuals.panel_fill = shade(0.05);
        visuals.window_fill = shade(0.08);
        visuals.extreme_bg_color = shade(0.02);
        visuals.faint_bg_color = shade(0.04);
        visuals.selection.bg_fill = c32(colors.selection);
        visuals.selection.stroke.color = fg;
        visuals.widgets.noninteractive.bg_fill = shade(0.05);
        visuals.widgets.noninteractive.fg_stroke.color = shade(0.75);
        visuals.widgets.inactive.fg_stroke.color = shade(0.8);
        visuals.widgets.inactive.weak_bg_fill = shade(0.1);
        visuals.widgets.hovered.weak_bg_fill = shade(0.16);
        visuals.widgets.active.weak_bg_fill = shade(0.22);
        visuals.override_text_color = Some(shade(0.85));
        ctx.set_visuals(visuals);
    }

    // ---- tabs & files ----------------------------------------------------

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    fn push_tab(&mut self, doc: Document, untitled: Option<String>) -> usize {
        let first_line = doc.line_text(0);
        let syntax = doc.syntax.clone().unwrap_or_else(|| self.registry.detect(doc.path(), &first_line).name.clone());
        let mut doc = doc;
        doc.syntax = Some(syntax.clone());
        let mtime = doc.path().and_then(file_mtime);
        let id = self.next_id;
        self.next_id += 1;
        let revision = doc.revision();
        self.tabs.push(Tab {
            id,
            doc,
            view: ViewState::new(syntax),
            untitled,
            read_only: false,
            mtime,
            last_revision: revision,
        });
        self.tabs.len() - 1
    }

    pub fn new_file(&mut self) {
        self.untitled_count += 1;
        let mut doc = Document::new();
        apply_doc_settings(&mut doc, &self.settings, false);
        doc.syntax = Some(self.registry.plain_text().name.clone());
        let name =
            if self.untitled_count == 1 { "untitled".to_string() } else { format!("untitled {}", self.untitled_count) };
        self.active = self.push_tab(doc, Some(name));
        self.focus_editor = true;
    }

    /// Opens a command-line argument: a folder, a file, or `file:line`.
    fn open_path_arg(&mut self, arg: &str) {
        let path = PathBuf::from(arg);
        if path.is_dir() {
            self.open_folder(path);
            return;
        }
        if !path.exists() {
            if let Some((file, line)) = arg.rsplit_once(':') {
                if let (Ok(line), true) = (line.parse::<usize>(), Path::new(file).is_file()) {
                    self.open_file(Path::new(file), Some(line));
                    return;
                }
            }
        }
        self.open_file(&path, None);
    }

    /// Opens (or focuses) a file, optionally jumping to a 1-based line.
    pub fn open_file(&mut self, path: &Path, line: Option<usize>) {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let existing = self.tabs.iter().position(|t| {
            t.doc.path().is_some_and(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) == canonical)
        });
        let index = match existing {
            Some(i) => i,
            None => {
                let doc = if path.exists() {
                    match Document::open(path) {
                        Ok(d) => d,
                        Err(e) => {
                            self.modal = Modal::Message(format!("Could not open {}:\n{e}", path.display()));
                            return;
                        }
                    }
                } else {
                    // Opening a path that doesn't exist yet creates it on first save.
                    let mut d = Document::new();
                    d.set_path(Some(path.to_path_buf()));
                    d
                };
                let mut doc = doc;
                apply_doc_settings(&mut doc, &self.settings, true);
                if doc.lossy {
                    self.set_status(format!("{} is not valid UTF-8; invalid bytes were replaced", path.display()));
                }
                let i = self.push_tab(doc, None);
                self.closed_files.retain(|p| p != path);
                self.fire_event("load", i);
                i
            }
        };
        self.active = index;
        if let Some(line) = line {
            let tab = &mut self.tabs[index];
            tab.doc.goto_line(line.saturating_sub(1));
            tab.view.scroll_to_cursor = true;
            tab.view.center_cursor = true;
        }
        self.focus_editor = true;
        self.fire_event("activated", index);
    }

    pub fn open_folder(&mut self, path: PathBuf) {
        let root = std::fs::canonicalize(&path).unwrap_or(path);
        self.project =
            Some(Project::open(root, &self.settings.folder_exclude_patterns, &self.settings.file_exclude_patterns));
        self.sidebar_visible = true;
    }

    /// Saves a tab, prompting for a path if it has none. Returns false if not saved.
    pub fn save_tab(&mut self, index: usize, save_as: bool) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        if self.tabs[index].read_only {
            self.set_status("This view is read-only".into());
            return false;
        }
        let target = if save_as || self.tabs[index].doc.path().is_none() {
            let tab = &self.tabs[index];
            let dir = tab
                .doc
                .path()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .or_else(|| self.project.as_ref().map(|p| p.root.clone()))
                .or_else(|| (tab.doc.syntax.as_deref() == Some("Lua")).then(|| self.paths.user_package()));
            let mut dialog = rfd::FileDialog::new().set_file_name(tab.title());
            if let Some(dir) = dir {
                dialog = dialog.set_directory(dir);
            }
            match dialog.save_file() {
                Some(p) => Some(p),
                None => return false,
            }
        } else {
            None
        };

        self.fire_event("pre_save", index);
        let settings = self.settings.clone();
        let tab = &mut self.tabs[index];
        if settings.trim_trailing_white_space_on_save {
            tab.doc.trim_trailing_whitespace();
        }
        if settings.ensure_newline_at_eof_on_save {
            tab.doc.ensure_newline_at_eof();
        }
        if let Err(e) = tab.doc.save(target.as_deref()) {
            let name = tab.title();
            self.modal = Modal::Message(format!("Could not save {name}:\n{e}"));
            return false;
        }
        tab.untitled = None;
        tab.mtime = tab.doc.path().and_then(file_mtime);
        if target.is_some() {
            let first = tab.doc.line_text(0);
            let syntax = self.registry.detect(tab.doc.path(), &first).name.clone();
            if syntax != self.registry.plain_text().name || tab.view.syntax == self.registry.plain_text().name {
                tab.view.syntax = syntax.clone();
                tab.doc.syntax = Some(syntax);
            }
        }
        let saved_path = tab.doc.path().map(Path::to_path_buf);
        let title = tab.title();
        self.set_status(format!("Saved {title}"));
        self.fire_event("post_save", index);

        if let Some(p) = saved_path {
            if p == self.paths.user_settings() || p == self.paths.user_keymap() {
                self.reload_config();
                self.set_status("Settings reloaded".into());
            } else if p.starts_with(self.paths.packages()) && p.extension().is_some_and(|e| e == "lua") {
                self.reload_plugins();
            }
        }
        true
    }

    /// Closes tabs, asking about unsaved changes first.
    pub fn request_close(&mut self, ids: Vec<u64>, exit: bool) {
        let dirty: Vec<u64> = ids
            .iter()
            .copied()
            .filter(|id| self.tabs.iter().any(|t| t.id == *id && t.doc.is_dirty() && !t.read_only))
            .collect();
        for id in ids.iter().filter(|id| !dirty.contains(id)) {
            self.close_tab_now(*id);
        }
        if dirty.is_empty() {
            if exit {
                self.exit_confirmed = true;
            }
        } else {
            self.modal = Modal::ConfirmClose { tabs: dirty, exit };
        }
    }

    pub fn close_tab_now(&mut self, id: u64) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        self.fire_event("close", index);
        let tab = self.tabs.remove(index);
        if let Some(p) = tab.doc.path() {
            self.closed_files.push(p.to_path_buf());
        }
        if self.active >= index && self.active > 0 {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        self.focus_editor = true;
    }

    pub fn reload_plugins(&mut self) {
        self.plugins.reload(&self.paths.packages(), self.settings.to_value());
        let n = self.plugins.commands().len();
        self.set_status(format!("Plugins reloaded: {n} commands"));
    }

    pub fn set_status(&mut self, msg: String) {
        self.status = Some((msg, Instant::now()));
    }

    pub fn status_text(&self) -> Option<&str> {
        self.status.as_ref().filter(|(_, t)| t.elapsed().as_secs() < 6).map(|(m, _)| m.as_str())
    }

    pub fn reset_caret(&mut self) {
        self.caret_epoch = Instant::now();
    }

    pub fn caret_visible(&self) -> bool {
        !self.settings.caret_blink || (self.caret_epoch.elapsed().as_millis() / 530).is_multiple_of(2)
    }

    // ---- plugins -----------------------------------------------------------

    fn fire_event(&mut self, event: &str, index: usize) {
        if !self.plugins.has_listeners(event) {
            return;
        }
        if let Some(tab) = self.tabs.get_mut(index) {
            self.plugins.fire(event, &mut tab.doc);
        }
    }

    pub fn process_plugin_requests(&mut self, ctx: &egui::Context) {
        for req in self.plugins.take_requests() {
            match req {
                HostRequest::Status(s) => self.set_status(s),
                HostRequest::Message(s) => self.modal = Modal::Message(s),
                HostRequest::RunCommand { name, args } => self.run_command(ctx, &name, &args),
                HostRequest::OpenFile(p) => self.open_file(&p, None),
                HostRequest::SetClipboard(s) => ctx.copy_text(s),
                HostRequest::SetSyntax(s) => self.set_syntax(&s),
            }
        }
    }

    /// Fires `modified` for tabs whose text changed since the last frame.
    pub fn notify_modifications(&mut self) {
        let has_listeners = self.plugins.has_listeners("modified");
        for i in 0..self.tabs.len() {
            let rev = self.tabs[i].doc.revision();
            if rev != self.tabs[i].last_revision {
                self.tabs[i].last_revision = rev;
                if has_listeners {
                    self.fire_event("modified", i);
                }
            }
        }
    }

    // ---- keyboard ------------------------------------------------------------

    /// Routes this frame's keyboard events to key bindings and the editor.
    pub fn handle_keyboard(&mut self, ctx: &egui::Context) {
        let editor_id = Id::unique(EDITOR_ID);
        let focused = ctx.memory(|m| m.focused());
        let editor_focused = focused.is_none_or(|f| f == editor_id) && self.modal_is_none();
        let events = ctx.input(|i| i.events.clone());
        let mut handled_key = false;

        for event in events {
            match event {
                egui::Event::Key { key, pressed: true, modifiers, .. } => {
                    let Some(combo) = key_combo(key, modifiers) else { continue };
                    self.pending_keys.push(combo);
                    let overlay = self.overlay.is_some();
                    let panel = self.panel != Panel::None;
                    let multi = self.active_tab().is_some_and(|t| t.doc.sels.len() > 1);
                    let lookup = self.keymap.lookup(&self.pending_keys, |c| match c {
                        "overlay_visible" => overlay,
                        "panel_visible" => panel,
                        "has_multiple_selections" => multi,
                        _ => false,
                    });
                    match lookup {
                        Lookup::Prefix => {
                            let label: Vec<String> = self.pending_keys.iter().map(KeyCombo::label).collect();
                            self.set_status(format!("{} was pressed, waiting for second key…", label.join(", ")));
                        }
                        Lookup::Match(binding) => {
                            let (command, args) = (binding.command.clone(), binding.args.clone());
                            self.pending_keys.clear();
                            let editor_only = TEXT_COMMANDS.contains(&command.as_str())
                                || matches!(command.as_str(), "copy" | "cut" | "paste");
                            if editor_focused || !editor_only {
                                handled_key = modifiers.ctrl || modifiers.alt || modifiers.mac_cmd;
                                self.run_command(ctx, &command, &args);
                                if editor_only {
                                    self.reset_caret();
                                }
                            }
                        }
                        Lookup::None => {
                            self.pending_keys.clear();
                        }
                    }
                }
                egui::Event::Text(text) if editor_focused && !handled_key => {
                    self.edit_active(|doc| doc.insert_text(&text));
                }
                egui::Event::Ime(egui::ImeEvent::Commit(text))
                    if editor_focused && !text.is_empty() && text != "\n" && text != "\r" =>
                {
                    self.edit_active(|doc| doc.insert_text(&text));
                }
                egui::Event::Copy if editor_focused => self.run_command(ctx, "copy", &Value::Null),
                egui::Event::Cut if editor_focused => self.run_command(ctx, "cut", &Value::Null),
                egui::Event::Paste(text) if editor_focused => self.paste_text(&text),
                egui::Event::WindowFocused(true) => self.check_disk_changes(),
                _ => {}
            }
        }
    }

    fn modal_is_none(&self) -> bool {
        matches!(self.modal, Modal::None)
    }

    /// Runs an edit on the active document and scrolls to the cursor.
    fn edit_active(&mut self, f: impl FnOnce(&mut Document)) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let rev = tab.doc.revision();
        f(&mut tab.doc);
        if tab.read_only && tab.doc.revision() != rev {
            tab.doc.undo();
            self.set_status("This view is read-only".into());
            return;
        }
        tab.view.scroll_to_cursor = true;
        self.reset_caret();
    }

    fn paste_text(&mut self, text: &str) {
        let whole = self.clipboard_lines.as_deref() == Some(text);
        self.edit_active(|doc| doc.paste(text, whole));
    }

    pub fn check_disk_changes(&mut self) {
        let mut reloaded = Vec::new();
        for tab in &mut self.tabs {
            let Some(path) = tab.doc.path() else { continue };
            let Some(mtime) = file_mtime(path) else { continue };
            if tab.mtime.is_some_and(|m| m != mtime) {
                tab.mtime = Some(mtime);
                if tab.doc.is_dirty() {
                    reloaded.push(format!("{} changed on disk (unsaved changes kept)", tab.title()));
                } else if tab.doc.reload().is_ok() {
                    reloaded.push(format!("Reloaded {}", tab.title()));
                }
            }
        }
        if let Some(msg) = reloaded.pop() {
            self.set_status(msg);
        }
    }

    // ---- commands ------------------------------------------------------------

    /// Runs an app, plugin or text command by name.
    pub fn run_command(&mut self, ctx: &egui::Context, name: &str, args: &Value) {
        if self.command_depth > 8 {
            self.set_status(format!("Command recursion too deep at {name}"));
            return;
        }
        self.command_depth += 1;
        self.run_command_inner(ctx, name, args);
        self.command_depth -= 1;
    }

    fn run_command_inner(&mut self, ctx: &egui::Context, name: &str, args: &Value) {
        let arg_str = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        match name {
            "new_file" => self.new_file(),
            "prompt_open_file" => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(dir) = self.current_dir() {
                    dialog = dialog.set_directory(dir);
                }
                for p in dialog.pick_files().unwrap_or_default() {
                    self.open_file(&p, None);
                }
            }
            "prompt_open_folder" => {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.open_folder(p);
                }
            }
            "open_file" => {
                let line = args.get("line").and_then(Value::as_u64).map(|l| l as usize);
                self.open_file(Path::new(&arg_str("file")), line);
            }
            "save" => {
                self.save_tab(self.active, false);
            }
            "prompt_save_as" => {
                self.save_tab(self.active, true);
            }
            "save_all" => {
                for i in 0..self.tabs.len() {
                    if self.tabs[i].doc.is_dirty() && self.tabs[i].doc.path().is_some() && !self.tabs[i].read_only {
                        self.save_tab(i, false);
                    }
                }
            }
            "revert_file" => {
                if let Some(tab) = self.active_tab_mut() {
                    if let Err(e) = tab.doc.reload() {
                        self.set_status(format!("Could not revert: {e}"));
                    }
                }
            }
            "close_file" => {
                if let Some(id) = self.active_tab().map(|t| t.id) {
                    self.request_close(vec![id], false);
                }
            }
            "close_all" => {
                let ids = self.tabs.iter().map(|t| t.id).collect();
                self.request_close(ids, false);
            }
            "reopen_last_file" => {
                if let Some(p) = self.closed_files.pop() {
                    self.open_file(&p, None);
                }
            }
            "exit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            "close_folder" => self.project = None,
            "refresh_folder" => {
                if let Some(p) = &mut self.project {
                    p.reindex();
                }
            }
            "next_view" | "prev_view" if !self.tabs.is_empty() => {
                let n = self.tabs.len();
                self.active = if name == "next_view" { (self.active + 1) % n } else { (self.active + n - 1) % n };
                self.focus_editor = true;
                self.fire_event("activated", self.active);
            }
            "select_by_index" => {
                let i = args.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                if i < self.tabs.len() {
                    self.active = i;
                    self.focus_editor = true;
                    self.fire_event("activated", i);
                }
            }
            "show_overlay" => {
                let kind = match arg_str("overlay").as_str() {
                    "command_palette" => OverlayKind::Palette,
                    "syntax" => OverlayKind::Syntax,
                    "color_scheme" => OverlayKind::ColorScheme,
                    _ => OverlayKind::Goto,
                };
                self.show_overlay(kind, &arg_str("text"));
            }
            "hide_overlay" => self.hide_overlay(true),
            "show_panel" => {
                let panel = match arg_str("panel").as_str() {
                    "replace" => Panel::Replace,
                    "console" => Panel::Console,
                    _ => Panel::Find,
                };
                if panel == Panel::Console && self.panel == Panel::Console {
                    self.panel = Panel::None;
                    self.focus_editor = true;
                    return;
                }
                if panel != Panel::Console {
                    self.prefill_find();
                }
                self.panel = panel;
                self.find.focus_requested = true;
            }
            "hide_panel" => {
                self.panel = Panel::None;
                self.focus_editor = true;
            }
            "find_next" | "find_prev" => self.find_step(name == "find_next"),
            "find_all" => self.find_all(),
            "replace_next" => self.replace_next(),
            "replace_all" => self.replace_all(),
            "toggle_side_bar" => self.sidebar_visible = !self.sidebar_visible,
            "toggle_minimap" => self.minimap_visible = !self.minimap_visible,
            "toggle_setting" => match arg_str("setting").as_str() {
                "line_numbers" => self.settings.line_numbers = !self.settings.line_numbers,
                "draw_white_space" => self.settings.draw_white_space = !self.settings.draw_white_space,
                "highlight_line" => self.settings.highlight_line = !self.settings.highlight_line,
                other => self.set_status(format!("Unknown setting: {other}")),
            },
            "increase_font_size" | "decrease_font_size" | "reset_font_size" => {
                let size = match name {
                    "increase_font_size" => (self.settings.font_size + 1.0).min(72.0),
                    "decrease_font_size" => (self.settings.font_size - 1.0).max(6.0),
                    _ => Settings::default().font_size,
                };
                self.settings.font_size = size;
                self.save_user_setting("font_size", json!(size));
            }
            "toggle_full_screen" => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            "toggle_distraction_free" => {
                self.distraction_free = !self.distraction_free;
                self.fullscreen = self.distraction_free;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            "edit_settings" => {
                self.open_config_pair(self.paths.user_settings(), "Preferences (Default)", DEFAULT_SETTINGS, "JSON")
            }
            "edit_keymap" => self.open_config_pair(
                self.paths.user_keymap(),
                "Key Bindings (Default)",
                subliminal_core::keymap::DEFAULT_KEYMAP,
                "JSON",
            ),
            "open_packages_folder" => open_in_file_manager(&self.paths.packages()),
            "reload_plugins" => self.reload_plugins(),
            "new_plugin" => {
                self.new_file();
                let lua = self.registry.by_name("Lua").map(|s| s.name.clone());
                if let Some(tab) = self.active_tab_mut() {
                    tab.doc.insert_text(NEW_PLUGIN_TEMPLATE);
                    tab.doc.set_selections(Selections::single(Selection::cursor(0)));
                    tab.untitled = Some("my_plugin.lua".into());
                    if let Some(lua) = lua {
                        tab.view.syntax = lua.clone();
                        tab.doc.syntax = Some(lua);
                    }
                }
            }
            "show_about" => self.modal = Modal::About,
            "set_syntax" => self.set_syntax(&arg_str("syntax")),
            "set_color_scheme" => {
                let scheme = arg_str("name");
                self.settings.color_scheme = scheme.clone();
                self.save_user_setting("color_scheme", json!(scheme));
            }
            "set_indentation" => {
                if let Some(tab) = self.active_tab_mut() {
                    if let Some(size) = args.get("tab_size").and_then(Value::as_u64) {
                        tab.doc.tab_size = size.clamp(1, 16) as usize;
                    }
                    if let Some(spaces) = args.get("translate_tabs_to_spaces").and_then(Value::as_bool) {
                        tab.doc.convert_indentation(spaces);
                    }
                }
            }
            "set_line_ending" => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.doc.line_ending = if arg_str("type") == "windows" { LineEnding::CrLf } else { LineEnding::Lf };
                    tab.doc.mark_unsaved();
                }
            }
            "copy" | "cut" => {
                let Some(tab) = self.tabs.get_mut(self.active) else { return };
                let (text, whole) = if name == "cut" && !tab.read_only { tab.doc.cut() } else { tab.doc.copy_text() };
                tab.view.scroll_to_cursor = true;
                self.clipboard_lines = whole.then(|| text.clone());
                ctx.copy_text(text);
            }
            "paste" => match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                Ok(text) => self.paste_text(&text),
                Err(e) => self.set_status(format!("Clipboard unavailable: {e}")),
            },
            "scroll_lines" => {
                let amount = args.get("amount").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                if let Some(tab) = self.active_tab_mut() {
                    tab.view.scroll_line = (tab.view.scroll_line - amount).max(0.0);
                }
            }
            _ if self.plugins.has_command(name) => {
                let doc = self.tabs.get_mut(self.active).map(|t| &mut t.doc);
                if let Err(e) = self.plugins.run_command(name, doc, args) {
                    self.set_status(e);
                }
                if let Some(tab) = self.active_tab_mut() {
                    tab.view.scroll_to_cursor = true;
                }
                self.process_plugin_requests(ctx);
            }
            _ if TEXT_COMMANDS.contains(&name) => {
                let args = args.clone();
                let name = name.to_string();
                self.edit_active(|doc| {
                    run_text_command(doc, &name, &args);
                });
            }
            _ => self.set_status(format!("Unknown command: {name}")),
        }
    }

    fn current_dir(&self) -> Option<PathBuf> {
        self.active_tab()
            .and_then(|t| t.doc.path())
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| self.project.as_ref().map(|p| p.root.clone()))
    }

    /// Opens a user config file next to a read-only copy of the defaults.
    fn open_config_pair(&mut self, user: PathBuf, default_title: &str, default_text: &str, syntax: &str) {
        let existing = self.tabs.iter().position(|t| t.read_only && t.untitled.as_deref() == Some(default_title));
        if existing.is_none() {
            let mut doc = Document::from_text(default_text);
            doc.syntax = self.registry.by_name(syntax).map(|s| s.name.clone());
            let i = self.push_tab(doc, Some(default_title.to_string()));
            self.tabs[i].read_only = true;
        }
        self.open_file(&user, None);
    }

    pub fn set_syntax(&mut self, name: &str) {
        let Some(syntax) = self.registry.by_name(name).map(|s| s.name.clone()) else {
            self.set_status(format!("Unknown syntax: {name}"));
            return;
        };
        if let Some(tab) = self.active_tab_mut() {
            tab.view.syntax = syntax.clone();
            tab.doc.syntax = Some(syntax);
            tab.view.highlight.reset();
        }
    }

    // ---- overlays --------------------------------------------------------------

    pub fn show_overlay(&mut self, kind: OverlayKind, text: &str) {
        let restore = self.active_tab().map(|t| (t.doc.sels.clone(), t.view.scroll_line));
        if kind == OverlayKind::Goto {
            if let Some(p) = &mut self.project {
                p.refresh_if_stale(15);
            }
        }
        let original_scheme = (kind == OverlayKind::ColorScheme).then(|| self.settings.color_scheme.clone());
        let selected = match kind {
            OverlayKind::ColorScheme => {
                self.registry.theme_names().iter().position(|n| *n == self.settings.color_scheme).unwrap_or(0)
            }
            OverlayKind::Syntax => {
                let current = self.active_tab().map(|t| t.view.syntax.clone()).unwrap_or_default();
                self.registry.syntax_names().iter().position(|n| *n == current).unwrap_or(0)
            }
            _ => 0,
        };
        self.overlay = Some(OverlayState {
            kind,
            query: text.to_string(),
            selected,
            focus_requested: true,
            restore,
            original_scheme,
            last_preview: None,
        });
    }

    /// Closes the overlay; `cancel` restores any previewed state.
    pub fn hide_overlay(&mut self, cancel: bool) {
        if let Some(o) = self.overlay.take() {
            if cancel {
                if let (Some((sels, scroll)), Some(tab)) = (o.restore, self.tabs.get_mut(self.active)) {
                    tab.doc.set_selections(sels);
                    tab.view.scroll_line = scroll;
                }
                if let Some(scheme) = o.original_scheme {
                    self.settings.color_scheme = scheme;
                }
            }
        }
        self.focus_editor = true;
    }

    // ---- find ------------------------------------------------------------------

    fn prefill_find(&mut self) {
        if let Some(tab) = self.active_tab() {
            let s = tab.doc.sels.primary();
            if !s.is_empty() && tab.doc.line_of(s.start()) == tab.doc.line_of(s.end()) {
                self.find.pattern = tab.doc.slice(s.start(), s.end());
                if self.find.opts.regex {
                    self.find.pattern = regex_escape(&self.find.pattern);
                }
            }
        }
    }

    /// Recomputes matches when the pattern, options or text changed.
    /// Returns true when the pattern itself changed (for incremental search).
    pub fn update_find_matches(&mut self) -> bool {
        let Some(tab) = self.tabs.get(self.active) else { return false };
        let key = (self.find.pattern.clone(), self.find.opts.clone(), tab.doc.revision(), tab.id);
        if self.find.key.as_ref() == Some(&key) {
            return false;
        }
        let pattern_changed = self.find.key.as_ref().is_none_or(|k| k.0 != key.0 || k.1 != key.1);
        self.find.key = Some(key);
        match search::Search::new(&tab.doc, &self.find.pattern, &self.find.opts) {
            Ok(s) => {
                self.find.matches = s.matches;
                self.find.error = None;
            }
            Err(e) => {
                self.find.matches.clear();
                self.find.error = Some(e.to_string().lines().last().unwrap_or("invalid pattern").to_string());
            }
        }
        pattern_changed
    }

    /// Selects the first match at or after the cursor (used while typing in the find field).
    pub fn incremental_find(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let from = tab.doc.sels.primary().start();
        let found = self.find.matches.iter().find(|m| m.0 >= from).or(self.find.matches.first()).copied();
        if let Some((a, b)) = found {
            tab.doc.set_selections(Selections::single(Selection::new(a, b)));
            tab.view.scroll_to_cursor = true;
        }
    }

    pub fn find_step(&mut self, forward: bool) {
        if self.find.pattern.is_empty() {
            self.prefill_find();
        }
        let pattern = self.find.pattern.clone();
        let opts = self.find.opts.clone();
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        match search::find_next(&mut tab.doc, &pattern, &opts, forward) {
            Ok(true) => {
                tab.view.scroll_to_cursor = true;
                tab.view.center_cursor = true;
            }
            Ok(false) => self.set_status(format!("Unable to find {pattern}")),
            Err(e) => self.set_status(format!("Invalid pattern: {e}")),
        }
    }

    pub fn find_all(&mut self) {
        let (pattern, opts) = (self.find.pattern.clone(), self.find.opts.clone());
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        match search::find_all(&mut tab.doc, &pattern, &opts) {
            Ok(0) => self.set_status(format!("Unable to find {pattern}")),
            Ok(n) => {
                tab.view.scroll_to_cursor = true;
                self.set_status(format!("{n} matches selected"));
                self.panel = Panel::None;
                self.focus_editor = true;
            }
            Err(e) => self.set_status(format!("Invalid pattern: {e}")),
        }
    }

    pub fn replace_next(&mut self) {
        let (pattern, replacement, opts) =
            (self.find.pattern.clone(), self.find.replacement.clone(), self.find.opts.clone());
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        if tab.read_only {
            return;
        }
        match search::replace_next(&mut tab.doc, &pattern, &replacement, &opts) {
            Ok(_) => tab.view.scroll_to_cursor = true,
            Err(e) => self.set_status(format!("Invalid pattern: {e}")),
        }
    }

    pub fn replace_all(&mut self) {
        let (pattern, replacement, opts) =
            (self.find.pattern.clone(), self.find.replacement.clone(), self.find.opts.clone());
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        if tab.read_only {
            return;
        }
        match search::replace_all(&mut tab.doc, &pattern, &replacement, &opts) {
            Ok(n) => self.set_status(format!("Replaced {n} occurrences")),
            Err(e) => self.set_status(format!("Invalid pattern: {e}")),
        }
    }

    // ---- session ---------------------------------------------------------------

    pub fn save_session(&self) {
        let tabs = self
            .tabs
            .iter()
            .filter(|t| !t.read_only)
            .filter(|t| t.doc.path().is_some() || !t.doc.is_empty())
            .map(|t| SessionTab {
                path: t.doc.path().map(Path::to_path_buf),
                untitled: t.untitled.clone(),
                contents: (t.doc.is_dirty() || t.doc.path().is_none()).then(|| t.doc.rope().to_string()),
                selections: t.doc.sels.iter().map(|s| (s.anchor, s.head)).collect(),
                scroll: t.view.scroll_line,
                syntax: t.view.syntax.clone(),
            })
            .collect();
        let session = Session {
            folder: self.project.as_ref().map(|p| p.root.clone()),
            tabs,
            active: self.active,
            sidebar: self.sidebar_visible,
            minimap: self.minimap_visible,
        };
        if let Ok(text) = serde_json::to_string(&session) {
            let _ = std::fs::write(self.paths.session(), text);
        }
    }

    fn restore_session(&mut self) {
        let Ok(text) = std::fs::read_to_string(self.paths.session()) else { return };
        let Ok(session) = serde_json::from_str::<Session>(&text) else { return };
        if let Some(folder) = session.folder.filter(|f| f.is_dir()) {
            self.open_folder(folder);
        }
        self.sidebar_visible = session.sidebar;
        self.minimap_visible = session.minimap;
        for st in session.tabs {
            let doc = match (&st.contents, &st.path) {
                (Some(text), path) => {
                    let mut d = Document::from_text(text);
                    d.set_path(path.clone());
                    d.mark_unsaved();
                    d
                }
                (None, Some(path)) => match Document::open(path) {
                    Ok(d) => d,
                    Err(_) => continue,
                },
                (None, None) => continue,
            };
            let mut doc = doc;
            apply_doc_settings(&mut doc, &self.settings, st.contents.is_none());
            if self.registry.by_name(&st.syntax).is_some() {
                doc.syntax = Some(st.syntax.clone());
            }
            let sels: Vec<Selection> = st.selections.iter().map(|&(a, h)| Selection::new(a, h)).collect();
            doc.set_selections(Selections::from_vec(sels, 0));
            if st.untitled.is_some() {
                self.untitled_count += 1;
            }
            let i = self.push_tab(doc, st.untitled);
            self.tabs[i].view.scroll_line = st.scroll;
            self.tabs[i].view.scroll_to_cursor = false;
        }
        self.active = session.active.min(self.tabs.len().saturating_sub(1));
    }

    // ---- frame -----------------------------------------------------------------

    /// Handles the window close button: hot exit saves the session, otherwise ask about
    /// unsaved changes.
    pub fn handle_close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.settings.hot_exit {
            self.save_session();
            return;
        }
        if self.exit_confirmed {
            return;
        }
        let dirty: Vec<u64> = self.tabs.iter().filter(|t| t.doc.is_dirty() && !t.read_only).map(|t| t.id).collect();
        if !dirty.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.modal = Modal::ConfirmClose { tabs: dirty, exit: true };
        }
    }

    pub fn finish_frame(&mut self, ctx: &egui::Context) {
        if self.exit_confirmed {
            self.exit_confirmed = false;
            self.settings.hot_exit = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let title = match self.active_tab() {
            Some(t) => {
                let dirty = if t.doc.is_dirty() { " •" } else { "" };
                let project = self.project.as_ref().map(|p| format!(" ({})", p.name())).unwrap_or_default();
                format!("{}{dirty}{project} - Subliminal", t.title())
            }
            None => "Subliminal".to_string(),
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
        if self.focus_editor && self.overlay.is_none() && self.modal_is_none() {
            ctx.memory_mut(|m| m.request_focus(Id::unique(EDITOR_ID)));
            self.focus_editor = false;
        }
        if self.settings.caret_blink {
            let phase = self.caret_epoch.elapsed().as_millis() % 530;
            ctx.request_repaint_after(std::time::Duration::from_millis((530 - phase) as u64 + 5));
        }
    }

    /// Lets the plugin host and project index make progress.
    pub fn poll_background(&mut self, ctx: &egui::Context) {
        if let Some(p) = &mut self.project {
            if p.poll() {
                ctx.request_repaint();
            }
            if p.indexing {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        self.process_plugin_requests(ctx);
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for p in dropped {
            if p.is_dir() {
                self.open_folder(p);
            } else {
                self.open_file(&p, None);
            }
        }
    }

    pub fn render_context<'a>(&'a self, focused: bool) -> RenderContext<'a> {
        RenderContext {
            registry: &self.registry,
            settings: &self.settings,
            theme_name: &self.settings.color_scheme,
            colors: self.colors(),
            font: self.editor_font(),
            focused,
            caret_visible: self.caret_visible(),
            find_matches: if matches!(self.panel, Panel::Find | Panel::Replace) { &self.find.matches } else { &[] },
            minimap: self.minimap_visible && !self.distraction_free,
        }
    }

    /// Draws the editor for the active tab.
    pub fn editor_ui(&mut self, ui: &mut egui::Ui) {
        let editor_id = Id::unique(EDITOR_ID);
        let focused = ui.memory(|m| m.has_focus(editor_id));
        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    editor_id,
                    egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
                );
            });
        }
        if self.tabs.is_empty() {
            return;
        }
        if matches!(self.panel, Panel::Find | Panel::Replace) {
            self.update_find_matches();
        }
        let mut tab = self.tabs.remove(self.active);
        let output = {
            let rc = self.render_context(focused);
            editor_view::show(ui, editor_id, &mut tab.doc, &mut tab.view, &rc)
        };
        self.tabs.insert(self.active, tab);
        if output.clicked {
            ui.memory_mut(|m| m.request_focus(editor_id));
            self.reset_caret();
            if self.overlay.is_some() {
                self.hide_overlay(false);
            }
        }
        if let Some(cmd) = output.command {
            self.run_command(ui.ctx(), &cmd, &Value::Null);
        }
    }
}

/// Applies indentation and editing settings to a document.
fn apply_doc_settings(doc: &mut Document, settings: &Settings, detect: bool) {
    doc.tab_size = settings.tab_size.max(1);
    doc.translate_tabs = settings.translate_tabs_to_spaces;
    doc.auto_indent = settings.auto_indent;
    doc.auto_pair = settings.auto_match_enabled;
    if detect && settings.detect_indentation {
        doc.detect_indentation();
    }
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn regex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub fn open_in_file_manager(path: &Path) {
    let _ = std::fs::create_dir_all(path);
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(path).spawn();
}

/// Converts an egui key press into a keymap combo.
pub fn key_combo(key: egui::Key, mods: egui::Modifiers) -> Option<KeyCombo> {
    use egui::Key as K;
    let name = match key {
        K::ArrowDown => "down",
        K::ArrowUp => "up",
        K::ArrowLeft => "left",
        K::ArrowRight => "right",
        K::Escape => "escape",
        K::Tab => "tab",
        K::Backspace => "backspace",
        K::Enter => "enter",
        K::Space => "space",
        K::Insert => "insert",
        K::Delete => "delete",
        K::Home => "home",
        K::End => "end",
        K::PageUp => "pageup",
        K::PageDown => "pagedown",
        K::Comma => ",",
        K::Period => ".",
        K::Slash => "/",
        K::Backslash => "\\",
        K::Semicolon => ";",
        K::Quote => "'",
        K::OpenBracket => "[",
        K::CloseBracket => "]",
        K::Backtick => "`",
        K::Minus => "-",
        K::Equals => "=",
        K::Plus => "+",
        K::Colon => ":",
        K::Pipe => "|",
        K::Questionmark => "?",
        K::Exclamationmark => "!",
        K::OpenCurlyBracket => "{",
        K::CloseCurlyBracket => "}",
        other => {
            let n = other.name();
            if n.len() == 1 || (n.starts_with('F') && n[1..].parse::<u8>().is_ok()) {
                return Some(KeyCombo {
                    ctrl: mods.ctrl,
                    alt: mods.alt,
                    shift: mods.shift,
                    logo: mods.mac_cmd,
                    key: n.to_ascii_lowercase(),
                });
            }
            return None;
        }
    };
    Some(KeyCombo { ctrl: mods.ctrl, alt: mods.alt, shift: mods.shift, logo: mods.mac_cmd, key: name.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_combos_match_keymap_syntax() {
        let mods = egui::Modifiers { ctrl: true, shift: true, ..Default::default() };
        let combo = key_combo(egui::Key::P, mods).unwrap();
        assert_eq!(combo, KeyCombo::parse("ctrl+shift+p").unwrap());
        assert_eq!(key_combo(egui::Key::F3, egui::Modifiers::NONE).unwrap().key, "f3");
        assert_eq!(key_combo(egui::Key::Num1, egui::Modifiers::NONE).unwrap().key, "1");
        assert_eq!(key_combo(egui::Key::OpenBracket, egui::Modifiers::NONE).unwrap().key, "[");
    }

    #[test]
    fn escapes_regex() {
        assert_eq!(regex_escape("a.b(c)"), "a\\.b\\(c\\)");
    }
}
