# DESIGN.md: Command Kestrel

Design direction for the dashboard UI in `web/`. Sections 1 to 3 and the layout
rules in section 14 are **owner-approved direction** (decided by the repo owner
on 2026-11-30, after the antislop UI/UX review and the layout feedback round).
Sections 4 to 13 record the concrete decisions and tokens the UI uses today. Change this file in the same pull request as any UI
change that departs from it.

## 1. Product and screen job (owner-approved)

- A local dashboard for **one machine**, served by the `kestrel` daemon on
  `127.0.0.1`. No cloud, no telemetry, no LLM.
- **Users:** developers on a laptop, often in WSL (Windows host + Linux distro,
  Docker Desktop, VHDX disks).
- **Screen job:** answer the README's three questions in five seconds:
  1. Where is my storage actually going?
  2. What is using my memory?
  3. Is there anything I should act on today?
- Read-only by default. Every state change goes through Review, an explicit
  "Approve & run" inside the dialog, a grace period with Cancel, then the Log.

## 2. Design read and dials (owner-approved)

| Dial | Value | Meaning here |
|---|---|---|
| ENERGY | 1 | Calm. No hero banners, no decoration that carries no data. |
| RHYTHM | 2 | Mostly regular grid; the Command center hero is the one varied block. |
| MOTION | 1 | Motion only on a state change (dialog opens, toast arrives, live dot blinks once on fresh data). No loops, no count-ups, no reveal-on-load. All motion stops under `prefers-reduced-motion: reduce`. |

Character: a quiet instrument panel in sage, ivory and charcoal. Status colour is
the only loud thing on the screen, so a coral pill is noticed at once.

## 3. Palette (owner-approved: sage/ivory/charcoal, colour only for status)

Tokens live on `:root` in `web/styles.css`. Ratios are WCAG 2.x contrast,
computed from the hex values.

### Neutrals

| Token | Hex | Use |
|---|---|---|
| `--bg` | `#b9c2b1` | page behind the frame |
| `--frame` | `#c7cfbf` | the app frame; only `--ink` and `--ink-2` text on it |
| `--card` | `#fbfaf6` | cards, panels, controls |
| `--card-2` | `#f3f2ec` | inner blocks, tracks, state boxes |
| `--cream` / `--cream-line` | `#fbf1df` / `#f0dfbf` | the one leading approval |
| `--line` / `--line-strong` | `#e5e4dc` / `#d4d4c9` | borders, separators (decoration, not information) |
| `--ink` | `#23261f` | primary text, dark buttons |
| `--ink-2` | `#4a4e45` | secondary text, all text on `--frame` |
| `--ink-3` | `#646a5e` | muted text on card, card-2, cream (never on frame) |
| `--ink-4` | `#a6aa9f` | decoration only; never text on a light surface |

### Status

| Level | Mark (icon, bar, dot) | Text on tint | Tint / line | Meaning | Use for | Never for |
|---|---|---|---|---|---|---|
| critical | `--crit #c8553d` | `--crit-ink #a63e28` | `#f9e3dc` / `#eec2b5` | act now: data loss, disk full, battery about to die | alerts, failed runs, "stops WSL" | risk as decoration |
| watch (label "Warning" / "Perlu dicek") | `--warn #b07613` | `--warn-ink #8a5a06` | `#fbefd4` / `#efd8a3` | look soon | alerts, needs-admin, pending runs, a health bar below its aim | neutral facts |
| info | `--info #2c7a80` | `--info-ink #24666b` | `#dcecec` / `#b9d8d8` | a **finding**: something you could do (space to free, unused swap) | findings, focus ring | stopped, cancelled, off |
| healthy | `--ok #3e5c3a` | `--ok #3e5c3a` | `#e2eadc` / `#c3d3bb` | fine, done, resolved | resolved alerts, done runs, running distros | ordinary labels |
| neutral | (`--ink-2`) | `--ink-2` | `--card-2` / `--line-strong` | a plain state | stopped, off, cancelled, reverted, in use, system log rows ("Kestrel started"), a data source that is not answering ("Host storage unavailable"), a failure that needs nothing from you (missing optional tool, helper that recovers), closed alerts in the notifications | anything that needs attention |

Status is never colour alone: every pill has an icon and a label.

### Chart series (identity, not status)

| Token | Hex | On `--card` | Use |
|---|---|---|---|
| `--s1` | `#2f332c` | 12.33 | first series, used space |
| `--s2` | `#5d6956` | 5.55 | second series |
| `--s3` | `#868f80` | 3.21 | third series, outline of the remainder |
| `--s4` | `#e6e9e1` | n/a | the remainder (available, free); always drawn with a 1px `--s3` outline (3.21 against the card) |

### Measured contrast

| Pair | Ratio | Needs |
|---|---|---|
| `--ink` on `--card` | 14.69 | 4.5 |
| `--ink-2` on `--card` | 8.15 | 4.5 |
| `--ink-2` on `--card-2` | 7.59 | 4.5 |
| `--ink-3` on `--card` | 5.34 | 4.5 |
| `--ink-3` on `--card-2` | 4.97 | 4.5 |
| `--ink-3` on `--cream` | 4.98 | 4.5 |
| `--ink-3` on highlighted row `#fff7e8` | 5.24 | 4.5 |
| `--ink-2` on `--frame` (footer, greeting) | 5.31 | 4.5 |
| `--ink` on `--frame` | 9.58 | 4.5 |
| `--crit-ink` on `--crit-bg` | 5.10 | 4.5 |
| `--warn-ink` on `--warn-bg` | 5.19 | 4.5 |
| `--info-ink` on `--info-bg` | 5.41 | 4.5 |
| `--ok` on `--ok-bg` | 6.09 | 4.5 |
| white on `--crit-ink` (danger button) | 6.29 | 4.5 |
| `--card` on `--ink` (dark button, tooltips) | 14.69 | 4.5 |
| tooltip key `#c9ccc3` on `--ink` | 9.43 | 4.5 |
| white icon on `--crit` / `--warn` / `--info` / `--ok` | 4.35 / 3.86 / 5.00 / 7.51 | 3 (graphic) |
| `--crit` / `--warn` marks on `--card` | 4.17 / 3.69 | 3 (graphic) |
| focus ring `--info` on `--card` / on `--frame` | 4.78 / 3.12 | 3 (graphic) |

