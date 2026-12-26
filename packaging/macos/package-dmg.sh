#!/usr/bin/env sh
set -eu

if [ "$#" -ne 3 ]; then
  echo "Usage: $0 <binary-path> <version> <output-dmg>" >&2
  exit 1
fi

BIN_PATH="$1"
VERSION="$2"
OUTPUT_DMG="$3"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

DMG_ROOT="$STAGE_DIR/dmg"
APP_DIR="$DMG_ROOT/FlintSSH.app"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/flint-ssh"
chmod 755 "$APP_DIR/Contents/MacOS/flint-ssh"
cp "$REPO_ROOT/icons/icon.icns" "$APP_DIR/Contents/Resources/icon.icns"

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>FlintSSH</string>
  <key>CFBundleDisplayName</key>
  <string>FlintSSH</string>
  <key>CFBundleIdentifier</key>
  <string>com.flintssh.app</string>
  <key>CFBundleExecutable</key>
  <string>flint-ssh</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
EOF

codesign --force --deep --sign - "$APP_DIR"
ln -s /Applications "$DMG_ROOT/Applications"

mkdir -p "$(dirname "$OUTPUT_DMG")"
rm -f "$OUTPUT_DMG"

ATTEMPT=1
while [ "$ATTEMPT" -le 3 ]; do
  if hdiutil create -volname "FlintSSH" -srcfolder "$DMG_ROOT" -ov -format UDZO "$OUTPUT_DMG"; then
    exit 0
  fi
  echo "hdiutil create attempt $ATTEMPT failed, retrying..." >&2
  ATTEMPT=$((ATTEMPT + 1))
  sleep 3
done

echo "Failed to create DMG after 3 attempts" >&2
exit 1
