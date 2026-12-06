// View renderers. Each section only touches the DOM when its HTML changed, so
// hover states and charts survive the 3-second poll. Panels that do not apply
// to the platform (WSL, commit/pagefile, Windows scan…) are hidden, not empty.
// Layout rules (DESIGN.md): one focal point per tab, a figure appears once per
// screen, card titles are the links, tables always sit in a horizontal scroller.

import { app, api, feat, fixCounts, go, graceSeconds, hostName, liveAlert, moduleTab, platform, review, rowOpen, startJob, undoRun, unixScanLabel } from "./app.js";
import { bindTips, columns, gauge, lineChart, segbar, sparkline, SERIES } from "./charts.js";
import { ago, archName, bytes, bytesParts, capFirst, dateShort, duration, esc, foldNotices, GIB, hhmm, inFuture, na, num, pct, prose, src, th } from "./fmt.js";
import { calloutText, renderHero } from "./hero.js";
import { levelClass, levelLabel, locale, riskClass, riskLabel, t } from "./i18n.js";
import { icon, statusIcon } from "./icons.js";

const $ = (sel, root = document) => root.querySelector(sel);
const hist = {};
let procData = null;
let procOpts = { distro: null, q: "", sort: "cpu", dir: -1, group: false, flagged: false };

// ---------- helpers ----------
// Attributes that identify a control across re-renders (to keep keyboard focus).
const FOCUS_KEYS = ["id", "data-review", "data-job", "data-undo", "data-sort", "data-lf", "data-lr", "data-page", "data-group", "data-distro", "data-flagged", "data-key", "data-ev", "data-cmd", "href"];

function setHTML(el, html) {
  if (!el || el._html === html) return false;
  const active = document.activeElement;
  let again = null;
  if (active && active !== document.body && el.contains(active)) {
    const k = FOCUS_KEYS.find((a) => active.hasAttribute(a));
    if (k) again = `${active.tagName.toLowerCase()}[${k}="${CSS.escape(active.getAttribute(k))}"]`;
  }
  el._html = html;
  el.innerHTML = html;
  bindTips(el);
  if (again) el.querySelector(again)?.focus({ preventScroll: true });
  return true;
}

/**
 * A long table fills the viewport down to the footer (at least 420 px) and
 * scrolls inside, with its header kept in view (DESIGN.md R4).
 */
function fitHeight(el, min = 420) {
  if (!el || !el.isConnected || el.offsetParent === null) return;
  const r = el.getBoundingClientRect();
  const top = r.top + window.scrollY;
  // Room for what sits under the scroller: the rest of its card (pager, padding),
  // the footer and the frame's bottom padding and margin. The frame's min-height
  // filler does not count, so the table can grow into it.
  const px = (x, k) => (x ? parseFloat(getComputedStyle(x)[k]) || 0 : 0);
  const card = el.closest(".card");
  const appEl = document.querySelector(".app");
  const footer = document.querySelector(".footer");
  const below = (card ? card.getBoundingClientRect().bottom - r.bottom : 0)
    + (footer ? footer.offsetHeight + px(footer, "marginTop") : 0) + px(appEl, "paddingBottom") + px(appEl, "marginBottom");
  let h = Math.max(min, Math.floor(window.innerHeight - top - below));
  // Fewer rows than the room (a new install's Log): the box ends with its rows.
  const content = el.firstElementChild?.offsetHeight || 0;
  const short = content > 0 && content < h;
  if (short) h = content + 2;
  if (el._fitH !== h) {
    el._fitH = h;
    el.style.height = `${h}px`;
    el.style.minHeight = short ? "0" : "";
  }
}

/** Show or hide a panel; hidden panels keep their DOM so charts survive. */
function show(el, on) {
  if (el) el.hidden = !on;
  return on;
}

const pill = (level, text) => `<span class="pill ${levelClass(level)}">${statusIcon(level)}${esc(text ?? levelLabel(level))}</span>`;
/** Level pill for an event row; plain rows (no level to report) leave the cell empty. */
const levelPill = (e) => (levelClass(eventLevel(e)) === "neutral" ? "" : pill(eventLevel(e)));
const big = (value, unit, source, ts) =>
  `<div class="big"><span class="num" ${src(source, ts)}>${value}</span><span class="unit">${esc(unit)}</span></div>`;
/** Missing value for tables: visible "n/a", read as "not available". */
const naCell = () => `<span class="na">${esc(na())}</span>`;
/** The (i) button: a note plus every source in its card, by hover, focus or press. */
const infoBtn = (note = "") => `<button type="button" class="info-i" data-info="${esc(note)}" aria-label="${esc(t("common.about"))}" aria-describedby="src-tip">i</button>`;
/** Card title that is also the link to the tab with the details. */
const titleLink = (tab, text, tag = "h3", cls = "card-title") => `<${tag} class="${cls}"><a href="#/${tab}">${esc(text)}</a></${tag}>`;
const swatch = (color) => `<i class="sw ${color === "var(--s4)" ? "rem" : ""}" style="background:${color}"></i>`;

/**
 * State box for a module without data. With a reason: "X is not available." +
 * the reason. Without one: "Waiting for the first reading of X." + when it comes.
 */
function unavailable(m, what) {
  // The daemon's error mapper gives the plain cause + action; the tool's own
  // words only sit under "Technical".
  // A known cause is the headline and its one action the line under it
  // ("Disk health needs smartmontools…" / "Install it with: …").
  if (m?.reason && m.reason_cause && m.reason_code !== "unknown") return stateBox(icon.info, m.reason_cause, m.reason_action, "", m.technical || m.reason);
  if (m?.reason) return stateBox(icon.info, t("common.unavailable", { what }), m.reason_text || t("err.unknown"), "", m.technical || m.reason);
  return stateBox(icon.clock, t("common.waiting", { what }), t("common.waitingSub"), "waiting");
}

/** Raw tool or helper text behind a failure: only inside a closed "Technical" disclosure. */
const techBox = (raw) => (raw ? `<details class="tech-raw"><summary>${esc(t("tip.technical"))}</summary><code data-raw>${esc(raw)}</code></details>` : "");

function stateBox(ic, title, body, cls = "", technical = "") {
  return `<div class="state ${cls}" role="status">${ic}<div><b>${esc(title)}</b>${body ? `<br><span>${esc(body)}</span>` : ""}${techBox(technical)}</div></div>`;
}

function bindGo(root) {
  root.querySelectorAll("[data-go]").forEach((b) => (b.onclick = () => go(b.dataset.go)));
  root.querySelectorAll("[data-review]").forEach((b) => (b.onclick = () => review(b.dataset.review)));
  root.querySelectorAll("[data-job]").forEach((b) => (b.onclick = () => startJob(b.dataset.job, b.dataset.label || b.dataset.job)));
  root.querySelectorAll("[data-undo]").forEach((b) => (b.onclick = () => undoRun(b.dataset.undo, b.dataset.cancel === "1")));
  // A shortened text cell opens in place to show the whole text (the Log binds its own).
  if (!root._evBound) {
    root._evBound = true;
    root.addEventListener("click", (e) => {
      const d = e.target.closest("[data-ev]");
      if (!d || !app.state) return;
      const id = d.dataset.ev;
      openEvents.has(id) ? openEvents.delete(id) : openEvents.add(id);
      render(app.tab, app.state);
      $(`[data-ev="${CSS.escape(id)}"]`, root)?.focus();
    });
  }
}

/** Worst level among alerts whose id equals or starts with one of `ids`. */
function levelOf(s, ids) {
  const a = s.alerts.filter((x) => ids.some((id) => x.id === id || x.id.startsWith(id))).map((x) => levelClass(x.level));
  if (a.includes("critical")) return "critical";
  if (a.includes("watch")) return "watch";
  if (a.length) return "info";
  return "healthy";
}

// Platform helpers.
const winHost = (s) => hostName(s) === "Windows";
/** System volume as data ("C:", "/"): for API strings and ids. */
const sysRaw = (s) => s.storage?.system_volume_name || "C:";
/** System volume inside a sentence: "C:", or "the system disk (/)" where there is no letter. */
const sysName = (s) => (s.storage?.c?.letter || /^[A-Z]:$/.test(sysRaw(s)) ? sysRaw(s) : t("disk.sysRef", { name: sysRaw(s) }));
/** System volume as a heading: "C:", "System disk (/)". */
const sysHead = (s) => (s.storage?.c?.letter || /^[A-Z]:$/.test(sysRaw(s)) ? sysRaw(s) : t("disk.sysTitle", { name: sysRaw(s) }));
/** Alert id of the system volume's free-space rule ("disk-free-C", "disk-free-root"). */
const diskAlert = (s) => `disk-free-${s.storage?.c?.letter || s.storage?.c?.id || "C"}`;
const diskApi = (s) => (winHost(s) ? `GetDiskFreeSpaceExW(${sysRaw(s)}\\)` : `statvfs(${sysRaw(s)})`);
const volName = (v) => (v.letter ? `${v.letter}:` : v.mount || v.label || v.id || "?");
const isSystemVol = (s, v) => v.system === true || (!!v.letter && `${v.letter}:` === sysRaw(s));
/** Consumer name; the host block is "everything else", or "used space" when it is the only block. */
const consumerLabel = (s, c) => {
  if (c.kind !== "windows" && c.kind !== "host") return c.label;
  const alone = (s.storage?.consumers || []).filter((x) => x.bytes > 0).length === 1;
  return t(alone ? "hero.used" : "hero.rest", { name: sysName(s) });
};
const kindLabel = (k) => (["alert", "action", "scan", "system"].includes(k) ? t(`kind.${k}`) : k);
// Recommendations whose estimate is disk space on the system volume.
const DISK_PLANS = ["CompactVhdx", "DeleteStaleSwap", "CacheClean", "CleanerAuto", "HiberfilOff"];
const diskPlans = (s) => s.recommendations.filter((r) => r.est_bytes && r.available && DISK_PLANS.includes(r.kind?.type));

async function loadHistory(keys, range = app.range, points = 200) {
  const id = `${keys}|${range}`;
  const cached = hist[id];
  if (cached && Date.now() - cached.at < 60000) return cached.data;
  try {
    const r = await api(`/api/history?key=${encodeURIComponent(keys)}&range=${range}&points=${points}`);
    hist[id] = { at: Date.now(), data: r.series };
    return r.series;
  } catch {
    return {};
  }
}

const rangeLabel = () => t(`range.${app.range}`);
/** Length of each chart time range (ms). */
const RANGE_MS = { "1h": 3600e3, "24h": 86400e3, "7d": 7 * 86400e3, "30d": 30 * 86400e3, "90d": 90 * 86400e3 };
/** Shades for stacked bars, darkest first; the free remainder is --s4. */
const SHADES = ["var(--s1)", "var(--sh2)", "var(--s2)", "var(--sh4)", "var(--s3)", "var(--sh6)", "var(--sh7)", "var(--sh8)", "var(--sh9)"];
/** Worst live alert among ids (exact or prefix), or undefined. */
function worstAlert(s, ids) {
  const order = { critical: 0, watch: 1, info: 2 };
  return s.alerts.filter((x) => ids.some((id) => x.id === id || x.id.startsWith(id))).sort((a, b) => (order[levelClass(a.level)] ?? 3) - (order[levelClass(b.level)] ?? 3))[0];
}
/** Card pill that says why: the worst alert's title, or "Healthy". */
const reasonPill = (s, ids) => {
  const a = worstAlert(s, ids);
  return a ? `<span class="pill ${levelClass(a.level)}">${statusIcon(a.level)}<span class="sr-only">${esc(levelLabel(a.level))}: </span>${esc(a.title)}</span>` : pill("healthy");
};
/**
 * A value that an open alert is about, shown as a pill of that alert's level
 * (its title on hover), so the table agrees with the tab badge and Needs attention.
 */
function alertMark(s, id, text) {
  const a = s.alerts.find((x) => x.id === id);
  return a ? `<span title="${esc(a.title)}">${pill(a.level, text)}</span>` : text;
}

/** Level of the system volume's free space: its alert, else amber below the storage aim (like its health bar). */
function diskLevel(s) {
  const lvl = levelOf(s, [diskAlert(s)]);
  if (lvl !== "healthy") return lvl;
  const h = s.health.find((x) => x.key === "storage");
  return h?.value != null && h?.target != null && h.value < h.target ? "watch" : "healthy";
}

/** A data source that is not answering (module "system", info) is shown neutral, not as a teal finding. */
const alertLevel = (a) => (a.module === "system" && levelClass(a.level) === "info" ? "neutral" : a.level);

/** Tab that holds the next step of the briefing. */
function nextTab(next) {
  const id = next.alert || "";
  if (/^(reclaim-|vm-cache|stale-swap|docker-reclaim)/.test(id)) return "actions";
  if (id === "wsl-swap") return "processes";
  return moduleTab(next.module);
}

// ---------- public hooks ----------
const SKELETONS = {
  command: `<div class="hero-frame"><div class="hero"><div class="panel"><div class="skel" style="height:240px"></div></div><div class="hero-scene"></div><div class="panel"><div class="skel" style="height:200px"></div></div></div></div>
    <div class="grid row-2"><div class="card"><div class="skel" style="height:420px"></div></div><div class="stack"><div class="card"><div class="skel" style="height:180px"></div></div><div class="card"><div class="skel" style="height:200px"></div></div></div></div>`,
  storage: `<div class="card"><div class="skel" style="height:24px;width:40%"></div><div class="skel" style="height:220px;margin-top:14px"></div></div>
    <div class="card section-gap"><div class="skel" style="height:160px"></div></div>`,
  memory: `<div class="grid cols-3"><div class="card"><div class="skel" style="height:260px"></div></div><div class="card span-2"><div class="skel" style="height:260px"></div></div></div>`,
  processes: `<div class="card"><div class="skel" style="height:36px;width:60%"></div>${'<div class="skel" style="height:22px;margin-top:10px"></div>'.repeat(8)}</div>`,
  battery: `<div class="grid row-hw"><div class="card"><div class="skel" style="height:240px"></div></div><div class="card"><div class="skel" style="height:240px"></div></div></div>`,
  actions: `<div class="card">${'<div class="skel" style="height:72px;margin-top:10px"></div>'.repeat(3)}</div>`,
  log: `<div class="card"><div class="skel" style="height:36px;width:50%"></div>${'<div class="skel" style="height:22px;margin-top:10px"></div>'.repeat(10)}</div>`,
};

/** Static loading placeholder shaped like the tab (no shimmer loop). */
export function skeleton(tab) {
  const el = $(`#view-${tab}`);
  if (el.innerHTML) return;
  el.setAttribute("aria-busy", "true");
  el.innerHTML = `<p class="sr-only" role="status">${esc(t("cc.loading", { what: t(`tab.${tab}`) }))}</p>${SKELETONS[tab] || SKELETONS.storage}`;
}

/** Error state when the daemon never answered: cause + one action. */
export function offline(tab, host) {
  const el = $(`#view-${tab}`);
  const html = `<div class="card"><div class="state error big-state" role="alert">${icon.critical}<div><b>${esc(t("cc.offlineTitle", { host }))}</b><br>
    <span>${esc(t("cc.offlineBody"))}</span><div style="margin-top:12px"><button class="btn dark" type="button" id="reload-btn">${icon.refresh} ${esc(t("cc.reload"))}</button></div></div></div></div>`;
  if (el._html === html) return;
  el._html = html;
  el.innerHTML = html;
  el.removeAttribute("aria-busy");
  $("#reload-btn", el).onclick = () => location.reload();
}

export function onEnter(tab) {
  if (tab === "processes") loadProcesses();
}

export function onRange() {
  for (const k of Object.keys(hist)) delete hist[k];
  document.querySelectorAll("[data-hist]").forEach((el) => (el._key = null));
  if (app.state) render(app.tab, app.state);
}

export function onResize() {
  document.querySelectorAll(".hero-scene").forEach((el) => (el._sig = null));
  document.querySelectorAll("[data-hist]").forEach((el) => (el._key = null));
  if (app.state) render(app.tab, app.state);
}

/** Drop every rendered view (after a language switch) so the next render rebuilds it. */
export function reset() {
  document.querySelectorAll(".view").forEach((v) => {
    v.innerHTML = "";
    v._html = null;
  });
  for (const k of Object.keys(hist)) delete hist[k];
  log._at = 0;
  log._data = null;
}

export function render(tab, s) {
  const root = $(`#view-${tab}`);
  if (root.getAttribute("aria-busy")) { root.innerHTML = ""; root._html = null; root.removeAttribute("aria-busy"); }
  ({ command, storage, memory, processes, battery, actions, log })[tab]?.(s, root);
  const p = platform(s);
  document.getElementById("machine-chip").textContent = [p.host, p.guest, s.distro, archName(p.arch)].filter(Boolean).join(" · ");
}

/** Draw a history chart once per range/key (not on every poll). */
function histChart(el, keys, series, opts) {
  if (!el) return;
  const sig = `${keys}|${app.range}|${el.clientWidth}|${opts.height}|${opts.label || ""}|${opts.gate}`;
  if (el._key === sig) return;
  el._key = sig;
  // gate === false: not enough history yet for this chart to mean anything.
  if (opts.gate === false) {
    el.innerHTML = `<div class="empty-chart">${esc(opts.emptyText)}</div>`;
    markCollecting(el);
    return;
  }
  return loadHistory(keys).then((data) => {
    const ser = series.map((x, i) => ({ name: x.name, color: x.color || SERIES[i], points: (data[x.key] || []).map((p) => [p[0], x.map ? x.map(p[1]) : p[1]]) }));
    // The x axis is the selected range, ending now.
    const now = Date.now();
    lineChart(el, ser, { ...opts, span: RANGE_MS[app.range] ? [now - RANGE_MS[app.range], now] : undefined });
    markCollecting(el);
  });
}

