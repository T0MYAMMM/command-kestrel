# AGENTS.md — Command Kestrel

Local dashboard for one machine: Windows, Windows + WSL2, Linux or macOS. Rust
daemon (`kestrel`), Windows metrics library (`kestrel-win`), Windows desktop widget
(`kestrel-desk`), SQLite history, static UI without a framework, read-only MCP server.

## Commands

| What | Command |
|---|---|
| One-time toolchain for Windows cross-builds (WSL/Linux, user space) | `make setup-tools` |
| Build (daemon; in WSL also `kestrel.exe` + `kestrel-desk.exe`) | `make build` (or `./kestrel build`) |
| Run the dashboard from the checkout | `./kestrel` → http://127.0.0.1:8765 |
| Lint + clippy + JS syntax + tests | `make check` |
| Tests only (Rust + `node --test scripts/tests/*.test.mjs` for the UI helpers) | `make test` |
| Format | `make fmt` |
| Windows binaries only | `make windows` |
| Clippy for another OS from Linux | `scripts/ci/cross-clippy.sh x86_64-pc-windows-gnu -p kestrel -p kestrel-win -p kestrel-desk`, `scripts/ci/cross-clippy.sh x86_64-apple-darwin -p kestrel` |
| MCP server (stdio, read-only) | `./kestrel mcp` |
| One collection round as JSON | `./kestrel check` |
| Start at login | `./kestrel autostart install` / `remove` / `status` |
| Print config location and example | `./kestrel config` |
| Desktop widget from WSL | `make desk`, `scripts/desk.sh install` / `restart` / `remove` |
| Idle overhead measurement (WSL, tab closed) | `scripts/measure-overhead.sh 600` |
| Cross-check numbers (WSL) | `scripts/verify.sh` |
| UI layout audit (paste in the console or `page.evaluate`) | `scripts/ui-audit.js` (rules in DESIGN.md §14) |

Test instance that does not touch the real one:
`KESTREL_CONFIG=/tmp/t.toml KESTREL_PLATFORM=linux cargo run -p kestrel -- serve` with
`[server] port = 8799` and `[paths] db = "/tmp/t.db"` in `/tmp/t.toml`.

## Layout

- `crates/kestrel/src/`
  - `platform.rs` mode detection (`wsl|windows|linux|macos`, `KESTREL_PLATFORM` override)
  - `host.rs` host backend: `Helper` (WSL → `kestrel.exe helper`), `Windows` (in-process `kestrel-win`), `Native` (`native.rs`, sysinfo)
  - `collector.rs` sampling loops and scheduled jobs; `procs.rs` process table (`/proc` or sysinfo)
  - `analysis.rs` storage map, memory split, alerts, health, briefing; `actions.rs` approval flow
  - `server.rs` HTTP API + embedded UI (`build.rs` embeds `web/`); `mcp.rs`; `db.rs` SQLite + migrations
  - `events.rs` activity-log messages: stored as key + values, rendered in the current language when read
  - `i18n.rs` language switch and the `tr!("en", "id")` macro; `autostart.rs`; `config.rs`
- `crates/win/` Windows metrics (PDH, NtQuerySystemInformation, registry, IOCTL battery/NVMe, folder scan, UAC launch); `Session::call` in-process, `run_stdio` for helper mode.
- `crates/desk/` `kestrel-desk.exe`: GDI panel owned by Progman, polls `GET /api/desk`, watchdog for WSL mode.
- `web/` static UI (`index.html`, `styles.css`, `js/*.js`, `js/i18n.js`), vendored font.
- `config/kestrel.toml` example config with every default (embedded; printed by `kestrel config`).
- `.github/workflows/` CI (Linux + cross clippy) and release (Linux, macOS, Windows on tags).

## Rules

- Read-only by default. Every state-changing action goes through
  `actions.rs::catalog` → Review → `approve` (grace period with Cancel) → executor.
  Never add an endpoint or MCP tool that runs an action without a human click.
- Bind to 127.0.0.1 only; keep the Host/Origin checks and the `X-Kestrel: 1` POST header.
- Each number exposed to the UI carries its source and a timestamp.
- A failing source sets its module to unavailable with a reason; never panic the loop.
- Keep the collector light: no new periodic process spawns in fast loops.
- User-facing text in both English and Indonesian (`tr!` in Rust, `web/js/i18n.js`).
- New log events go through `db.event_msg` with a key from `events::render`; platform names
  (system volume, distro, host) come from data, never literals (check with `KESTREL_PLATFORM=linux`).
- API ids stay English: levels `critical|watch|info|healthy`, risks `low|medium|high`.
- Don't use `npx`; use `make` targets.
- Commits: Conventional Commits, no AI attribution.
