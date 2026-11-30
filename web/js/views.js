// View renderers. Each section only touches the DOM when its HTML changed, so
// hover states and charts survive the 3-second poll. Panels that do not apply
// to the platform (WSL, commit/pagefile, Windows scan…) are hidden, not empty.
// Layout rules (DESIGN.md): one focal point per tab, a figure appears once per
// screen, card titles are the links, tables always sit in a horizontal scroller.

import { app, api, feat, go, graceSeconds, hostName, moduleTab, platform, review, startJob, undoRun, unixScanLabel } from "./app.js";
import { bindTips, columns, gauge, lineChart, segbar, sparkline, SERIES } from "./charts.js";
import { ago, bytes, bytesParts, dateShort, duration, esc, GIB, hhmm, inFuture, na, num, pct, src } from "./fmt.js";
import { calloutText, renderHero } from "./hero.js";
import { levelClass, levelLabel, locale, riskClass, riskLabel, t } from "./i18n.js";
import { icon, statusIcon } from "./icons.js";

const $ = (sel, root = document) => root.querySelector(sel);
const hist = {};
let procData = null;
let procOpts = { distro: null, q: "", sort: "cpu", dir: -1, group: false, flagged: false };
let logFilter = "all";

// ---------- helpers ----------
// Attributes that identify a control across re-renders (to keep keyboard focus).
const FOCUS_KEYS = ["id", "data-review", "data-job", "data-undo", "data-sort", "data-lf", "data-group", "data-distro", "data-flagged", "data-key", "href"];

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

/** Show or hide a panel; hidden panels keep their DOM so charts survive. */
function show(el, on) {
  if (el) el.hidden = !on;
  return on;
}

const pill = (level, text) => `<span class="pill ${levelClass(level)}">${statusIcon(level)}${esc(text ?? levelLabel(level))}</span>`;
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
  if (m?.reason) return stateBox(icon.info, t("common.unavailable", { what }), m.reason);
  return stateBox(icon.clock, t("common.waiting", { what }), t("common.waitingSub"));
}

function stateBox(ic, title, body, cls = "") {
  return `<div class="state ${cls}" role="status">${ic}<div><b>${esc(title)}</b>${body ? `<br><span>${esc(body)}</span>` : ""}</div></div>`;
}

