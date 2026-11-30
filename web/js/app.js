// App shell: tabs, polling (paused when the tab is hidden), notifications,
// source tooltips, Review modal, Undo toasts, command palette, language toggle.

import { ago, bytes, duration, esc, greeting, hhmm, hhmmss, num } from "./fmt.js";
import { applyStatic, lang, levelClass, riskClass, riskLabel, setLang, t } from "./i18n.js";
import { icon } from "./icons.js";
import * as views from "./views.js";

const TABS = ["command", "storage", "memory", "processes", "battery", "actions", "log"];

const store = {
  get(k, d) { try { const v = localStorage.getItem(`mcc.${k}`); return v === null ? d : JSON.parse(v); } catch { return d; } },
  set(k, v) { try { localStorage.setItem(`mcc.${k}`, JSON.stringify(v)); } catch { /* storage unavailable */ } },
};

export const app = {
  state: null,
  tab: "command",
  range: store.get("range", "24h"),
  lastOk: 0,
  first: true,
  reduced: matchMedia("(prefers-reduced-motion: reduce)").matches,
};

// ---------- platform ----------
/** Platform block from /api/state (mode, host, guest, features). */
export function platform(s = app.state) {
  return s?.platform || { mode: "", host: "", guest: null, features: {} };
}

/** True when the platform reports `name` in its feature set. */
export function feat(name, s = app.state) {
  return !!platform(s).features?.[name];
}

/** Host OS name for labels: "Windows", "Linux" or "macOS". */
export function hostName(s = app.state) {
  return platform(s).host || "Host";
}

/** Label for the Unix-side folder scan: "WSL folders", "Folders", "Home folder". */
export function unixScanLabel(s = app.state) {
  return t(`st.unix.${platform(s).mode || "linux"}`);
}

// ---------- API ----------
export async function api(path, opts = {}) {
  const res = await fetch(path, {
    ...opts,
    headers: { "Content-Type": "application/json", ...(opts.method === "POST" ? { "X-MCC": "1" } : {}), ...(opts.headers || {}) },
  });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(body.error || `HTTP ${res.status}`);
  return body;
}

// ---------- tabs ----------
function tabLabel(id, s = app.state) {
  if (id === "battery") return s?.battery?.data?.present === false ? t("tab.hardware") : t("tab.battery");
  return t(`tab.${id}`);
}

function renderTabs() {
  const s = app.state;
  const counts = {};
  if (s) {
    const by = (m) => s.alerts.filter((a) => a.module === m && levelClass(a.level) !== "info");
    const lvl = (arr) => (arr.some((a) => levelClass(a.level) === "critical") ? "critical" : arr.length ? "watch" : "");
    const st = by("storage"), me = by("memory"), hw = [...by("battery"), ...by("hardware")];
    counts.storage = [st.length, lvl(st)];
    counts.memory = [me.length, lvl(me)];
    counts.processes = [s.procs?.flagged?.length || 0, "watch"];
    counts.battery = [hw.length, lvl(hw)];
    counts.actions = [s.recommendations.filter((r) => r.available).length, ""];
    const k = s.alerts_count || {};
    const crit = k.critical || 0, watch = k.watch || 0;
    counts.command = [crit + watch, crit ? "critical" : watch ? "watch" : ""];
  }
  document.getElementById("tabs").innerHTML = TABS.map((id) => {
    const [n, l] = counts[id] || [0, ""];
    return `<button class="tab" role="tab" type="button" data-tab="${id}" aria-selected="${app.tab === id}">${esc(tabLabel(id))}${n ? `<span class="badge ${l}">${n}</span>` : ""}</button>`;
  }).join("");
}

function renderTitle() {
  const tab = app.tab;
  const noBattery = app.state?.battery?.data?.present === false;
  document.getElementById("page-title").textContent = tab === "battery" ? (noBattery ? t("tab.hardware") : t("title.battery")) : t(`tab.${tab}`);
}

export function go(tab) {
  if (!TABS.includes(tab)) tab = "command";
  app.tab = tab;
  if (location.hash !== `#/${tab}`) history.replaceState(null, "", `#/${tab}`);
  document.querySelectorAll(".view").forEach((v) => (v.hidden = v.id !== `view-${tab}`));
  renderTitle();
  renderTabs();
  views.onEnter(tab);
  render();
  window.scrollTo({ top: 0, behavior: app.reduced ? "auto" : "smooth" });
}

// ---------- render ----------
function render() {
  const s = app.state;
  if (!s) {
    views.skeleton(app.tab);
    return;
  }
  renderTabs();
  renderTitle();
  views.render(app.tab, s);
  renderLive();
  renderFooter(s);
  renderBell(s);
  app.first = false;
}

