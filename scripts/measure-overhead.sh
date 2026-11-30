#!/usr/bin/env bash
# Measure the collector's own footprint while idle (no dashboard tab open).
# Usage: scripts/measure-overhead.sh [seconds]   (default 600)
# CPU is reported per core (like `top`) and as share of the whole machine
# (like Task Manager). The Windows helper is read via PowerShell once at the
# start and once at the end (not during sampling).
set -euo pipefail
DUR="${1:-600}"
PORT="${KESTREL_PORT:-8765}"
PID="$(pgrep -f "release/kestrel serve" | head -1 || true)"
[[ -n "$PID" ]] || { echo "kestrel serve is not running" >&2; exit 1; }
TCK="$(getconf CLK_TCK)"
NCPU_WIN="$(curl -s "http://127.0.0.1:$PORT/api/state?passive=1" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["cpu"]["cores"] or [1]))')"
WINPID="$(curl -s "http://127.0.0.1:$PORT/api/state?passive=1" | python3 -c 'import json,sys; print(json.load(sys.stdin)["collector"]["helper"]["windows_pid"])')"
PS=/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe
win_cpu() { "$PS" -NoProfile -Command "(Get-Process -Id $WINPID).TotalProcessorTime.TotalSeconds" | tr -d '\r'; }
win_mem() { "$PS" -NoProfile -Command "\$p=Get-Process -Id $WINPID; '{0} {1}' -f \$p.WorkingSet64,\$p.PrivateMemorySize64" | tr -d '\r'; }
ticks() { awk '{print $14+$15}' "/proc/$PID/stat"; }
rss() { awk '/VmRSS/{print $2*1024}' "/proc/$PID/status"; }

t0=$(ticks); w0=$(win_cpu); s0=$(date +%s.%N)
max=0; sum=0; n=0
end=$(( $(date +%s) + DUR ))
while (( $(date +%s) < end )); do
  r=$(rss); sum=$((sum + r)); n=$((n + 1)); (( r > max )) && max=$r
  sleep 10
done
t1=$(ticks); w1=$(win_cpu); s1=$(date +%s.%N); wm=$(win_mem)
python3 - "$t0" "$t1" "$TCK" "$s0" "$s1" "$w0" "$w1" "$NCPU_WIN" "$(nproc)" "$max" "$sum" "$n" $wm <<'PY'
import sys
t0,t1,tck,s0,s1,w0,w1,ncw,ncl,mx,sm,n,ws,priv = sys.argv[1:15]
el = float(s1)-float(s0)
lin = (int(t1)-int(t0))/float(tck)/el*100
win = (float(w1)-float(w0))/el*100
print(f"duration            {el:.0f} s")
print(f"collector (WSL)     CPU {lin:.3f}% of one core = {lin/int(ncl):.3f}% of the WSL VM ({ncl} vCPU)")
print(f"                    RSS avg {int(sm)/int(n)/2**20:.1f} MiB, max {int(mx)/2**20:.1f} MiB")
print(f"helper (Windows)    CPU {win:.3f}% of one core = {win/int(ncw):.3f}% of the machine ({ncw} logical CPUs)")
print(f"                    working set {int(ws)/2**20:.1f} MiB, private {int(priv)/2**20:.1f} MiB")
print(f"total               RAM ~{(int(mx)+int(priv))/2**20:.1f} MiB (RSS max + helper private)")
PY