/** A card whose only chart is still collecting is one line tall (`.collecting`). */
function markCollecting(el) {
  const card = el.closest(".card");
  if (card && card.querySelectorAll(".chart-box[data-hist]").length === 1) card.classList.toggle("collecting", !!el.querySelector(".empty-chart"));
}

// ---------- command center ----------
// Order follows the README's three questions: what needs action and where the
// storage and memory go (hero), then approvals, then the free-space trend,
// then activity and scheduled checks.
function command(s, root) {
  if (!root.querySelector("#cc-hero")) {
    root.innerHTML = `
      <section class="hero-frame" id="cc-hero" aria-label="${esc(t("cc.briefing"))}"><div class="hero">
        <div class="hero-left"><div class="panel" id="cc-brief"></div></div>
        <div class="hero-mid"><div class="hero-scene" id="cc-scene"></div><ol class="hero-legend" id="cc-legend" aria-label="${esc(t("hero.legend"))}"></ol></div>
        <div class="hero-right"><div class="panel" id="cc-gauge"></div></div>
        <div class="hero-health"><div class="panel" id="cc-health"></div></div>
      </div></section>
      <div class="grid row-2"><div class="stack" id="cc-left"><div class="card" id="cc-approvals"></div></div>
        <div class="stack" id="cc-right"><div class="card" id="cc-trend"></div><div class="card" id="cc-maint"></div></div></div>
      <div id="cc-below"><div class="card section-gap" id="cc-activity"></div></div>`;
  }
  ccBrief(s, $("#cc-brief"));
  ccScene(s, $("#cc-scene"));
  ccGauge(s, $("#cc-gauge"));
  ccHealth(s, $("#cc-health"));
  balanceHero();
  ccApprovals(s, $("#cc-approvals"));
  ccTrend(s, $("#cc-trend"));
  ccMaint(s, $("#cc-maint"));
  ccActivity(s, $("#cc-activity"), placeActivity());
  bindGo(root);
}

const HEALTH_KEYS = ["storage", "memory", "battery"];
/** Small healthy mark in front of a quiet line. */
const statusIconInline = () => `<span class="ic-inline healthy" aria-hidden="true">${icon.healthy}</span>`;

function healthBars(s) {
  const noBat = s.battery?.data?.present === false;
  return s.health.filter((h) => !(h.key === "battery" && noBat)).map((h) => {
    const known = HEALTH_KEYS.includes(h.key);
    const w = h.value == null ? 0 : Math.min(100, h.value);
    let lvl = h.level === "n/a" ? "info" : levelClass(h.level);
    // Below the aim but above the alert threshold: amber, and the text says so.
    const below = lvl === "healthy" && h.value != null && h.target != null && h.value < h.target;
    if (below) lvl = "watch";
    const label = known ? t(`health.${h.key}`) : h.label;
    const value = h.value == null ? t("health.na") : known ? t(`health.${h.key}Val`, { v: num(h.value, 1) }) : h.value_label;
    const target = h.target != null ? t(below ? "health.belowAim" : "health.target", { v: num(h.target, 0) }) : h.target_label;
    const source = h.key === "storage" ? diskApi(s) : h.key === "memory" ? s.memory?.host?.source : s.battery?.source;
    return `<div class="hbar"><div class="hbar-top"><span>${esc(label)}${h.level !== "n/a" && levelClass(h.level) !== "healthy" ? ` <span class="sr-only">(${esc(levelLabel(h.level))})</span>` : ""}</span><span><b ${src(source, s.now)}>${esc(value)}</b> <span class="muted small">· ${esc(target)}</span></span></div>
      <div class="hbar-track" aria-hidden="true"><div class="hbar-fill ${lvl}" style="width:${w}%"></div>${h.target != null ? `<div class="hbar-target" style="left:calc(${Math.min(100, h.target)}% - 1px)"></div>` : ""}</div></div>`;
  }).join("");
}

function ccBrief(s, el) {
  const b = s.briefing;
  const next = b.next;
  // One list: every active alert, worst first; each row opens its tab.
  const shown = s.alerts.slice(0, 5);
  const more = s.alerts.length - shown.length;
  // The last line says what to do first and links to where it is done.
  const lines = b.lines.map((l, i) => (next && i === b.lines.length - 1
    ? `<p class="next-step ${levelClass(next.level)}"><a href="#/${nextTab(next)}">${prose(l)}</a></p>`
    : `<p>${prose(l)}</p>`)).join("");
  setHTML(el, `
    <div class="card-head" style="margin-bottom:0"><h2 class="brief-title">${esc(t("cc.briefing"))}</h2><span class="spacer"></span>${infoBtn(t("cc.briefTip"))}</div>
    <div class="brief-text">${lines}</div>
    <h3 class="sub-head"><span>${esc(t("cc.attention"))}${s.alerts.length ? ` <span class="muted small" style="font-weight:400">(${s.alerts.length})</span>` : ""}</span>${s.alerts.length ? `<a href="#/actions">${esc(t("tab.actions"))}</a>` : ""}</h3>
    ${shown.length ? `<ul class="attn-list">${shown.map((a) => `<li><a class="attn ${levelClass(alertLevel(a))}" href="#/${moduleTab(a.module)}"><span class="ic" aria-hidden="true">${statusIcon(alertLevel(a))}</span><span class="txt"><b>${prose(a.title)}</b><span class="sr-only">${esc(levelLabel(alertLevel(a)))}. </span><span data-label="${esc(a.title)}" ${src(a.technical ? `${a.source} · ${a.technical}` : a.source, s.now)}>${prose(a.detail)}</span></span></a></li>`).join("")}</ul>
      ${more > 0 ? `<p class="small" style="margin:8px 0 0"><a href="#/log">${esc(t("common.more", { n: more }))}</a></p>` : ""}`
      // The briefing already says "Nothing needs action today": one quiet line, not a second box.
      : `<p class="small muted attn-none">${statusIconInline()}${esc(t("cc.allClearSub"))}</p>`}
    <div class="brief-meta">${esc(t("cc.briefMeta", { time: b.time, n: b.signals }))}</div>`);
}

/**
 * Health bars in their own panel: beside the briefing's column under the
 * memory gauge on wide screens, so the hero's columns end level.
 */
function ccHealth(s, el) {
  setHTML(el, `<h2 class="brief-title">${esc(t("cc.health"))}</h2><div class="hbars">${healthBars(s)}</div>`);
}

/** Height of the health panel's own content (it is stretched to fill its cell). */
function healthNatural(el) {
  const kids = [el.querySelector(".brief-title"), ...el.querySelectorAll(".hbar")].filter(Boolean);
  const cs = getComputedStyle(el);
  return kids.reduce((a, k) => a + k.offsetHeight + (parseFloat(getComputedStyle(k).marginTop) || 0) + (parseFloat(getComputedStyle(k).marginBottom) || 0), 0)
    + parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom) + 2;
}

/**
 * Wide screens: the health panel goes under the briefing or under the memory
 * gauge, whichever leaves the two side columns closer in height (R1).
 */
function balanceHero() {
  const hero = $("#cc-hero .hero");
  if (!hero) return;
  const w = window.innerWidth;
  const set = (mode) => { hero.classList.toggle("health-left", mode === "left"); hero.classList.toggle("health-wide", mode === "wide"); };
  $("#cc-gauge").style.minHeight = "";
  if (w <= 980) return set("");
  const gap = parseFloat(getComputedStyle(hero).rowGap) || 16;
  const L = briefNatural($("#cc-brief")), Hh = healthNatural($("#cc-health")), G = gaugeNatural();
  // The drawing stretches to any height, so only the side columns can show blank.
  if (w <= 1240) {
    // Two columns: briefing | drawing over health | gauge, or health under the
    // briefing with the gauge on a full row below.
    const S = 360 + ($("#cc-legend").offsetHeight || 0);
    const split = Math.max(0, S - L) + Math.abs(Hh - G);
    const under = Math.max(0, S - (L + gap + Hh));
    return set(under <= split ? "left" : "");
  }
  // Three columns. Health under the gauge, under the briefing, or as a wide row
  // under the briefing and the drawing (bars side by side, gauge spanning).
  const S = 430, Sw = 260, Hw = healthWide($("#cc-health"));
  const opt = (left, right, mid) => { const H = Math.max(left, right, mid); return (H - left) + (H - right); };
  const blank = {
    "": opt(L, G + gap + Hh, S),
    left: opt(L + gap + Hh, G, S),
    wide: (() => { const H = Math.max(Math.max(L, Sw) + gap + Hw, G); return (H - G) + (H - gap - Hw - L); })(),
  };
  const mode = Object.entries(blank).sort((a, b) => a[1] - b[1])[0][0];
  set(mode);
  // Gauge over health beside a much taller briefing (many alerts): part of
  // the spare height (a fifth) goes to the gauge panel (its content centred), the rest
  // spreads evenly around the health bars, so no band of blank grows large (R1).
  const spare = mode === "" ? L - (G + gap + Hh) : 0;
  $("#cc-gauge").style.minHeight = spare > 80 ? `${Math.round(G + spare / 5)}px` : "";
}

/** Height of the briefing's own content (it may be stretched to fill its row). */
function briefNatural(el) {
  const cs = getComputedStyle(el);
  const kids = [...el.children].filter((k) => k.offsetHeight);
  // The "Made by fixed rules" line may be pushed down (margin-top: auto); count its normal 12 px.
  const margins = kids.reduce((a, k) => a + (k.classList.contains("brief-meta") ? 12 : (parseFloat(getComputedStyle(k).marginTop) || 0)) + (parseFloat(getComputedStyle(k).marginBottom) || 0), 0);
  return kids.reduce((a, k) => a + k.offsetHeight, 0) + margins + parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom) + 2;
}

/** Height of the health panel with its bars side by side (the wide row). */
function healthWide(el) {
  const title = el.querySelector(".brief-title");
  const bars = [...el.querySelectorAll(".hbar")];
  const cs = getComputedStyle(el);
  const tallest = Math.max(0, ...bars.map((b) => b.offsetHeight + (parseFloat(getComputedStyle(b).marginTop) || 0) + (parseFloat(getComputedStyle(b).marginBottom) || 0)));
  return (title?.offsetHeight || 0) + 2 + tallest + parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom) + 2;
}

/** Height of the gauge panel's own content (it may be stretched to fill its cell). */
function gaugeNatural() {
  const el = $("#cc-gauge");
  const head = el.querySelector(".card-head"), body = el.querySelector(".gauge-body");
  if (!head || !body) return el.offsetHeight;
  const cs = getComputedStyle(el);
  const kids = [...body.children].reduce((a, k) => a + k.offsetHeight, 0);
  const inner = getComputedStyle(body).display === "grid" ? Math.max(...[...body.children].map((k) => k.offsetHeight)) : kids + 10;
  return head.offsetHeight + (parseFloat(getComputedStyle(head).marginBottom) || 0) + inner + parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom) + 2;
}

function heroConsumers(s) {
  const st = s.storage;
  return (st.consumers || []).map((c) => {
    const out = { ...c, label: consumerLabel(s, c) };
    if (c.key.startsWith("wsl:")) {
      const d = st.distros.find((x) => `wsl:${x.name}` === c.key);
      if (d?.used_bytes != null) out.usedBytes = d.used_bytes;
    }
    if (c.key === "docker" && st.docker?.used_bytes != null) out.usedBytes = st.docker.used_bytes;
    Object.assign(out, calloutText(out, st.distros));
    if (c.key === "docker" && st.docker?.host_bytes != null) out.sub = st.docker?.used_bytes != null ? t("hero.onHostReal", { v: bytes(c.bytes), real: bytes(st.docker.used_bytes) }) : t("hero.onHost", { v: bytes(c.bytes) });
    return out;
  });
}

function ccScene(s, el) {
  const c = s.storage.c;
  if (!c) return;
  const sig = `${s.storage.ts}|${el.clientWidth}|${el.clientHeight}|${s.alerts.map((a) => a.id + a.level).join()}`;
  if (el._sig === sig) return;
  el._sig = sig;
  const levels = { disk: levelOf(s, [diskAlert(s), "disk-full-soon"]), docker: levelOf(s, ["docker-reclaim"]) };
  for (const d of s.storage.distros) levels[`wsl:${d.name}`] = levelOf(s, [`reclaim-${d.name}`, `virtual-headroom-${d.name}`]);
  levels.swap = levelOf(s, ["stale-swap"]);
  // The slab's pin marks the dotted free strip: it is named for what it shows.
  const sub = t("hero.freeAmount", { free: bytes(c.free), pct: pct((c.free / c.total) * 100) });
  renderHero(el, { total: c.total, consumers: heroConsumers(s), levels, diskLabel: t("hero.freeLabel", { name: sysName(s) }), diskSub: sub, diskName: sysName(s) }, () => go("storage"), $("#cc-legend"));
}

/** Memory segments: Windows/WSL real/WSL cache/available with WSL, else in use/cache/free. */
function memSegments(s) {
  const m = s.memory;
  const w = m.host;
  if (feat("vmmem", s)) {
    const vm = m.derived.vm_claimed || 0;
    const real = Math.min(vm, m.derived.wsl_real_used || 0);
    return [
      { label: `${hostName(s)}: ${bytes(w.windows_only)}`, value: w.windows_only || 0, color: "var(--s1)", name: hostName(s), source: t("mem.hostMinusVm") },
      { label: `${t("mem.seg.wslReal")}: ${bytes(real)}`, value: real, color: "var(--s2)", name: t("mem.seg.wslReal"), source: m.wsl?.source || "/proc/meminfo" },
      { label: t("mem.segLabel.wslCache", { v: bytes(vm - real) }), value: Math.max(0, vm - real), color: "var(--s3)", name: t("mem.seg.wslCache"), source: m.derived?.source },
      { label: `${t("mem.seg.available")}: ${bytes(w.available)}`, value: w.available || 0, color: "var(--s4)", name: t("mem.seg.available"), source: w.source },
    ];
  }
  // Without WSL: in use (total − available) and free (available). The file
  // cache is part of free (the system drops it when apps need RAM), so it is
  // said under "free", never drawn as used.
  const cache = Math.min(w.cached || 0, w.available || 0);
  return [
    { label: `${t("mem.seg.inUse")}: ${bytes(w.in_use)}`, value: w.in_use || 0, color: "var(--s1)", name: t("mem.seg.inUse"), source: w.source },
    { label: `${t("mem.seg.available")}: ${bytes(w.available)}`, value: w.available || 0, color: "var(--s4)", name: t("mem.seg.available"), source: w.source, cache },
  ];
}

/** Segments drawn on the gauge: everything except the "available"/"free" remainder. */
const gaugeSegs = (s) => memSegments(s).slice(0, feat("vmmem", s) ? 3 : 1);

function ccGauge(s, el) {
  const m = s.memory;
  const w = m.host;
  if (w?.total == null) return setHTML(el, unavailable(s.modules.host_fast, t("tab.memory")));
  const vm = feat("vmmem", s);
  const [n, u] = bytesParts(w.in_use, "GiB");
  // The legend matches the gauge segments; "free" is said once, in the caption.
  const stats = gaugeSegs(s).map((g) => [`${swatch(g.color)}${esc(g.name)}`, bytes(g.value), g.source, g.name]);
  // Without WSL the cache is the part of "free" the system can drop: listed with the free swatch.
  const freeSeg = memSegments(s).find((g) => g.cache);
  if (!vm && freeSeg) stats.push([`${swatch("var(--s4)")}${esc(t("mem.seg.cacheOfFree"))}`, bytes(freeSeg.cache), w.source, t("mem.seg.cacheOfFree")]);
  // Swap is memory too: shown when the machine has it (not drawn on the gauge, which is RAM).
  if (!vm && w.swap_total) stats.push([esc(t("mem.swapUsed")), `${bytes(w.swap_used || 0)} <small class="muted">${esc(t("common.of", { total: bytes(w.swap_total) }))}</small>`, w.source, t("mem.swapUsed")]);
  const free = t("mem.freeOf", { free: bytes(w.available), total: bytes(w.total), pct: pct((w.available / w.total) * 100) });
  // Gauge, its 0 / total scale and the caption form one block, so they stay
  // together at every width; the legend sits beside it (or under it).
  setHTML(el, `
    <div class="card-head" style="margin-bottom:4px">${titleLink("memory", t("mem.now"), "h2", "brief-title")}<span class="spacer"></span>${infoBtn(t(vm ? "mem.nowTipWsl" : "mem.nowTip", { host: hostName(s) }))}</div>
    <div class="gauge-body"><div class="gauge-block">
      <div class="gauge-wrap chart-box">${gauge(gaugeSegs(s), w.total, { label: `${t("chart.gauge")}: ${bytes(w.in_use)} / ${bytes(w.total)}` })}
        <div class="gauge-center"><div class="num" data-label="${esc(t("mem.seg.inUse"))}" ${src(w.source, m.ts)}>${n}</div><div class="unit">${esc(t("mem.usedOf", { unit: u, total: bytes(w.total) }))}</div></div>
      </div>
      <div class="gauge-scale" aria-hidden="true"><span>0</span><span>${esc(bytes(w.total))}</span></div>
      <div class="small gauge-cap">${swatch("var(--s4)")} <span ${src(w.source, m.ts)}>${esc(free)}</span></div>
    </div>
    <div class="mini-stats" style="grid-template-columns:repeat(${stats.length},minmax(0,1fr))">
      ${stats.map(([k, v, source, name]) => `<div><div class="k">${k}</div><div class="v" data-label="${esc(name)}" ${src(source, m.ts)}>${v}</div></div>`).join("")}
    </div></div>`);
}

