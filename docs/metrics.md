# Metrics and their sources

All sizes use binary units (1 GiB = 1024³ bytes), like Windows Explorer, Task
Manager and `df -h`. In the dashboard, hover a number with a dotted underline to
see its source and when it was read.

## Storage

| Metric | Meaning | Source |
|---|---|---|
| Volume capacity / used / free | Per drive (Windows) or per mount (Linux, macOS; pseudo file systems, snaps and APFS helper volumes are skipped) | `GetDiskFreeSpaceExW`; `statvfs` via sysinfo |
| System volume | `C:`, `/`, or `/System/Volumes/Data` ("Macintosh HD") on macOS | |
| **Size on host** (WSL) | Space `ext4.vhdx` really takes on the Windows drive | Location from registry `HKCU\…\Lxss\<GUID>\BasePath`; size from `GetCompressedFileSizeW` (correct for sparse files) |
| **Real usage** (WSL) | File system usage inside the distro | this distro: `statvfs("/")` (= `df -B1 /`); other running distros: `wsl.exe -d <d> --exec df -B1 /`. Stopped distros are not started |
| **Virtual limit** (WSL) | Maximum size of the virtual disk | *Virtual Disk Size* in the VHDX header (readable while locked); for this distro also `/sys/block/<dev>/size × 512` |
| **Reclaimable** (WSL) | Size on host − real usage. An estimate: ext4 metadata is not included | derived |
| Docker Desktop data | `docker_data.vhdx` on the host vs `df` in the `docker-desktop` distro | `GetCompressedFileSizeW`, `wsl.exe -d docker-desktop … df` |
| `docker system df` | images, containers, volumes, build cache (Docker's decimal units) | `docker system df --format json` (`docker.exe` in WSL) |
| `swap.vhdx` | WSL swap files in `%TEMP%\<GUID>\`; "stale" = no process holds them | `FindFirstFileW` + exclusive open test |
| pagefile / hiberfil / swapfile | Windows system files | `FindFirstFileW` |
| Swap files / sleep image | Linux swap files (not partitions), macOS `/System/Volumes/VM/swapfile*` and `sleepimage` | `/proc/swaps`, directory listing |
| Windows allocation by category | Windows, Program Files, ProgramData, Users, AppData, Temp, WSL & Docker (`.vhdx`), System, Recycle Bin, other | `FindFirstFileExW` walk, junctions and symlinks not followed; logical sizes (WinSxS hard links may count twice) |
| Unix folder scan | largest folders, `node_modules` total, package caches (pip, uv, npm, pnpm, yarn, cargo, rustup, go, Playwright, Hugging Face, Homebrew, Xcode DerivedData, …), `/var/lib/docker`, logs | walk of one device, `st_blocks × 512` (like `du`), lowest CPU priority |
| Trend and projection | 7-day linear regression of the system volume's free space; "full in ~N days" when it drops faster than 64 MiB/day | SQLite `sys.free` (needs ≥ 6 h of history) |

## Memory and CPU

| Metric | Meaning | Source |
|---|---|---|
| Total / in use / available | in use = total − available (Task Manager "In use"; Linux `MemTotal − MemAvailable`) | `GlobalMemoryStatusEx`; sysinfo (`/proc/meminfo`, `host_statistics64`) |
| Cache | Windows system cache; Linux buffers + page cache + reclaimable slab | `GetPerformanceInfo`; `/proc/meminfo` |
| Commit, kernel, compressed | Windows only | `GlobalMemoryStatusEx`, `GetPerformanceInfo`, *Memory Compression* process |
| Pagefile used | `% Usage` × pagefile size (Windows) | PDH `\Paging File(_Total)\% Usage` |
| Swap | used / total (Linux, macOS) | sysinfo |
| **WSL seen from Windows** | working set of `vmmem`/`vmmemWSL`: RAM the VM holds | `NtQuerySystemInformation(SystemProcessInformation)` |
| **WSL seen from inside** | used = MemTotal − MemAvailable (like `free`), buff/cache, available, swap | `/proc/meminfo` |
| **Cache held by the VM** | vmmemWSL working set − used inside the VM | derived |
| `.wslconfig` limits | memory, swap, processors, autoMemoryReclaim, sparseVhd | `%USERPROFILE%\.wslconfig`; effective limit = `MemTotal` inside the VM |
| CPU total and per core | Windows: `% Processor Utility` (matches Task Manager) | PDH `\Processor Information(*)`; sysinfo elsewhere |
| WSL share of CPU | vmmemWSL CPU time / (interval × CPUs) | `NtQuerySystemInformation` |
| CPU temperature | thermal zones / sensors | PDH `\Thermal Zone Information(*)`; sysinfo components (hwmon, SMC) |
| Host processes | per app; Windows memory = private working set (Task Manager's Memory column), elsewhere RSS; CPU as % of the whole machine | `NtQuerySystemInformation`; process table |

## Process table

PID, name, user, command, CPU % (of one core, like `top`), memory % and RSS,
uptime, and a 5-minute sparkline (100 samples). Source: `/proc/<pid>/{stat,status,cmdline}`
on Linux and WSL, sysinfo (libproc / NtQuerySystemInformation) on macOS and Windows.

Flags:

- **zombie**: state `Z`.
- **memory rising**: RSS went up in ≥ 80% of steps and grew by ≥ `proc_mem_growth_mib` (default 200 MiB) within 5 minutes.
- **sustained high CPU**: ≥ `proc_cpu_pct_high` (80%) for ≥ `proc_cpu_high_minutes` (5 minutes).

In WSL, other running distros are shown as a `ps` snapshot (no sparklines).

## Battery and hardware

| Metric | Source |
|---|---|
| Design / full-charge capacity, health %, cycles, chemistry | Windows: `IOCTL_BATTERY_QUERY_INFORMATION` (fallback `powercfg /batteryreport /xml`); Linux: `/sys/class/power_supply`; macOS: IOKit `AppleSmartBattery` |
| State, rate (mW), current capacity, voltage | `IOCTL_BATTERY_QUERY_STATUS`; sysfs; IOKit |
| Percent, AC, time left | `GetSystemPowerStatus`; sysfs; IOKit |
| Health trend | SQLite `battery.health` every 5 minutes |
| SSD wear (Percentage Used), temperature, spare, power-on hours, data read/written, unsafe shutdowns, media errors | Windows: NVMe health log via `IOCTL_STORAGE_QUERY_PROPERTY`; Linux/macOS: `smartctl -j -a` |

Machines without a battery hide the battery module.

Battery alerts (thresholds in `[thresholds]` of `config/kestrel.toml`):

| Alert id | Level | Rule |
|---|---|---|
| `battery-low` | critical | discharging and charge < `battery_charge_pct_critical` (8%) or fewer than `battery_minutes_left_critical` (8) minutes left |
| `battery-low` | watch | discharging and charge < `battery_charge_pct_watch` (15%) |
| `battery-health` | critical / watch | full-charge / design capacity < `battery_health_pct_critical` (60%) / `battery_health_pct_watch` (80%) |

"Discharging" means the battery reports discharging, or AC is offline. Minutes
left come from capacity / rate when the rate is negative, else from the OS
estimate (`GetSystemPowerStatus.BatteryLifeTime`, sysfs, IOKit).

## Alert hysteresis

Alerts that follow a fast-moving reading do not flap between "raised" and
"Resolved" (thresholds in `[thresholds]`):

| Alert ids | Raised | Resolved |
|---|---|---|
| `cpu-temp` | hottest zone ≥ `cpu_temp_c_watch` (90 °C) | once open, it stays while the CPU is within `cpu_temp_resolve_margin_c` (5 °C) of the threshold; resolved after it has been below threshold − margin for `alert_resolve_minutes` (10) |
| `mem-low`, `commit-high`, `vm-cache`, `wsl-swap` | as their thresholds say | after the condition has been clear for `alert_resolve_minutes` (10) |
| all others | as their thresholds say | at the next check (every 30 s) |

An alert that comes back inside its window is the same open alert: no new
"raised" event, no "Resolved" event. The live "Needs attention" list shows the
condition as it is now. The notifications panel also folds repeats of one alert
into a single row ("×4 since 19:02").

`history_hours` (how much history exists, used by the free-space projection and
the memory-limit advice) is the time since the oldest stored reading. It is
computed when the daemon starts, so the first page after a restart already has it.

## Health bars

The health bars (storage free %, memory available %, battery health %) take
their level from the same thresholds as the alerts for that metric
(`disk_free_pct_*`, `mem_available_pct_*`, `battery_health_pct_*`), so a bar
and its alert always show the same level. The target marker comes from
`[targets]`.

## History keys

`host.cpu`, `host.mem.in_use`, `host.mem.available`, `host.commit`,
`host.swap.used`, `sys.free`, `sys.used`, `vol.<id>.free|used` (`<id>` is the drive letter or mount point),
`cpu.temp`, `ssd.temp`, `ssd.used_pct`, `battery.percent`, `battery.health`,
`battery.rate_mw`, `battery.full_mwh`, `collector.rss`, `collector.cpu`, `reclaimable.total`,
`docker.host`; WSL only: `wsl.cpu`, `wsl.mem.used`, `wsl.mem.cache`,
`wsl.swap.used`, `vmmem.ws`, `vmmem.cpu`, `distro.<name>.host|used`.
`GET /api/history/keys` lists what exists.