function bindGo(root) {
  root.querySelectorAll("[data-go]").forEach((b) => (b.onclick = () => go(b.dataset.go)));
  root.querySelectorAll("[data-review]").forEach((b) => (b.onclick = () => review(b.dataset.review)));
  root.querySelectorAll("[data-job]").forEach((b) => (b.onclick = () => startJob(b.dataset.job, b.dataset.label || b.dataset.job)));
  root.querySelectorAll("[data-undo]").forEach((b) => (b.onclick = () => undoRun(b.dataset.undo)));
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
const sysName = (s) => s.storage?.system_volume_name || "C:";
/** Alert id of the system volume's free-space rule ("disk-free-C", "disk-free-root"). */
const diskAlert = (s) => `disk-free-${s.storage?.c?.letter || s.storage?.c?.id || "C"}`;
const diskApi = (s) => (winHost(s) ? `GetDiskFreeSpaceExW(${sysName(s)}\\)` : `statvfs(${sysName(s)})`);
const diskTitle = (s) => (s.storage?.c?.letter ? t("disk.letter", { name: sysName(s) }) : t("disk.system"));
const volName = (v) => (v.letter ? `${v.letter}:` : v.mount || v.label || v.id || "?");
const isSystemVol = (s, v) => v.system === true || (!!v.letter && `${v.letter}:` === sysName(s));
const consumerLabel = (s, c) => (c.kind === "windows" || c.kind === "host" ? t("hero.hostApps", { host: hostName(s) }) : c.label);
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

// ---------- public hooks ----------
const SKELETONS = {
  command: `<div class="hero-frame"><div class="hero"><div class="panel"><div class="skel" style="height:240px"></div></div><div class="hero-scene"></div><div class="panel"><div class="skel" style="height:200px"></div></div></div></div>
    <div class="grid row-2"><div class="card"><div class="skel" style="height:180px"></div></div><div class="card"><div class="skel" style="height:180px"></div></div></div>`,
  storage: `<div class="card"><div class="skel" style="height:24px;width:40%"></div><div class="skel" style="height:220px;margin-top:14px"></div></div>
    <div class="card section-gap"><div class="skel" style="height:160px"></div></div>`,
  memory: `<div class="grid cols-3"><div class="card"><div class="skel" style="height:260px"></div></div><div class="card span-2"><div class="skel" style="height:260px"></div></div></div>`,
  processes: `<div class="card"><div class="skel" style="height:36px;width:60%"></div>${'<div class="skel" style="height:22px;margin-top:10px"></div>'.repeat(8)}</div>`,
  battery: `<div class="grid cols-3"><div class="card"><div class="skel" style="height:240px"></div></div><div class="card span-2"><div class="skel" style="height:240px"></div></div></div>`,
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
  log._events = null;
}

export function render(tab, s) {
  const root = $(`#view-${tab}`);
  if (root.getAttribute("aria-busy")) { root.innerHTML = ""; root._html = null; root.removeAttribute("aria-busy"); }
  ({ command, storage, memory, processes, battery, actions, log })[tab]?.(s, root);
  const p = platform(s);
  document.getElementById("machine-chip").textContent = [p.host, p.guest, s.distro, p.arch].filter(Boolean).join(" · ");
}

/** Draw a history chart once per range/key (not on every poll). */
function histChart(el, keys, series, opts) {
  if (!el) return;
  const sig = `${keys}|${app.range}|${el.clientWidth}|${opts.label || ""}`;
  if (el._key === sig) return;
  el._key = sig;
  loadHistory(keys).then((data) => {
    const ser = series.map((x, i) => ({ name: x.name, color: x.color || SERIES[i], points: (data[x.key] || []).map((p) => [p[0], x.map ? x.map(p[1]) : p[1]]) }));
    lineChart(el, ser, opts);
  });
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
      </div></section>
      <div class="grid row-2"><div class="card" id="cc-approvals"></div><div class="card" id="cc-trend"></div></div>
      <div class="grid row-3"><div class="card" id="cc-activity"></div><div class="card" id="cc-maint"></div></div>`;
  }
  ccBrief(s, $("#cc-brief"));
  ccScene(s, $("#cc-scene"));
  ccGauge(s, $("#cc-gauge"));
  ccApprovals(s, $("#cc-approvals"));
  ccTrend(s, $("#cc-trend"));
  ccActivity(s, $("#cc-activity"));
  ccMaint(s, $("#cc-maint"));
  bindGo(root);
}

const HEALTH_KEYS = ["storage", "memory", "battery"];

function healthBars(s) {
  const noBat = s.battery?.data?.present === false;
  return s.health.filter((h) => !(h.key === "battery" && noBat)).map((h) => {
    const known = HEALTH_KEYS.includes(h.key);
    const w = h.value == null ? 0 : Math.min(100, h.value);
    const lvl = h.level === "n/a" ? "info" : levelClass(h.level);
    const label = known ? t(`health.${h.key}`) : h.label;
    const value = h.value == null ? t("health.na") : known ? t(`health.${h.key}Val`, { v: num(h.value, 1) }) : h.value_label;
    const target = h.target != null ? t("health.target", { v: num(h.target, 0) }) : h.target_label;
    const source = h.key === "storage" ? diskApi(s) : h.key === "memory" ? s.memory?.host?.source : s.battery?.source;
    return `<div class="hbar"><div class="hbar-top"><span>${esc(label)}${h.level !== "n/a" && lvl !== "healthy" ? ` <span class="sr-only">(${esc(levelLabel(lvl))})</span>` : ""}</span><span><b ${src(source, s.now)}>${esc(value)}</b> <span class="muted small">${esc(target)}</span></span></div>
      <div class="hbar-track" aria-hidden="true"><div class="hbar-fill ${lvl}" style="width:${w}%"></div>${h.target != null ? `<div class="hbar-target" style="left:calc(${Math.min(100, h.target)}% - 1px)"></div>` : ""}</div></div>`;
  }).join("");
}

function ccBrief(s, el) {
  const b = s.briefing;
  // One list: every active alert, worst first; each row opens its tab.
  const shown = s.alerts.slice(0, 5);
  const more = s.alerts.length - shown.length;
  setHTML(el, `
    <div class="card-head" style="margin-bottom:0"><h2 class="brief-title">${esc(t("cc.briefing"))}</h2><span class="spacer"></span>${infoBtn()}</div>
    <div class="brief-text">${b.lines.map((l) => `<p>${esc(l)}</p>`).join("")}</div>
    <h3 class="sub-head"><span>${esc(t("cc.attention"))}</span>${s.alerts.length ? `<a href="#/actions">${esc(t("tab.actions"))}</a>` : ""}</h3>
    ${shown.length ? `<ul class="attn-list">${shown.map((a) => `<li><a class="attn ${levelClass(a.level)}" href="#/${moduleTab(a.module)}"><span class="ic" aria-hidden="true">${statusIcon(a.level)}</span><span class="txt"><b>${esc(a.title)}</b><span class="sr-only">${esc(levelLabel(a.level))}. </span><span ${src(a.source, s.now)}>${esc(a.detail)}</span></span></a></li>`).join("")}</ul>
      ${more > 0 ? `<p class="small" style="margin:8px 0 0"><a href="#/log">${esc(t("common.more", { n: more }))}</a></p>` : ""}`
      : `<div class="attn healthy"><span class="ic" aria-hidden="true">${icon.healthy}</span><span class="txt"><b>${esc(t("cc.allClear"))}</b>${esc(t("cc.allClearSub"))}</span></div>`}
    <h3 class="sub-head" style="margin-top:14px"><span>${esc(t("cc.health"))}</span><span class="muted small" style="font-weight:400">${esc(t("cc.healthLegend"))}</span></h3>
    ${healthBars(s)}
    <div class="brief-meta">${esc(t("cc.briefMeta", { time: b.time, n: b.signals }))}</div>`);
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
    if (c.key === "docker") out.sub = st.docker?.used_bytes != null ? t("hero.onHostReal", { v: bytes(c.bytes), real: bytes(st.docker.used_bytes) }) : t("hero.onHost", { v: bytes(c.bytes) });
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
  const sub = t("hero.freeSub", { free: bytes(c.free), pct: pct((c.free / c.total) * 100) }) + (c.letter ? "" : ` · ${sysName(s)}`);
  renderHero(el, { total: c.total, consumers: heroConsumers(s), levels, diskLabel: diskTitle(s), diskSub: sub, diskName: sysName(s) }, () => go("storage"), $("#cc-legend"));
}

/** Memory segments: Windows/WSL real/WSL cache/available with WSL, else in use/cache/free. */
function memSegments(s) {
  const m = s.memory;
  const w = m.host;
  if (feat("vmmem", s)) {
    const vm = m.derived.vm_claimed || 0;
    const real = Math.min(vm, m.derived.wsl_real_used || 0);
    return [
      { label: `${hostName(s)}: ${bytes(w.windows_only)}`, value: w.windows_only || 0, color: "var(--s1)", name: hostName(s) },
      { label: `${t("mem.seg.wslReal")}: ${bytes(real)}`, value: real, color: "var(--s2)", name: t("mem.seg.wslReal") },
      { label: t("mem.segLabel.wslCache", { v: bytes(vm - real) }), value: Math.max(0, vm - real), color: "var(--s3)", name: t("mem.seg.wslCache") },
      { label: `${t("mem.seg.available")}: ${bytes(w.available)}`, value: w.available || 0, color: "var(--s4)", name: t("mem.seg.available") },
    ];
  }
  const cache = Math.min(w.cached || 0, w.available || 0);
  const free = Math.max(0, (w.available || 0) - cache);
  return [
    { label: `${t("mem.seg.inUse")}: ${bytes(w.in_use)}`, value: w.in_use || 0, color: "var(--s1)", name: t("mem.seg.inUse") },
    { label: `${t("mem.seg.cache")}: ${bytes(cache)}`, value: cache, color: "var(--s3)", name: t("mem.seg.cache") },
    { label: `${t("mem.seg.free")}: ${bytes(free)}`, value: free, color: "var(--s4)", name: t("mem.seg.free") },
  ];
}

/** Segments drawn on the gauge: everything except the "available"/"free" remainder. */
const gaugeSegs = (s) => memSegments(s).slice(0, feat("vmmem", s) ? 3 : 2);

function ccGauge(s, el) {
  const m = s.memory;
  const w = m.host;
  if (w?.total == null) return setHTML(el, unavailable(s.modules.host_fast, t("tab.memory")));
  const vm = feat("vmmem", s);
  const [n, u] = bytesParts(w.in_use, "GiB");
  const stats = vm
    ? [
      [`${swatch("var(--s1)")}${esc(hostName(s))}`, bytes(w.windows_only), t("mem.hostMinusVm")],
      [`${swatch("var(--s2)")}${esc(t("mem.wsl"))}`, bytes(m.derived.vm_claimed), m.vmmem?.source],
      [`${swatch("var(--s4)")}${esc(t("mem.seg.available"))}`, bytes(w.available), "GlobalMemoryStatusEx.ullAvailPhys"],
    ]
    : [
      [`${swatch("var(--s1)")}${esc(t("mem.seg.inUse"))}`, bytes(w.in_use), w.source],
      [`${swatch("var(--s3)")}${esc(t("mem.seg.cache"))}`, w.cached != null ? bytes(w.cached) : na(), w.source],
      [`${swatch("var(--s4)")}${esc(t("mem.seg.available"))}`, bytes(w.available), w.source],
    ];
  const caption = vm
    ? t("mem.ramUsed", { pct: pct((w.in_use / w.total) * 100), cache: bytes(m.derived.vm_cache_held) })
    : t("mem.ramUsedHost", { pct: pct((w.in_use / w.total) * 100), cache: w.cached != null ? bytes(w.cached) : na() });
  setHTML(el, `
    <div class="card-head" style="margin-bottom:4px">${titleLink("memory", t("mem.now"), "h2", "brief-title")}<span class="spacer"></span>${infoBtn(t(vm ? "mem.nowTipWsl" : "mem.nowTip"))}</div>
    <div class="gauge-wrap chart-box">${gauge(gaugeSegs(s), w.total, { label: `${t("chart.gauge")}: ${bytes(w.in_use)} / ${bytes(w.total)}` })}
      <div class="gauge-center"><div class="num" ${src(w.source, m.ts)}>${n}</div><div class="unit">${esc(t("mem.usedOf", { unit: u, total: bytes(w.total) }))}</div></div>
    </div>
    <div class="gauge-scale" aria-hidden="true"><span>0</span><span>${num(w.total / GIB, 0)}</span></div>
    <div class="small muted gauge-cap" style="text-align:center;margin-top:8px">${esc(caption)}</div>
    <div class="mini-stats">
      ${stats.map(([k, v, source]) => `<div><div class="k">${k}</div><div class="v" ${src(source, m.ts)}>${v}</div></div>`).join("")}
    </div>`);
}

const planIcon = (r) => (r.id.startsWith("compact") ? icon.disk : r.id.startsWith("wslconfig") ? icon.chip : r.id.startsWith("docker") ? icon.docker : icon.doc);

function ccApprovals(s, el) {
  const recs = s.recommendations.filter((r) => !r.manual);
  const avail = recs.filter((r) => r.available);
  // Lead with the plan that frees the most; the tag says so only when it is true.
  const sized = avail.filter((r) => r.est_bytes);
  const top = sized.length ? sized.reduce((a, b) => (b.est_bytes > a.est_bytes ? b : a)) : avail[0];
  const rest = avail.filter((r) => r !== top);
  const wsl = feat("wsl", s);
  const name = sysName(s);
  const facts = (r) => `<dl class="facts">
      <div><dt>${esc(t("ap.estimate"))}</dt><dd>${esc(r.est_label)}</dd></div>
      <div><dt>${esc(t("ap.admin"))}</dt><dd>${esc(r.needs_admin ? t(winHost(s) ? "common.yesUac" : "common.yes") : t("common.no"))}</dd></div>
      ${wsl ? `<div><dt>${esc(t("ap.wslShutdown"))}</dt><dd>${esc(t(r.needs_wsl_shutdown ? "common.yes" : "common.no"))}</dd></div>` : ""}
      <div><dt>${esc(t("ap.riskUndo"))}</dt><dd>${esc(riskLabel(r.risk))} · ${esc(t(r.reversible ? "ap.undoYes" : "ap.undoNo"))}</dd></div></dl>`;
  const sub = s.reclaim_estimate && diskPlans(s).length
    ? t("ap.subFree", { ready: avail.length, v: bytes(s.reclaim_estimate), name })
    : t("ap.sub", { ready: avail.length, held: recs.length - avail.length });
  const meta = (r) => [r.est_label, riskLabel(r.risk), r.needs_admin ? t("ap.adminTag") : "", r.needs_wsl_shutdown ? t("ap.stopsWsl") : ""].filter(Boolean).join(" · ");
  setHTML(el, `
    <div class="card-head">${titleLink("actions", t("ap.title"))}${infoBtn(t("kpi.reclaimSrc"))}<span class="spacer"></span><span class="card-sub" ${s.reclaim_estimate ? src(t("kpi.reclaimSrc"), s.storage.ts) : ""}>${esc(sub)}</span></div>
    ${top ? `<article class="approval top">
        <div class="approval-head"><div class="thumb" aria-hidden="true">${planIcon(top)}</div>
          <div class="grow"><div class="tags" style="margin-bottom:4px">${top.est_bytes && sized.length > 1 ? `<span class="tag">${esc(t("ap.biggest"))}</span>` : ""}${top.needs_wsl_shutdown ? pill("critical", t("ap.stopsWsl")) : ""}${top.needs_admin ? pill("watch", t("ap.adminTag")) : ""}</div>
          <h4 class="title" style="margin:0">${esc(top.title)}</h4><div class="small muted">${esc(top.summary)}</div></div></div>
        ${facts(top)}
        <div class="approval-foot"><span class="spacer"></span><button class="btn dark" type="button" data-review="${esc(top.id)}">${esc(t("common.review"))}</button></div>
      </article>` : stateBox(icon.healthy, t("ac.noneAvail"), "")}
    ${rest.slice(0, 3).map((r) => `<article class="approval"><div class="approval-head"><div class="thumb" aria-hidden="true">${planIcon(r)}</div>
        <div class="grow"><h4 class="title" style="font-size:13px;margin:0">${esc(r.title)}</h4><div class="small muted">${esc(meta(r))}</div></div>
        <button class="btn sm" type="button" data-review="${esc(r.id)}">${esc(t("common.review"))}</button></div></article>`).join("")}
    <p class="foot-note">${icon.shield}<span>${esc(t("ap.footer", { n: graceSeconds(s) }))}</span></p>`);
}

function ccTrend(s, el) {
  const c = s.storage.c || {};
  const name = sysName(s);
  const ex = s.extras || {};
  const proj = ex.disk_full_days != null ? t("kpi.fullIn", { n: num(ex.disk_full_days, 0) }) : ex.history_hours >= 6 ? t("kpi.notFalling") : t("kpi.needHistory", { n: num(ex.history_hours || 0, 1) });
  const title = t("cc.trend", { name, range: rangeLabel() });
  if (!el.querySelector("#cc-trend-line")) {
    el.innerHTML = `<div class="card-head"><h3 class="card-title" id="cc-trend-title"></h3><span class="spacer"></span></div>
      <div class="delta-row small" id="cc-trend-proj"></div><div class="chart-box" data-hist id="cc-trend-line" style="margin-top:8px"></div>`;
  }
  $("#cc-trend-title").innerHTML = `<a href="#/storage">${esc(title)}</a>`;
  const lvl = levelOf(s, ["disk-full-soon"]);
  setHTML($("#cc-trend-proj"), `${ex.disk_full_days != null ? pill(lvl === "healthy" ? "info" : lvl, proj) : `<span class="muted">${esc(proj)}</span>`}${c.total ? ` <span class="muted">· ${esc(t("common.free", { v: bytes(c.free) }))}</span>` : ""}`);
  histChart($("#cc-trend-line"), "sys.free", [{ key: "sys.free", name: t("kpi.freeSeries", { name }), color: "var(--s1)" }], { height: 150, fmt: (v) => bytes(v), kind: "bytes", label: title });
}

function ccActivity(s, el) {
  setHTML(el, `
    <div class="card-head">${titleLink("log", t("act.title"))}<span class="spacer"></span><span class="card-sub">${esc(t("act.sub"))}</span></div>
    <div class="table-wrap"><table class="t"><thead><tr><th>${esc(t("act.time"))}</th><th>${esc(t("act.kind"))}</th><th>${esc(t("act.event"))}</th><th>${esc(t("act.status"))}</th></tr></thead><tbody>
    ${s.events.slice(0, 8).map((e) => `<tr><td class="muted" style="white-space:nowrap">${hhmm(e.ts)}<div class="small">${dateShort(e.ts)}</div></td><td>${esc(kindLabel(e.kind))}</td>
      <td><div style="font-weight:500">${esc(e.title)}</div><div class="muted small ellipsis" title="${esc(e.detail || "")}">${esc(e.detail || "")}</div></td><td>${pill(e.level)}</td></tr>`).join("") || `<tr><td colspan="4" class="muted">${esc(t("act.empty"))}</td></tr>`}
    </tbody></table></div>`);
}

function ccMaint(s, el) {
  const today = new Date().toDateString();
  setHTML(el, `
    <div class="card-head"><h3 class="card-title">${esc(t("mt.title"))}</h3><span class="spacer"></span><span class="card-sub">${esc(t("mt.sub"))}</span></div>
    ${s.maintenance.map((task) => {
      const when = task.running ? Date.now() : task.next_run || task.last_run || Date.now();
      const d = new Date(when);
      const status = task.running ? t("mt.running") : `${t("mt.last", { ago: ago(task.last_run) })}${task.status ? ` · ${task.status}` : ""}`;
      const next = task.every_hours ? t("mt.next", { when: inFuture(task.next_run) }) : t("mt.manual");
      return `<div class="maint"><div class="date ${d.toDateString() === today ? "today" : ""}" aria-hidden="true"><span>${esc(d.toLocaleDateString(locale(), { weekday: "short" }))}</span><b>${d.getDate()}</b></div>
        <div class="body"><b>${esc(task.label)}</b><span class="muted small">${esc(status + next)}</span></div>
        ${task.task !== "rollup" ? `<button class="btn sm" type="button" data-job="${esc(task.task)}" data-label="${esc(task.label)}" ${task.running ? "disabled" : ""} aria-label="${esc(`${t(task.running ? "common.running" : "common.run")}: ${task.label}`)}">${esc(t(task.running ? "common.running" : "common.run"))}</button>` : ""}</div>`;
    }).join("")}`);
}

// ---------- storage ----------
function storage(s, root) {
  if (!root.querySelector("#st-flow")) {
    root.innerHTML = `
      <div class="card" id="st-flow"></div>
      <div class="card section-gap" id="st-distros"></div>
      <div class="grid cols-2 section-gap"><div class="card" id="st-trend"></div><div class="card" id="st-docker"></div></div>
      <div class="grid cols-2 section-gap" id="st-scans"><div class="card" id="st-win"></div><div class="card" id="st-unix"></div></div>
      <div class="card section-gap" id="st-files"></div>`;
  }
  const st = s.storage, c = st.c;
  if (!c) return setHTML($("#st-flow"), unavailable(s.modules.host_storage, t("tab.storage")));
  const name = sysName(s);
  const phys = st.physical;
  const ssd = s.disk_health?.data?.disks?.[0]?.nvme_health;
  const cons = [...st.consumers].sort((a, b) => b.bytes - a.bytes);
  const maxC = Math.max(...cons.map((x) => x.bytes), 1);
  const others = st.volumes.filter((v) => !isSystemVol(s, v));
  setHTML($("#st-flow"), `
    <div class="card-head"><h2 class="card-title">${esc(t("st.flow", { name }))}</h2>${infoBtn(t("st.flowTip"))}<span class="spacer"></span><span class="card-sub">${esc(t("st.measured", { ago: ago(st.ts) }))}</span></div>
    <div class="flow">
      <div class="flow-col"><div class="flow-node"><div class="k">${esc(t("st.physical"))}</div><div class="v">${esc(phys?.model || "SSD")}</div>
        <div class="small muted" ${src(winHost(s) ? "IOCTL_STORAGE_QUERY_PROPERTY" : s.disk_health?.source, s.disk_health?.ts)}>${esc(phys?.bus || "")}${ssd?.available ? esc(t("st.wear", { pct: ssd.percentage_used, t: ssd.temperature_c })) : ""}</div></div></div>
      <div class="flow-col"><div class="flow-node"><div class="k">${esc(t("disk.volume", { name }))}${c.fs ? ` (${esc(c.fs)})` : ""}</div><div class="v" ${src(diskApi(s), st.ts)}>${bytes(c.used)} <span class="small muted">/ ${bytes(c.total)}</span></div>
        <div style="margin-top:8px">${segbar([{ value: c.used, color: "var(--s1)", label: t("common.used", { v: bytes(c.used) }) }, { value: c.free, color: "var(--s4)", label: t("common.freeLower", { v: bytes(c.free) }) }])}</div>
        <div class="small" style="margin-top:6px">${pill(levelOf(s, [diskAlert(s)]), t("common.free", { v: bytes(c.free) }))}</div></div>
        ${others.map((v) => {
          const vn = volName(v);
          const extra = v.label && v.label !== vn ? v.label : v.kind;
          return `<div class="flow-node"><div class="k">${esc(t("disk.volume", { name: vn }))}${extra ? ` · ${esc(extra)}` : ""}</div><div class="v">${bytes(v.used)} <span class="small muted">/ ${bytes(v.total)}</span></div></div>`;
        }).join("")}</div>
      <div class="flow-col">${cons.map((x) => {
        const hostKind = x.kind === "windows" || x.kind === "host";
        const color = hostKind ? "var(--s2)" : "var(--s1)";
        return `<div class="consumer">${swatch(color)}<span>${esc(consumerLabel(s, x))}</span><b ${src(hostKind ? t("st.consumerHostSrc", { name }) : t("st.consumerFileSrc"), st.ts)}>${bytes(x.bytes)}</b>
        <div class="bar" aria-hidden="true"><i style="width:${(x.bytes / maxC) * 100}%;background:${color}"></i></div></div>`;
      }).join("")}</div>
    </div>`);

  // distro table (WSL only)
  const dk = st.docker;
  if (show($("#st-distros"), feat("wsl", s))) {
    const state = (d) => (d.state === "Running" ? t("st.running") : d.state === "Stopped" ? t("st.stopped") : d.state);
    const rows = st.distros.map((d) => `<tr class="${d.reclaimable_bytes > 3 * GIB ? "hl" : ""}">
        <td><b>${esc(d.name)}</b>${d.is_default ? ` <span class="tag">${esc(t("st.tagDefault"))}</span>` : ""}${d.is_current ? ` <span class="tag">${esc(t("st.tagCollector"))}</span>` : ""}<div class="muted small mono ellipsis" title="${esc(d.vhd_path)}">${esc(d.vhd_path)}</div></td>
        <td>${pill(d.state === "Running" ? "healthy" : "neutral", state(d))}</td>
        <td class="num" ${src(d.sources?.host_bytes, st.ts)}>${bytes(d.host_bytes)}</td>
        <td class="num" ${src(d.sources?.used_bytes || d.used_reason, st.ts)}>${d.used_bytes != null ? bytes(d.used_bytes) : naCell()}</td>
        <td class="num" ${src(d.sources?.virtual_bytes, st.ts)}>${bytes(d.virtual_bytes)}</td>
        <td class="num">${d.reclaimable_bytes != null ? `<span class="reclaim-hl" ${src(d.sources?.reclaimable_bytes, st.ts)}>${bytes(d.reclaimable_bytes)}</span>` : naCell()}</td>
        <td>${d.sparse ? pill("healthy", t("st.sparse")) : `<span class="muted small">${esc(t("st.no"))}</span>`}</td></tr>`).join("");
    setHTML($("#st-distros"), `
      <div class="card-head"><h3 class="card-title">${esc(t("st.distros"))}</h3>${infoBtn(t("st.distrosTip"))}<span class="spacer"></span><span class="card-sub">${esc(t("st.distrosSub"))}</span></div>
      <div class="table-wrap"><table class="t"><thead><tr><th>${esc(t("st.col.distro"))}</th><th>${esc(t("st.col.status"))}</th><th class="num">${esc(t("st.col.host"))}</th><th class="num">${esc(t("st.col.used"))}</th><th class="num">${esc(t("st.col.virtual"))}</th><th class="num">${esc(t("st.col.reclaim"))}</th><th>${esc(t("st.col.sparse"))}</th></tr></thead>
      <tbody>${rows}
        ${dk?.host_bytes ? `<tr class="${dk.reclaimable_bytes > 3 * GIB ? "hl" : ""}"><td><b>${esc(t("st.dockerData"))}</b><div class="muted small mono ellipsis">${esc(dk.path || "")}</div></td><td>${pill(dk.running ? "healthy" : "neutral", t(dk.running ? "st.running" : "st.off"))}</td>
          <td class="num" ${src(dk.sources?.host_bytes, st.ts)}>${bytes(dk.host_bytes)}</td><td class="num" ${src(dk.sources?.used_bytes || dk.used_reason, st.ts)}>${dk.used_bytes != null ? bytes(dk.used_bytes) : naCell()}</td>
          <td class="num">${bytes(dk.virtual_bytes)}</td><td class="num">${dk.reclaimable_bytes != null ? `<span class="reclaim-hl">${bytes(dk.reclaimable_bytes)}</span>` : naCell()}</td><td></td></tr>` : ""}
      </tbody></table></div>
      <div class="small muted" style="margin-top:10px">${t("st.wslTotal", { total: esc(bytes(st.wsl_host_bytes)), reclaim: esc(bytes(st.reclaimable_bytes)) })}</div>`);
  }

  // trend
  const ex = s.extras || {};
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
  $("#st-proj").textContent = ex.disk_full_days != null ? t("st.fullIn", { name, n: num(ex.disk_full_days, 0) }) : t("st.history", { n: num(ex.history_hours || 0, 1) });
  histChart($("#st-trend-line"), "sys.free", [{ key: "sys.free", name: t("kpi.freeSeries", { name }) }], { height: 170, fmt: (v) => bytes(v), kind: "bytes", label: trendTitle });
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
      columns(g, items, { height: 120, fmt: sign, label: t("st.growth", { name }) });
    });
  }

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
      body = stateBox(icon.info, t("st.dfFailed", { reason: df.reason }), "");
    } else {
      body = stateBox(icon.clock, t("st.dfNotYet"), "");
    }
    setHTML($("#st-docker"), `
      <div class="card-head"><h3 class="card-title">${esc(t("st.docker"))}</h3><span class="spacer"></span>${dk?.running ? pill("healthy", t(desk ? "st.dockerDesktopOn" : "st.dockerOn")) : pill("neutral", t(desk ? "st.dockerDesktopOff" : "st.dockerOff"))}
        <button class="btn sm" type="button" data-job="docker_df" data-label="docker system df" aria-label="${esc(t("st.dfBtn"))}" ${dk?.running ? "" : "disabled"}>${icon.refresh} df</button></div>
      ${body}
      <div class="small muted" style="margin-top:10px">${esc(feat("wsl", s) ? t("st.pruneHintVhdx", { name }) : t("st.pruneHint"))}</div>`);
  }
  // A lone card in a two-column row takes the full width.
  $("#st-trend").style.gridColumn = dockerSeen ? "" : "1 / -1";

  // folder scans
  const scanBtn = (job, label) => `<button class="btn sm" type="button" data-job="${job}" data-label="${esc(label)}" ${s.jobs.includes(job) ? "disabled" : ""}>${icon.scan} ${esc(t(s.jobs.includes(job) ? "common.scanning" : "common.scan"))}</button>`;
  const lastScan = (m) => (m?.ts ? t("common.lastScan", { ago: ago(m.ts) }) : t("common.notScanned"));
  const hasWin = show($("#st-win"), feat("scan_windows", s));
  const hasUnix = show($("#st-unix"), feat("scan_unix", s));
  show($("#st-scans"), hasWin || hasUnix);
  $("#st-win").style.gridColumn = hasWin && !hasUnix ? "1 / -1" : "";
  $("#st-unix").style.gridColumn = hasUnix && !hasWin ? "1 / -1" : "";

  if (hasWin) {
    const sw = st.scan_windows;
    const cats = (sw?.data?.categories || []).filter((x) => x.bytes > 0).sort((a, b) => b.bytes - a.bytes);
    const catTotal = cats.reduce((a, x) => a + x.bytes, 0);
    const shades = ["var(--s1)", "#4d5348", "var(--s2)", "#727c6b", "var(--s3)", "#a3ab9c", "#bcc3b5", "#d3d8cd", "var(--s4)", "#eceee8"];
    const busy = s.jobs.includes("scan_windows");
    setHTML($("#st-win"), `
      <div class="card-head"><h3 class="card-title">${esc(t("st.winCats"))}</h3><span class="spacer"></span><span class="card-sub">${esc(lastScan(sw))}</span>
        ${scanBtn("scan_windows", t("job.scanWin"))}</div>
      ${cats.length ? `${segbar(cats.map((x, i) => ({ value: x.bytes, color: shades[i % shades.length], label: `${x.name}: ${bytes(x.bytes)}` })), { height: 14 })}
        <div class="bar-list" style="margin-top:12px">${cats.map((x) => `<div class="row"><span class="lab">${esc(x.name)}</span><span class="val">${bytes(x.bytes)}</span><div class="track" aria-hidden="true"><div class="fill" style="width:${(x.bytes / catTotal) * 100}%"></div></div></div>`).join("")}</div>
        <h4 class="sub-head" style="margin-top:14px"><span>${esc(t("st.topFolders"))}</span><span class="muted small" style="font-weight:400">${esc(t("st.scanStats", { files: num(sw.data.files, 0), secs: num(sw.data.duration_ms / 1000, 0), denied: sw.data.denied_dirs }))}</span></h4>
        <div class="table-wrap mid"><table class="t"><tbody>${sw.data.top_folders.slice(0, 25).map((f) => `<tr><td class="mono ellipsis" title="${esc(f.path)}">${esc(f.path)}</td><td class="num">${bytes(f.bytes)}</td></tr>`).join("")}</tbody></table></div>
        <div class="muted small" style="margin-top:6px">${esc(sw.data.note)}</div>`
        : `<div class="state">${icon.scan}<div>${esc(t("st.scanExpensive"))} ${busy ? t("st.scanning") : t("st.pressScan")}</div></div>`}`);
  }

  if (hasUnix) {
    const sl = st.scan_unix;
    const d = sl?.data;
    const label = unixScanLabel(s);
    const busy = s.jobs.includes("scan_unix");
    const maxCache = Math.max(...(d?.caches || []).map((x) => x.bytes), 1);
    setHTML($("#st-unix"), `
      <div class="card-head"><h3 class="card-title">${esc(label)}</h3><span class="spacer"></span><span class="card-sub">${esc(lastScan(sl))}</span>
        ${scanBtn("scan_unix", t("job.scanUnix", { what: label }))}</div>
      ${d ? `<div class="stat-grid">
          <div class="stat"><div class="k">${esc(t("st.totalRoot", { path: d.root || "/" }))}</div><div class="v">${bytes(d.total_bytes)}</div></div>
          ${d.node_modules ? `<div class="stat"><div class="k">${esc(t("st.nodeModules", { n: num(d.node_modules.dirs, 0) }))}</div><div class="v">${bytes(d.node_modules.bytes)}</div></div>` : ""}
          ${(d.well_known || []).map((wk) => `<div class="stat"><div class="k mono">${esc(wk.path)}</div><div class="v">${bytes(wk.bytes)}</div></div>`).join("")}
        </div>
        <h4 class="sub-head" style="margin-top:14px">${esc(t("st.caches"))}</h4>
        <div class="bar-list">${(d.caches || []).filter((c2) => c2.bytes > 0).sort((a, b) => b.bytes - a.bytes).map((c2) => `<div class="row"><span class="lab">${esc(c2.label)} <span class="muted mono small">${esc(c2.path)}</span></span><span class="val">${bytes(c2.bytes)}</span><div class="track" aria-hidden="true"><div class="fill" style="width:${(c2.bytes / maxCache) * 100}%"></div></div></div>`).join("")}</div>
        <h4 class="sub-head" style="margin-top:14px">${esc(t("st.homeLargest"))}</h4>
        <div class="table-wrap mid"><table class="t"><tbody>${(d.home_children || []).slice(0, 15).map((f) => `<tr><td class="mono ellipsis">${esc(f.path)}</td><td class="num">${bytes(f.bytes)}</td></tr>`).join("")}</tbody></table></div>`
        : `<div class="state">${icon.scan}<div>${esc(t("st.noResults"))} ${busy ? t("st.scanning") : t("st.pressScan")}</div></div>`}`);
  }

  // Windows system files, WSL swap and the Storage Cleaner
  if (show($("#st-files"), winHost(s))) {
    const cl = st.cleaner;
    setHTML($("#st-files"), `
      <div class="card-head"><h3 class="card-title">${esc(t("st.files"))}</h3><span class="spacer"></span>
        <button class="btn sm" type="button" data-job="cleaner_report" data-label="${esc(t("job.cleaner"))}">${icon.refresh} ${esc(t("st.cleanerReport"))}</button></div>
      <div class="grid cols-2">
        <div class="table-wrap"><table class="t"><thead><tr><th>${esc(t("st.col.file"))}</th><th>${esc(t("st.col.status"))}</th><th class="num">${esc(t("st.col.size"))}</th></tr></thead><tbody>
          ${(st.system_files || []).map((f) => `<tr><td class="mono">${esc(f.path)}</td><td></td><td class="num" ${src(t("st.dirEntrySrc"), st.ts)}>${f.bytes != null ? bytes(f.bytes) : naCell()}</td></tr>`).join("")}
          ${(st.swap_files || []).map((f) => `<tr><td class="mono ellipsis" title="${esc(f.path)}">${esc(f.path.split("\\").slice(-2).join("\\"))}</td><td>${f.in_use ? pill("neutral", t("st.inUse")) : pill("info", t("st.stale"))}</td><td class="num">${bytes(f.bytes)}</td></tr>`).join("")}
          <tr><td>${esc(t("st.recycle"))}</td><td></td><td class="num">${bytes(st.recycle_bin?.bytes)}</td></tr>
        </tbody></table></div>
        <div>${cl?.data?.rules ? `<div class="table-wrap"><table class="t"><thead><tr><th>${esc(t("st.col.rule"))}</th><th>${esc(t("st.col.mode"))}</th><th class="num">${esc(t("st.col.size"))}</th></tr></thead><tbody>
          ${cl.data.rules.filter((r) => r.bytes > 0).map((r) => `<tr><td>${esc(r.id)}${r.note ? `<div class="muted small">${esc(r.note)}</div>` : ""}</td><td><span class="tag">${esc(t(r.mode === "auto" ? "st.modeAuto" : "st.modeApprove"))}</span></td><td class="num">${bytes(r.bytes)}</td></tr>`).join("")}
          </tbody></table></div><div class="muted small" style="margin-top:6px">${esc(t("st.cleanerMeta", { ago: ago(cl.ts), v: bytes(cl.data.auto_bytes) }))}</div>` : unavailable(cl, "Storage Cleaner")}</div>
      </div>`);
  }
  bindGo(root);
}

// ---------- memory ----------
function memory(s, root) {
  if (!root.querySelector("#mem-main")) {
    root.innerHTML = `<div class="grid cols-3"><div class="card" id="mem-main"></div><div class="card span-2" id="mem-hist"></div></div>
      <div class="grid cols-3 section-gap"><div class="card" id="mem-win"></div><div class="card" id="mem-wsl"></div><div class="card" id="mem-cfg"></div></div>
      <div class="grid cols-2 section-gap"><div class="card" id="mem-cpu"></div><div class="card" id="mem-cpu-hist"></div></div>
      <div class="card section-gap" id="mem-procs"></div>`;
  }
  const m = s.memory, w = m.host;
  const host = hostName(s);
  const win = winHost(s);
  if (w?.total == null) return setHTML($("#mem-main"), unavailable(s.modules.host_fast, t("tab.memory")));
  const vm = feat("vmmem", s);
  const segs = memSegments(s);
  setHTML($("#mem-main"), `
    <div class="card-head"><h2 class="card-title">${esc(t("mv.who"))}</h2><span class="spacer"></span>${infoBtn(t(vm ? "mem.nowTipWsl" : "mem.nowTip"))}</div>
    <div class="gauge-wrap chart-box">${gauge(gaugeSegs(s), w.total, { label: `${t("chart.gauge")}: ${bytes(w.in_use)} / ${bytes(w.total)}` })}<div class="gauge-center"><div class="num" ${src(w.source, m.ts)}>${bytesParts(w.in_use, "GiB")[0]}</div><div class="unit">${esc(t("mem.usedOf", { unit: "GiB", total: bytes(w.total) }))}</div></div></div>
    <div style="margin-top:14px">${segbar(segs, { height: 12 })}</div>
    <div class="legend">${segs.map((x) => `<span>${swatch(x.color)}${esc(x.name)} <b>${bytes(x.value)}</b></span>`).join("")}</div>
    ${vm ? `<div class="state" style="margin-top:14px">${icon.info}<div>${t("mv.vmExplain", { src1: src(m.vmmem?.source, m.ts), claimed: esc(bytes(m.derived.vm_claimed)), src2: src(m.wsl?.source, m.ts), real: esc(bytes(m.derived.wsl_real_used)), held: esc(bytes(m.derived.vm_cache_held)) })}</div></div>` : ""}`);

  const mh = $("#mem-hist");
  if (!mh.querySelector("#mem-hist-line")) mh.innerHTML = `<div class="card-head"><h3 class="card-title" id="mem-hist-title"></h3></div><div class="chart-box" data-hist id="mem-hist-line"></div>`;
  const memTitle = t("mv.history", { range: rangeLabel() });
  $("#mem-hist-title").textContent = memTitle;
  if (vm) {
    histChart($("#mem-hist-line"), "vmmem.ws,wsl.mem.used,host.mem.available", [{ key: "vmmem.ws", name: t("mv.vmmemSeries") }, { key: "wsl.mem.used", name: t("mv.wslRealSeries") }, { key: "host.mem.available", name: t("mv.hostAvailSeries", { host }) }], { height: 250, fmt: (v) => bytes(v), kind: "bytes", label: memTitle });
  } else {
    const series = [{ key: "host.mem.in_use", name: t("mv.inUseSeries") }, { key: "host.mem.available", name: t("mv.availSeries") }];
    if (w.swap_total) series.push({ key: "host.swap.used", name: t("mv.swapSeries") });
    histChart($("#mem-hist-line"), series.map((x) => x.key).join(","), series, { height: 250, fmt: (v) => bytes(v), kind: "bytes", label: memTitle });
  }

  const stat = (k, v, source, ts) => `<div class="stat"><div class="k">${esc(k)}</div><div class="v" ${src(source, ts)}>${v}</div></div>`;
  // Windows names the API behind each number; other hosts share one source.
  const ws = (winSrc) => (win ? winSrc : w.source);
  const memLvl = levelOf(s, ["mem-low", "commit-high"]);
  setHTML($("#mem-win"), `<div class="card-head"><h3 class="card-title">${esc(host)}</h3><span class="spacer"></span>${pill(memLvl)}</div>
    <div class="stat-grid">
      ${stat(t("mv.total"), bytes(w.total), ws("GlobalMemoryStatusEx.ullTotalPhys"), m.ts)}${stat(t("mv.inUse"), bytes(w.in_use), w.source, m.ts)}
      ${stat(t("mv.available"), bytes(w.available), ws("ullAvailPhys"), m.ts)}
      ${feat("commit", s) ? stat(t("mv.commit"), `${bytes(w.commit_used)} <small>/ ${bytes(w.commit_limit)}</small>`, "ullTotalPageFile − ullAvailPageFile", m.ts) : ""}
      ${w.cached != null ? stat(t("mv.cached"), bytes(w.cached), ws("GetPerformanceInfo.SystemCache"), m.ts) : ""}
      ${w.compressed != null ? stat(t("mv.compressed"), bytes(w.compressed), ws("Memory Compression working set"), m.ts) : ""}
      ${feat("pagefile", s) ? stat("pagefile.sys", `${bytes(w.pagefile_used)} <small>/ ${bytes(w.pagefile_bytes)}</small>`, "PDH \\Paging File(_Total)\\% Usage × pagefile.sys", m.ts) : ""}
      ${w.swap_total != null ? stat(t("mv.swap"), `${bytes(w.swap_used)} <small>/ ${bytes(w.swap_total)}</small>`, w.source, m.ts) : ""}
    </div>`);

  const l = m.wsl || {};
  const guest = show($("#mem-wsl"), feat("guest", s));
  if (guest) {
    setHTML($("#mem-wsl"), `<div class="card-head"><h3 class="card-title">${esc(t("mv.wslInside"))}</h3><span class="spacer"></span>${pill(levelOf(s, ["vm-cache", "wsl-swap"]))}</div>
      <div class="stat-grid">
        ${stat(t("mv.effLimit"), bytes(l.total), "/proc/meminfo MemTotal", m.ts)}${stat(t("mv.used"), bytes(l.used), l.source, m.ts)}
        ${stat("buff/cache", bytes(l.buff_cache), "Buffers + Cached + SReclaimable", m.ts)}${stat(t("mv.available"), bytes(l.available), "MemAvailable", m.ts)}
        ${stat(t("mv.swap"), `${bytes(l.swap_used)} <small>/ ${bytes(l.swap_total)}</small>`, "SwapTotal − SwapFree", m.ts)}
        ${vm ? stat(t("mv.vmmemHost"), bytes(m.derived.vm_claimed), m.vmmem?.source, m.ts) : ""}
      </div>`);
  }
  const cfg = show($("#mem-cfg"), feat("wsl", s));
  if (cfg) {
    const wc = m.wslconfig || {};
    const p = wc.parsed || {};
    const keys = ["memory", "swap", "processors", "autoMemoryReclaim", "sparseVhd"];
    const advice = s.recommendations.filter((r) => r.id.startsWith("wslconfig"));
    setHTML($("#mem-cfg"), `<div class="card-head"><h3 class="card-title">.wslconfig</h3><span class="spacer"></span><span class="card-sub mono ellipsis" title="${esc(wc.path || "")}">${esc(wc.path || "")}</span></div>
      <div class="table-wrap"><table class="t"><tbody>${keys.map((k) => `<tr><td class="mono">${k}</td><td>${p[k] ? `<b>${esc(p[k])}</b> <span class="tag">[${esc(p[`${k}__section`])}]</span>` : `<span class="muted">${esc(t("mv.notSet"))}</span>`}</td></tr>`).join("")}</tbody></table></div>
      <div class="small muted" style="margin-top:8px">${t("mv.effRead", { v: esc(bytes(m.wsl_total_effective)) })}${m.wsl_memory_configured ? esc(t("mv.configured", { v: bytes(m.wsl_memory_configured) })) : ""}</div>
      ${advice.map((r) => `<div class="attn info" style="margin-top:10px;flex-wrap:wrap"><span class="ic" aria-hidden="true">${icon.info}</span><span class="txt"><b>${esc(r.title)}</b>${esc(r.summary)} ${esc(r.est_label)}</span><button class="btn sm" type="button" data-review="${esc(r.id)}">${esc(t("common.review"))}</button></div>`).join("")}
      ${s.extras?.history_hours < 24 ? `<div class="muted small" style="margin-top:8px">${esc(t("mv.adviceWait", { n: num(s.extras?.history_hours || 0, 1) }))}</div>` : ""}`);
  }
  // Without the WSL cards the host card spans the row.
  $("#mem-win").style.gridColumn = guest || cfg ? "" : "1 / -1";

  const cpu = s.cpu;
  const cores = cpu.cores || [];
  const cpuStats = [
    `<div class="stat"><div class="k">${esc(t("mv.hostTotal", { host }))}</div><div class="v" ${src(cpu.source, cpu.ts)}>${pct(cpu.host_total)}</div></div>`,
    vm ? `<div class="stat"><div class="k">${esc(t("mv.wslShare"))}</div><div class="v" ${src(t("mv.wslShareSrc"), cpu.ts)}>${pct(cpu.wsl_share)}</div></div>` : "",
    feat("guest", s) ? `<div class="stat"><div class="k">${esc(t("mv.insideVm"))}</div><div class="v" ${src("/proc/stat", cpu.ts)}>${pct(cpu.linux_inside)}</div></div>` : "",
  ].filter(Boolean);
  setHTML($("#mem-cpu"), `<div class="card-head"><h3 class="card-title">${esc(t("mv.cpu"))}</h3><span class="spacer"></span><span class="card-sub">${esc(t("mv.logical", { n: cores.length }))}</span></div>
    <div class="stat-grid">${cpuStats.join("")}</div>
    <h4 class="sub-head" style="margin-top:14px"><span>${esc(t("mv.perCore"))}</span><span class="muted small" style="font-weight:400">${esc(t(win ? "mv.perCoreWin" : "mv.perCoreUnix"))}</span></h4>
    <div class="chart-box" role="img" aria-label="${esc(cores.map((v, i) => `CPU ${i}: ${pct(v, 0)}`).join(", "))}" style="display:flex;gap:4px;align-items:flex-end;height:70px;border-bottom:1px solid var(--line)">${cores.map((v, i) => `<div data-tip="CPU ${i}: ${pct(v)}" style="flex:1;max-width:24px;height:${Math.max(2, Math.min(100, v))}%;background:${v > 90 ? "var(--warn)" : "var(--s1)"};border-radius:4px 4px 0 0"></div>`).join("")}</div>
    <h4 class="sub-head" style="margin-top:14px">${esc(t("mv.temp"))}</h4>
    <div class="small">${(cpu.temps || []).map((z) => `<span class="tag">${esc(z.zone)}: ${num(z.celsius, 0)} °C</span>`).join(" ") || `<span class="muted">${esc(t("mv.noTemp"))}</span>`}</div>`);
  const ch = $("#mem-cpu-hist");
  if (!ch.querySelector("#cpu-line")) ch.innerHTML = `<div class="card-head"><h3 class="card-title" id="cpu-hist-title"></h3></div><div class="chart-box" data-hist id="cpu-line"></div>`;
  const cpuTitle = vm ? t("mv.cpuHistWsl", { host, range: rangeLabel() }) : t("mv.cpuHist", { range: rangeLabel() });
  $("#cpu-hist-title").textContent = cpuTitle;
  if (vm) histChart($("#cpu-line"), "host.cpu,vmmem.cpu", [{ key: "host.cpu", name: t("mv.hostTotal", { host }) }, { key: "vmmem.cpu", name: t("mv.wslShareSeries") }], { height: 200, fmt: (v) => pct(v), kind: "pct", label: cpuTitle });
  else histChart($("#cpu-line"), "host.cpu", [{ key: "host.cpu", name: t("mv.hostTotal", { host }) }], { height: 200, fmt: (v) => pct(v), kind: "pct", label: cpuTitle });

  const g = s.host_procs?.groups || {};
  const tbl = (rows) => `<div class="table-wrap"><table class="t"><thead><tr><th>${esc(t("mv.col.app"))}</th><th class="num">${esc(t("mv.col.procs"))}</th><th class="num">${esc(t(win ? "mv.col.mem" : "mv.col.memRss"))}</th><th class="num">${esc(t("mv.col.cpu"))}</th></tr></thead><tbody>
    ${(rows || []).slice(0, 10).map((r) => `<tr><td>${esc(r.name)}</td><td class="num">${r.count}</td><td class="num">${bytes(r.private_ws)}</td><td class="num">${pct(r.cpu)}</td></tr>`).join("")}</tbody></table></div>`;
  setHTML($("#mem-procs"), `<div class="card-head">${titleLink("processes", t("mv.topProcs", { host }))}<span class="spacer"></span><span class="card-sub">${esc(t("mv.procsGrouped", { n: s.host_procs?.count ?? na() }))}</span></div>
    <div class="grid cols-2"><div><h4 class="sub-head">${esc(t("mv.byMemory"))}</h4>${tbl(g.by_memory)}</div><div><h4 class="sub-head">${esc(t("mv.byCpu"))}</h4>${tbl(g.by_cpu)}</div></div>`);
  bindGo(root);
}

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
    root.innerHTML = `<div class="card" id="pr-card"><div class="toolbar" id="pr-tools"></div><div id="pr-flag"></div><div class="table-wrap tall" id="pr-table"></div></div>`;
  }
  if (!root._bound) {
    root._bound = true;
    root.addEventListener("input", (e) => { if (e.target.id === "pr-q") { procOpts.q = e.target.value; drawTable(app.state); } });
    root.addEventListener("click", (e) => {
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
  setHTML($("#pr-tools"), `
    ${running.length ? `<div class="seg" role="group" aria-label="${esc(t("pr.distro"))}">${running.map((d) => `<button type="button" data-distro="${esc(d.name)}" aria-pressed="${d.name === cur}">${esc(d.name)}</button>`).join("")}</div>` : ""}
    <input class="input" id="pr-q" type="search" placeholder="${esc(t("pr.search"))}" aria-label="${esc(t("pr.search"))}" value="${esc(procOpts.q)}">
    <div class="seg" role="group" aria-label="${esc(t("pr.view"))}"><button type="button" data-group="0" aria-pressed="${!procOpts.group}">${esc(t("pr.perProc"))}</button><button type="button" data-group="1" aria-pressed="${procOpts.group}">${esc(t("pr.perApp"))}</button></div>
    <button class="btn sm" type="button" data-flagged aria-pressed="${procOpts.flagged}" aria-label="${esc(t("pr.flagFilter"))}">${icon.watch} ${esc(t(procOpts.flagged ? "pr.all" : "pr.onlyFlagged"))}</button>
    <span class="spacer"></span><span class="muted small">${esc(t("pr.count", { n: procData?.count ?? na() }) + note)}</span>`);
  drawTable(s);
}

function drawTable(s) {
  const el = $("#pr-table");
  if (!el || !s) return;
  if (!procData) return setHTML(el, `<p class="sr-only" role="status">${esc(t("cc.loading", { what: t("pr.list") }))}</p>${'<div class="skel" style="height:22px;margin-top:10px"></div>'.repeat(8)}`);
  if (!procData.available) return setHTML(el, unavailable(procData, t("pr.list")));
  const q = procOpts.q.toLowerCase();
  let rows = procData.rows.filter((r) => !q || `${r.name} ${r.user} ${r.cmd} ${r.pid}`.toLowerCase().includes(q));
  if (procOpts.flagged) rows = rows.filter((r) => r.flags?.length);
  const flagged = procData.rows.filter((r) => r.flags?.length);
  setHTML($("#pr-flag"), flagged.length ? `<div class="attn watch" style="margin-bottom:10px"><span class="ic" aria-hidden="true">${icon.watch}</span><span class="txt"><b>${esc(t("pr.flagged", { n: flagged.length }))}</b>${flagged.slice(0, 4).map((r) => `${esc(r.name)} (${r.pid}): ${esc(r.flags.map(flagLabel).join(", "))}`).join(" · ")}</span></div>` : "");
  const key = procOpts.sort, dir = procOpts.dir;
  const th = (k, l, n) => {
    const sorted = key === k ? (dir > 0 ? "ascending" : "descending") : "none";
    return `<th class="sortable ${n ? "num" : ""}" aria-sort="${sorted}"><button type="button" data-sort="${k}" aria-label="${esc(t("pr.sortBy", { col: l }))}">${esc(l)}${key === k ? (dir > 0 ? " ↑" : " ↓") : ""}</button></th>`;
  };
  if (procOpts.group) {
    const g = new Map();
    for (const r of rows) {
      const x = g.get(r.name) || { name: r.name, count: 0, cpu: 0, rss: 0, mem_pct: 0, users: new Set(), flags: 0 };
      x.count++; x.cpu += r.cpu; x.rss += r.rss; x.mem_pct += r.mem_pct; x.users.add(r.user); x.flags += r.flags?.length ? 1 : 0;
      g.set(r.name, x);
    }
    const list = [...g.values()].sort((a, b) => dir * ((a[key] ?? 0) > (b[key] ?? 0) ? 1 : (a[key] ?? 0) < (b[key] ?? 0) ? -1 : 0));
    return setHTML(el, `<table class="t"><thead><tr>${th("name", t("pr.col.app"))}${th("count", t("pr.col.procs"), 1)}<th>${esc(t("pr.col.user"))}</th>${th("cpu", t("pr.col.cpu"), 1)}${th("mem_pct", t("pr.col.mem"), 1)}${th("rss", t("pr.col.rss"), 1)}<th>${esc(t("pr.col.flags"))}</th></tr></thead><tbody>
      ${list.map((x) => `<tr><td><b>${esc(x.name)}</b></td><td class="num">${x.count}</td><td>${esc([...x.users].join(", "))}</td><td class="num">${num(x.cpu, 1)}</td><td class="num">${num(x.mem_pct, 1)}</td><td class="num">${bytes(x.rss)}</td><td>${x.flags ? pill("watch", `${x.flags}`) : ""}</td></tr>`).join("")}</tbody></table>`);
  }
  rows = [...rows].sort((a, b) => dir * ((a[key] ?? 0) > (b[key] ?? 0) ? 1 : (a[key] ?? 0) < (b[key] ?? 0) ? -1 : 0));
  const shown = rows.slice(0, 400);
  // One scale per column: CPU 0-100 % (or above, with several cores), memory up to the column max.
  const cpuMax = Math.max(100, ...shown.flatMap((r) => r.spark_cpu || [0]));
  const rssMax = Math.max(1, ...shown.flatMap((r) => r.spark_rss || [0]));
  setHTML(el, `<table class="t"><thead><tr>${th("pid", t("pr.col.pid"), 1)}${th("name", t("pr.col.name"))}${th("user", t("pr.col.user"))}<th>${esc(t("pr.col.cmd"))}</th>${th("cpu", t("pr.col.cpu"), 1)}${th("mem_pct", t("pr.col.mem"), 1)}${th("rss", t("pr.col.rss"), 1)}${th("uptime_s", t("pr.col.uptime"), 1)}<th>${esc(t("pr.col.cpu5"))}</th><th>${esc(t("pr.col.rss5"))}</th><th>${esc(t("pr.col.flags"))}</th></tr></thead><tbody>
    ${shown.map((r) => `<tr class="${r.flags?.length ? "hl" : ""}"><td class="num mono">${r.pid}</td><td><b>${esc(r.name)}</b>${r.state === "Z" ? " " + pill("watch", t("flag.zombie")) : ""}</td><td>${esc(r.user)}</td>
      <td class="mono ellipsis" title="${esc(r.cmd)}" style="max-width:min(320px,50vw)">${esc(r.cmd)}</td><td class="num">${num(r.cpu, 1)}</td><td class="num">${num(r.mem_pct, 1)}</td><td class="num">${bytes(r.rss)}</td><td class="num">${duration(r.uptime_s)}</td>
      <td>${r.spark_cpu ? sparkline(r.spark_cpu, { max: cpuMax }) : ""}</td><td>${r.spark_rss ? sparkline(r.spark_rss, { color: "var(--s2)", max: rssMax }) : ""}</td><td>${(r.flags || []).map((f) => pill("watch", flagLabel(f))).join(" ")}</td></tr>`).join("")}</tbody></table>`);
}

function flagLabel(f) {
  return ["zombie", "mem_rising", "cpu_high"].includes(f) ? t(`flag.${f}`) : f;
}

// ---------- battery & hardware ----------
function battery(s, root) {
  if (!root.querySelector("#bt-main")) {
    root.innerHTML = `<div class="grid cols-3"><div class="card" id="bt-main"></div><div class="card span-2" id="bt-hist"></div></div>
      <div class="grid cols-2 section-gap"><div class="card" id="hw-ssd"></div><div class="card" id="hw-temp"></div></div>`;
  }
  const b = s.battery?.data || {};
  const bat = b.batteries?.[0];
  const noBat = b.present === false;
  const win = winHost(s);
  $("#bt-main").hidden = noBat;
  $("#bt-hist").hidden = noBat;
  if (!noBat) {
    if (!bat) setHTML($("#bt-main"), unavailable(s.battery, t("bt.battery")));
    else {
      const h = (bat.full_mwh / bat.design_mwh) * 100;
      const st = bat.status || {};
      const rate = st.rate_mw;
      const state = st.charging ? t("bt.charging") : st.discharging ? t("bt.discharging") : b.ac_online ? t("bt.plugged") : t("bt.onBattery");
      const remain = st.discharging && rate < 0 ? (st.capacity_mwh / -rate) * 3600 : b.life_time_s;
      // The pill speaks about charge, so it takes the charge alert's level;
      // the health bar takes the health level from the same thresholds as its alert.
      const chargeLvl = levelOf(s, ["battery-low"]);
      const healthLvl = levelClass(s.health.find((x) => x.key === "battery")?.level || "healthy");
      setHTML($("#bt-main"), `<div class="card-head"><h2 class="card-title">${esc(t("bt.battery"))}</h2><span class="spacer"></span>${b.percent != null ? pill(chargeLvl, t("bt.chargePill", { v: num(b.percent, 0) })) : ""}</div>
        ${big(num(h, 1), t("bt.healthUnit"), win ? "FullChargedCapacity / DesignedCapacity (IOCTL_BATTERY_QUERY_INFORMATION)" : `full / design (${s.battery.source || ""})`, s.battery.ts)}
        <div class="hbar-track" style="margin:8px 0 14px" aria-hidden="true"><div class="hbar-fill ${healthLvl === "info" ? "healthy" : healthLvl}" style="width:${Math.min(100, h)}%"></div><div class="hbar-target" style="left:calc(${s.thresholds.targets.battery_health_pct}% - 1px)"></div></div>
        <div class="stat-grid">
          <div class="stat"><div class="k">${esc(t("bt.design"))}</div><div class="v" ${src(bat.design_source, s.battery.ts)}>${num(bat.design_mwh / 1000, 1)} <small>Wh</small></div></div>
          <div class="stat"><div class="k">${esc(t("bt.fullNow"))}</div><div class="v">${num(bat.full_mwh / 1000, 1)} <small>Wh</small></div></div>
          <div class="stat"><div class="k">${esc(t("bt.cycles"))}</div><div class="v">${bat.cycle_count ?? naCell()}</div></div>
          <div class="stat"><div class="k">${esc(t("bt.charged"))}</div><div class="v" ${src(win ? "GetSystemPowerStatus" : s.battery.source, s.battery.ts)}>${b.percent != null ? `${num(b.percent, 0)}<small>%</small>` : naCell()}</div></div>
          <div class="stat"><div class="k">${esc(t("bt.status"))}</div><div class="v" style="font-size:14px">${esc(state)}</div></div>
          <div class="stat"><div class="k">${esc(t("bt.rate"))}</div><div class="v" ${src(t("bt.rateSrc"), s.battery.ts)}>${rate != null ? `${num(rate / 1000, 1)} <small>W</small>` : naCell()}</div></div>
          <div class="stat"><div class="k">${esc(t("bt.remaining"))}</div><div class="v">${remain ? duration(remain) : naCell()}</div></div>
          <div class="stat"><div class="k">${esc(t("bt.chem"))}</div><div class="v" style="font-size:14px">${esc([bat.chemistry, bat.name].filter(Boolean).join(" · ") || na())}</div></div>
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
    histChart($("#bt-line"), "battery.health", [{ key: "battery.health", name: t("bt.healthSeries") }], { height: 140, fmt: (v) => pct(v), kind: "pct", label: hTitle });
    histChart($("#bt-line2"), "battery.percent", [{ key: "battery.percent", name: t("bt.chargedSeries"), color: "var(--s2)" }], { height: 140, fmt: (v) => pct(v, 0), kind: "pct", label: cTitle });
  }
  const dh = s.disk_health;
  const disks = dh?.data?.disks || [];
  setHTML($("#hw-ssd"), `<div class="card-head"><h3 class="card-title">${esc(t("hw.disks"))}</h3><span class="spacer"></span><span class="card-sub">${esc(dh?.ts ? t("hw.checked", { ago: ago(dh.ts) }) : t("hw.notChecked"))}</span>
      <button class="btn sm" type="button" data-job="disk_health" data-label="${esc(t("job.ssd"))}">${icon.refresh} ${esc(t("hw.check"))}</button></div>
    ${disks.length ? disks.map((d) => {
      const h = d.nvme_health || {};
      const tp = d.temperature || {};
      return `<div style="margin-bottom:14px"><h4 class="sub-head"><span>${esc(d.device?.model || `Disk ${d.index}`)} <span class="tag">${esc(d.device?.bus || "")}</span></span>${h.available ? ssdPill(s, h) : ""}</h4>
        ${h.available ? `<div class="stat-grid">
          <div class="stat"><div class="k">${esc(t("hw.wear"))}</div><div class="v" ${src("NVMe health log byte 5", dh.ts)}>${h.percentage_used}<small>%</small></div></div>
          <div class="stat"><div class="k">${esc(t("hw.temp"))}</div><div class="v">${h.temperature_c}<small> °C</small></div></div>
          <div class="stat"><div class="k">${esc(t("hw.spare"))}</div><div class="v">${h.available_spare_pct}<small>%</small></div></div>
          <div class="stat"><div class="k">${esc(t("hw.hours"))}</div><div class="v">${num(h.power_on_hours, 0)}</div></div>
          <div class="stat"><div class="k">${esc(t("hw.written"))}</div><div class="v">${num(h.data_written_bytes / 1e12, 1)} <small>TB</small></div></div>
          <div class="stat"><div class="k">${esc(t("hw.read"))}</div><div class="v">${num(h.data_read_bytes / 1e12, 1)} <small>TB</small></div></div>
          <div class="stat"><div class="k">${esc(t("hw.unsafe"))}</div><div class="v">${h.unsafe_shutdowns}</div></div>
          <div class="stat"><div class="k">${esc(t("hw.mediaErr"))}</div><div class="v">${h.media_errors}</div></div>
        </div>` : `<div class="muted small">${esc(t(h.needs_admin ? "hw.needsAdmin" : "hw.unsupported"))}${tp.available ? esc(t("hw.tempSuffix", { v: tp.celsius })) : ""}</div>`}</div>`;
    }).join("") : unavailable(dh, t("hw.diskHealth"))}`);
  const cpu = s.cpu;
  const tempTitle = t("hw.tempTitle", { range: rangeLabel() });
  setHTML($("#hw-temp"), `<div class="card-head"><h3 class="card-title">${esc(t("hw.tempLoad"))}</h3><span class="spacer"></span></div>
    <div class="stat-grid">
      ${(cpu.temps || []).map((z) => `<div class="stat"><div class="k">${esc(t("hw.zone", { z: z.zone }))}</div><div class="v" ${src(win ? "PDH \\Thermal Zone Information(*)\\Temperature" : cpu.source, cpu.ts)}>${num(z.celsius, 0)}<small> °C</small></div></div>`).join("") || `<div class="muted">${esc(t("hw.noCpuTemp"))}</div>`}
      <div class="stat"><div class="k">${esc(t("hw.cpuHost", { host: hostName(s) }))}</div><div class="v">${pct(cpu.host_total)}</div></div>
      ${feat("vmmem", s) ? `<div class="stat"><div class="k">${esc(t("hw.wslShare"))}</div><div class="v">${pct(cpu.wsl_share)}</div></div>` : ""}
    </div>
    <h4 class="chart-title" style="margin-top:14px">${esc(tempTitle)}</h4>
    <div class="chart-box" data-hist id="temp-line"></div>`);
  histChart($("#temp-line"), "cpu.temp", [{ key: "cpu.temp", name: t("hw.cpuTempSeries") }], { height: 130, fmt: (v) => `${num(v, 0)} °C`, kind: "temp", label: tempTitle });
  bindGo(root);
}

