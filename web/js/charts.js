// Small SVG chart kit: thin marks, 2px lines, 2px surface gaps, recessive axes,
// hover tooltips. Series use neutral sage inks; status colours stay for status.
// Axes use rounded ticks from zero (0/25/50/75/100 %, whole GiB steps), so a
// flat line looks flat.

import { esc, GIB, MIB, num } from "./fmt.js";
import { locale, t } from "./i18n.js";

export const SERIES = ["var(--s1)", "var(--s2)", "var(--s3)", "var(--s4)"];

function tipFor(box) {
  let tip = box.querySelector(".chart-tip");
  if (!tip) {
    tip = document.createElement("div");
    tip.className = "chart-tip";
    tip.setAttribute("aria-hidden", "true");
    box.appendChild(tip);
  }
  return tip;
}

/** A "nice" step (1, 2, 2.5, 5 × 10^n) so that `span` splits into about `count` parts. */
function niceStep(span, count = 4) {
  const raw = span / count || 1;
  const p = 10 ** Math.floor(Math.log10(raw));
  const f = raw / p;
  return (f <= 1 ? 1 : f <= 2 ? 2 : f <= 2.5 ? 2.5 : f <= 5 ? 5 : 10) * p;
}

/**
 * Y scale with rounded ticks. kind: "pct" (0-100, steps of 25), "bytes" (from 0,
 * whole GiB or MiB steps), "temp" (from 0, steps of 10 or 20 °C), else from 0.
 */
export function yScale(values, kind) {
  const max = Math.max(0, ...values);
  if (kind === "pct") {
    const top = Math.max(100, Math.ceil(max / 25) * 25);
    const ticks = [];
    for (let v = 0; v <= top; v += 25) ticks.push(v);
    return { y0: 0, y1: top, ticks, label: (v) => `${num(v, 0)}%` };
  }
  if (kind === "bytes") {
    const unit = max >= GIB ? GIB : MIB;
    const name = unit === GIB ? "GiB" : "MiB";
    // Whole steps only (2.5 GiB ticks printed as "3 GiB" read as uneven).
    const raw = Math.max(1, niceStep(max / unit || 1));
    const step = Number.isInteger(raw) ? raw : raw < 2 ? 2 : raw < 5 ? 5 : Math.ceil(raw);
    const top = Math.max(step, Math.ceil(max / unit / step) * step);
    const ticks = [];
    for (let v = 0; v <= top + 1e-9; v += step) ticks.push(v * unit);
    return { y0: 0, y1: top * unit, ticks, label: (v) => `${num(v / unit, step < 1 ? 1 : 0)} ${name}` };
  }
  const step = kind === "temp" ? (max > 60 ? 20 : 10) : niceStep(max || 1);
  const top = Math.max(step, Math.ceil(max / step) * step);
  const ticks = [];
  for (let v = 0; v <= top + 1e-9; v += step) ticks.push(v);
  return { y0: 0, y1: top, ticks, label: (v) => (kind === "temp" ? `${num(v, 0)} °C` : num(v, 0)) };
}

/** Semicircle gauge with stacked segments [{value, color, label}] out of `max`. */
export function gauge(segments, max, { size = 220, stroke = 16, label = "" } = {}) {
  const r = (size - stroke) / 2;
  const cx = size / 2;
  const cy = size / 2;
  const len = Math.PI * r;
  const arc = `M ${cx - r} ${cy} A ${r} ${r} 0 0 1 ${cx + r} ${cy}`;
  let offset = 0;
  const gap = 2;
  const parts = segments
    .filter((s) => s.value > 0)
    .map((s) => {
      const l = Math.max(0, (s.value / max) * len - gap);
      const el = `<path d="${arc}" fill="none" stroke="${s.color}" stroke-width="${stroke}" stroke-linecap="butt"
        stroke-dasharray="0 ${offset} ${l} ${len * 2}"><title>${esc(s.label)}</title></path>`;
      offset += l + gap;
      return el;
    })
    .join("");
  const ticks = Array.from({ length: 41 }, (_, i) => {
    const a = Math.PI - (i / 40) * Math.PI;
    const r1 = r + stroke / 2 + 5;
    const r2 = r1 + (i % 10 === 0 ? 6 : 3);
    return `<line x1="${cx + r1 * Math.cos(a)}" y1="${cy - r1 * Math.sin(a)}" x2="${cx + r2 * Math.cos(a)}" y2="${cy - r2 * Math.sin(a)}" stroke="var(--line-strong)" stroke-width="1"/>`;
  }).join("");
  // The remainder (available) is the light track, outlined so its extent is visible.
  const edge = (rr) => `<path d="M ${cx - rr} ${cy} A ${rr} ${rr} 0 0 1 ${cx + rr} ${cy}" fill="none" stroke="var(--s3)" stroke-width="1"/>`;
  return `<svg viewBox="-14 -14 ${size + 28} ${size / 2 + 22}" role="img" aria-label="${esc(label || t("chart.gauge"))}">
    ${ticks}
    <path d="${arc}" fill="none" stroke="var(--s4)" stroke-width="${stroke}"/>
    ${edge(r + stroke / 2)}${edge(r - stroke / 2)}
    ${parts}
  </svg>`;
}

