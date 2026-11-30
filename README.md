<img src="docs/logo.svg" alt="" width="56">

# Command Kestrel

A lightweight local dashboard for one machine, served at
`http://127.0.0.1:8765`. It answers three questions in five seconds:

1. Where is my storage actually going?
2. What is using my memory?
3. Is there anything I should act on today?

It runs on **Windows**, **Windows + WSL2**, **Linux** and **macOS**. One small
Rust binary with no Electron, Docker, cloud or telemetry. It binds to
127.0.0.1 only and changes nothing until you click **Approve & run**.

The interface is available in English and Indonesian (switch in the top bar).
Formerly called *Machine Command Center* (0.1.x).

![Command center on Windows + WSL2](docs/screenshot.png)

## Features

- **Storage map**: physical disk → volumes → consumers, largest folders,
  package caches, `node_modules`, Docker (`docker system df`), growth trend and
  a "disk full in ~N days" projection. On Windows with WSL2 it separates each
  distro's **size on host** (`ext4.vhdx`), **real usage** (`df` inside) and
  **virtual limit**, and highlights the **reclaimable** space between the first two.
- **Memory**: in use, available, cache, swap, commit and pagefile (Windows),
  and, with WSL2, how much RAM the VM holds versus what Linux really uses.
- **Processes**: sortable, searchable table with 5-minute CPU/memory sparklines,
  grouping by app, and automatic flags (zombie, memory rising, sustained high CPU).
- **Battery and hardware**: design vs full-charge capacity, cycles, charge rate,
  SSD wear and temperature (NVMe health log or `smartctl`), CPU temperature.
- **Operations briefing, alerts and health score**: rule-based (no LLM), with
  thresholds you set in a config file.
- **Recommendations with approval**: every action shows the exact command, its
  impact, risk and whether it can be undone, and runs only after you approve it,
  with a short Undo window.
- **History** in SQLite: full resolution for 24 hours, hourly for 90 days.
- **Every number has a source tooltip**: the API, file or command it came from
  and when.
- **MCP server** (`kestrel mcp`, read-only) so coding agents can check disk space or
  memory before a big build.
- **Desktop widget** (Windows): a small native panel on the wallpaper.

## Platform support

| | Windows | Windows + WSL2 | Linux | macOS |
|---|---|---|---|---|
| Volumes, memory, CPU, processes | yes | yes (Windows and the distro) | yes | yes |
| WSL distros, VHDX reclaim, `.wslconfig` | yes (from Windows) | yes | | |
| Folder scan | system drive | system drive + distro | `/` | home folder |
| Battery | yes | yes | yes | yes |
| SSD health | NVMe health log | NVMe health log | `smartctl` | `smartctl` |
| Approved actions | Windows + WSL set | Windows + WSL set | Docker prune, cache cleanup | Docker prune, cache cleanup |
| Desktop widget | yes | yes | | |
| Auto-start | Startup folder | Startup folder | systemd user unit | LaunchAgent |

The mode is detected at start. `KESTREL_PLATFORM=linux|wsl|windows|macos` forces one.

## Install

### From a release

