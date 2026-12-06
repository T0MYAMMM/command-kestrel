// Formatting helpers. Numbers, dates and relative times follow the active
// language (decimal point in English, decimal comma in Indonesian); sizes use
// binary units like Windows and most file managers.

import { locale, t, levelLabel } from "./i18n.js";

export const GIB = 1024 ** 3;
export const MIB = 1024 ** 2;

/** Text for a missing value: "n/a" / "t/a" (never an em dash). */
export function na() {
  return t("common.na");
}

const missing = (v) => v === null || v === undefined || Number.isNaN(v);

export function num(v, d = 1) {
  if (missing(v)) return na();
  // A value that rounds to zero prints as 0, never "-0.0".
  const n = Math.abs(Number(v)) < 0.5 * 10 ** -d ? 0 : Number(v);
  return n.toLocaleString(locale(), { minimumFractionDigits: d, maximumFractionDigits: d });
}

/** Split bytes into [number string, unit] for "big number + small unit" layouts. */
export function bytesParts(b, forceUnit) {
  if (missing(b)) return [na(), ""];
  const a = Math.abs(b);
  let unit = forceUnit || (a >= GIB ? "GiB" : a >= MIB ? "MiB" : a >= 1024 ? "KiB" : "B");
  const div = { GiB: GIB, MiB: MIB, KiB: 1024, B: 1 }[unit];
  const v = b / div;
  const d = unit === "B" ? 0 : Math.abs(v) >= 100 ? 0 : 1;
  return [num(v, d), unit];
}

/** No-break space: a number and its unit never end up on two lines. */
export const NBSP = "\u00a0";

export function bytes(b, forceUnit) {
  const [n, u] = bytesParts(b, forceUnit);
  return u ? `${n}${NBSP}${u}` : n;
}

export function pct(v, d = 1) {
  return missing(v) ? na() : `${num(v, d)}%`;
}

const TIME = { hour: "2-digit", minute: "2-digit", hourCycle: "h23" };

export function hhmm(ms) {
  if (!ms) return na();
  return new Date(ms).toLocaleTimeString(locale(), TIME).replace(".", ":");
}

export function hhmmss(ms) {
  if (!ms) return na();
  return new Date(ms).toLocaleTimeString(locale(), { ...TIME, second: "2-digit" }).replaceAll(".", ":");
}

export function dateShort(ms) {
  if (!ms) return na();
  return new Date(ms).toLocaleDateString(locale(), { day: "numeric", month: "short" });
}

/** "2 min ago" / "2 mnt lalu". */
export function ago(ms, now = Date.now()) {
  if (!ms) return t("time.never");
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 60) return t("time.secAgo", { n: s });
  const m = Math.round(s / 60);
  if (m < 60) return t("time.minAgo", { n: m });
  const h = Math.round(m / 60);
  if (h < 48) return t("time.hourAgo", { n: h });
  return t("time.dayAgo", { n: Math.round(h / 24) });
}

/** "in 5 min" / "5 mnt lagi". */
export function inFuture(ms, now = Date.now()) {
  if (!ms) return t("time.now");
  const s = Math.round((ms - now) / 1000);
  if (s <= 0) return t("time.due");
  const m = Math.round(s / 60);
  if (m < 60) return t("time.inMin", { n: m });
  const h = Math.round(m / 60);
  if (h < 48) return t("time.inHour", { n: h });
  return t("time.inDay", { n: Math.round(h / 24) });
}

/** Compact duration: "1d 4h", "2h 5m", "7m", "40 s". */
export function duration(sec) {
  if (missing(sec)) return na();
  sec = Math.round(sec);
  const d = Math.floor(sec / 86400), h = Math.floor((sec % 86400) / 3600), m = Math.floor((sec % 3600) / 60);
  if (d) return t("dur.dh", { d, h });
  if (h) return t("dur.hm", { h, m });
  if (m) return t("dur.m", { m });
  return t("dur.s", { s: sec });
}

/**
 * Server text (alert titles, briefing, plans, events) made safe for HTML, with
 * number-unit pairs kept on one line ("36.8 GiB", "91 °C", "16 h").
 * Not for commands: those keep their plain spaces.
 */
export function prose(s) {
  return esc(String(s ?? "").replace(/(\d) (?=(?:GiB|MiB|KiB|TiB|GB|MB|B|°C|%|h|j|min|mnt|menit|jam|s|dtk|W|Wh|mWh|hari|days?|cycles|siklus)(?![\p{L}]))/gu, `$1${NBSP}`));
}

/** CPU architecture in words people know ("x64", "ARM64"); unknown names unchanged. */
export function archName(a) {
  return { x86_64: "x64", amd64: "x64", aarch64: "ARM64", arm64: "ARM64", x86: "x86 (32-bit)", i686: "x86 (32-bit)" }[a] || a;
}

/** First letter in upper case (meta lines from the daemon start lowercase). */
export function capFirst(s) {
  const v = String(s ?? "");
  return v ? v.charAt(0).toLocaleUpperCase() + v.slice(1) : v;
}

export function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
}

/**
 * A translation whose text carries markup (`<b>{title}</b>`), filled with
 * escaped values. Names in `raw` are markup the caller built (already safe).
 */
export function th(key, vars = {}, raw = []) {
  const safe = {};
  for (const [k, v] of Object.entries(vars)) safe[k] = raw.includes(k) ? v : esc(v);
  return t(key, safe);
}

/**
 * Attribute string for the "source" tooltip. Hover shows it per number; the
 * keyboard reaches all sources of a card through its (i) button, so numbers
 * are not tab stops.
 */
export function src(source, ts) {
  return `data-src="${esc(source || "")}" data-ts="${ts || ""}"`;
}

export function greeting(now = new Date()) {
  const h = now.getHours();
  if (h < 11) return t("greet.morning");
  if (h < 15) return t("greet.midday");
  if (h < 18) return t("greet.afternoon");
  return t("greet.evening");
}

export { levelLabel };

/** Text of an event title with its numbers masked ("CPU area at 91 °C" → "CPU area at # °C"). */
export const shape = (title) => String(title).replace(/[\d.,]+/g, "#");

/**
 * Fold notices (newest first) into one group per alert id. Older rows without
 * an id take the id of a row with the same title shape; other kinds fold by
 * title shape. Each group keeps its newest event, the count and the first time.
 */
export function foldNotices(events) {
  const idOf = new Map();
  for (const e of events) if (e.kind === "alert" && e.ref && !idOf.has(shape(e.title))) idOf.set(shape(e.title), e.ref);
  const groups = new Map();
  for (const e of events) {
    const id = e.kind === "alert" ? e.ref || idOf.get(shape(e.title)) || shape(e.title) : shape(e.title);
    const key = `${e.kind}|${id}`;
    const g = groups.get(key);
    if (g) { g.n++; g.first = Math.min(g.first, e.ts); } else groups.set(key, { key, id: e.kind === "alert" ? id : null, e, n: 1, first: e.ts });
  }
  return [...groups.values()];
}