The old `--ink-3 #7b8074` (3.88 on card, 2.53 on frame), the old white-on-coral
danger button (4.35) and the old series `--s3 #c9d0c2` / `--s4` without outline
(1.51 / 1.18) failed these checks and were replaced.

### Dark theme

Same character at night: the sage, ivory and charcoal swap places. Surfaces are
charcoal with a green cast, text is ivory, and status keeps its four hues, lifted
so they read on a dark card. Colour still appears only for status. The light
theme is the default. Dark is there because the dashboard often stays open next
to a dark terminal or editor, and a bright frame there is glare, not information.

**Mechanism.** Light tokens sit on `:root`. The dark values are in two blocks
in `web/styles.css` that **must stay identical**:
`@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) }` and
`:root[data-theme="dark"]`. The header toggle (`#btn-theme`) cycles
system → light → dark. It saves `kestrel.theme` in localStorage, inside
try/catch, so an unreadable store falls back to the system setting.
`web/js/theme.js` sets `data-theme` before the stylesheet loads, so the page
never flashes the wrong theme. CSP blocks inline scripts, so it is an external
file. Charts, the hero and the brand mark only use `var(--…)`. Never add a hex
or rgba value in JS or in a rule; add a token to both themes instead.

| Token | Dark hex | Token | Dark hex |
|---|---|---|---|
| `--bg` | `#121510` | `--ink` | `#ecebe3` |
| `--frame` | `#191d17` | `--ink-2` | `#c5c8bc` |
| `--card` | `#21251e` | `--ink-3` | `#a0a596` |
| `--card-2` | `#282d25` | `--ink-4` | `#5f6559` (decoration only) |
| `--cream` / `--cream-line` | `#2c2820` / `#4a4130` | `--line` / `--line-strong` | `#31362e` / `#42483e` |
| `--crit` / `--crit-ink` | `#e2785f` / `#f2a48f` | `--crit-bg` / `--crit-line` | `#3b231d` / `#63382c` |
| `--warn` / `--warn-ink` | `#d09a3c` / `#ebbf6f` | `--warn-bg` / `--warn-line` | `#33291a` / `#5b4624` |
| `--info` / `--info-ink` | `#4fa9ae` / `#8ccdd0` | `--info-bg` / `--info-line` | `#182f30` / `#2b5051` |
| `--ok` | `#8fb986` | `--ok-bg` / `--ok-line` | `#1f2d1d` / `#36502f` |
| `--s1` / `--s2` | `#e3e6dc` / `#a9b2a0` | `--s3` / `--s4` | `#7d8775` / `#353b31` |
| `--on-status` (text or icon on a status fill) | `#121510` | `--row-hl` / `--thumb-top` | `#2e2a1f` / `#3a3222` |
| `--pop-bg` / `--pop-ink` / `--pop-ink-2` (tooltips, toast) | `#3a4036` / `#f2f1ea` / `#c4c7bb` | `--code-bg` / `--code-ink` | `#10120e` / `#e9eadf` |

Role tokens added for both themes so that no rule hardcodes a colour:
- `--scrim`, `--ink-hover`, `--on-status`, `--pop-*`, `--code-*`, `--row-hl`, `--thumb-top`
- `--brand-perch`, `--callout-*`
- the storage shades `--sh2…--sh9`
- the hero gradient `--hero-1…3`, the iso block faces `--iso-*`, and `--pin-ring`

Their light values match the earlier hardcoded ones, so the light theme looks
the same as before.

Measured contrast (dark):

| Pair | Ratio | Needs |
|---|---|---|
| `--ink` / `--ink-2` / `--ink-3` on `--card` | 13.03 / 9.17 / 6.17 | 4.5 |
| `--ink-3` on `--card-2` / `--cream` / `--row-hl` / `--frame` | 5.57 / 5.81 / 5.67 / 6.76 | 4.5 |
| `--ink-2` on `--frame` | 10.05 | 4.5 |
| `--crit-ink` / `--warn-ink` / `--info-ink` on their tint | 7.26 / 8.29 / 7.90 | 4.5 |
| `--ok` on `--ok-bg` | 6.51 | 4.5 |
| `--pop-ink` / `--pop-ink-2` on `--pop-bg` | 9.43 / 6.22 | 4.5 |
| `--on-status` on `--crit-ink` (danger button) | 9.19 | 4.5 |
| `--code-ink` on `--code-bg` | 15.52 | 4.5 |
| `--crit` / `--warn` / `--info` / `--ok` marks on `--card` | 5.26 / 6.21 / 5.65 / 7.01 | 3 (graphic) |
| `--on-status` icon on `--crit` / `--warn` / `--info` / `--ok` | 6.21 / 7.34 / 6.68 / 8.29 | 3 (graphic) |
| `--s1` / `--s2` / `--s3` on `--card` | 12.33 / 7.09 / 4.15 | 3 (graphic) |
| focus ring `--info` on `--card` / on `--frame` | 5.65 / 6.20 | 3 (graphic) |

