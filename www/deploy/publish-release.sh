#!/usr/bin/env bash
# publish-release.sh <version> - publish an uploaded release on the web host.
# Runs as the deploy user (never root), from the site checkout:
#   <checkout>/www/deploy/publish-release.sh 0.2.0
#
# Takes <checkout>/incoming/<version>/ (dmg + SHA256SUMS + release.json, uploaded by
# scripts/release-mac.sh), verifies every file, refuses an already published version,
# moves it to www/site/download/files/<version>/, rebuilds www/site/download/files/latest.json
# (atomic, LAST), and keeps only the newest 3 versions.
#
# Exit: 0 published | 1 any failure (nothing half-published: latest.json is written last).
set -uo pipefail

fail() { echo "RESULT: FAILED - $*"; exit 1; }

version="${1:-}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "usage: publish-release.sh <version> (like 0.2.0)"
[ "$(id -u)" -ne 0 ] || fail "run as the deploy user, not root"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
checkout="${TE_CHECKOUT:-$(cd "$here/../.." && pwd)}"
incoming="$checkout/incoming/$version"
files="$checkout/www/site/download/files"
dest="$files/$version"

command -v python3 >/dev/null || fail "python3 missing"
command -v sha256sum >/dev/null || fail "sha256sum missing"
[ -d "$incoming" ] || fail "$incoming does not exist (upload first)"
[ -f "$incoming/SHA256SUMS" ] || fail "$incoming/SHA256SUMS missing"
[ -f "$incoming/release.json" ] || fail "$incoming/release.json missing"
[ ! -e "$dest" ] || fail "version $version is already published ($dest exists)"
mkdir -p "$files" || fail "cannot create $files"

echo "== verify $incoming"
(cd "$incoming" && sha256sum -c SHA256SUMS) || fail "checksum verification failed"
# every regular file except the manifests must be covered by SHA256SUMS
for f in "$incoming"/*; do
  b="$(basename "$f")"
  case "$b" in SHA256SUMS|release.json) continue ;; esac
  grep -q " \*\?$b\$" "$incoming/SHA256SUMS" || fail "$b is not listed in SHA256SUMS"
done

echo "== publish $version"
mv "$incoming" "$dest" || fail "cannot move $incoming to $dest"
chmod -R a+rX "$dest" || fail "chmod failed on $dest"
if ! python3 "$here/make-latest.py" "$files" --keep 3; then
  mv "$dest" "$incoming" # put it back: nothing was published
  fail "latest.json could not be built; $version moved back to incoming"
fi
chmod a+rX "$files" "$files/latest.json" 2>/dev/null || true

echo "RESULT: OK - $version published; $files/latest.json updated"
exit 0
