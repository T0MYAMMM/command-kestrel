// App shell: tabs, polling (paused when the tab is hidden), notifications,
// source tooltips, Review dialog, Undo toasts, command palette, language toggle.

import { ago, bytes, duration, esc, greeting, hhmm, hhmmss, na, num } from "./fmt.js";
import { applyStatic, lang, levelClass, levelLabel, riskClass, riskLabel, setLang, t } from "./i18n.js";
import { icon, statusIcon } from "./icons.js";
import * as views from "./views.js";

const TABS = ["command", "storage", "memory", "processes", "battery", "actions", "log"];
/** Tabs whose charts follow the time-range select; elsewhere it is hidden. */
const RANGE_TABS = ["command", "storage", "memory", "battery"];
/** Without any answer from the daemon for this long, show the error state. */
const OFFLINE_AFTER_MS = 10000;
const FETCH_TIMEOUT_MS = 8000;

const store = {
  get(k, d) { try { const v = localStorage.getItem(`kestrel.${k}`); return v === null ? d : JSON.parse(v); } catch { return d; } },
  set(k, v) { try { localStorage.setItem(`kestrel.${k}`, JSON.stringify(v)); } catch { /* storage unavailable */ } },
};

export const app = {
  state: null,
  tab: "command",
  range: store.get("range", "24h"),
  lastOk: 0,
  bootAt: Date.now(),
  offline: false,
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

/** Seconds between approval and start (from the daemon's config). */
export function graceSeconds(s = app.state) {
  return s?.settings?.grace_seconds ?? 6;
}

/** Tab that shows a module's details. */
export function moduleTab(module) {
  return { storage: "storage", memory: "memory", battery: "battery", hardware: "battery", system: "log" }[module] || "log";
}

// ---------- API ----------
export async function api(path, opts = {}) {
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), FETCH_TIMEOUT_MS);
  try {
    const res = await fetch(path, {
      ...opts,
      signal: ctl.signal,
      headers: { "Content-Type": "application/json", ...(opts.method === "POST" ? { "X-Kestrel": "1" } : {}), ...(opts.headers || {}) },
    });
    const body = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(body.error || `HTTP ${res.status}`);
    return body;
  } finally {
    clearTimeout(timer);
  }
}

// ---------- tabs (ARIA tab pattern with roving tabindex) ----------
function tabLabel(id, s = app.state) {
  if (id === "battery") return s?.battery?.data?.present === false ? t("tab.hardware") : t("tab.battery");
  return t(`tab.${id}`);
}

function renderTabs() {
  const s = app.state;
  const counts = {};
  if (s) {
    const by = (m) => s.alerts.filter((a) => a.module === m && ["critical", "watch"].includes(levelClass(a.level)));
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
  const el = document.getElementById("tabs");
  const html = TABS.map((id) => {
    const [n, l] = counts[id] || [0, ""];
    const on = app.tab === id;
    const badge = n ? `<span class="badge ${l}" aria-hidden="true">${n}</span><span class="sr-only">, ${n}${l ? ` ${esc(levelLabel(l))}` : ""}</span>` : "";
    return `<button class="tab" role="tab" type="button" id="tab-${id}" aria-controls="view-${id}" data-tab="${id}" aria-selected="${on}" tabindex="${on ? 0 : -1}">${esc(tabLabel(id))}${badge}</button>`;
  }).join("");
  if (el._html === html) return;
  const hadFocus = el.contains(document.activeElement) ? document.activeElement.dataset.tab : null;
  el._html = html;
  el.innerHTML = html;
  if (hadFocus) el.querySelector(`[data-tab="${hadFocus}"]`)?.focus();
}

function revealActiveTab() {
  const b = document.querySelector(`#tabs [data-tab="${app.tab}"]`);
  b?.scrollIntoView({ inline: "center", block: "nearest", behavior: app.reduced ? "auto" : "smooth" });
}

function renderTitle() {
  const tab = app.tab;
  const noBattery = app.state?.battery?.data?.present === false;
  const title = tab === "battery" ? (noBattery ? t("tab.hardware") : t("title.battery")) : t(`tab.${tab}`);
  document.getElementById("page-title").textContent = title;
  document.title = `${title} · Command Kestrel`;
}

export function go(tab) {
  if (!TABS.includes(tab)) tab = "command";
  app.tab = tab;
  if (location.hash !== `#/${tab}`) history.replaceState(null, "", `#/${tab}`);
  document.querySelectorAll(".view").forEach((v) => (v.hidden = v.id !== `view-${tab}`));
  document.getElementById("range-wrap").hidden = !RANGE_TABS.includes(tab);
  renderTitle();
  renderTabs();
  revealActiveTab();
  views.onEnter(tab);
  render();
  window.scrollTo({ top: 0, behavior: "auto" });
}

function onTabKey(e) {
  const b = e.target.closest("[role=tab]");
  if (!b) return;
  const i = TABS.indexOf(b.dataset.tab);
  const next = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: TABS.length - 1 }[e.key];
  if (next === undefined) return;
  e.preventDefault();
  const id = TABS[(next + TABS.length) % TABS.length];
  go(id);
  document.querySelector(`#tabs [data-tab="${id}"]`)?.focus();
}

