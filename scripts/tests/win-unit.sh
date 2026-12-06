#!/usr/bin/env bash
# Run the kestrel-win unit tests on Windows from WSL.
# kestrel-win compiles only on Windows, so `make test` skips it on Linux. This
# cross-builds the test binary with zig (`make setup-tools` once), then runs the
# .exe through WSL's Windows interop. It only reads and writes temp folders.
# CI equivalent: add `-p kestrel-win` to the `cargo test` step of the Windows job.
set -euo pipefail
cd "$(dirname "$0")/../.."
export PATH="$PWD/.devtools/bin:$PATH"
TARGET=x86_64-pc-windows-gnu
exe="$(cargo zigbuild --tests --target "$TARGET" -p kestrel-win --message-format=json \
  | python3 -c '
import json, sys
exe = None
for line in sys.stdin:
    try:
        m = json.loads(line)
    except ValueError:
        continue
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == "kestrel_win":
        exe = m["executable"]
print(exe or "")
')"
[ -n "$exe" ] || { echo "no test binary built" >&2; exit 1; }
# Run from a Windows folder: cmd.exe-style interop needs a drive path as cwd.
cd /mnt/c
exec "$exe" "$@"
