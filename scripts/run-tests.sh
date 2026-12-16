#!/usr/bin/env bash
# Run the test suite, then delete the build output (disk space is tight on the
# development machines; a rebuild is cheaper than a full disk).
#
#   ./scripts/run-tests.sh
#
# On Linux the build runs under a memory cap when systemd-run is available.
set -uo pipefail

cd "$(dirname "$0")/.."

run() {
  if [[ "$(uname -s)" == "Linux" ]] && command -v systemd-run >/dev/null 2>&1; then
    systemd-run --user --scope --quiet -p MemoryMax=8G -p MemorySwapMax=0 "$@"
  else
    "$@"
  fi
}

run cargo test --locked -j 2
rc=$?
cargo clean >/dev/null 2>&1 || true
exit "$rc"