/** The plan's own warning (why the risk is high), shown on the card itself. */
const warnLine = (r) => (r.warning ? `<div class="small plan-warn">${icon.critical}<span>${prose(r.warning)}</span></div>` : "");
/** One icon per kind of fix, so rows can be told apart at a glance. */
const PLAN_ICONS = [["compact-vhdx:docker", "docker"], ["compact", "disk"], ["sparse", "shrink"], ["wslconfig", "chip"], ["docker", "docker"], ["hiberfil", "moon"], ["pagefile", "layers"], ["cache-clean", "box"], ["delete-stale-swap", "trash"], ["cleaner", "trash"]];
const planIcon = (r) => icon[PLAN_ICONS.find(([p]) => r.id.startsWith(p))?.[1]] || icon.doc;

/**
 * One suggested fix, the same everywhere (Command center, Suggested fixes, Memory):
 * icon, then title with its status chips, an optional summary, one meta line
 * (estimate · risk · undo), the plan's own warning; the button sits on the right,
 * centred on the row. `top` is the highlighted (largest) fix; `primary` gives it
 * the dark button (one primary per card).
 */
function fixRow(s, r, { top = false, primary = false, summary = false, biggest = false, heading = "h4" } = {}) {
  const chips = [
    biggest ? `<span class="tag">${esc(t("ap.biggest"))}</span>` : "",
    r.manual ? `<span class="tag">${esc(t("ac.manual"))}</span>` : "",
    r.needs_wsl_shutdown ? pill("critical", t("ap.stopsWsl")) : "",
    // Same chip for every fix that needs admin rights (manual steps included).
    // The same words as the Review dialog's flag, manual steps included.
    r.needs_admin ? pill("watch", t(winHost(s) ? "review.admin" : "review.adminGeneric")) : "",
  ].filter(Boolean).join("");
  // One meta line, starting with a capital like every other line.
  const meta = capFirst([r.est_label, riskLabel(r.risk), t(r.reversible ? "ac.reversible" : "ac.irreversible")].filter(Boolean).join(" · "));
  const held = !r.available && !r.manual ? `<div class="small muted fix-held">${icon.info}<span>${esc(r.unavailable_reason || t("review.unavailable"))}</span></div>` : "";
  const label = t(r.manual ? "ac.howTo" : "common.review");
  return `<article class="fix${top ? " top" : ""}">
    <div class="thumb" aria-hidden="true">${planIcon(r)}</div>
    <div class="fix-body">
      <div class="fix-title"><${heading} class="title">${prose(r.title)}</${heading}>${chips ? `<span class="tags">${chips}</span>` : ""}</div>
      ${summary ? `<div class="small muted">${prose(r.summary)}</div>` : ""}
      <div class="small fix-meta">${prose(meta)}</div>${warnLine(r)}${held}
    </div>
    <button class="btn sm${primary ? " dark" : ""}" type="button" data-review="${esc(r.id)}" aria-label="${esc(`${label}: ${r.title}`)}">${esc(label)}</button>
  </article>`;
}

/** Fixes listed under the top one on the Command center (about the height of trend + checks). */
const SHOWN_FIXES = 4;

function ccApprovals(s, el) {
  const recs = s.recommendations.filter((r) => !r.manual);
  const avail = recs.filter((r) => r.available);
  // Lead with the plan that frees the most; the tag says so only when it is true.
  const sized = avail.filter((r) => r.est_bytes);
  const top = sized.length ? sized.reduce((a, b) => (b.est_bytes > a.est_bytes ? b : a)) : avail[0];
  const rest = avail.filter((r) => r !== top);
  const name = sysName(s);
  // One count from the daemon (tab badge, this line and the "N more" link agree).
  const k = fixCounts(s);
  const parts = [t("ap.ready", { n: k.ready })];
  if (k.manual) parts.push(t("ap.byHand", { n: k.manual }));
  if (k.held) parts.push(t("ap.held", { n: k.held }));
  if (s.reclaim_estimate && diskPlans(s).length) parts.push(t("ap.toFree", { v: bytes(s.reclaim_estimate), name }));
  const sub = k.total || k.held ? parts.join(" · ") : t("ap.none");
  const shown = top ? 1 + Math.min(rest.length, SHOWN_FIXES) : 0;
  const more = k.total - shown;
  setHTML(el, `
    <div class="card-head">${titleLink("actions", t("ap.title"))}${infoBtn(t("kpi.reclaimSrc"))}<span class="spacer"></span><span class="card-sub" ${s.reclaim_estimate ? src(t("kpi.reclaimSrc"), s.storage.ts) : ""}>${esc(sub)}</span></div>
    ${top ? `<div class="fix-list">${fixRow(s, top, { top: true, primary: true, summary: true, biggest: !!top.est_bytes && sized.length > 1 })}${rest.slice(0, SHOWN_FIXES).map((r) => fixRow(s, r)).join("")}</div>`
      : stateBox(icon.healthy, t("ac.noneAvail"), "")}
    ${more > 0 ? `<p class="small" style="margin:10px 0 0"><a href="#/actions">${esc(t("ap.more", { n: more }))}</a></p>` : ""}
    ${k.total || k.held ? `<p class="foot-note">${icon.shield}<span>${esc(t("ap.footer", { n: graceSeconds(s) }))}</span></p>` : ""}`);
}

function ccTrend(s, el) {
  const name = sysName(s);
  const ex = s.extras || {};
  const enough = ex.history_hours >= 6;
  // Under 6 hours the chart's own empty state says it all, once (with minutes under an hour).
  const proj = ex.disk_full_days != null ? t("kpi.fullIn", { n: num(ex.disk_full_days, 0) }) : enough ? t("kpi.notFalling") : "";
  const title = t("cc.trend", { name, range: rangeLabel() });
  if (!el.querySelector("#cc-trend-line")) {
    el.innerHTML = `<div class="card-head"><h3 class="card-title" id="cc-trend-title"></h3><span class="spacer"></span></div>
      <div class="delta-row small" id="cc-trend-proj"></div><div class="chart-box" data-hist id="cc-trend-line" style="margin-top:8px"></div>`;
  }
  $("#cc-trend-title").innerHTML = `<a href="#/storage">${esc(title)}</a>`;
  const lvl = levelOf(s, ["disk-full-soon"]);
  // The free figure is on the drawing above; this line only says where it is heading.
  setHTML($("#cc-trend-proj"), ex.disk_full_days != null ? pill(lvl === "healthy" ? "info" : lvl, proj) : proj ? `<span class="muted">${esc(proj)}</span>` : "");
  $("#cc-trend-proj").hidden = !proj;
  // The chart loads after the first render; place Recent activity again once it is drawn.
  histChart($("#cc-trend-line"), "sys.free", [{ key: "sys.free", name: t("kpi.freeSeries", { name }), color: "var(--s1)" }], { height: 150, fmt: (v) => bytes(v), kind: "bytes", label: title, emptyText: enough ? null : collectingTrend(ex), gate: enough })
    ?.then(() => { if (app.tab === "command" && app.state) ccActivity(app.state, $("#cc-activity"), placeActivity()); });
}

/** The free-space trend's empty state: one line with the history so far (minutes under an hour). */
const collectingTrend = (ex) => t("chart.collectingTrendHave", { have: histSpan(ex.history_hours) });

/** How much history there is, in words: "12 min" under an hour, else "3.5 h". */
const histSpan = (hours) => (hours == null || hours < 1 ? t("dur.minN", { n: Math.max(1, Math.round((hours || 0) * 60)) }) : t("dur.hourN", { n: num(hours, 1) }));

/** Height of an element's content, measured top-down (independent of grid stretching). */
function naturalHeight(el) {
  // A stack is its cards plus the gaps between them (its last card may be stretched).
  if (el.classList.contains("stack")) {
    const kids = [...el.children].filter((k) => !k.hidden);
    return kids.reduce((a, k) => a + naturalHeight(k), 0) + Math.max(0, kids.length - 1) * (parseFloat(getComputedStyle(el).rowGap) || 0);
  }
  const last = el.lastElementChild;
  if (!last) return 0;
  const cs = getComputedStyle(el);
  return last.getBoundingClientRect().bottom - el.getBoundingClientRect().top + parseFloat(cs.paddingBottom) + parseFloat(cs.borderBottomWidth);
}

/**
 * Recent activity goes under the fixes when the fixes are much shorter than the
 * trend and scheduled checks beside them (DESIGN.md R1), with as many rows as
 * fit. With too few events to fill that space (a new install), Scheduled
 * checks go under the fixes instead and Recent activity takes a full row, or
 * it simply takes a full row: whichever leaves the least blank. Returns the
 * row count.
 */
function placeActivity() {
  const act = $("#cc-activity"), left = $("#cc-left"), below = $("#cc-below");
  const right = $("#cc-right"), maint = $("#cc-maint"), trend = $("#cc-trend");
  const twoCols = window.innerWidth > 980;
  // Modes: "left" (activity under the fixes), "below" (activity full row),
  // "swap" (checks under the fixes, activity full row), "cross" (checks under
  // the fixes, activity under the trend).
  const put = (mode) => {
    const checksLeft = mode === "swap" || mode === "cross";
    if (checksLeft ? maint.parentElement !== left || maint.previousElementSibling !== $("#cc-approvals") : maint.parentElement !== right || maint.previousElementSibling !== trend) {
      if (checksLeft) $("#cc-approvals").after(maint); else trend.after(maint);
    }
    const home = mode === "left" ? left : mode === "cross" ? right : below;
    if (act.parentElement !== home || act !== home.lastElementChild) home.appendChild(act);
    act.classList.toggle("section-gap", home === below);
    placeActivity.mode = mode;
  };
  if (!twoCols) { put("below"); return 8; }
  // Decide once the trend card has its real height (its chart loads after the first render).
  if (!trend.querySelector("svg.axis, .empty-chart")) { if (!placeActivity.mode) put("below"); return 8; }
  const gap = parseFloat(getComputedStyle(right).rowGap) || 16;
  const rowH = act.querySelector("tbody tr")?.offsetHeight || 48;
  const head = 100;
  const have = Math.max(1, foldNotices(activityRows(app.state || { events: [] })).length);
  const F = naturalHeight($("#cc-approvals")), T = naturalHeight(trend), M = naturalHeight(maint);
  const room = T + gap + M - F - gap;
  const fit = Math.min(8, Math.floor((room - head) / rowH));
  const blank = { below: Math.abs(F - (T + gap + M)), swap: Math.abs(F + gap + M - T) };
  // Under the fixes: as many rows as fit (at least three), or every event when
  // there are three or fewer; a card taller than the room leaves the blank in
  // the other column, so it counts either way.
  const leftRows = have <= 3 ? have : fit >= 3 ? Math.min(have, fit) : 0;
  if (leftRows) blank.left = Math.abs(room - (head + leftRows * rowH));
  // A few events: under the trend, with the checks under the fixes (the right
  // column is narrower, so its rows are counted a little taller).
  const crossRoom = F + gap + M - T - gap;
  const crossFit = have;
  if (have <= 3) blank.cross = Math.abs(crossRoom - (head + have * rowH * 1.3));
  // Decided once per width, language and number of fixes and events: the
  // heights measured depend on where the cards sit now, so deciding again on
  // every refresh would make the cards jump back and forth.
  const key = `${window.innerWidth}|${document.documentElement.lang}|${fixCounts(app.state || {}).total}|${Math.min(have, 9)}`;
  const best = Object.entries(blank).sort((a, b) => a[1] - b[1])[0][0];
  const mode = placeActivity.key === key && placeActivity.mode in blank ? placeActivity.mode : best;
  placeActivity.key = key;
  put(mode);
  return mode === "left" ? Math.max(leftRows, fit) : mode === "cross" ? crossFit : 8;
}

/**
 * System rows (Kestrel started, …), failures that need nothing from you (a
 * helper that recovers, a missing optional tool) and "data source unavailable"
 * alerts are plain facts: neutral, never the teal "finding" colour.
 */
const eventLevel = (e) => (levelClass(e.level) === "info" && (e.kind === "system" || e.error_code || /^module-/.test(e.ref || "")) ? "neutral" : e.level);

/** Recent activity: alerts, fixes and scans; system rows and "Resolved" rows stay in the Log. */
const activityRows = (s) => s.activity ?? s.events.filter((e) => e.kind !== "system" && !(e.kind === "alert" && levelClass(e.level) === "healthy"));

/** Below this, WSL holds nothing worth naming: the notes do not say "0 B is held". */
const HELD_MIN = 64 * 1024 * 1024;

/** Detail cells open in place to show the whole text (Recent activity and the Log). */
const openEvents = new Set();
function expandCell(id, text) {
  if (!text) return "";
  const open = openEvents.has(id);
  return `<button type="button" class="cell-btn ${open ? "open" : "ellipsis"}" data-ev="${esc(id)}" aria-expanded="${open}" title="${esc(open ? "" : text)}">${prose(text)}</button>`;
}
const detailCell = (e) => expandCell(String(e.id ?? e.ts), e.detail);

function ccActivity(s, el, rows = 8) {
  // The same one-row-per-alert folding and open/closed state as the bell: a
  // closed alert says when it ended, an open one what it says now.
  const row = ({ e, n, first }) => {
    // Alerts and failures can end; a finished fix or scan is just a fact.
    const tracked = e.kind === "alert" || ["critical", "watch"].includes(levelClass(e.level));
    const open = !tracked || rowOpen(e, s);
    const live = e.kind === "alert" && open ? liveAlert(e, s) : null;
    // The Level pill already says "Resolved"; the line under it says when.
    const state = !open ? (e.resolved_ts ? `<div class="small closed-line">${icon.healthy}${esc(t("act.endedAt", { time: hhmm(e.resolved_ts), ago: ago(e.resolved_ts) }))}</div>` : "")
      : live && live.title !== e.title ? `<div class="small" style="color:var(--ink-2)">${prose(t("notif.now", { title: live.title }))}</div>` : "";
    const rep = n > 1 ? ` <span class="muted small" style="font-weight:400"><span aria-hidden="true">${esc(t("notif.repeat", { n, time: hhmm(first) }))}</span><span class="sr-only">, ${esc(t("notif.repeatSr", { n, time: hhmm(first) }))}</span></span>` : "";
    return `<tr class="${open ? "" : "closed"}"><td class="muted s-meta" style="white-space:nowrap">${hhmm(e.ts)}<div class="small">${dateShort(e.ts)}</div></td><td class="s-meta">${esc(kindLabel(e.kind))}</td>
      <td class="s-main grow"><div style="font-weight:500">${prose(e.title)}${rep}</div><div class="muted small">${detailCell(e)}</div>${state}</td><td class="s-val">${open ? levelPill(e) : pill("neutral", t("notif.resolved"))}</td></tr>`;
  };
  setHTML(el, `
    <div class="card-head">${titleLink("log", t("act.title"))}<span class="spacer"></span><span class="card-sub">${esc(t("act.sub"))}</span></div>
    <div class="table-wrap"><table class="t stackable"><thead><tr><th>${esc(t("act.time"))}</th><th>${esc(t("act.kind"))}</th><th>${esc(t("act.event"))}</th><th>${esc(t("act.level"))}</th></tr></thead><tbody>
    ${foldNotices(activityRows(s)).slice(0, rows).map(row).join("") || `<tr><td colspan="4" class="muted s-main">${esc(t("act.empty"))}</td></tr>`}
    </tbody></table></div>`);
}

function ccMaint(s, el) {
  const today = new Date().toDateString();
  const stLabel = (x) => (x === "ok" ? t("mt.ok") : x === "failed" ? t("mt.failed") : x);
  setHTML(el, `
    <div class="card-head"><h3 class="card-title">${esc(t("mt.title"))}</h3><span class="spacer"></span><span class="card-sub">${esc(t("mt.sub"))}</span></div>
    ${s.maintenance.map((task) => {
      // The tile is the next run's date; the text says when it last ran and when it runs next.
      const when = task.running ? Date.now() : task.next_run || Date.now();
      const d = new Date(when);
      // A failure says what it needs in a few words ("needs smartmontools"),
      // the same words as the card it fills; the Log has the whole story.
      const status = task.error?.short || stLabel(task.status || "");
      const last = task.running ? t("mt.running") : task.last_run ? t("mt.last", { ago: ago(task.last_run), status }) : t("mt.never");
      const next = task.automatic ? t("mt.auto") : task.every_hours ? t("mt.next", { when: inFuture(task.next_run) }) : t("mt.manual");
      const tile = `${d.toLocaleDateString(locale(), { weekday: "long", day: "numeric", month: "long" })}`;
      // A calendar tile for the next run: month over day ("Dec / 1"), dark when it is today.
      const month = d.toLocaleDateString(locale(), { month: "short" }).replace(/\.$/, "");
      return `<div class="maint"><div class="date ${d.toDateString() === today ? "today" : ""}" title="${esc(t("mt.tile", { date: tile }))}"><span class="sr-only">${esc(t("mt.tile", { date: tile }))}</span><span aria-hidden="true">${esc(month)}</span><b aria-hidden="true">${d.getDate()}</b></div>
        <div class="body"><b>${esc(task.label)}</b><span class="muted small">${esc(`${last} · ${next}`)}</span></div>
        ${task.task !== "rollup" ? `<button class="btn sm" type="button" data-job="${esc(task.task)}" data-label="${esc(task.label)}" ${task.running ? "disabled" : ""} aria-label="${esc(`${t(task.running ? "common.running" : "common.runNow")}: ${task.label}`)}">${esc(t(task.running ? "common.running" : "common.runNow"))}</button>` : ""}</div>`;
    }).join("")}`);
}

