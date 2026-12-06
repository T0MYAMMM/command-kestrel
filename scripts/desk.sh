#!/usr/bin/env bash
# Desktop widget (kestrel-desk.exe): a small native panel on the Windows wallpaper.
# Run from WSL in a source checkout. (On native Windows, see docs/guide.md.)
# Usage: scripts/desk.sh install | remove | restart | status
#   install  copy the exe to %LOCALAPPDATA%\kestrel\bin (survives `wsl --shutdown`),
#            add a hidden Startup script and start it now
#   remove   stop it and delete the Startup script and the copied exe
# Extra options for the exe go in KESTREL_DESK_ARGS, e.g.
#   KESTREL_DESK_ARGS="--monitor primary --corner br" scripts/desk.sh install
set -euo pipefail
HERE="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
SRC="$HERE/target/x86_64-pc-windows-gnu/release/kestrel-desk.exe"
LOCAL_WIN="$(cd /mnt/c && cmd.exe /c 'echo %LOCALAPPDATA%' 2>/dev/null | tr -d '\r')"
BIN_WIN="${KESTREL_DESK_BIN:-$LOCAL_WIN\kestrel\bin}"
EXE_WIN="$BIN_WIN\\kestrel-desk.exe"
BIN="$(wslpath -u "$BIN_WIN")"
APPDATA_WIN="$(cd /mnt/c && cmd.exe /c 'echo %APPDATA%' 2>/dev/null | tr -d '\r')"
STARTUP="$(wslpath -u "$APPDATA_WIN")/Microsoft/Windows/Start Menu/Programs/Startup"
VBS="$STARTUP/command-kestrel-desk.vbs"
ARGS="${KESTREL_DESK_ARGS:-}"

stop() { (cd /mnt/c && taskkill.exe /IM kestrel-desk.exe /F >/dev/null 2>&1) || true; sleep 1; }
# Before the rename (0.1.x) the widget was mcc-desk.exe; remove that install.
legacy_cleanup() {
  (cd /mnt/c && taskkill.exe /IM mcc-desk.exe /F >/dev/null 2>&1) || true
  rm -f -- "$STARTUP/machine-command-center-desk.vbs" "$(wslpath -u "$LOCAL_WIN")/mcc/bin/mcc-desk.exe"
}
# Launch through the Startup script: wscript exits at once, so WSL interop
# does not wait on the widget's inherited stdio handles.
start() { (cd /mnt/c && wscript.exe "$(wslpath -w "$VBS")" </dev/null >/dev/null 2>&1); }

case "${1:-status}" in
  install|restart)
    [[ -f "$SRC" ]] || make -C "$HERE" desk
    stop
    legacy_cleanup
    mkdir -p "$BIN"
    cp -f "$SRC" "$BIN/kestrel-desk.exe"
    printf '%s\r\n' \
      "' Command Kestrel: desktop widget at logon" \
      "CreateObject(\"WScript.Shell\").Run \"\"\"$EXE_WIN\"\" $ARGS\", 0, False" > "$VBS"
    start
    echo "running: $EXE_WIN $ARGS"
    echo "startup: $VBS"
    ;;
  remove)
    stop
    rm -f -- "$VBS" "$BIN/kestrel-desk.exe"
    echo "removed widget and $VBS"
    ;;
  status)
    if (cd /mnt/c && tasklist.exe /FI "IMAGENAME eq kestrel-desk.exe" 2>/dev/null) | grep -qi kestrel-desk; then
      echo "running"; else echo "not running"; fi
    [[ -f "$VBS" ]] && echo "startup: $VBS" || echo "startup: not installed"
    ;;
  *) echo "usage: $0 install|remove|restart|status" >&2; exit 2 ;;
esac