// ---------- render ----------
function render() {
  const s = app.state;
  if (!s) {
    if (app.offline) views.offline(app.tab, location.host);
    else views.skeleton(app.tab);
    renderLive();
    return;
  }
  renderTabs();
  renderTitle();
  views.render(app.tab, s);
  renderLive();
  renderFooter(s);
  renderBell(s);
}

function renderLive() {
  const el = document.getElementById("live");
  const txt = document.getElementById("live-text");
  if (!app.lastOk) {
    el.classList.toggle("down", app.offline);
    txt.textContent = app.offline ? t("live.down") : t("live.connecting");
    return;
  }
  const stale = Date.now() - app.lastOk > 15000;
  el.classList.toggle("stale", stale);
  el.classList.remove("down");
  txt.textContent = stale ? t("live.stale", { time: hhmm(app.lastOk) }) : t("live.on", { time: hhmm(app.lastOk) });
}

/** One short blink of the live dot when fresh data arrives (no loop). */
function blinkLive() {
  const el = document.getElementById("live");
  el.classList.remove("blink");
  void el.offsetWidth;
  el.classList.add("blink");
}

function renderFooter(s) {
  const c = s.collector || {};
  const h = c.helper_self;
  const wsl = feat("wsl", s);
  const helper = h
    ? `<span class="sep" aria-hidden="true"></span>
    <span ${attr(t("footer.helperSrc"), s.now)}>${esc(t("footer.helper", { host: hostName(s) }))}: ${t("footer.helperMem", { private: `<b>${esc(bytes(h.private))}</b>`, ws: esc(bytes(h.ws)) })}${c.helper?.running ? "" : ` (${esc(c.helper?.last_error || t("footer.helperDown"))})`}</span>`
    : c.helper && !c.helper.in_process && !c.helper.running
      ? `<span class="sep" aria-hidden="true"></span><span>${esc(t("footer.helper", { host: hostName(s) }))}: ${esc(c.helper.last_error || t("footer.helperDown"))}</span>`
      : "";
  const sampling = c.sampling === "active" || c.sampling === "saver" ? t(`sampling.${c.sampling}`) : t("common.na");
  const html = `
    <span ${attr(t("footer.collectorSrc"), s.now)}>${esc(t(wsl ? "footer.collectorWsl" : "footer.collector"))}: <b>${bytes(c.rss)}</b> RSS · <b>${c.cpu != null ? `${num(c.cpu, 2)}%` : esc(na())}</b> CPU</span>
    ${helper}
    <span class="sep" aria-hidden="true"></span>
    <span>${esc(t("footer.sampling", { mode: sampling }))}</span>
    <span class="sep" aria-hidden="true"></span>
    <span>${esc(t("footer.up", { d: duration(c.uptime_s || 0) }))}</span>
    <span class="sep" aria-hidden="true"></span>
    <span>${esc(t("footer.local"))}</span>`;
  const el = document.getElementById("footer");
  if (el._html !== html) { el._html = html; el.innerHTML = html; }
}

function attr(source, ts) {
  return `data-src="${esc(source)}" data-ts="${ts || ""}"`;
}

// ---------- notifications: unread watch/critical only, each links to its tab ----------
function eventTab(e, s) {
  if (e.kind === "action") return "actions";
  if (e.kind === "scan") return "storage";
  const a = s.alerts.find((x) => x.title === e.title);
  return a ? moduleTab(a.module) : "log";
}

