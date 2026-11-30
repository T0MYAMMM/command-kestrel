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
  return Number(v).toLocaleString(locale(), { minimumFractionDigits: d, maximumFractionDigits: d });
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

export function bytes(b, forceUnit) {
  const [n, u] = bytesParts(b, forceUnit);
  return u ? `${n} ${u}` : n;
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

export function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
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
