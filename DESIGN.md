# DESIGN.md: Command Kestrel

Design direction for the dashboard UI in `web/`. Sections 1 to 3 are
**owner-approved direction** (decided by the repo owner on 2026-11-30, after the
antislop UI/UX review). Sections 4 to 13 record the concrete decisions and
tokens the UI uses today. Change this file in the same pull request as any UI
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
  "Approve & run" inside the dialog, a grace period with Undo, then the Log.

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
| watch | `--warn #b07613` | `--warn-ink #8a5a06` | `#fbefd4` / `#efd8a3` | look soon | alerts, needs-admin, pending runs | neutral facts |
| info | `--info #2c7a80` | `--info-ink #24666b` | `#dcecec` / `#b9d8d8` | a **finding**: something you could do (space to free, unused swap) | findings, focus ring | stopped, cancelled, off |
| healthy | `--ok #3e5c3a` | `--ok #3e5c3a` | `#e2eadc` / `#c3d3bb` | fine, done, resolved | resolved alerts, done runs, running distros | ordinary labels |
| neutral | (`--ink-2`) | `--ink-2` | `--card-2` / `--line-strong` | a plain state | stopped, off, cancelled, reverted, in use | anything that needs attention |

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
- **(i) button:** a real `<button>`. Hover, focus or press shows a tooltip with
  the card note plus every source used in that card (number, API, time).
  Escape hides it. This is how the keyboard reaches sources; numbers are not
  tab stops.
- **Source tooltip:** hovering any number with a dotted underline shows its
  source and the time it was taken.
- **Status pill:** icon + label, level class `critical|watch|info|healthy|neutral`.
  The pill's level must match its text: a pill that says "43% charged" takes the
  battery-charge level, not battery health.
- **Buttons:** primary = dark (`.btn.dark`), secondary = outlined (`.btn`),
  danger = `--crit-ink` with white text. Labels say the action ("Review",
  "Scan", "Run", "Undo"). One primary per card.
- **Approval card:** title, summary, facts (estimate, admin, WSL shutdown,
  risk and undo), **one "Review" button**. "Approve & run" exists only in the
  dialog. The "Frees the most" tag appears only when it is true (largest
  `est_bytes` among two or more sized plans).
- **Table:** always inside `.table-wrap` (horizontal scroller); long cells
  truncate with a `title`. Sortable headers are buttons with `aria-sort`.
- **Chart:** title states the question with its range ("Free space on C:,
  24 hours"); y axis from zero with rounded ticks (0/25/50/75/100 %, whole GiB
  steps, 20 °C steps); `role="img"` with the title and latest values as its
  name; column charts print each value when there are 10 columns or fewer.
  Process sparklines share one scale per column (CPU 0 to 100 %, RSS up to the
  column maximum).
- **Review dialog:** native `<dialog>` + `showModal()`: background inert,
  Escape closes, focus returns to the button that opened it. Shows flags, the
  exact command, the full script, UAC warning, the "I understand" checkbox for
  `wsl --shutdown`, and the grace period from the daemon config.
- **Undo toast:** dark, bottom centre. The countdown number is `aria-hidden`;
  screen readers hear "Starts in 6 seconds. Press Undo to stop it." once.
- **Notifications:** only watch and critical events; the dot is coral when an
  unread critical exists, amber otherwise. Each item is a button that opens its
  tab; "Open the log" for the rest.
- **Command palette:** Ctrl+K; combobox input + listbox with
  `aria-activedescendant`, arrow keys and Enter.

## 7. Isometric hero

- Shows **storage consumers only**: the system volume is the slab; each consumer
  (host OS files, each WSL distro, Docker, swap/pagefile) is a block whose
  footprint area is proportional to its bytes. Free space is the dotted strip.
  A translucent cap with an amber dashed outline marks space that can be freed
  (VHDX size minus real use).
- Pins are static and coloured by the level of that consumer's alerts. No pulse.
- Callouts (wide screens): one per pin, name + size; consumers under 2.5 % of the
  volume get no pin. Callouts are buttons that open Storage.
- **Under 620px:** callouts are hidden, pins show numbers, and a numbered legend
  list under the drawing carries the names and sizes (44px rows).
- No other illustrations anywhere (the old category-card drawings were removed).

## 8. Layout per tab

Rule: **one focal point per tab**, and **a figure appears once per screen**
(the rule-based briefing may restate it in words, and the health bars restate
it against a target).

