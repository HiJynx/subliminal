#!/usr/bin/env bash
# Builds Linux packages from a release build:
#   dist/subliminal_<version>_<arch>.deb
#   dist/subliminal-<version>-linux-<arch>.tar.gz
# Usage: packaging/linux/package.sh [path/to/subliminal-binary]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
BIN="${1:-target/release/subliminal}"
[ -x "$BIN" ] || { echo "missing binary $BIN; run: cargo build --release" >&2; exit 1; }

case "$(uname -m)" in
  x86_64) DEB_ARCH=amd64; TAR_ARCH=x86_64 ;;
  aarch64|arm64) DEB_ARCH=arm64; TAR_ARCH=aarch64 ;;
  *) DEB_ARCH="$(uname -m)"; TAR_ARCH="$(uname -m)" ;;
esac

DIST="$ROOT/dist"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$DIST"

# Shared file layout under /usr.
install_tree() {
  local dest="$1"
  install -Dm755 "$BIN" "$dest/usr/bin/subliminal"
  install -Dm644 packaging/linux/subliminal.desktop "$dest/usr/share/applications/subliminal.desktop"
  for size in 16 24 32 48 64 128 256 512; do
    install -Dm644 "assets/icons/subliminal-$size.png" "$dest/usr/share/icons/hicolor/${size}x${size}/apps/subliminal.png"
  done
  install -Dm644 LICENSE-MIT "$dest/usr/share/doc/subliminal/LICENSE-MIT"
  install -Dm644 LICENSE-APACHE "$dest/usr/share/doc/subliminal/LICENSE-APACHE"
  install -Dm644 README.md "$dest/usr/share/doc/subliminal/README.md"
  install -Dm644 docs/PLUGINS.md "$dest/usr/share/doc/subliminal/PLUGINS.md"
  install -Dm644 THIRD-PARTY-NOTICES.md "$dest/usr/share/doc/subliminal/THIRD-PARTY-NOTICES.md"
}

# ---- .deb ----
# Require the newest glibc symbol version the binary actually uses.
GLIBC_MIN="$(objdump -T "$BIN" 2>/dev/null | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)"
GLIBC_MIN="${GLIBC_MIN:-2.31}"

DEB_ROOT="$STAGE/deb"
install_tree "$DEB_ROOT"
mkdir -p "$DEB_ROOT/DEBIAN"
SIZE_KB="$(du -sk "$DEB_ROOT/usr" | cut -f1)"
cat > "$DEB_ROOT/DEBIAN/control" <<CONTROL
Package: subliminal
Version: $VERSION
Section: editors
Priority: optional
Architecture: $DEB_ARCH
Installed-Size: $SIZE_KB
Depends: libc6 (>= $GLIBC_MIN), libgcc-s1, libxkbcommon0
Recommends: libwayland-client0, libx11-6, libxcursor1, libxi6, libxrandr2, libgl1, libvulkan1, xdg-desktop-portal
Maintainer: Subliminal contributors <noreply@subliminal.invalid>
Homepage: https://github.com/HiJynx/subliminal
Description: Fast, free, Sublime-style text editor
 Subliminal is a native text editor written in Rust with multiple cursors,
 Goto Anything, a command palette, a minimap, syntax highlighting for
 Sublime syntax definitions and color schemes, and Lua plugins.
CONTROL
cat > "$DEB_ROOT/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database -q /usr/share/applications || true; fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true; fi
POSTINST
cp "$DEB_ROOT/DEBIAN/postinst" "$DEB_ROOT/DEBIAN/postrm"
chmod 755 "$DEB_ROOT/DEBIAN/postinst" "$DEB_ROOT/DEBIAN/postrm"
DEB="$DIST/subliminal_${VERSION}_${DEB_ARCH}.deb"
dpkg-deb --root-owner-group --build "$DEB_ROOT" "$DEB" >/dev/null
echo "built $DEB"

# ---- portable tarball ----
TAR_NAME="subliminal-$VERSION-linux-$TAR_ARCH"
TAR_ROOT="$STAGE/$TAR_NAME"
install_tree "$TAR_ROOT"
mv "$TAR_ROOT/usr"/* "$TAR_ROOT/" && rmdir "$TAR_ROOT/usr"
cat > "$TAR_ROOT/install.sh" <<'INSTALL'
#!/usr/bin/env bash
# Installs Subliminal for the current user into ~/.local (no root needed).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
install -Dm755 "$HERE/bin/subliminal" "$PREFIX/bin/subliminal"
install -Dm644 "$HERE/share/applications/subliminal.desktop" "$PREFIX/share/applications/subliminal.desktop"
for icon in "$HERE"/share/icons/hicolor/*/apps/subliminal.png; do
  rel="${icon#"$HERE"/}"
  install -Dm644 "$icon" "$PREFIX/$rel"
done
command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
echo "Installed to $PREFIX/bin/subliminal"
case ":$PATH:" in *":$PREFIX/bin:"*) ;; *) echo "Add $PREFIX/bin to your PATH to run 'subliminal' from a terminal." ;; esac
INSTALL
chmod 755 "$TAR_ROOT/install.sh"
TARBALL="$DIST/$TAR_NAME.tar.gz"
tar -C "$STAGE" -czf "$TARBALL" "$TAR_NAME"
echo "built $TARBALL"
