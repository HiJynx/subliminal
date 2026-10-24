# Building Subliminal for macOS (instructions for Claude)

You are Claude, running on the user's Mac. Your job is to build the macOS installer for
Subliminal, a Sublime Text–style editor written in Rust, and check that it works. The project
was written on Linux, and the Windows and Linux installers already exist. The macOS installer
could not be built there, because Apple's SDK is only available on a Mac.

**Goal:** produce `dist/Subliminal-0.1.0-macos-universal.dmg`, which contains a universal
(Apple Silicon + Intel) `Subliminal.app`, and confirm the app launches and renders.

Work from the folder this file is in (the project root, next to `Cargo.toml`).

## What is already known

- On Linux, the whole workspace type-checks for both `aarch64-apple-darwin` and
  `x86_64-apple-darwin` with no errors or warnings, and clippy (`-D warnings`) is clean for
  macOS. A Rust-level compile error is therefore unlikely. Linking, the Xcode toolchain,
  code signing and runtime behaviour have **not** been tested on a Mac.
- All 52 tests pass on Linux.
- `packaging/macos/build-dmg.sh` does the whole build: it builds both architectures,
  combines them with `lipo`, assembles the `.app` bundle from `packaging/macos/Info.plist`
  and `assets/icons/subliminal.icns`, ad-hoc code-signs it, and wraps it in a `.dmg` with
  `hdiutil`.
- The app has no dependencies beyond macOS 11+ system frameworks. Lua is compiled from
  source by the `mlua` crate, so a C compiler (Xcode command-line tools) is required.

## Steps

### 1. Check the prerequisites

```sh
sw_vers                      # macOS version (needs 11 or newer)
uname -m                     # arm64 or x86_64
xcode-select -p              # prints a path if the command-line tools are installed
command -v cargo rustup && cargo --version
```

- **Xcode command-line tools missing:** run `xcode-select --install`. It opens a system dialog
  that the **user** has to click through. Tell them, wait until they confirm it finished, and
  then re-check with `xcode-select -p`.
- **Rust missing:** install it with rustup. Ask the user before running this, since it changes
  their shell profile:
  ```sh
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
  source "$HOME/.cargo/env"
  ```
- **Rust present but older than 1.95** (the project's `rust-version`): run `rustup update stable`.

### 2. Run the tests

```sh
cargo test --workspace --locked
```

All tests should pass. If a test fails only on macOS, read it before changing anything. Two
likely causes are path handling (the config directory is
`~/Library/Application Support/org.Subliminal.Subliminal`) and key-binding tests that expect
`primary` to mean Cmd on macOS.

### 3. Build the installer

```sh
chmod +x packaging/macos/build-dmg.sh
packaging/macos/build-dmg.sh
```

The first build takes several minutes, because it compiles every dependency twice (once per
architecture). When it finishes it prints `built dist/Subliminal-0.1.0-macos-universal.dmg`.

### 4. Verify the result

```sh
lipo -archs dist/Subliminal.app/Contents/MacOS/subliminal            # expect: x86_64 arm64
dist/Subliminal.app/Contents/MacOS/subliminal --version              # expect: subliminal 0.1.0
codesign --verify --verbose dist/Subliminal.app
plutil -lint dist/Subliminal.app/Contents/Info.plist
otool -L dist/Subliminal.app/Contents/MacOS/subliminal               # only /usr/lib and /System/Library
```

**Check that the window renders.** Debug builds have a hook that saves a screenshot of the
window and then exits. This uses the GPU frame, so no screen-recording permission is
needed:

```sh
SUBLIMINAL_CONFIG_DIR="$(mktemp -d)" \
SUBLIMINAL_COMMANDS='[["show_overlay",{"overlay":"command_palette"}]]' \
SUBLIMINAL_SCREENSHOT=/tmp/subliminal-mac.png \
cargo run -p subliminal -- README.md
```

Open `/tmp/subliminal-mac.png` and look at it. You should see the menu bar, a tab bar
showing `README.md` with Markdown syntax highlighting, line numbers, a minimap on the right,
the command palette open near the top, and a status bar at the bottom. If the window is
blank or black, repeat the command with `SUBLIMINAL_RENDERER=glow` added. If that version
renders, the default wgpu/Metal renderer is the problem; report that.

**Check the release app launches.** Run it for a few seconds. macOS has no `timeout`
command, so:

```sh
dist/Subliminal.app/Contents/MacOS/subliminal & pid=$!; sleep 8; kill $pid 2>/dev/null && echo "still running: OK"
```

Then run `open dist/Subliminal.app` and ask the user to try it: type some text, press Cmd+P
and Cmd+Shift+P, open a folder, and quit with Cmd+Q.

**Check the disk image.**

```sh
hdiutil attach -nobrowse -readonly dist/Subliminal-0.1.0-macos-universal.dmg
ls "/Volumes/Subliminal 0.1.0"              # expect: Applications  Subliminal.app
hdiutil detach "/Volumes/Subliminal 0.1.0"
shasum -a 256 dist/Subliminal-0.1.0-macos-universal.dmg
```

## If something fails

- **C compile errors in `mlua-sys` / `lua-src`:** the command-line tools are missing or broken.
  Run `xcode-select -p`. If they are broken, reinstall them (`sudo rm -rf
  /Library/Developer/CommandLineTools` and then `xcode-select --install`). Ask the user
  first, because this needs sudo.
- **`error: linking with cc failed` mentioning a framework:** same cause as above.
- **`rustup target add` fails:** check the network, or that the toolchain is managed by rustup.
  Homebrew's Rust can't add targets, so in that case install rustup.
- **Only one architecture builds:** as a fallback, build a native-only app by editing
  `TARGETS=(...)` in `build-dmg.sh` to contain just the Mac's own target. Tell the user it
  isn't universal.
- **A Rust compile error in project code:** fix it minimally and match the surrounding style.
  Then run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace`. List every change in your report, so the same fix can be
  applied to the Linux copy of the project.

Don't change the app's behaviour, add features, or "clean up" code as part of this task.

## Signing and distribution

The default build is **ad-hoc signed**. It runs on this Mac without warnings. On other
Macs, Gatekeeper warns the first time it opens, and the user gets past this with right-click
→ **Open**. That's acceptable for this task.

If the user has an Apple Developer account and wants proper signing, find their identity
with `security find-identity -v -p codesigning`, then rebuild with:

```sh
MACOS_SIGN_IDENTITY="Developer ID Application: Their Name (TEAMID)" packaging/macos/build-dmg.sh
```

Notarization (`xcrun notarytool submit … --wait` and then `xcrun stapler staple`) needs their
Apple ID credentials. Only do this if they ask and provide them.

## Known limitations (not bugs to fix here)

- Opening a file from Finder ("Open With" or double-click) starts the app but doesn't load
  the file, because macOS Apple Events aren't handled yet. Files passed on the command line
  and files dragged onto the window do work.
- Wide CJK characters don't line up on the monospace grid.
- There's no word wrap or split panes yet.

## Report back to the user

When you're done, tell the user:

1. the path to the `.dmg` and its SHA-256
2. the macOS version and chip you built on
3. the result of each check above (tests, `lipo`, `--version`, codesign, screenshot, launch, DMG)
4. any changes you made to the source, with file names and the reason for each
5. anything that looked wrong when the app was running