function renderLive() {
  if (!app.lastOk) return;
  const el = document.getElementById("live");
  const txt = document.getElementById("live-text");
  const stale = Date.now() - app.lastOk > 15000;
  el.classList.toggle("stale", stale);
  txt.textContent = stale ? t("live.stale", { time: hhmm(app.lastOk) }) : t("live.on", { time: hhmm(Date.now()) });
}

function renderFooter(s) {
  const c = s.collector || {};
  const h = c.helper_self;
  const wsl = feat("wsl", s);
  const helper = h
    ? `<span class="sep"></span>
    <span ${attr(t("footer.helperSrc"), s.now)}>${esc(t("footer.helper", { host: hostName(s) }))}: <b>${bytes(h.private)}</b> private · ${bytes(h.ws)} WS${c.helper?.running ? "" : ` (${esc(c.helper?.last_error || t("footer.helperDown"))})`}</span>`
    : c.helper && !c.helper.in_process && !c.helper.running
      ? `<span class="sep"></span><span>${esc(t("footer.helper", { host: hostName(s) }))}: ${esc(c.helper.last_error || t("footer.helperDown"))}</span>`
      : "";
  const sampling = c.sampling === "active" || c.sampling === "saver" ? t(`sampling.${c.sampling}`) : "—";
  document.getElementById("footer").innerHTML = `
    <span ${attr(t("footer.collectorSrc"), s.now)}>${esc(t(wsl ? "footer.collectorWsl" : "footer.collector"))}: <b>${bytes(c.rss)}</b> RSS · <b>${num(c.cpu, 2)}%</b> CPU</span>
    ${helper}
    <span class="sep"></span>
    <span>${esc(t("footer.sampling", { mode: sampling }))}</span>
    <span class="sep"></span>
    <span>${esc(t("footer.up", { d: duration(c.uptime_s || 0) }))}</span>
    <span class="sep"></span>
    <span class="muted">${esc(t("footer.local"))}</span>`;
}

function attr(source, ts) {
  return `data-src="${esc(source)}" data-ts="${ts || ""}" tabindex="0"`;
}

// ---------- notifications ----------
function renderBell(s) {
  const seen = store.get("seen", 0);
  const unread = s.events.filter((e) => e.ts > seen && levelClass(e.level) !== "info");
  document.getElementById("bell-dot").hidden = unread.length === 0;
  const panel = document.getElementById("notif");
  if (panel.hidden) return;
  panel.innerHTML = `<div class="sub-head"><span>${esc(t("notif.title"))}</span><button class="link" type="button" id="notif-all">${esc(t("notif.seeLog"))}</button></div>
    ${s.events.slice(0, 14).map((e) => `<div class="notif-item"><span class="d" style="background:${levelColor(e.level)}"></span>
      <div style="flex:1;min-width:0"><div><b>${esc(e.title)}</b></div><div class="muted small">${esc(e.detail || "")}</div></div>
      <div class="muted tiny" style="white-space:nowrap">${ago(e.ts)}</div></div>`).join("") || `<div class="muted small">${esc(t("notif.empty"))}</div>`}`;
  panel.querySelector("#notif-all")?.addEventListener("click", () => { toggleBell(false); go("log"); });
}

export function levelColor(l) {
  return { critical: "var(--crit)", watch: "var(--warn)", info: "var(--info)", healthy: "var(--ok)" }[levelClass(l)];
}

function toggleBell(open) {
  const panel = document.getElementById("notif");
  const btn = document.getElementById("btn-bell");
  panel.hidden = open === undefined ? !panel.hidden : !open;
  btn.setAttribute("aria-expanded", String(!panel.hidden));
  if (!panel.hidden && app.state) {
    renderBell(app.state);
    store.set("seen", Date.now());
    document.getElementById("bell-dot").hidden = true;
  }
}

// ---------- source tooltip ----------
function bindSourceTips() {
  const tip = document.getElementById("src-tip");
  const show = (el) => {
    const ts = Number(el.dataset.ts);
    tip.innerHTML = `<div><span class="k">${esc(t("tip.source"))}</span> ${esc(el.dataset.src)}</div>${ts ? `<div><span class="k">${esc(t("tip.taken"))}</span> ${hhmmss(ts)} (${ago(ts)})</div>` : ""}`;
    const r = el.getBoundingClientRect();
    tip.style.left = `${Math.min(window.innerWidth - 390, Math.max(8, r.left))}px`;
    tip.style.top = `${r.bottom + 8 > window.innerHeight - 80 ? r.top - 64 : r.bottom + 8}px`;
    tip.classList.add("on");
  };
  const hide = () => tip.classList.remove("on");
  document.addEventListener("mouseover", (e) => { const el = e.target.closest("[data-src]"); if (el && el.dataset.src) show(el); });
  document.addEventListener("mouseout", (e) => { if (e.target.closest("[data-src]")) hide(); });
  document.addEventListener("focusin", (e) => { const el = e.target.closest("[data-src]"); if (el && el.dataset.src) show(el); });
  document.addEventListener("focusout", hide);
}

