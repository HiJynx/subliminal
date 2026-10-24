#!/usr/bin/env bash
# Builds a universal (Apple Silicon + Intel) macOS app and disk image:
#   dist/Subliminal.app
#   dist/Subliminal-<version>-macos-universal.dmg
# Run on macOS with Rust (rustup) and the Xcode command-line tools installed.
#
# Optional signing: set MACOS_SIGN_IDENTITY to a "Developer ID Application" identity to sign
# with the hardened runtime. Otherwise the app is ad-hoc signed, which runs locally but
# shows a Gatekeeper warning on other Macs (right-click > Open the first time).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)

rustup target add "${TARGETS[@]}"
for t in "${TARGETS[@]}"; do
  MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --release --locked --target "$t" -p subliminal
done

APP="dist/Subliminal.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/subliminal" \
  "target/aarch64-apple-darwin/release/subliminal" "target/x86_64-apple-darwin/release/subliminal"
sed "s/@VERSION@/$VERSION/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
cp assets/icons/subliminal.icns "$APP/Contents/Resources/"
cp LICENSE-MIT LICENSE-APACHE THIRD-PARTY-NOTICES.md "$APP/Contents/Resources/"
printf 'APPL????' > "$APP/Contents/PkgInfo"

if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$MACOS_SIGN_IDENTITY" "$APP"
else
  codesign --force --sign - "$APP"
fi
codesign --verify --verbose "$APP"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
DMG="dist/Subliminal-$VERSION-macos-universal.dmg"
rm -f "$DMG"
hdiutil create -volname "Subliminal $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$DMG"
echo "built $DMG"
