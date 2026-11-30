// Kestrel UI audit (layout rules R1, R3, R4, R5 in DESIGN.md section 14).
//
// Paste into the browser console on a dashboard tab, or pass the file's text
// to Playwright's page.evaluate / browser_evaluate. It defines
// window.kestrelAudit(opts) and returns kestrelAudit() for the visible tab.
// Plain JS, no dependencies; it only reads the page.
//
// Result:
//   rows        R1: per grid row, the empty space at the bottom of each item
//               compared with the tallest item of the row (px), worst first
//   worstGap    the largest of those gaps; `balanced` is false when any gap is
//               over 120 px, or over 25 % of the row height (and over 48 px)
//   blankBelow  R4: px of viewport left blank under the footer while an inner
//               scroller still hides rows (should be about 0)
//   overlaps    R5: pairs of visible text boxes that overlap
//   truncated   R5: cut-off text with no title, tooltip or expand button
//   pageOverflow / cardOverflow   R5: horizontal overflow of the page / of a card
//   rawIds      R3: visible text that looks like an API, path, key or alert id
//   langLeaks   R5: words of the other language on the page (heuristic; check by eye)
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
    const title = el.querySelector?.(".card-title, .brief-title, h2, h3")?.textContent?.trim().slice(0, 40) || "";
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
        const items = grp.items.map((k) => {
          const cs = getComputedStyle(k);
          const pad = parseFloat(cs.paddingBottom) + parseFloat(cs.borderBottomWidth);
          const gap = Math.max(0, Math.round(bottom - pad - contentBottom(k)));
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

  function textBoxes(root) {
    const boxes = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      if (!n.textContent.trim()) continue;
      const el = n.parentElement;
      if (!el || !visible(el)) continue;
      range.selectNodeContents(n);
      const clipB = clipBottom(el, document.body);
      // Clip to every scrolling or hidden-overflow ancestor.
      let clip = { l: -Infinity, t: -Infinity, r: Infinity, b: clipB };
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

  function truncated(root) {
    const out = [];
    for (const el of root.querySelectorAll("*")) {
      if (!visible(el) || !el.textContent.trim()) continue;
      if (el.scrollWidth <= el.clientWidth + 1) continue;
      const cs = getComputedStyle(el);
      if (cs.overflowX === "visible" || cs.overflowX === "auto" || cs.overflowX === "scroll") continue;
      if (cs.textOverflow !== "ellipsis" && cs.whiteSpace !== "nowrap") continue;
      const readable = el.closest("[title], [data-src], [aria-expanded], [data-tip]");
      if (!readable || !(readable.getAttribute("title") || readable.dataset.src || readable.hasAttribute("aria-expanded") || readable.dataset.tip)) out.push(`${label(el)}: "${el.textContent.trim().slice(0, 50)}"`);
    }
    return out;
  }

  // Visible text only: no tooltips, no code, no user data (process table, paths, folder lists).
  const DATA = "pre, code, .mono, #pr-table, .tech-line, [data-raw]";
  function visibleText(root) {
    const parts = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const el = n.parentElement;
      const txt = n.textContent.trim();
      if (!txt || !el || el.closest(DATA) || !visible(el)) continue;
      parts.push({ el, txt });
    }
    return parts;
  }
  const RAW = [
    /\\_TZ|\bTHM\d|\bacpitz\b/, /\b[A-Z][a-z]+[A-Z]\w*(Ex|W)?\(/, /\bull[A-Z]\w+/, /\bIOCTL_|\bNtQuery|\bPDH\b|\/proc\//,
    /\b[A-Z]:\\\S+/, /\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-/i, /\w__\w/, /\b[a-z]+[A-Z]\w*=\w/,
    /\b(mem-low|vm-cache|cpu-temp|commit-high|wsl-swap|stale-swap|docker-reclaim|disk-free-\w+|reclaim-[\w.-]+|battery-low|ssd-\w+)\b/,
    /\bvmmem\w*/, /\b(sys|host|vmmem|wsl)\.\w+\.\w+/, /\bhiberfil\.sys\b|\bpagefile\.sys\b/, /\bbuff\/cache\b/, /\bautoMemoryReclaim\b|\bsparseVhd\b/,
  ];
  function rawIds(root) {
    const out = [];
    for (const { el, txt } of visibleText(root)) {
      const re = RAW.find((r) => r.test(txt));
      if (re) out.push(`${label(el)}: "${txt.slice(0, 70)}"`);
    }
    return [...new Set(out)];
  }
  const ID_WORDS = /\b(yang|dan|untuk|tidak|belum|sebelumnya|kembali|menahan|hanya|dengan|dari|pada|bisa|ruang|perlu|dicek|sekitar|memori|penyimpanan|terpakai|bebas|lebih|besar|kecil|teratasi|catatan)\b/i;
  const EN_WORDS = /\b(the|and|with|free|used|back|since|from|this|that|your|will|into|last|next|every|about|only|space|memory|storage|available|warning|healthy|review|close|resolved|was|of|in use|not)\b/i;
  function langLeaks(root) {
    const id = (document.documentElement.lang || "en").startsWith("id");
    const re = id ? EN_WORDS : ID_WORDS;
    const out = [];
    for (const { el, txt } of visibleText(root)) {
      const m = txt.match(re);
      if (m) out.push(`${label(el)}: "${m[0]}" in "${txt.slice(0, 60)}"`);
    }
    return [...new Set(out)];
  }

  window.kestrelAudit = (opts = {}) => {
    const view = document.querySelector(".view:not([hidden])");
    const dlg = document.querySelector("dialog[open]");
    const notif = document.querySelector("#notif:not([hidden])");
    const root = opts.root ? document.querySelector(opts.root) : dlg || notif || document.querySelector(".app");
    // With a dialog or popover open, measure that layer only.
    const layer = dlg || notif;
    const r = rows(layer || view || root);
    const pageOverflow = document.documentElement.scrollWidth - document.documentElement.clientWidth;
    const cardOverflow = [...(layer || view || root).querySelectorAll(".card, .panel")].filter(visible)
      .filter((c) => c.scrollWidth > c.clientWidth + 1).map(label);
    // R4: viewport left blank under the footer while a scroller hides content.
    const footer = document.querySelector(".footer");
    const app = document.querySelector(".app");
    const scrollers = [...(view || root).querySelectorAll("*")].filter((el) => visible(el) && /auto|scroll/.test(getComputedStyle(el).overflowY) && el.scrollHeight > el.clientHeight + 4);
    // The frame's own bottom margin is not blank space.
    const end = Math.max(footer?.getBoundingClientRect().bottom || 0, app?.getBoundingClientRect().bottom || 0) + (app ? parseFloat(getComputedStyle(app).marginBottom) : 0);
    const blankBelow = scrollers.length && document.documentElement.scrollHeight <= innerHeight + 1 ? Math.max(0, Math.round(innerHeight - end)) : 0;
    const scrollerBlank = scrollers.map((el) => {
      const card = el.closest(".card");
      if (!card) return null;
      // Blank space left in the card (under its last content) while the scroller hides rows.
      const cs = getComputedStyle(card);
      const gap = Math.round(card.getBoundingClientRect().bottom - parseFloat(cs.paddingBottom) - parseFloat(cs.borderBottomWidth) - contentBottom(card));
      return gap > 60 ? `${label(el)}: ${gap} px blank in its card while it hides rows` : null;
    }).filter(Boolean);
    return {
      tab: location.hash, width: innerWidth, lang: document.documentElement.lang,
      worstGap: r.length ? r[0].worst : 0, balanced: !r.some((x) => x.bad),
      rows: r.filter((x) => x.worst > 24).slice(0, 8),
      blankBelow, scrollerBlank,
      overlaps: overlaps(root).slice(0, 15),
      truncated: truncated(root).slice(0, 15),
      pageOverflow, cardOverflow,
      rawIds: rawIds(root).slice(0, 20),
      langLeaks: langLeaks(root).slice(0, 20),
    };
  };
  return window.kestrelAudit();
})();