// ---------- toasts ----------
export function toast(html, { actionLabel, onAction, ms = 6000 } = {}) {
  const zone = document.getElementById("toasts");
  const el = document.createElement("div");
  el.className = "toast";
  el.innerHTML = `<span class="msg">${html}</span>${actionLabel ? `<button type="button">${esc(actionLabel)}</button>` : ""}`;
  zone.appendChild(el);
  let closed = false;
  const close = () => { if (!closed) { closed = true; el.remove(); } };
  el.querySelector("button")?.addEventListener("click", async () => { await onAction?.(); close(); });
  if (ms) setTimeout(close, ms);
  return { el, close, set: (h) => { el.querySelector(".msg").innerHTML = h; } };
}

// ---------- modal ----------
export function openModal(html, bind) {
  const back = document.getElementById("modal");
  const body = document.getElementById("modal-body");
  body.innerHTML = html;
  back.hidden = false;
  bind?.(body, closeModal);
  body.querySelector("button, [tabindex]")?.focus();
}

export function closeModal() {
  document.getElementById("modal").hidden = true;
}

const GRACE_SECONDS = 6;

/** Review dialog for one recommendation, then approve with a grace-period Undo. */
export async function review(id) {
  const plan = app.state?.recommendations.find((r) => r.id === id);
  if (!plan) return;
  const winHost = hostName() === "Windows";
  let script = null;
  try { script = (await api(`/api/actions/script?id=${encodeURIComponent(id)}`)).script; } catch { /* preview optional */ }
  const flags = [
    plan.needs_admin ? `<span class="pill watch">${icon.shield} ${esc(t(winHost ? "review.admin" : "review.adminGeneric"))}</span>` : `<span class="pill neutral">${esc(t("review.noAdmin"))}</span>`,
    plan.needs_wsl_shutdown ? `<span class="pill critical">${icon.critical} ${esc(t("review.wslShutdown"))}</span>` : "",
    plan.reversible ? `<span class="pill healthy">${icon.undo} ${esc(t("review.reversible"))}</span>` : `<span class="pill neutral">${esc(t("review.irreversible"))}</span>`,
    `<span class="pill ${riskClass(plan.risk)}">${esc(riskLabel(plan.risk))}</span>`,
  ].join(" ");
  const html = `
    <div style="display:flex;align-items:flex-start;gap:12px">
      <div style="flex:1"><h2 id="modal-title">${esc(plan.title)}</h2><div class="muted">${esc(plan.summary)}</div></div>
      <button class="arrow-btn" type="button" data-close aria-label="${esc(t("review.close"))}">${icon.close}</button>
    </div>
    <div class="tags" style="margin-top:12px">${flags}</div>
    <div class="kv">
      <div class="k">${esc(t("review.estimate"))}</div><div><b>${esc(plan.est_label)}</b></div>
      <div class="k">${esc(t("review.impact"))}</div><div>${esc(plan.impact)}</div>
      <div class="k">${esc(t("review.risk"))}</div><div>${esc(plan.risk_detail)}</div>
      <div class="k">${esc(t("review.undo"))}</div><div>${esc(plan.undo)}</div>
    </div>
    <div class="sub-head">${esc(t("review.command"))}</div>
    <pre class="code">${esc(plan.command)}</pre>
    ${script ? `<details style="margin-top:10px"><summary class="small">${esc(t(winHost ? "review.scriptPs" : "review.script"))}</summary><pre class="code" style="margin-top:8px">${esc(script)}</pre></details>` : ""}
    ${plan.needs_wsl_shutdown ? `<div class="crit-box">${icon.critical}<div><b>${esc(t("review.wslWarnTitle"))}</b>${esc(t("review.wslWarn"))}
      <label style="display:flex;gap:8px;margin-top:8px;align-items:center"><input type="checkbox" id="ack"> ${esc(t("review.ack"))}</label></div></div>` : ""}
    ${plan.needs_admin ? `<div class="warn-box">${icon.shield}<div>${esc(t(winHost ? "review.uac" : "review.adminPrompt"))}</div></div>` : ""}
    ${!plan.available ? `<div class="warn-box">${icon.info}<div>${esc(plan.unavailable_reason || t("review.unavailable"))}</div></div>` : ""}
    <div class="modal-foot">
      <span class="muted small">${esc(t("review.grace", { n: GRACE_SECONDS }))}</span>
      <span class="spacer"></span>
      <button class="btn" type="button" data-close>${esc(t("review.cancel"))}</button>
      <button class="btn dark" type="button" id="approve" ${!plan.available || plan.manual ? "disabled" : ""}>${icon.play} ${esc(t("review.approve"))}</button>
    </div>`;
  openModal(html, (body, close) => {
    body.querySelectorAll("[data-close]").forEach((b) => b.addEventListener("click", close));
    const btn = body.querySelector("#approve");
    const ack = body.querySelector("#ack");
    if (ack) { btn.disabled = true; ack.addEventListener("change", () => (btn.disabled = !ack.checked || !plan.available)); }
    btn?.addEventListener("click", async () => {
      btn.disabled = true;
      try {
        const r = await api("/api/actions/run", { method: "POST", body: JSON.stringify({ id }) });
        close();
        countdownToast(r.run_id, plan.title, r.grace_seconds);
      } catch (e) {
        btn.disabled = false;
        toast(esc(t("toast.failed", { error: e.message })));
      }
    });
  });
}