function renderBell(s) {
  const seen = store.get("seen", 0);
  const important = s.events.filter((e) => ["critical", "watch"].includes(levelClass(e.level)));
  const unread = important.filter((e) => e.ts > seen);
  const dot = document.getElementById("bell-dot");
  dot.hidden = unread.length === 0;
  dot.className = `dot ${unread.some((e) => levelClass(e.level) === "critical") ? "critical" : "watch"}`;
  const btn = document.getElementById("btn-bell");
  btn.setAttribute("aria-label", unread.length ? `${t("nav.notifications")} (${unread.length})` : t("nav.notifications"));
  const panel = document.getElementById("notif");
  if (panel.hidden) return;
  const items = important.slice(0, 12);
  const html = `<div class="sub-head"><span>${esc(t("notif.title"))} <span class="muted small" style="font-weight:400">${esc(t("notif.sub"))}</span></span><a href="#/log" id="notif-all">${esc(t("notif.seeLog"))}</a></div>
    ${items.length ? `<ul class="notif-list">${items.map((e) => {
      const l = levelClass(e.level);
      return `<li><button type="button" class="notif-item ${e.ts > seen ? "unread" : ""}" data-go="${eventTab(e, s)}"><span class="d ${l}" aria-hidden="true">${statusIcon(l)}</span>
      <span style="flex:1;min-width:0"><b>${esc(e.title)}</b><span class="sr-only">, ${esc(levelLabel(l))}</span><span class="muted small" style="display:block">${esc(e.detail || "")}</span></span>
      <span class="muted small" style="white-space:nowrap">${ago(e.ts)}</span></button></li>`;
    }).join("")}</ul>` : `<p class="muted small" style="margin:0">${esc(t("notif.empty"))}</p>`}`;
  if (panel._html === html) return;
  panel._html = html;
  panel.innerHTML = html;
  panel.querySelector("#notif-all")?.addEventListener("click", () => toggleBell(false));
  panel.querySelectorAll("[data-go]").forEach((b) => b.addEventListener("click", () => { toggleBell(false); go(b.dataset.go); }));
}

function toggleBell(open) {
  const panel = document.getElementById("notif");
  const btn = document.getElementById("btn-bell");
  const wasOpen = !panel.hidden;
  panel.hidden = open === undefined ? !panel.hidden : !open;
  btn.setAttribute("aria-expanded", String(!panel.hidden));
  if (!panel.hidden && app.state) {
    panel._html = null;
    renderBell(app.state);
    store.set("seen", Date.now());
    document.getElementById("bell-dot").hidden = true;
  } else if (wasOpen && panel.contains(document.activeElement)) {
    btn.focus();
  }
}

// ---------- source tooltip ----------
// Hover a number to see its source. The keyboard reaches every source of a card
// through the card's (i) button: focusing it shows the card note plus all sources.
function bindSourceTips() {
  const tip = document.getElementById("src-tip");
  let owner = null;
  const place = (el) => {
    const r = el.getBoundingClientRect();
    tip.classList.add("on");
    const w = tip.offsetWidth, h = tip.offsetHeight;
    tip.style.left = `${Math.min(window.innerWidth - w - 8, Math.max(8, r.left))}px`;
    tip.style.top = `${r.bottom + 8 + h > window.innerHeight - 8 ? Math.max(8, r.top - h - 8) : r.bottom + 8}px`;
  };
  const line = (el) => {
    const ts = Number(el.dataset.ts);
    return `<span class="k">${esc(t("tip.source"))}</span> ${esc(el.dataset.src)}${ts ? ` <span class="k">· ${esc(t("tip.taken"))}</span> ${hhmmss(ts)} (${ago(ts)})` : ""}`;
  };
  const showSrc = (el) => {
    owner = el;
    tip.innerHTML = `<p>${line(el)}</p>`;
    place(el);
  };
  const showInfo = (btn) => {
    owner = btn;
    const card = btn.closest(".card, .panel, .hero-frame") || btn.parentElement;
    const seen = new Set();
    const items = [...card.querySelectorAll("[data-src]")].filter((x) => x.dataset.src && !seen.has(x.dataset.src) && seen.add(x.dataset.src)).slice(0, 10);
    const note = btn.dataset.info ? `<p>${esc(btn.dataset.info)}</p>` : "";
    const list = items.length ? `<p class="k" style="margin-top:${note ? 6 : 0}px">${esc(t("common.sources"))}</p><ul>${items.map((x) => `<li><b>${esc(x.textContent.trim().slice(0, 40))}</b> · ${esc(x.dataset.src)}</li>`).join("")}</ul>` : "";
    tip.innerHTML = note + list;
    btn.classList.add("on");
    place(btn);
  };
  const hide = () => {
    tip.classList.remove("on");
    owner?.classList.remove("on");
    owner = null;
  };
  document.addEventListener("mouseover", (e) => {
    const info = e.target.closest(".info-i");
    if (info) return showInfo(info);
    const el = e.target.closest("[data-src]");
    if (el && el.dataset.src) showSrc(el);
  });
  document.addEventListener("mouseout", (e) => { if (e.target.closest("[data-src], .info-i")) hide(); });
  document.addEventListener("focusin", (e) => { const b = e.target.closest(".info-i"); if (b) showInfo(b); });
  document.addEventListener("focusout", (e) => { if (e.target.closest(".info-i")) hide(); });
  document.addEventListener("click", (e) => { const b = e.target.closest(".info-i"); if (b) { if (owner === b && tip.classList.contains("on")) hide(); else showInfo(b); } });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape" && tip.classList.contains("on")) hide(); });
  window.addEventListener("scroll", hide, { passive: true });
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
  return { el, close };
}