/** Hover tooltips for any element with data-tip inside `root`. */
export function bindTips(root) {
  root.querySelectorAll(".chart-box").forEach((box) => {
    if (box.dataset.tipsBound) return;
    box.dataset.tipsBound = "1";
    const tip = tipFor(box);
    // Pointer events: a mouse shows the tip on hover, a tap shows it on touch.
    const show = (e) => {
      const el = e.target.closest("[data-tip]");
      if (!el || !box.contains(el)) {
        tip.classList.remove("on");
        return;
      }
      const rb = box.getBoundingClientRect();
      tip.textContent = el.dataset.tip;
      tip.style.left = `${e.clientX - rb.left}px`;
      tip.style.top = `${e.clientY - rb.top}px`;
      tip.classList.add("on");
    };
    box.addEventListener("pointermove", show);
    box.addEventListener("pointerdown", show);
    box.addEventListener("pointerleave", (e) => { if (e.pointerType === "mouse") tip.classList.remove("on"); });
  });
}

/**
 * Tiny sparkline (inline in tables; values are in the adjacent cells).
 * `max` fixes the top of the scale so rows share one scale (0.3 % CPU stays flat).
 */
export function sparkline(values, { w = 70, h = 20, color = "var(--s1)", max } = {}) {
  if (!values || values.length < 2) return `<svg width="${w}" height="${h}" aria-hidden="true"></svg>`;
  const top = Math.max(max ?? Math.max(...values), 1e-9);
  const pts = values.map((v, i) => `${((i / (values.length - 1)) * (w - 2) + 1).toFixed(1)},${(h - 1 - (Math.min(v, top) / top) * (h - 3)).toFixed(1)}`);
  return `<svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" aria-hidden="true"><line x1="1" x2="${w - 1}" y1="${h - 1}" y2="${h - 1}" stroke="var(--line)" stroke-width="1"/><polyline points="${pts.join(" ")}" fill="none" stroke="${color}" stroke-width="1.5" stroke-linejoin="round" stroke-linecap="round"/></svg>`;
}

/**
 * Line chart into `box` (a .chart-box element).
 * series: [{name, points: [[ts, value], ...], color}]; fmt formats values for
 * tooltips; kind picks the axis ("pct", "bytes", "temp"); label is the chart's
 * accessible name (its question).
 */
/** Width of a 12 px axis label (measured once per text on a shared canvas). */
const widths = new Map();
function textWidth(txt) {
  if (!widths.has(txt)) {
    const c = (textWidth.ctx ||= document.createElement("canvas").getContext("2d"));
    c.font = `12px ${getComputedStyle(document.body).fontFamily}`;
    widths.set(txt, c.measureText(txt).width);
  }
  return widths.get(txt);
}

/** Same "HH:MM" clock in every language (id-ID would print "18.52"). */
const clock = (s) => s.replace(/\b(\d{1,2})\.(\d{2})\b/g, "$1:$2");

/**
 * Line chart. `span` ([from, to], unix ms) makes the x axis the selected time
 * range: its ends are labelled (start with its date when that is not today,
 * the end "now"), not the first and last reading, so a 24-hour axis does not
 * read "21:31 … 21:24".
 */
