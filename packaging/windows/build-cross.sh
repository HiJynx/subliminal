#!/usr/bin/env bash
# Cross-builds the Windows installer from Linux: dist/Subliminal-<version>-x64-setup.exe
# Requires: zig, cargo-zigbuild (cargo install cargo-zigbuild), the x86_64-pc-windows-gnu
# Rust target (rustup target add x86_64-pc-windows-gnu), and NSIS 3's makensis.
# Set NSISDIR if makensis can't find its data files.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
TARGET=x86_64-pc-windows-gnu

cargo zigbuild --release --locked --target "$TARGET" -p subliminal
mkdir -p dist
makensis -V2 -DVERSION="$VERSION" -DSRCDIR="$ROOT" \
  -DEXE="$ROOT/target/$TARGET/release/subliminal.exe" -DOUTDIR="$ROOT/dist" \
  packaging/windows/subliminal.nsi
echo "built dist/Subliminal-$VERSION-x64-setup.exe"
