# AGENTS.md — Machine Command Center

Local dashboard for one machine: Windows, Windows + WSL2, Linux or macOS. Rust
daemon (`mcc`), Windows metrics library (`mcc-win`), Windows desktop widget
(`mcc-desk`), SQLite history, static UI without a framework, read-only MCP server.

## Commands

| What | Command |
|---|---|
| One-time toolchain for Windows cross-builds (WSL/Linux, user space) | `make setup-tools` |
| Build (daemon; in WSL also `mcc.exe` + `mcc-desk.exe`) | `make build` (or `./mcc build`) |
| Run the dashboard from the checkout | `./mcc` → http://127.0.0.1:8765 |
| Lint + clippy + JS syntax + tests | `make check` |
| Tests only | `make test` |
| Format | `make fmt` |
| Windows binaries only | `make windows` |
| Clippy for another OS from Linux | `scripts/ci/cross-clippy.sh x86_64-pc-windows-gnu -p mcc -p mcc-win -p mcc-desk`, `scripts/ci/cross-clippy.sh x86_64-apple-darwin -p mcc` |
| MCP server (stdio, read-only) | `./mcc mcp` |
| One collection round as JSON | `./mcc check` |
| Start at login | `./mcc autostart install` / `remove` / `status` |
| Print config location and example | `./mcc config` |
| Desktop widget from WSL | `make desk`, `scripts/desk.sh install` / `restart` / `remove` |
| Idle overhead measurement (WSL, tab closed) | `scripts/measure-overhead.sh 600` |
| Cross-check numbers (WSL) | `scripts/verify.sh` |

Test instance that does not touch the real one:
`MCC_CONFIG=/tmp/t.toml MCC_PLATFORM=linux cargo run -p mcc -- serve` with
`[server] port = 8799` and `[paths] db = "/tmp/t.db"` in `/tmp/t.toml`.

## Layout

- `crates/mcc/src/`
  - `platform.rs` mode detection (`wsl|windows|linux|macos`, `MCC_PLATFORM` override)
  - `host.rs` host backend: `Helper` (WSL → `mcc.exe helper`), `Windows` (in-process `mcc-win`), `Native` (`native.rs`, sysinfo)
  - `collector.rs` sampling loops and scheduled jobs; `procs.rs` process table (`/proc` or sysinfo)
  - `analysis.rs` storage map, memory split, alerts, health, briefing; `actions.rs` approval flow
  - `server.rs` HTTP API + embedded UI (`build.rs` embeds `web/`); `mcp.rs`; `db.rs` SQLite + migrations
  - `i18n.rs` language switch and the `tr!("en", "id")` macro; `autostart.rs`; `config.rs`
- `crates/win/` Windows metrics (PDH, NtQuerySystemInformation, registry, IOCTL battery/NVMe, folder scan, UAC launch); `Session::call` in-process, `run_stdio` for helper mode.
- `crates/desk/` `mcc-desk.exe`: GDI panel owned by Progman, polls `GET /api/desk`, watchdog for WSL mode.
- `web/` static UI (`index.html`, `styles.css`, `js/*.js`, `js/i18n.js`), vendored font.
- `config/mcc.toml` example config with every default (embedded; printed by `mcc config`).
- `.github/workflows/` CI (Linux + cross clippy) and release (Linux, macOS, Windows on tags).

## Rules

- Read-only by default. Every state-changing action goes through
  `actions.rs::catalog` → Review → `approve` (grace period with Undo) → executor.
  Never add an endpoint or MCP tool that runs an action without a human click.
- Bind to 127.0.0.1 only; keep the Host/Origin checks and the `X-MCC: 1` POST header.
- Each number exposed to the UI carries its source and a timestamp.
- A failing source sets its module to unavailable with a reason; never panic the loop.
- Keep the collector light: no new periodic process spawns in fast loops.
- User-facing text in both English and Indonesian (`tr!` in Rust, `web/js/i18n.js`).
- API ids stay English: levels `critical|watch|info|healthy`, risks `low|medium|high`.
- Don't use `npx`; use `make` targets.
- Commits: Conventional Commits, no AI attribution.
