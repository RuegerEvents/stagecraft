#!/usr/bin/env bash
# Package the standalone lighting tools, including Finder file associations.
set -euo pipefail
cd "$(dirname "$0")/.."
case "$1" in
  FixtureCraft) bin=fixturecraft ;;
  BeamCraft) bin=beamcraft ;;
  *) exit 2 ;;
esac
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
app="${STAGECRAFT_DIST:-dist/editor}/$1.app"
target=aarch64-apple-darwin
cargo build --locked --release --target "$target" -p "$bin"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "${CARGO_TARGET_DIR:-target}/$target/release/$bin" "$app/Contents/MacOS/$bin"
python3 - "$app" "$1" "$bin" "$version" <<'PY'
import plistlib, sys
app, name, exe, version = sys.argv[1:]
bundle = 'events.rueger.' + exe
info = dict(CFBundleName=name, CFBundleDisplayName=name, CFBundleIdentifier=bundle,
            CFBundleExecutable=exe, CFBundlePackageType='APPL', CFBundleVersion=version,
            CFBundleShortVersionString=version, NSHighResolutionCapable=True,
            CFBundleIconFile='AppIcon', CFBundleDocumentTypes=[])
def document(ext, title, owned=False):
    uti = bundle + '.document' if owned else 'org.gdtf-share.' + ext
    info['CFBundleDocumentTypes'].append(dict(CFBundleTypeName=title, CFBundleTypeRole='Editor',
        LSHandlerRank='Owner' if owned else 'Default', LSItemContentTypes=[uti]))
    info['UTExportedTypeDeclarations' if owned else 'UTImportedTypeDeclarations'] = [
        dict(UTTypeIdentifier=uti, UTTypeDescription=title, UTTypeConformsTo=['public.zip-archive'],
             UTTypeTagSpecification={'public.filename-extension':[ext]})]
if exe == 'fixturecraft':
    document('gdtf', 'GDTF Fixture')
else:
    document('beamcraft', 'BeamCraft Show', True)
    document('mvr', 'My Virtual Rig')
with open(app + '/Contents/Info.plist', 'wb') as f:
    plistlib.dump(info, f)
PY
icons="$(mktemp -d)"
trap 'rm -rf "$icons"' EXIT
mkdir "$icons/AppIcon.iconset"
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=""
    if [[ $scale == 2 ]]; then suffix="@2x"; fi
    px=$((size * scale))
    sips -z "$px" "$px" "assets/app-icon/$bin-1024.png" --out "$icons/AppIcon.iconset/icon_${size}x$size$suffix.png" >/dev/null
  done
done
iconutil -c icns "$icons/AppIcon.iconset" -o "$app/Contents/Resources/AppIcon.icns"
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "$app"
