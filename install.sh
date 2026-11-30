#!/bin/bash
# TinyEditor installer: release build -> TinyEditor.app -> code signing -> Applications.
#
#   ./install.sh                         ad-hoc signature (enough for this machine)
#   CODESIGN_IDENTITY="Developer ID Application: Name (TEAMID)" ./install.sh
#   INSTALL_DIR="$HOME/Applications" ./install.sh
set -euo pipefail

APP_NAME="TinyEditor"
BIN_NAME="tiny-editor"
BUNDLE_ID="local.tinyeditor.app"
IDENTITY="${CODESIGN_IDENTITY:--}" # "-" = ad-hoc signature

cd "$(dirname "$0")"

if [[ "$(uname)" != "Darwin" ]]; then
    echo "This installer only works on macOS." >&2
    exit 1
fi

INSTALL_DIR="${INSTALL_DIR:-/Applications}"
if [[ ! -w "$INSTALL_DIR" ]]; then
    echo "$INSTALL_DIR is not writable, using $HOME/Applications instead"
    INSTALL_DIR="$HOME/Applications"
    mkdir -p "$INSTALL_DIR"
fi

echo "==> Building (release)"
cargo build --release

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
APP="$STAGE/$APP_NAME.app"

echo "==> Assembling bundle ($APP_NAME.app, $VERSION)"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "target/release/$BIN_NAME" "$APP/Contents/MacOS/$BIN_NAME"
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>$APP_NAME</string>
    <key>CFBundleDisplayName</key><string>$APP_NAME</string>
    <key>CFBundleExecutable</key><string>$BIN_NAME</string>
    <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
EOF

echo "==> Signing ($([[ "$IDENTITY" == "-" ]] && echo "ad-hoc" || echo "$IDENTITY"))"
# Clear all extended attributes (e.g. quarantine) before signing, otherwise
# codesign or Gatekeeper may trip over them.
xattr -cr "$APP"
SIGN_ARGS=(--force --sign "$IDENTITY" --identifier "$BUNDLE_ID")
if [[ "$IDENTITY" != "-" ]]; then
    SIGN_ARGS+=(--options runtime --timestamp) # required for Developer ID / notarization
fi
codesign "${SIGN_ARGS[@]}" "$APP"
codesign --verify --strict --verbose=2 "$APP"

DEST="$INSTALL_DIR/$APP_NAME.app"
echo "==> Installing: $DEST"
if pgrep -f "$DEST/Contents/MacOS/$BIN_NAME" > /dev/null; then
    echo "    Note: the installed $APP_NAME is running; restart it to use the new version."
fi
rm -rf "$DEST"
ditto "$APP" "$DEST"
xattr -dr com.apple.quarantine "$DEST" 2> /dev/null || true
codesign --verify --strict "$DEST"

echo "Done. Launch with: open -a $APP_NAME   (or from Launchpad / Spotlight)"
