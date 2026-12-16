#!/usr/bin/env bash
# Preview the built site: ./serve.sh 8080   (foreground; stop with Ctrl+C)
set -euo pipefail
port="${1:?usage: ./serve.sh PORT}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
[ -d "$here/site" ] || python3 "$here/tools/build.py"
exec python3 "$here/tools/devserver.py" "$port"
