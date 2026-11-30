#!/usr/bin/env bash
# WSL mode: cross-check dashboard numbers against standard tools: df, free,
# the VHDX file size (stat on /mnt/c), PowerShell Get-PSDrive and
# Win32_OperatingSystem.
# Task Manager has no CLI; compare its "In use" / "Available" by eye.
set -euo pipefail
PORT="${KESTREL_PORT:-8765}"
S="$(curl -s "http://127.0.0.1:$PORT/api/state?passive=1")"
PS=/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe
VHDX="$(echo "$S" | python3 -c 'import json,sys; s=json.load(sys.stdin); d=[x for x in s["storage"]["distros"] if x["is_current"]][0]; print(d["vhd_path"])')"
VHDX_WSL="/mnt/$(echo "${VHDX:0:1}" | tr A-Z a-z)$(echo "${VHDX:2}" | tr '\\' '/')"
WIN="$("$PS" -NoProfile -Command '$d=Get-PSDrive C; $o=Get-CimInstance Win32_OperatingSystem; "{0} {1} {2} {3}" -f $d.Free,($d.Used+$d.Free),($o.TotalVisibleMemorySize*1024),($o.FreePhysicalMemory*1024)' | tr -d '\r')"
python3 - "$S" "$(df -B1 --output=used / | tail -1)" "$(free -b | awk '/Mem:/{print $2, $3, $7}')" "$(stat -c %s "$VHDX_WSL")" "$WIN" <<'PY'
import json, sys
s = json.loads(sys.argv[1])
df_used = int(sys.argv[2])
mt, mu, ma = map(int, sys.argv[3].split())
vhdx = int(sys.argv[4])
cfree, ctotal, wtotal, wfree = map(int, sys.argv[5].split())
d = [x for x in s["storage"]["distros"] if x["is_current"]][0]
m = s["memory"]
G = 2**30
rows = [
    ("WSL used (real)", d["used_bytes"], df_used, "df -B1 /"),
    ("VHDX size on host", d["host_bytes"], vhdx, "stat ext4.vhdx"),
    ("C: free", s["storage"]["c"]["free"], cfree, "Get-PSDrive C"),
    ("C: capacity", s["storage"]["c"]["total"], ctotal, "Get-PSDrive C"),
    ("Windows RAM total", m["host"]["total"], wtotal, "Win32_OperatingSystem"),
    ("Windows RAM available", m["host"]["available"], wfree, "Win32_OperatingSystem FreePhysicalMemory*"),
    ("WSL used", m["wsl"]["used"], mu, "free -b"),
    ("WSL total", m["wsl"]["total"], mt, "free -b"),
    ("WSL available", m["wsl"]["available"], ma, "free -b"),
]
print(f"{'metric':24} {'dashboard':>12} {'reference':>12} {'diff':>9}  reference")
for name, a, b, ref in rows:
    diff = (a - b) / b * 100 if b else 0
    print(f"{name:24} {a/G:10.2f} G {b/G:10.2f} G {diff:8.2f}%  {ref}")
print("* FreePhysicalMemory excludes the standby list; the dashboard's 'available' is ullAvailPhys (same as Task Manager), so it can be larger.")
PY
