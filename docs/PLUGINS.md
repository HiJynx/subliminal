# Writing Subliminal plugins

Subliminal plugins are [Lua 5.4](https://www.lua.org/manual/5.4/) scripts. They add
commands (for the command palette, menus and key bindings) and react to editor events.

## Where plugins live

Open **Preferences → Browse Packages…** to find the `Packages` folder:

| Platform | Location |
|---|---|
| Linux | `~/.config/subliminal/Packages` |
| macOS | `~/Library/Application Support/org.Subliminal.Subliminal/Packages` |
| Windows | `%APPDATA%\Subliminal\Subliminal\config\Packages` |

Subliminal loads:

- every `.lua` file directly inside `Packages/`,
- `plugin.lua` inside each package folder (`Packages/MyPackage/plugin.lua`), which can
  `require` other modules from its own folder,
- every top-level `.lua` file in package folders without a `plugin.lua` (such as `User/`).

Saving a `.lua` file under `Packages` from inside Subliminal reloads all plugins. You can
also run **Plugins: Reload Plugins** from the command palette. Errors and `print` output
go to the console (**View → Show Console**, or Ctrl/Cmd + `).

Packages can also contain `.sublime-syntax` syntax definitions and `.tmTheme` color schemes,
which are loaded at startup.

The quickest start is **Tools → New Plugin…**, which opens a template.

## A first plugin

```lua
-- Packages/User/hello.lua
subliminal.command("hello_world", "Example: Hello World", function(view, args)
  local sels = view:sel()
  -- Edit from the last selection backwards so earlier offsets stay valid.
  for i = #sels, 1, -1 do
    local s = sels[i]
    view:replace(math.min(s.a, s.b), math.max(s.a, s.b), "Hello, world!")
  end
end)
```

The command now appears in the command palette as "Example: Hello World" and can be
bound to a key in your `Default.keymap.json`:

```json
[
    { "keys": ["primary+alt+h"], "command": "hello_world" }
]
```

All edits made during one command are undone together with a single Undo.

## Positions

Positions are **0-based character offsets** into the buffer, and rows and columns are
0-based, matching Sublime Text's API. A selection is a table `{ a = anchor, b = head }`;
`a` may be greater than `b` when the selection was made backwards.

## `subliminal` module

| Function | Description |
|---|---|
| `subliminal.command(name, caption, fn(view, args))` | Registers a command. `args` is the `args` table from the key binding or caller, or `nil`. Re-registering a name replaces it. |
| `subliminal.on(event, fn(view))` | Listens for an event (see below). |
| `subliminal.status(text)` | Shows a message in the status bar. |
| `subliminal.message(text)` | Shows a message dialog. |
| `subliminal.run_command(name, args?)` | Runs any command (app, text or plugin) after the current callback returns. |
| `subliminal.open_file(path)` | Opens a file. |
| `subliminal.set_clipboard(text)` | Copies text to the clipboard. |
| `subliminal.setting(key)` | Reads a setting, e.g. `subliminal.setting("tab_size")`. |
| `subliminal.packages_path()` | Path of the `Packages` folder. |
| `subliminal.log(...)` / `print(...)` | Writes to the console. |
| `subliminal.version` | Editor version string. |
| `subliminal.platform` | `"linux"`, `"macos"` or `"windows"`. |

### Events

| Event | When |
|---|---|
| `load` | A file was opened. |
| `activated` | A tab was switched to. |
| `modified` | The buffer's text changed (fired once per frame at most). |
| `pre_save` | Just before saving; edits made here are saved. |
| `post_save` | After saving. |
| `close` | A tab is about to close. |

```lua
-- Strip trailing whitespace from Markdown files on save.
subliminal.on("pre_save", function(view)
  local name = view:file_name() or ""
  if name:match("%.md$") then
    view:run_command("trim_trailing_whitespace")
  end
end)
```

## `view` object

The `view` passed to callbacks is valid only during that callback.

**Reading**

| Method | Returns |
|---|---|
| `view:text()` | The whole buffer as a string. |
| `view:size()` | Buffer length in characters. |
| `view:substr(a, b)` | Text between two offsets. |
| `view:line_count()` | Number of lines. |
| `view:line(row)` | Text of a line, without its newline. |
| `view:line_range(pos)` | `start, end` offsets of the line containing `pos` (end excludes the newline). |
| `view:row_col(pos)` | `row, col` of an offset. |
| `view:text_point(row, col)` | Offset of a row and column. |
| `view:word(pos)` | `start, end` of the word at `pos`. |
| `view:file_name()` | Full path, or `nil` for unsaved buffers. |
| `view:syntax()` | Syntax name, e.g. `"Python"`. |
| `view:is_dirty()` | Whether there are unsaved changes. |
| `view:tab_size()` | Indentation width. |

**Selections**

| Method | Description |
|---|---|
| `view:sel()` | List of `{a=, b=}` tables, sorted by position. |
| `view:set_sel(list)` | Replaces all selections; `b` defaults to `a`. |
| `view:add_sel(a, b?)` | Adds a selection (a cursor when `b` is omitted). |

**Editing**

| Method | Description |
|---|---|
| `view:insert(pos, text)` | Inserts text; returns the number of characters inserted. Cursors at `pos` move after the text. |
| `view:erase(a, b)` | Deletes a range. |
| `view:replace(a, b, text)` | Replaces a range. |
| `view:run_command(name, args?)` | Runs a text command (see below) on this view immediately. Returns `true` if the command exists. |

**Searching**

| Method | Returns |
|---|---|
| `view:find(pattern, start?, flags?)` | `start, end` of the first match at or after `start`, or `nil`. |
| `view:find_all(pattern, flags?)` | List of `{a=, b=}` ranges. |

`flags` is a string: `"r"` regex (the default when `flags` is omitted), `"c"` case-sensitive,
`"w"` whole word. Without `"r"` the pattern is literal, so `"c"` alone means a literal,
case-sensitive search. Regex syntax is that of the Rust
[`regex`](https://docs.rs/regex/latest/regex/#syntax) crate.

## Built-in command names

Text commands usable with `view:run_command` and key bindings include: `insert`
(`{characters=}`), `newline`, `left_delete`, `right_delete`, `delete_word` (`{forward=}`),
`tab`, `indent`, `unindent`, `toggle_comment`, `duplicate_line`, `delete_line`,
`swap_line_up`, `swap_line_down`, `join_lines`, `upper_case`, `lower_case`, `title_case`,
`swap_case`, `sort_lines` (`{case_sensitive=}`), `trim_trailing_whitespace`, `undo`,
`redo`, `select_all`, `expand_selection` (`{to="line"|"word"}`), `find_under_expand`,
`find_all_under`, `select_lines` (`{forward=}`), `split_selection_into_lines`,
`single_selection`, `move` (`{by="characters"|"words"|"lines"|"pages", forward=, extend=}`),
`move_to` (`{to="bol"|"eol"|"bof"|"eof", extend=}`) and `goto_line` (`{line=}`).

App commands (use `subliminal.run_command`) include `new_file`, `save`, `save_all`,
`close_file`, `show_overlay` (`{overlay="goto"|"command_palette"|"syntax"|"color_scheme", text=}`),
`show_panel` (`{panel="find"|"replace"|"console"}`), `set_syntax` (`{syntax=}`),
`toggle_side_bar` and `toggle_minimap`. See `assets/Default.commands.json` in the source
for the full list.

## The console

The console's `Lua>` prompt runs code against the active file, with `view` bound to it:

```
Lua> view:line_count()
42
Lua> view:insert(0, "-- header\n")
```

## Trust

Plugins run with the full Lua standard library, including file and process access, just
like Sublime Text's Python plugins. Only install plugins you trust.