// ---------- storage ----------
/** Largest folders as a tree: children under their parent, indented, biggest first. */
function folderTree(list, limit = 25) {
  const top = list.slice(0, limit);
  const paths = new Set(top.map((f) => f.path.toLowerCase()));
  const parentOf = (p) => {
    const i = p.lastIndexOf("\\");
    return i > 0 ? p.slice(0, i) : null;
  };
  const kids = new Map();
  const roots = [];
  for (const f of top) {
    let par = parentOf(f.path);
    while (par && !paths.has(par.toLowerCase())) par = parentOf(par);
    if (par) {
      const k = par.toLowerCase();
      if (!kids.has(k)) kids.set(k, []);
      kids.get(k).push(f);
    } else roots.push(f);
  }
  const out = [];
  const walk = (f, lvl) => {
    out.push({ ...f, lvl });
    (kids.get(f.path.toLowerCase()) || []).sort((a, b) => b.bytes - a.bytes).forEach((c) => walk(c, lvl + 1));
  };
  roots.sort((a, b) => b.bytes - a.bytes).forEach((f) => walk(f, 0));
  return out;
}

/** Daily change columns; drawn again when the card width changes (resize, layout). */
function drawGrowth(g, name) {
  if (!g._items || g._w === g.clientWidth) return;
  g._w = g.clientWidth;
  const sign = (v) => `${v >= 0 ? "+" : ""}${bytes(v)}`;
  columns(g, g._items, { height: 170, fmt: sign, label: t("st.growth", { name }) });
}

function storage(s, root) {
  if (!root.querySelector("#st-flow")) {
    root.innerHTML = `
      <div class="card" id="st-flow"></div>
      <div class="card section-gap" id="st-distros"></div>
      <div class="grid cols-2 section-gap" id="st-row"><div class="card" id="st-trend"></div>
        <div class="stack" id="st-side"><div class="card" id="st-docker"></div><div class="card" id="st-files"></div></div></div>
      <div class="grid cols-2 section-gap" id="st-scans"><div class="card fill-col" id="st-win"></div><div class="card fill-col" id="st-unix"></div></div>`;
  }
  const st = s.storage, c = st.c;
  if (!c) return setHTML($("#st-flow"), unavailable(s.modules.host_storage, t("tab.storage")));
  const name = sysName(s);
  const phys = st.physical;
  const ssd = s.disk_health?.data?.disks?.[0]?.nvme_health;
  // One stacked bar for the system volume, the same segments as the list under it.
  const cons = [...st.consumers].filter((x) => x.bytes > 0).sort((a, b) => b.bytes - a.bytes)
    .map((x, i) => ({ ...x, color: SHADES[i % SHADES.length], name: consumerLabel(s, x) }));
  const others = st.volumes.filter((v) => !isSystemVol(s, v));
  const physLine = [phys?.model, phys?.bus, ssd?.available ? t("st.wearShort", { pct: ssd.percentage_used }) : ""].filter(Boolean).join(" · ");
  const segs = [...cons.map((x) => ({ value: x.bytes, color: x.color, label: `${x.name}: ${bytes(x.bytes)}` })), { value: c.free, color: "var(--s4)", label: t("common.free", { v: bytes(c.free) }) }];
  setHTML($("#st-flow"), `
    <div class="card-head"><h2 class="card-title">${esc(t("st.flow", { name }))}</h2>${infoBtn(t("st.flowTip", { name }))}<span class="spacer"></span><span class="card-sub">${esc(t("st.measured", { ago: ago(st.ts) }))}</span></div>
    ${physLine ? `<div class="small muted" ${src(winHost(s) ? "IOCTL_STORAGE_QUERY_PROPERTY" : s.disk_health?.source, s.disk_health?.ts)} data-label="${esc(t("st.physical"))}">${esc(t("st.physicalLine", { v: physLine }))}</div>` : ""}
    <div class="vol-head"><b>${esc(sysHead(s))}${c.fs ? ` <span class="muted small" style="font-weight:400">(${esc(c.fs)})</span>` : ""}</b>
      <span class="vol-used" ${src(diskApi(s), st.ts)}>${esc(t("st.usedOf", { used: bytes(c.used), total: bytes(c.total) }))}</span>
      ${pill(diskLevel(s), t("common.free", { v: bytes(c.free) }))}</div>
    ${segbar(segs, { height: 16 })}
    <div class="consumer-grid">${cons.map((x) => {
      const hostKind = x.kind === "windows" || x.kind === "host";
      return `<div class="consumer">${swatch(x.color)}<span>${esc(x.name)}</span><b data-label="${esc(x.name)}" ${src(hostKind ? t("st.consumerHostSrc", { name }) : t("st.consumerFileSrc"), st.ts)}>${bytes(x.bytes)}</b></div>`;
    }).join("")}<div class="consumer">${swatch("var(--s4)")}<span>${esc(t("st.freeSpace"))}</span><b>${bytes(c.free)}</b></div></div>
    ${others.length ? `<div class="small muted other-drives">${esc(t("st.otherDrives"))} ${others.map((v) => {
      const vn = volName(v);
      const extra = v.label && v.label !== vn ? ` ${v.label}` : "";
      return `<span class="tag">${esc(vn + extra)} · ${esc(t("st.usedOfShort", { used: bytes(v.used), total: bytes(v.total) }))}${v.kind === "network" ? ` · ${esc(t("st.network"))}` : ""}</span>`;
    }).join(" ")}</div>` : ""}`);

  // distro table (WSL only)
  const dk = st.docker;
  if (show($("#st-distros"), feat("wsl", s))) {
    const state = (d) => (d.state === "Running" ? t("st.running") : d.state === "Stopped" ? t("st.stopped") : d.state);
    const used = (d) => (d.used_bytes != null ? bytes(d.used_bytes)
      // Every stopped distro says the same thing (its real data is read from inside it).
      : d.state === "Stopped" ? `<span class="na">${esc(t(d.name === "docker-desktop" ? "st.startDocker" : "st.startToMeasure"))}</span>`
      : `<span class="na" title="${esc(d.used_reason || "")}">${esc(na())}</span>`);
    const sparse = (v) => (v === true ? pill("healthy", t("st.on")) : v === false ? `<span class="muted small">${esc(t("st.off"))}</span>` : naCell());
    // The disk file's path is technical: it sits in the name's tooltip, not in the row.
    const k = (key) => `data-k="${esc(t(key, { name }))}"`;
    const rows = st.distros.map((d) => `<tr class="${d.reclaimable_bytes > 3 * GIB ? "hl" : ""}">
        <td class="s-main"><b data-label="${esc(d.name)}" ${src(t("st.diskFileSrc", { path: d.vhd_path || na() }), st.ts)}>${esc(d.name)}</b>${d.is_default ? ` <span class="tag">${esc(t("st.tagDefault"))}</span>` : ""}${d.is_current ? ` <span class="tag">${esc(t("st.tagCollector"))}</span>` : ""}</td>
        <td class="s-meta">${pill(d.state === "Running" ? "healthy" : "neutral", state(d))}</td>
        <td class="num s-meta" ${k("st.col.host")} ${src(d.sources?.host_bytes, st.ts)}>${bytes(d.host_bytes)}</td>
        <td class="num s-meta" ${k("st.col.used")} ${d.used_bytes != null ? src(d.sources?.used_bytes, st.ts) : ""}>${used(d)}</td>
        <td class="num s-hide" ${src(d.sources?.virtual_bytes, st.ts)} ${d.name === "docker-desktop" ? `data-note="${esc(t("st.dockerDesktopDisk"))}"` : ""}>${alertMark(s, `virtual-headroom-${d.name}`, bytes(d.virtual_bytes))}</td>
        <td class="num s-val" ${k("st.col.reclaim")}>${d.reclaimable_bytes != null ? `<span class="${s.alerts.some((a) => a.id === `reclaim-${d.name}`) ? "" : "reclaim-hl"}" data-label="${esc(t("st.col.reclaim"))}" ${src(d.sources?.reclaimable_bytes, st.ts)}>${alertMark(s, `reclaim-${d.name}`, bytes(d.reclaimable_bytes))}</span>` : naCell()}</td>
        <td class="s-hide">${sparse(d.sparse)}</td></tr>`).join("");
    setHTML($("#st-distros"), `
      <div class="card-head"><h3 class="card-title">${esc(t("st.distros"))}</h3>${infoBtn(t("st.distrosTip", { name }))}<span class="spacer"></span><span class="card-sub">${esc(t("st.distrosSub"))}</span></div>
      <div class="table-wrap"><table class="t stackable wrap-head"><thead><tr><th>${esc(t("st.col.distro"))}</th><th>${esc(t("st.col.status"))}</th><th class="num">${esc(t("st.col.host", { name }))}</th><th class="num">${esc(t("st.col.used"))}</th><th class="num" title="${esc(t("st.col.virtualTip"))}">${esc(t("st.col.virtual"))}</th><th class="num">${esc(t("st.col.reclaim"))}</th><th title="${esc(t("st.col.sparseTip"))}">${esc(t("st.col.sparse"))}</th></tr></thead>
      <tbody>${rows}
        ${dk?.host_bytes ? `<tr class="${dk.reclaimable_bytes > 3 * GIB ? "hl" : ""}"><td class="s-main"><b data-label="${esc(t("st.dockerData"))}" ${src(t("st.diskFileSrc", { path: dk.path || na() }), st.ts)}>${esc(t("st.dockerData"))}</b></td><td class="s-meta">${pill(dk.running ? "healthy" : "neutral", t(dk.running ? "st.running" : "st.stopped"))}</td>
          <td class="num s-meta" ${k("st.col.host")} ${src(dk.sources?.host_bytes, st.ts)}>${bytes(dk.host_bytes)}</td><td class="num s-meta" ${k("st.col.used")} ${dk.used_bytes != null ? src(dk.sources?.used_bytes, st.ts) : ""}>${dk.used_bytes != null ? bytes(dk.used_bytes) : `<span class="na" title="${esc(dk.used_reason || "")}">${esc(t("st.startDocker"))}</span>`}</td>
          <td class="num s-hide">${bytes(dk.virtual_bytes)}</td><td class="num s-val" ${k("st.col.reclaim")}>${dk.reclaimable_bytes != null ? `<span class="reclaim-hl">${bytes(dk.reclaimable_bytes)}</span>` : naCell()}</td><td class="s-hide">${naCell()}</td></tr>` : ""}
      </tbody></table></div>
      <div class="small muted" style="margin-top:10px">${th("st.wslTotal", { name, total: bytes(st.wsl_host_bytes), reclaim: bytes(st.reclaimable_bytes) })}</div>`);
  }

  // trend
  const ex = s.extras || {};
  const enough = ex.history_hours >= 6;
  const tr = $("#st-trend");
  if (!tr.querySelector("#st-trend-line")) {
    tr.innerHTML = `<div class="card-head"><h3 class="card-title" id="st-trend-title"></h3><span class="spacer"></span><span class="card-sub" id="st-proj"></span></div>
      <div class="chart-box" data-hist id="st-trend-line"></div>
      <h4 class="sub-head" style="margin-top:14px"><span id="st-growth-title"></span><span class="muted small" style="font-weight:400">${esc(t("st.days30"))}</span></h4>
      <div class="chart-box" id="st-growth"></div>`;
  }
  const trendTitle = t("st.trend", { name, range: rangeLabel() });
  $("#st-trend-title").textContent = trendTitle;
  $("#st-growth-title").textContent = t("st.growth", { name });
  // Under 6 hours the chart says how much history there is; the head stays quiet.
  $("#st-proj").textContent = ex.disk_full_days != null ? t("st.fullIn", { name, n: num(ex.disk_full_days, 0) }) : enough ? t("st.history", { have: histSpan(ex.history_hours) }) : "";
  // Beside the Docker + system files column the trend chart takes the height
  // that column needs (150 to 340 px), so neither side ends in blank (R1).
  histChart($("#st-trend-line"), "sys.free", [{ key: "sys.free", name: t("kpi.freeSeries", { name }) }], { height: storage._trendH || 230, fmt: (v) => bytes(v), kind: "bytes", label: trendTitle, emptyText: enough ? null : collectingTrend(ex), gate: enough });
  const g = $("#st-growth");
  if (!g._done || Date.now() - g._done > 300000) {
    g._done = Date.now();
    loadHistory("sys.used", "30d", 2000).then((data) => {
      const pts = data["sys.used"] || [];
      const byDay = new Map();
      for (const p of pts) byDay.set(new Date(p[0]).toDateString(), p);
      const days = [...byDay.values()];
      const sign = (v) => `${v >= 0 ? "+" : ""}${bytes(v)}`;
      const items = days.slice(1).map((p, i) => ({ label: dateShort(p[0]), value: p[1] - days[i][1], tip: `${dateShort(p[0])}: ${sign(p[1] - days[i][1])}` }));
      g._items = items;
      g._w = null;
      drawGrowth(g, name);
    });
  } else drawGrowth(g, name);

  // docker: state box says why there is no table and what to do
  const df = dk?.df;
  const dockerSeen = feat("wsl", s) || dk?.running || dk?.host_bytes != null || df?.status === "ok";
  if (show($("#st-docker"), dockerSeen)) {
    const desk = winHost(s);
    let body;
    if (df?.status === "ok") {
      body = `<div class="table-wrap"><table class="t"><thead><tr><th>${esc(t("st.col.type"))}</th><th class="num">${esc(t("st.col.count"))}</th><th class="num">${esc(t("st.col.size"))}</th><th class="num">${esc(t("st.col.reclaimable"))}</th></tr></thead><tbody>
        ${df.data.rows.map((r) => `<tr><td>${esc(r.type)}</td><td class="num">${esc(r.total_count)} (${esc(t("st.nActive", { n: r.active }))})</td><td class="num">${esc(r.raw_size)}</td><td class="num">${esc(r.raw_reclaimable)}</td></tr>`).join("")}</tbody></table></div>
        <div class="muted small" style="margin-top:6px">${esc(df.source)} · ${ago(df.ts)} · ${esc(t("st.dockerUnits"))}</div>`;
    } else if (!dk?.running) {
      body = stateBox(icon.neutral, t(desk ? "st.dockerOffDesk" : "st.dockerOffBody"), "");
    } else if (df?.reason) {
      body = stateBox(icon.info, t("st.dfFailedTitle"), df.reason_text || t("err.unknown"), "", df.technical || df.reason);
    } else {
      body = stateBox(icon.clock, t("st.dfNotYet"), "");
    }
    // The prune hint only helps when Docker runs and has something to clean.
    const reclaimable = df?.status === "ok" && (df.data?.reclaimable || 0) > 0;
    setHTML($("#st-docker"), `
      <div class="card-head head-btn"><h3 class="card-title">${esc(t("st.docker"))}</h3><span class="spacer"></span>${dk?.running ? pill("healthy", t(desk ? "st.dockerDesktopOn" : "st.dockerOn")) : pill("neutral", t(desk ? "st.dockerDesktopOff" : "st.dockerOff"))}
        <button class="btn sm" type="button" data-job="docker_df" data-label="${esc(t("job.dockerDf"))}" aria-label="${esc(t("st.dfBtn"))}" ${dk?.running ? "" : "disabled"}>${icon.refresh} <span class="lbl-l">${esc(t("st.dfBtn"))}</span><span class="lbl-s">${esc(t("st.dfBtnShort"))}</span></button></div>
      ${body}
      ${dk?.running && reclaimable ? `<div class="small muted" style="margin-top:10px">${esc(feat("wsl", s) ? t("st.pruneHintVhdx", { name }) : t("st.pruneHint"))}</div>` : ""}`);
  }

  // folder scans
  const scanBtn = (job, label) => `<button class="btn sm" type="button" data-job="${job}" data-label="${esc(label)}" ${s.jobs.includes(job) ? "disabled" : ""}>${icon.scan} ${esc(t(s.jobs.includes(job) ? "common.scanning" : "common.scan"))}</button>`;
  // While the first scan runs the button already says so; "not scanned yet" would contradict it.
  const lastScan = (m, job) => (m?.ts ? t("common.lastScan", { ago: ago(m.ts) }) : s.jobs.includes(job) ? "" : t("common.notScanned"));
  // The disk moved a lot since the scan (the daemon compares the scanned
  // volume's figure then and now): say so above the old numbers.
  const staleLine = (m, what) => (m?.drift_bytes != null
    ? `<div class="state scan-stale" style="margin-bottom:12px">${icon.clock}<div>${esc(t(m.drift_bytes > 0 ? "st.scanStaleUp" : "st.scanStaleDown", { what, v: bytes(Math.abs(m.drift_bytes)) }))}</div></div>` : "");
  const hasWin = show($("#st-win"), feat("scan_windows", s));
  const hasUnix = show($("#st-unix"), feat("scan_unix", s));
  show($("#st-scans"), hasWin || hasUnix);
  $("#st-win").style.gridColumn = hasWin && !hasUnix ? "1 / -1" : "";
  $("#st-unix").style.gridColumn = hasUnix && !hasWin ? "1 / -1" : "";
  // A folder card with the row to itself splits into two columns (caches | home folders).
  $("#st-unix").classList.toggle("wide", hasUnix && !hasWin);

  if (hasWin) {
    const sw = st.scan_windows;
    // WSL disks and the Recycle Bin use the same numbers as the rest of this page.
    // System files too: the same live sizes as "System files & swap" and the drawing.
    const sysFiles = (st.system_files || []).reduce((a, f) => a + (f.bytes || 0), 0);
    const live = { wsl_docker: feat("wsl", s) ? st.wsl_host_bytes : null, recycle_bin: st.recycle_bin?.bytes, system_files: sysFiles || null };
    const cats = (sw?.data?.categories || []).map((x) => ({ ...x, bytes: live[x.key] ?? x.bytes })).filter((x) => x.bytes > 0).sort((a, b) => b.bytes - a.bytes);
    const catTotal = cats.reduce((a, x) => a + x.bytes, 0);
    const label = (x) => x.label || x.name;
    const busy = s.jobs.includes("scan_windows");
    setHTML($("#st-win"), `
      <div class="card-head head-btn"><h3 class="card-title">${esc(t("st.winCats", { name }))}</h3><span class="spacer"></span><span class="card-sub">${esc(lastScan(sw, "scan_windows"))}</span>
        ${scanBtn("scan_windows", t("job.scanWin"))}</div>
      ${cats.length ? `${staleLine(sw, t("st.staleFree", { name }))}${segbar(cats.map((x, i) => ({ value: x.bytes, color: SHADES[i % SHADES.length], label: `${label(x)}: ${bytes(x.bytes)}` })), { height: 14 })}
        <div class="bar-list" style="margin-top:12px">${cats.map((x) => `<div class="row"><span class="lab" title="${esc(label(x))}">${esc(label(x))}</span><span class="val">${bytes(x.bytes)}</span><div class="track" aria-hidden="true"><div class="fill" style="width:${(x.bytes / catTotal) * 100}%"></div></div></div>`).join("")}</div>
        <h4 class="sub-head" style="margin-top:14px"><span>${esc(t("st.topFolders"))}</span><span class="muted small" style="font-weight:400">${esc([t("st.scanFiles", { n: num(sw.data.files, 0) }), t("st.scanSecs", { n: num(sw.data.duration_ms / 1000, 0) }), t("st.scanDenied", { n: num(sw.data.denied_dirs, 0) })].join(" · "))}</span></h4>
        <div class="table-wrap grow-scroll"><table class="t" data-raw><tbody>${folderTree(sw.data.top_folders).map((f) => {
          const short = f.lvl ? f.path.slice(f.path.lastIndexOf("\\") + 1) : f.path;
          return `<tr><td class="mono ellipsis grow" title="${esc(f.path)}" style="padding-left:${8 + f.lvl * 16}px">${f.lvl ? '<span aria-hidden="true">↳ </span>' : ""}${esc(short)}</td><td class="num">${bytes(f.bytes)}</td></tr>`;
        }).join("")}</tbody></table></div>
        <div class="muted small" style="margin-top:6px">${esc(sw.data.note)} ${esc(t("st.treeNote"))}</div>`
        : `<div class="state">${icon.scan}<div>${esc(t("st.scanExpensive"))} ${busy ? th("st.scanning") : th("st.pressScan")}</div></div>`}`);
  }

  if (hasUnix) {
    const sl = st.scan_unix;
    const d = sl?.data;
    const label = unixScanLabel(s);
    const busy = s.jobs.includes("scan_unix");
    const MIB1 = 1024 * 1024;
    // The same disk measured by df: the current distro in WSL, the system volume elsewhere.
    const cur = feat("wsl", s) ? st.distros.find((x) => x.is_current) : null;
    const dfUsed = cur ? cur.used_bytes : d?.root === "/" ? c.used : null;
    const caches = (d?.caches || []).filter((x) => x.bytes >= MIB1);
    const parents = caches.filter((x) => /\(total\)/.test(x.label));
    const childOf = (x) => parents.find((p) => p !== x && x.path.startsWith(`${p.path}/`));
    const ordered = [];
    for (const x of [...caches].sort((a, b) => b.bytes - a.bytes)) {
      if (childOf(x)) continue;
      ordered.push({ ...x, lvl: 0 });
      if (parents.includes(x)) caches.filter((k) => childOf(k) === x).sort((a, b) => b.bytes - a.bytes).forEach((k) => ordered.push({ ...k, lvl: 1 }));
    }
    const maxCache = Math.max(...ordered.map((x) => x.bytes), 1);
    const clean = s.recommendations.find((r) => r.id === "cache-clean");
    setHTML($("#st-unix"), `
      <div class="card-head head-btn"><h3 class="card-title">${esc(label)}</h3><span class="spacer"></span><span class="card-sub">${esc(lastScan(sl, "scan_unix"))}</span>
        ${scanBtn("scan_unix", t("job.scanUnix", { what: label }))}</div>
      ${d ? `${staleLine(sl, cur ? t("st.staleReal", { distro: cur.name }) : t("st.staleFree", { name }))}<div class="st-split"><div>
        <div class="stat-grid even" style="--cols:${evenCols(2 + (d.well_known || []).filter((wk) => wk.bytes >= MIB1).length - (d.node_modules?.dirs ? 0 : 1), $("#st-unix").classList.contains("wide") ? { clientWidth: $("#st-unix").clientWidth / 2 } : $("#st-unix"))}">
          <div class="stat"><div class="k">${esc(t(feat("guest", s) ? "st.wholeLinux" : "st.wholeDisk", { path: d.root || "/" }))}</div><div class="v">${bytes(d.total_bytes)}</div>
            ${dfUsed != null ? `<div class="s">${esc(dfUsed - d.total_bytes > GIB ? t("st.dfMore", { v: bytes(dfUsed) }) : t("st.dfSame", { v: bytes(dfUsed) }))}</div>` : ""}</div>
          ${d.node_modules?.dirs ? `<div class="stat"><div class="k">${esc(t("st.nodeModules", { n: num(d.node_modules.dirs, 0) }))}</div><div class="v">${bytes(d.node_modules.bytes)}</div><div class="s">${esc(t("st.nodeModulesHint"))}</div></div>` : ""}
          ${(d.well_known || []).filter((wk) => wk.bytes >= MIB1).map((wk) => `<div class="stat"><div class="k mono">${esc(wk.path)}</div><div class="v">${bytes(wk.bytes)}</div></div>`).join("")}
        </div>
        ${dfUsed != null && dfUsed - d.total_bytes > GIB ? `<p class="small muted scan-gap">${esc(t("st.dfGap", { v: bytes(dfUsed), gap: bytes(dfUsed - d.total_bytes), n: num(d.denied_dirs || 0, 0) }))}</p>` : ""}
        <h4 class="sub-head" style="margin-top:14px"><span>${esc(t("st.caches"))}</span></h4>
        ${clean ? `<div class="fix-list" style="margin-bottom:10px">${fixRow(s, clean, { heading: "h5" })}</div>` : ""}
        <div class="bar-list">${ordered.map((c2) => `<div class="row" style="${c2.lvl ? "padding-left:16px" : ""}"><span class="lab" title="${esc(`${c2.label} ${c2.path}`)}">${c2.lvl ? '<span aria-hidden="true">↳ </span>' : ""}${esc(c2.label.replace(/ \(total\)$/, ""))}${/\(total\)/.test(c2.label) ? ` <span class="muted">${esc(t("st.cacheTotal"))}</span>` : ""} <span class="muted mono small">${esc(c2.path)}</span></span><span class="val">${bytes(c2.bytes)}</span><div class="track" aria-hidden="true"><div class="fill" style="width:${(c2.bytes / maxCache) * 100}%"></div></div></div>`).join("")}</div>
        </div><div class="fill-col">
        <h4 class="sub-head" style="margin-top:14px">${esc(t("st.homeLargest"))}</h4>
        <div class="table-wrap grow-scroll"><table class="t" data-raw><tbody>${(d.home_children || []).filter((f) => f.bytes >= MIB1).slice(0, 15).map((f) => `<tr><td class="mono ellipsis grow" title="${esc(f.path)}">${esc(f.path)}</td><td class="num">${bytes(f.bytes)}</td></tr>`).join("")}</tbody></table></div>
        </div></div>`
        : `<div class="state">${icon.scan}<div>${esc(t("st.noResults"))} ${busy ? th("st.scanning") : th("st.pressScan")}</div></div>`}`);
  }

  // Windows system files, WSL swap and (when set up) the Storage Cleaner
  if (show($("#st-files"), winHost(s))) {
    const cl = st.cleaner;
    const cleaner = !!s.settings?.cleaner_configured;
    // Two columns: name (with a state pill where there is a state to tell) and size.
    const files = `<div class="table-wrap"><table class="t"><thead><tr><th>${esc(t("st.col.file"))}</th><th class="num">${esc(t("st.col.size"))}</th></tr></thead><tbody>
          ${(st.system_files || []).map((f) => `<tr><td><span ${src(f.path, st.ts)}>${esc(sysFileName(f))}</span></td><td class="num" ${src(t("st.dirEntrySrc"), st.ts)}>${f.bytes != null ? bytes(f.bytes) : naCell()}</td></tr>`).join("")}
          ${(st.swap_files || []).map((f) => `<tr><td><span ${src(f.path, st.ts)}>${esc(t("st.swapFile"))}</span> ${f.in_use ? pill("neutral", t("st.inUse")) : pill("info", t("st.stale"))}</td><td class="num">${bytes(f.bytes)}</td></tr>`).join("")}
          <tr><td>${esc(t("st.recycle"))}</td><td class="num">${bytes(st.recycle_bin?.bytes)}</td></tr>
        </tbody></table></div>`;
    setHTML($("#st-files"), `
      <div class="card-head"><h3 class="card-title">${esc(t(cleaner ? "st.filesCleaner" : "st.files"))}</h3><span class="spacer"></span>
        ${cleaner ? `<button class="btn sm" type="button" data-job="cleaner_report" data-label="${esc(t("job.cleaner"))}">${icon.refresh} ${esc(t("st.cleanerReport"))}</button>` : ""}</div>
      ${cleaner ? `<div class="grid">${files}
        <div>${cl?.data?.rules ? `<div class="table-wrap"><table class="t"><thead><tr><th>${esc(t("st.col.rule"))}</th><th>${esc(t("st.col.mode"))}</th><th class="num">${esc(t("st.col.size"))}</th></tr></thead><tbody>
          ${cl.data.rules.filter((r) => r.bytes > 0).map((r) => `<tr><td><span ${src(t("st.ruleSrc", { id: r.id }), cl.ts)}>${esc(r.label || r.note || r.id.replace(/[-_]+/g, " "))}</span></td><td><span class="tag">${esc(t(r.mode === "auto" ? "st.modeAuto" : "st.modeApprove"))}</span></td><td class="num">${bytes(r.bytes)}</td></tr>`).join("")}
          </tbody></table></div><div class="muted small" style="margin-top:6px">${esc(t("st.cleanerMeta", { ago: ago(cl.ts), v: bytes(cl.data.auto_bytes) }))}</div>` : stateBox(icon.clock, t("st.cleanerNotRun"), "")}</div>
      </div>` : files}`);
  }
  // The trend shares its row only with both short cards stacked beside it;
  // with one or none they take full rows of their own (no half-empty column).
  const sideCount = [$("#st-docker"), $("#st-files")].filter((x) => !x.hidden).length;
  $("#st-trend").style.gridColumn = sideCount === 2 ? "" : "1 / -1";
  $("#st-side").style.gridColumn = sideCount === 2 ? "" : "1 / -1";
  $("#st-side").hidden = sideCount === 0;
  fitTrend();
  bindGo(root);
}

