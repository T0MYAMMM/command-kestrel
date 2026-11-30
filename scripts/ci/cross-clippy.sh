#!/usr/bin/env bash
# Run clippy for another OS from Linux, with zig as the C compiler (SQLite is
# bundled C code). Nothing is linked, so no Windows or Apple SDK is needed.
# Usage: scripts/ci/cross-clippy.sh <rust-target> <cargo package args...>
#   scripts/ci/cross-clippy.sh x86_64-apple-darwin -p kestrel
#   scripts/ci/cross-clippy.sh x86_64-pc-windows-gnu -p kestrel -p kestrel-win -p kestrel-desk
set -euo pipefail
TARGET="$1"; shift
case "$TARGET" in
  x86_64-pc-windows-gnu) ZT=x86_64-windows-gnu ;;
  x86_64-apple-darwin) ZT=x86_64-macos ;;
  aarch64-apple-darwin) ZT=aarch64-macos ;;
  *) echo "unsupported target $TARGET" >&2; exit 2 ;;
esac
ZIG="$(command -v zig || python3 -c 'import ziglang, os; print(os.path.join(os.path.dirname(ziglang.__file__), "zig"))')"
WRAP="$(mktemp -d)"
trap 'rm -r "$WRAP"' EXIT
# zig takes its own -target; drop the --target=<rust triple> that cc-rs adds.
cat > "$WRAP/cc" <<SH
#!/usr/bin/env bash
args=()
for a in "\$@"; do case "\$a" in --target=*) ;; *) args+=("\$a") ;; esac; done
exec "$ZIG" cc -target $ZT "\${args[@]}"
SH
printf '#!/bin/sh\nexec "%s" ar "$@"\n' "$ZIG" > "$WRAP/ar"
chmod +x "$WRAP/cc" "$WRAP/ar"
key="${TARGET//-/_}"
export "CC_${key}=$WRAP/cc" "AR_${key}=$WRAP/ar"
cargo clippy --release --target "$TARGET" "$@" -- -D warnings