function countdownToast(runId, title, secs) {
  let left = secs;
  const msg = () => t("toast.startsIn", { title: esc(title), n: left });
  const tt = toast(msg(), {
    actionLabel: t("btn.undo"),
    ms: 0,
    onAction: async () => {
      clearInterval(timer);
      try {
        await api(`/api/runs/${runId}/undo`, { method: "POST" });
        toast(esc(t("toast.cancelled")));
      } catch (e) {
        toast(esc(t("toast.undoFailed", { error: e.message })));
      }
      poll();
    },
  });
  const timer = setInterval(() => {
    left -= 1;
    if (left <= 0) {
      clearInterval(timer);
      tt.close();
      toast(t("toast.running", { title: esc(title) }));
      poll();
    } else {
      tt.set(msg());
    }
  }, 1000);
}

export async function undoRun(runId) {
  try {
    const r = await api(`/api/runs/${runId}/undo`, { method: "POST" });
    toast(esc(t("toast.undo", { message: r.message })));
  } catch (e) {
    toast(esc(t("toast.undoFailed", { error: e.message })));
  }
  poll();
}

export async function startJob(job, label) {
  try {
    const r = await api(`/api/jobs/${job}`, { method: "POST" });
    toast(esc(t(r.already_running ? "toast.jobBusy" : "toast.jobStarted", { label })));
  } catch (e) {
    toast(esc(t("toast.failed", { error: e.message })));
  }
  poll();
}

// ---------- command palette ----------
function openPalette() {
  const s = app.state;
  const unix = unixScanLabel(s);
  const items = [
    ...TABS.map((id) => ({ label: t("pal.open", { tab: tabLabel(id, s) }), hint: t("pal.hint.tab"), run: () => go(id) })),
    ...(s?.alerts || []).map((a) => ({ label: a.title, hint: t(`level.${levelClass(a.level)}`), run: () => go(a.module === "memory" ? "memory" : a.module === "storage" ? "storage" : a.module === "system" ? "log" : "battery") })),
    ...(s?.recommendations || []).map((r) => ({ label: t("pal.review", { title: r.title }), hint: r.est_label, run: () => review(r.id) })),
    ...(feat("scan_windows", s) ? [{ label: t("pal.scanWin"), hint: t("pal.hint.scan"), run: () => startJob("scan_windows", t("job.scanWin")) }] : []),
    ...(feat("scan_unix", s) ? [{ label: t("pal.scanUnix", { what: unix.toLowerCase() }), hint: t("pal.hint.scan"), run: () => startJob("scan_unix", t("job.scanUnix", { what: unix })) }] : []),
    { label: t("pal.ssd"), hint: t("pal.hint.scan"), run: () => startJob("disk_health", t("job.ssd")) },
  ];
  openModal(`<input class="input" id="pal-q" placeholder="${esc(t("pal.placeholder"))}" aria-label="${esc(t("pal.placeholder"))}" style="width:100%" autocomplete="off">
    <div id="pal-list" style="margin-top:10px;max-height:380px;overflow:auto"></div>`, (body, close) => {
    const q = body.querySelector("#pal-q");
    const list = body.querySelector("#pal-list");
    let sel = 0;
    let shown = items;
    const draw = () => {
      const f = q.value.toLowerCase();
      shown = items.filter((i) => i.label.toLowerCase().includes(f)).slice(0, 12);
      sel = Math.min(sel, Math.max(0, shown.length - 1));
      list.innerHTML = shown.map((i, n) => `<div class="list-item" data-n="${n}" style="cursor:pointer;padding:9px 10px;border-radius:10px;${n === sel ? "background:var(--card-2)" : ""}">
        <div class="body"><b>${esc(i.label)}</b></div><span class="tag">${esc(i.hint)}</span></div>`).join("") || `<div class="muted small">${esc(t("pal.empty"))}</div>`;
    };
    const runSel = () => { const it = shown[sel]; if (it) { close(); it.run(); } };
    q.addEventListener("input", () => { sel = 0; draw(); });
    q.addEventListener("keydown", (e) => {
      if (e.key === "ArrowDown") { sel = Math.min(shown.length - 1, sel + 1); draw(); e.preventDefault(); }
      if (e.key === "ArrowUp") { sel = Math.max(0, sel - 1); draw(); e.preventDefault(); }
      if (e.key === "Enter") runSel();
    });
    list.addEventListener("click", (e) => { const r = e.target.closest("[data-n]"); if (r) { sel = Number(r.dataset.n); runSel(); } });
    draw();
    q.focus();
  });
}

