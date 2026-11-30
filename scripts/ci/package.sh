#!/usr/bin/env bash
# Pack release binaries with the docs: dist/kestrel-<version>-<name>.(tar.gz|zip)
# Usage: scripts/ci/package.sh <name> <binary>...
set -euo pipefail
NAME="$1"; shift
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
DIR="kestrel-$VERSION-$NAME"
rm -rf "dist/$DIR" && mkdir -p "dist/$DIR"
cp "$@" "dist/$DIR/"
cp README.md LICENSE "dist/$DIR/"
cp config/kestrel.toml "dist/$DIR/config.example.toml"
cd dist
if [[ "$NAME" == windows-* ]]; then
  if command -v 7z >/dev/null; then 7z a -bd "$DIR.zip" "$DIR" >/dev/null; else zip -qr "$DIR.zip" "$DIR"; fi
else
  tar czf "$DIR.tar.gz" "$DIR"
fi
rm -rf "$DIR"
ls -la
