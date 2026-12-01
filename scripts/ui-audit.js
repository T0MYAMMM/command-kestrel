// Kestrel UI audit (layout rules R1 to R5 in DESIGN.md section 14).
//
// Paste into the browser console on a dashboard tab, or pass the file's text
// to Playwright's page.evaluate / browser_evaluate. It defines
// window.kestrelAudit(opts) and returns kestrelAudit() for the visible tab
// (or for the open dialog / notifications panel). Plain JS, no dependencies;
// it only reads the page. It is a helper: look at the page as well.
//
// Result (every list should be empty, `balanced` true, numbers 0):
//   rows          R1: per grid row, the empty space at the bottom of each item
//                 compared with the tallest item of the row (px), worst first
//   worstGap      the largest of those gaps; `balanced` is false when any gap is
//                 over 120 px, or over 25 % of the row height (and over 48 px)
//   blankBands    R1: a large empty area inside one card or panel (not only at
//                 its bottom), e.g. a gauge far from its own labels
//   blankBelow    R4: px of viewport left blank under the footer while an inner
//                 scroller still hides rows
//   scrollerBlank R4: a card with blank space while its scroller hides rows
//   hiddenColumns R4: table columns outside (or cut by) the visible scroll box;
//                 a wrapper with data-keep="N" only needs its first N columns in view
//   clippedCells  R5: table cells whose text is cut without an ellipsis
//   overlaps      R5: pairs of visible text boxes that overlap
//   chartOverlaps R5: chart text (axis labels, values) crossed by a line, bar or dot
//   truncated     R5: cut-off text with no title, tooltip or expand button
//   orphans       R5: a number and its unit split over two lines ("36.8 / GiB")
//   tabStrip      R5: a tab strip that is cut off with no scroll cue
//   pageOverflow / cardOverflow   R5: horizontal overflow of the page / of a card
//   rawIds        R3: visible text that looks like an API, path, key, file or id
//   langLeaks     R5: words of the other language (glossary terms allowed)
//   heroGaps      R1: the top section (hero): blank space between panels stacked
//                 in one column, and blank bands above, inside or below a
//                 panel's content (e.g. a gauge floating in a stretched card)
//   wideTables    R5: a table wider than its card (it scrolls sideways) at
//                 ≥ 621 px; on a phone only tables marked data-keep may scroll
//   duplicateAlerts  the notifications panel shows one alert in two rows
//   copy          R5: "::" ("C::"), doubled punctuation (".." , "C:."),
//                 singular counts with a plural noun ("1 processes", "1 seconds")
//   rawOutput     R3: tool or helper output shown as text or in a tooltip
//                 ("exit 1:", "ERROR:", "<3>", "accept4", "timeout (", "failed 110",
//                 "os error 2"); only a "Technical" disclosure may hold it
//   rounding      R5: one metric shown with different rounding on one page
//                 ("22% free" beside "21.6% free")
//   statusMismatch   a tab's badge says warning/critical but no mark on the page
//                 does; a bell row looks open while its alert is closed (or the
//                 other way round)
//   collectingTall   R1: a card that only says "collecting" / "waiting" but is
//                 much taller than that one line
(() => {
  const SKIP = ".sr-only, .src-tip, .chart-tip, .toast-zone, [hidden], dialog:not([open])";
  const visible = (el) => {
    if (!el || el.closest(SKIP)) return false;
    // Content of a closed <details> is not drawn (its summary is).
    const det = el.closest("details:not([open])");
    if (det && !el.closest("summary")) return false;
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return false;
    const cs = getComputedStyle(el);
    return cs.visibility !== "hidden" && cs.display !== "none" && Number(cs.opacity) > 0.05;
  };
  const label = (el) => {
    const id = el.id ? `#${el.id}` : "";
    const cls = typeof el.className === "string" ? el.className.split(/\s+/).filter(Boolean).slice(0, 2).map((c) => `.${c}`).join("") : "";
    const head = el.closest?.(".card, .panel")?.querySelector(".card-title, .brief-title, h2, h3");
    const title = (el.querySelector?.(".card-title, .brief-title, h2, h3") || head)?.textContent?.trim().slice(0, 40) || "";
    return `${el.tagName.toLowerCase()}${id}${cls}${title ? ` "${title}"` : ""}`;
  };
  // Bottom of the clip box an element is drawn in (scrollers cut their content).
  const clipBottom = (el, stop) => {
    let b = Infinity;
    for (let p = el.parentElement; p && p !== stop; p = p.parentElement) {
      const cs = getComputedStyle(p);
      if (cs.overflowY !== "visible" || cs.overflowX !== "visible") b = Math.min(b, p.getBoundingClientRect().bottom);
    }
    return b;
  };
  const LEAF = "svg, img, canvas, input, select, textarea, button, tr, .segbar, .hbar-track, .skel, pre";
  /** Lowest drawn content inside an item (leaves only, so stretched wrappers do not count). */
  function contentBottom(item) {
    let max = item.getBoundingClientRect().top;
    const all = item.querySelectorAll("*");
    for (const el of all) {
      if (el.closest("svg") && el.tagName.toLowerCase() !== "svg") continue;
      const leaf = el.matches(LEAF) || el.children.length === 0;
      if (!leaf || !visible(el)) continue;
      if (getComputedStyle(el).position === "fixed") continue;
      const r = el.getBoundingClientRect();
      max = Math.max(max, Math.min(r.bottom, clipBottom(el, item)));
    }
    return max;
  }
  const isGrid = (el) => {
    const cs = getComputedStyle(el);
    if (cs.display !== "grid" && cs.display !== "inline-grid") return false;
    return cs.gridTemplateColumns.split(" ").filter(Boolean).length > 1;
  };

  function rows(root) {
    const out = [];
    // Layout grids only (.grid rows, the hero); small cell grids inside a card
    // (stat grids, a fix row's icon column) are not rows of cards.
    for (const g of root.querySelectorAll(".grid, .hero")) {
      if (!visible(g) || !isGrid(g)) continue;
      const kids = [...g.children].filter(visible);
      if (kids.length < 2) continue;
      // Items that share a top edge form a row.
      const groups = [];
      for (const k of kids) {
        const top = k.getBoundingClientRect().top;
        const grp = groups.find((x) => Math.abs(x.top - top) <= 4);
        if (grp) grp.items.push(k); else groups.push({ top, items: [k] });
      }
      for (const grp of groups) {
        if (grp.items.length < 2) continue;
        // Skip rows of small cells (stat grids, legends): only blocks over 120 px tall count.
        const bottom = Math.max(...grp.items.map((k) => k.getBoundingClientRect().bottom));
        const height = bottom - grp.top;
        if (height < 120) continue;
        // An item with more grid items under it in the same column (a stacked
        // column, e.g. the hero's gauge over its health panel) ends where the
        // lowest of them ends.
        const below = (k) => {
          const r = k.getBoundingClientRect();
          return kids.filter((o) => { const q = o.getBoundingClientRect(); return o !== k && q.top >= r.bottom - 4 && q.left < r.right - 4 && q.right > r.left + 4; });
        };
        const colBottom = Math.max(...grp.items.flatMap((k) => [k, ...below(k)].map((o) => o.getBoundingClientRect().bottom)));
        const items = grp.items.map((k) => {
          const last = [k, ...below(k)].sort((a, b) => b.getBoundingClientRect().bottom - a.getBoundingClientRect().bottom)[0];
          const cs = getComputedStyle(last);
          const pad = parseFloat(cs.paddingBottom) + parseFloat(cs.borderBottomWidth);
          const gap = Math.max(0, Math.round(Math.max(bottom, colBottom) - pad - contentBottom(last)));
          return { item: label(k), gap };
        });
        const worst = Math.max(...items.map((x) => x.gap));
        const minGap = Math.min(...items.map((x) => x.gap));
        const rel = worst - minGap;
        out.push({ grid: label(g), height: Math.round(height), worst: rel, bad: rel > 120 || (rel > 48 && rel > 0.25 * height), items });
      }
    }
    return out.sort((a, b) => b.worst - a.worst);
  }

  // ---------- text boxes ----------
  function textBoxes(root) {
    const boxes = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      if (!n.textContent.trim()) continue;
      const el = n.parentElement;
      if (!el || !visible(el)) continue;
      range.selectNodeContents(n);
      // Clip to every scrolling or hidden-overflow ancestor.
      const clip = { l: -Infinity, t: -Infinity, r: Infinity, b: Infinity };
      for (let p = el; p && p !== document.body; p = p.parentElement) {
        const cs = getComputedStyle(p);
        if (cs.overflowX !== "visible") { const r = p.getBoundingClientRect(); clip.l = Math.max(clip.l, r.left); clip.r = Math.min(clip.r, r.right); }
        if (cs.overflowY !== "visible") { const r = p.getBoundingClientRect(); clip.t = Math.max(clip.t, r.top); clip.b = Math.min(clip.b, r.bottom); }
      }
      for (const r of range.getClientRects()) {
        const b = { l: Math.max(r.left, clip.l), t: Math.max(r.top, clip.t), r: Math.min(r.right, clip.r), b: Math.min(r.bottom, clip.b), el, text: n.textContent.trim().slice(0, 40) };
        if (b.r - b.l > 1 && b.b - b.t > 1) boxes.push(b);
      }
    }
    return boxes;
  }

  function overlaps(root) {
    const boxes = textBoxes(root);
    const cell = 64, buckets = new Map(), found = [], seen = new Set();
    boxes.forEach((b, i) => {
      for (let x = Math.floor(b.l / cell); x <= Math.floor(b.r / cell); x++) {
        for (let y = Math.floor(b.t / cell); y <= Math.floor(b.b / cell); y++) {
          const k = `${x},${y}`;
          if (!buckets.has(k)) buckets.set(k, []);
          buckets.get(k).push(i);
        }
      }
    });
    for (const ids of buckets.values()) {
      for (let i = 0; i < ids.length; i++) {
        for (let j = i + 1; j < ids.length; j++) {
          const a = boxes[ids[i]], b = boxes[ids[j]];
          if (a.el === b.el || a.el.contains(b.el) || b.el.contains(a.el)) continue;
          const w = Math.min(a.r, b.r) - Math.max(a.l, b.l), h = Math.min(a.b, b.b) - Math.max(a.t, b.t);
          if (w <= 2 || h <= 2) continue;
          const key = ids[i] < ids[j] ? `${ids[i]}-${ids[j]}` : `${ids[j]}-${ids[i]}`;
          if (seen.has(key)) continue;
          seen.add(key);
          found.push(`"${a.text}" × "${b.text}" (${Math.round(w)}×${Math.round(h)} px)`);
        }
      }
    }
    return found;
  }

  // (a) Chart text crossed by a data mark: sample each line/area path every
  // ~2 px (screen space) and test the points against every <text> box.
  function chartOverlaps(root) {
    const out = [];
    for (const svg of root.querySelectorAll("svg")) {
      if (!visible(svg) || svg.closest(".hero-scene")) continue;
      const texts = [...svg.querySelectorAll("text")].filter((x) => x.textContent.trim()).map((x) => {
        const r = x.getBoundingClientRect();
        return { x, r: { l: r.left + 1, t: r.top + 1, r: r.right - 1, b: r.bottom - 1 } };
      }).filter((x) => x.r.r > x.r.l && x.r.b > x.r.t);
      if (!texts.length) continue;
      const marks = [...svg.querySelectorAll("path, polyline, circle, rect")].filter((m) => {
        if (m.closest("[visibility=hidden]") || m.getAttribute("visibility") === "hidden") return false;
        const fill = m.getAttribute("fill"), stroke = m.getAttribute("stroke");
        // Hover targets are transparent; the light area under a line is drawn
        // under the labels on purpose (opacity .1) and does not hide them.
        if ((fill === "transparent" || fill === "none") && (!stroke || stroke === "none")) return false;
        if (Number(m.getAttribute("opacity") || 1) < 0.3) return false;
        return true;
      });
      const hit = new Set();
      for (const m of marks) {
        const ctm = m.getScreenCTM();
        if (!ctm) continue;
        let pts = [];
        if (m.tagName === "circle" || m.tagName === "rect") {
          const r = m.getBoundingClientRect();
          pts = [[r.left, r.top], [r.right, r.top], [r.left, r.bottom], [r.right, r.bottom], [(r.left + r.right) / 2, (r.top + r.bottom) / 2]];
        } else if (typeof m.getTotalLength === "function") {
          let len = 0;
          try { len = m.getTotalLength(); } catch { continue; }
          const step = Math.max(1, 2 / Math.max(1e-6, Math.abs(ctm.a)));
          for (let d = 0; d <= len; d += step) {
            const p = m.getPointAtLength(d);
            pts.push([ctm.a * p.x + ctm.c * p.y + ctm.e, ctm.b * p.x + ctm.d * p.y + ctm.f]);
          }
        }
        for (const t of texts) {
          if (hit.has(t.x)) continue;
          if (pts.some(([x, y]) => x > t.r.l && x < t.r.r && y > t.r.t && y < t.r.b)) {
            hit.add(t.x);
            out.push(`${label(svg.closest(".card, .panel") || svg)}: "${t.x.textContent.trim()}" crossed by a ${m.tagName}`);
          }
        }
      }
    }
    return out;
  }

  function truncated(root) {
    const out = [];
    for (const el of root.querySelectorAll("*")) {
      if (!visible(el) || !el.textContent.trim()) continue;
      if (el.scrollWidth <= el.clientWidth + 1) continue;
      const cs = getComputedStyle(el);
      if (cs.overflowX === "visible" || cs.overflowX === "auto" || cs.overflowX === "scroll") continue;
      if (cs.textOverflow !== "ellipsis" && cs.whiteSpace !== "nowrap") continue;
      // On a phone (≤ 620 px) a title or hover tooltip never opens: only an
      // expand button (aria-expanded) makes cut text readable there.
      const touch = innerWidth <= 620;
      const readable = el.closest(touch ? "[aria-expanded]" : "[title], [data-src], [aria-expanded], [data-tip]");
      if (!readable || !(touch || readable.getAttribute("title") || readable.dataset.src || readable.hasAttribute("aria-expanded") || readable.dataset.tip)) out.push(`${label(el)}: "${el.textContent.trim().slice(0, 50)}"${touch ? " (hover-only on touch)" : ""}`);
    }
    return out;
  }

  // (b) Columns outside or cut by a table's horizontal scroll box, and cells
  // whose text is clipped without an ellipsis.
  function tableColumns(root) {
    const hidden = [], clipped = [];
    for (const wrap of root.querySelectorAll(".table-wrap")) {
      if (!visible(wrap)) continue;
      const table = wrap.querySelector("table");
      if (!table) continue;
      const box = wrap.getBoundingClientRect();
      const keep = Number(wrap.dataset.keep || Infinity);
      const head = table.tHead?.rows[0] || table.rows[0];
      if (head && wrap.scrollWidth > wrap.clientWidth + 1) {
        const cut = [];
        [...head.cells].forEach((c, i) => {
          if (i >= keep || !visible(c)) return;
          const r = c.getBoundingClientRect();
          if (r.left >= box.right - 4 || r.right <= box.left + 4) cut.push(`"${c.textContent.trim() || `#${i + 1}`}" hidden`);
          else if (r.right > box.right + 1 || r.left < box.left - 1) cut.push(`"${c.textContent.trim() || `#${i + 1}`}" cut`);
        });
        // Body cells too (a header can fit while its values are wider).
        for (const row of [...table.tBodies[0]?.rows || []].slice(0, 30)) {
          [...row.cells].forEach((c, i) => {
            if (i >= keep || !visible(c)) return;
            const r = c.getBoundingClientRect();
            if (r.left < box.right - 4 && r.right > box.right + 1) cut.push(`cell "${c.textContent.trim().slice(0, 24)}" cut`);
          });
        }
        if (cut.length) hidden.push(`${label(wrap)}: ${[...new Set(cut)].slice(0, 6).join(", ")}`);
      }
      for (const c of table.querySelectorAll("td, th")) {
        if (!visible(c)) continue;
        for (const el of [c, ...c.querySelectorAll("*")]) {
          // Screen-reader-only text is clipped on purpose.
          if (el.closest(".sr-only") || !el.textContent.trim() || el.scrollWidth <= el.clientWidth + 1) continue;
          const cs = getComputedStyle(el);
          if (cs.overflowX === "visible" || cs.textOverflow === "ellipsis") continue;
          clipped.push(`${label(wrap)}: "${el.textContent.trim().slice(0, 40)}"`);
        }
      }
    }
    return { hidden, clipped: [...new Set(clipped)] };
  }

  // (c) Large blank areas inside a card or panel: content boxes go on a 12 px
  // grid and the largest empty rectangle is measured.
  // Rows (table rows, fix rows, bar rows) count as filled across their width:
  // the space between a name and its value is not a blank area.
  const CONTENT = ".chart-box[role=img], svg, img, canvas, input, select, textarea, button, .segbar, .hbar-track, .sw, .pill, .tag, .skel, pre, .badge, .chart-box > div, tr, .fix, .bar-list .row, .consumer, .maint, .attn, .hbar, .list-item, .toolbar, .pager, .state";
  function blankBands(root) {
    const out = [];
    const range = document.createRange();
    for (const card of root.querySelectorAll(".card, .panel")) {
      if (!visible(card) || card.querySelector(".card, .panel")) continue;
      const cr = card.getBoundingClientRect();
      const cs = getComputedStyle(card);
      const L = cr.left + parseFloat(cs.paddingLeft), T = cr.top + parseFloat(cs.paddingTop);
      const R = cr.right - parseFloat(cs.paddingRight), B = cr.bottom - parseFloat(cs.paddingBottom);
      if (R - L < 200 || B - T < 160) continue;
      const step = 12, cols = Math.ceil((R - L) / step), rowsN = Math.ceil((B - T) / step);
      const grid = Array.from({ length: rowsN }, () => new Uint8Array(cols));
      const mark = (r) => {
        const x0 = Math.max(0, Math.floor((r.left - L) / step)), x1 = Math.min(cols - 1, Math.floor((r.right - L - 0.5) / step));
        const y0 = Math.max(0, Math.floor((r.top - T) / step)), y1 = Math.min(rowsN - 1, Math.floor((r.bottom - T - 0.5) / step));
        for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) grid[y][x] = 1;
      };
      for (const el of card.querySelectorAll(CONTENT)) if (visible(el) && !el.closest("svg svg")) mark(el.getBoundingClientRect());
      const walker = document.createTreeWalker(card, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        if (!n.textContent.trim() || !visible(n.parentElement) || n.parentElement.closest("svg")) continue;
        range.selectNodeContents(n);
        for (const r of range.getClientRects()) mark(r);
      }
      // Largest empty rectangle (histogram method).
      const h = new Array(cols).fill(0);
      let best = { area: 0 };
      for (let y = 0; y < rowsN; y++) {
        for (let x = 0; x < cols; x++) h[x] = grid[y][x] ? 0 : h[x] + 1;
        const st = [];
        for (let x = 0; x <= cols; x++) {
          const cur = x === cols ? 0 : h[x];
          let start = x;
          while (st.length && st[st.length - 1][1] >= cur) {
            const [sx, sh] = st.pop();
            const area = sh * (x - sx);
            if (area > best.area) best = { area, x: sx, w: x - sx, h: sh, y: y - sh + 1 };
            start = sx;
          }
          st.push([start, cur]);
        }
      }
      if (!best.area) continue;
      const w = best.w * step, hh = best.h * step;
      const atBottom = best.y + best.h >= rowsN;
      // A short band at the very bottom is R1's business (row balance).
      const big = atBottom ? w >= (R - L) * 0.5 && hh >= 200 : w >= 240 && hh >= 120;
      if (big) out.push(`${label(card)}: ${w}×${hh} px blank ${atBottom ? "at the bottom" : `at ${best.x * step},${best.y * step}`}`);
    }
    return out;
  }

  // (f) A number and its unit on two lines.
  const UNIT = /(\d[\d.,]*)([   ])(GiB|MiB|KiB|TiB|GB|MB|°C|%|h|min|s|d|jam|mnt|dtk|hari|W|Wh)(?![\p{L}])/gu;
  function orphans(root) {
    const out = [];
    const range = document.createRange();
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const txt = n.textContent;
      if (!/\d/.test(txt) || !visible(n.parentElement) || n.parentElement.closest("svg, pre")) continue;
      for (const m of txt.matchAll(UNIT)) {
        range.setStart(n, m.index);
        range.setEnd(n, m.index + m[0].length);
        const tops = new Set([...range.getClientRects()].filter((r) => r.width > 0).map((r) => Math.round(r.top)));
        if (tops.size > 1) out.push(`${label(n.parentElement)}: "${m[0].replace(/\s/g, " ")}" breaks over two lines`);
      }
    }
    return [...new Set(out)];
  }

  // (g) A tab strip cut off without a scroll cue.
  function tabStrip() {
    const out = [];
    for (const list of document.querySelectorAll("[role=tablist]")) {
      if (!visible(list) || list.scrollWidth <= list.clientWidth + 2) continue;
      const nav = list.parentElement;
      const cue = nav && [...nav.querySelectorAll(".tab-cue")].some(visible);
      const box = list.getBoundingClientRect();
      const cut = [...list.querySelectorAll("[role=tab]")].filter((t) => { const r = t.getBoundingClientRect(); return r.right > box.right + 1 || r.left < box.left - 1; }).map((t) => t.textContent.trim());
      if (!cue) out.push(`tabs cut off with no cue: ${cut.join(", ")}`);
    }
    return out;
  }

  // ---------- words ----------
  // Visible text only: no tooltips, no code, no user data (process table, paths, folder lists).
  const DATA = "pre, code, .mono, #pr-table, .tech-line, [data-raw]";
  function visibleText(root, data = DATA) {
    const parts = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const el = n.parentElement;
      const txt = n.textContent.trim();
      if (!txt || !el || (data && el.closest(data)) || !visible(el)) continue;
      parts.push({ el, txt });
    }
    return parts;
  }
  // (d) Raw identifiers: API names, ACPI / registry names, GUIDs, paths, files,
  // config keys, alert ids, internal process names, CPU arch ids, mode ids.
  const RAW = [
    /\\_TZ|\b_TZ\.|\bTHM\d|\bacpitz\b/, /\b[A-Z][a-z]+[A-Z]\w*(Ex|W)?\(/, /\bull[A-Z]\w+/, /\bIOCTL_|\bNtQuery|\bPDH\b|\/proc\//,
    /\b[A-Z]:\\\S*/, /\\\\[\w$.-]+\\/, /\w\\\w+\\/, /\/mnt\/\w/, /\{[0-9a-f]{8}-?[0-9a-f]{4}/i, /\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-/i,
    /\w__\w/, /\b[a-z]+[A-Z]\w*\s?=\s?\w/, /^\s*\[?\w+\]?\s?=\s?\S/, /\b(memory|swap|processors|sparseVhd|autoMemoryReclaim)=\S/,
    /\b(mem-low|vm-cache|cpu-temp|commit-high|wsl-swap|stale-swap|docker-reclaim|disk-free-\w+|reclaim-[\w.-]+|battery-low|battery-health|ssd-\w+|virtual-headroom-[\w.-]+)\b/,
    /\bvmmem\w*/i, /\b(sys|host|vmmem|wsl)\.\w+\.\w+/, /\b\w+\.sys\b/i, /\b\w+\.vhdx\b/i, /(?<!\()\.wslconfig\b/, /\bbuff\/cache\b/,
    /\bautoMemoryReclaim\b|\bsparseVhd\b/, /% Processor Utility|\\Processor Information|\\Thermal Zone/,
    /\b(x86_64|aarch64|amd64)\b/, /\b(wsl|linux|windows|macos) mode\b/, /\bmode (wsl|linux|windows|macos)\b/,
  ];
  // Raw names that are wrong even inside user-data tables (internal VM process names).
  const RAW_ALWAYS = [/\bvmmem\w*/i];
  function rawIds(root) {
    const out = [];
    for (const { el, txt } of visibleText(root)) {
      const re = RAW.find((r) => r.test(txt));
      if (re) out.push(`${label(el)}: "${txt.slice(0, 70)}"`);
    }
    for (const { el, txt } of visibleText(root, "pre, code, #pr-table, .tech-line")) {
      if (RAW_ALWAYS.some((r) => r.test(txt))) out.push(`${label(el)}: "${txt.slice(0, 70)}"`);
    }
    return [...new Set(out)];
  }
  // (e) Words of the other language. Glossary terms that stay as they are in
  // Indonesian (DESIGN.md section 10) and loanwords that are plain Indonesian
  // (target, total, status, detail, normal, data, file, folder, info) are
  // removed before matching.
  const ID_KEEP = /\b(wsl --shutdown|Docker Desktop|Docker|Storage Cleaner|Recycle Bin|Task Manager|VS Code|Program Files|ProgramData|AppData|Users|Windows|Linux|macOS|Kestrel|Command Kestrel|Ubuntu[\w.-]*|VHDX|WSL|swap|cache|commit|pagefile|working set|RSS|PID|SMART|NVMe|distro|sparse|df|OOM|SSD|CPU|RAM|USB|NTFS|ext4|OK|\.wslconfig|Sparse VHD|build|container|image|volume|log|online|offline|target|total|status|detail|normal|data|file|folder|info|media)\b/gi;
  const EN_WORDS = /\b(the|and|with|from|this|that|your|will|into|since|last|next|every|about|only|space|memory|storage|available|warning|healthy|review|close|resolved|was|were|not|free|used|back|in use|run|runs|running|scan|scanned|check|checked|open|show|more|less|total|size|usage|today|hours?|minutes?|days?|ago|now|new|none|other|settings|limit|apps?|stopped|started|failed|done|pending|cancel|undo|approve|start|stop|shrink|clean|cleanup|package|manager|pages?|shutdown|restart|default|enabled|disabled|errors?|disk file|can be|cannot|frees?|left|full|empty|hot|warm|normal|charging|plugged|battery|health|temperature|processes|process|fix(es)?|suggested|scheduled|alerts?|details?|events?|type|level|time|status|result|version|update[sd]?|share|inside|outside|under|over|below|above|aim|target|only|here|there)\b/i;
  const ID_WORDS = /\b(yang|dan|untuk|tidak|belum|sebelumnya|kembali|menahan|hanya|dengan|dari|pada|bisa|ruang|perlu|dicek|sekitar|memori|penyimpanan|terpakai|bebas|lebih|besar|kecil|teratasi|catatan|sedang|sudah|akan|jalankan|pindai|tinjau|berikutnya|terakhir|lalu|lagi|jam|menit|hari|baterai|suhu|aplikasi|perbaikan|peringatan|kosong|penuh|berjalan|dimatikan|tertahan|siap|sejak|kali|mati|nyala|ini|itu|di|ke|atau|saat|setelah|sebelum)\b/i;
  function langLeaks(root) {
    const id = (document.documentElement.lang || "en").startsWith("id");
    const out = [];
    for (const { el, txt } of visibleText(root)) {
      // An element marked with its own language (the EN / ID toggle) is fine.
      const own = el.closest("[lang]");
      if (own && own !== document.documentElement) continue;
      // Text in double quotes is a quoted label of another program (Windows' own
      // "Advanced", "Custom size"), allowed when it is visibly quoted.
      const text = id ? txt.replace(/["\u201c][^"\u201d]+["\u201d]/g, " ").replace(ID_KEEP, " ") : txt;
      const m = text.match(id ? EN_WORDS : ID_WORDS);
      if (m) out.push(`${label(el)}: "${m[0]}" in "${txt.slice(0, 60)}"`);
    }
    return [...new Set(out)];
  }

  // (h) The top section (hero): blank between stacked panels of one column and
  // blank bands inside a panel (above, between or below its content).
  function heroGaps(root) {
    const out = [];
    const hero = root.querySelector(".hero");
    if (!hero || !visible(hero)) return out;
    const items = [...hero.children].filter(visible).map((k) => ({ k, r: k.getBoundingClientRect() }));
    for (const a of items) {
      // The next item below a in the same column.
      const below = items.filter((b) => b !== a && b.r.top >= a.r.bottom - 4 && b.r.left < a.r.right - 4 && b.r.right > a.r.left + 4).sort((x, y) => x.r.top - y.r.top)[0];
      if (!below) continue;
      const panel = a.k.querySelector(".panel") || a.k;
      const gap = Math.round(below.r.top - contentBottom(panel) - (parseFloat(getComputedStyle(panel).paddingBottom) || 0));
      if (gap > 48) out.push(`${label(a.k)} → ${label(below.k)}: ${gap} px blank between them`);
    }
    const range = document.createRange();
    for (const panel of hero.querySelectorAll(".panel")) {
      if (!visible(panel)) continue;
      const pr = panel.getBoundingClientRect(), cs = getComputedStyle(panel);
      const top = pr.top + parseFloat(cs.paddingTop), bottom = pr.bottom - parseFloat(cs.paddingBottom);
      const spans = [];
      for (const el of panel.querySelectorAll(CONTENT)) if (visible(el) && !el.closest("svg svg")) { const r = el.getBoundingClientRect(); spans.push([r.top, r.bottom]); }
      const walker = document.createTreeWalker(panel, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        if (!n.textContent.trim() || !visible(n.parentElement) || n.parentElement.closest("svg")) continue;
        range.selectNodeContents(n);
        for (const r of range.getClientRects()) spans.push([r.top, r.bottom]);
      }
      if (!spans.length) continue;
      spans.sort((x, y) => x[0] - y[0]);
      let y = top;
      const gaps = [];
      for (const [t0, t1] of spans) { if (t0 - y > 0) gaps.push([y, t0]); y = Math.max(y, t1); }
      gaps.push([y, bottom]);
      for (const [g0, g1] of gaps) if (g1 - g0 > 56) out.push(`${label(panel)}: ${Math.round(g1 - g0)} px blank ${g1 >= bottom - 1 ? "under its content" : g0 <= top + 1 ? "above its content" : "inside"}`);
    }
    return out;
  }

  // (i) Tables wider than their card (they scroll sideways).
  function wideTables(root) {
    const out = [];
    for (const wrap of root.querySelectorAll(".table-wrap")) {
      if (!visible(wrap)) continue;
      const table = wrap.querySelector("table");
      if (!table || table.offsetWidth <= wrap.clientWidth + 1) continue;
      if (innerWidth <= 620 && wrap.dataset.keep) continue;
      out.push(`${label(wrap)}: table ${table.offsetWidth} px in ${wrap.clientWidth} px`);
    }
    return out;
  }

  // (j) One alert shown twice in the notifications panel.
  function duplicateAlerts() {
    const panel = document.querySelector("#notif:not([hidden])");
    if (!panel) return [];
    const seen = new Map(), out = [];
    for (const b of panel.querySelectorAll("[data-fold]")) {
      const k = b.dataset.fold;
      if (seen.has(k)) out.push(`"${b.querySelector("b")?.textContent.trim().slice(0, 50)}" twice (${k})`);
      seen.set(k, true);
    }
    // Rows whose titles differ only in numbers are the same alert too.
    const shapes = new Map();
    for (const b of panel.querySelectorAll(".notif-item b")) {
      const k = b.textContent.trim().replace(/[\d.,]+/g, "#");
      if (shapes.has(k)) out.push(`"${b.textContent.trim().slice(0, 50)}" looks like another row`);
      shapes.set(k, true);
    }
    return [...new Set(out)];
  }

  // (k) Copy patterns: "C::", doubled punctuation, "1 processes".
  const COPY = [
    [/[^:\s]::(?!\w)|\w:: /, "double colon"],
    [/(?<!\.)\.\.(?!\.)/, "doubled full stop"],
    [/\b[A-Z]:\.(\s|$)/, "drive letter + full stop"],
    [/(^|[^\d.,])1 (seconds|minutes|hours|days|files|folders|processes|readings|alerts|fixes|errors|cycles|processors|times|items|distros|plans|caches|cores|swap files)\b/, "singular count, plural noun"],
  ];
  function copy(root) {
    const out = [];
    for (const { el, txt } of visibleText(root)) {
      for (const [re, what] of COPY) if (re.test(txt)) out.push(`${label(el)}: ${what} in "${txt.slice(0, 70)}"`);
    }
    return [...new Set(out)];
  }

  // (l) Tool or helper output on screen (the error mapper's job). Text inside a
  // "Technical" disclosure, the Review dialog's command, the process table and
  // folder lists is exempt; tooltips (title) count.
  const RAW_OUT = [
    /\bexit -?\d+:/i, /\bERROR:/, /<\d>/, /\baccept4\b/, /\bvsock\b/i, /\btimeout \(/i, /\bfailed \d+\b/i,
    /\bos error \d+/i, /Error response from daemon/i, /\bhelper timeout\b/i, /No such file or directory/i,
    /\.exe:/i, /\bUtil[A-Z]\w+:\d+/, /\btimeout after \d+/i, /\bstack backtrace\b/i, /\berrno\b/i,
  ];
  const RAW_EXEMPT = "pre, .tech-raw, .tech-line, #pr-table, .grow-scroll, .st-split .bar-list";
  function rawOutput(root) {
    const out = [];
    for (const { el, txt } of visibleText(root, RAW_EXEMPT)) {
      if (RAW_OUT.some((r) => r.test(txt))) out.push(`${label(el)}: "${txt.slice(0, 80)}"`);
    }
    for (const el of root.querySelectorAll("[title], [data-note], [data-info]")) {
      if (el.closest(RAW_EXEMPT) || el.closest("[hidden]")) continue;
      const tip = [el.getAttribute("title"), el.dataset.note, el.dataset.info].filter(Boolean).join(" ");
      if (RAW_OUT.some((r) => r.test(tip))) out.push(`${label(el)} tooltip: "${tip.slice(0, 80)}"`);
    }
    return [...new Set(out)];
  }

  // (m) One metric with two roundings on one page: "22% free" and "21.6% free".
  const METRIC = [
    [/(\d+(?:[.,]\d+)?)\s?%\s?(free|bebas|left|tersisa)\b/gi, "free"],
    [/\((\d+(?:[.,]\d+)?)\s?%\)/g, "free"],
    [/(\d+(?:[.,]\d+)?)\s?%\s?(health|kesehatan)\b/gi, "health"],
    [/(health|kesehatan(?: baterai)?)\s(\d+(?:[.,]\d+)?)\s?%/gi, "health", 2],
  ];
  function rounding(root) {
    const seen = { free: [], health: [] };
    const scopeText = visibleText(root);
    for (const { el, txt } of scopeText) {
      for (const [re, kind, g = 1] of METRIC) {
        for (const m of txt.matchAll(re)) {
          const raw = m[g].replace(",", ".");
          seen[kind].push({ v: Number(raw), d: (raw.split(".")[1] || "").length, txt: m[0], el });
        }
      }
    }
    const out = [];
    for (const list of Object.values(seen)) {
      for (const a of list) for (const b of list) {
        if (a.d >= b.d || a === b) continue;
        // b is the coarser one: the same value once a is rounded like b?
        const f = 10 ** b.d;
        if (Math.round(a.v * f) / f === b.v && a.v !== b.v) out.push(`"${b.txt}" (${label(b.el)}) and "${a.txt}" (${label(a.el)})`);
      }
    }
    return [...new Set(out)];
  }

  // (n) Status marks that disagree with the alerts: the selected tab's badge
  // level must show on the page; bell rows look open only while their alert is.
  function statusMismatch(view) {
    const out = [];
    const sel = document.querySelector("[role=tab][aria-selected=true]");
    const badge = sel?.querySelector(".badge");
    const lvl = badge && ["critical", "watch"].find((c) => badge.classList.contains(c));
    if (view && lvl && !sel.id.endsWith("-processes") && !sel.id.endsWith("-actions")) {
      const marks = [...view.querySelectorAll(`.pill.${lvl}, .attn.${lvl}, .hbar-fill.${lvl}, .notif-item .d.${lvl}`)].filter(visible);
      if (!marks.length) out.push(`tab "${sel.textContent.trim()}" has a ${lvl} badge but no ${lvl} pill or row on the page`);
    }
    const panel = document.querySelector("#notif:not([hidden])");
    if (panel) {
      const attn = [...document.querySelectorAll("#cc-brief .attn b")].map((b) => b.textContent.trim().replace(/[\d.,]+/g, "#"));
      for (const item of panel.querySelectorAll(".notif-item[data-open]")) {
        const title = item.querySelector("b")?.textContent.trim() || "";
        const open = item.dataset.open === "1", looks = !item.classList.contains("closed");
        if (open !== looks) out.push(`bell: "${title.slice(0, 50)}" ${open ? "is open but looks closed" : "is closed but looks open"}`);
        // A closed alert must not still be listed under Needs attention.
        if (attn.length && item.dataset.kind === "alert" && !open && attn.includes(title.replace(/[\d.,]+/g, "#"))) out.push(`bell: "${title.slice(0, 50)}" looks closed but is still in Needs attention`);
      }
    }
    return out;
  }

  // (o) A card that only says "collecting data" / "waiting for the first
  // reading" but stands much taller than that line.
  function collectingTall(root) {
    const out = [];
    for (const card of root.querySelectorAll(".card")) {
      if (!visible(card) || card.querySelector(".card")) continue;
      const empty = [...card.querySelectorAll(".empty-chart, .state.waiting")].filter(visible);
      if (!empty.length) continue;
      // Only cards whose data is all "collecting": no drawn chart, table or stat.
      if ([...card.querySelectorAll("svg.axis, table, .stat, .gauge-wrap, .fix")].some(visible)) continue;
      const cs = getComputedStyle(card);
      const gap = Math.round(card.getBoundingClientRect().bottom - parseFloat(cs.paddingBottom) - parseFloat(cs.borderBottomWidth) - contentBottom(card));
      const tall = Math.max(...empty.map((e) => e.getBoundingClientRect().height));
      if (gap > 80 || tall > 140) out.push(`${label(card)}: ${gap} px blank under a "collecting" line`);
    }
    return out;
  }

  window.kestrelAudit = (opts = {}) => {
    const view = document.querySelector(".view:not([hidden])");
    const dlg = document.querySelector("dialog[open]");
    const notif = document.querySelector("#notif:not([hidden])");
    const root = opts.root ? document.querySelector(opts.root) : dlg || notif || document.querySelector(".app");
    // With a dialog or popover open, measure that layer only.
    const layer = dlg || notif;
    const scope = layer || view || root;
    const r = rows(scope);
    const pageOverflow = document.documentElement.scrollWidth - document.documentElement.clientWidth;
    const cardOverflow = [...scope.querySelectorAll(".card, .panel")].filter(visible)
      .filter((c) => c.scrollWidth > c.clientWidth + 1).map(label);
    // R4: viewport left blank under the footer while a scroller hides content.
    const footer = document.querySelector(".footer");
    const app = document.querySelector(".app");
    const scrollers = [...(view || root).querySelectorAll("*")].filter((el) => visible(el) && /auto|scroll/.test(getComputedStyle(el).overflowY) && el.scrollHeight > el.clientHeight + 4);
    // The frame's own bottom margin is not blank space.
    const end = Math.max(footer?.getBoundingClientRect().bottom || 0, app?.getBoundingClientRect().bottom || 0) + (app ? parseFloat(getComputedStyle(app).marginBottom) : 0);
    const blankBelow = !layer && scrollers.length && document.documentElement.scrollHeight <= innerHeight + 1 ? Math.max(0, Math.round(innerHeight - end)) : 0;
    const scrollerBlank = scrollers.map((el) => {
      const card = el.closest(".card");
      if (!card) return null;
      // Blank space left in the card (under its last content) while the scroller hides rows.
      const cs = getComputedStyle(card);
      const gap = Math.round(card.getBoundingClientRect().bottom - parseFloat(cs.paddingBottom) - parseFloat(cs.borderBottomWidth) - contentBottom(card));
      return gap > 60 ? `${label(el)}: ${gap} px blank in its card while it hides rows` : null;
    }).filter(Boolean);
    const cols = tableColumns(scope);
    return {
      tab: location.hash, width: innerWidth, lang: document.documentElement.lang,
      worstGap: r.length ? r[0].worst : 0, balanced: !r.some((x) => x.bad),
      rows: r.filter((x) => x.worst > 24).slice(0, 8),
      blankBands: blankBands(scope).slice(0, 10),
      blankBelow, scrollerBlank,
      hiddenColumns: cols.hidden.slice(0, 10),
      clippedCells: cols.clipped.slice(0, 10),
      overlaps: overlaps(root).slice(0, 15),
      chartOverlaps: chartOverlaps(scope).slice(0, 15),
      truncated: truncated(root).slice(0, 15),
      orphans: orphans(root).slice(0, 15),
      tabStrip: layer ? [] : tabStrip(),
      pageOverflow, cardOverflow,
      rawIds: rawIds(root).slice(0, 20),
      langLeaks: langLeaks(root).slice(0, 20),
      heroGaps: layer ? [] : heroGaps(scope).slice(0, 10),
      wideTables: wideTables(scope).slice(0, 10),
      duplicateAlerts: duplicateAlerts(),
      copy: copy(root).slice(0, 15),
      rawOutput: rawOutput(root).slice(0, 15),
      rounding: rounding(layer || view || root).slice(0, 10),
      statusMismatch: statusMismatch(layer ? null : view),
      collectingTall: collectingTall(scope).slice(0, 10),
    };
  };
  return window.kestrelAudit();
})();
