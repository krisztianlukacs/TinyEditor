#!/bin/bash
# Publish a TinyEditor release. Run by hand on the Mac, never from automation.
#
#   scripts/release-mac.sh [--dry-run] [--first-release]
#
#   --dry-run        build and package, then stop before the upload
#   --first-release  allow that no release is published yet (latest.json not found)
#
# Needs TE_PUBLISH_HOST (ssh target, like user@your-server) and optionally TE_SITE_DIR
# (default /opt/editor.tinyapplication.com), from the environment or from
# scripts/release.local.env (gitignored; see release.local.env.example).
#
# Steps: checks (main, clean, equal to origin/main, version not yet published) ->
# cargo test --release -> scripts/bundle-mac.sh -> dist/TinyEditor-<ver>-macos-<arch>.dmg ->
# dist/release/<ver>/ (dmg, SHA256SUMS, release.json) -> scp to <site>/incoming/<ver>/ ->
# publish-release.sh on the host -> verify over https.
set -euo pipefail

SITE_URL="https://editor.tinyapplication.com"
DRY_RUN=0
FIRST_RELEASE=0
for arg in "$@"; do
    case "$arg" in
        --dry-run) DRY_RUN=1 ;;
        --first-release) FIRST_RELEASE=1 ;;
        -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
        *) echo "unknown argument: $arg" >&2; exit 2 ;;
    esac
done

cd "$(dirname "$0")/.."

if [[ "$(uname)" != "Darwin" ]]; then
    echo "This script only works on macOS." >&2
    exit 1
fi

command -v python3 > /dev/null || { echo "python3 is missing (install the Xcode command line tools)." >&2; exit 1; }

if [[ -f scripts/release.local.env ]]; then
    # shellcheck disable=SC1091
    source scripts/release.local.env
fi
TE_SITE_DIR="${TE_SITE_DIR:-/opt/editor.tinyapplication.com}"
if [[ "$DRY_RUN" -eq 0 && -z "${TE_PUBLISH_HOST:-}" ]]; then
    echo "TE_PUBLISH_HOST is not set (see scripts/release.local.env.example)." >&2
    exit 2
fi

mkdir -p dist/release-logs
LOG="dist/release-logs/release-$(date -u +%Y%m%dT%H%M%SZ).log"
exec > >(tee "$LOG") 2>&1
echo "==> Release log: $LOG"

die() { echo "REFUSED: $*" >&2; exit 1; }
# Version field of a latest.json document on stdin (empty output if it has none).
json_version() { python3 -c 'import json,sys; v=json.load(sys.stdin).get("version"); print(v if isinstance(v,str) else "")'; }

echo "==> Checking the repository"
[[ "$(git rev-parse --abbrev-ref HEAD)" == "main" ]] || die "not on main"
[[ -z "$(git status --porcelain)" ]] || die "working tree is not clean"
git fetch --quiet origin main
[[ "$(git rev-parse HEAD)" == "$(git rev-parse origin/main)" ]] || die "main is not equal to origin/main (push or pull first)"
COMMIT="$(git rev-parse HEAD)"

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "cannot read a x.y.z version from Cargo.toml"
echo "    version $VERSION, commit $COMMIT"

echo "==> Checking what is published"
PUBLISHED=""
if LATEST="$(curl -fsS -m 20 "$SITE_URL/download/files/latest.json" 2> /dev/null)"; then
    PUBLISHED="$(printf '%s\n' "$LATEST" | json_version 2> /dev/null || true)"
    [[ -n "$PUBLISHED" ]] || die "latest.json was fetched but its version could not be read"
    echo "    published version: $PUBLISHED"
    [[ "$PUBLISHED" != "$VERSION" ]] || die "version $VERSION is already published; bump the version in Cargo.toml first"
elif [[ "$FIRST_RELEASE" -eq 1 ]]; then
    echo "    latest.json not available; continuing because of --first-release"
else
    die "could not fetch $SITE_URL/download/files/latest.json (network, or nothing published yet). Fix the network, or pass --first-release if this really is the first release"
fi

echo "==> cargo test --release"
cargo test --release

echo "==> Bundling"
./scripts/bundle-mac.sh

ARCH="$(uname -m)"
DMG_NAME="TinyEditor-$VERSION-macos-$ARCH.dmg"
REL="dist/release/$VERSION"
rm -rf "$REL" dist/dmg-stage
mkdir -p "$REL" dist/dmg-stage

echo "==> Disk image $DMG_NAME"
ditto dist/TinyEditor.app dist/dmg-stage/TinyEditor.app
ln -s /Applications dist/dmg-stage/Applications
hdiutil create -volname "TinyEditor $VERSION" -srcfolder dist/dmg-stage -ov -format UDZO "$REL/$DMG_NAME"
rm -rf dist/dmg-stage

SHA="$(shasum -a 256 "$REL/$DMG_NAME" | awk '{print $1}')"
SIZE="$(stat -f%z "$REL/$DMG_NAME")"
(cd "$REL" && shasum -a 256 "$DMG_NAME" > SHA256SUMS)
cat > "$REL/release.json" <<JSON
{"product":"TinyEditor","version":"$VERSION","released_at":"$(date -u +%Y-%m-%dT%H:%M:%SZ)","commit":"$COMMIT",
 "min_macos":"11.0",
 "files":[{"platform":"macos","arch":"$ARCH","name":"$DMG_NAME",
           "url":"/download/files/$VERSION/$DMG_NAME","size":$SIZE,"sha256":"$SHA"}]}
JSON
echo "    $REL: $DMG_NAME ($SIZE bytes, sha256 $SHA)"

if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "==> --dry-run: stopping before the upload. Files are in $REL"
    exit 0
fi

echo "==> Uploading to $TE_PUBLISH_HOST"
INCOMING="$TE_SITE_DIR/incoming/$VERSION"
ssh "$TE_PUBLISH_HOST" "rm -rf '$INCOMING' && mkdir -p '$INCOMING'"
scp "$REL/$DMG_NAME" "$REL/SHA256SUMS" "$REL/release.json" "$TE_PUBLISH_HOST:$INCOMING/"

echo "==> Publishing on the host"
ssh "$TE_PUBLISH_HOST" "'$TE_SITE_DIR/www/deploy/publish-release.sh' '$VERSION'"

echo "==> Verifying over https"
NEW="$(curl -fsS -m 20 -H 'Cache-Control: no-cache' "$SITE_URL/download/files/latest.json" | json_version 2> /dev/null || true)"
[[ "$NEW" == "$VERSION" ]] || die "latest.json shows '$NEW', expected $VERSION"
RESULT="$(curl -sS -m 300 -o /dev/null -w '%{http_code} %{size_download}' "$SITE_URL/download/files/$VERSION/$DMG_NAME")"
[[ "$RESULT" == "200 $SIZE" ]] || die "dmg download answered '$RESULT', expected '200 $SIZE'"

echo "RESULT: OK - TinyEditor $VERSION is live: $SITE_URL/download/"
echo "Next: run 'cargo clean' to free disk space."