/** SSD pill: SMART critical warning, else the level of the SSD alerts (same thresholds). */
function ssdPill(s, h) {
  if (h.critical_warning) return pill("critical", t("hw.smartWarn"));
  const lvl = levelOf(s, ["ssd-wear", "ssd-media", "ssd-temp"]);
  return lvl === "healthy" ? pill("healthy", t("hw.smartOk")) : pill(lvl);
}

// ---------- actions ----------
const RUN_LEVEL = { done: "healthy", failed: "critical", cancelled: "neutral", reverted: "neutral", pending: "watch", running: "watch", external: "watch" };

function actions(s, root) {
  if (!root.querySelector("#ac-list")) root.innerHTML = `<div class="card" id="ac-list"></div><div class="card section-gap" id="ac-runs"></div>`;
  const recs = s.recommendations;
  setHTML($("#ac-list"), `<div class="card-head"><h2 class="card-title">${esc(t("ac.title"))}</h2><span class="spacer"></span><span class="card-sub">${esc(t("ac.sub"))}</span></div>
    ${recs.map((r, i) => `<article class="approval ${i === 0 && r.available ? "top" : ""}">
      <div class="approval-head"><div class="thumb" aria-hidden="true">${planIcon(r)}</div>
        <div class="grow"><h3 class="title" style="margin:0">${esc(r.title)}</h3><div class="small muted">${esc(r.summary)}</div>
          <div class="tags" style="margin-top:6px"><span class="tag">${esc(r.est_label)}</span>${r.needs_admin ? pill("watch", t("ap.adminTag")) : ""}${r.needs_wsl_shutdown ? pill("critical", t("ap.stopsWsl")) : ""}${pill(riskClass(r.risk), riskLabel(r.risk))}${r.reversible ? `<span class="tag">${esc(t("ac.reversible"))}</span>` : ""}${r.manual ? `<span class="tag">${esc(t("ac.manual"))}</span>` : ""}</div>
          ${!r.available ? `<div class="small muted" style="margin-top:6px;display:flex;gap:6px">${icon.info}<span>${esc(r.unavailable_reason || t("review.unavailable"))}</span></div>` : ""}</div>
        <button class="btn ${r.available ? "dark" : ""} sm" type="button" data-review="${esc(r.id)}">${esc(t("common.review"))}</button></div></article>`).join("") || stateBox(icon.healthy, t("ac.noneAvail"), "")}`);
  const runs = s.runs;
  const stLbl = (st) => (RUN_LEVEL[st] ? t(`run.${st}`) : st);
  setHTML($("#ac-runs"), `<div class="card-head"><h3 class="card-title">${esc(t("ac.runs"))}</h3><span class="spacer"></span></div>
    <div class="table-wrap"><table class="t"><thead><tr><th>#</th><th>${esc(t("ac.col.time"))}</th><th>${esc(t("ac.col.action"))}</th><th>${esc(t("ac.col.status"))}</th><th>${esc(t("ac.col.result"))}</th><th><span class="sr-only">${esc(t("btn.undo"))}</span></th></tr></thead><tbody>
    ${runs.map((r) => `<tr><td class="mono">${r.id}</td><td class="muted" style="white-space:nowrap">${hhmm(r.created_ts)} · ${dateShort(r.created_ts)}</td><td>${esc(r.title)}</td><td>${pill(RUN_LEVEL[r.status] || "neutral", stLbl(r.status))}</td>
      <td class="small ellipsis" title="${esc(r.result || "")}">${esc(r.result || "")}</td>
      <td>${r.status === "pending" || (r.status === "done" && r.has_backup) ? `<button class="btn sm" type="button" data-undo="${r.id}">${icon.undo} ${esc(t("btn.undo"))}</button>` : ""}</td></tr>`).join("") || `<tr><td colspan="6" class="muted">${esc(t("ac.none"))}</td></tr>`}</tbody></table></div>`);
  bindGo(root);
}

