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

At 390 px `truncated` also lists text cut with only a `title` or hover tooltip
behind it: those never open on touch, so wrap the text or give it an expand button.

- **By hand:** open a tab of a test instance, paste the file into the browser
  console and read the returned object; `kestrelAudit()` runs it again after you
  switch tabs or resize.
- **With Playwright:** pass the file's text to `page.evaluate(text)` (or the
  MCP `browser_evaluate` tool) once per tab. The page's CSP blocks injected
  `<script>` tags, so evaluate the text rather than adding a script tag.

Run it on every tab, with the Review dialog, the "How to do it" dialog, the
notifications panel and the palette open, at 1440, 1200, 1024 and 390 px, with
`KESTREL_PLATFORM=wsl` and `linux`, and in both languages. Every list should be
empty, `balanced` true and the numbers 0; the word lists are heuristics, so
read what they report before changing text. A hash-only URL change does not
reload the page: reload after editing `web/`.

## Pull requests

- Conventional Commits: `type(scope): summary`, imperative mood.
- One topic per pull request, with tests for new logic.
- Describe what you verified and on which platform.