/** Stroke of each series when a chart has several: solid, dashed, light area. */
const LOOKS = ["solid", "dash", "area"];

export function lineChart(box, series, { height = 160, fmt = (v) => v, kind, label = "", area = true, timeFmt, emptyText, span } = {}) {
  // A line needs two readings; a lone point would sit on the axis labels.
  series = series.filter((s) => s.points.length >= 2);
  const all = series.flatMap((s) => s.points);
  if (!all.length) {
    box.innerHTML = `<div class="empty-chart">${esc(emptyText || t("chart.collecting"))}</div>`;
    return;
  }
  const W = Math.max(260, box.clientWidth || 600);
  const H = height;
  const sc = yScale(all.map((p) => p[1]), kind);
  const { y0, y1 } = sc;
  // Y labels sit in a gutter left of the plot, so no line or dot can cross them.
  const gutter = Math.ceil(Math.max(...sc.ticks.map((v) => textWidth(sc.label(v))))) + 10;
  const pad = { l: gutter, r: 8, t: 10, b: 22 };
  const xs = all.map((p) => p[0]);
  // With history shorter than the range the axis starts at the first reading,
  // so a new install does not squeeze its line against the right edge.
  const x0 = span ? Math.max(span[0], Math.min(...xs)) : Math.min(...xs), x1 = span ? Math.max(span[1], ...xs) : Math.max(...xs);
  const X = (ts) => pad.l + ((ts - x0) / (x1 - x0 || 1)) * (W - pad.l - pad.r);
  const Y = (v) => pad.t + (1 - (v - y0) / (y1 - y0 || 1)) * (H - pad.t - pad.b);
  const grid = sc.ticks.map((v) => `<line x1="${pad.l}" x2="${W - pad.r}" y1="${Y(v)}" y2="${Y(v)}" stroke="var(--line)" stroke-width="1"/>
    <text x="${pad.l - 8}" y="${Y(v) + 4}" text-anchor="end">${esc(sc.label(v))}</text>`).join("");
  const long = (x1 - x0) > 2 * 86400e3;
  const today = new Date().toDateString();
  const tf = timeFmt || ((ts) => {
    const d = new Date(ts);
    if (long) return d.toLocaleString(locale(), { day: "numeric", month: "short" });
    const hm = clock(d.toLocaleString(locale(), { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }));
    // A time on another day carries its date, so the two ends never look alike.
    return span && d.toDateString() !== today ? `${d.toLocaleDateString(locale(), { day: "numeric", month: "short" })} ${hm}` : hm;
  });
  const endLabel = (ts, i, n) => (span && i === n - 1 && ts >= Date.now() - 120000 ? t("chart.now") : tf(ts));
  // Start, middle and end labels; drop repeats (a short history formats to the same minute).
  const xTicks = [];
  for (const ts of x1 - x0 < 60000 ? [x0] : [x0, (x0 + x1) / 2, x1]) {
    if (!xTicks.length || tf(ts) !== tf(xTicks[xTicks.length - 1])) xTicks.push(ts);
  }
  const anchor = (i) => (xTicks.length === 1 ? "start" : i === 0 ? "start" : i === xTicks.length - 1 ? "end" : "middle");
  const xl = xTicks.map((ts, i) => `<text x="${X(ts)}" y="${H - 4}" text-anchor="${anchor(i)}">${esc(endLabel(ts, i, xTicks.length))}</text>`).join("");
  // With several series each one has its own stroke, not only its own grey:
  // the first is solid, the second dashed, the third a light area with a thin
  // line (DESIGN.md §6), so they stay apart on a phone and in print.
  const look = (i) => (series.length === 1 ? "solid" : LOOKS[i] || "solid");
  const paths = series.map((s, i) => {
    if (!s.points.length) return "";
    const color = s.color || SERIES[i];
    // Break the line where the collector was not running (gap > 5× the usual step, min 10 min).
    const steps = s.points.slice(1).map((p, j) => p[0] - s.points[j][0]).sort((a, b) => a - b);
    const gapMs = Math.max(600000, 5 * (steps[Math.floor(steps.length / 2)] || 0));
    const d = s.points.map((p, j) => `${j === 0 || p[0] - s.points[j - 1][0] > gapMs ? "M" : "L"}${X(p[0]).toFixed(1)},${Y(p[1]).toFixed(1)}`).join("");
    const last = s.points[s.points.length - 1];
    const lk = look(i);
    const shaded = (area && series.length === 1) || lk === "area";
    const fill = shaded && !d.slice(1).includes("M")
      ? `<path d="${d}L${X(last[0])},${Y(y0)}L${X(s.points[0][0])},${Y(y0)}Z" fill="${color}" opacity="${lk === "area" ? ".22" : ".1"}"/>` : "";
    const stroke = lk === "dash" ? ` stroke-dasharray="6 4"` : "";
    return `${fill}<path d="${d}" fill="none" stroke="${color}" stroke-width="${lk === "area" ? 1.5 : 2}"${stroke} stroke-linejoin="round" stroke-linecap="round"/>
      <circle cx="${X(last[0])}" cy="${Y(last[1])}" r="4" fill="${color}" stroke="var(--card)" stroke-width="2"/>`;
  }).join("");
  // Accessible summary: the question plus each series' latest value.
  const latest = series.filter((s) => s.points.length).map((s) => `${s.name}: ${fmt(s.points[s.points.length - 1][1])}`).join(", ");
  box.innerHTML = `<svg viewBox="0 0 ${W} ${H}" height="${H}" class="axis" role="img" aria-label="${esc([label, latest].filter(Boolean).join(". "))}">${grid}${xl}${paths}
    <line class="xh" y1="${pad.t}" y2="${H - pad.b}" stroke="var(--ink-3)" stroke-width="1" visibility="hidden"/>
    <g class="dots"></g></svg>`;
  // Each legend entry draws its line the way the chart does and ends with its latest value.
  const key = (i, color) => {
    const lk = look(i);
    return `<svg class="sw-line" width="20" height="10" viewBox="0 0 20 10" aria-hidden="true">${lk === "area" ? `<rect x="0" y="3" width="20" height="7" fill="${color}" opacity=".22"/>` : ""}<line x1="1" y1="${lk === "area" ? 3 : 5}" x2="19" y2="${lk === "area" ? 3 : 5}" stroke="${color}" stroke-width="${lk === "area" ? 1.5 : 2}"${lk === "dash" ? ` stroke-dasharray="5 3"` : ""} stroke-linecap="round"/></svg>`;
  };
  // The values are the chart's last reading (its time first), which can lag the live figures above it.
  const lastTs = Math.max(...series.map((s) => s.points[s.points.length - 1][0]));
  const lastAt = clock(new Date(lastTs).toLocaleString(locale(), { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }));
  const legend = series.length > 1
    ? `<div class="legend lines"><span class="muted">${esc(t("chart.lastAt", { time: lastAt }))}</span>${series.map((s, i) => `<span>${key(i, s.color || SERIES[i])}<span class="lg-txt">${esc(s.name)} <b>${esc(fmt(s.points[s.points.length - 1][1]))}</b></span></span>`).join("")}</div>` : "";
  if (legend) box.insertAdjacentHTML("beforeend", legend);
  const svg = box.querySelector("svg");
  const xh = svg.querySelector(".xh");
  const dots = svg.querySelector(".dots");
  const tip = tipFor(box);
  svg.addEventListener("mousemove", (e) => {
    const rb = svg.getBoundingClientRect();
    const mx = ((e.clientX - rb.left) / rb.width) * W;
    const at = x0 + ((mx - pad.l) / (W - pad.l - pad.r)) * (x1 - x0);
    let html = `<div style="opacity:.75">${esc(clock(new Date(at).toLocaleString(locale(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", hourCycle: "h23" })))}</div>`;
    let dotHtml = "";
    let px = mx;
    series.forEach((s, i) => {
      if (!s.points.length) return;
      let best = s.points[0];
      for (const p of s.points) if (Math.abs(p[0] - at) < Math.abs(best[0] - at)) best = p;
      px = X(best[0]);
      const color = s.color || SERIES[i];
      dotHtml += `<circle cx="${X(best[0])}" cy="${Y(best[1])}" r="4" fill="${color}" stroke="var(--card)" stroke-width="2"/>`;
      html += `<div><i class="sw" style="background:${color}"></i> ${esc(s.name)}: <b>${esc(fmt(best[1]))}</b></div>`;
    });
    xh.setAttribute("x1", px);
    xh.setAttribute("x2", px);
    xh.setAttribute("visibility", "visible");
    dots.innerHTML = dotHtml;
    tip.innerHTML = html;
    tip.style.left = `${(px / W) * rb.width}px`;
    tip.style.top = `${e.clientY - box.getBoundingClientRect().top}px`;
    tip.classList.add("on");
  });
  svg.addEventListener("mouseleave", () => {
    xh.setAttribute("visibility", "hidden");
    dots.innerHTML = "";
    tip.classList.remove("on");
  });
}