// ---------- language ----------
function renderLangToggle() {
  document.querySelectorAll("#lang [data-lang]").forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.lang === lang())));
}

/** Apply a language locally: static text, toggle state, then rebuild every view. */
function applyLang(code) {
  const changed = setLang(code);
  document.documentElement.lang = lang();
  store.set("lang", lang());
  applyStatic();
  renderLangToggle();
  document.getElementById("greet").textContent = greeting();
  if (changed) {
    views.reset();
    renderLive();
  }
  return changed;
}

async function chooseLang(code) {
  if (code === lang()) return;
  const prev = lang();
  applyLang(code);
  render();
  try {
    await api("/api/settings", { method: "POST", body: JSON.stringify({ language: code }) });
  } catch (e) {
    applyLang(prev);
    render();
    toast(esc(t("lang.failed", { error: e.message })));
    return;
  }
  // Alert titles, briefing, recommendations and events come from the server.
  poll();
}

// ---------- polling ----------
let pollTimer = null;
export async function poll() {
  clearTimeout(pollTimer);
  try {
    app.state = await api("/api/state");
    app.lastOk = Date.now();
    const code = app.state.settings?.language;
    if (code && code !== lang()) applyLang(code);
  } catch {
    /* keep last state; live chip turns amber */
  }
  render();
  schedule();
}

function schedule() {
  clearTimeout(pollTimer);
  if (document.visibilityState === "visible") pollTimer = setTimeout(poll, 3000);
}

// ---------- boot ----------
function boot() {
  // Paint in the last language used here until /api/state says otherwise.
  setLang(store.get("lang", "en"));
  document.documentElement.lang = lang();
  applyStatic();
  renderLangToggle();
  document.getElementById("ic-search").innerHTML = icon.search;
  document.getElementById("ic-bell").innerHTML = icon.bell;
  document.getElementById("greet").textContent = greeting();
  const range = document.getElementById("range");
  range.value = app.range;
  range.addEventListener("change", () => {
    app.range = range.value;
    store.set("range", app.range);
    views.onRange();
  });
  document.getElementById("tabs").addEventListener("click", (e) => {
    const b = e.target.closest("[data-tab]");
    if (b) go(b.dataset.tab);
  });
  document.getElementById("lang").addEventListener("click", (e) => {
    const b = e.target.closest("[data-lang]");
    if (b) chooseLang(b.dataset.lang);
  });
  document.getElementById("btn-bell").addEventListener("click", (e) => { e.stopPropagation(); toggleBell(); });
  document.addEventListener("click", (e) => { if (!e.target.closest("#notif") && !e.target.closest("#btn-bell")) toggleBell(false); });
  document.getElementById("btn-palette").addEventListener("click", openPalette);
  document.getElementById("modal").addEventListener("click", (e) => { if (e.target.id === "modal") closeModal(); });
  document.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") { e.preventDefault(); openPalette(); }
    if (e.key === "Escape") { closeModal(); toggleBell(false); }
  });
  document.addEventListener("visibilitychange", () => (document.visibilityState === "visible" ? poll() : clearTimeout(pollTimer)));
  window.addEventListener("hashchange", () => go(location.hash.replace("#/", "")));
  window.addEventListener("resize", () => { clearTimeout(app._rz); app._rz = setTimeout(() => views.onResize(), 200); });
  setInterval(renderLive, 5000);
  bindSourceTips();
  go(location.hash.replace("#/", "") || "command");
  poll();
}

boot();