// ---------- log ----------
function log(s, root) {
  if (!root.querySelector("#lg")) {
    root.innerHTML = `<div class="card" id="lg"><div class="toolbar" id="lg-tools"></div><div id="lg-table" class="table-wrap"></div></div>`;
  }
  if (!root._bound) {
    root._bound = true;
    root.addEventListener("click", (e) => { const b = e.target.closest("[data-lf]"); if (b) { logFilter = b.dataset.lf; log(app.state, root); root.querySelector(`[data-lf="${logFilter}"]`)?.focus(); } });
  }
  const filters = ["all", "alert", "action", "scan", "system"];
  setHTML($("#lg-tools"), `<div class="seg" role="group" aria-label="${esc(t("lg.filter"))}">${filters.map((k) => `<button type="button" data-lf="${k}" aria-pressed="${logFilter === k}">${esc(t(`lg.${k}`))}</button>`).join("")}</div><span class="muted small">${esc(t("lg.meta"))}</span>`);
  if (!log._at || Date.now() - log._at > 15000) {
    log._at = Date.now();
    api("/api/events?limit=300").then((r) => { log._events = r.events; if (app.tab === "log") log(app.state, root); }).catch(() => {});
  }
  const all = log._events || s.events;
  const ev = all.filter((e) => logFilter === "all" || e.kind === logFilter);
  setHTML($("#lg-table"), `<table class="t"><thead><tr><th>${esc(t("lg.col.time"))}</th><th>${esc(t("lg.col.kind"))}</th><th>${esc(t("lg.col.level"))}</th><th>${esc(t("lg.col.event"))}</th><th>${esc(t("lg.col.detail"))}</th></tr></thead><tbody>
    ${ev.map((e) => `<tr><td class="muted" style="white-space:nowrap">${dateShort(e.ts)} ${hhmm(e.ts)}</td><td>${esc(kindLabel(e.kind))}</td><td>${pill(e.level)}</td><td><b>${esc(e.title)}</b></td><td class="small ellipsis" title="${esc(e.detail || "")}">${esc(e.detail || "")}</td></tr>`).join("") || `<tr><td colspan="5" class="muted">${esc(t("lg.empty"))}</td></tr>`}</tbody></table>`);
}
