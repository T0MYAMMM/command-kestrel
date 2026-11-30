#!/usr/bin/env bash
# Build the WSL bundle from release artifacts: the Linux daemon plus mcc.exe
# (the Windows helper) and mcc-desk.exe in one archive.
# Usage: scripts/ci/wsl-bundle.sh <artifacts-dir> <out-dir>
set -euo pipefail
IN="$1"; OUT="$2"
mkdir -p "$OUT" work
tar xzf "$IN"/linux-x86_64/*.tar.gz -C work
(cd work && unzip -q "../$IN"/windows-x86_64/*.zip)
LIN="$(ls -d work/mcc-*-linux-x86_64)"
WIN="$(ls -d work/mcc-*-windows-x86_64)"
DIR="${LIN/linux-x86_64/wsl-x86_64}"
mv "$LIN" "$DIR"
cp "$WIN/mcc.exe" "$WIN/mcc-desk.exe" "$DIR/"
tar czf "$OUT/$(basename "$DIR").tar.gz" -C work "$(basename "$DIR")"
rm -rf work
