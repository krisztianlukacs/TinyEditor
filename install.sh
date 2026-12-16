#!/bin/bash
# TinyEditor installer: release build -> TinyEditor.app -> code signing -> Applications.
#
#   ./install.sh                         ad-hoc signature (enough for this machine)
#   CODESIGN_IDENTITY="Developer ID Application: Name (TEAMID)" ./install.sh
#   INSTALL_DIR="$HOME/Applications" ./install.sh
set -euo pipefail

APP_NAME="${APP_NAME:-TinyEditor}"
BIN_NAME="tiny-editor"
BUNDLE_ID="${BUNDLE_ID:-local.tinyeditor.app}"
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

echo "==> Building the app bundle"
APP_NAME="$APP_NAME" BUNDLE_ID="$BUNDLE_ID" CODESIGN_IDENTITY="$IDENTITY" ./scripts/bundle-mac.sh
APP="dist/$APP_NAME.app"

DEST="$INSTALL_DIR/$APP_NAME.app"
echo "==> Installing: $DEST"
if pgrep -f "$DEST/Contents/MacOS/$BIN_NAME" > /dev/null; then
    echo "    Note: the installed $APP_NAME is running; restart it to use the new version."
fi
rm -rf "$DEST"
ditto "$APP" "$DEST"
xattr -dr com.apple.quarantine "$DEST" 2> /dev/null || true
codesign --verify --strict "$DEST"

# Tell Launch Services about the bundle so Finder offers it for .md and .txt files.
LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREGISTER" ]]; then
    "$LSREGISTER" -f "$DEST"
fi

echo "Done. Launch with: open -a $APP_NAME   (or from Launchpad / Spotlight)"