Download the archive for your system from the
[releases page](https://github.com/T0MYAMMM/command-kestrel/releases):

| Archive | Use it on |
|---|---|
| `kestrel-<version>-windows-x86_64.zip` | Windows 10/11 (`kestrel.exe`, `kestrel-desk.exe`) |
| `kestrel-<version>-wsl-x86_64.tar.gz` | inside a WSL2 distro: Linux `kestrel` plus `kestrel.exe` (Windows helper) and `kestrel-desk.exe` |
| `kestrel-<version>-linux-x86_64.tar.gz`, `…-linux-aarch64.tar.gz` | Linux (glibc 2.17 or newer) |
| `kestrel-<version>-macos-universal.tar.gz` | macOS 12 or newer (Apple silicon and Intel) |

Extract it, put the files somewhere on your `PATH` (keep `kestrel.exe` next to
`kestrel` in the WSL bundle), then run:

```bash
kestrel            # Linux, macOS, WSL
```

```powershell
.\kestrel.exe      # Windows
```

and open http://127.0.0.1:8765. Stop it with Ctrl+C.

On macOS the binary is not notarized. If Gatekeeper blocks it, run
`xattr -d com.apple.quarantine ./kestrel` once.

### From source

You need Rust (stable) and, for the JavaScript syntax check, Node.js.

```bash
git clone https://github.com/T0MYAMMM/command-kestrel
cd command-kestrel
./kestrel                    # builds on first run, then serves the dashboard
```

On Windows, build with `cargo build --release -p kestrel -p kestrel-desk` and run
`target\release\kestrel.exe`.

Inside WSL the dashboard also needs the Windows side (`kestrel.exe` as a helper).
`./kestrel` builds it by cross-compiling with zig, so no Visual Studio is needed.
Run this once first (everything stays in user space):

```bash
make setup-tools         # .devtools venv with zig, Rust Windows target, cargo-zigbuild
```

### Upgrading from 0.1 (Machine Command Center)

The binary is now `kestrel` (`kestrel.exe`, `kestrel-desk.exe`). On first start
it moves the database from the old `mcc` data folder to the new `kestrel` one and
still reads the old config file and `MCC_*` variables. Run
`kestrel autostart install` once to replace the old login entry; on Windows,
start `kestrel-desk.exe` instead of `mcc-desk.exe`. If an agent uses the MCP
server, register it again under the new command (`kestrel mcp`).

## Start at login

```bash
kestrel autostart install    # or: remove, status
```

- **Linux**: a systemd user unit `~/.config/systemd/user/kestrel.service`
  (logs: `journalctl --user -u kestrel -f`).
- **macOS**: a LaunchAgent `~/Library/LaunchAgents/io.github.command-kestrel.plist`.
- **Windows**: a hidden `command-kestrel.vbs` in your Startup folder.
- **WSL**: the same Startup script runs `wsl.exe -d <distro> --exec kestrel serve`.
  This keeps the WSL VM running while you are logged in.

## Desktop widget (Windows)

`kestrel-desk.exe` is a small native panel (Rust + GDI, about 2 MiB of RAM) that sits
on the wallpaper below all windows and stays visible with *Show desktop*. It shows
the overall status, the system drive, memory, CPU and battery, and refreshes every
30 seconds from `GET /api/desk`. Left click opens the dashboard; right click opens
a menu.

```powershell
.\kestrel-desk.exe --monitor auto --corner tr --interval 30
```

`--monitor auto|primary|secondary`, `--corner tr|tl|br|bl`. To start it at
login, put a shortcut to it in `shell:startup`. From WSL, `scripts/desk.sh
install|restart|remove` builds it, copies it to `%LOCALAPPDATA%\kestrel\bin` and adds
the Startup entry.

When the dashboard runs in WSL, the widget also acts as a watchdog. If WSL was
restarted and the dashboard is gone, the widget starts it again through the
Startup script. It does not do this while an approved action is running, or when
*Restart dashboard automatically* is unticked in its menu.

## Configuration

Every setting has a default, so no file is needed. To change something, copy
[`config/kestrel.toml`](config/kestrel.toml) (or the output of `kestrel config`) to:

- Linux, macOS, WSL: `~/.config/kestrel/config.toml`
- Windows: `%APPDATA%\kestrel\config.toml`

or point `KESTREL_CONFIG` at any file. Keys you leave out keep their defaults.
Restart `kestrel` after editing.

| Section | What it controls |
|---|---|
| `[server]` | port (always bound to 127.0.0.1) |
| `[intervals]` | sampling: 3 s while a tab is visible, 30 s otherwise; storage 60 s; battery 5 min |
| `[schedule]` | hours between folder scans and disk health checks (0 = only on request) |
| `[thresholds]` | when alerts fire (disk free %, memory available %, battery health, SSD wear, …) |
| `[targets]` | target markers on the health bars |
| `[paths]` | database, Docker CLI, WSL helper, optional cleanup script |
| `[scan]` | folder scan roots |
| `[ui]` | default language (`en` or `id`) |

The database lives in `~/.local/share/kestrel/` (Linux, WSL),
`~/Library/Application Support/kestrel/` (macOS) or `%LOCALAPPDATA%\kestrel\` (Windows).

Alert levels: **critical** (coral), **watch** (amber), **info** (teal),
**healthy** (dark green).

## Approved actions

Each recommendation has a **Review** button. The dialog shows the exact command
(and the full PowerShell script for Windows steps), the estimated gain, the
impact and risk, whether it needs admin rights or `wsl --shutdown`, and whether
it can be undone. After **Approve & run**, the action waits 6 seconds with an
**Undo** button. Every step is written to the activity log.

| Action | Platforms | Admin | Undo |
|---|---|---|---|
| `docker system prune -f` (when Docker runs) | all | no | no |
| Clean package-manager caches (npm, pip, uv, yarn, pnpm, go, Homebrew) | Linux, macOS, WSL | no | not needed |
| Compact a distro's VHDX (fstrim → shutdown → `diskpart compact`) | Windows, WSL | yes (UAC) | before it starts |
| Compact Docker Desktop's data disk | Windows, WSL | yes | before it starts |
| Enable sparse VHD | Windows, WSL | no | yes (`--set-sparse false`), high risk |
| Delete stale `swap.vhdx` files | Windows, WSL | no | no |
| `.wslconfig`: `autoMemoryReclaim=dropCache` or a `memory` cap | Windows, WSL | no | yes (restores the backup) |
| Turn off `hiberfil.sys` (`powercfg /h off`) | Windows, WSL | yes | `powercfg /h on` |
| Your own cleanup script (`[paths] cleaner_script`) | Windows, WSL | no | depends on the script |
| Pagefile size | Windows | manual step only | |

In WSL mode, actions that stop WSL also stop this dashboard. They therefore run
as PowerShell scripts in `%LOCALAPPDATA%\kestrel\actions\run-<id>.ps1` (with a
transcript `.log` and a result `.done` file). When the script finishes, it starts
the dashboard again, and the dashboard reads the result.

**Optional cleanup script.** `cleaner_script` can point to any PowerShell script
that accepts `-Action Report` and `-Action Clean`. The report must print one line
per rule: `auto|approve <id> <GB> <count> [note]`. Only `auto` rules run.

## MCP server for agents

`kestrel mcp` is a read-only MCP server on stdio. It reads the API of the running
dashboard and never runs actions.

```bash
claude mcp add -s user command-kestrel -- kestrel mcp
codex mcp add command-kestrel -- kestrel mcp
```

| Tool | Returns |
|---|---|
| `machine_overview` | briefing, health, alerts, key numbers |
| `machine_storage` | volumes, WSL distros, Docker, swap, largest folders |
| `machine_memory` | host memory and, in WSL, VM vs real usage and `.wslconfig` |
| `machine_processes` | top processes (sort by CPU or memory, filter) with flags |
| `machine_hardware` | battery, SSD, temperatures, CPU |
| `machine_recommendations` | recommendations with their exact commands (no execution) |
| `machine_check_space` | "is there room for N GiB?" (in WSL the limit is the Windows drive the VHDX grows on) |
| `machine_history` | metric history (`sys.free`, `host.cpu`, `host.mem.available`, `wsl.mem.used`, …) |
| `machine_activity` | activity log and action status |

## Overhead

Measured with `scripts/measure-overhead.sh` (WSL mode, Core Ultra 7 155U,
14 logical CPUs, 2026-11-29):

| Mode | Collector (CPU · RAM) | Windows helper (CPU · RAM) |
|---|---|---|
| Idle: no tab open, 30 s sampling, 600 s | 0.037% of one core · 9.0 MiB RSS | 0.039% of one core · 7.1 MiB private |
| Active: tab open, 3 s sampling, 187 s | 0.19% of one core · 11.4 MiB RSS max | 0.18% of one core · 7.1 MiB private |

The desktop widget used 0.017% of one core and 2 MiB private memory. Daily
folder scans use more CPU while they run (about 100 s for 3.4 million files
inside WSL), at the lowest priority. The dashboard footer shows the collector's
own footprint.

## What needs admin rights

| Item | Needs admin? |
|---|---|
| NVMe health on Windows (`IOCTL_STORAGE_QUERY_PROPERTY`) | usually no |
| `smartctl` on Linux | usually yes. Without it the module says so instead of failing. Install smartmontools and run with the needed rights, or skip it |
| `smartctl` on macOS | no for internal NVMe |
| CPU temperature (PDH on Windows, sensors on Linux/macOS) | no |
| Battery | no |
| Compact VHDX, `powercfg /h off` | yes, through a UAC prompt when you approve |
| Folder scans | no. Folders without permission are skipped and counted |

On macOS, scanning folders such as `~/Library/Mail` needs Full Disk Access for
the terminal or for `kestrel`. Without it, they are skipped and counted.

## Security and privacy

- Binds to 127.0.0.1 only. `Host` and `Origin` headers are checked (blocks DNS
  rebinding and cross-site requests).
- POST requests need an `X-Kestrel: 1` header. CSP is `default-src 'self'`, and fonts
  are bundled (no CDN).
- No telemetry and no network calls. All data stays in the local SQLite file.
- Windows actions are `.ps1` scripts written after your approval; admin steps
  always go through UAC.

See [SECURITY.md](SECURITY.md) to report a vulnerability.

## Architecture

```
browser ──HTTP 127.0.0.1:8765──► kestrel serve (Rust)
                                  ├─ host backend:
                                  │    Windows: kestrel-win in-process (PDH, NtQuerySystemInformation, registry, IOCTL)
                                  │    WSL:     kestrel.exe helper on Windows, JSON lines over stdio
                                  │    Linux/macOS: sysinfo, /proc, statvfs, IOKit/sysfs battery, smartctl
                                  ├─ process table: /proc (Linux, WSL) or sysinfo (macOS, Windows)
                                  ├─ SQLite history + activity log
                                  └─ web UI (embedded in the binary; served from web/ in a checkout)
agent ──MCP stdio──► kestrel mcp ──HTTP──► kestrel serve   (read-only)
kestrel-desk.exe ──HTTP /api/desk every 30 s──► kestrel serve
```

| Crate | Purpose |
|---|---|
| `crates/kestrel` | the daemon, API, analysis, actions, MCP server |
| `crates/win` | Windows metrics library (used in-process and as the WSL helper) |
| `crates/desk` | Windows desktop widget |

See [docs/metrics.md](docs/metrics.md) for what every number means and where it
comes from.

## Development

```bash
make check      # rustfmt, clippy (with -D warnings), JS syntax, tests
make test
make fmt
./kestrel check     # one collection round as JSON
```

In WSL, `make check` also lints the Windows crates (cross-compiled with zig).
`scripts/verify.sh` (WSL) compares dashboard numbers with `df`, `free`, the VHDX
size, `Get-PSDrive` and `Win32_OperatingSystem`.

Contributions are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
