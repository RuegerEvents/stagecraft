#!/usr/bin/env bash
# Build StageCraft's Quick Look extensions into an app bundle and sign them:
#
#   scripts/macos-quicklook.sh dist/StageCraft.app [bundle id]
#
# Contents/PlugIns/StageCraftPreview.appex  (space bar: the saved preview PDF, plan + 3D)
# Contents/PlugIns/StageCraftThumbnail.appex (Finder icon: the saved 3D picture)
#
# Sources in macos/quicklook/. They only read the `preview.pdf` / `thumbnail.png` entries
# StageCraft stores uncompressed in every saved file; no Rust inside. Ad-hoc signed with the
# sandbox entitlement; macos-dmg.sh then signs the app around them without --deep, which
# would strip their entitlements.
set -euo pipefail

APP="$1"
BUNDLE_ID="${2:-events.rueger.stagecraft}"
VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist" 2>/dev/null || echo 0.0.0)"
SRC="$(cd "$(dirname "$0")/../macos/quicklook" && pwd)"
MIN_OS=12.0
UTI="$BUNDLE_ID.document"

build() { # name, extension point, principal class, sources…
  local name="$1" point="$2" class="$3"; shift 3
  local appex="$APP/Contents/PlugIns/$name.appex"
  rm -rf "$appex" && mkdir -p "$appex/Contents/MacOS"
  local extra=""
  if [ "$point" = com.apple.quicklook.preview ]; then
    extra="<key>QLIsDataBasedPreview</key><true/><key>QLSupportsSearchableItems</key><false/>"
  else
    extra="<key>QLThumbnailMinimumDimension</key><integer>0</integer>"
  fi
  cat > "$appex/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$name</string>
  <key>CFBundleDisplayName</key><string>StageCraft</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID.$(echo "$name" | tr '[:upper:]' '[:lower:]')</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundlePackageType</key><string>XPC!</string>
  <key>CFBundleExecutable</key><string>$name</string>
  <key>CFBundleSupportedPlatforms</key><array><string>MacOSX</string></array>
  <key>LSMinimumSystemVersion</key><string>$MIN_OS</string>
  <key>NSExtension</key>
  <dict>
    <key>NSExtensionPointIdentifier</key><string>$point</string>
    <key>NSExtensionPrincipalClass</key><string>$name.$class</string>
    <key>NSExtensionAttributes</key>
    <dict>
      <key>QLSupportedContentTypes</key><array><string>$UTI</string></array>
      $extra
    </dict>
  </dict>
</dict>
</plist>
PLIST
  xcrun swiftc -O -parse-as-library -module-name "$name" -target "arm64-apple-macos$MIN_OS" \
    -Xlinker -e -Xlinker _NSExtensionMain -o "$appex/Contents/MacOS/$name" "$@"
  codesign --force --sign - --entitlements "$SRC/QuickLook.entitlements" --options runtime "$appex"
}

build StageCraftPreview com.apple.quicklook.preview PreviewProvider \
  "$SRC/PreviewProvider.swift" "$SRC/StoredZip.swift" -framework QuickLookUI
build StageCraftThumbnail com.apple.quicklook.thumbnail ThumbnailProvider \
  "$SRC/ThumbnailProvider.swift" "$SRC/StoredZip.swift" -framework QuickLookThumbnailing