/** Match the free-space chart to the stacked cards beside it (see `storage`). */
function fitTrend() {
  const side = $("#st-side"), trend = $("#st-trend"), line = $("#st-trend-line");
  const cur = storage._trendH || 230;
  // Measure only once the chart is drawn at the current height (it draws after its data loads).
  const svg = line.querySelector("svg.axis");
  if (!svg || Number(svg.getAttribute("height")) !== cur) return;
  let want = 230;
  if (window.innerWidth > 980 && !side.hidden && side.style.gridColumn === "") {
    want = Math.round(Math.max(150, Math.min(340, cur + naturalHeight(side) - naturalHeight(trend))));
  }
  // Small differences are left alone, so the chart does not redraw on every poll;
  // the next refresh draws it at the new height.
  if (Math.abs(want - cur) > 12) {
    storage._trendH = want;
    line._key = null;
  }
}

/**
 * Columns for n stats so that no row is left half empty (6 → 3, 8 → 4): the
 * most columns that fit `el` (about 140 px each, at most 4) with at most one
 * empty slot in the last row.
 */
function evenCols(n, el) {
  const fit = el?.clientWidth ? Math.max(1, Math.min(4, Math.floor((el.clientWidth - 40) / 140))) : 4;
  for (let c = Math.min(fit, n); c > 1; c--) if (n % c === 0 || n % c >= c - 1) return c;
  return 1;
}

/** Plain name for a Windows system file; the path stays in its tooltip. */
function sysFileName(f) {
  const n = (f.name || f.path || "").toLowerCase().split("\\").pop();
  const key = { "pagefile.sys": "pagefile", "hiberfil.sys": "hiberfil", "swapfile.sys": "swapfile" }[n];
  return key ? t(`st.sf.${key}`) : t("st.sf.other");
}

// ---------- memory ----------
/** Plain name for a temperature sensor: ACPI and CPU package zones read "CPU area". */
function zoneName(zone, i, n) {
  const z = zone || "";
  // Firmware zone names (\_TZ.THM0, acpitz, iwlwifi_1…) are never the label: they stay in the tooltip.
  if (/(_TZ|THM|acpitz|pkg|cpu|core|k10temp|coretemp|tctl|soc|x86)/i.test(z)) return n > 1 ? t("hw.cpuAreaN", { n: i + 1 }) : t("hw.cpuArea");
  if (/(nvme|ssd|disk|ata)/i.test(z)) return t("hw.diskArea");
  if (/(wifi|iwl|wlan|ath|net)/i.test(z)) return t("hw.wifiArea");
  if (/(gpu|amdgpu|nouveau|radeon)/i.test(z)) return t("hw.gpuArea");
  if (/(bat)/i.test(z)) return t("hw.batteryArea");
  return n > 1 ? t("hw.sensorN", { n: i + 1 }) : t("hw.sensor");
}

/** "normal" / "warm" / "hot" for a CPU temperature. */
const heat = (c) => t(c >= 90 ? "hw.hot" : c >= 70 ? "hw.warm" : "hw.normal");