// ---------- dialog (native <dialog>: inert background, Escape, focus restored) ----------
let lastFocus = null;

export function openModal(html, bind, { label } = {}) {
  const dlg = document.getElementById("modal");
  const body = document.getElementById("modal-body");
  if (dlg.open) dlg.close();
  lastFocus = document.activeElement;
  body.innerHTML = html;
  if (label) { dlg.setAttribute("aria-label", label); dlg.removeAttribute("aria-labelledby"); }
  else { dlg.removeAttribute("aria-label"); dlg.setAttribute("aria-labelledby", "modal-title"); }
  dlg.showModal();
  bind?.(body, closeModal);
  (body.querySelector("[autofocus]") || body.querySelector("button, input, [href], [tabindex]"))?.focus();
}

export function closeModal() {
  const dlg = document.getElementById("modal");
  if (dlg.open) dlg.close();
}

function bindDialog() {
  const dlg = document.getElementById("modal");
  dlg.addEventListener("close", () => {
    document.getElementById("modal-body").innerHTML = "";
    const back = lastFocus && lastFocus !== document.body && document.contains(lastFocus) ? lastFocus : null;
    lastFocus = null;
    // The trigger may have been re-rendered by a poll: fall back to its twin by id/data.
    (back || document.querySelector(`[data-review="${dlg.dataset.trigger || ""}"]`) || document.getElementById("btn-palette"))?.focus();
  });
  // A click on the backdrop lands on the <dialog> itself (the body fills the box).
  dlg.addEventListener("click", (e) => { if (e.target === dlg) closeModal(); });
}

