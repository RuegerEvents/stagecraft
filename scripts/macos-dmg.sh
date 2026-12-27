#!/usr/bin/env bash
# Build StageCraft.app (Apple Silicon) and wrap it, with BeamCraft.app and FixtureCraft.app,
# in a drag-to-Applications disk image.
#
#   scripts/macos-dmg.sh [version]      → dist/StageCraft-<version>-macos-arm64.dmg
#
# The apps are ad-hoc signed only (no Developer ID, no notarization): the first start needs
# right-click → Open, or: xattr -dr com.apple.quarantine /Applications/StageCraft.app
set -euo pipefail

# The sources to build: STAGECRAFT_ROOT, else the checkout this script is in.
cd "${STAGECRAFT_ROOT:-$(dirname "$0")/..}"
VERSION="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
VERSION="${VERSION#v}"
APP_NAME="StageCraft"
BUNDLE_ID="events.rueger.stagecraft"
TARGET=aarch64-apple-darwin
DIST="${STAGECRAFT_DIST:-dist}"
APP="$DIST/$APP_NAME.app"
DMG="$DIST/StageCraft-$VERSION-macos-arm64.dmg"

rustup target add "$TARGET" >/dev/null 2>&1 || true
# Packaging also runs against older tags which predate BeamCraft.
packages=(-p stagecraft-app)
if [[ -f crates/beamcraft/Cargo.toml ]]; then
  packages+=(-p beamcraft)
fi
if [[ -f crates/fixturecraft/Cargo.toml ]]; then
  packages+=(-p fixturecraft)
fi
cargo build --release --locked --target "$TARGET" "${packages[@]}" --bins

rm -rf "$APP" "$DMG"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "target/$TARGET/release/stagecraft" "$APP/Contents/MacOS/stagecraft"

if [[ -f crates/beamcraft/Cargo.toml ]]; then
  cp "target/$TARGET/release/beamcraft" "$APP/Contents/MacOS/beamcraft"
  codesign --force --sign - "$APP/Contents/MacOS/beamcraft"
fi
if [[ -f crates/fixturecraft/Cargo.toml ]]; then
  cp "target/$TARGET/release/fixturecraft" "$APP/Contents/MacOS/fixturecraft"
  codesign --force --sign - "$APP/Contents/MacOS/fixturecraft"
fi

# Icon: assets/app-icon/stagecraft-1024.png (rendered from stagecraft.svg) as an .icns.
ICONSET="$DIST/AppIcon.iconset"
rm -rf "$ICONSET" && mkdir -p "$ICONSET"
SRC=assets/app-icon/stagecraft-1024.png
for s in 16 32 128 256 512; do
  sips -z "$s" "$s" "$SRC" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) "$SRC" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleExecutable</key><string>stagecraft</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.graphics-design</string>
  <key>NSHighResolutionCapable</key><true/>
  <!-- Document types: Finder double-click, Open With, dropping on the Dock icon, and the
       recent documents in the Dock menu and Apple menu > Recent Items (NSDocumentController
       only keeps recents of declared types). .stagecraft opens; the others are imported. -->
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>StageCraft Document</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Owner</string>
      <key>CFBundleTypeIconFile</key><string>AppIcon</string>
      <key>LSItemContentTypes</key><array><string>$BUNDLE_ID.document</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>My Virtual Rig</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>org.gdtf-share.mvr</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>GDTF Fixture</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>org.gdtf-share.gdtf</string></array>
    </dict>
  </array>
  <key>UTExportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key><string>$BUNDLE_ID.document</string>
      <key>UTTypeDescription</key><string>StageCraft Document</string>
      <key>UTTypeConformsTo</key><array><string>public.data</string><string>public.content</string></array>
      <key>UTTypeIconFile</key><string>AppIcon</string>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>stagecraft</string></array></dict>
    </dict>
  </array>
  <key>UTImportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key><string>org.gdtf-share.mvr</string>
      <key>UTTypeDescription</key><string>My Virtual Rig</string>
      <key>UTTypeConformsTo</key><array><string>public.zip-archive</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>mvr</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>org.gdtf-share.gdtf</string>
      <key>UTTypeDescription</key><string>GDTF Fixture</string>
      <key>UTTypeConformsTo</key><array><string>public.zip-archive</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>gdtf</string></array></dict>
    </dict>
  </array>
</dict>
</plist>
PLIST

# Quick Look: preview (space bar) and Finder thumbnail of .stagecraft, signed with their
# sandbox entitlement; the app is signed around them without --deep, which would strip it.
scripts/macos-quicklook.sh "$APP" "$BUNDLE_ID"
codesign --force --sign - "$APP"
codesign --verify --deep --strict "$APP"

if [[ "${STAGECRAFT_APP_ONLY:-0}" == 1 ]]; then exit 0; fi
STAGE="$DIST/dmg"
rm -rf "$STAGE" && mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
# StageCraft.app carries both tools for its own menus. These are for opening them directly.
for tool in BeamCraft FixtureCraft; do
  if [[ -f scripts/macos-companion.sh && -f "crates/$(echo "$tool" | tr '[:upper:]' '[:lower:]')/Cargo.toml" ]]; then
    STAGECRAFT_DIST="$STAGE" scripts/macos-companion.sh "$tool"
  fi
done
ln -s /Applications "$STAGE/Applications"
# An explicit size and file system: left to itself, hdiutil on GitHub's macOS runners
# misjudges the image and fails with "No space left on device". Retried, since it can
# also fail with "Resource busy" right after the copy.
SIZE_MB=$(( $(du -sm "$STAGE" | cut -f1) * 13 / 10 + 20 ))
for attempt in 1 2 3; do
  if hdiutil create -volname "$APP_NAME" -srcfolder "$STAGE" -fs HFS+ -size "${SIZE_MB}m" -ov -format UDZO "$DMG" >/dev/null; then
    break
  fi
  [ "$attempt" = 3 ] && exit 1
  sleep 5
done
rm -rf "$STAGE"
echo "$DMG"