function memory(s, root) {
  if (!root.querySelector("#mem-main")) {
    root.innerHTML = `<div class="grid cols-3"><div class="card" id="mem-main"></div><div class="stack span-2" id="mem-right"><div class="card" id="mem-hist"></div></div></div>
      <div class="grid cols-2 section-gap" id="mem-row2"><div class="card" id="mem-win"></div><div class="card" id="mem-wsl"></div></div>
      <div class="grid cols-2 section-gap"><div class="card" id="mem-cfg"></div><div class="card fill-col" id="mem-cpu"></div></div>
      <div class="card section-gap" id="mem-cpu-hist"></div>
      <div class="card section-gap" id="mem-procs"></div>`;
  }
  const m = s.memory, w = m.host;
  const host = hostName(s);
  const win = winHost(s);
  if (w?.total == null) return setHTML($("#mem-main"), unavailable(s.modules.host_fast, t("tab.memory")));
  const vm = feat("vmmem", s);
  const segs = memSegments(s);
  setHTML($("#mem-main"), `
    <div class="card-head"><h2 class="card-title">${esc(t("mv.who"))}</h2><span class="spacer"></span>${infoBtn(t(vm ? "mem.nowTipWsl" : "mem.nowTip", { host }))}</div>
    <div class="gauge-wrap chart-box">${gauge(gaugeSegs(s), w.total, { label: `${t("chart.gauge")}: ${bytes(w.in_use)} / ${bytes(w.total)}` })}<div class="gauge-center"><div class="num" data-label="${esc(t("mem.seg.inUse"))}" ${src(w.source, m.ts)}>${bytesParts(w.in_use, "GiB")[0]}</div><div class="unit">${esc(t("mem.usedOf", { unit: "GiB", total: bytes(w.total) }))}</div></div></div>
    <div style="margin-top:14px">${segbar(segs, { height: 12 })}</div>
    <div class="legend">${segs.map((x) => `<span>${swatch(x.color)}${esc(x.name)} <b>${bytes(x.value)}</b>${x.cache ? ` <span class="muted">${esc(t("mem.inclCache", { v: bytes(x.cache) }))}</span>` : ""}</span>`).join("")}</div>
    ${vm ? `<div class="state" style="margin-top:14px">${icon.info}<div>${th(m.derived.vm_cache_held >= HELD_MIN ? "mv.vmExplain" : "mv.vmExplainNone", { src1: src(m.vmmem?.source, m.ts), claimed: bytes(m.derived.vm_claimed), src2: src(m.wsl?.source, m.ts), real: bytes(m.derived.wsl_real_used), held: bytes(m.derived.vm_cache_held) }, ["src1", "src2"])}</div></div>` : ""}`);

  const mh = $("#mem-hist");
  if (!mh.querySelector("#mem-hist-line")) mh.innerHTML = `<div class="card-head"><h3 class="card-title" id="mem-hist-title"></h3></div><div class="chart-box" data-hist id="mem-hist-line"></div>`;
  const memTitle = vm ? t("mv.historyWsl", { host, range: rangeLabel() }) : t("mv.history", { range: rangeLabel() });
  // The chart is as tall as the gauge card beside it allows (title and legend keep their room).
  const memH = window.innerWidth > 980 ? Math.max(250, $("#mem-main").offsetHeight - 120) : 250;
  $("#mem-hist-title").textContent = memTitle;
  let memDrawn;
  if (vm) {
    memDrawn = histChart($("#mem-hist-line"), "vmmem.ws,wsl.mem.used,host.mem.available", [{ key: "vmmem.ws", name: t("mv.vmmemSeries") }, { key: "wsl.mem.used", name: t("mv.wslRealSeries") }, { key: "host.mem.available", name: t("mv.hostAvailSeries", { host }) }], { height: memH, fmt: (v) => bytes(v), kind: "bytes", label: memTitle });
  } else {
    const series = [{ key: "host.mem.in_use", name: t("mv.inUseSeries") }, { key: "host.mem.available", name: t("mv.availSeries") }];
    if (w.swap_total) series.push({ key: "host.swap.used", name: t("mv.swapSeries") });
    memDrawn = histChart($("#mem-hist-line"), series.map((x) => x.key).join(","), series, { height: memH, fmt: (v) => bytes(v), kind: "bytes", label: memTitle });
  }

  // A stat: label, value, optional plain-language line under it, source on hover.
  const stat = (k, v, source, ts, sub = "") => `<div class="stat"><div class="k">${esc(k)}</div><div class="v" data-label="${esc(k)}" ${src(source, ts)}>${v}</div>${sub ? `<div class="s">${esc(sub)}</div>` : ""}</div>`;
  // Windows names the API behind each number; other hosts share one source.
  const ws = (winSrc) => (win ? winSrc : w.source);
  const of = (a, b) => `${bytes(a)} <small>${esc(t("common.of", { total: bytes(b) }))}</small>`;
  // The pill agrees with the memory health bar: below its aim is "watch", not "Healthy".
  const memHealth = s.health.find((h) => h.key === "memory");
  const belowAim = !worstAlert(s, ["mem-low", "commit-high"]) && memHealth?.value != null && memHealth?.target != null && memHealth.value < memHealth.target;
  const winPill = belowAim ? pill("watch", t("health.belowAimPill", { v: num(memHealth.target, 0) })) : reasonPill(s, ["mem-low", "commit-high"]);
  const hostStats = [
    stat(t("mv.total"), bytes(w.total), ws("GlobalMemoryStatusEx.ullTotalPhys"), m.ts), stat(t("mv.inUse"), bytes(w.in_use), w.source, m.ts),
    stat(t("mv.available"), bytes(w.available), ws("ullAvailPhys"), m.ts),
    feat("commit", s) ? stat(t("mv.commit"), of(w.commit_used, w.commit_limit), "ullTotalPageFile − ullAvailPageFile (commit)", m.ts, t("mv.commitSub")) : "",
    w.cached != null ? stat(t(win ? "mv.cached" : "mem.seg.cacheOfFree"), bytes(w.cached), ws("GetPerformanceInfo.SystemCache"), m.ts) : "",
    w.compressed != null ? stat(t("mv.compressed"), bytes(w.compressed), ws("Memory Compression working set"), m.ts) : "",
    feat("pagefile", s) ? stat(t("mv.pagefile"), of(w.pagefile_used, w.pagefile_bytes), "PDH \\Paging File(_Total)\\% Usage × pagefile.sys", m.ts) : "",
    w.swap_total != null ? stat(t("mv.swap"), of(w.swap_used, w.swap_total), w.source, m.ts) : "",
  ].filter(Boolean);
  // Rows of stats come out even (8 → 4 + 4, 6 → 3 + 3).
  setHTML($("#mem-win"), `<div class="card-head"><h3 class="card-title">${esc(host)}</h3><span class="spacer"></span>${winPill}</div>
    <div class="stat-grid even" style="--cols:${evenCols(hostStats.length, $("#mem-win"))}">${hostStats.join("")}</div>`);

  const l = m.wsl || {};
  const guest = show($("#mem-wsl"), feat("guest", s));
  if (guest) {
    // Linux only sees its own limit; say so when Windows has less left than that.
    const short = l.available != null && w.available != null && l.available > w.available;
    setHTML($("#mem-wsl"), `<div class="card-head"><h3 class="card-title">${esc(t("mv.wslInside"))}</h3><span class="spacer"></span>${reasonPill(s, ["vm-cache", "wsl-swap"])}</div>
      <div class="stat-grid even" style="--cols:${evenCols(vm ? 6 : 5, $("#mem-wsl"))}">
        ${stat(t("mv.effLimit"), bytes(l.total), "/proc/meminfo MemTotal", m.ts)}${stat(t("mv.used"), bytes(l.used), l.source, m.ts)}
        ${stat(t("mv.fileCache"), bytes(l.buff_cache), "Buffers + Cached + SReclaimable (buff/cache)", m.ts, vm && m.derived.vm_cache_held >= HELD_MIN ? t("mv.fileCacheSub", { v: bytes(m.derived.vm_cache_held) }) : "")}
        ${stat(t("mv.room"), bytes(l.available), "/proc/meminfo MemAvailable", m.ts)}
        ${stat(t("mv.swap"), of(l.swap_used, l.swap_total), "SwapTotal − SwapFree", m.ts)}
        ${vm ? stat(t("mv.vmmemHost", { host }), bytes(m.derived.vm_claimed), m.vmmem?.source, m.ts) : ""}
      </div>
      ${short ? `<div class="state" style="margin-top:12px">${icon.info}<div>${esc(t("mv.roomNote", { v: bytes(l.available), host, free: bytes(w.available) }))}</div></div>` : ""}`);
  }
  const cfg = show($("#mem-cfg"), feat("wsl", s));
  if (cfg) {
    const wc = m.wslconfig || {};
    const p = wc.parsed || {};
    const keys = ["memory", "swap", "processors", "autoMemoryReclaim", "sparseVhd"];
    // What WSL uses when a key is not set, worked out for this machine.
    const cores = (s.cpu?.cores || []).length;
    // Where WSL reports the value from inside the VM, that measured value is the default shown.
    const defaults = {
      memory: m.wsl_total_effective ? t("mv.def.measured", { v: bytes(m.wsl_total_effective) }) : t("mv.def.memory", { v: bytes(w.total / 2) }),
      swap: l.swap_total != null ? t("mv.def.measured", { v: bytes(l.swap_total) }) : t("mv.def.swap", { v: bytes(w.total / 4) }),
      processors: cores ? t("mv.def.processors", { n: cores }) : t("mv.def.allProcessors"),
      autoMemoryReclaim: t("mv.def.off"),
      sparseVhd: t("mv.def.off"),
    };
    const advice = s.recommendations.filter((r) => r.id.startsWith("wslconfig"));
    // Plain names first; the key and the file path sit in the source tooltip.
    const keyLabel = (k) => t(`mv.key.${k}`);
    const where = wc.path ? `<span class="card-sub" ${src(wc.path, m.ts)}>${esc(t("mv.cfgWhere"))}</span>` : "";
    setHTML($("#mem-cfg"), `<div class="card-head"><h3 class="card-title">${esc(t("mv.cfgTitle"))}</h3><span class="spacer"></span>${where}</div>
      <div class="table-wrap"><table class="t"><tbody>${keys.map((k) => `<tr><td>${esc(keyLabel(k))}</td><td><span data-label="${esc(keyLabel(k))}" ${src(t("mv.keySrc", { key: k, section: p[`${k}__section`] || "wsl2" }), m.ts)}>${p[k] ? `<b>${esc(p[k])}</b>` : `<span class="muted">${esc(t("mv.notSet", { v: defaults[k] }))}</span>`}</span></td></tr>`).join("")}</tbody></table></div>
      <div class="small muted" style="margin-top:8px">${th("mv.effRead", { v: bytes(m.wsl_total_effective) })}${m.wsl_memory_configured ? esc(t("mv.configured", { v: bytes(m.wsl_memory_configured) })) : ""}</div>
      ${advice.length ? `<div class="fix-list" style="margin-top:12px">${advice.map((r) => fixRow(s, r)).join("")}</div>` : ""}
      ${s.extras?.history_hours < 24 ? `<div class="muted small" style="margin-top:8px">${esc(t("mv.adviceWait", { have: histSpan(s.extras?.history_hours) }))}</div>` : ""}`);
  }
  // Without the WSL cards the host card pairs with CPU (no lone full-width cards).
  const pairCpu = !guest && !feat("wsl", s);
  const winRow = $("#mem-row2"), cpuEl = $("#mem-cpu");
  if (pairCpu && cpuEl.parentElement !== winRow) winRow.appendChild(cpuEl);
  if (!pairCpu && cpuEl.parentElement === winRow) $("#mem-cfg").parentElement.appendChild(cpuEl);
  $("#mem-cfg").parentElement.hidden = pairCpu;
  memLayout();
  memDrawn?.then(memLayout);

  // A round without CPU numbers (helper restarting) keeps the last good reading
  // instead of drawing an empty card; before the first one the card says it waits.
  if (s.cpu?.cores?.length) lastCpu = s.cpu;
  const cpu = s.cpu?.cores?.length ? s.cpu : lastCpu || s.cpu || {};
  const cores = cpu.cores || [];
  const cpuStats = [
    stat(t("mv.hostTotal", { host }), pct(cpu.host_total), cpu.source, cpu.ts, win ? t("mv.hostTotalSub") : ""),
    vm ? stat(t("mv.wslShare"), pct(cpu.wsl_share), t("mv.wslShareSrc"), cpu.ts) : "",
    feat("guest", s) ? stat(t("mv.insideVm"), pct(cpu.linux_inside), "/proc/stat", cpu.ts) : "",
  ].filter(Boolean);
  const temps = cpu.temps || [];
  if (!cores.length) {
    setHTML($("#mem-cpu"), `<div class="card-head"><h3 class="card-title">${esc(t("mv.cpu"))}</h3></div>${stateBox(icon.clock, t("common.waiting", { what: t("mv.cpuWhat") }), t("common.waitingSub"))}`);
  } else setHTML($("#mem-cpu"), `<div class="card-head"><h3 class="card-title">${esc(t("mv.cpu"))}</h3><span class="spacer"></span><span class="card-sub">${esc(t("mv.logical", { n: cores.length }))}</span></div>
    <div class="cpu-split"><div class="stat-col">${cpuStats.join("")}</div><div class="fill-col">
    <h4 class="sub-head"><span>${esc(t("mv.perCore"))}</span><span class="muted small" style="font-weight:400">${esc(t(win ? "mv.perCoreWin" : "mv.perCoreUnix"))}${cores.some((v) => v > 90) ? ` · <span class="core-key">${swatch("var(--warn)")}${esc(t("mv.coreHot"))}</span>` : ""}</span></h4>
    <div class="chart-box cores${cores.length > 16 ? " many" : ""}" role="img" aria-label="${esc(cores.map((v, i) => `CPU ${i}: ${pct(v, 0)}`).join(", "))}">${cores.map((v, i) => `<div class="core" data-tip="CPU ${i}: ${pct(v)}"><div class="core-track"><div class="core-fill${v > 90 ? " hot" : ""}" style="height:${Math.max(2, Math.min(100, v))}%"></div></div><span class="core-v" aria-hidden="true">${num(v, 0)}</span></div>`).join("")}</div></div></div>
    ${temps.length ? `<p class="small muted" style="margin:12px 0 0">${t("mv.tempSee", { v: esc(`${num(Math.max(...temps.map((z) => z.celsius)), 0)} °C`), link: `<a href="#/battery">${esc(t("tab.hardware"))}</a>` })}</p>` : ""}`);
  // Paired with the host card, the row layout decides the width (full when the host card moved up).
  if (pairCpu) memLayout();
  else $("#mem-cpu").style.gridColumn = cfg ? "" : "1 / -1";
  const ch = $("#mem-cpu-hist");
  if (!ch.querySelector("#cpu-line")) ch.innerHTML = `<div class="card-head"><h3 class="card-title" id="cpu-hist-title"></h3></div><div class="chart-box" data-hist id="cpu-line"></div>`;
  const cpuTitle = vm ? t("mv.cpuHistWsl", { host, range: rangeLabel() }) : t("mv.cpuHist", { range: rangeLabel() });
  $("#cpu-hist-title").textContent = cpuTitle;
  if (vm) histChart($("#cpu-line"), "host.cpu,vmmem.cpu", [{ key: "host.cpu", name: t("mv.hostTotal", { host }) }, { key: "vmmem.cpu", name: t("mv.wslShareSeries") }], { height: 200, fmt: (v) => pct(v), kind: "pct", label: cpuTitle });
  else histChart($("#cpu-line"), "host.cpu", [{ key: "host.cpu", name: t("mv.hostTotal", { host }) }], { height: 200, fmt: (v) => pct(v), kind: "pct", label: cpuTitle });

  const g = s.host_procs?.groups || {};
  // Internal process names read as what they are; the real name stays in the tooltip.
  // ".exe" is dropped in any case ("ONENOTE.EXE" reads like "chrome"), also from older helpers.
  const appName = (r) => (/^vmmem/i.test(r.name) ? `<span data-label="${esc(t("mv.vmName"))}" ${src(r.name, s.host_procs?.ts)}>${esc(t("mv.vmName"))}</span>` : esc(String(r.name).replace(/\.exe$/i, "")));
  const count = (n) => (n === 1 ? t("mv.procs1") : t("mv.procsN", { n: num(n, 0) }));
  // App (process count under it) | the one value the table is sorted by.
  // `other` is the remainder row: [label, value html] (the difference to the total).
  const tbl = (rows, val, head, other, tip = "") => `<div class="table-wrap"><table class="t stackable" data-raw><thead><tr><th>${esc(t("mv.col.app"))}</th><th class="num"${tip ? ` title="${esc(tip)}"` : ""}>${esc(head)}</th></tr></thead><tbody>
    ${(rows || []).slice(0, 10).map((r) => `<tr><td class="s-main"><div>${appName(r)}</div><div class="muted small">${esc(count(r.count))}</div></td><td class="num s-val">${val(r)}</td></tr>`).join("")}
    ${other ? `<tr><td class="muted s-main">${esc(other[0])}</td><td class="num muted s-val">${other[1]}</td></tr>` : ""}</tbody></table></div>`;
  // The totals include everything else (other processes, the system, boost scaling).
  const memRows = (g.by_memory || []).slice(0, 10);
  const cpuRows = (g.by_cpu || []).slice(0, 10);
  const restCpu = cpu.host_total != null ? cpu.host_total - cpuRows.reduce((a, r) => a + (r.cpu || 0), 0) : null;
  const restMem = w.in_use != null ? w.in_use - memRows.reduce((a, r) => a + (r.private_ws || 0), 0) : null;
  setHTML($("#mem-procs"), `<div class="card-head">${titleLink("processes", t("mv.topProcs", { host }))}<span class="spacer"></span><span class="card-sub">${esc(t("mv.procsGrouped", { n: s.host_procs?.count ?? na() }))}</span></div>
    <div class="grid cols-2"><div><h4 class="sub-head">${esc(t("mv.byMemory"))}</h4>${tbl(memRows, (r) => bytes(r.private_ws), t(win ? "mv.col.mem" : "mv.col.memRss"), restMem != null && restMem > 0
      ? [t("mv.otherMem", { host }), `<span data-label="${esc(t("mv.otherMem", { host }))}" data-note="${esc(t("mv.otherMemNote", { host, total: bytes(w.in_use) }))}" ${src(t("mv.otherSrc"), m.ts)}>${bytes(restMem)}</span>`] : null)}</div>
      <div><h4 class="sub-head">${esc(t("mv.byCpu"))}</h4>${tbl(cpuRows, (r) => pct(r.cpu), t("mv.col.cpu"), restCpu != null && restCpu >= 0.5
      ? [t("mv.otherCpu", { host }), `<span data-label="${esc(t("mv.otherCpu", { host }))}" data-note="${esc(t(win ? "mv.otherCpuNoteWin" : "mv.otherCpuNote", { host, total: pct(cpu.host_total) }))}" ${src(t("mv.otherSrc"), cpu.ts)}>${pct(restCpu)}</span>`] : null, t("cpu.unitTip"))}</div></div>`);
  bindGo(root);
}

/**
 * While the memory history is still collecting (a new install), its card
 * shrinks to its one line and the host card stacks under it beside the gauge,
 * so neither card is a tall box with one sentence in it (R1). The card left
 * alone in the next row takes the full row.
 */
function memLayout() {
  const right = $("#mem-right"), row2 = $("#mem-row2"), winEl = $("#mem-win"), hist = $("#mem-hist");
  if (!right || !row2) return;
  const collecting = window.innerWidth > 980 && !!$("#mem-hist-line .empty-chart");
  if (collecting && winEl.parentElement !== right) right.appendChild(winEl);
  if (!collecting && winEl.parentElement !== row2) row2.prepend(winEl);
  winEl.style.gridColumn = "";
  const cards = [...row2.children].filter((x) => !x.hidden);
  cards.forEach((x) => (x.style.gridColumn = cards.length === 1 ? "1 / -1" : ""));
  row2.hidden = cards.length === 0;
}

/** Processes whose full command is open (by PID). */
const openCmds = new Set();

/** Last CPU reading with per-core numbers (kept across a round that has none). */
let lastCpu = null;

// ---------- processes ----------
async function loadProcesses() {
  if (app.tab !== "processes") return;
  // Without WSL there is one local process table; the distro picker does not apply.
  const distro = feat("wsl") ? procOpts.distro : null;
  const d = distro ? `&distro=${encodeURIComponent(distro)}` : "";
  try {
    procData = await api(`/api/processes?limit=1000${d}`);
  } catch (e) {
    procData = { available: false, reason: e.message };
  }
  if (app.state) processes(app.state, $("#view-processes"));
  clearTimeout(loadProcesses._t);
  if (document.visibilityState === "visible") loadProcesses._t = setTimeout(loadProcesses, distro && distro !== app.state?.distro ? 10000 : 3000);
}