## 4. Typography

- **Plus Jakarta Sans** (variable, self-hosted in `web/fonts/`, no CDN). Chosen
  for its open, friendly forms and good tabular figures (`tnum`), which keep
  columns of numbers aligned; it reads warmer than the usual system UI fonts
  without looking decorative.
- Scale: page title 34px/300 (28px under 620px); big numerals 40px/250 with a
  14px unit; gauge numeral 34px/250; card title 17px/500; body 14px; small 12px.
  Thin large numerals and small units make the number the first thing read.
- **Minimum text size 12px.** No 9 to 11px labels.
- No uppercase labels with wide tracking.
- Monospace (`ui-monospace`, Cascadia Mono, Consolas) only for paths, commands,
  PIDs and config keys, at 12px. Commands appear in full only in the Review dialog.

## 5. Shape and elevation

| Element | Radius |
|---|---|
| app frame | 28px (`--r-frame`) |
| cards, hero frame, dialog | 22px (`--r-card`) |
| inner blocks (hero panels, approvals, popovers) | 16px (`--r-inner`) |
| buttons, inputs, select, segmented controls, icon buttons | 10px (`--r-ctl`) |
| tags, chips | 6 to 8px |
| **pills (999px): tabs, status pills, count badges, live chip only** | `--r-pill` |

- Elevation: cards are **flat** with a 1px `--line` border. Shadow (`--shadow-pop`)
  only for things that float above the page: notifications popover, source
  tooltip, chart tooltip, dialog, toast.
- Glass (`backdrop-filter`): **once**, on the hero callouts, because they float
  over the 3D drawing and must stay readable over its edges. Nowhere else (no
  glass panels, no blurred dialog backdrop).
- The hero keeps a soft radial gradient as the "floor" under the isometric
  model; it is the only gradient.

## 6. Components

- **Card:** title (h2/h3) that is also the link to the tab with the details;
  optional (i) button; optional sub text on the right. No arrow buttons.
- **(i) button:** a real `<button>`. Hover, focus or press shows a tooltip that
  leads with a plain sentence (the card note), then every source of the card
  under a **"Technical" disclosure** (label of the number: API). The disclosure
  is open when the tooltip was opened by keyboard or click (click pins the
  tooltip so it can be expanded), closed on hover. Escape hides it. Text is
  never cut. Numbers carry `data-label` when their text alone is not a name.
- **Source tooltip:** hovering any number with a dotted underline shows when it
  was measured, then "Technical: <API>". An optional `data-note` adds a plain
  sentence first.
- **Badges on tabs:** say what they count in `title` and screen-reader text
  ("3 alerts to look at", "6 suggested fixes", "1 flagged process").
- **Status pill:** icon + label, level class `critical|watch|info|healthy|neutral`.
  The pill's level must match its text: a pill that says "43% charged" takes the
  battery-charge level, not battery health.
- **Buttons:** primary = dark (`.btn.dark`), secondary = outlined (`.btn`),
  danger = `--crit-ink` with white text. Labels say the action ("Review",
  "Scan", "Run", "Undo"). One primary per card.
- **Fix count:** one number from the daemon (`fix_counts`: ready, by hand,
  held, total = ready + by hand). The tab badge shows `total`, the Command
  center says "6 ready · 1 by hand · about 75 GiB to free on C:" and its link
  says how many of `total` it does not show ("2 more in Suggested fixes").
- **Fix icons:** one per kind (disk file, auto-shrink, Docker, WSL settings,
  hibernation, pagefile, package caches, deleting files); a size is said once
  per row (on the meta line), never again in the summary.
- **Fix row ("Suggested fixes"), one structure everywhere** (Command center,
  Suggested fixes tab, the WSL settings card): icon | title with its chips
  ("Frees the most", "Stops WSL", "Needs admin (UAC)" (the Review dialog's own
  words) for every fix that needs admin rights, manual ones included, "you do this by hand") on the same line, optional summary, **one meta line** "estimate · risk · can / cannot
  be undone", the plan's own `warning` | **one button on the right, centred on
  the row** (full width under 620px). The highlighted (largest) fix only changes
  the tint and takes the one dark button; it has no separate facts grid.
  "Approve & run" exists only in the dialog. "Frees the most" appears only when
  it is true (largest `est_bytes` among two or more sized plans), on the
  Command center and the Suggested fixes tab alike. The meta line starts with
  a capital letter. Other fix-shaped items (the package-cache clean-up on
  Storage) use this same row, not a loose Review button. Plain title
  first; file names and config keys (`hiberfil.sys`, `autoMemoryReclaim`) are
  not in titles or summaries, they are in the Review dialog's command.
- **Manual plans** (`manual: true`, e.g. the pagefile): button "How to do it";
  the dialog shows "Steps" instead of "Exact command" and has no Approve
  button, countdown or UAC text, only Close.
- **Cancel vs undo:** "Cancel" stops a run during the countdown (toast button,
  pending rows); "Undo" reverts a finished run that kept a backup.
