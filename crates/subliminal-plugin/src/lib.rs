//! Lua plugin host.
//!
//! Plugins are Lua 5.4 files in the Packages folder. They register commands and event
//! listeners through the global `subliminal` table and edit text through a `view` object.
//! Positions are 0-based char offsets, rows and columns are 0-based, like Sublime's API.
//! See `docs/PLUGINS.md` for the full reference.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use mlua::{Function, Lua, LuaSerdeExt, RegistryKey, Table, UserData, UserDataMethods, Value};
use serde_json::Value as Json;
use subliminal_core::commands::run_text_command;
use subliminal_core::search::{Search, SearchOptions};
use subliminal_core::{Document, Edit, EditKind, Selection, Selections};

/// Plugins bundled with the editor, loaded before user plugins.
const BUILTIN_PLUGINS: &[(&str, &str)] = &[("Default/text_tools.lua", include_str!("../plugins/text_tools.lua"))];

/// Something a plugin asked the editor to do after the Lua call returns.
#[derive(Clone, Debug, PartialEq)]
pub enum HostRequest {
    Status(String),
    Message(String),
    RunCommand { name: String, args: Json },
    OpenFile(PathBuf),
    SetClipboard(String),
    SetSyntax(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginCommand {
    pub name: String,
    pub caption: String,
    pub plugin: String,
}

/// Events plugins can listen to with `subliminal.on(event, fn(view))`.
pub const EVENTS: &[&str] = &["load", "pre_save", "post_save", "modified", "activated", "close"];

#[derive(Default)]
struct Shared {
    requests: Vec<HostRequest>,
    log: Vec<String>,
    commands: Vec<(PluginCommand, RegistryKey)>,
    listeners: HashMap<String, Vec<RegistryKey>>,
    settings: Json,
    current_plugin: String,
    packages_path: PathBuf,
}

pub struct PluginHost {
    lua: Lua,
    shared: Rc<RefCell<Shared>>,
}

impl Default for PluginHost {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginHost {
    pub fn new() -> Self {
        let lua = Lua::new();
        let shared = Rc::new(RefCell::new(Shared::default()));
        if let Err(e) = install_api(&lua, &shared) {
            shared.borrow_mut().log.push(format!("failed to set up plugin API: {e}"));
        }
        Self { lua, shared }
    }

    /// Discards all loaded plugins and loads the built-in ones plus those in `packages`.
    pub fn reload(&mut self, packages: &Path, settings: Json) {
        let log = std::mem::take(&mut self.shared.borrow_mut().log);
        *self = Self::new();
        {
            let mut s = self.shared.borrow_mut();
            s.log = log;
            s.settings = settings;
            s.packages_path = packages.to_path_buf();
        }
        for (name, src) in BUILTIN_PLUGINS {
            self.load_source(name, src, None);
        }
        for file in plugin_files(packages) {
            let name = file.strip_prefix(packages).unwrap_or(&file).to_string_lossy().replace('\\', "/");
            match std::fs::read_to_string(&file) {
                Ok(src) => self.load_source(&name, &src, file.parent()),
                Err(e) => self.log(format!("{name}: {e}")),
            }
        }
        let n = self.shared.borrow().commands.len();
        self.log(format!("plugins loaded ({n} commands)"));
    }

    /// Runs one plugin's source. Errors are logged rather than returned.
    pub fn load_source(&mut self, name: &str, src: &str, dir: Option<&Path>) {
        self.shared.borrow_mut().current_plugin = name.to_string();
        if let Some(dir) = dir {
            let d = dir.to_string_lossy().replace('\\', "/");
            let set_path = format!("package.path = '{d}/?.lua;{d}/?/init.lua;' .. package.path");
            let _ = self.lua.load(&set_path).exec();
        }
        if let Err(e) = self.lua.load(src).set_name(format!("@{name}")).exec() {
            self.log(format!("error loading {name}: {e}"));
        }
    }

    pub fn set_settings(&mut self, settings: Json) {
        self.shared.borrow_mut().settings = settings;
    }

    pub fn commands(&self) -> Vec<PluginCommand> {
        self.shared.borrow().commands.iter().map(|(c, _)| c.clone()).collect()
    }

    pub fn has_command(&self, name: &str) -> bool {
        self.shared.borrow().commands.iter().any(|(c, _)| c.name == name)
    }

    pub fn has_listeners(&self, event: &str) -> bool {
        self.shared.borrow().listeners.get(event).is_some_and(|l| !l.is_empty())
    }

    /// Requests queued by plugins since the last call.
    pub fn take_requests(&mut self) -> Vec<HostRequest> {
        std::mem::take(&mut self.shared.borrow_mut().requests)
    }

    pub fn log_lines(&self) -> Vec<String> {
        self.shared.borrow().log.clone()
    }

    pub fn log(&self, line: String) {
        self.shared.borrow_mut().log.push(line);
    }

    /// Evaluates Lua typed into the console and logs the result.
    pub fn eval(&mut self, code: &str, doc: Option<&mut Document>) {
        self.log(format!("> {code}"));
        // Try as an expression first so `1 + 1` prints 2, then as statements.
        let func = self
            .lua
            .load(format!("return {code}"))
            .set_name("=console")
            .into_function()
            .or_else(|_| self.lua.load(code).set_name("=console").into_function());
        let result = func.and_then(|f| match doc {
            Some(doc) => {
                doc.begin_group();
                let r = self.lua.scope(|scope| {
                    let view = scope.create_userdata(View { doc: &mut *doc })?;
                    self.lua.globals().set("view", view)?;
                    let r = f.call::<mlua::MultiValue>(());
                    self.lua.globals().set("view", Value::Nil)?;
                    r
                });
                doc.end_group();
                r
            }
            None => f.call::<mlua::MultiValue>(()),
        });
        match result {
            Ok(values) if !values.is_empty() => {
                let parts: Vec<String> = values.iter().map(lua_display).collect();
                self.log(parts.join("\t"));
            }
            Ok(_) => {}
            Err(e) => self.log(format!("error: {e}")),
        }
    }

    /// Runs a plugin command against `doc`. All its edits form one undo step.
    pub fn run_command(&mut self, name: &str, doc: Option<&mut Document>, args: &Json) -> Result<(), String> {
        let func: Function = {
            let shared = self.shared.borrow();
            let Some((_, key)) = shared.commands.iter().rev().find(|(c, _)| c.name == name) else {
                return Err(format!("unknown plugin command: {name}"));
            };
            self.lua.registry_value(key).map_err(|e| e.to_string())?
        };
        let result = call_with_view(&self.lua, &func, doc, args);
        result.map_err(|e| {
            let msg = format!("{name}: {e}");
            self.log(msg.clone());
            msg
        })
    }

    /// Notifies listeners of `event`. Errors are logged.
    pub fn fire(&mut self, event: &str, doc: &mut Document) {
        let funcs: Vec<Function> = {
            let shared = self.shared.borrow();
            let Some(keys) = shared.listeners.get(event) else { return };
            keys.iter().filter_map(|k| self.lua.registry_value(k).ok()).collect()
        };
        for f in funcs {
            if let Err(e) = call_with_view(&self.lua, &f, Some(doc), &Json::Null) {
                self.log(format!("{event} listener: {e}"));
            }
        }
    }
}

fn call_with_view(lua: &Lua, func: &Function, doc: Option<&mut Document>, args: &Json) -> mlua::Result<()> {
    let args = if args.is_null() { Value::Nil } else { lua.to_value(args)? };
    match doc {
        Some(doc) => {
            doc.begin_group();
            let result = lua.scope(|scope| {
                let view = scope.create_userdata(View { doc: &mut *doc })?;
                func.call::<()>((view, args))
            });
            doc.end_group();
            result
        }
        None => func.call::<()>((Value::Nil, args)),
    }
}

/// `.lua` files directly in `packages`, plus `plugin.lua` in each package folder.
pub fn plugin_files(packages: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(packages) else { return Vec::new() };
    let mut out: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let main = path.join("plugin.lua");
            if main.is_file() {
                out.push(main);
            } else if let Ok(inner) = std::fs::read_dir(&path) {
                // Packages without plugin.lua load every top-level .lua file (e.g. User/).
                let mut files: Vec<PathBuf> = inner
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "lua"))
                    .collect();
                files.sort();
                out.extend(files);
            }
        } else if path.extension().is_some_and(|e| e == "lua") {
            out.push(path);
        }
    }
    out.sort();
    out
}