function processes(s, root) {
  if (!root.querySelector("#pr-card")) {
    root.innerHTML = `<div class="card" id="pr-card"><p class="small muted pr-scope" id="pr-scope"></p><div class="toolbar" id="pr-tools"></div><div id="pr-flag"></div><div class="table-wrap fill" id="pr-table" data-keep="3"></div></div>`;
  }
  if (!root._bound) {
    root._bound = true;
    root.addEventListener("input", (e) => { if (e.target.id === "pr-q") { procOpts.q = e.target.value; drawTable(app.state); } });
    root.addEventListener("click", (e) => {
      // A command opens to its full text (a title never opens on touch).
      const cmd = e.target.closest("[data-cmd]");
      if (cmd) { const k = cmd.dataset.cmd; openCmds.has(k) ? openCmds.delete(k) : openCmds.add(k); drawTable(app.state); $(`[data-cmd="${k}"]`, root)?.focus(); return; }
      const th = e.target.closest("[data-sort]");
      if (th) { const k = th.dataset.sort; procOpts.dir = procOpts.sort === k ? -procOpts.dir : -1; procOpts.sort = k; drawTable(app.state); $(`[data-sort="${k}"]`, root)?.focus(); }
      const b = e.target.closest("[data-distro]");
      if (b) { procOpts.distro = b.dataset.distro; procData = null; loadProcesses(); }
      const gb = e.target.closest("[data-group]");
      if (gb) { procOpts.group = gb.dataset.group === "1"; drawTable(app.state); }
      const fb = e.target.closest("[data-flagged]");
      if (fb) { procOpts.flagged = !procOpts.flagged; processes(app.state, root); }
    });
  }
  const running = feat("wsl", s) ? (s.storage.distros || []).filter((d) => d.state === "Running" && d.name !== "docker-desktop") : [];
  const cur = procOpts.distro || s.distro;
  const note = procData?.snapshot ? t("pr.snapshot") : t("pr.live");
  // Say whose processes these are; the picker only shows with a choice to make.
  // One CPU unit on every page: the share of the whole machine, like Task Manager.
  const unit = t("cpu.unitLine", { n: procData?.ncpu || s.cpu?.cores?.length || 1 });
  setHTML($("#pr-scope"), esc(`${feat("guest", s) ? t("pr.scopeWsl", { distro: cur || "WSL", host: hostName(s) }) : t("pr.scope", { host: hostName(s) })} ${unit}`));
  setHTML($("#pr-tools"), `
    ${running.length > 1 ? `<div class="seg" role="group" aria-label="${esc(t("pr.distro"))}">${running.map((d) => `<button type="button" data-distro="${esc(d.name)}" aria-pressed="${d.name === cur}">${esc(d.name)}</button>`).join("")}</div>` : ""}
    <input class="input" id="pr-q" type="search" placeholder="${esc(t("pr.search"))}" aria-label="${esc(t("pr.searchLabel"))}" value="${esc(procOpts.q)}">
    <div class="seg" role="group" aria-label="${esc(t("pr.view"))}"><button type="button" data-group="0" aria-pressed="${!procOpts.group}">${esc(t("pr.perProc"))}</button><button type="button" data-group="1" aria-pressed="${procOpts.group}">${esc(t("pr.perApp"))}</button></div>
    <button class="btn sm toggle" type="button" data-flagged aria-pressed="${procOpts.flagged}">${procOpts.flagged ? icon.check : icon.watch} ${esc(t("pr.onlyFlagged"))}</button>
    <span class="spacer"></span><span class="muted small">${esc(t("pr.count", { n: procData?.count != null ? num(procData.count, 0) : na() }) + note)}</span>`);
  drawTable(s);
  fitHeight($("#pr-table"));
}

function drawTable(s) {
  const el = $("#pr-table");
  if (!el || !s) return;
  if (!procData) return setHTML(el, `<p class="sr-only" role="status">${esc(t("cc.loading", { what: t("pr.list") }))}</p>${'<div class="skel" style="height:22px;margin-top:10px"></div>'.repeat(8)}`);
  if (!procData.available) return setHTML(el, unavailable(procData, t("pr.list")));
  const q = procOpts.q.toLowerCase();
  // The daemon reports % of one core (like ps); shown as % of the whole machine,
  // the same unit as the CPU card and Memory → Top processes.
  const ncpu = procData.ncpu || s.cpu?.cores?.length || 1;
  const share = (v) => (v || 0) / ncpu;
  let rows = procData.rows.map((r) => ({ ...r, cpu: share(r.cpu), spark_cpu: r.spark_cpu?.map(share) }))
    .filter((r) => !q || `${r.name} ${r.user} ${r.cmd} ${r.pid}`.toLowerCase().includes(q));
  const flagged = procData.rows.filter((r) => r.flags?.length);
  if (procOpts.flagged) rows = rows.filter((r) => r.flags?.length);
  const anyFlag = flagged.length > 0;
  setHTML($("#pr-flag"), anyFlag ? `<div class="attn watch" style="margin-bottom:10px"><span class="ic" aria-hidden="true">${icon.watch}</span><span class="txt"><b>${esc(t("pr.flagged", { n: flagged.length }))}</b>${flagged.slice(0, 4).map((r) => `<span data-raw>${esc(r.name)} (${esc(r.pid)})</span>: ${r.flags.map(flagText).join(", ")}`).join(" · ")}</span></div>` : "");
  if (!rows.length) {
    return setHTML(el, stateBox(procOpts.flagged ? icon.healthy : icon.info, t(procOpts.flagged ? "pr.noneFlagged" : "pr.noMatch"), procOpts.flagged ? t("pr.flagsExplain") : ""));
  }
  const key = procOpts.sort, dir = procOpts.dir;
  const th = (k, l, n, tip = k === "cpu" ? t("cpu.unitTip") : "") => {
    const sorted = key === k ? (dir > 0 ? "ascending" : "descending") : "none";
    return `<th class="sortable ${n ? "num" : ""}" aria-sort="${sorted}"${tip ? ` title="${esc(tip)}"` : ""}><button type="button" data-sort="${k}" aria-label="${esc(t("pr.sortBy", { col: l }))}">${esc(l)}${key === k ? (dir > 0 ? " ↑" : " ↓") : ""}</button></th>`;
  };
  // What "% memory" is relative to: the WSL VM's memory, or the machine's RAM.
  const guest = feat("guest", s);
  const memPct = guest ? t("pr.col.memPctWsl", { total: bytes(s.memory?.wsl?.total) }) : t("pr.col.memPct");
  const flagsTh = anyFlag ? `<th title="${esc(t("pr.flagsExplain"))}">${esc(t("pr.col.flags"))}</th>` : "";
  const cmp = (a, b) => dir * ((a[key] ?? 0) > (b[key] ?? 0) ? 1 : (a[key] ?? 0) < (b[key] ?? 0) ? -1 : 0);
  if (procOpts.group) {
    const g = new Map();
    for (const r of rows) {
      const x = g.get(r.name) || { name: r.name, count: 0, cpu: 0, rss: 0, mem_pct: 0, users: new Set(), flags: 0 };
      x.count++; x.cpu += r.cpu; x.rss += r.rss; x.mem_pct += r.mem_pct; x.users.add(r.user); x.flags += r.flags?.length ? 1 : 0;
      g.set(r.name, x);
    }
    const list = [...g.values()].sort(cmp);
    return setHTML(el, `<table class="t"><thead><tr>${th("name", t("pr.col.app"))}${th("cpu", t("pr.col.cpu"), 1)}${th("rss", t("pr.col.rss"), 1)}${th("mem_pct", memPct, 1)}${th("count", t("pr.col.procs"), 1)}<th>${esc(t("pr.col.user"))}</th>${flagsTh}</tr></thead><tbody>
      ${list.map((x) => `<tr><td title="${esc(x.name)}"><b>${esc(x.name)}</b></td><td class="num">${num(x.cpu, 1)}</td><td class="num">${bytes(x.rss)}</td><td class="num">${num(x.mem_pct, 1)}</td><td class="num">${x.count}</td><td>${esc([...x.users].join(", "))}</td>${anyFlag ? `<td>${x.flags ? pill("watch", `${x.flags}`) : ""}</td>` : ""}</tr>`).join("")}</tbody></table>`);
  }
  rows = [...rows].sort(cmp);
  const shown = rows.slice(0, 400);
  // One scale per column: CPU 0-100 % (or above, with several cores), memory up to the column max.
  const cpuMax = 100;
  const rssMax = Math.max(1, ...shown.flatMap((r) => r.spark_rss || [0]));
  // Name, CPU and memory first, so they stay on screen on a phone.
  // The command takes whatever width is left (td.grow) and is cut with an ellipsis,
  // so the table never gets wider than its card; long headers wrap.
  setHTML(el, `<table class="t wrap-head"><thead><tr>${th("name", t("pr.col.name"))}${th("cpu", t("pr.col.cpu"), 1)}${th("rss", t("pr.col.rss"), 1)}${th("mem_pct", memPct, 1)}<th>${esc(t("pr.col.cpu5"))}</th><th>${esc(t("pr.col.rss5"))}</th>${th("pid", t("pr.col.pid"), 1)}${th("user", t("pr.col.user")).replace('<th class="sortable ', '<th class="c-user sortable ')}${th("uptime_s", t("pr.col.uptime"), 1)}<th>${esc(t("pr.col.cmd"))}</th>${flagsTh}</tr></thead><tbody>
    ${shown.map((r) => `<tr class="${r.flags?.length ? "hl" : ""}"><td title="${esc(r.name)}"><b>${esc(r.name)}</b>${r.state === "Z" && !r.flags?.includes("zombie") ? ` <span title="${esc(t("flag.zombieTip"))}">${pill("watch", t("flag.zombie"))}</span>` : ""}</td><td class="num">${num(r.cpu, 1)}</td><td class="num">${bytes(r.rss)}</td><td class="num">${num(r.mem_pct, 1)}</td>
      <td>${r.spark_cpu ? sparkline(r.spark_cpu, { max: cpuMax, w: 56 }) : ""}</td><td>${r.spark_rss ? sparkline(r.spark_rss, { color: "var(--s2)", max: rssMax, w: 56 }) : ""}</td>
      <td class="num mono">${esc(r.pid)}</td><td class="c-user">${esc(r.user)}</td><td class="num">${duration(r.uptime_s)}</td>
      <td class="mono grow">${r.cmd ? `<button type="button" class="cell-btn ${openCmds.has(String(r.pid)) ? "open" : "ellipsis"}" data-cmd="${esc(r.pid)}" aria-expanded="${openCmds.has(String(r.pid))}" title="${esc(openCmds.has(String(r.pid)) ? "" : r.cmd)}">${esc(r.cmd)}</button>` : ""}</td>${anyFlag ? `<td>${(r.flags || []).map((f) => `<span title="${esc(flagTip(f))}">${pill("watch", flagLabel(f))}</span>`).join(" ")}</td>` : ""}</tr>`).join("")}</tbody></table>`);
}

function flagLabel(f) {
  return ["zombie", "mem_rising", "cpu_high"].includes(f) ? t(`flag.${f}`) : f;
}

/** What a flag means, in a sentence (tooltip). */
const flagTip = (f) => (["zombie", "mem_rising", "cpu_high"].includes(f) ? t(`flag.${f}Tip`) : "");

/** A flag in words with its meaning on hover and focus. */
const flagText = (f) => `<span class="has-tip" title="${esc(flagTip(f))}">${esc(flagLabel(f))}</span>`;

// ---------- hardware (battery, disks, temperature) ----------
/** Battery chemistry codes from the firmware, in words. */
function chemistry(code) {
  const c = (code || "").toUpperCase().replace(/[^A-Z]/g, "");
  const key = { LIP: "lipo", LIPO: "lipo", LION: "lion", LI: "lion", LIION: "lion", NIMH: "nimh", NICD: "nicd", PBAC: "pbac", NIZN: "nizn", RAM: "ram", UNKNOWN: "unknown", UNK: "unknown" }[c];
  return key ? t(`bt.chem.${key}`) : code;
}

function battery(s, root) {
  if (!root.querySelector("#bt-main")) {
    root.innerHTML = `<div class="grid row-hw" id="hw-row1"><div class="card" id="bt-main"></div><div class="stack" id="bt-right"><div class="card" id="bt-hist"></div></div></div>
      <div class="grid cols-2 section-gap" id="hw-row2"><div class="card" id="hw-ssd"></div><div class="card" id="hw-temp"></div></div>`;
  }
  const b = s.battery?.data || {};
  const bat = b.batteries?.[0];
  const noBat = b.present === false;
  const win = winHost(s);
  $("#bt-main").hidden = noBat;
  $("#bt-hist").hidden = noBat;
  $("#hw-row1").hidden = noBat;
  if (!noBat) {
    if (!bat) setHTML($("#bt-main"), unavailable(s.battery, t("bt.battery")));
    else {
      const h = (bat.full_mwh / bat.design_mwh) * 100;
      const st = bat.status || {};
      const rate = st.rate_mw;
      // "Charging" at 0 W is the same as plugged in and holding.
      const charging = st.charging && rate !== 0;
      const holding = b.ac_online && !charging && !st.discharging && (b.percent ?? 100) < 100;
      const state = charging ? t("bt.charging") : st.discharging ? t("bt.discharging") : b.ac_online ? t("bt.plugged") : t("bt.onBattery");
      const remain = st.discharging && rate < 0 ? (st.capacity_mwh / -rate) * 3600 : b.life_time_s;
      // The pill speaks about charge, so it takes the charge alert's level;
      // the health bar takes the health level from the same thresholds as its alert.
      const chargeLvl = levelOf(s, ["battery-low"]);
      const healthLvl = levelClass(s.health.find((x) => x.key === "battery")?.level || "healthy");
      // The model name is the firmware's own text (data), so it is marked as such.
      const type = [esc(chemistry(bat.chemistry)), bat.name ? esc(t("bt.model", { v: "\u0001" })).replace("\u0001", `<span data-raw>${esc(bat.name)}</span>`) : ""].filter(Boolean).join(" · ");
      setHTML($("#bt-main"), `<div class="card-head"><h2 class="card-title">${esc(t("bt.battery"))}</h2><span class="spacer"></span>${b.percent != null ? pill(chargeLvl, t("bt.chargePill", { v: num(b.percent, 0) })) : ""}</div>
        ${big(num(h, 1), t("bt.healthUnit"), win ? "FullChargedCapacity / DesignedCapacity (IOCTL_BATTERY_QUERY_INFORMATION)" : `full / design (${s.battery.source || ""})`, s.battery.ts)}
        <div class="hbar-track" style="margin:8px 0 14px" aria-hidden="true"><div class="hbar-fill ${healthLvl === "info" ? "healthy" : healthLvl}" style="width:${Math.min(100, h)}%"></div><div class="hbar-target" style="left:calc(${s.thresholds.targets.battery_health_pct}% - 1px)"></div></div>
        <div class="stat-grid">
          <div class="stat"><div class="k">${esc(t("bt.design"))}</div><div class="v" ${src(bat.design_source, s.battery.ts)}>${num(bat.design_mwh / 1000, 1)} <small>Wh</small></div></div>
          <div class="stat"><div class="k">${esc(t("bt.fullNow"))}</div><div class="v">${num(bat.full_mwh / 1000, 1)} <small>Wh</small></div></div>
          <div class="stat"><div class="k">${esc(t("bt.cycles"))}</div><div class="v">${bat.cycle_count != null ? num(bat.cycle_count, 0) : naCell()}</div></div>
          <div class="stat"><div class="k">${esc(t("bt.charged"))}</div><div class="v" ${src(win ? "GetSystemPowerStatus" : s.battery.source, s.battery.ts)}>${b.percent != null ? `${num(b.percent, 0)}<small>%</small>` : naCell()}</div></div>
          <div class="stat"><div class="k">${esc(t("bt.status"))}</div><div class="v" style="font-size:14px">${esc(state)}</div>${holding ? `<div class="s">${esc(t("bt.holdingNote"))}</div>` : ""}</div>
          <div class="stat"><div class="k">${esc(t("bt.rate"))}</div><div class="v" ${src(t("bt.rateSrc"), s.battery.ts)}>${rate != null ? `${num(rate / 1000, 1)} <small>W</small>` : naCell()}</div></div>
          <div class="stat"><div class="k">${esc(t("bt.remaining"))}</div><div class="v">${remain ? duration(remain) : naCell()}</div></div>
          <div class="stat"><div class="k">${esc(t("bt.chem"))}</div><div class="v" style="font-size:14px">${type || esc(na())}</div></div>
        </div>`);
    }
    const bh = $("#bt-hist");
    if (!bh.querySelector("#bt-line")) {
      bh.innerHTML = `<div class="card-head"><h3 class="card-title">${esc(t("bt.trend"))}</h3><span class="spacer"></span><span class="card-sub">${esc(t("bt.every5"))}</span></div>
        <h4 class="chart-title" id="bt-line-title"></h4><div class="chart-box" data-hist id="bt-line"></div>
        <h4 class="chart-title" id="bt-line2-title" style="margin-top:14px"></h4><div class="chart-box" data-hist id="bt-line2"></div>`;
    }
    const hTitle = t("bt.healthTitle", { range: rangeLabel() });
    const cTitle = t("bt.chargeTitle", { range: rangeLabel() });
    $("#bt-line-title").textContent = hTitle;
    $("#bt-line2-title").textContent = cTitle;
    // Beside the battery card the two charts share its height (R1): 100 to 140 px each.
    const side = window.innerWidth > 980 && getComputedStyle($("#bt-main").parentElement).gridTemplateColumns.split(" ").length > 1;
    const btH = side ? Math.max(100, Math.min(140, Math.floor((naturalHeight($("#bt-main")) - 150) / 2))) : 140;
    const p1 = histChart($("#bt-line"), "battery.health", [{ key: "battery.health", name: t("bt.healthSeries") }], { height: btH, fmt: (v) => pct(v), kind: "pct", label: hTitle, emptyText: t("chart.collectingBattery") });
    const p2 = histChart($("#bt-line2"), "battery.percent", [{ key: "battery.percent", name: t("bt.chargedSeries"), color: "var(--s2)" }], { height: btH, fmt: (v) => pct(v, 0), kind: "pct", label: cTitle, emptyText: t("chart.collectingBattery") });
    Promise.all([p1, p2]).then(hwLayout);
  }
  const dh = s.disk_health;
  const disks = dh?.data?.disks || [];
  const TIB = 1024 ** 4;
  const tib = (v) => `${num(v / TIB, 1)} <small>TiB</small>`;
  const hstat = (k, v, sub = "", source = "") => `<div class="stat"><div class="k">${esc(k)}</div><div class="v" ${source ? src(source, dh.ts) : ""}>${v}</div>${sub ? `<div class="s">${esc(sub)}</div>` : ""}</div>`;
  // A failed check says what it needs ("needs smartmontools"), the same words
  // as Scheduled checks; the body gives the cause and the one action.
  const dhSub = dh?.status === "unavailable" && dh.reason_short ? capFirst(dh.reason_short) : dh?.ts ? t("hw.checked", { ago: ago(dh.ts) }) : t("hw.notChecked");
  setHTML($("#hw-ssd"), `<div class="card-head head-btn"><h3 class="card-title">${esc(t("hw.disks"))}</h3><span class="spacer"></span><span class="card-sub">${esc(dhSub)}</span>
      <button class="btn sm" type="button" data-job="disk_health" data-label="${esc(t("job.ssd"))}">${icon.refresh} ${esc(t("hw.check"))}</button></div>
    ${disks.length ? disks.map((d) => {
      const h = d.nvme_health || {};
      const tp = d.temperature || {};
      return `<div style="margin-bottom:14px"><h4 class="sub-head"><span>${esc(d.device?.model || `Disk ${d.index}`)} <span class="tag">${esc(d.device?.bus || "")}</span></span>${h.available ? ssdPill(s, h) : ""}</h4>
        ${h.available ? `<div class="stat-grid">
          ${hstat(t("hw.wear"), `${num(h.percentage_used, 0)}<small>%</small>`, t("hw.wearSub"), "NVMe health log: Percentage Used")}
          ${hstat(t("hw.temp"), `${num(h.temperature_c, 0)}<small> °C</small>`)}
          ${hstat(t("hw.spare"), `${num(h.available_spare_pct, 0)}<small>%</small>`, t("hw.spareSub"), "NVMe health log: Available Spare")}
          ${hstat(t("hw.hours"), num(h.power_on_hours, 0))}
          ${hstat(t("hw.written"), tib(h.data_written_bytes))}
          ${hstat(t("hw.read"), tib(h.data_read_bytes))}
          ${hstat(t("hw.unsafe"), num(h.unsafe_shutdowns, 0), t(h.media_errors ? "hw.unsafeSub" : "hw.unsafeSubOk"), "NVMe health log: Unsafe Shutdowns")}
          ${hstat(t("hw.mediaErr"), num(h.media_errors, 0), t(h.media_errors ? "hw.mediaErrSub" : "hw.mediaErrOk"))}
        </div>` : `<div class="muted small">${esc(t(h.needs_admin ? "hw.needsAdmin" : "hw.unsupported"))}${tp.available ? esc(t("hw.tempSuffix", { v: tp.celsius })) : ""}</div>`}</div>`;
    }).join("") : unavailable(dh, t("hw.diskHealth"))}`);
  const cpu = s.cpu;
  const temps = cpu.temps || [];
  const tempTitle = t("hw.tempTitle", { range: rangeLabel() });
  // The pill and the "hot" word follow the CPU temperature alert, so the card
  // agrees with the Hardware badge and Needs attention.
  const hotAlert = worstAlert(s, ["cpu-temp"]);
  const hottest = Math.max(...temps.map((z) => z.celsius), -Infinity);
  const heatOf = (c) => (hotAlert && c === hottest ? t("hw.hot") : heat(c));
  setHTML($("#hw-temp"), `<div class="card-head"><h3 class="card-title">${esc(t("hw.tempLoad"))}</h3><span class="spacer"></span>${hotAlert ? pill(hotAlert.level, capFirst(t("hw.hot"))) : ""}</div>
    <div class="stat-grid">
      ${temps.map((z, i) => `<div class="stat"><div class="k">${esc(zoneName(z.zone, i, temps.length))}</div><div class="v" data-label="${esc(zoneName(z.zone, i, temps.length))}" ${src(`${win ? "PDH \\Thermal Zone Information(*)\\Temperature" : cpu.source}: ${z.zone}`, cpu.ts)}>${num(z.celsius, 0)}<small> °C</small></div><div class="s">${esc(t("hw.heatSub", { state: heatOf(z.celsius) }))}</div></div>`).join("") || `<div class="muted">${esc(t("hw.noCpuTemp"))}</div>`}
      <div class="stat"><div class="k">${esc(t("hw.cpuHost", { host: hostName(s) }))}</div><div class="v">${pct(cpu.host_total)}</div></div>
      ${feat("vmmem", s) ? `<div class="stat"><div class="k">${esc(t("hw.wslShare"))}</div><div class="v">${pct(cpu.wsl_share)}</div></div>` : ""}
    </div>
    <div id="temp-hist"${temps.length ? "" : " hidden"}><h4 class="chart-title" style="margin-top:14px">${esc(tempTitle)}</h4>
    <div class="chart-box" data-hist id="temp-line"></div></div>`);
  const drawTemp = () => histChart($("#temp-line"), "cpu.temp", [{ key: "cpu.temp", name: t("hw.cpuTempSeries") }], { height: 130, fmt: (v) => `${num(v, 0)} °C`, kind: "temp", label: tempTitle });
  // No readable sensor now: the chart shows only when there is history to show,
  // never "Collecting data" under "CPU temperature is not readable".
  if (temps.length) drawTemp();
  else loadHistory("cpu.temp").then((d) => { if ((d["cpu.temp"] || []).length >= 2 && show($("#temp-hist"), true)) drawTemp(); });
  hwLayout();
  bindGo(root);
}