- **Table:** always inside `.table-wrap` (horizontal scroller); long cells
  truncate with a `title`. Sortable headers are buttons with `aria-sort`.
  Long tables follow R4 (section 14). The column with the long text takes the
  spare width (`td.grow`), so text is not cut while space is left over; long
  headers over short numbers wrap (`.wrap-head`). **Under 620 px tables are
  stacked rows** (`table.t.stackable`): line 1 name + value or pill
  (`s-main`, `s-val`), line 2 the details (`s-meta` with `data-k` labels,
  `s-detail`), a button full width (`s-act`); empty cells are left out. Only
  the Processes table scrolls sideways on a phone, with Name, CPU and Memory in
  view (`data-keep="3"`). Top processes show App (process count under it) and
  the one value the table is sorted by, plus a remainder row ("Rest of the
  memory in use", "Rest of the Windows total") whose tooltip says it is the
  total minus the listed apps (on Windows also turbo-boost scaling). Process
  names drop ".exe" in any case. Under 620 px cut text wraps (a title never
  opens on touch); a process command and a Log detail open on tap. The
  Processes table never gets wider than its card at 621 px and up: the command
  column takes the leftover width with an ellipsis.
- **Tab strip:** at 1100 px and below the seven tabs get a row of their own
  (a fixed breakpoint, never a measured width, so a new badge cannot make the
  header jump); from 1101 to 1240 px the wordmark and the Search label are
  hidden so the tabs fit beside the brand. The language, Search and bell
  controls always sit at the right edge (`margin-left: auto`). When the tabs
  still do not fit (phones) the strip scrolls with an edge fade and a chevron
  button on the side that has more tabs.
- **Counts:** English singular and plural forms (`t()` uses a `<key>.one`
  text when the count is 1; `tr_n!` in Rust): "1 process", "1 second". A name
  that ends in a colon ("C:") never ends a sentence or precedes another colon.
- **Numbers and units** never split over two lines (no-break space in sizes,
  °C, durations); `text-wrap: pretty` keeps one-word last lines away.
- **Chart:** title states the question with its range ("Free space on C:,
  24 hours"); a series needs two readings, so a chart with fewer shows the
  "Collecting data" state instead of a lone dot on the axis (the free-space
  trend waits for 6 hours, like its projection); the x axis is the selected
  range ending now: its ends are labelled, not the first and last reading
  (start with its date when that is not today, e.g. "29 Nov 23:40", the end
  "now"); times are HH:MM in every language; y axis from zero with rounded ticks (0/25/50/75/100 %, whole GiB
  steps, 20 °C steps); `role="img"` with the title and latest values as its
  name; column charts print each value when there are 10 columns or fewer.
  With several series each has its own stroke, not only its own grey: the
  first solid, the second dashed, the third a light area with a thin line; the
  legend draws the same strokes and ends each entry with its latest value.
  A history card that is still collecting is one line tall ("Collecting data
  (12 min so far)…"); beside a taller card it stacks with the next card
  (Memory: the host card; Hardware: disk health and temperature) so no card is
  a tall box with one sentence in it.
  Y-axis labels sit in a gutter left of the plot (measured per chart), so no
  line or dot crosses them; axis text is 12 px. The daily-change chart waits
  for two days of changes ("Needs at least two days of history").
  Process sparklines share one scale per column (CPU 0 to 100 %, RSS up to the
  column maximum).
- **Review dialog:** native `<dialog>` + `showModal()`: background inert,
  Escape closes, focus returns to the button that opened it. Shows flags, the
  exact command, the full script, UAC warning, the "I understand" checkbox for
  `wsl --shutdown`, and the grace period from the daemon config.
- **Countdown toast:** dark, bottom centre, one "Cancel" button. The countdown
  number is `aria-hidden`; screen readers hear "Starts in 6 seconds. Press
  Cancel to stop it." once.
- **Notifications:** only warning and critical events; the dot is coral when an
  unread critical exists, amber otherwise (closed alerts never light it).
  Entries are past events with their time; while the alert is still open and
  says something else, a "Now: …" line shows the live text. A closed alert
  (resolved, or a failed job that later worked) is listed after the open ones,
  with a grey mark, a quieter title and "Resolved at HH:MM (3 h ago)"; the
  daemon sends `open` and `resolved_ts` per row (open = raised now or not yet
  resolved). "● = new since you last looked" explains the dots; the
  baseline stays fixed while the panel is open. Each item is a button that
  opens its tab; "Open the log" for the rest. **One row per alert id** across
  the whole panel (older rows without an id take the id of a row with the
  same title shape): the latest text and level plus "×4 since 19:02". The
  daemon sends warning and critical rows as `notices`, so resolved and system
  rows never push them out of view.
- **Errors:** every tool, helper or system error (docker.exe, wsl.exe, smartctl,
  powershell.exe, helper timeouts, SQLite…) goes through one mapper
  (`errors.rs::explain`): a plain cause and one action in both languages
  ("Docker Desktop did not answer." + "Start Docker Desktop…, then press Check
  Docker usage."). The raw text is sent as `technical` and shown only under a
  closed "Technical" disclosure (Log, fix history, state boxes) or the source
  tooltip's "Technical" line, never as the visible line, a `title` or a toast.
  A missing optional tool or a passing hiccup is info (shown neutral), not a
  warning; unknown errors say "Kestrel does not recognise this error" and are a
  warning. A failed check shows the failure on its own card ("Disk health needs
  smartmontools…" + the install command for the platform), never "waiting for
  the first reading", and the same few words in Scheduled checks.
- **CPU unit:** every CPU figure is the share of the whole machine (all cores
  together, like Task Manager): the CPU card, Memory → Top processes and the
  Processes table (the daemon's per-process value, % of one core as `ps`
  reports it, is divided by `ncpu`). The Processes scope line says so; CPU
  column headers carry it as a tooltip.
- **Health bars:** the label on its own line, then "17.1% free · aim for
  20%+", then the bar: the same shape for every bar in both languages. They have their own
  hero panel ("Health"); a card pill about the same number agrees with its bar
  (the Windows memory card says "Below the 25% aim", not "Healthy"). Level from the alert
  thresholds; a bar that is fine by its alert but below its aim is amber and
  says "below the 20% aim" (so does the card pill about the same number, e.g.
  "84.8 GiB free" on Storage). In a stretched hero panel the bars keep a steady
  rhythm (spare room shared in small steps), never spread far apart. Free and
  health percentages use one decimal everywhere (bars, gauge caption, drawing,
  alert titles).
- **Briefing:** storage line, memory line, then **one "Do first: …" step** for
  the worst alert (from `briefing.next`), shown as a tinted link to the tab
  where it is done. The (i) says it is made by fixed rules, no AI.
- **Footer:** "Kestrel uses N RAM · updates every N s · local only, no
  telemetry"; process details (RSS, CPU, helper) only in its tooltip.
- **Expandable cells:** long log details are buttons that open to the full text.
- **Command palette:** Ctrl+K; combobox input + listbox with
  `aria-activedescendant`, arrow keys and Enter.

## 7. Isometric hero

- Shows **storage consumers only**: the system volume is the slab; each consumer
  (host OS files, each WSL distro, Docker, swap/pagefile) is a block whose
  footprint area is proportional to its bytes. Free space is the dotted strip.
  A translucent cap with a teal dashed outline marks space that can be freed
  (VHDX size minus real use): a finding, so teal, never amber (amber is a warning).
- Pins are static and coloured by the level of that consumer's alerts. No pulse.
- Callouts (wide screens): one per pin, name + size; consumers under 2.5 % of the
  volume get no pin. Callouts are buttons that open Storage. The slab's pin is
  named for what it marks: "Free space on C:" with "84.8 GiB (17.9%)".
- **Under 620px:** callouts are hidden, pins show numbers, and a numbered legend
  list under the drawing carries the names and sizes (44px rows).
- No other illustrations anywhere (the old category-card drawings were removed).

## 8. Layout per tab

Rule: **one focal point per tab**, and **a figure appears once per screen**
(the rule-based briefing may restate it in words, and the health bars restate
it against a target).

- **Command center:** hero (left: "Today on this machine" briefing with its
  "Do first" step, one "Needs attention" list of all alerts worst first, "Made
  by fixed rules … no AI"; centre: storage drawing; right: "Memory in use"
  gauge whose legend (a name … value list) matches its segments and whose
  caption is the one place that says "N free of M (x%)". The gauge fills only
  what is in use: with WSL the segments are Windows, WSL in use and "Held by
  WSL, unused"; without WSL only "In use" (total − available), and the file
  cache is listed as "Cache (part of free)" with the free swatch, never drawn
  as used; swap in use is a legend row when the machine has swap. "Free" is the
  same number (available) on the gauge, the Health bar, the host card and the
  Memory tab. The "Health" panel goes under the gauge or under the briefing,
  whichever keeps the side columns level (from 980 to 1240 px: under the
  briefing with the gauge on a full row below, when that leaves less blank).
  Above 1240 px a third choice exists for a short briefing beside a tall gauge
  (Linux, no alerts): Health as a wide row under the briefing and the drawing,
  its bars side by side, the gauge spanning the right column. The page picks
  whichever leaves the least blank in the side columns (the drawing stretches
  to any height); the briefing is measured by its content, so the choice
  does not flip on the next refresh. With no alerts, "Needs attention" is one
  quiet line ("Everything is below its threshold."), not a second box under the
  briefing's own "Nothing needs action today". The gauge, its 0 / total scale and its caption are one block. From
  1240 px down the gauge and Health sit under the drawing (gauge | legend side
  by side), under 980 px everything stacks with the briefing first) → Suggested fixes (wide, the top fix plus
  up to four more) beside a column of "Free space on C:, range" trend +
  Scheduled checks (tile = next run date; "Not run yet" / "next run in …"; the
  hourly roll-up is "Tidy history (automatic)" with no Run button; the tile
  is a calendar date, month over day) → Recent activity (alerts, fixes and
  scans; system rows such as "Kestrel started" and "Resolved" rows stay in the
  Log, from the daemon's `activity` list; repeats of one alert fold into one
  row with "×3 since 19:35", like the notifications). When the fixes are much shorter than that column, Recent activity
  moves under the fixes with as many rows as fit (3 to 8); with only a few
  events (a new install) Scheduled checks go under the fixes and Recent
  activity under the trend, or Recent activity takes a full row: the page picks
  whichever leaves the least blank, once the trend chart has its height, and
  keeps it unless another arrangement is clearly better. Done scans and fixes
  are healthy rows; the "Suggested fixes" footnote shows only when there are
  fixes. The trend card says "Collecting data" once (with minutes under an
  hour), not a second line above it. "What fills C:" is not repeated here: the drawing already shows it.
  Under 980px the briefing comes first.
- **Storage:** "What fills C:" is the focal point: physical-disk line, then the
  system volume as **one stacked bar** with the same segments as the consumer
  list under it, then "Other drives" (network and other volumes, never inside
  the system volume) → WSL disks table ("Disk file on C:", "Real data", "Max
  size Linux sees", "Auto-shrink") → free-space trend and daily change beside
  a column of Docker + system files & swap (Storage Cleaner only when
  configured; with fewer than two of those cards, each takes a full row) →
  folder scans side by side (when the scanned volume moved by more than
  5 GiB since the scan, the card says "Free space on C: shrank by 75 GiB since
  this scan … Press Scan to measure again"; the daemon stores the figure at
  scan time and sends `drift_bytes`; the Unix scan says in words why df counts
  more: folders it cannot read, file-system overhead, deleted files held open;
  categories by key; largest folders as an indented
  tree; caches indented under their total), their lists scrolling inside and
  growing to the taller card. A folder card with the row to itself splits into
  two columns (stats and caches | largest folders). The WSL disks table keeps
  each disk file's path in the name's tooltip; the system-files table is name
  (with a state pill where there is one) | size, and the "Paging and
  hibernation files" category uses the same live sizes. System files are named in words ("Paging file
  (pagefile)", "Hibernation file"); the path is in the tooltip.
- **Memory:** "Who is using memory" gauge + segment bar beside the memory
  history (the chart takes the gauge card's height) → host + WSL-inside cards
  (without WSL the host card pairs with CPU) → "WSL settings (.wslconfig)" +
  CPU (numbers in a column beside the per-core bars, which take the card's
  height; "over 90% busy" key when a bar is amber) →
  CPU history (full width) → top processes. The settings card lists plain names
  ("Memory limit", "Return idle memory"); the key, section and file path are in
  the source tooltip; a key that is not set shows the value measured inside
  WSL ("not set: WSL default (4.0 GiB here)"). Stat grids pick a column count
  that leaves no half-empty row. `vmmemWSL` reads "WSL virtual machine".
- **Memory:** plain labels with the technical term second ("Promised to apps
  (commit)", "Linux file cache", "Room left under WSL's limit"); `.wslconfig`
  shows the WSL default worked out for this machine; CPU temperature lives on
  Hardware only.
- **Processes:** a scope line ("Linux processes inside Ubuntu (WSL)…" or
  "Processes on this machine"), one dense table with search, per-process /
  per-app toggle, "Only flagged" toggle (pressed state, empty state that
  explains flags; flags in words with their meaning as a tooltip, e.g. "finished,
  not cleaned up (zombie)"); Name, CPU, Memory first; the Flags column only when
  something is flagged; sortable columns; shared-scale sparklines. The distro
  picker shows only with two or more running distros.
- **Hardware** (tab id `battery`): battery card (health numeral, charge pill,
  chemistry in words) → "Battery over time" with two titled charts → disk
  health (each number with a one-line so-what, sizes in TiB) → temperature
  ("CPU area", normal/warm/hot).
- **Suggested fixes** (tab id `actions`): fixes (each with one Review or "How
  to do it" button) → fix history (Cancel / Undo column).
- **Log:** type filter (All, Alerts, Fixes, Scans, System) + time filter
  (15 min, 1 h, 6 h, 24 h, 7 days, 30 days, All time, Custom with From/To
  `datetime-local` inputs and Apply; From after To shows an inline error) →
  events table filling the viewport (R4) → pager "1–50 of 312" with Previous /
  Next. Filtering and paging happen in the daemon: `GET /api/events?kind=&from=&to=&offset=&limit=`
  returns `events` and `total`. Rows stored before message keys are read again
  in the current language when their wording is known (`events::legacy`).
- The time-range select shows only on tabs with history charts (Command
  center, Storage, Memory, Hardware).

## 9. States

Format: **cause + one action**.

| State | English | Indonesian |
|---|---|---|
| Loading | Static skeleton shaped like the tab + "Loading {tab}…" for screen readers | "Memuat {tab}…" |
| Cannot reach daemon (10 s without an answer) | "Cannot reach kestrel at {host}." + "Start kestrel (./kestrel in the checkout, or kestrel serve) and reload this page." + Reload button; live chip "Cannot reach kestrel" | "kestrel di {host} tidak terjangkau." + "Jalankan kestrel (./kestrel di folder sumber, atau kestrel serve) lalu muat ulang halaman ini." |
| Data went stale | live chip "No update since {time}" | "Tidak ada pembaruan sejak {time}" |
| Module failed | the mapped cause as the headline + its one action ("Disk health needs smartmontools, which is not installed." / "Install it with: …"); unknown causes: "{what} is not available." + "Kestrel does not recognise this error…"; the raw text under "Technical" | "Kesehatan disk butuh smartmontools, yang belum terpasang." / "Pasang dengan: …"; "{what} tidak tersedia." + alasan |
| Not collected yet | "Waiting for the first reading of {what}." + "It shows up after the next collection round." | "Menunggu pembacaan pertama {what}." + "Muncul setelah putaran pengumpulan berikutnya." |
| Docker off | "Docker Desktop is off. Start it to see image and volume use." | "Docker Desktop mati. Nyalakan untuk melihat pemakaian image dan volume." |
| Docker on, not checked | "Not checked yet. Press Check Docker usage." | "Belum dicek. Tekan Cek pemakaian Docker." |
| Folder scan never ran | "A folder scan is expensive, so it only runs on request or once a day. Press Scan to start." | "Pemindaian folder itu berat, … Tekan Pindai untuk mulai." |
| Empty log filter | "No events match this filter." | "Tidak ada kejadian untuk filter ini." |
| Nothing to act on | "Nothing needs action" + "Everything is below its threshold." | "Tidak ada yang perlu ditindak" + "Semua sinyal di bawah ambang." |
| Needs admin | "Needs admin rights." (disk health) / UAC note in Review | "Butuh hak admin." |
| Unsupported | "Not supported by this device" | "Tidak didukung oleh perangkat ini" |
| Chart without two readings | "Collecting data. The chart appears after a few readings." | "Mengumpulkan data. Grafik muncul setelah beberapa pembacaan." |
| Free-space trend under 6 h | "Collecting data. The trend and 'full in N days' appear after 6 hours." | "Mengumpulkan data. Tren dan 'penuh dalam N hari' muncul setelah 6 jam." |
| Nothing flagged | "Nothing flagged." + what flags mean | "Tidak ada yang ditandai." + arti tanda |
| Manual step | "You do this yourself in Windows settings; Kestrel does not change the pagefile." | "Langkah ini Anda lakukan sendiri di pengaturan Windows; Kestrel tidak mengubah pagefile." |

## 10. Language and glossary

- English: plain and concise. Indonesian: **fully translated**; no English UI
  words except product names (Docker Desktop, Storage Cleaner, Recycle Bin,
  Task Manager, VS Code) and technical identifiers (VHDX, WSL, swap, cache,
  commit, pagefile, working set, RSS, PID, SMART, NVMe, distro, sparse, df,
  `wsl --shutdown`, `.wslconfig`).
- Estimates: "about" / "sekitar" / "~", **never "±"**.
- Missing value: "n/a" / "t/a" (muted), **never an em dash**. No em dash in any UI text.
- Numbers and dates follow the language locale (en-GB, id-ID); sizes in binary
  units (GiB, MiB).
- Text written by the daemon (alerts, briefing, plans) comes translated from
  `tr!("en", "id")`. **Events are stored as a message key plus values**
  (`events.rs`) and rendered in the current language when read; titles that
  are already text (alerts, plans) are stored in both languages. Rows from
  before keys existed keep their stored text.
- Texts that name the platform (system volume, distro, host OS) take the name
  from data (`system_volume_name`, `distro`, `platform`), never a literal
  "C:", "Ubuntu" or "Windows"; check every change with
  `KESTREL_PLATFORM=linux` too.
- Plain words first, technical term second, in brackets: "Shrink Ubuntu's disk
  file (compact VHDX)", "Promised to apps (commit)".
- Labels of another program (Windows' "Advanced", "Custom size") stay as that
  program shows them, in double quotes, with a note in Indonesian that they are
  Windows' own labels.
- A volume without a letter is named in words: "the system disk (/)", "System
  disk (/)" at the start of a title; mode ids are words too ("WSL mode").

### Locked glossary

| English | Indonesian |
|---|---|
| Command center | Pusat kendali |
| Storage | Penyimpanan |
| Memory | Memori |
| Processes | Proses |
| Hardware (tab; was Battery) | Perangkat keras |
| Battery | Baterai |
| Suggested fixes (tab, card, everything that was "actions") | Saran perbaikan |
| Fix (event kind, history) | Perbaikan |
| Log | Catatan |
| Review | Tinjau |
| Approve & run | Setujui & jalankan |
| Undo (revert a finished run) | Kembalikan |
| Can / cannot be undone | Bisa / tidak bisa dikembalikan |
| Cancel (stop a run during the countdown) | Batalkan |
| Close (close the dialog without running) | Tutup |
| Scan | Pindai |
| Search | Cari |
| Alert (event type, Log filter) | Sinyal ("Peringatan" reads as "warning", which info rows are not) |
| Critical / Warning (id `watch`) / Info / Healthy / Neutral | Kritis / Perlu dicek / Info / Sehat / Netral |
| Space you can free / can be freed | Ruang yang bisa dibebaskan / bisa dibebaskan |
| Compact (a VHDX) | Padatkan / pemadatan |
| Free / Available / In use | Bebas / Tersedia / Terpakai |
| Real use / real data | Pemakaian nyata / data nyata |
| Disk file (a VHDX) | File disk |
| Shrink (a disk file) | Perkecil |
| Promised to apps (commit) | Dijanjikan ke aplikasi (commit) |
| Linux file cache (buff/cache) | Cache file Linux |
| RAM only this app uses (private working set) | RAM khusus aplikasi |
| Auto-shrink (sparse VHD) | Mengecil otomatis |
| Do first | Lakukan dulu |
| Technical (tooltip disclosure) | Teknis |
| Today on this machine | Ringkasan hari ini |
| Scheduled checks | Pemeriksaan terjadwal |
| Live | Terkini |
| Collector / Helper | Pengumpul / Proses bantu |
| Resolved | Teratasi |
| File (never "berkas") | File |
| Package manager | Pengelola paket |
| Memory page | Halaman memori |
| When WSL stops (not "shutdown") | Saat WSL dimatikan |

## 11. Responsive

- Breakpoints: **1240px** (hero gauge moves under the briefing and drawing),
  **980px** (single column, frame loses its margin, tabs get their own row),
  **620px** (hero legend mode, full-width buttons in approvals, 44px controls,
  search shows icon only).
- No horizontal page overflow at any width (verified at 1440px and 390px on
  every tab: `scrollWidth <= clientWidth`). Wide content scrolls inside its
  own container (tab strip, `.table-wrap`).
- The active tab scrolls into view (`scrollIntoView({inline: "center"})`).
- Tap targets: 44px minimum under 620px (tabs, buttons, segmented controls,
  language toggle, legend rows; the (i) button has a 42px hit area).

## 12. Accessibility

- WCAG AA contrast for all text (section 3); 3:1 for marks and outlines.
  Both themes are measured (section 3, "Dark theme").
- Theme toggle: an icon button with an `aria-label` that names the current mode and
  the next one ("Theme: dark. Switch to same as the system"), translated.
- Landmarks: `header`, `nav`, `main`, `footer`; one `h1` (the tab title, also
  in `<title>`); `lang` follows the language switch.
- Tabs: ARIA tab pattern, `aria-controls` / `aria-labelledby` to `role="tabpanel"`,
  roving `tabindex`, Left/Right/Home/End.
- Dialogs: native `<dialog>` + `showModal()`; Escape closes; focus returns to the
  trigger. Popovers close with Escape and return focus to their button.
- Keyboard focus survives the 3-second re-render (the focused control is found
  again by id or data attribute).
- Tooltips: keyboard-openable through (i) buttons; dismissible with Escape.
- Status always icon + label; level announced as text for screen readers.
- `:focus-visible` ring 2px `--info`; never removed.
- `prefers-reduced-motion: reduce` stops all animation and transition.
- Live updates are polite and rare (toast region); the countdown does not
  re-announce every second.

## 13. Decision rationale

- **Colour only for status:** a calm neutral screen makes the one coral or amber
  item the first thing seen; that is the five-second answer to question 3.
- **Teal means "finding", not "neutral":** stopped/off/cancelled are neutral grey
  so teal keeps one meaning: something you could do.
- **Flat cards, shadow only for floating layers:** elevation then means "above
  the page" and nothing else.
- **Pills only for tabs and status:** a rounded capsule then signals state;
  controls use 10px so they read as controls.
- **Jakarta with tabular figures:** numbers align in columns and big thin numerals
  stay legible.
- **Isometric storage hero kept, everything else illustration-free:** the drawing
  is data (area = bytes, cap = space to free); decorative drawings were not.
- **Command center built around the three questions:** briefing + needs-attention
  (act today), drawing (storage), gauge (memory), then approvals, then the trend.
  The category-card row and the alerts KPI repeated tabs and numbers and were removed.
- **One Review button per plan:** the button does what it says; approval happens
  only where the exact command is shown.
- **Motion only on state change:** a monitor that pulses forever trains people to
  ignore it; one blink on fresh data says "live" honestly.
- **Rounded axes from zero:** a flat line must look flat; data-driven min/max made
  0.2 % changes look dramatic.
- **"about" instead of "±":** "±" reads as a measurement error band, which these
  estimates are not.
- **Balanced rows over fixed grids:** a card that ends 200 px above its
  neighbour reads as missing data. Rows pair cards of similar size, stack short
  cards beside a tall one, and let charts and lists take the height that is
  there; nothing is padded with decoration.

## 14. Layout rules (owner-approved, 2026-11-30)

Checked on every tab, the Review and "How to do it" dialogs, the
notifications panel and the command palette, at 1440, 1200, 1024 and 390 px,
in WSL mode and with `KESTREL_PLATFORM=linux`, in English and Indonesian.
`scripts/ui-audit.js` measures R1, R3, R4 and R5 (see CONTRIBUTING.md), and
every screenshot is also looked at by eye.

- **R1 balanced rows.** In any row no card ends more than about 120 px (or 25 %
  of the row) above its neighbours, and no column ends far above the column
  next to it. Tools: pair cards of similar size; stack two short cards
  (`.stack`) beside a tall one, its last card taking the rest of the height;
  give a lone card the full row; let lists (`.grow-scroll` in a `.fill-col`
  card) and charts take the available height. Never pad with decoration.
- **R2 consistent components.** The same kind of item has the same structure
  and button placement everywhere: fix rows (section 6), alert rows, stat
  cards, table cards.
- **R3 no raw identifiers or tool output as labels.** Error text from tools
  and helpers ("docker.exe exit 1: <3>WSL … accept4 failed 110", "helper
  timeout (slow)") is never visible text or a `title`: the error mapper's plain
  cause and action are, the raw text sits under "Technical". API names, ACPI and registry names,
  GUIDs, file paths, config keys, alert ids and process-internal names
  (`\_TZ.THM0`, `vmmemWSL`, `% Processor Utility`, `autoMemoryReclaim`,
  `C:\pagefile.sys`, `docker_data.vhdx`, `{GUID}`, `x86_64`, `mem-low`)
  are never the visible label of anything. They go into the source tooltip's
  "Technical" line. Allowed as text: the glossary's technical terms in brackets
  after a plain name (section 10), user data (process names, commands and paths
  in the process table and folder lists, which are marked `data-raw`), and the
  exact command in the Review dialog.
- **R4 long lists and tables.** They scroll inside their card with a sticky
  header. A page's main table (Processes, Log) fills the viewport down to the
  footer, at least 420 px (`.table-wrap.fill`, sized by `fitHeight`), or
  ends with its rows when there are fewer (a new install's Log). Under 1100 px
  the Processes table leaves out the User column so it fits its card. Lists
  that can grow without limit are paged in the daemon (the Log: 50 per page).
- **R5 clean text.** No words of the other language on a page (old log rows
  are translated when their wording is known); no cut-off text without a way to
  read it all (`title`, a tooltip or an expand button); no overlapping text,
  dots or labels (chart lines included); no number split from its unit; no
  tab strip cut off without a scroll cue; no horizontal page overflow and no card wider than its
  column; no table wider than its card (from 621 px; on a phone only the
  Processes table scrolls); the frame keeps the same 24 px margin on every
  side above 980 px.
- **Startup:** a data source that has not answered once since the daemon
  started is not reported as unavailable for 90 s, so a restart does not log
  "unavailable" followed by "available again". Alerts with hysteresis (CPU
  temperature: raised at the threshold, cleared 5 °C lower and only after
  10 minutes) are covered by a test with oscillating readings.

