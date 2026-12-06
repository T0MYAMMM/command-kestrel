<img src="docs/logo.svg" alt="" width="56">

# Command Kestrel

A calm local dashboard for one machine. Open `http://127.0.0.1:8765` and see in
five seconds:

1. Where your storage is going
2. What is using your memory
3. Whether anything needs your attention today

Works on **Windows**, **Windows + WSL2**, **Linux** and **macOS**. One small
binary, no cloud, no telemetry. It only listens on your own machine and changes
nothing until you approve it. English and Indonesian.

![Command center on Windows + WSL2](docs/screenshots/wsl-command.jpg)

| Memory | Review before anything runs |
|---|---|
| [![Memory page](docs/screenshots/wsl-memory.jpg)](docs/screenshots/wsl-memory.jpg) | [![Review dialog of a suggested fix](docs/screenshots/wsl-review.jpg)](docs/screenshots/wsl-review.jpg) |

More pages and platforms: [screenshots](docs/screenshots.md).

## What it shows

- **Storage**: disks, the biggest folders and caches, Docker, and how fast free
  space is shrinking. With WSL2 it also shows how much space each Linux disk
  takes on Windows that you could get back.
- **Memory**: what is in use, what is only cache, and, with WSL2, how much RAM
  the Linux VM holds.
- **Processes**: what uses CPU and memory now and over the last 5 minutes.
- **Battery and SSD**: battery health and charge, SSD wear and temperature.
- **Alerts and fixes**: plain-language alerts, plus cleanup steps you can review
  and approve. Each shows the exact command first and can be undone for a few
  seconds after you approve.

## Install

Download your system's archive from the
[releases page](https://github.com/T0MYAMMM/command-kestrel/releases):

| Archive | For |
|---|---|
| `kestrel-<version>-windows-x86_64.zip` | Windows 10/11 |
| `kestrel-<version>-wsl-x86_64.tar.gz` | inside WSL2 (keep `kestrel.exe` next to `kestrel`) |
| `kestrel-<version>-linux-x86_64.tar.gz` / `-aarch64` | Linux |
| `kestrel-<version>-macos-universal.tar.gz` | macOS 12+ |

Extract it, then run `kestrel` (or `kestrel.exe` on Windows) and open
http://127.0.0.1:8765. The Windows and WSL archives also hold `kestrel-desk.exe`,
the [desktop widget](docs/guide.md#desktop-widget-windows). On macOS, if Gatekeeper blocks the binary, run
`xattr -d com.apple.quarantine ./kestrel` once. SSD health on Linux and macOS
needs `smartctl`, and folder scans on macOS may need Full Disk Access; see
[what needs admin rights](docs/guide.md#what-needs-admin-rights).

To start it automatically when you log in:

```bash
kestrel autostart install
```

### From source

```bash
git clone https://github.com/T0MYAMMM/command-kestrel
cd command-kestrel
./kestrel        # builds on first run, then starts the dashboard
```

You need a current stable [Rust](https://rustup.rs) toolchain (no minimum version
is declared). `make test` and `make check` also need Node.js 18 or newer for the
UI tests.

Inside WSL, run `make setup-tools` once first; it installs what is needed to
build the Windows helper.

## More

- [Guide](docs/guide.md): configuration, start at login, the Windows desktop
  widget, approved actions, the read-only MCP server for coding agents
  (`kestrel mcp`), environment variables, admin rights, privacy, overhead and
  architecture.
- [Metrics](docs/metrics.md): what every number means and where it comes from.
- [Design](DESIGN.md): the visual direction and rules for the interface.
- [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)

## License

[MIT](LICENSE)


[![M8ven Score](https://m8ven.ai/badge/mcp/t0myammm-command-kestrel-sn7ds6?v=0eb7585224506a45dbf8d4fa64939f9e)](https://m8ven.ai/mcp/t0myammm-command-kestrel-sn7ds6?s=readme)