/**
 * While both battery charts are still collecting (a new install), "Battery
 * over time" is one line, and disk health and temperature stack under it
 * beside the battery card instead of leaving a tall, nearly empty card (R1).
 */
function hwLayout() {
  const right = $("#bt-right"), row2 = $("#hw-row2"), hist = $("#bt-hist");
  if (!right || !row2) return;
  const collecting = window.innerWidth > 980 && !hist.hidden && !!$("#bt-line .empty-chart") && !!$("#bt-line2 .empty-chart");
  hist.classList.toggle("collecting", collecting);
  for (const id of ["hw-ssd", "hw-temp"]) {
    const el = $(`#${id}`);
    if (collecting && el.parentElement !== right) right.appendChild(el);
    if (!collecting && el.parentElement !== row2) row2.appendChild(el);
  }
  row2.hidden = row2.children.length === 0;
  // Without a temperature chart the temperature card is one short line: it and
  // disk health each take a full row instead of a lopsided pair (R1).
  const short = !collecting && $("#temp-hist")?.hidden;
  for (const id of ["hw-ssd", "hw-temp"]) $(`#${id}`).style.gridColumn = short ? "1 / -1" : "";
}

/** SSD pill: SMART critical warning, else the level of the SSD alerts (same thresholds). */
function ssdPill(s, h) {
  if (h.critical_warning) return pill("critical", t("hw.smartWarn"));
  const lvl = levelOf(s, ["ssd-wear", "ssd-media", "ssd-temp"]);
  return lvl === "healthy" ? pill("healthy", t("hw.smartOk")) : pill(lvl);
}

// ---------- suggested fixes ----------
const RUN_LEVEL = { done: "healthy", failed: "critical", cancelled: "neutral", reverted: "neutral", pending: "watch", running: "watch", external: "watch" };

function actions(s, root) {
  if (!root.querySelector("#ac-list")) root.innerHTML = `<div class="card" id="ac-list"></div><div class="card section-gap" id="ac-runs"></div>`;
  const recs = s.recommendations;
  // The page title already says "Suggested fixes"; the card keeps it for screen readers.
  const first = recs.find((r) => r.available);
  // "Frees the most" here too, by the same rule as on the Command center.
  const sized = recs.filter((r) => r.available && !r.manual && r.est_bytes);
  const biggest = sized.length > 1 ? sized.reduce((a, b) => (b.est_bytes > a.est_bytes ? b : a)) : null;
  setHTML($("#ac-list"), `<div class="card-head"><h2 class="sr-only">${esc(t("ac.title"))}</h2><span class="card-sub">${esc(t("ac.sub"))}</span></div>
    ${recs.length ? `<div class="fix-list">${recs.map((r) => fixRow(s, r, { top: r === first, primary: r === first, summary: true, heading: "h3", biggest: r === biggest })).join("")}</div>` : stateBox(icon.healthy, t("ac.noneAvail"), "")}`);
  const runs = s.runs;
  const stLbl = (st) => (RUN_LEVEL[st] ? t(`run.${st}`) : st);
  setHTML($("#ac-runs"), `<div class="card-head"><h3 class="card-title">${esc(t("ac.runs"))}</h3><span class="spacer"></span></div>
    <div class="table-wrap"><table class="t stackable"><thead><tr><th>${esc(t("ac.col.time"))}</th><th>${esc(t("ac.col.action"))}</th><th>${esc(t("ac.col.status"))}</th><th>${esc(t("ac.col.result"))}</th><th>${esc(t("ac.col.undo"))}</th></tr></thead><tbody>
    ${runs.map((r) => {
      const btn = r.status === "pending" ? `<button class="btn sm" type="button" data-undo="${esc(r.id)}" data-cancel="1">${icon.close} ${esc(t("btn.cancel"))}</button>`
        : r.status === "done" && r.has_backup ? `<button class="btn sm" type="button" data-undo="${esc(r.id)}">${icon.undo} ${esc(t("btn.undo"))}</button>` : "";
      // Empty cells say "n/a"; on a phone they are left out of the stacked row.
      return `<tr><td class="muted s-meta" style="white-space:nowrap">${hhmm(r.created_ts)} · ${dateShort(r.created_ts)}</td><td class="s-main">${prose(r.title)}</td><td class="s-val">${pill(RUN_LEVEL[r.status] || "neutral", stLbl(r.status))}</td>
      <td class="small ${r.result ? "s-detail" : "s-empty"}">${r.result ? `${expandCell(`run-${r.id}`, r.result)}${techBox(r.technical)}` : naCell()}</td>
      <td class="${btn ? "s-act" : "s-empty"}">${btn || naCell()}</td></tr>`;
    }).join("") || `<tr><td colspan="5" class="muted s-main">${esc(t("ac.none"))}</td></tr>`}</tbody></table></div>`);
  bindGo(root);
}

// ---------- log ----------
// Filtering and paging happen in the daemon (GET /api/events with kind, from,
// to, offset, limit); the page shows 50 rows inside a scroller.
const LOG_PAGE = 50;
const LOG_RANGES = { "15m": 15 * 60e3, "1h": 3600e3, "6h": 6 * 3600e3, "24h": 24 * 3600e3, "7d": 7 * 86400e3, "30d": 30 * 86400e3, all: 0 };
const logOpts = { kind: "all", range: "all", from: "", to: "", page: 0, error: "" };

/** "2026-11-30T14:05" (datetime-local) → unix ms, or null. */
const localMs = (v) => (v ? new Date(v).getTime() || null : null);
/** unix ms → "2026-11-30T14:05" in local time (datetime-local value). */
const localInput = (ms) => {
  const d = new Date(ms);
  const z = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${z(d.getMonth() + 1)}-${z(d.getDate())}T${z(d.getHours())}:${z(d.getMinutes())}`;
};

function logQuery() {
  const q = new URLSearchParams({ limit: LOG_PAGE, offset: logOpts.page * LOG_PAGE });
  if (logOpts.kind !== "all") q.set("kind", logOpts.kind);
  if (logOpts.range === "custom") {
    const from = localMs(logOpts.from), to = localMs(logOpts.to);
    if (from) q.set("from", from);
    if (to) q.set("to", to + 59999);
  } else if (LOG_RANGES[logOpts.range]) {
    q.set("from", Date.now() - LOG_RANGES[logOpts.range]);
  }
  return `/api/events?${q}`;
}

function loadLog(root) {
  log._at = Date.now();
  const url = logQuery();
  log._url = url;
  api(url).then((r) => {
    if (log._url !== url) return;
    log._data = r;
    // A filter that shrank the result can leave the page past the end.
    if (!r.events.length && r.total && logOpts.page > 0) { logOpts.page = Math.floor((r.total - 1) / LOG_PAGE); loadLog(root); return; }
    if (app.tab === "log") log(app.state, root);
  }).catch(() => {});
}

function log(s, root) {
  if (!root.querySelector("#lg")) {
    root.innerHTML = `<div class="card" id="lg"><div class="toolbar" id="lg-tools"></div><div id="lg-table" class="table-wrap fill"></div><div class="pager" id="lg-pager"></div></div>`;
  }
  if (!root._bound) {
    root._bound = true;
    const refresh = () => { logOpts.page = 0; log._data = null; loadLog(root); log(app.state, root); };
    root.addEventListener("click", (e) => {
      const b = e.target.closest("[data-lf]");
      if (b) { logOpts.kind = b.dataset.lf; refresh(); root.querySelector(`[data-lf="${logOpts.kind}"]`)?.focus(); return; }
      const r = e.target.closest("[data-lr]");
      if (r) {
        logOpts.range = r.dataset.lr;
        logOpts.error = "";
        if (logOpts.range === "custom" && !logOpts.from) {
          logOpts.from = localInput(Date.now() - 86400e3);
          logOpts.to = localInput(Date.now());
        }
        if (logOpts.range !== "custom") refresh(); else log(app.state, root);
        root.querySelector(`[data-lr="${logOpts.range}"]`)?.focus();
        return;
      }
      if (e.target.closest("#lg-apply")) {
        logOpts.from = $("#lg-from", root).value;
        logOpts.to = $("#lg-to", root).value;
        const f = localMs(logOpts.from), tt = localMs(logOpts.to);
        logOpts.error = f && tt && f > tt ? t("lg.badRange") : "";
        if (!logOpts.error) refresh(); else log(app.state, root);
        return;
      }
      const pg = e.target.closest("[data-page]");
      if (pg && !pg.disabled) { logOpts.page = Math.max(0, logOpts.page + Number(pg.dataset.page)); loadLog(root); $("#lg-table", root).scrollTop = 0; return; }
      // A detail cell opens to show the whole text.
      const d = e.target.closest("[data-ev]");
      if (d) { const id = d.dataset.ev; openEvents.has(id) ? openEvents.delete(id) : openEvents.add(id); log(app.state, root); }
    });
  }
  const kinds = ["all", "alert", "action", "scan", "system"];
  const ranges = [...Object.keys(LOG_RANGES), "custom"];
  const custom = logOpts.range === "custom";
  setHTML($("#lg-tools"), `<div class="seg" role="group" aria-label="${esc(t("lg.filter"))}">${kinds.map((k) => `<button type="button" data-lf="${k}" aria-pressed="${logOpts.kind === k}">${esc(t(`lg.${k}`))}</button>`).join("")}</div>
    <div class="seg" role="group" aria-label="${esc(t("lg.time"))}">${ranges.map((k) => `<button type="button" data-lr="${k}" aria-pressed="${logOpts.range === k}">${esc(t(`lg.r.${k}`))}</button>`).join("")}</div>
    ${custom ? `<div class="lg-custom" role="group" aria-label="${esc(t("lg.r.custom"))}">
      <label class="small" for="lg-from">${esc(t("lg.from"))}</label><input class="input dt" type="datetime-local" id="lg-from" value="${esc(logOpts.from)}">
      <label class="small" for="lg-to">${esc(t("lg.to"))}</label><input class="input dt" type="datetime-local" id="lg-to" value="${esc(logOpts.to)}">
      <button class="btn sm" type="button" id="lg-apply">${esc(t("lg.apply"))}</button>
      ${logOpts.error ? `<span class="small lg-err" role="alert">${esc(logOpts.error)}</span>` : ""}</div>` : ""}
    <span class="muted small">${esc(t("lg.meta"))}</span>`);
  if (!log._data || Date.now() - log._at > 15000) {
    if (!log._busy) { log._busy = true; setTimeout(() => (log._busy = false), 1000); loadLog(root); }
  }
  const data = log._data;
  const detail = detailCell;
  if (!data) {
    setHTML($("#lg-table"), `<p class="sr-only" role="status">${esc(t("cc.loading", { what: t("tab.log") }))}</p>${'<div class="skel" style="height:22px;margin-top:10px"></div>'.repeat(10)}`);
  } else {
    setHTML($("#lg-table"), `<table class="t stackable"><thead><tr><th>${esc(t("lg.col.time"))}</th><th>${esc(t("lg.col.kind"))}</th><th>${esc(t("lg.col.level"))}</th><th>${esc(t("lg.col.event"))}</th><th>${esc(t("lg.col.detail"))}</th></tr></thead><tbody>
      ${data.events.map((e) => `<tr><td class="muted s-meta" style="white-space:nowrap">${dateShort(e.ts)} ${hhmm(e.ts)}</td><td class="s-meta">${esc(kindLabel(e.kind))}</td><td class="s-val">${levelPill(e)}</td><td class="s-main ev"><b>${prose(e.title)}</b></td><td class="small grow ${e.detail ? "s-detail" : "s-empty"}">${detail(e)}${techBox(e.technical)}</td></tr>`).join("") || `<tr><td colspan="5" class="muted s-main">${esc(t("lg.empty"))}</td></tr>`}</tbody></table>`);
  }
  const total = data?.total ?? 0;
  const first = total ? logOpts.page * LOG_PAGE + 1 : 0;
  const last = Math.min(total, (logOpts.page + 1) * LOG_PAGE);
  setHTML($("#lg-pager"), data ? `<span class="small muted" role="status">${esc(t("lg.page", { a: num(first, 0), b: num(last, 0), n: num(total, 0) }))}</span><span class="spacer"></span>
    <nav class="pager-btns" aria-label="${esc(t("lg.pages"))}"><button class="btn sm" type="button" data-page="-1" ${logOpts.page === 0 ? "disabled" : ""}>${esc(t("lg.prev"))}</button>
    <button class="btn sm" type="button" data-page="1" ${last >= total ? "disabled" : ""}>${esc(t("lg.next"))}</button></nav>` : "");
  fitHeight($("#lg-table"));
}