/** Review dialog for one recommendation, then approve with a grace-period Undo. */
export async function review(id) {
  const plan = app.state?.recommendations.find((r) => r.id === id);
  if (!plan) return;
  const grace = graceSeconds();
  const winHost = hostName() === "Windows";
  let script = null;
  try { script = (await api(`/api/actions/script?id=${encodeURIComponent(id)}`)).script; } catch { /* preview optional */ }
  const flags = [
    plan.needs_admin ? `<span class="pill watch">${icon.shield} ${esc(t(winHost ? "review.admin" : "review.adminGeneric"))}</span>` : `<span class="pill neutral">${icon.neutral} ${esc(t("review.noAdmin"))}</span>`,
    plan.needs_wsl_shutdown ? `<span class="pill critical">${icon.critical} ${esc(t("review.wslShutdown"))}</span>` : "",
    plan.reversible ? `<span class="pill healthy">${icon.undo} ${esc(t("review.reversible"))}</span>` : `<span class="pill neutral">${icon.neutral} ${esc(t("review.irreversible"))}</span>`,
    `<span class="pill ${riskClass(plan.risk)}">${statusIcon(riskClass(plan.risk))} ${esc(riskLabel(plan.risk))}</span>`,
  ].join(" ");
  const html = `
    <div style="display:flex;align-items:flex-start;gap:12px">
      <div style="flex:1;min-width:0"><h2 id="modal-title">${esc(plan.title)}</h2><div class="muted">${esc(plan.summary)}</div></div>
      <button class="modal-x" type="button" data-close aria-label="${esc(t("review.close"))}">${icon.close}</button>
    </div>
    <div class="tags" style="margin-top:12px">${flags}</div>
    <dl class="kv">
      <dt>${esc(t("review.estimate"))}</dt><dd><b>${esc(plan.est_label)}</b></dd>
      <dt>${esc(t("review.impact"))}</dt><dd>${esc(plan.impact)}</dd>
      <dt>${esc(t("review.risk"))}</dt><dd>${esc(plan.risk_detail)}</dd>
      <dt>${esc(t("review.undo"))}</dt><dd>${esc(plan.undo)}</dd>
    </dl>
    <h3 class="sub-head">${esc(t("review.command"))}</h3>
    <pre class="code">${esc(plan.command)}</pre>
    ${script ? `<details style="margin-top:10px"><summary class="small">${esc(t(winHost ? "review.scriptPs" : "review.script"))}</summary><pre class="code" style="margin-top:8px">${esc(script)}</pre></details>` : ""}
    ${plan.needs_wsl_shutdown ? `<div class="crit-box">${icon.critical}<div><b>${esc(t("review.wslWarnTitle"))}</b>${esc(t("review.wslWarn"))}
      <label style="display:flex;gap:8px;margin-top:8px;align-items:center"><input type="checkbox" id="ack"> ${esc(t("review.ack"))}</label></div></div>` : ""}
    ${plan.needs_admin ? `<div class="warn-box">${icon.shield}<div>${esc(t(winHost ? "review.uac" : "review.adminPrompt"))}</div></div>` : ""}
    ${!plan.available ? `<div class="warn-box">${icon.info}<div>${esc(plan.unavailable_reason || t("review.unavailable"))}</div></div>` : ""}
    <div class="modal-foot">
      <span class="muted small" style="flex:1 1 220px">${esc(t("review.grace", { n: grace }))}</span>
      <button class="btn" type="button" data-close>${esc(t("review.cancel"))}</button>
      <button class="btn dark" type="button" id="approve" ${!plan.available || plan.manual ? "disabled" : ""}>${icon.play} ${esc(t("review.approve"))}</button>
    </div>`;
  document.getElementById("modal").dataset.trigger = id;
  openModal(html, (body, close) => {
    body.querySelectorAll("[data-close]").forEach((b) => b.addEventListener("click", close));
    const btn = body.querySelector("#approve");
    const ack = body.querySelector("#ack");
    if (ack) { btn.disabled = true; ack.addEventListener("change", () => (btn.disabled = !ack.checked || !plan.available || plan.manual)); }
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
  // Screen readers hear the start time once; the visible count is aria-hidden.
  const msg = `${t("toast.startsIn", { title: esc(title), count: `<span class="count" aria-hidden="true">${left} s</span>` })}<span class="sr-only">${esc(t("toast.startsInSr", { n: secs }))}</span>`;
  const tt = toast(msg, {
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
  const count = tt.el.querySelector(".count");
  const timer = setInterval(() => {
    left -= 1;
    if (left <= 0) {
      clearInterval(timer);
      tt.close();
      toast(t("toast.running", { title: esc(title) }));
      poll();
    } else if (count) {
      count.textContent = `${left} s`;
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

// ---------- command palette (combobox + listbox) ----------
function openPalette() {
  const s = app.state;
  const unix = unixScanLabel(s);
  const items = [
    ...TABS.map((id) => ({ label: t("pal.open", { tab: tabLabel(id, s) }), hint: t("pal.hint.tab"), run: () => go(id) })),
    ...(s?.alerts || []).map((a) => ({ label: a.title, hint: levelLabel(a.level), run: () => go(moduleTab(a.module)) })),
    ...(s?.recommendations || []).map((r) => ({ label: t("pal.review", { title: r.title }), hint: r.est_label, run: () => review(r.id) })),
    ...(feat("scan_windows", s) ? [{ label: t("pal.scanWin"), hint: t("pal.hint.scan"), run: () => startJob("scan_windows", t("job.scanWin")) }] : []),
    ...(feat("scan_unix", s) ? [{ label: t("pal.scanUnix", { what: unix.toLowerCase() }), hint: t("pal.hint.scan"), run: () => startJob("scan_unix", t("job.scanUnix", { what: unix })) }] : []),
    { label: t("pal.ssd"), hint: t("pal.hint.scan"), run: () => startJob("disk_health", t("job.ssd")) },
  ];
  delete document.getElementById("modal").dataset.trigger;
  openModal(`<label class="sr-only" for="pal-q">${esc(t("pal.placeholder"))}</label>
    <input class="input" id="pal-q" role="combobox" aria-expanded="true" aria-controls="pal-list" aria-autocomplete="list" placeholder="${esc(t("pal.placeholder"))}" style="width:100%" autocomplete="off">
    <ul class="pal-list" id="pal-list" role="listbox" aria-label="${esc(t("pal.label"))}"></ul>
    <p class="muted small" id="pal-empty" style="margin:10px 0 0" hidden>${esc(t("pal.empty"))}</p>`, (body, close) => {
    const q = body.querySelector("#pal-q");
    const list = body.querySelector("#pal-list");
    const empty = body.querySelector("#pal-empty");
    let sel = 0;
    let shown = items;
    const draw = () => {
      const f = q.value.toLowerCase();
      shown = items.filter((i) => i.label.toLowerCase().includes(f)).slice(0, 12);
      sel = Math.min(sel, Math.max(0, shown.length - 1));
      list.innerHTML = shown.map((i, n) => `<li role="option" id="pal-${n}" data-n="${n}" aria-selected="${n === sel}"><span class="lab">${esc(i.label)}</span><span class="tag">${esc(i.hint)}</span></li>`).join("");
      empty.hidden = shown.length > 0;
      if (shown.length) { q.setAttribute("aria-activedescendant", `pal-${sel}`); list.querySelector(`#pal-${sel}`)?.scrollIntoView({ block: "nearest" }); }
      else q.removeAttribute("aria-activedescendant");
    };
    const runSel = () => { const it = shown[sel]; if (it) { close(); it.run(); } };
    q.addEventListener("input", () => { sel = 0; draw(); });
    q.addEventListener("keydown", (e) => {
      if (e.key === "ArrowDown") { sel = Math.min(shown.length - 1, sel + 1); draw(); e.preventDefault(); }
      if (e.key === "ArrowUp") { sel = Math.max(0, sel - 1); draw(); e.preventDefault(); }
      if (e.key === "Enter") { e.preventDefault(); runSel(); }
    });
    list.addEventListener("click", (e) => { const r = e.target.closest("[data-n]"); if (r) { sel = Number(r.dataset.n); runSel(); } });
    draw();
  }, { label: t("pal.label") });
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
    document.getElementById("tabs")._html = null;
    document.getElementById("footer")._html = null;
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
    if (app.offline) { app.offline = false; views.reset(); }
    const code = app.state.settings?.language;
    if (code && code !== lang()) applyLang(code);
    blinkLive();
  } catch {
    // Keep the last state (the live chip turns amber); with no state at all,
    // switch from the skeleton to the error state after OFFLINE_AFTER_MS.
    if (!app.state && Date.now() - app.bootAt > OFFLINE_AFTER_MS && !app.offline) {
      app.offline = true;
      views.reset();
    }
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
  const tabs = document.getElementById("tabs");
  tabs.addEventListener("click", (e) => {
    const b = e.target.closest("[data-tab]");
    if (b) go(b.dataset.tab);
  });
  tabs.addEventListener("keydown", onTabKey);
  document.getElementById("lang").addEventListener("click", (e) => {
    const b = e.target.closest("[data-lang]");
    if (b) chooseLang(b.dataset.lang);
  });
  document.getElementById("btn-bell").addEventListener("click", (e) => { e.stopPropagation(); toggleBell(); });
  document.addEventListener("click", (e) => { if (!e.target.closest("#notif") && !e.target.closest("#btn-bell")) toggleBell(false); });
  document.getElementById("btn-palette").addEventListener("click", openPalette);
  bindDialog();
  document.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") { e.preventDefault(); openPalette(); }
    if (e.key === "Escape" && !document.getElementById("notif").hidden) toggleBell(false);
  });
  document.addEventListener("visibilitychange", () => (document.visibilityState === "visible" ? poll() : clearTimeout(pollTimer)));
  window.addEventListener("hashchange", () => go(location.hash.replace("#/", "")));
  window.addEventListener("resize", () => { clearTimeout(app._rz); app._rz = setTimeout(() => { views.onResize(); revealActiveTab(); }, 200); });
  setInterval(renderLive, 5000);
  bindSourceTips();
  go(location.hash.replace("#/", "") || "command");
  poll();
}

boot();