fn install_api(lua: &Lua, shared: &Rc<RefCell<Shared>>) -> mlua::Result<()> {
    let api = lua.create_table()?;
    api.set("version", subliminal_core::VERSION)?;
    api.set(
        "platform",
        if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(windows) {
            "windows"
        } else {
            "linux"
        },
    )?;

    let s = shared.clone();
    api.set(
        "command",
        lua.create_function(move |lua, (name, caption, func): (String, String, Function)| {
            let key = lua.create_registry_value(func)?;
            let mut sh = s.borrow_mut();
            let plugin = sh.current_plugin.clone();
            sh.commands.retain(|(c, _)| c.name != name);
            sh.commands.push((PluginCommand { name, caption, plugin }, key));
            Ok(())
        })?,
    )?;

    let s = shared.clone();
    api.set(
        "on",
        lua.create_function(move |lua, (event, func): (String, Function)| {
            if !EVENTS.contains(&event.as_str()) {
                return Err(mlua::Error::runtime(format!(
                    "unknown event '{event}' (expected one of: {})",
                    EVENTS.join(", ")
                )));
            }
            let key = lua.create_registry_value(func)?;
            s.borrow_mut().listeners.entry(event).or_default().push(key);
            Ok(())
        })?,
    )?;

    let queue = |shared: &Rc<RefCell<Shared>>, make: fn(String) -> HostRequest| {
        let s = shared.clone();
        lua.create_function(move |_, text: String| {
            s.borrow_mut().requests.push(make(text));
            Ok(())
        })
    };
    api.set("status", queue(shared, HostRequest::Status)?)?;
    api.set("message", queue(shared, HostRequest::Message)?)?;
    api.set("set_clipboard", queue(shared, HostRequest::SetClipboard)?)?;
    api.set("open_file", queue(shared, |p| HostRequest::OpenFile(PathBuf::from(p)))?)?;

    let s = shared.clone();
    api.set(
        "run_command",
        lua.create_function(move |lua, (name, args): (String, Option<Value>)| {
            let args: Json = match args {
                Some(v) => lua.from_value(v)?,
                None => Json::Null,
            };
            s.borrow_mut().requests.push(HostRequest::RunCommand { name, args });
            Ok(())
        })?,
    )?;

    let s = shared.clone();
    api.set(
        "setting",
        lua.create_function(move |lua, key: String| {
            let sh = s.borrow();
            match sh.settings.get(&key) {
                Some(v) => lua.to_value(v),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    let s = shared.clone();
    api.set(
        "packages_path",
        lua.create_function(move |_, ()| Ok(s.borrow().packages_path.to_string_lossy().into_owned()))?,
    )?;

    let s = shared.clone();
    let log = lua.create_function(move |_, args: mlua::Variadic<Value>| {
        let parts: Vec<String> = args.iter().map(lua_display).collect();
        s.borrow_mut().log.push(parts.join("\t"));
        Ok(())
    })?;
    api.set("log", log.clone())?;
    lua.globals().set("print", log)?;
    lua.globals().set("subliminal", api)?;
    Ok(())
}

fn lua_display(v: &Value) -> String {
    match v {
        Value::Nil => "nil".into(),
        Value::Boolean(b) => b.to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.to_string_lossy(),
        other => format!("{other:?}"),
    }
}

/// The `view` object handed to plugin callbacks; valid only during the call.
struct View<'a> {
    doc: &'a mut Document,
}

impl View<'_> {
    fn check(&self, pos: usize) -> mlua::Result<usize> {
        if pos > self.doc.len() {
            return Err(mlua::Error::runtime(format!(
                "position {pos} is past the end of the buffer ({})",
                self.doc.len()
            )));
        }
        Ok(pos)
    }

    fn range(&self, a: usize, b: usize) -> mlua::Result<(usize, usize)> {
        let (a, b) = (self.check(a)?, self.check(b)?);
        Ok((a.min(b), a.max(b)))
    }

    /// Applies edits, moving cursors that sit at an insertion point past the new text.
    fn edit(&mut self, edits: Vec<Edit>) {
        let sels = self.doc.sels.clone();
        self.doc.apply(edits, EditKind::Other, |m| sels.map(|s| Selection::new(m.map(s.anchor), m.map(s.head))));
    }
}

fn sel_table(lua: &Lua, s: &Selection) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("a", s.anchor)?;
    t.set("b", s.head)?;
    Ok(t)
}

impl UserData for View<'_> {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("text", |_, v, ()| Ok(v.doc.text().to_string()));
        m.add_method("size", |_, v, ()| Ok(v.doc.len()));
        m.add_method("substr", |_, v, (a, b): (usize, usize)| {
            let (a, b) = v.range(a, b)?;
            Ok(v.doc.slice(a, b))
        });
        m.add_method("line_count", |_, v, ()| Ok(v.doc.line_count()));
        m.add_method("line", |_, v, row: usize| Ok(v.doc.line_text(row)));
        m.add_method("line_range", |_, v, pos: usize| {
            let line = v.doc.line_of(v.check(pos)?);
            Ok((v.doc.line_start(line), v.doc.line_end(line)))
        });
        m.add_method("row_col", |_, v, pos: usize| Ok(v.doc.line_col(v.check(pos)?)));
        m.add_method("text_point", |_, v, (row, col): (usize, usize)| Ok(v.doc.pos_at(row, col)));
        m.add_method("word", |_, v, pos: usize| Ok(v.doc.word_range(v.check(pos)?)));
        m.add_method("file_name", |_, v, ()| Ok(v.doc.path().map(|p| p.to_string_lossy().into_owned())));
        m.add_method("syntax", |_, v, ()| Ok(v.doc.syntax.clone()));
        m.add_method("is_dirty", |_, v, ()| Ok(v.doc.is_dirty()));
        m.add_method("tab_size", |_, v, ()| Ok(v.doc.tab_size));

        m.add_method("sel", |lua, v, ()| {
            v.doc.sels.iter().map(|s| sel_table(lua, s)).collect::<mlua::Result<Vec<Table>>>()
        });
        m.add_method_mut("set_sel", |_, v, list: Vec<Table>| {
            let mut sels = Vec::with_capacity(list.len());
            for t in list {
                let a: usize = t.get("a")?;
                let b: usize = t.get::<Option<usize>>("b")?.unwrap_or(a);
                sels.push(Selection::new(v.check(a)?, v.check(b)?));
            }
            if !sels.is_empty() {
                v.doc.set_selections(Selections::from_vec(sels, 0));
            }
            Ok(())
        });
        m.add_method_mut("add_sel", |_, v, (a, b): (usize, Option<usize>)| {
            let b = b.unwrap_or(a);
            let sel = Selection::new(v.check(a)?, v.check(b)?);
            let mut sels = v.doc.sels.clone();
            sels.push(sel);
            v.doc.set_selections(sels);
            Ok(())
        });

        m.add_method_mut("insert", |_, v, (pos, text): (usize, String)| {
            let pos = v.check(pos)?;
            let n = text.chars().count();
            v.edit(vec![Edit::insert(pos, text)]);
            Ok(n)
        });
        m.add_method_mut("erase", |_, v, (a, b): (usize, usize)| {
            let (a, b) = v.range(a, b)?;
            v.edit(vec![Edit::delete(a, b)]);
            Ok(())
        });
        m.add_method_mut("replace", |_, v, (a, b, text): (usize, usize, String)| {
            let (a, b) = v.range(a, b)?;
            v.edit(vec![Edit::new(a, b, text)]);
            Ok(())
        });

        m.add_method("find", |_, v, (pattern, start, flags): (String, Option<usize>, Option<String>)| {
            let opts = parse_flags(flags.as_deref());
            let search = Search::new(v.doc, &pattern, &opts).map_err(mlua::Error::external)?;
            let start = start.unwrap_or(0);
            Ok(match search.matches.iter().find(|m| m.0 >= start) {
                Some(&(a, b)) => (Some(a), Some(b)),
                None => (None, None),
            })
        });
        m.add_method("find_all", |lua, v, (pattern, flags): (String, Option<String>)| {
            let opts = parse_flags(flags.as_deref());
            let search = Search::new(v.doc, &pattern, &opts).map_err(mlua::Error::external)?;
            search
                .matches
                .iter()
                .map(|&(a, b)| sel_table(lua, &Selection::new(a, b)))
                .collect::<mlua::Result<Vec<Table>>>()
        });

        m.add_method_mut("run_command", |lua, v, (name, args): (String, Option<Value>)| {
            let args: Json = match args {
                Some(a) => lua.from_value(a)?,
                None => Json::Null,
            };
            Ok(run_text_command(v.doc, &name, &args))
        });
    }
}

