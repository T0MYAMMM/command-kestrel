# Contributing

Thanks for helping. Bug reports, platform reports ("it shows X on my Mac") and
pull requests are all welcome.

## Before you start

- Open an issue first for larger changes, so we can agree on the approach.
- Keep the collector light: no new periodic process spawns in fast loops; an
  idle collector should stay well under 1% CPU and 80 MB RAM.
- Read-only by default. Every state-changing action goes through
  `crates/kestrel/src/actions.rs` (catalog → Review → approve with an Undo window →
  executor). Never add an endpoint or MCP tool that runs an action without a
  human click.
- Every number shown in the UI carries its source and a timestamp. A failing
  source marks its module unavailable with a reason; it must not crash the loop.
- User-facing text exists in English and Indonesian: `tr!("English", "Indonesia")`
  in Rust, and the dictionaries in `web/js/i18n.js` for the UI.

## Development

```bash
./kestrel            # build and run from the checkout (serves web/ from disk)
make check       # fmt, clippy -D warnings, JS syntax, tests: run before every push
```

Useful while testing:

- `KESTREL_PLATFORM=linux|wsl|windows|macos` forces a platform mode.
- `KESTREL_CONFIG=/tmp/test.toml` with `[server] port = 8799` and `[paths] db = "/tmp/test.db"`
  keeps a test instance away from your real one.
- `kestrel check` prints one collection round as JSON.

Cross-checks from Linux: `scripts/ci/cross-clippy.sh x86_64-pc-windows-gnu -p kestrel -p kestrel-win -p kestrel-desk`
and `scripts/ci/cross-clippy.sh x86_64-apple-darwin -p kestrel` (needs zig: `make setup-tools`).

## UI changes: run the layout audit

`scripts/ui-audit.js` checks the layout rules in DESIGN.md section 14 (balanced
rows, raw identifiers, long tables, overlaps, cut-off text, the other language).
It only reads the page.

- **By hand:** open a tab of a test instance, paste the file into the browser
  console and read the returned object; `kestrelAudit()` runs it again after you
  switch tabs or resize.
- **With Playwright:** pass the file's text to `page.evaluate(text)` (or the
  MCP `browser_evaluate` tool) once per tab.

Run it on every tab, with the Review dialog, the notifications panel and the
palette open, at 1440, 1024 and 390 px, with `KESTREL_PLATFORM=wsl` and `linux`,
and in both languages. Each result should show `balanced: true`, `blankBelow` 0
and empty `overlaps`, `truncated`, `cardOverflow`, `rawIds` and `langLeaks`
(the last two are heuristics: read what they report before changing text).
Note a hash-only URL change does not reload the page: reload after editing `web/`.

## Pull requests

- Conventional Commits: `type(scope): summary`, imperative mood.
- One topic per pull request, with tests for new logic.
- Describe what you verified and on which platform.
