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
- User-facing text exists in English and Indonesian: `tr!("English text", "Teks Indonesia")`
  in Rust, and the dictionaries in `web/js/i18n.js` for the UI. The documentation
  (README, `docs/`, this file) is in English only for now.

## Development

You need a current stable Rust toolchain (no minimum version is declared) and
Node.js 18 or newer (UI tests and JS syntax check). In WSL, run `make setup-tools`
once for the Windows cross-build. Python with Playwright is needed only for
`scripts/screenshots.py`.

```bash
./kestrel        # build and run from the checkout (serves web/ from disk)
make check       # fmt, clippy -D warnings, JS syntax, tests: run before every push
```

Useful while testing:

- `KESTREL_PLATFORM=linux|wsl|windows|macos` forces a platform mode. The other
  variables are listed in the
  [guide](docs/guide.md#environment-variables).
- `KESTREL_CONFIG=/tmp/test.toml` with `[server] port = 8799` and `[paths] db = "/tmp/test.db"`
  keeps a test instance away from your real one.
- `kestrel check` prints one collection round as JSON.

Cross-checks from Linux: `scripts/ci/cross-clippy.sh x86_64-pc-windows-gnu -p kestrel -p kestrel-win -p kestrel-desk`
and `scripts/ci/cross-clippy.sh x86_64-apple-darwin -p kestrel` (needs zig: `make setup-tools`).

## UI changes: run the layout audit

`scripts/ui-audit.js` checks the layout rules in DESIGN.md section 14. It only
reads the page; it is a helper, not the judge: look at every screenshot too.

| Result | Rule | What it catches |
|---|---|---|
| `balanced`, `rows`, `worstGap` | R1 | a card or column ending far above its neighbours (stacked items in one grid column count as one column) |
| `blankBands` | R1 | a large empty rectangle inside one card or panel, e.g. a gauge far from its own labels |
| `blankBelow`, `scrollerBlank` | R4 | blank viewport or card space while a scroller still hides rows |
| `hiddenColumns` | R4 | table columns outside or cut by the visible scroll box (a wrapper with `data-keep="N"` only needs its first N columns in view) |
| `clippedCells` | R5 | table cell text cut without an ellipsis |
| `overlaps`, `chartOverlaps` | R5 | overlapping text; chart text (axis labels, values) crossed by a line, bar or dot |
| `truncated` | R5 | cut-off text with no title, tooltip or expand button |
| `orphans` | R5 | a number and its unit split over two lines ("36.8 / GiB") |
| `tabStrip` | R5 | a tab strip cut off with no scroll cue |
| `pageOverflow`, `cardOverflow` | R5 | horizontal overflow of the page or a card |
| `rawIds` | R3 | API and counter names, ACPI/registry names, GUIDs, paths (`C:\`, `\\server\`, `/mnt/`), `.sys`/`.vhdx` files, bare `.wslconfig`, `key=value`, alert ids, `vmmemWSL` (even in data tables), `x86_64`, lowercase mode ids ("wsl mode") |
| `langLeaks` | R5 | words of the other language; glossary terms, Indonesian loanwords (target, total, status, data, file…) and text in double quotes (another program's own label) are allowed |
| `heroGaps` | R1 | the top section: blank between panels stacked in one column, and blank bands above, inside or under a panel's content (a gauge floating in a stretched card) |
| `wideTables` | R5 | a table wider than its card at 621 px and up (it scrolls sideways); on a phone only a wrapper with `data-keep` may scroll |
| `duplicateAlerts` | | one alert shown in two rows of the notifications panel |
| `copy` | R5 | "C::", doubled punctuation ("..", "C:."), "1 processes" / "1 seconds" |
| `rawOutput` | R3 | tool or helper output on screen or in a tooltip: `exit 1:`, `ERROR:`, `<3>`, `accept4`, `vsock`, `timeout (`, `failed 110`, `os error 2`, "No such file or directory", `.exe:`; only a "Technical" disclosure (`details.tech-raw`), the Review dialog's command and user data (process table, folder lists) may hold it |
| `rounding` | R5 | one metric with two roundings on one page ("22% free" beside "21.6% free", "Battery health 90%" beside "90.3% health") |
| `statusMismatch` | | the selected tab's badge is warning or critical but no pill, row or bar on the page is; a notifications row whose look (open / closed) disagrees with its alert, or a closed row whose alert is still under Needs attention |
| `collectingTall` | R1 | a card that only says "Collecting data" or "Waiting for the first reading" but is much taller than that line (it should shrink and let its neighbour set the height) |

At 390 px `truncated` also lists text cut with only a `title` or hover tooltip
behind it: those never open on touch, so wrap the text or give it an expand button.

- **By hand:** open a tab of a test instance, paste the file into the browser
  console and read the returned object; `kestrelAudit()` runs it again after you
  switch tabs or resize.
- **With Playwright:** pass the file's text to `page.evaluate(text)` (or the
  MCP `browser_evaluate` tool) once per tab. The page's CSP blocks injected
  `<script>` tags, so evaluate the text rather than adding a script tag.

Error text: every tool, helper or system error goes through
`crates/kestrel/src/errors.rs` (`explain`), which returns a plain cause and one
action in both languages; the raw text travels as `technical` and is shown only
under the "Technical" disclosure. When you add a new failure, add its pattern
and a test there; `rawOutput` catches the ones that slip through.

Run it on every tab, with the Review dialog, the "How to do it" dialog, the
notifications panel and the palette open, at 1440, 1200, 1024 and 390 px, with
`KESTREL_PLATFORM=wsl` and `linux` (Linux also with a fresh, empty database in
its first minutes and again after about ten), and in both languages. Every list should be
empty, `balanced` true and the numbers 0; the word lists are heuristics, so
read what they report before changing text. A hash-only URL change does not
reload the page: reload after editing `web/`.

## Pull requests

- Conventional Commits: `type(scope): summary`, imperative mood.
- One topic per pull request, with tests for new logic.
- Describe what you verified and on which platform.