/**
 * Column chart [{label, value, tip}] into `box`; negative values go below a zero
 * baseline. Every column carries its value when there are few columns.
 */
export function columns(box, items, { height = 120, fmt = (v) => v, color = "var(--s1)", label = "" } = {}) {
  // One column says nothing about a trend: wait for two days of changes.
  if (items.length < 2) {
    box.innerHTML = `<div class="empty-chart">${esc(t("chart.needDays"))}</div>`;
    return;
  }
  const W = Math.max(260, box.clientWidth || 500);
  const H = height;
  const labelled = items.length <= 10;
  const pad = { t: labelled ? 20 : 12, b: 20 };
  const max = Math.max(...items.map((i) => i.value), 0);
  const min = Math.min(...items.map((i) => i.value), 0);
  const span = max - min || 1;
  const Y = (v) => pad.t + ((max - v) / span) * (H - pad.t - pad.b - (min < 0 && labelled ? 14 : 0));
  const band = W / items.length;
  const bw = Math.min(28, band - 4);
  const bars = items.map((it, i) => {
    const x = i * band + (band - bw) / 2;
    const y = Math.min(Y(it.value), Y(0));
    const h = Math.max(1, Math.abs(Y(it.value) - Y(0)));
    const up = it.value >= 0;
    const r = Math.min(4, h);
    const d = up
      ? `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + bw - r}Q${x + bw},${y} ${x + bw},${y + r}V${y + h}Z`
      : `M${x},${y}V${y + h - r}Q${x},${y + h} ${x + r},${y + h}H${x + bw - r}Q${x + bw},${y + h} ${x + bw},${y + h - r}V${y}Z`;
    const tip = it.tip || `${it.label}: ${fmt(it.value)}`;
    const val = labelled ? `<text class="val" x="${x + bw / 2}" y="${up ? y - 5 : y + h + 12}" text-anchor="middle">${esc(fmt(it.value))}</text>` : "";
    const showX = labelled || i === 0 || i === items.length - 1;
    return `<path d="${d}" fill="${color}" data-tip="${esc(tip)}"/>${val}
      <rect x="${i * band}" y="0" width="${band}" height="${H}" fill="transparent" data-tip="${esc(tip)}"/>
      ${showX ? `<text x="${x + bw / 2}" y="${H - 4}" text-anchor="middle">${esc(it.label)}</text>` : ""}`;
  }).join("");
  const summary = items.map((it) => `${it.label}: ${fmt(it.value)}`).join(", ");
  box.innerHTML = `<svg viewBox="0 0 ${W} ${H}" height="${H}" class="axis" role="img" aria-label="${esc([label, summary].filter(Boolean).join(". "))}"><line x1="0" x2="${W}" y1="${Y(0)}" y2="${Y(0)}" stroke="var(--line-strong)"/>${bars}</svg>`;
  bindTips(box.parentElement || box);
}

/** Horizontal segmented bar (HTML) with 2px gaps; segments [{value, color, label, rem}]. */
export function segbar(segments, { height = 10 } = {}) {
  const total = segments.reduce((a, s) => a + Math.max(0, s.value), 0) || 1;
  return `<div class="chart-box"><div class="segbar" style="height:${height}px" role="img" aria-label="${esc(segments.map((s) => s.label).join(", "))}">${segments
    .filter((s) => s.value > 0)
    .map((s) => `<i class="${s.rem || s.color === "var(--s4)" ? "rem" : ""}" style="flex-grow:${s.value / total};background:${s.color}" data-tip="${esc(s.label)}"></i>`)
    .join("")}</div></div>`;
}