- **Command center:** hero (left: "Today on this machine" briefing, one
  "Needs attention" list of all alerts worst first, health bars, "Built by
  rules … no LLM"; centre: storage drawing; right: "Memory in use" gauge) →
  Actions awaiting approval (wide) + "Free space on C:, range" trend →
  Recent activity + Scheduled checks.
- **Storage:** "What fills C:" flow (disk → volume → consumers) is the focal
  point → WSL disks table → free-space trend and daily change + Docker → folder
  scans → Windows system files and Storage Cleaner.
- **Memory:** "Who is using memory" gauge + segment bar → memory history → host,
  WSL-inside and `.wslconfig` cards → CPU and CPU history → top processes.
- **Processes:** one dense table with search, per-process / per-app toggle,
  flagged filter; sortable columns; shared-scale sparklines.
- **Battery & hardware:** battery card (health numeral, charge pill) → "Battery
  over time" with two titled charts → disk health → temperature.
- **Actions:** recommendations (each with one Review button) → action history.
- **Log:** filter group + events table.
- The time-range select shows only on tabs with history charts (Command
  center, Storage, Memory, Battery).

## 9. States

Format: **cause + one action**.

| State | English | Indonesian |
|---|---|---|
| Loading | Static skeleton shaped like the tab + "Loading {tab}…" for screen readers | "Memuat {tab}…" |
| Cannot reach daemon (10 s without an answer) | "Cannot reach kestrel at {host}." + "Start kestrel (./kestrel in the checkout, or kestrel serve) and reload this page." + Reload button; live chip "Cannot reach kestrel" | "kestrel di {host} tidak terjangkau." + "Jalankan kestrel (./kestrel di folder sumber, atau kestrel serve) lalu muat ulang halaman ini." |
| Data went stale | live chip "No update since {time}" | "Tidak ada pembaruan sejak {time}" |
| Module failed | "{what} is not available." + the reason from the daemon | "{what} tidak tersedia." + alasan |
| Not collected yet | "Waiting for the first reading of {what}." + "It shows up after the next collection round." | "Menunggu pembacaan pertama {what}." + "Muncul setelah putaran pengumpulan berikutnya." |
| Docker off | "Docker Desktop is off. Start it to see image and volume use." | "Docker Desktop mati. Nyalakan untuk melihat pemakaian image dan volume." |
| Docker on, df not run | "Not checked yet. Press df to check now." | "Belum dicek. Tekan df untuk mengecek sekarang." |
| Folder scan never ran | "A folder scan is expensive, so it only runs on request or once a day. Press Scan to start." | "Pemindaian folder itu berat, … Tekan Pindai untuk mulai." |
| Empty log filter | "No events match this filter." | "Tidak ada kejadian untuk filter ini." |
| Nothing to act on | "Nothing needs action" + "Everything is below its threshold." | "Tidak ada yang perlu ditindak" + "Semua sinyal di bawah ambang." |
| Needs admin | "Needs admin rights." (disk health) / UAC note in Review | "Butuh hak admin." |
| Unsupported | "Not supported by this device" | "Tidak didukung oleh perangkat ini" |
| Chart without history | "No history for this range yet. Data is collected every 30 seconds." | "Belum ada riwayat untuk rentang ini. Data terkumpul tiap 30 detik." |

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
- Text written by the daemon (alerts, briefing, plans, events) comes translated
  from `tr!("en", "id")`; events keep the language they were written in.

### Locked glossary

| English | Indonesian |
|---|---|
| Command center | Pusat kendali |
| Storage | Penyimpanan |
| Memory | Memori |
| Processes | Proses |
| Battery / Battery & hardware | Baterai / Baterai & perangkat keras |
| Hardware | Perangkat keras |
| Actions | Tindakan |
| Log | Catatan |
| Review | Tinjau |
| Approve & run | Setujui & jalankan |
| Undo | Batalkan |
| Cancel (close the dialog without running) | Tutup |
| Scan | Pindai |
| Search | Cari |
| Alert | Peringatan |
| Critical / Watch / Info / Healthy / Neutral | Kritis / Pantau / Info / Sehat / Netral |
| Space you can free / can be freed | Ruang yang bisa dibebaskan / bisa dibebaskan |
| Compact (a VHDX) | Padatkan / pemadatan |
| Free / Available / In use | Bebas / Tersedia / Terpakai |
| Real use | Pemakaian nyata |
| Today on this machine | Ringkasan hari ini |
| Scheduled checks | Pemeriksaan terjadwal |
| Live | Terkini |
| Collector / Helper | Pengumpul / Proses bantu |
| Resolved | Teratasi |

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