/// Search flags: "r" regex, "i" ignore case (default), "c" case-sensitive, "w" whole word.
/// Without "r" the pattern is literal.
fn parse_flags(flags: Option<&str>) -> SearchOptions {
    let f = flags.unwrap_or("r");
    SearchOptions {
        regex: f.contains('r'),
        case_sensitive: f.contains('c'),
        whole_word: f.contains('w'),
        in_selection: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host_with(src: &str) -> PluginHost {
        let mut host = PluginHost::new();
        host.load_source("test.lua", src, None);
        host
    }

    #[test]
    fn registers_and_runs_commands() {
        let mut host = host_with(
            r#"
            subliminal.command("shout", "Shout", function(view, args)
                local sels = view:sel()
                for i = #sels, 1, -1 do
                    local s = sels[i]
                    local a, b = math.min(s.a, s.b), math.max(s.a, s.b)
                    view:replace(a, b, view:substr(a, b):upper() .. (args and args.suffix or ""))
                end
                subliminal.status("shouted")
            end)
            "#,
        );
        assert!(host.log_lines().is_empty(), "{:?}", host.log_lines());
        assert_eq!(host.commands()[0].caption, "Shout");
        let mut doc = Document::from_text("hello world");
        doc.set_selections(Selections::from_vec(vec![Selection::new(0, 5), Selection::new(6, 11)], 0));
        host.run_command("shout", Some(&mut doc), &serde_json::json!({"suffix": "!"})).unwrap();
        assert_eq!(doc.rope().to_string(), "HELLO! WORLD!");
        assert_eq!(host.take_requests(), vec![HostRequest::Status("shouted".into())]);
        // The whole command undoes as one step.
        doc.undo();
        assert_eq!(doc.rope().to_string(), "hello world");
    }

    #[test]
    fn insert_moves_cursor_and_reports_errors() {
        let mut host = host_with(
            r#"
            subliminal.command("stamp", "Stamp", function(view)
                local s = view:sel()[1]
                view:insert(s.b, "[x]")
            end)
            subliminal.command("bad", "Bad", function(view) view:erase(0, 999) end)
            "#,
        );
        let mut doc = Document::from_text("ab");
        doc.set_selections(Selections::single(Selection::cursor(1)));
        host.run_command("stamp", Some(&mut doc), &Json::Null).unwrap();
        assert_eq!(doc.rope().to_string(), "a[x]b");
        assert_eq!(doc.sels.primary().head, 4);
        let err = host.run_command("bad", Some(&mut doc), &Json::Null).unwrap_err();
        assert!(err.contains("past the end"), "{err}");
    }

    #[test]
    fn events_find_and_text_commands() {
        let mut host = host_with(
            r#"
            subliminal.on("pre_save", function(view)
                local a, b = view:find("TODO", 0, "c")
                if a then view:replace(a, b, "DONE") end
                view:run_command("trim_trailing_whitespace")
            end)
            "#,
        );
        let mut doc = Document::from_text("x TODO   \ntodo");
        host.fire("pre_save", &mut doc);
        assert_eq!(doc.rope().to_string(), "x DONE\ntodo");
        assert!(host.log_lines().is_empty(), "{:?}", host.log_lines());
    }

    #[test]
    fn console_eval_sees_view() {
        let mut host = PluginHost::new();
        let mut doc = Document::from_text("abc");
        host.eval("view:size() * 2", Some(&mut doc));
        host.eval("view:insert(0, 'x')", Some(&mut doc));
        host.eval("nope(", None);
        let log = host.log_lines();
        assert_eq!(log[1], "6");
        assert_eq!(doc.rope().to_string(), "xabc");
        assert!(log.last().unwrap().starts_with("error"));
    }

    #[test]
    fn rejects_unknown_events_and_logs_print() {
        let host = host_with(r#"print("hi", 1) subliminal.on("nope", function() end)"#);
        let log = host.log_lines();
        assert_eq!(log[0], "hi\t1");
        assert!(log[1].contains("unknown event"));
    }

    #[test]
    fn builtin_plugins_load_cleanly() {
        let dir = std::env::temp_dir().join("subliminal-no-packages");
        let mut host = PluginHost::new();
        host.reload(&dir, Json::Null);
        let log = host.log_lines();
        assert!(log.iter().all(|l| !l.contains("error")), "{log:?}");
        assert!(host.has_command("insert_date"));
    }
}
