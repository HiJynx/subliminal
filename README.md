# Subliminal

A fast, free, native text editor written in Rust, inspired by the workflow of Sublime Text.
Subliminal is an original implementation: it contains no code from Sublime Text and needs
no license key. It is free and open source under the MIT or Apache-2.0 license.

## Features

- **Multiple cursors**: Ctrl/Cmd+D to add the next occurrence, Alt+F3 to select all
  occurrences, Ctrl/Cmd+click to add cursors, Alt+drag or middle-drag for column selection,
  split a selection into lines, add cursors above and below.
- **Goto Anything** (Ctrl/Cmd+P): fuzzy file search across the open folder (respecting
  `.gitignore`), `@` for symbols, `:` for lines, `file:line` to jump.
- **Command palette** (Ctrl/Cmd+Shift+P) with every command and its key binding.
- **Syntax highlighting** for 200+ languages from Sublime `.sublime-syntax` definitions,
  with dozens of bundled color schemes; add your own `.sublime-syntax` and `.tmTheme` files.
- **Minimap**, line numbers, indent guides, bracket matching, rulers, visible whitespace.
- **Find and replace** with regex, case and whole-word options, in-selection search,
  incremental highlighting and `$1` group substitutions.
- **Editing**: auto-indent, bracket and quote auto-pairing, comment toggling, line
  swapping, duplication, joining, sorting, case conversion, and grouped undo/redo.
- **Projects**: open a folder into the sidebar.
- **Hot exit**: unsaved buffers and open files are restored on restart.
- **Sublime-style JSON settings and key bindings**, including two-key chords.
- **Lua plugins**: add commands and react to events. See [docs/PLUGINS.md](docs/PLUGINS.md).

## Install

Download the package for your platform from the releases page:

| Platform | Package | Notes |
|---|---|---|
| Windows 10/11 (x64) | `Subliminal-<version>-x64-setup.exe` | Installs per user (no admin rights needed), with Start Menu and optional desktop shortcuts and an uninstaller. |
| macOS 11+ (Apple Silicon & Intel) | `Subliminal-<version>-macos-universal.dmg` | Drag Subliminal into Applications. The app is not notarized, so on first launch right-click it and choose **Open**. |
| Debian/Ubuntu (x64) | `subliminal_<version>_amd64.deb` | `sudo apt install ./subliminal_<version>_amd64.deb` |
| Any Linux (x64) | `subliminal-<version>-linux-x86_64.tar.gz` | Extract and run `./install.sh` to install into `~/.local`. |

Run `subliminal --help` for command-line options.

## Key bindings

`Primary` is Cmd on macOS and Ctrl elsewhere.

| Action | Keys |
|---|---|
| Goto Anything / Symbol / Line | Primary+P / Primary+R / Ctrl+G |
| Command palette | Primary+Shift+P |
| Find / Replace | Primary+F / Primary+H |
| Find next / previous | F3 / Shift+F3 |
| Add next occurrence / skip it | Primary+D / Primary+K, Primary+D |
| Select all occurrences | Alt+F3 |
| Add cursor above / below | Ctrl+Alt+Up / Ctrl+Alt+Down |
| Split selection into lines | Primary+Shift+L |
| Expand selection to line | Primary+L |
| Toggle comment | Primary+/ |
| Duplicate / delete line | Primary+Shift+D / Primary+Shift+K |
| Move line up / down | Primary+Shift+Up / Down (Cmd+Ctrl+Up/Down on macOS) |
| Indent / unindent | Primary+] / Primary+[ |
| Toggle sidebar | Primary+K, Primary+B |
| Console | Primary+` |

Edit **Preferences → Key Bindings** to change these; the defaults open alongside for
reference.

## Settings

**Preferences → Settings** opens your `Preferences.json` next to a read-only copy of the
defaults. Changes apply when you save. Settings files accept `//` comments and trailing
commas.

## Building from source

Requires Rust 1.95 or newer (install from [rustup.rs](https://rustup.rs)) and a C compiler
(Lua is compiled from source).

```sh
cargo build --release
./target/release/subliminal
cargo test --workspace
```

On Linux, the window uses Wayland or X11 and the GPU through Vulkan or OpenGL, all loaded
at runtime. If the GPU renderer fails to start, try `SUBLIMINAL_RENDERER=glow`.

### Packaging

| Target | Command | Runs on |
|---|---|---|
| `.deb` and `.tar.gz` | `packaging/linux/package.sh` | Linux |
| Windows installer | `packaging/windows/build.ps1` | Windows, with NSIS installed |
| macOS `.dmg` | `packaging/macos/build-dmg.sh` | macOS, with Xcode command-line tools |

Pushing a tag such as `v0.1.0` runs `.github/workflows/release.yml`, which builds all
three on GitHub-hosted Windows, macOS and Linux machines and attaches them to a draft
release.

## Project layout

| Path | Contents |
|---|---|
| `crates/subliminal-core` | Text model, selections, undo, commands, search, fuzzy matching, settings, key bindings, highlighting. No GUI code. |
| `crates/subliminal-plugin` | The Lua plugin host and built-in plugins. |
| `crates/subliminal` | The desktop app (egui/eframe): editor widget, window chrome, overlays. |
| `packaging/` | Installer definitions for each platform. |
| `assets/icons/` | App icons (regenerate with `scripts/make_icons.py`). |

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
Bundled syntax definitions and color schemes keep their own licenses; see
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

Subliminal is an independent project and is not affiliated with or endorsed by Sublime HQ.
